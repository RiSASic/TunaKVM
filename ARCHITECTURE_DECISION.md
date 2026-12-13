# TunaKVM 整体架构裁决 (`ARCHITECTURE_DECISION.md`)

- **裁决人**：首席系统架构师（Rescue 主控）
- **裁决基准**：`v0.0.3-dev-alpha3` 冻结版本（Commit `1923da0`）实机探索 + 全量源码审计
- **裁决原则**：**不盲目推倒已验证可用的底层能力，也不容忍结构性烂尾继续打补丁。**

---

## 一、核心模块裁决总表

| 核心模块 | 路径 | 裁决决定 | 一句话理由 |
|---|---|---|---|
| **QUIC mTLS 传输与协议基础** | `crates/tunakvm-protocol/{transport,frame,input}.rs` | **保留** | QUIC mTLS 建连快（LAN 0.2ms）、帧序列化与压感笔协议设计合理，仅需微调权限错误码与修饰键语义。 |
| **六位配对码与旧去中心化签名组** | `crates/tunakvm-protocol/{pairing,group}.rs`, `crates/tunakvm-core/src/group_store.rs` | **淘汰** | 与中央服务器组网体系重叠，造成 4 套信任存储与状态分裂；仅保留高熵 Temporary P2P 会话（内存态、关闭即毁）。 |
| **中央组网服务器与客户端** | `crates/tunakvm-server/`, `crates/tunakvm-core/src/server_client.rs` | **重构** | 方向正确（控制面/发现/Relay），但身份 ID 割裂、权限默认全 `false`、缺少 CLI/UI 权限管理与状态统一。 |
| **Core 运行时与统一状态机** | `crates/tunakvm-core/src/{runtime,config,ipc}.rs` | **重构** | 状态分散在 5 处且存在静默弹回；需收敛出单一权威状态源（Device/Peer/Focus/InputLease/Session）与显式错误返回。 |
| **Windows 键鼠捕获、边缘切换与注入** | `crates/tunakvm-platform/src/windows/input.rs` | **重构** | 核心输入链路存在 `INJECTED` 过度过滤、`lLastX>100` 清零边缘计时、无 `HWND_MESSAGE`、无跨机 DPI 归一化。 |
| **Windows 视频捕获、接管与虚拟屏** | `crates/tunakvm-platform/src/windows/video.rs`, `crates/tunakvm-core/src/modules/video.rs` | **重构** | DXGI/MF 硬编基础可用，但接管模式硬绑定 MttVDD 导致无虚拟屏主机不可用，且同步锁阻塞长达 30s。 |
| **桌面 UI 状态层与 Tauri 外壳** | `apps/desktop-ui/src/`, `apps/desktop-ui/src-tauri/src/{tray,daemon,ipc}.rs` | **重构** | 状态分散在局部 `useState` 造成顶栏与卡片撕裂、托盘 `HMENU` 800ms 重建隐患、深色主题 Tailwind 类失效、DPI 裁切。 |
| **macOS 生命周期、签名与原生桥接** | `platforms/macos/`, `crates/tunakvm-platform/src/macos/mod.rs`, `scripts/build_macos_dmg.sh` | **重写** | 三进程 TCC 权限分裂、ad-hoc CDHash 每次升级失效、孤儿 daemon 端口冲突 `os error 48`、非原生 UI/菜单，存在根本性架构缺陷。 |
| **Android 触控板、显示会话与 FFI 桥** | `platforms/android/native-bridge/`, `crates/tunakvm-android-ffi/` | **重构** | 压感笔 FFI 链路可用，但 FFI JSON 契约断裂（触控板/批注 100% 失败）、未接中央服务器、自动弹软键盘、手势/滚动未打通。 |
| **屏幕批注（跨端渲染）** | `ScreenAnnotationActivity.kt`, `crates/tunakvm-protocol/src/annotation.rs` | **暂缓/重构** | 当前仅为本地画布 + 断链占位代码；待四端基础控制与视频闭环稳定后再以独立数据通道重建，绝不伪造已可用。 |

---

## 二、逐模块详细裁决依据

