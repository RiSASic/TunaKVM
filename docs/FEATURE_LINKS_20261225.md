# 联合预览版功能链路核查

这里的 42 项来自离线设计稿，不等于 42 项端到端验收。下表按生产代码入口列出核对范围、已有测试与仍需验证的部分。实测结果另记于文末。没有模拟用户操作锁屏、提权、录音、拍照或插拔真实存储设备。

入口路径简写沿用仓库目录。React 组件位于 apps/desktop-ui/src，Tauri 位于 apps/desktop-ui/src-tauri/src。Android Activity 位于 platforms/android/native-bridge/app/src/main/java/org/tunakvm/bridge。Rust 模块分别位于 crates/tunakvm-android-ffi/src、crates/tunakvm-core/src、crates/tunakvm-platform/src。

| # | 功能 | 生产调用链与检查结论 | 尚需确认 |
|---|---|---|---|
| 01 | 镜像主屏 | MainActivity → DisplaySessionActivity → requestHostStream → display.quick_mirror → quick_peer_stream → 物理屏捕获 | 实际首帧和解码 |
| 02 | 虚拟扩展屏 | display.quick_extend → start_mode_locked → create_display。接入选定尺寸与刷新率，保留驱动不支持时的规格回退 | 需真实创建、销毁和回边 |
| 03 | 全屏接管 | ConsoleView → mode.set → start_display → video.enter。断连由 reclaim_video_peer 清理 | 真实接管时延、结束后屏幕恢复 |
| 04 | 显示器矩阵 | DisplayMatrixPanel → display.enumerate/assign/resize/destroy，矩阵代次及断连隔离有测试 | DDC/CI 信号源、亮度、电源依赖显示器，未逐台验证 |
| 05 | 画质与延迟 | 旧版只更新本地文案。现经 JNI、QUIC 传帧率和目标码率，主机限帧并调用硬件编码器 set_bitrate | 编码器可拒绝，日志 encoder_bitrate_rejected。请求值不保证实际帧率 |
| 06 | 会话工具栏 | DisplaySessionActivity → sendInput / setAudio / requestHostStream | 分辨率切换、软键盘、组合键待实操。虚拟手柄 HID 仍未接入 |
| 07 | 键鼠跨屏 | Windows input/safety → runtime 租约 → InputFrame → 注入器。焦点断连及组合键有测试 | 真实热键、RustDesk 和截图叠层 |
| 08 | 无线触控板 | RemoteTouchpadActivity → FeatureSession → requestInputFocus → INPUT_POINTER | 手势、惯性与重入需手测 |
| 09 | 数位屏 | stylus → DisplaySessionActivity → INPUT_PEN → Windows input.rs | Windows Ink 压感与悬停 |
| 10 | 数位板 | pad → tabletOnlyBlackMode 跳过视频请求，沿用原生笔输入 | 非主屏与坐标映射 |
| 11 | 屏幕批注 | 旧自定义 MIME 被 JNI 拒绝。改为共享画布预览和独立焦点请求。保存的是画布 | 电脑端是独立窗口，未实现覆盖任意应用的透明矢量叠层 |
| 12 | 数位笔设置 | PenSettingsActivity → PenConfigStore → mapPressure → INPUT_PEN | 不同笔硬件与绘画应用 |
| 13 | 键位映射 | keyboard.mapping.get/set → runtime.key_mapping → 协议按键映射 | Mac 双向映射只做静态核查 |
| 14 | 摄像头共享 | CameraBridgeActivity → PreviewJpeg → sendCamera → 低优先级 QUIC 单向流 → camera.take → PreviewWindow | 预览长边最多 640，最多 8 帧/秒。无原生虚拟摄像头驱动。OBS 窗口采集转虚拟摄像头待验证 |
| 15 | 麦克风共享 | TouchpadAudio → sendAudioPcm → 流 2 → microphone_bridge。桌面麦克风与系统采集源切换已修正 | 命名管道仍需虚拟麦克风适配器，未验证会议应用录音 |
| 16 | 扬声器接收 | MediaBridgeManager → setAudio → AudioTrack，断线和代次改变清缓冲 | 休眠唤醒、蓝牙路由 |
| 17 | 系统声音 | MediaView → audio.set_transceiver → WASAPI → 音频数据报。独立采集重试 | 冷启动和热插拔 |
| 18 | 混音与路由 | 移除强制 mix 覆盖，focus 按当前控制关系同时筛收发，local 关闭接收，单机 gain/mute 经 audio.set-peer | 多设备听感，切换时短时残留 |
| 19 | 音频诊断 | WASAPI status → MediaView。改以各流实际缓冲、迟到、欠载和丢包替代复制总峰值 | 仅可用端点会返回完整指标 |
| 20 | 剪贴板同步 | OLE → ClipboardOffer → ReadAt，平板接收文本与 PNG，私有 Provider 只提供授权读 URI | Android 图片粘贴取决于目标应用。未实现平板任意格式双向同步 |
| 21 | 发送平板文本 | MainActivity 前台点击 → sendClipboard → UTF-16 → clipboard_ack | 后台不主动读取系统剪贴板 |
| 22 | 文件传输 | 平板系统文件选择器 → sendFile → 有界分块读取。已开始的文件保留两个历史代次，空闲 120 秒后拒绝继续读 | 单个本地可寻址文件。电脑到平板文件保存、目录批量传输尚未实现 |
| 23 | USB 外设 | usb.list → Windows USB 分类 → helper。过滤系统关键子树有测试 | 导入驱动、实际可共享类别 |
| 24 | 借用与归还 | usb.assign → usb.import → 独立 USB/IP 隧道。根据实际租约显示归属，允许归还，不再绑定当前选中设备 | 真实设备忙碌与安全弹出 |
| 25 | 外设授权 | usb.authorize 持久化前检查保护和归还。全局规则冲突返回明确错误 | 已借用时需先归还 |
| 26 | 配对新设备 | PairModal/HostStore → 配对请求 → 证书固定 | 本轮未更换配对 |
| 27 | 常用设备 | favorites 与 HostStore 读取、备注、选择、自动重连 | 平板调试包未见已配对主机证书 |
| 28 | 设备组 | DeviceGroupPanel → group.* → group_store。已有加入、审批、轮换测试 | 真实多端名单分发 |
| 29 | 中央服务器 | GroupServerPanel → group.server.* → server_client。独立运行停服恢复测试 | 实际公网中继未测 |
| 30 | 连接诊断 | discovery.diagnose、status、group.server.status。端点与心跳恢复有测试 | 弱网和运营商网络切换 |
| 31 | 场景切换 | 新 ScenePanel → scene.list/status/apply → scene_apply。热键从配置注册 | 尚需预先配置场景，未提供可视化编辑器 |
| 32 | 紧急返回 | Ctrl+Alt+F12 → Hook escape，托盘 release → release_locked | 物理逃生与安全桌面退让需实操 |
| 33 | 托盘快捷操作 | tray.rs → handle_menu_event → request_exit 或 daemon IPC | 本轮未中断旧会话测真实退出耗时 |
| 34 | 共享权限 | permissions.get 是平台状态。新增 sharing.init/set 管理键鼠、音频、剪贴板文件、USB 本机规则，叠加原组授权 | 视频及邀请仍按组授权。未新增单独视频排除清单 |
| 35 | 设备排除名单 | 前端串行提交 → 后台按设备检查。拒绝输入立即释放，剪贴板和 USB 分流校验 | 已写入本机的历史数据不能追溯撤销 |
| 36 | Windows 权限 | admin-preview 清单、PermissionsView 防火墙与平台状态 | 普通桌面可控范围仍受系统限制，安全桌面退让 |
| 37 | 平板权限 | MainActivity → 系统权限页与无障碍服务，前台服务按需启用 | 省电白名单和无障碍需用户授权 |
| 38 | Mac 权限 | open_macos_privacy_settings，原生接口静态核查与跨编译 | 不做 macOS 实机调试 |
| 39 | 外观与启动 | SettingsView → UI 偏好、set_autostart；恢复边缘开关并检查 IPC 成功 | 自启冷重启未测 |
| 40 | 后台服务 | Tauri DaemonManager → IPC 探测、启动、重启、停止 | 独立后台仍须实际 UI 崩溃测试 |
| 41 | 运行诊断 | SettingsView → getRecentLogs，后台 health 事件、音频状态 | 日志外发前仍需人工复核脱敏 |
| 42 | 版本与更新 | App、UpdateCheckCard → checkGithubUpdate → openExternalUrl | 检查并跳转下载，未实现自动覆盖安装和应用内回滚 |

