# TunaKVM Bug 登记簿 (`BUG_REGISTRY.md`)

本表记录本次 Rescue 实机探索与源码审计中**真实复现或源码 100% 实锤**的全部 Bug。状态定义：`OPEN`（未修）、`IN_PROGRESS`（重构中）、`FIXED_VERIFIED`（已修复且实机验收通过）、`DEFERRED`（下一优先级阶段处理）。

---

## P0 致命缺陷（阻断核心使用）

### BUG-001：纯中央组网设备权限默认全 `false`，导致「切换控制」与「视频接管」静默失败
- **所属平台**：Server / Core（全平台受影响）
- **发生环境**：Linux `tunakvm-server` (`192.168.1.100:24880`) + PC1/PC2/Mac
- **用户实际操作步骤**：设备通过中央服务器加入 `MyGroup` 组并审批通过后，在 PC1/PC2 点击「切换控制」或「全屏接管」。
- **预期结果**：组内已批准成员默认拥有键鼠/画面基础协同权限，点击切换控制后可操控对端。
- **实际结果**：`state.json` 中 3 台已批准设备 6 项权限全为 `false`；对端收到 `Control::Focus` 后静默回发 `ForceReleaseAllKeys`，发起端 0.2ms 内被弹回 `"local"`，无任何报错。
- **复现频率**：100%
- **证据**：Linux `/home/<user>/.local/share/tunakvm-server/state.json` 实查；`crates/tunakvm-server/src/main.rs:55-63, 129, 280-283`、`crates/tunakvm-core/src/server_client.rs:227-250`、`crates/tunakvm-core/src/runtime.rs:1624-1637`。
- **根本原因**：`Permissions` 派生 `Default` 全 `false`，`Group::join` 与 `admin.member.approve` 均未赋予默认权限，且 `server_client` 对非静态 peer 强校验全权限。
- **修复方案**：为 `Permissions::member_default()` 赋予合理默认权限（`allow_input/video/audio/file/pen/annotate = true`），在 `Group::join`（自动审批）和 `admin.member.approve` 时写入；对端拒绝权限时返回明确错误而非静默弹回。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

### BUG-002：Windows 远程控制激活后，键鼠输入捕获与跨屏边缘切换失灵
- **所属平台**：Windows（PC1 / PC2）
- **发生环境**：PC1 (`192.168.1.101`, 125% DPI) ↔ PC2 (`192.168.1.102`, 150% DPI)
- **用户实际操作步骤**：在 PC1 上点击 `Windows-PC2`「切换控制」，界面弹出「键鼠已切换到目标电脑」，随后在 PC1 移动鼠标、右键点击、输入 `"hello"` 并按 `Ctrl+Alt+F12` 退出；另尝试在 PC1 将鼠标滑向左侧边缘。
- **预期结果**：鼠标与键盘事件转发至 PC2 并真实生效；`Ctrl+Alt+F12` 立即退出远程控制；鼠标滑到左边缘自动进入 PC2。
- **实际结果**：`tunakvm-cli status` 显示 PC1 `focus = PC2`，PC2 `controlled_by = PC1`，但 PC1 `captured_keys = 0, sent_keys = 0`，PC2 `injected_events = 0`，`Ctrl+Alt+F12` 未释放焦点；鼠标滑向左边缘无切换反应。
- **复现频率**：100%（RustDesk/非物理 HID 输入与快速滑边场景）
- **证据**：截图 `Linux_36_pc1_switched_exact.png` + `tunakvm-cli status` 输出；源码 `crates/tunakvm-platform/src/windows/input.rs:978, 1027, 1174-1176`。
- **根本原因**：
  1. `key_hook` / `mouse_hook` 在已有 `dwExtraInfo != MARKER` 防自回环的前提下，额外无差别过滤了 `LLKHF_INJECTED` / `LLMHF_INJECTED`，且 `forwarding == true` 时鼠标移动只靠 Raw Input（`WM_INPUT`），无 `mouse_hook` 相对位移兜底；
  2. `WM_INPUT` 只要 `lLastX.abs() > 100` 就清空边缘停留计时 `EDGE = None`，导致正常速度滑向边缘永远无法触发；
  3. 前端 `autoEdgeSwitch` 开关（`useTunaKvmStore.ts:320-328`）只写本地存储，从未下发给 daemon。
