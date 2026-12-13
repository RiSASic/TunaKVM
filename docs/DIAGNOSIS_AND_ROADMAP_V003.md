# TunaKVM 问题复现诊断报告与 v0.0.3 架构改进规划

> 本文档为只读复现与系统化规划报告，**尚未修改任何业务代码**。所有根因均已通过 Apple Silicon Mac（`192.168.1.103`）、Android 平板（`<ANDROID_SERIAL>`）与源码逐行取证确认。

---

## 一、故障复现与根因定位

### 1. macOS 安装提示 `“TunaKVM.app”已损坏，无法打开。你应该将它移到废纸篓`

#### 复现证据（实测于 Apple Silicon Mac `192.168.1.103`）
执行 `codesign --verify --deep --strict --verbose=4 /Applications/TunaKVM.app` 与 `codesign -dvvv` 得到直接报错：
```text
/Applications/TunaKVM.app: code has no resources but signature indicates they must be present
Identifier=tunakvm_desktop_ui-b03d76ea3e37dec2
CodeDirectory v=20400 ... flags=0x20002(adhoc,linker-signed)
Info.plist=not bound
TeamIdentifier=not set
Sealed Resources=none
```
同时检查 `/Applications/TunaKVM.app/Contents/Resources/` 发现混入了 4 个 Windows 二进制文件：
- `tunakvm-daemon.exe`（5.6 MB）
- `tunakvm-cli.exe`（2.8 MB）
- `tunakvm-helper.exe`（938 KB）
- `opus.dll`（449 KB）

#### 根因分析（三层叠加）
1. **缺少 App Bundle 密封重签**：`scripts/build_macos_dmg.sh` 第 4 步将 `tunakvm-daemon`、`tunakvm-cli`、`tunakvm-macos-displayd`、`tunakvm-macos-bridge` 复制进 `Contents/Resources/` 后，**从未执行 `codesign --force --deep --sign ...`**。Bundle 只有编译链接阶段遗留的 `linker-signed` 签名，没有 `Contents/_CodeSignature/CodeResources`，被 macOS 判定为签名结构损坏。
2. **浏览器下载自带隔离属性（`com.apple.quarantine`）**：用户从 GitHub 下载 `.dmg` 安装后，macOS 14/15/26 的 Gatekeeper 对带有 `com.apple.quarantine` 且无有效密封签名（或未 Apple Developer ID 公证）的 Apple Silicon App 会直接弹出**“已损坏，无法打开”**的误导性提示。
3. **Tauri 配置浅合并污染资源目录**：`tauri.conf.json` 中的 `bundle.resources` 映射表与 `tauri.macos.conf.json` 合并后，把 Windows `.exe` / `.dll` 也打进了 macOS App 包。

#### 修复方案
1. 在 `scripts/build_macos_dmg.sh` 中：
   - 打包前隔离或清除 `Contents/Resources/*.exe` 与 `*.dll`，确保 macOS 包纯净（体积减少约 10MB）。
   - 在注入完 4 个 macOS 二进制后，先逐个签名内部辅助二进制，再对整个 `TunaKVM.app` 执行完整 Bundle 签名：
     - 若配置了 Apple Developer ID 环境变量（`APPLE_SIGNING_IDENTITY`、`APPLE_NOTARY_PROFILE`），执行 `--options runtime --timestamp` 正式签名 + `xcrun notarytool submit --wait` 公证 + `xcrun stapler staple`（彻底消除所有 Gatekeeper 弹窗）。
     - 若开源环境暂无付费 Apple Developer ID，执行 `codesign --force --deep --sign - --identifier io.tunakvm.desktop "$APP_BUNDLE"` 生成合法的 `CodeResources` 密封签名，通过 `codesign --verify --deep --strict` 校验，并在 DMG 根目录附带清晰的《macOS 首次打开说明》（一键命令 `xattr -dr com.apple.quarantine /Applications/TunaKVM.app`）。

---

### 2. Android 推流后闪退

#### 复现证据（抓取自Android 平板 `dumpsys dropbox --print data_app_crash`）
```text
Package: org.tunakvm.bridge v202 (0.0.2)
java.lang.IllegalStateException: input focus has been released; explicitly request it again
    at org.tunakvm.bridge.NativeBridge.sendInput(Native Method)
    at org.tunakvm.bridge.DisplaySessionActivity.send(DisplaySessionActivity.kt:194)
    at org.tunakvm.bridge.DisplaySessionActivity$DisplayInputSurface.onTouchEvent(DisplaySessionActivity.kt:490)
```

