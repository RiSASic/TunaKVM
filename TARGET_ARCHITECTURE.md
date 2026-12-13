# TunaKVM 目标架构设计 (`TARGET_ARCHITECTURE.md`)

本文档定义 Rescue 重构后的统一目标架构，直接指导各阶段代码实施。核心原则：**协议、身份与状态机四端唯一统一；底层输入、显示与窗口管理各平台保持原生最佳实现。**

---

## 一、新架构总图

```mermaid
flowchart TB
    subgraph ControlPlane["控制平面：tunakvm-server (默认中央组网)"]
        SrvAuth["统一设备注册与成员审批"]
        SrvRoster["权威成员名录 & 证书同步"]
        SrvPerm["成员权限策略 (默认开启协同)"]
        SrvCoord["地址协调 (LAN优先 / P2P / Relay兜底)"]
    end

    subgraph Node["端侧节点 (Windows / macOS / Linux / Android)"]
        UI["原生/桌面 UI (仅展示权威状态快照)"]
        Core["tunakvm-core 权威状态机"]
        subgraph CoreSub["单一权威状态源"]
            Id["DeviceIdentity (唯一 device_id)"]
            Conn["PeerRegistry & ConnectionState"]
            InputSM["InputStateMachine & InputLease"]
            DispSM["DisplaySessionState (Coop / Mirror / Extend)"]
        end
        Transport["QUIC mTLS 数据平面 (LAN直连 / P2P / Relay)"]
        Platform["平台原生适配层 (Win32 / AppKit+CG / X11 / Android Kotlin)"]
    end

    ControlPlane <-->|"HTTPS/JSON-RPC 心跳与名录同步"| Core
    Core <-->|"本地 IPC / FFI (状态快照 + 命令)"| UI
    Core <--> Transport
    Core <--> Platform
    Transport <-->|"加密直连或 Relay 转发"| OtherNode["其他组内节点"]
```

---

## 二、模块依赖关系与平台职责

1. `tunakvm-protocol`（无平台依赖）：帧定义、mTLS 证书工具、统一错误码、输入/显示/组网契约。
2. `tunakvm-core`（无 GUI 依赖）：唯一权威状态机、组网客户端、QUIC 连接管理、输入租约与按键表追踪、显示会话协调。
3. `tunakvm-platform`（按 OS 隔离）：
   - **Windows**：Win32 `HWND_MESSAGE` 后台消息循环、仅用 `MARKER` 防回环的低级键鼠钩子 + Raw Input、DPI 感知坐标映射、DXGI/MF 硬编、原生主屏接管 + 可选 MttVDD 虚拟屏。
   - **macOS**：单 Bundle 归属的 AppKit/CoreGraphics/ScreenCaptureKit、固定目录 IPC、稳定代码签名 Designated Requirement、原生菜单栏与窗口生命周期。
   - **Linux**：X11/Wayland 捕获与注入、系统服务模式。
   - **Android**：Kotlin 原生 UI、单一 FFI 契约封装、中央服务器同步、macOS 逻辑触控板与手势、压感笔直通。
4. `apps/desktop-ui`（纯视图 + 轻外壳）：**严禁在组件局部维护重复权威状态**，全部订阅单一 Store（来自 daemon 权威快照）；托盘菜单做内容指纹去重。

---

## 三、核心数据结构与单一权威来源

| 状态域 | 唯一权威来源 | 关键字段 | 禁止行为 |
|---|---|---|---|
| **DeviceIdentity** | `tunakvm-core` 本地 `.identity/` | `device_id`（与 mTLS 证书强绑定唯一指纹）、`cert_der`、`device_name`、`platform` | 禁止服务端与客户端各算一套 ID |
| **GroupRoster** | `tunakvm-server`（离线时缓存于本地） | `group_id`、`members[]`（含 `device_id`、`cert_der`、`lan_addrs`、`permissions`、`online`） | 禁止与旧 `group_roster.json` 混用 |
| **Connection** | `tunakvm-core` QUIC 连接表 | `peer_id`、`state(Disconnected/Connecting/Connected)`、`path(Lan/P2p/Relay/None)`、`rtt_ms`、`last_error` | 禁止未连接时硬编码显示 `Relay` |
| **InputLease & Focus** | `tunakvm-core` 输入状态机 | `focus_mode(Local/Remote(peer_id))`、`controlled_by(Option<peer_id>)`、`epoch`、`held_keys`、`held_buttons`、`auto_edge_switch` | 禁止前端假开关、禁止无原因静默弹回 |
| **DisplaySession** | `tunakvm-core` 显示状态机 | `mode(Coop/Mirror/Takeover/Extend)`、`target_peer`、`display_source(Primary/Virtual)`、`running`、`last_error` | 禁止前端存 3 份独立 `ModeStatus` |