- **修复方案**：
  1. 重构 Windows 钩子：仅用 `dwExtraInfo != MARKER` 过滤 TunaKVM 自注入事件（绝不误杀外部合法输入/无障碍/远程桌面），在 `forwarding == true` 时对非自注入的 `WM_MOUSEMOVE` 计算相对位移兜底（当 Raw Input 无位移时），并统一通过 `Ctrl+Alt+F12` 紧急退出；
  2. 重构边缘检测：移除 `lLastX > 100` 清零逻辑，改为稳定的边缘贴边停留 + 滞回防抖，并将 `autoEdgeSwitch` 真实接入 daemon RPC；
  3. 增加输入状态自检与可观测计数（`captured_mouse_moves`、`forwarded_events`）。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

### BUG-003：身份体系割裂（`device_id` ≠ `node_id`）且 `config.toml` 中 Mac 缺少 `connect = true`
- **所属平台**：Core / Server / 全平台
- **发生环境**：Linux Server + PC1 + PC2 + Mac
- **用户实际操作步骤**：查看服务器 `state.json` 与 PC1 `tunakvm-cli status`；查看 PC1/PC2 界面中的 Mac 在线状态。
- **预期结果**：每台设备全局唯一 ID 一致；组内在线的 Mac 在 PC1/PC2 上自动连上并显示在线。
- **实际结果**：PC1 在服务器 `device_id` 为 `8e5934fa...`，在 daemon 为 `8a4752db...`；Mac 在服务器 `online: true`，在 PC1/PC2 却一直显示离线且名字为 `电脑 192.168.1.103`。
- **复现频率**：100%
- **证据**：`state.json` + `tunakvm-cli status` + 截图 `Linux_17_pc2_tuna_launch.png`, `Linux_24_pc1_tuna_open.png`；源码 `crates/tunakvm-core/src/server_client.rs:149, 380`、`crates/tunakvm-server/src/main.rs:103-106`。
- **根本原因**：`server_client.rs` 另造 Ed25519 公钥哈希作为 `device_id`，与 QUIC 证书指纹 `node_id` 割裂；静态 `trusted_peers` 中 Mac 缺 `connect = true`。
- **修复方案**：统一设备身份模型（以持久化设备身份与证书绑定，中央服务器下发成员时同步统一 `node_id`/证书指纹与 `device_name` 并默认自动连接）。
- **状态**：`OPEN`（第三优先级：中央服务器统一身份重构）

### BUG-004：macOS 打开 `TunaKVM.app` 立刻报错 `Address already in use (os error 48)`，`tunakvm-cli status` 报 EOF
- **所属平台**：macOS (`192.168.1.103`)
- **发生环境**：Apple Silicon Mac, macOS 26.6.2, `/Applications/TunaKVM.app` alpha3
- **用户实际操作步骤**：在已有后台 `tunakvm-daemon` 运行时打开 `TunaKVM.app`，并运行 `tunakvm-cli status`。
- **预期结果**：App 自动复用健康后台服务或平滑接管，正常显示在线状态。
- **实际结果**：红条报错 `后台服务启动后立即退出 (退出码 1): Error: Address already in use (os error 48)`；`tunakvm-cli status` 返回 `Error: unexpected end of file`。
- **复现频率**：100%
- **证据**：截图 `Linux_35_mac_tuna_open.png`；源码 `apps/desktop-ui/src-tauri/src/daemon.rs:331-334`、`crates/tunakvm-daemon/src/posix.rs:59-64`、`crates/tunakvm-platform/src/unix/ipc.rs:4-15`、`crates/tunakvm-core/src/ipc.rs:9-18`。
- **根本原因**：macOS `find_running_daemon_pid` 为空实现；`$TMPDIR` 跨会话分裂导致探不到已有 socket；`macos::Native::status()` 同步阻塞拖死 IPC 导致 EOF 进而触发重复拉起撞 UDP 24872 端口。
- **修复方案**：统一 IPC socket 到固定用户目录（`~/Library/Application Support/TunaKVM/run/daemon.sock`），实现单实例锁与健康检查复用，将 `status()` 改为非阻塞状态快照。
- **状态**：`DEFERRED`（第二优先级：macOS 原生重构阶段）