#### 根因分析
1. **UI 主线程未捕获 JNI 异常（直接导致闪退）**：
   - `crates/tunakvm-android-ffi/src/android.rs:173` 中，当 `client.input_gate == false`（例如推流中断、连接瞬断重连、或电脑端下发 `force_release_all_keys` / `exit_takeover` 释放焦点）时，`NativeBridge.sendInput` 会主动向 JVM 抛出 `IllegalStateException`。
   - 但 `DisplaySessionActivity.kt:194` 的 `send()`（以及 `RemoteTouchpadActivity.kt:247` 的 `sendFrame()`）**没有任何 `try / catch` 或 `runCatching`**！用户手指只要在焦点释放或刚连上尚未推流时触碰屏幕，UI 主线程立刻因未捕获异常崩溃退回桌面。
2. **输入焦点状态与 UI 脱节**：
   - 收到 `input.released` 或 `disconnected` 事件后，Kotlin 侧没有记录 `inputActive = false`，也没有提供自动或一键重新请求输入焦点（`NativeBridge.requestInputFocus(client, true)`）的机制。
3. **MediaCodec 解码链路防呆不足**：
   - `DisplaySessionActivity.kt` 中 `onVideoFrame` 在收到首帧非关键帧、或 `buffer.remaining() > input.remaining()` 时静默 `return` 且未上报状态，遇到设备硬解器不兼容 HEVC 时需要确保自动回退到 H.264 并向主机回报解码错误。

#### 修复方案
1. **JNI 层与 Kotlin 层双重兜底**：
   - `NativeBridge.sendInput` 在 `input_gate == false` 或通道满时返回 `false`（不再抛致命 `IllegalStateException` 炸掉 UI 主线程），仅对非法 JSON 帧抛参数异常。
   - `DisplaySessionActivity.send()` 与 `RemoteTouchpadActivity.sendFrame()` 全部包裹 `runCatching`，绝不允许任何输入调用导致闪退。
   - 当用户触摸画布且当前已连接但 `input_gate == false` 时，自动调用 `NativeBridge.requestInputFocus(client, true)` 重新申请焦点。
2. **解码器容错与指标回显**：
   - 解码器初始化失败或解码异常时自动降级（HEVC → H.264 / 软解）并在顶部状态条显示真实解码状态（编码格式、分辨率、已渲染帧数 FPS）。

---

### 3. 电脑端报错 `停止屏幕推流失败 RPC[-32000]: unknown display`

#### 根因分析（源码位置：`crates/tunakvm-core/src/modules/video.rs`）
1. 当 Android 端闪退导致 QUIC 断开时，电脑端守护进程自动执行 `reclaim_video_peer(peer)`（`video.rs:170-199`），**立即销毁了分配给该平板的虚拟扩展屏**（`service.destroy_display` + `matrix.reclaim_peer`）。
2. 桌面端 UI（`DisplayMatrixPanel.tsx`）的 `displayMatrix` 状态仍停留在旧快照，用户点击「停止推流」后发送 `display.stream.stop`。
3. 后端 `display_matrix_rpc`（`video.rs:255-259`）先执行 `enumerate_displays().find(|d| d.display_id == id).context("unknown display")?`，发现该虚拟屏已被销毁，直接返回 `RPC[-32000]: unknown display`。

#### 修复方案
1. **使 `display.stream.stop` 与 `display.destroy` 幂等**：在 `video.rs` 中，若 `display.stream.stop` 对应的 `display_id` 已不存在或已停止推流，先清理可能残留的 `active` session，然后直接返回最新的 `matrix.list()`，不再抛出 `unknown display`。
2. **前端自动同步刷新**：在 `useTunaKvmStore.ts` 中，当 `peers` 列表变化（设备上下线）或 `stopDisplayStream` 返回时，自动刷新 `displayMatrix`，避免界面残留幽灵虚拟屏。

---

### 4. 为什么 Android 连上直接黑屏？

#### 根因分析
1. **单向被动等待架构**：目前点击「平板扩展屏/接管」进入 `DisplaySessionActivity` 后，Android 只建立了 QUIC 控制连接并铺满一块纯黑 `SurfaceView`，**不会主动向电脑请求开启扩展屏或镜像推流**；必须用户再回到电脑上手动“创建虚拟屏 → 分配给平板 → 点击开始推流”，平板才会有画面。在此之前，用户看到的永远是一块黑屏。
2. **缺少连接态/待推流态可视化引导界面**：无画面时没有遮罩引导卡片，无法区分「正在握手」「已连上等待推流」「已推流但解码失败」三种状态。

