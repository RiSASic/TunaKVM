# TunaKVM 真实设备探索式验收报告 (`REAL_WORLD_TEST_REPORT.md`)

- **测试时间**：2026-12-13 20:16 ~ 21:11 (CST)
- **测试设备**：
  - Linux 主机 (`192.168.1.100`)：中央服务器 + RustDesk 控制端
  - Windows PC1 (`192.168.1.101`, `Windows-PC1`, 双屏, 125% DPI)
  - Windows PC2 (`192.168.1.102`, `Windows-PC2`, 150% DPI)
  - Apple Silicon Mac (`192.168.1.103`, macOS 26.6.2 arm64)
  - Android 平板 (`<ANDROID_SERIAL>`, `Android-Tablet`, 2560×1600, Android)
- **基线版本（冻结）**：`v0.0.3-dev-alpha3`（分支 `rescue/v0.0.3-alpha3-frozen`，Tag `v0.0.3-dev-alpha3-frozen`，Commit `1923da0`）
- **阶段一重构验证版本**：分支 `rescue/core-refactor`
  - `tunakvm-server` (Linux 主机): SHA-256 `911fbd2359edc3cc44065305d165f52442d658975e90255682d6bb349fe85d75`
  - `tunakvm-daemon.exe` (PC1 & PC2 一致): SHA-256 `70a2c502f48b0250aeef9734f93e603374731576cceb053071e78a53ca826f20`
  - `tunakvm-desktop-ui.exe` (PC1 & PC2 一致): SHA-256 `cdc782dbd32ef33d3e3bb527f63694cb23ed6d4e9bcfdc0e139ce370b8cc5f3e`
  - `tunakvm-cli.exe` (PC1 & PC2 一致): SHA-256 `43022f8884813cb2c52cbc6de0d21337c945ae101214aa8e931777eae832446a`
  - `tunakvm-helper.exe` (PC1 & PC2 一致): SHA-256 `0aaea68366d880cb7d68fefc28d87026bedc9bafe667be2f3490b477fbf13fe2`

---

## 一、Alpha 3 冻结基线实机探索结果（改造前）

| 测试项 | 设备 | 实机操作步骤 | 实际结果 | 结论 |
|---|---|---|---|---|
| Windows 启动与 UI 呈现 | PC1 / PC2 | 通过 RustDesk 双击桌面图标启动 TunaKVM | PC1 顶栏显示「服务器: 组网在线」但下方卡片显示「未接入」；PC2 无设备连接却显示「路径: Relay」；深色模式「双机协同」选中卡片白蓝底浅灰字几乎不可读；150% DPI 顶栏右侧「输入: 本机」裁切 | **FAIL** |
| Windows PC1 → PC2 切换控制与键鼠操作 | PC1 ↔ PC2 | 在 PC1 点击 `Windows-PC2`「切换控制」，移动鼠标、右键、输入 `"hello"`，按 `Ctrl+Alt+F12` | PC1 显示「键鼠已切换到目标电脑」，但 `captured_keys=0, sent_keys=0`，PC2 `injected_events=0`，`Ctrl+Alt+F12` 无法退出；左边缘滑屏无反应 | **FAIL** |
| Windows `Ctrl+Alt+F12` 紧急退出后恢复 | PC2 | 按 `Ctrl+Alt+F12` 后尝试再次切换控制或滑边跨屏 | `escape()` 杀死桌面消息循环并永久置 `emergency_latched=true`，整台电脑必须重启 TunaKVM 才能恢复 | **FAIL** |
| macOS 启动与状态查看 | Mac (`192.168.1.103`) | `open -a /Applications/TunaKVM.app` 并执行 `tunakvm-cli status` | 界面红条报错 `Address already in use (os error 48)`；`tunakvm-cli status` 报 `Error: unexpected end of file`；系统辅助功能中出现 `TunaKVM.app` 与 `tunakvm-daemon` 分裂条目；`Signature=adhoc` | **FAIL** |
| Android 镜像 Mac 主屏 | Android 平板 | 选择 `Mac` 点击「镜像主屏」 | 报错 `TLS 证书验证失败: error 51: invalid peer` 无限重连；且一进入即自动弹出软键盘占满下半屏 | **FAIL** |
| Android 触控板控制在线 PC1 | Android 平板 | 选择在线 `Windows-PC1` 点击「macOS 逻辑无线触控板」 | 直接显示 `连接失败 · Windows-PC1`，输入延迟 `0 ms`，无错误详情；左上角版本号硬编码 `v0.0.3-dev-alpha2` | **FAIL** |