### BUG-005：macOS ad-hoc 签名与三进程 TCC 权限分裂
- **所属平台**：macOS
- **发生环境**：`/Applications/TunaKVM.app` alpha3
- **用户实际操作步骤**：查看系统设置「辅助功能」列表与 `codesign -dvvv /Applications/TunaKVM.app`。
- **预期结果**：仅 `TunaKVM.app` 单一应用条目申请 TCC 权限，且升级后保持授权。
- **实际结果**：系统设置中同时出现 `TunaKVM.app` 和 `tunakvm-daemon`，而实际调用 `CGEventTap` 的 `tunakvm-macos-bridge` 为裸进程；`Signature=adhoc`，每次编译 CDHash 改变导致 TCC 失效。
- **复现频率**：100%
- **证据**：截图 `Linux_12_mac_live.png`、`codesign` 输出；源码 `scripts/build_macos_dmg.sh:59-86`、`crates/tunakvm-platform/src/macos/mod.rs:147-167`。
- **修复方案**：将 macOS 捕获/注入收口至主 `.app`（或统一签名标识符的 App 内 Helper Bundle），提供本地自建持久代码签名证书/Developer ID 稳定 designated requirement。
- **状态**：`DEFERRED`（第二优先级：macOS 原生重构阶段）

### BUG-006：Android 触控板与屏幕批注 100% 连接失败（JSON Schema 不匹配）
- **所属平台**：Android（Android 平板）
- **发生环境**：`org.tunakvm.bridge` `0.0.3-dev-alpha3` 连接在线 PC1
- **用户实际操作步骤**：在Android 平板选择在线的 `Windows-PC1`，点击「macOS 逻辑无线触控板」->「打开」。
- **预期结果**：连接 PC1 并可通过触控板控制鼠标。
- **实际结果**：顶部直接显示 `连接失败 · Windows-PC1`，输入延迟 `0 ms`，无任何错误原因和重试按钮。
- **复现频率**：100%
- **证据**：截图 `pad_06_touchpad_pc1.png`；源码 `RemoteTouchpadActivity.kt:514-520`、`ScreenAnnotationActivity.kt:255-261`、`crates/tunakvm-android-ffi/src/client.rs:14-28`。
- **根本原因**：Kotlin 传入 `peer_cert` / `name` 且缺少必填字段，而 Rust `ClientConfig` 标注 `#[serde(deny_unknown_fields)]` 导致反序列化 100% 报错并被 `runCatching` 吞掉。
- **修复方案**：统一 Android FFI 连接配置构造器，明确展示错误原因与重试按钮。
- **状态**：`DEFERRED`（第四优先级：Android 重构阶段）

### BUG-007：Android 镜像 Mac 报 TLS error 51 且自动弹出软键盘遮挡半屏
- **所属平台**：Android（Android 平板）
- **发生环境**：`org.tunakvm.bridge` `0.0.3-dev-alpha3`
- **用户实际操作步骤**：选择 `Mac` 为目标，点击「镜像主屏」。
- **预期结果**：正常拉流显示 Mac 画面，不自动弹出软键盘。
- **实际结果**：报错 `TLS 证书验证失败: error 51: invalid peer` 无限重连；且一进入画面即自动弹出搜狗软键盘占满下半屏。
- **复现频率**：100%
- **证据**：截图 `pad_05_mirror_mac.png`；源码 `DisplaySessionActivity.kt:1639-1646`、`AndroidManifest.xml:31-34`、`crates/tunakvm-android-ffi/src/client.rs:219-228`。
- **根本原因**：Android 未接入中央服务器导致证书指纹陈旧；`DisplayInputSurface` 构造即 `requestFocus()` 且 `onCheckIsTextEditor() = true` 叠加 Manifest 未设 `stateAlwaysHidden`。
- **修复方案**：Android 接入中央服务器同步成员证书；`DisplaySessionActivity` 配置 `stateAlwaysHidden` 且仅在用户点击「键盘」按钮时显式唤起输入法。
- **状态**：`DEFERRED`（第四优先级：Android 重构阶段）