## 可重复检查

运行 `python3 scripts/check_feature_links.py` 核对静态调用名，另运行 `cargo test --workspace --locked --offline` 和 Android 单测。调用名匹配不能验证参数语义。真实 QUIC 回环用 Rust Android 客户端和测试接收器验证字节、文件偏移、音频与剪贴板，不包含相机取景、真实剪贴板发布或设备驱动。

## 现场使用

两台电脑先从托盘完全退出旧进程，再运行桌面 TunaKVM Features 1225，按系统提示确认管理员启动。已运行的单实例会阻止启动新包。保留 TunaKVM Preview 和 Standard 入口，回退时先完全退出新版。平板使用 inputdebug 调试应用，正式版数据与调试版隔离。摄像头须在平板选好已配对电脑后主动点开始发送，电脑在媒体与外设选择平板并打开独立预览。OBS 窗口采集只选对应的 TunaKVM Preview 窗口。结束时主动停止平板发送和 OBS 虚拟摄像头。

## 2026-12-25 验证记录

- 工作区 cargo check、cargo test、另行指定 TUNAKVM_SERVER 的停服恢复测试通过，合计 77 项。Android 调试构建和 3 项 Kotlin 测试通过。APK 内两套 ABI 与编译产物一致。macOS 只做 aarch64-apple-darwin 的平台库和 daemon 条件编译。
- Windows 两台机器各运行最新核心库 31 项和平台库 18 项，均通过。Windows 上每台另有两项按条件跳过。服务端断线测试在 Linux 补跑，OLE 独占测试需要空白隔离剪贴板，未动用日常剪贴板。
- 前端 tsc、Vite、Tauri 管理员预览包编译通过。静态核对 32 个 Tauri 调用、56 个 IPC 方法和 19 个 JNI 声明。Chromium 模拟预览 IPC，检查 JPEG 显示和空帧清屏。未用模拟结果代替真实摄像头取景。
- 本机 dsh 桌面会话仅复核脱敏的合成用例。根据复核补测同长度源文件修改和撤权后读取缓存，两项均通过。文件检查依据长度和修改时间，不能保证检测元数据不变的改写。已在途字节与接收程序先前写入的数据不能保证撤销。
- Windows 双机已并排安装 524c4ed16fd8。通过 CLI 启动及快捷方式回读，未切换运行中的旧管理员会话。Android 2148c616b678 已安装于 inputdebug，校验 APK 哈希和本机设备证书，MainActivity 位于前台。没有导入正式包私有数据、自动配对或调用拍摄。
- 程序包位于 artifacts/features-1225，SHA256SUMS.txt 记录完整哈希。rollback.apk 仅供恢复本轮之前的安卓调试包。正式包不变。