#### 修复方案
1. **增加待推流引导层**：连接成功但尚未收到首帧画面前，在 `SurfaceView` 上层展示半透明清晰引导页，显示连接状态、主机名、以及**两个一键主动操作按钮**：
   - 「一键开启无线扩展屏」（Android 主动发 `module_request: display.quick_extend` 给主机，主机自动创建适配平板分辨率的虚拟屏并立刻开始推流！）
   - 「一键镜像/接管电脑主屏」（Android 主动发 `module_request: display.quick_mirror` 给主机，直接推流主机主屏！）
2. 收到首帧渲染成功（`rendered > 0`）后自动隐藏引导层，画面无缝呈现。

---

## 二、TunaKVM Android 四大工作模式产品与技术架构规划

针对你提出的四种真实使用场景，我们将 Android 端从原先含糊的两个入口重构为**四大清晰、独立的专业工作模式**，用户连接电脑后可自由选择或一键切换：

| 工作模式 | 角色定位 | 数据流方向 | 核心交互与特性 |
| :--- | :--- | :--- | :--- |
| **模式 1：无线扩展屏 / 镜像屏** | 平板/手机作为电脑的副屏 | 电脑视频/音频 → 安卓；安卓触控/键鼠 → 电脑 | 支持平板端一键主动拉起扩展屏或镜像屏；自动适配平板分辨率/横竖屏；H.264/HEVC 硬解；待推流清晰引导（告别黑屏）。 |
| **模式 2：远程触控板 / 遥控器** | 手机/平板作为电脑的无线键鼠 | 安卓手势/按键/文本 → 电脑 | 全屏多指触控板（单指移动/点击、双指滚动/右键、三指切窗）、常用修饰键与功能键栏、中/日/英 IME 文本直传、可选同步听电脑声音。 |
| **模式 3：无线数位屏 / 手写板** | 平板作为电脑的压感数位屏或数位板 | 可选「带画面数位屏」或「纯黑省电数位板」；手写笔 → 电脑 | 完整上报 `INPUT_PEN`（归一化坐标、压感 `pressure`、倾角 `tilt_x/tilt_y`、悬停 `hover`、笔身侧键、橡皮擦、硬件防误触 `palm_rejection`）；侧边可折叠快捷画笔快捷键条（撤销/重做/画笔/橡皮/缩放）。 |
| **模式 4：独立实体设备（电脑键鼠控制安卓）** | 平板/手机作为独立主机放桌面旁，**电脑鼠标滑过屏幕边缘直接控制安卓** | 电脑键鼠/剪贴板/音频 → 安卓 | 将安卓平板纳入电脑的**多屏边缘拼接拓扑**（拖放到电脑左/右/上/下）；鼠标滑过蓝线即切到安卓屏幕出现本地光标，电脑键盘直接打字/快捷键控制安卓应用，剪贴板双向无缝同步，`Ctrl+Alt+F12` 一键收回！ |

---

### 重点技术方案：模式 4（电脑键鼠控制安卓平板/手机）如何落地？

在无 root 安卓设备上，如何实现电脑键鼠控制平板？我们对比了 3 种主流技术路径并推荐**分层渐进方案**：

| 方案 | 原理 | 延迟与体验 | 权限/依赖要求 | 适用场景 |
| :--- | :--- | :--- | :--- | :--- |
| **方案 A（首选，高阶无感体验）：Shizuku / 无线 ADB 本地输入守护** | 通过 Android 系统 `InputManager.injectInputEvent` 注入真实 `MotionEvent` + `KeyEvent`，配合透明系统悬浮光标层（`TYPE_APPLICATION_OVERLAY`）渲染丝滑鼠标指针 | **极低延迟（<10ms）**，支持真实鼠标悬停、右键返回、滚轮、全键盘快捷键、任意应用/游戏全兼容 | 需开启一次 Shizuku 或无线调试（无需 root、无需蓝牙配对） | 平板常驻桌面副设备，追求媲美物理键鼠的完美体验 |
| **方案 B（零依赖兜底）：Android AccessibilityService（无障碍服务）** | 启用 TunaKVM 无障碍服务 + 悬浮光标，利用 `dispatchGesture` 模拟点击/拖拽/滑动，利用 `GLOBAL_ACTION_*` 实现返回/主页/多任务，配合 IME 服务输入文字 | 中等延迟（点击/滑动可靠，不支持原生鼠标悬停与部分游戏） | 仅需用户在系统设置勾选一次无障碍权限，**纯局域网零额外工具** | 任何未开 Shizuku/ADB 的普通手机和平板 |
| **方案 C（未来增强）：Bluetooth HID Device Profile** | 电脑或安卓通过蓝牙模拟标准物理鼠标键盘（`BluetoothHidDevice`） | 系统级原生物理外设体验，原生自带安卓系统黑色鼠标指针 | 需额外蓝牙配对且受限于蓝牙带宽（无法传剪贴板/音频） | 可作为纯外设补充通道 |