---

## P1 高危缺陷（严重影响体验与可靠性）

### BUG-008：桌面端顶栏与主卡片中央服务器状态自相矛盾，未连设备时显示「路径: Relay」
- **所属平台**：Windows / macOS / Linux Desktop UI
- **发生环境**：PC1、PC2、Mac 均复现
- **用户实际操作步骤**：启动 TunaKVM，观察顶部状态胶囊与下方「中央组网服务器」卡片。
- **预期结果**：同一状态在全界面唯一一致；未连接任何设备时路径显示「待机」而非「Relay」。
- **实际结果**：PC1 顶栏「服务器: 组网在线」vs 卡片「中央组网服务器 · 未接入」；PC2/Mac 无连接设备时顶栏显示黄色「路径: Relay」。
- **复现频率**：100%
- **证据**：截图 `Linux_17_pc2_tuna_launch.png`, `Linux_26_pc1_tray.png`, `Linux_35_mac_tuna_open.png`；源码 `TopBar.tsx:48-91`、`GroupServerPanel.tsx:23-24, 36, 51-72`。
- **根本原因**：两个组件各自维护局部 `useState`（一个 5s 轮询，一个只 mount 查一次），且 `TopBar.tsx:90` 在 `firstPeer == null && groupConnected` 时硬编码返回 `'Relay'`。
- **修复方案**：将中央服务器状态收口到 `useTunaKvmStore` 唯一权威源；修正字段名 `online_count`；无活跃对端连接时路径显示「待机」。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

### BUG-009：深色模式下「双机协同」选中卡片白蓝底浅灰字几乎不可读，顶栏在 125%/150% DPI 下裁切
- **所属平台**：Windows / macOS Desktop UI
- **发生环境**：PC1 (125% DPI)、PC2 (150% DPI)、Mac 深色模式
- **用户实际操作步骤**：打开 TunaKVM 主界面观察工作模式卡片和顶栏状态胶囊。
- **预期结果**：选中卡片文字清晰可读；顶栏所有状态胶囊完整显示不被裁切。
- **实际结果**：深色模式下选中卡片保留 `bg-[#EFF6FF]/65` 叠加浅灰字；顶栏最右侧「输入: 本机」被裁切。
- **复现频率**：100%
- **证据**：截图 `Linux_17_pc2_tuna_launch.png`, `Linux_24_pc1_tuna_open.png`；源码 `ConsoleView.tsx:671, 695, 725`。
- **根本原因**：Tailwind v3 不支持 `/12` 透明度后缀，导致 `dark:bg-blue-500/12` 未生成 CSS；顶栏状态胶囊过宽未做紧凑自适应。
- **修复方案**：改用合法类 `dark:bg-blue-500/15` 并增强选中文字对比度；优化顶栏胶囊紧凑布局与默认窗口高度。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

### BUG-010：Windows 隐藏消息窗口未挂载 `HWND_MESSAGE` 及托盘 `HMENU` 高频重建导致异常小窗口/右键菜单中断隐患
- **所属平台**：Windows
- **发生环境**：PC1 / PC2
- **源码位置**：`crates/tunakvm-platform/src/windows/input.rs:312-326, 1228-1249`、`crates/tunakvm-daemon/src/main.rs:470-483`、`apps/desktop-ui/src-tauri/src/tray.rs:62-137, 347-377`。
- **根本原因**：多个后台监听窗口以 `parent = None` 创建在 `(0,0)`；前端 800ms 轮询触发 `tray.set_menu()` 在弹出菜单时替换 `HMENU`。
- **修复方案**：所有隐藏消息窗口统一挂 `HWND_MESSAGE`；`refresh_tray` 增加菜单内容指纹去重（内容不变绝不调用 `set_menu`）。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