### 1. QUIC mTLS 传输与核心协议 — 【保留】
- **现有设计**：基于 `quinn` + `rustls` 自签 mTLS 证书钉扎，提供控制流与不可靠/有序数据流。
- **已发现问题**：对端拒绝权限时直接回发 `ForceReleaseAllKeys` 无错误原因；`INPUT_KEY.modifiers` 语义未在接收端展开。
- **目标与风险**：保留传输层与基本帧结构，仅增量扩展错误码与修饰键语义；零破坏性迁移。

### 2. 六位配对码与旧去中心化签名组 — 【淘汰】
- **现有设计**：`pairing.rs` 保留 6 位数字码；`group_store.rs` 维护本地 `group_roster.json`（默认组名 `Home Studio`）。
- **已发现问题**：与中央服务器（`HomeStudio`）并存导致设备列表、权限模型、证书同步全部撕裂（实机中 Android 停留在旧组，PC1/PC2 混用静态 `trusted_peers` 与中央组）。
- **迁移方式**：默认全部走**中央服务器模式**；Temporary P2P 仅在内存中保存会话凭证，断开或退出进程自动销毁，不写入持久 `trusted_peers`。

### 3. 中央组网服务器与身份模型 — 【重构】
- **现有设计**：`tunakvm-server` 独立于 QUIC 证书之外要求 Ed25519 `device_id`，新成员 `Permissions::default()` 全 `false`。
- **已发现问题**：BUG-001（纯组网成员无法控制/看画面）、BUG-003（`device_id` ≠ `node_id`）。
- **目标架构**：统一以设备持久化主身份衍生单一 `device_id`（与 mTLS 证书绑定），新审批成员赋予合理默认权限，提供完整 `admin.member.set_permissions` CLI 与 UI 入口，服务器离线时已有 LAN 直连不断开。

### 4. Windows 输入与窗口/托盘系统 — 【重构】
- **现有设计**：低级钩子叠加过滤 `INJECTED`；边缘检测依赖 Raw Input 速度阈值 `< 100`；多个隐藏窗口未挂 `HWND_MESSAGE`；托盘菜单随 800ms 轮询重建。
- **已发现问题**：BUG-002、BUG-009、BUG-010、BUG-011。
- **目标架构**：
  - 统一输入状态机（`Local / RemoteActive / EmergencyLatched`）与 `InputLease`（带心跳/断线自动释放按键表）；
  - Windows 钩子仅用 64-bit `MARKER` 防自回环，增加 `mouse_hook` 相对位移兜底与跨机 DPI 缩放归一；
  - 边缘检测去除速度清零，改为稳定停留 + 滞回 + 真实受控开关；
  - 所有后台隐藏窗口强制挂 `HWND_MESSAGE`，托盘菜单内容指纹去重防打断。

### 5. macOS 原生端 — 【重写】
- **现有设计**：Tauri 壳直接 `Command::new(Resources/tunakvm-daemon)`，后者再 `Command::new(tunakvm-macos-bridge)`，三进程分裂 + ad-hoc 签名 + `$TMPDIR` 漂移。
- **已发现问题**：BUG-004（`os error 48` + EOF）、BUG-005（TCC 权限三进程分裂 + 升级失效）。
- **目标架构**：macOS 端收口为单 Bundle 权限归属（App 自身或签名一致的 LaunchServices Helper），固定 IPC 路径到 `~/Library/Application Support/TunaKVM/run/daemon.sock`，提供持久化自签名证书脚本（固定 Team/Subject Designated Requirement，避免每次编译改 CDHash），并补齐原生 macOS 菜单栏与窗口生命周期（Cmd+W 隐藏、Cmd+Q 退出、托盘常驻）。

### 6. Android 端 — 【重构】
- **现有设计**：Kotlin Activity 各自拼装 FFI JSON 字符串，`DisplayInputSurface` 默认抢焦点弹键盘，未接中央服务器。
- **已发现问题**：BUG-006、BUG-007、BUG-012、BUG-013。
- **目标架构**：单一 `TunaSessionClient` 封装 FFI 契约与中央服务器成员同步；先做稳 macOS 逻辑触控板（单指/双指平滑滚动与惯性/双指右键/多指手势端到端打通）与稳定远控画面，再完善数位笔与屏幕批注。