#### 推荐的 Mode 4 工程实现架构
1. **协议层零破坏扩展**：
   - 在 `Capabilities.roles` 中，Android 端除 `DisplaySink` / `InputSource` 外，当用户开启「独立实体设备模式」时同步宣告 `InputTarget`（可接收远端键鼠输入）能力，并上报平板分辨率与屏幕方向给主机。
   - 电脑端 `ConsoleView` 拓扑画布中，该平板像另一台电脑一样显示在拼接画布上，可拖拽到主机的**左 / 右 / 上 / 下**边缘！
   - 鼠标滑过边缘后，主机通过现有 `Control::UnifiedInput` / `Control::Key` 通道将相对鼠标位移（`dx, dy`）、滚轮、按键事件实时发给 Android！
2. **Android 端双引擎输入接收器（`AndroidInputReceiver`）**：
   - 维护本地虚拟光标坐标 `(cursorX, cursorY)` 与系统悬浮光标视图（仅 16×24dp 极轻量叠加层，不拦截触摸）。
   - **引擎 1（无障碍服务兜底，开箱可用）**：开箱即可实现光标移动、左键点击、长按拖拽、双指/滚轮滚动、右键返回、中键主页、Ctrl+C/V 双向剪贴板同步！
   - **引擎 2（Shizuku 增强，自动探测）**：检测到 Shizuku 授权后自动无缝切换至系统级 `InputManager` 注入，获得原生全键盘与任意应用/游戏 100% 兼容体验。
3. **剪贴板与音频联动**：
   - 鼠标滑到平板后，电脑 `Ctrl+C` 复制的文字/图片自动同步到安卓剪贴板；平板复制的内容也自动同步回电脑；可选把平板声音回传到电脑耳机（或电脑声音投到平板扬声器）。

---

## 三、建议分阶段实施路线（待你确认后执行）

### 第一阶段（P0 立即止血，快速交付 v0.0.3-rc1）
1. **修复 macOS 签名与打包**：清理 macOS 包内误混的 Windows `.exe`/`.dll`，在 `build_macos_dmg.sh` 增加完整 `codesign --force --deep` 密封签名与校验，并在 DMG 内附带首次打开说明。
2. **彻底修复 Android 推流闪退与 `unknown display`**：
   - `NativeBridge.sendInput` 改为返回布尔值不抛致命异常，Kotlin 所有 `send()` 加异常保护与自动重请焦点。
   - `video.rs` 中 `display.stream.stop` / `display.destroy` 改为幂等操作，前端在节点断线时自动同步 `displayMatrix`。
3. **消除 Android 黑屏，支持一键主动拉起扩展屏/镜像屏**：
   - 为 `DisplaySessionActivity` 增加待推流引导层 + 「一键开启扩展屏」「一键镜像主屏」主动协商按钮。
   - 实机在Android 平板 ↔ Windows `192.168.1.101` 上实测推流稳定不闪退、画面正常显示、停止推流无报错。

### 第二阶段（P1 完整重构 Android 四大工作模式）
1. 重构 Android 主会话入口为清晰的四模式选择器：**扩展屏/镜像屏** · **远程触控板** · **无线数位屏** · **独立实体设备（电脑键鼠控平板）**。
2. 落地模式 4（独立实体设备）：
   - 实现 Android `TunaKvmInputAccessibilityService` + 悬浮光标层（零 root 开箱可用）+ Shizuku 增强通道。
   - 电脑端 `ConsoleView` 拓扑支持将开启模式 4 的安卓设备拖放到左/右/上/下边缘，实现鼠标滑过去直接控制安卓平板 + 双向剪贴板 + `Ctrl+Alt+F12` 紧急收回。
3. 全平台构建打包与四机实测验证后正式发布 `v0.0.3`。
