# 第一批输入联调 · 两台 Windows 和一台 Android

目标是检验切换、输入延迟、故障恢复和 RustDesk 共存。剪贴板、声音、开机自启留到下一批。下表均待实机记录。

## 准备

1. A、B 同步解压同一份 Windows x64 包到各自可写的新目录。保留原安装，备份 %APPDATA%\TunaKVM。此包新编译 daemon、helper、CLI，沿用 v0.0.3 的桌面 UI、模板及 Opus。退出旧托盘程序及 daemon，确保只有一个实例。首次配置时先用包内 UI 完成配对和屏幕方向设置，再从托盘退出。调试期间避免 UI 重启 daemon，启动脚本不会自动杀进程。
2. 在两台机器的普通交互桌面双击 Start-Input-Debug.cmd。确认 logs 下 JSONL 有 debug_watchdog_armed。计时自进程启动开始，120 秒后强制归还并禁用输入，进程仍在，需重启进程才能继续。先保证有本机物理键盘和人员，实测逃生后再做远程测试。每次只做一项故障测试。
3. 在包目录打开 PowerShell，执行 `.\tunakvm-cli.exe status`、`.\tunakvm-cli.exe topology` 记录连接、peer ID 和边缘。可用 `.\tunakvm-cli.exe switch <peer_id>` 指定目标（替换整个占位符），`.\tunakvm-cli.exe release` 请求归还。**物理 Ctrl+Alt+F12** 在本机直接逃生，RustDesk 合成按键不能代替。若需重新启动，先在本机退出调试进程，确认不再运行。
4. 平板安装 TunaKVM-Input-Android-debug.apk（ARM64 或 x86_64），应用名 TunaKVM Input Debug。可与正式版并存，调试包独立存储。停止旧版控制会话，在调试版重新配对，进入「权限与设置」给调试版开启无障碍，选择 A，开启「电脑控制本机」，保持页面在前台。测试完成后可撤销调试版授权。
5. 长测时在两台电脑各自的 PowerShell 运行下列命令，替代双击脚本。快速验证看门狗时将 1800 改成 10。启动前确保旧实例已退出。

```powershell
New-Item -ItemType Directory -Force logs | Out-Null
$run = "logs\$env:COMPUTERNAME-$(Get-Date -Format yyyyMMdd-HHmmss)"
$env:RUST_LOG = "info"
.\tunakvm-daemon.exe --config "$env:APPDATA\TunaKVM\config.toml" --debug-watchdog-secs 1800 1> "$run.jsonl" 2> "$run.stderr.txt"
```

## 实机验收

每项记录方向、时间、是否通过、最长恢复耗时和异常现象。建议手机慢动作同框拍摄断开动作和本机连续移动，按帧数除以帧率计时。故障注入前确认看门狗剩余时间足够。A、B 交换角色复测。

|用例|动作|通过标准|
|---|---|---|
|01 确认与静止|A 切 B，停手 10 秒再输入。再对无新能力的旧客户端发起切换|新端确认后才限制光标，静止不回弹。旧端拒绝独占，本机可操作|
|02 逃生与定时|远端拖动时用控制端物理 Ctrl+Alt+F12。另起一轮等待 10 秒看门狗|立即可在本机点击打字，无拖动残留。计时到期即使对端正常也归还，重启前无法再切出|
|03 高回报率|500/1000 Hz 各快速绕圈、甩鼠、滚轮、点击拖放，连续操控 20 分钟|无明显粘滞、停手后追赶、丢抬键或点击错序。记录 slow_hook 峰值及频次|
|04 回边与拓扑|不同 DPI、副屏负坐标，切入后先向内再沿配置回边向外推。切换分辨率、断开副屏再试|落点、抖动和非回边均不误返。实际回边可退出，丢屏时可恢复，不跳到失效屏|
|05 网络故障|按住 Ctrl 或 Shift 并拖动，分别拔网线、断 Wi-Fi、结束对端 daemon，各重复 5 次|控制端 1 秒内能自由移动点击，放开后两端打字无修饰键残留。重连不自动重放旧输入|
|06 进程异常|分别在控制端和受控端用任务管理器结束 daemon，保留 helper|本机解锁，另一端在 1 秒内停止独占或释放按键。核对 helper 日志，重启后可重新申请|
|07 桌面切换|受控端 Win+L、触发 UAC 安全桌面，再解锁或取消。控制端重复|失去注入条件时归还，安全桌面不注入，回桌面需重新申请。锁屏期间只计另一台可操作的桌面|
|08 RustDesk|分别接管 A、B，对比未启动、空闲、仅被控、主动跨屏四种状态。远程贴边、拖动、输入 Ctrl/Alt/Shift/Win 组合键|远程事件可用，不触发跨屏或累计成 KVM 位移。主动捕获时第三方注入可打断捕获。空闲无低级 Hook。记录 RustDesk 版本及是否使用虚拟 HID|
|09 平板受控|A 切平板，移动、点击、滑动、回边。再分别按 Home、锁屏、关闭无障碍、断网|有有效前台和无障碍才允许独占，退出后 A 在 1 秒内恢复。重新进入前台后重新申请。文本键只在受支持编辑器测试|
|10 平板反控|平板触控板控制 A，点击拖动后切后台，再重连|确认前不发输入，退出无残留按下状态，重连不能沿用上一轮确认|

## 日志与复现

- 两台 Windows 分别保留 logs 下对应的 jsonl 和 stderr.txt。启动失败或进程异常时同时检查配置中 identity_dir 目录内的 *.watchdog.log。只提供相关日志，勿发送身份目录、证书或密钥。
- 日志顺序看 focus_pending、input_hooks、focus_granted，失效看 input_release、native_input_revoked 的 reason 及 input_cleanup_retry。缺能力看 input_refused。slow_hook 记录超过 1000 微秒的回调自身耗时峰值。injected_bypass 按秒汇总已挂钩时放行的第三方事件，空闲卸钩时无计数属正常。虚拟 HID 若由系统报告为物理设备，不能单靠注入标志判别。
- Android 打开调试版后在已授权 ADB 的电脑上执行下列 PowerShell 命令。复现后 Ctrl+C 停止。重启应用需重新获取 PID。同步记录电脑时间、平板页面和事件计数。

```powershell
adb devices
$appPid = (adb shell pidof -s org.tunakvm.bridge.inputdebug).Trim()
adb logcat -v threadtime --pid=$appPid > android-input.txt
```

反馈时附用例编号、角色、系统版本、鼠标回报率、拓扑、复现时间与相关日志片段，隐去设备标识和网络地址。若本机无法恢复，停止后续用例，记录物理逃生、看门狗和终止进程分别是否有效。

## 在当前 Linux 工作区重建

使用工作区已准备的 .toolchain、离线 Cargo/Gradle 缓存和 releases/v0.0.3 原包。依次执行 bash scripts/build_input_windows.sh、bash scripts/build_input_android.sh、bash scripts/package_input_debug.sh。输出及 SHA256SUMS.txt 位于 artifacts/input-batch1。macOS 只执行 bash scripts/check_input_macos.sh 做 Rust 目标检查。
