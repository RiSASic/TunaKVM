# TunaKVM Rescue 代码与实机综合审计报告 (`RESCUE_AUDIT.md`)

- **审计时间**：2026-12-13
- **冻结基线**：`v0.0.3-dev-alpha3`（分支 `rescue/v0.0.3-alpha3-frozen`，Tag `v0.0.3-dev-alpha3-frozen`，Commit `1923da0`；原 `work/v0.0.3` 保留于 `6d4c7d5`）
- **审计方式**：四端实机 GUI 亲自操作（RustDesk 远程桌面 + X11 交互 + ADB 实机操控）+ 全量只读源码根因追踪
- **实测设备拓扑**：
  - **Linux 主机（中央服务器）**：`192.168.1.100`（`tunakvm-server` SHA256 `52b98cbf...`，端口 `24880/24881/24882`）
  - **Windows PC1**：`192.168.1.101`（`Windows-PC1`，双屏，125% DPI `AppliedDPI=120`，安装 `C:\Program Files\TunaKVM` alpha3）
  - **Windows PC2**：`192.168.1.102`（`Windows-PC2`，150% DPI `AppliedDPI=144`，安装 `C:\Program Files\TunaKVM` alpha3）
  - **Apple Silicon Mac**：`192.168.1.103`（`macOS 26.6.2 arm64`，`/Applications/TunaKVM.app` `0.0.3-dev-alpha3`，`Signature=adhoc`，`CDHash=cd7cb9cb...`）
  - **Android 平板**：ADB `<ANDROID_SERIAL>`（`Android-Tablet`，`2560x1600`，`org.tunakvm.bridge` `0.0.3-dev-alpha3` `versionCode=208`）

---

## 一、实机体验总评（为什么用户体感极差）

本次严格在阅读源码之前，以普通用户视角通过 RustDesk 与 ADB 逐台启动并操作四端 TunaKVM。结论非常明确：**当前 Alpha 3 处于“四端各自为战、表面在线但核心控制链路断裂、状态互相矛盾”的不可用状态。**

1. **Windows PC1 ↔ PC2（核心主场景）**：
   - 两台电脑均显示 `LAN · 0.2ms · 连接极佳`，点击「切换控制」后 PC1 弹出绿色提示「键鼠已切换到目标电脑」，daemon `focus` 切换为 PC2，`controlled_by` 切换为 PC1。
   - **但实际移动鼠标、右键、打字时**：PC1 `captured_keys == 0`、`sent_keys == 0`，PC2 `injected_events == 0`，连 `Ctrl+Alt+F12` 紧急退出都无法捕获（当输入来自非物理 HID/远程桌面时低级钩子叠加过滤了 `INJECTED` 标志，且 Raw Input 仅收物理 HID）。
   - **边缘切换几乎不可触发**：`WM_INPUT` 中只要鼠标单帧位移 `> 100` 像素就直接清空停留计时 `EDGE = None`，正常甩鼠标到边缘永远切不过去；前端「鼠标滑过边缘自动切换」开关甚至是假开关（只写 `localStorage`，不调用任何 daemon RPC）。
   - **纯中央组网成员 100% 无法互相控制**：中央服务器 `Group::join` 新成员 6 项权限默认全 `false`，`admin.member.approve` 审批也不开启权限；对端收到 `Control::Focus` 后命中 `!server_allows("allow_input")` 静默回发 `ForceReleaseAllKeys`，发起端 0.2ms 内被弹回 `"local"`，用户看到的就是“点了切换控制毫无反应”。
   - **UI/状态分裂与可用性缺陷**：PC1 顶栏显示「服务器: 组网在线」，下方大卡片却显示「中央组网服务器 · 未接入」；PC2 未连接设备时顶栏显示「路径: Relay」；选中态「双机协同」卡片因 Tailwind v3 无 `dark:bg-blue-500/12` 类导致深色模式下白蓝底配浅灰字几乎不可读；125%/150% DPI 下顶栏右侧「输入: 本机」被裁切。
2. **macOS 原生端**：
   - 双击打开 `/Applications/TunaKVM.app` 立刻弹出红条报错：**`后台服务启动后立即退出 (退出码 1): Error: Address already in use (os error 48)`**。
   - `tunakvm-cli status` 直接返回 **`Error: unexpected end of file`**。
   - 系统「隐私与安全性 -> 辅助功能」中出现 `TunaKVM.app` 与 `tunakvm-daemon` 两个分裂条目，而实际调用 `CGEventTap`/`SCShareableContent` 的第 3 个独立裸进程 `tunakvm-macos-bridge` 根本未通过 Bundle 身份承接授权，且 ad-hoc 签名导致每次升级 CDHash 改变、TCC 授权全部失效。
   - 顶栏菜单为英文默认 Tauri 菜单（`File Edit View Window Help`），界面直接套用 Windows 布局。