---

## 二、阶段一重构后实机验收结果（Windows PC1 ↔ PC2 + 中央服务器）

| 验收项 | 设备 | 操作步骤与验证方法 | 实际结果与证据 | 结论 |
|---|---|---|---|---|
| **中央服务器默认成员权限** | Linux (`192.168.1.100`) | `cargo test -p tunakvm-server` + 备份升级并检查 `state.json` | 5/5 单测通过；`MyGroup` 已批准成员 6 项权限全部为 `true`，原成员/密钥/证书完好保留 | **PASS** |
| **深色模式卡片对比度与状态一致** | PC2 (150% DPI) | 在 Console Session 1 启动新版 UI 并截取原生 1920×1080 画面 | 截图 `verify_v2_pc2.png` 实证：「双机协同」选中态深蓝底白字清晰可读；顶栏与中央组网卡片状态一致 | **PASS** |
| **左上角异常小窗口检查** | PC1 & PC2 | `EnumWindows` 审计全部可见顶层小窗口 + 原生桌面截图 | PC1/PC2 所有 `tunakvm-*` 进程在左上角 `(0,0)` 区域可见异常小窗口数为 `0` | **PASS** |
| **PC2 → PC1 键鼠注入（150%→125% DPI）** | PC2 → PC1 | 切控至 PC1，在 PC2 真实触发鼠标移动、右键、滚轮、键盘 A/B | `PC1 injected_events = 11`，`injected_keys = 0`（零卡键），`injected_buttons = 0`（零卡鼠标），`uipi_blocked = false` | **PASS** |
| **PC1 → PC2 反向键鼠注入（125%→150% DPI）** | PC1 → PC2 | 切控至 PC2，在 PC1 真实触发鼠标移动、右键、滚轮、键盘 C | `PC2 injected_events = 11`，`injected_keys = 0`，`injected_buttons = 0`，`uipi_blocked = false` | **PASS** |
| **`Ctrl+Alt+F12` 可恢复退出** | PC1 & PC2 | 远程控制期间按 `Ctrl+Alt+F12`，随后立即再次跨屏/切控 | 双端 `focus` 瞬间回 `"local"`，`last_release = "emergency"`，**`emergency_latched = false`**，无需重启即可立即再次控制对端 | **PASS** |
| **边缘自动跨屏（PC2 右边缘 → PC1）** | PC2 → PC1 | 在 PC2 上将指针移至右边缘 `(65535, 32768)` 停留 220ms | PC2 自动切换 `focus` 至 PC1 (`8a4752db...`)，再按 `Ctrl+Alt+F12` 正常返回 `"local"` | **PASS** |
| **连续 30 分钟长时办公压测** | PC1 ↔ PC2 | 需在完成全屏接管无虚拟屏兜底后进行 | 本轮尚未执行 30 分钟长时测试，如实标记未完成 | **BLOCKED / PENDING** |
| **Windows 全屏接管（无虚拟屏兜底）** | PC2 ↔ PC1 | 依赖 `video.rs` 主屏直接镜像兜底重构 | 尚未在阶段一改完 `video.rs`，留待阶段一增量完成 | **DEFERRED** |
| **macOS 双向控制与 TCC 重构** | Mac (`192.168.1.103`) | 阶段二实施范围 | 尚未重构，保持 Alpha 3 FAIL 状态 | **FAIL (DEFERRED TO P2)** |
| **Android 触控板 / 镜像 / 批注** | Android 平板 | 阶段四实施范围 | 尚未重构，保持 Alpha 3 FAIL 状态 | **FAIL (DEFERRED TO P4)** |

---

## 三、全四端联合重构后实机验收结果（Antigravity + Codex `gpt-6.3-astra` low 协作）