---

## 四、核心状态机设计

### 1. 统一输入状态机 (`InputStateMachine`)

```mermaid
stateDiagram-v2
    [*] --> Local
    Local --> EnteringRemote: 边缘停留触发 / 点击切换控制 / 热键
    EnteringRemote --> RemoteActive: 收到对端 FocusAck(epoch)
    EnteringRemote --> Local: 对端 FocusReject(reason) / 超时 1.5s -> 上报明确错误
    RemoteActive --> Local: Ctrl+Alt+F12 / 边缘返回 / 点击收回 / 断线 / 心跳超时 -> 释放全部 held_keys & held_buttons
    Local --> ControlledByRemote: 收到对端 FocusReq 且权限允许
    ControlledByRemote --> Local: 对端释放 / 本机 Ctrl+Alt+F12 / 断线 -> 强制 KeyUp/MouseUp 全部已注入键鼠
```

**确定性防卡键与防锁死铁律**：
- 任意离开 `RemoteActive` 或 `ControlledByRemote` 的迁移（正常退出、紧急热键、网络断开、进程崩溃），**必须立即遍历 `held_keys` 与 `held_buttons` 生成确定性 Release 序列并解除 `ClipCursor`**。
- 发起端点击「切换控制」若被对端拒绝，必须收到带明确 `reason` 的拒绝响应并在 UI 弹出清晰错误原因，绝不“先提示成功 0.2ms 后静默弹回”。

### 2. 输入事件生命周期
`物理/合法外部输入` → `Windows Hook (仅过滤 dwExtraInfo == MARKER)` → `边缘状态机 / 捕获判断` → `相对位移 & 跨机 DPI 缩放归一化` → `QUIC 低延迟数据流 (带 epoch)` → `对端校验 epoch & allow_input` → `更新 injected_keys/buttons 表` → `SendInput(dwExtraInfo = MARKER)` → `状态计数更新`。

### 3. 连接生命周期与错误恢复
1. 启动时加载唯一身份与组网配置；若存在健康本机 daemon（固定路径 IPC 探测），GUI 直接复用不重复拉起。
2. 后台按指数退避（1s → 2s → 5s → 15s）维持中央服务器心跳，同步成员证书与权限。
3. 对组内在线且有地址的成员自动建立 LAN 直连（优先），失败则尝试 P2P，最后按需回落 Relay；**中央服务器重启或离线时，已建立的 LAN 直连会话保持不断**。
4. 断线瞬间触发 `on_peer_disconnected(peer_id)`：立即释放全部注入键鼠状态、收回本地光标、关闭失效视频叠加窗口并更新权威快照。

---

## 五、RPC 与协议关键接口契约

- `status`（轻量非阻塞快照）：一次性返回 `identity`、`server_status`（含 `connected`, `group_name`, `online_count`）、`peers[]`（含 `path`, `rtt_ms`, `edge`, `permissions`）、`focus`、`input_stats`（含 `captured_keys`, `captured_mouse`, `sent_events`, `injected_events`）、`mode`。
- `input.set_edge_config`：`{ auto_edge_switch: bool, peer_edges: map<peer_id, edge>, dwell_ms: u32 }` —— 让前端开关真实驱动后端。
- `switch`：`{ target: "local" | peer_id }` —— 校验权限与连接，明确返回错误原因或新状态。
- `mode.set`：`{ mode: "coop" | "takeover" | "extend", target?: peer_id, use_primary_fallback?: bool }` —— 允许无虚拟屏驱动时直接镜像/接管对端主屏。