3. **Android 端（Android 平板）**：
   - 安装的是 `0.0.3-dev-alpha3`，但界面左上角、手机顶栏和关于页三处仍硬编码 **`v0.0.3-dev-alpha2`**。
   - 未接入中央服务器，仍停留在旧本地签名组 `Home Studio · v5`，列表无在线/离线指示，PC2 无主机名只显示 `192.168.1.102`。
   - 点击「镜像主屏」连 Mac 报 **`TLS 证书验证失败: error 51: invalid peer`** 且无限重连，同时**一进入画面就自动弹出软键盘占满下半屏**。
   - 点击「macOS 逻辑无线触控板」连在线的 PC1 直接显示 **`连接失败 · Windows-PC1`**（因 Kotlin 传给 Rust FFI 的 JSON 字段名 `peer_cert`/`name` 与 `#[serde(deny_unknown_fields)]` 100% 冲突）。
   - 屏幕批注同样因该 JSON 错误 100% 建连失败，且即使建连也会被 FFI 剪贴板 MIME 白名单拦截，宿主机端亦无任何渲染实现。

---

## 二、核心模块源码根因审计

### 1. 身份、信任与状态管理严重分裂
仓库中同一概念存在 3~5 套互不相通的定义与持久化来源：
- **两套设备身份 ID**：
  - QUIC mTLS / `tunakvm-daemon` / `group_roster.json` 使用 `node_id = SHA-256(device.der)`（`crates/tunakvm-protocol/src/transport.rs:9-11`）。
  - 中央服务器 `tunakvm-server` 与 `server_client.rs:380` 另行生成 `group-server-key.sealed`（Ed25519），计算 `device_id = SHA-256(ed25519_pubkey)`。
  - 结果：同一台 PC1 在服务端叫 `8e5934fa...`，在本机 daemon 叫 `8a4752db...`，`server_client.rs:149` 又临时把成员列表按证书指纹回映为 `routes` 的 key。
- **4 套信任/成员存储**：静态 `config.toml [[trusted_peers]]`、旧去中心化 `group_roster.json`、新中央服务器 `group-server.sealed`、前端 `favorites.json`。
- **4 套互不相通的权限模型**：`tunakvm-server` 的 `Permissions`（默认全 `false`）、`tunakvm-protocol/src/group.rs` 的 `DevicePermissions`（默认全 `true`）、前端 `LocalPermissions`（仅存 `localStorage`，不同步后端）、`DeviceGroupPanel.tsx` 局部接口。
- **前端状态未收口**：`TopBar.tsx`（5s 轮询局部 state）与 `GroupServerPanel.tsx`（仅 mount 时查一次的局部 state）各自维护服务器状态，且后者字段名写成 `online_members` 而非后端返回的 `online_count`，导致同一屏幕上下状态永久自相矛盾。

### 2. Windows 桌面端输入、窗口与 DPI 审计
- **低级钩子过滤与 Raw Input 耦合**（`crates/tunakvm-platform/src/windows/input.rs:978, 1027, 1174`）：
  - `key_hook` 与 `mouse_hook` 同时判断 `dwExtraInfo != MARKER && flags & INJECTED == 0`，且在 `forwarding == true` 时鼠标移动仅依赖 Raw Input（`WM_INPUT`）。
  - `edge_check` 依赖 `WM_INPUT` 速度阈值 `lLastX.abs() > 100` 直接清空停留计时，在快速移动或高 DPI 鼠标下几乎无法跨屏。
  - `inject_in_display`（`input.rs:656-668`）直接将相对位移加到物理坐标，未按跨机 DPI 缩放比归一。
- **左上角异常小窗口隐患**：
  - `input.rs:312-326`（`TunaKVMInputSafety`）与 `tunakvm-daemon/src/main.rs:470-483`（`TunaKVMPowerMonitor`）创建 `0×0` 窗口时传 `parent = None` 而非 `HWND_MESSAGE`；`input.rs:1228-1249`（`topology()`）每次枚举显示器都临时创建 `1×1 WS_POPUP` 顶层探测窗口；`tray.rs:62-137` 仅在特定时机按类名隐藏 tao 的 `Tao Thread Event Target`。