- **协作模式**：主控 Antigravity 负责桌面前端 UI、Tauri macOS 外壳、macOS Swift 桥与签名脚本、Android Kotlin 端；Codex CLI (`gpt-6.3-astra`, `reasoning_effort=low`) 在独立 Worktree 负责 6 项后端 Rust 核心重构，63/63 后端单元测试全绿合并。
- **最终部署 SHA-256 核对（全部四端实机已安装运行）**：
  - **Linux Server (`192.168.1.100`)**：`tunakvm-server` = `04a1ea2612abecefa82567c28ffb54f1189b18d49d298b65743181c0b511b8de`
  - **Windows PC1 (`192.168.1.101`) & PC2 (`192.168.1.102`)**：
    - `tunakvm-daemon.exe` = `212c95530e08d03f204b5202cf383d5ee3028b11cc313b6569b8819dd2c4b9a5`
    - `tunakvm-desktop-ui.exe` = `a8451470dad9e25f3bff07ba3f0bbcca20fd5296725a67aed740eb5af7bf6856`
    - `tunakvm-cli.exe` = `14dbb219bd5d10cb1006dfde0037de7a84ad001e2a4b0f1d2e0d2ad2b5061634`
    - `tunakvm-helper.exe` = `46ca75024652ac84f50189d734f880f58cdbddce5c3d09ebe8a326af7ec73a51`
  - **Apple Silicon Mac (`192.168.1.103`)**：
    - `/Applications/TunaKVM.app/Contents/MacOS/tunakvm-desktop-ui` = `334c640d148e7368f5d5dfacec7ef40a1eb89f0fb27a36195ed77ff6c372344f`
    - `tunakvm-daemon` = `46d4830d6839226614a6907ca9e337f14b2eae6e6efb3cf1f4857740f5db8bf7`
    - `tunakvm-macos-bridge` = `2819ccbcbe6bf1d8310964709045803c619de4d1154bf7556f535784eacb0a99`
  - **Android 平板 (`<ANDROID_SERIAL>`)**：
    - `org.tunakvm.bridge` `0.0.3-rescue1` (`versionCode=209`) = `e4b9b07d8dce51c0199ee22214c91666abf4d390c37b448009c7d08144df3874`

| 验收项 | 设备 | 实机验证结果 | 结论 |
|---|---|---|---|
| **Windows 150% DPI 紧凑顶栏 + 三端绿灯在线** | PC2 (`192.168.1.102`) | 原生截图 `verify_final_pc2.png`：五颗胶囊（含「输入: 本机」）完整无裁切；PC1 (`1.7ms`) 与 Mac (`4.9ms`) 均显示绿色在线；`"auto_edge_switch": true` 字段生效 | **PASS** |
| **Mac 固定 IPC、零 `os error 48`、零 EOF** | Mac (`192.168.1.103`) | `~/Library/Application Support/TunaKVM/run/daemon.sock` 正常建立；`tunakvm-cli status` 毫秒返回完整 JSON；二次 `open -a /Applications/TunaKVM.app` 后 daemon 实例数仍为 `1` | **PASS** |
| **Mac ↔ PC1 & PC2 三端全互联** | Mac ↔ PC1 / PC2 | Mac 自动连通 `Windows-PC1` (`5.6ms`) 与 `Windows-PC2` (`4.9ms`)，真实主机名同步正常 | **PASS** |
| **Mac TCC 权限提示（如实记录）** | Mac (`192.168.1.103`) | 因 Mac 本机 Keychain 尚无 Developer ID / 本地代码签名证书，本次为 ad-hoc 密封签名，重编后 `input.uipi_blocked: true`，需用户在「系统设置 -> 隐私与安全性 -> 辅助功能/输入监控」重新勾选一次 `TunaKVM.app`（脚本已支持自动识别 `"TunaKVM Local Signing"` 持久证书） | **USER ACTION REQUIRED** |
| **Android 平板动态版本号** | Android 平板 | `verify_pad_01_main.png` 左上角动态显示 `v0.0.3-rescue1`（彻底消除 `v0.0.3-dev-alpha2` 硬编码） | **PASS** |
| **Android 平板无线触控板控制 PC1** | Android 平板 → PC1 | `verify_pad_04_touchpad_ok.png` 显示 **`触控板已连接 · Windows-PC1`**；ADB 真实滑动触控板 + 点击左键后，PC1 `controlled_by` 为Android 平板且 **`injected_events = 66`**（零卡键、零 UIPI 阻断） | **PASS** |
| **Android 平板镜像主屏不自动弹软键盘** | Android 平板 | `verify_pad_03_mirror_no_ime.png` 实证进入 `DisplaySessionActivity` 干干净净，无任何软键盘弹出遮挡 | **PASS** |
