# TunaKVM 核心模块重构路线 (`REFACTOR_PLAN.md`)

本重构路线严格采用**分阶段、可验证、每阶段必须实机验收**的推进方式，不一次性大爆改。

---

## 阶段一（最高优先级 / 本轮立即实施）：Windows PC1 ↔ PC2 最小可用闭环

**目标**：在 PC1 (`192.168.1.101`, 125% DPI) 与 PC2 (`192.168.1.102`, 150% DPI) 上打通真正好用、稳定、无状态分裂的双机协同与远程控制闭环。

1. **中央服务器默认权限与状态修复**（BUG-001）：
   - `crates/tunakvm-server/src/main.rs`：新增 `Permissions::member_default()`（开启 `allow_input/video/audio/file/pen/annotate`），在 `Group::join` 与 `admin.member.approve` 时赋予默认权限；修复现有 `state.json` 审批成员权限（不清空成员数据）。
   - `crates/tunakvm-server/src/cli.rs`：补齐 `member set-permissions` 管理命令。
2. **Windows 输入捕获、边缘切换与防异常窗口重构**（BUG-002, BUG-010）：
   - `crates/tunakvm-platform/src/windows/input.rs`：
     - `key_hook` 与 `mouse_hook` 改为仅用 `dwExtraInfo != MARKER` 防自回环，避免误杀合法外部/远程输入；
     - 在 `forwarding == true` 时增加 `mouse_hook` 相对位移兜底（解决非物理 HID / 远程控制下鼠标完全不动的问题）；
     - 重构边缘检测：移除 `lLastX.abs() > 100` 清零逻辑，改为稳定的边缘停留 + 滞回；
     - 将隐藏消息窗口 `TunaKVMInputSafety`、`TunaKVMPowerMonitor` 统一挂载 `HWND_MESSAGE`，避免在 `(0,0)` 生成异常顶层窗口；
     - 增加 `captured_mouse` / `sent_events` 可观测计数。
   - `crates/tunakvm-core/src/runtime.rs`：当对端拒绝 `Control::Focus` 时打明确日志并在需要时上报原因；新增 `auto_edge_switch` 开关支持。
3. **桌面 UI 状态收口、对比度与 DPI 修复、托盘防打断**（BUG-008, BUG-009, BUG-010）：
   - `apps/desktop-ui/src/store/useTunaKvmStore.ts`：将中央组网服务器状态收口为唯一权威字段，统一每轮刷新；`setAutoEdgeSwitch` 真实下发配置。
   - `apps/desktop-ui/src/components/TopBar.tsx` & `GroupServerPanel.tsx`：移除局部重复轮询，共享 Store 权威状态；修复 `online_count` 字段名；无活跃对端连接时路径显示「待机」而非「Relay」；优化顶栏紧凑布局避免 125%/150% DPI 裁切。
   - `apps/desktop-ui/src/views/ConsoleView.tsx`：修复 `dark:bg-blue-500/12` 失效类为 `dark:bg-blue-500/15` 并增强选中卡片文字对比度。
   - `apps/desktop-ui/src-tauri/src/tray.rs`：对 `TraySnapshot` 菜单结构做指纹去重，内容未变时绝不调用 `set_menu` 打断用户正在操作的右键菜单。
4. **Windows 编译、部署与 PC1 ↔ PC2 实机验收**：
   - 在 Linux 构建前端静态资源 + `tunakvm-server`，在 PC1 编译 Windows 四件套（保留安装前备份与回滚脚本），记录 Git Commit 与 SHA-256。
   - 部署到 PC1 & PC2，通过 RustDesk 亲自操作执行完整**工作流 A**（打开记事本、切换控制、移动鼠标、左键/右键/双击/拖动/滚轮、输入文字、`Ctrl+Alt+F12` 退出、边缘跨屏、右键托盘、重连恢复）。

---

## 阶段二（第二优先级）：macOS 原生生命周期与 TCC 重构

- 统一 IPC 路径至 `~/Library/Application Support/TunaKVM/run/daemon.sock`，实现跨会话单实例复用，彻底根治 `os error 48` 与 `unexpected end of file`（BUG-004）。
- 收口 TCC 权限归属至单 Bundle，并引入稳定本地代码签名证书脚本消除 ad-hoc CDHash 每次升级失效（BUG-005）。
- 补齐原生 macOS 菜单栏、Cmd+W/Cmd+Q 行为，实现 Mac ↔ PC1/PC2 双向实机验收。

---

## 阶段三（第三优先级）：中央服务器身份统一与 Temporary P2P

- 统一 `device_id` 与 mTLS 证书指纹 `node_id`（BUG-003），自动下发成员 `device_name` 与 `connect = true` 拓扑。
- 彻底清理 6 位配对码残留，将 `temp_p2p.rs` 接线为真正的内存态临时会话（BUG-014）。

---

## 阶段四（第四优先级）：Android 触控板、中央组网与显示重构

- 修复 `RemoteTouchpadActivity` / `ScreenAnnotationActivity` 的 FFI JSON 契约（BUG-006）。
- 修复 `DisplaySessionActivity` 自动弹出软键盘（BUG-007）与版本号硬编码（BUG-012）。
- 接入中央服务器自动同步成员证书与在线状态；打通 macOS 逻辑触控板（平滑双指滚动/惯性/双指右键/多指手势端到端支持）并在Android 平板 上实机验收（BUG-013）。