- **托盘右键菜单稳定性**（`apps/desktop-ui/src-tauri/src/tray.rs:347-377`）：
  - 前端每 800ms 同步 `TraySnapshot`，一旦状态字段变化，`refresh_tray` 在主线程调用 `tray.set_menu(Some(menu))` 重建底层 `HMENU`，若此时 Windows 正在展示 `TrackPopupMenu`，菜单会被直接打断/消失。
- **视频接管与扩展屏**（`crates/tunakvm-core/src/modules/video.rs:408-583`, `windows/video.rs:208-229, 741-877`）：
  - `mode.set` 强制依赖安装并存在空闲的 `Virtual Display Driver`，在无虚拟屏主机上无法直接退化为原生主屏镜像/接管；且同步持有 `transaction` 锁长达 20~30s。

### 3. macOS 生命周期与 TCC 审计
- `daemon.rs:331-334` 在 macOS 上 `find_running_daemon_pid` 为空实现（返回 `None`）。
- `posix.rs:59-64` 先绑 UDP 24872 后绑 IPC socket，遇旧进程直接 `os error 48` 退出；且 IPC 路径依赖 `$TMPDIR`，GUI 与 SSH 会话不一致。
- `crates/tunakvm-core/src/ipc.rs:9-18` 并发信号量满或后端阻塞 12s/30s 时直接 drop 连接导致 `unexpected end of file`，进而触发 GUI 误判 daemon 不存在而重复拉起撞端口。
- `scripts/build_macos_dmg.sh:77-86` 默认 ad-hoc 签名并把 `tunakvm-daemon` / `tunakvm-macos-bridge` 作为裸二进制塞进 `Resources/`，导致 TCC 权限三进程分裂且每次升级失效。

### 4. Android 端与跨端协议审计
- `RemoteTouchpadActivity.kt:514-520` 与 `ScreenAnnotationActivity.kt:255-261` 构造的 FFI 配置 JSON 与 `ClientConfig`（`#[serde(deny_unknown_fields)]`）不匹配，100% 连接失败且异常被 `runCatching` 吞掉。
- `DisplaySessionActivity.kt:1639-1646` 构造即 `requestFocus()` + `onCheckIsTextEditor() = true`，且 Manifest 未设 `stateAlwaysHidden`，导致进入远控必弹软键盘。
- 多指手势依赖 `INPUT_KEY.modifiers`，但 Windows 与 macOS 后端均忽略 `modifiers`；macOS `NativeServer.swift:43` 甚至忽略了 `INPUT_POINTER` 的 `buttons` 与 `wheel`；Windows 滚轮直接 `.round() as i32` 吞掉小于 0.5 的平滑滚动增量。
- 6 位配对码仍在 `crates/tunakvm-protocol/src/pairing.rs:122-142, 219-225` 与 `tunakvm-cli` `pair-connect` 中残留；`temp_p2p.rs` 未接线。

---

## 三、优秀开源项目架构对标结论（本地上游源码参考）

已结合本地 `/mnt/MintData1/AI/03_gongzuo_xiangmu/TunaKVM-research-upstream`（Deskflow、Input Leap、RustDesk、scrcpy）分析关键架构设计：
1. **Deskflow / Input Leap（跨机键鼠切换）**：
   - 明确的 **单一焦点状态机**（Local / EnteringRemote / RemoteActive / LeavingRemote），所有修饰键与按键表由状态机统一追踪并在切出/断连时生成确定性 Release 序列。
   - **边缘滞回与防误触（Dead-zone + Switch Delay）**：只做边缘贴边停留计时，不因“鼠标移动过快”清空计时，并支持双击边缘或热键保底切换。
   - **Windows 钩子与自回环隔离**：仅过滤自身注入的 `dwExtraInfo` 标记，不误杀系统辅助/远程桌面输入；无隐藏可见顶层窗口，消息循环统一挂载 `HWND_MESSAGE`。
2. **RustDesk（设备身份、ID/Rendezvous 服务器与 Relay）**：
   - **单一设备身份**：设备唯一 ID 与非对称公钥/证书强绑定，控制平面（ID/Group Server）与数据平面（直连/打洞/Relay）共用同一身份标识。
   - **控制面与数据面解耦**：服务器仅负责成员名录、权限下发、地址协调与必要时的 Relay 兜底；数据优先 LAN 直连，且服务器离线时不影响已建立的 LAN 直连会话。
3. **scrcpy（Android 交互与输入流水线）**：
   - 事件在客户端按帧/时间窗合并（coalescing）后统一发送，滚轮使用高精浮点/标准缩放比例而非直接截断为整数；输入法只在用户显式触发时唤起。