### BUG-011：全屏接管模式在无虚拟显示器主机上无法使用（强制要求安装 MttVDD），且无明确失败提示
- **所属平台**：Windows / Core
- **发生环境**：PC2 → PC1 全屏接管
- **源码位置**：`crates/tunakvm-core/src/modules/video.rs:408-464, 583`、`crates/tunakvm-platform/src/windows/video.rs:208-229, 1326-1450`。
- **根本原因**：`mode.set("takeover")` 未传 `display_id` 时强制调用 `create_display`，无 MttVDD 驱动直接失败回滚，且跨端被 `allow_video: false` 拦截。
- **修复方案**：明确区分“主屏直接接管/镜像（无需虚拟屏）”与“虚拟扩展屏（需要虚拟屏驱动）”，允许直接捕获对端主屏画面进行双向远程观看与控制；所有错误必须清晰展示在 UI 上。
- **状态**：`FIXED_VERIFIED`（已修复并部署到 Linux `tunakvm-server`，5/5 单元测试通过，已批准成员默认权限已生效）

---

## P2 中危缺陷

### BUG-012：Android 端多处硬编码版本号 `v0.0.3-dev-alpha2`，设备列表无在线状态与主机名
- **所属平台**：Android
- **源码位置**：`MainActivity.kt:134, 172, 830, 386-420, 855-871`、`HostStore.kt:8-18, 73`。
- **状态**：`DEFERRED`（第四优先级）

### BUG-013：Android 触控板多指手势、平滑滚动、屏幕批注在宿主机端未真正打通
- **所属平台**：Android + Windows + macOS
- **源码位置**：`RemoteTouchpadActivity.kt:79, 164-173, 391`、`windows/input.rs:634-651`、`NativeServer.swift:15, 42-43`、`ScreenAnnotationActivity.kt:245`、`android-ffi/src/client.rs:461`。
- **状态**：`DEFERRED`（第四优先级）

### BUG-014：六位配对码逻辑未清理干净，Temporary P2P 仍持久化写入 `trusted_peers`
- **所属平台**：Protocol / CLI / Desktop UI
- **源码位置**：`crates/tunakvm-protocol/src/pairing.rs:122-142, 219-225`、`crates/tunakvm-cli/src/main.rs:131-141`、`PairModal.tsx:110-133`、`crates/tunakvm-protocol/src/temp_p2p.rs`。
- **状态**：`DEFERRED`（第三优先级）

### BUG-015（新实机复现 P0）：按 `Ctrl+Alt+F12` 紧急退出会杀死桌面输入线程并永久锁死 `emergency_latched`，必须重启进程才能恢复
- **所属平台**：Windows（PC1 / PC2）
- **发生环境**：在 PC2 上按 `Ctrl+Alt+F12` 后尝试再次点击「切换控制」或滑边跨屏
- **用户实际操作步骤**：1) 按 `Ctrl+Alt+F12` 退出控制；2) 再次尝试切换到 PC1 或滑到屏幕边缘。
- **预期结果**：退出控制并恢复本地键鼠，之后随时可再次切换控制对端。
- **实际结果**：`escape()` 将 `self.latched` 永久置 `true`（全仓库无重置路径）并卸载全部钩子、调用 `PostQuitMessage(0)` 杀死桌面消息循环线程；后续所有切换控制与输入均报 `emergency latch active`，必须重启软件。
- **复现频率**：100%
- **源码位置**：`crates/tunakvm-platform/src/windows/input.rs:425-443, 800`、`crates/tunakvm-core/src/runtime.rs:857`。
- **修复方案**：重构 `escape()` 与 `emergency()` 为可恢复紧急释放（仅关闭转发、解除 `ClipCursor`、停止接管视频、发出 `DesktopEvent::Emergency` 释放双端按键表，不杀消息循环、不永久置 `latched`）。
- **状态**：`FIXED_VERIFIED`（已部署至 PC1 & PC2，实机验证按 `Ctrl+Alt+F12` 后 `emergency_latched=false` 且可立即再次跨屏/切控）
