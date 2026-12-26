# TunaKVM Windows 服务部署与验收

2026-12-26 · 开发验证版。尚未完成 Windows 实机验收，暂不分发给日常用户。不要用旧安装器替代本轮构建。

## 运行方式

- TunaKVM 服务由 SCM 以 LocalSystem 自动启动，只管理物理控制台 Worker。Session 0 不读取配对配置，不监听网络，不注入输入。
- 用户登录后，服务用 WTSQueryUserToken 获取该会话用户令牌并创建用户环境，调用 CreateProcessAsUserW 启动隐藏 Worker。首次登录前没有联网 Worker。切换用户时，旧 Worker 检测服务 PID 和控制台变化并退出。超时则只终止服务持有句柄的进程。Worker 异常退出后等待 1 至 30 秒重试。
- 托盘通过既有本地 SID 限制管道访问 Worker。服务已注册时，退出托盘保留后台，不会自动起第二个进程。未注册时仍支持原来的独立用户进程。
- 普通桌面使用专用输入线程。只对零投递、目标权限允许、输入代次未变的操作再试一次，部分成功不重放。锁屏、UAC 安全桌面和高权限目标须本机处理。输入恢复后重新请求焦点。紧急收回和崩溃清理分别由注入线程和隔离的恢复线程执行。
- 用户配置保存在 `%ProgramData%\TunaKVM\users\<SID>`。配置含中央服务器令牌，禁止跨账号复制。未迁移的账户继续读取自己的 AppData。每个账户须独立登录、配对。服务日志在 `%ProgramData%\TunaKVM\logs`，已迁移用户的 Worker 诊断日志在其下的 SID 子目录。服务按天保留 7 份，Worker 保留 5 份。

## Windows x64 构建

仓库根目录执行。需 VS 2022 C++ 工具和 Windows SDK、Rust 1.94 或兼容更新版 MSVC、Node/npm、Tauri CLI 2、NSIS。先确认 Tauri resources 有本项目使用的 x64 opus.dll、OPUS_COPYING.txt 和 default_node.toml。构建后必须替换三个旧后端文件。

```powershell
$ErrorActionPreference = 'Stop'
rustup target add x86_64-pc-windows-msvc
cargo build --locked --release --target x86_64-pc-windows-msvc -p tunakvm-daemon -p tunakvm-helper -p tunakvm-cli -p tunakvm-server
if ($LASTEXITCODE) { throw 'Backend build failed' }
$bin = Resolve-Path target\x86_64-pc-windows-msvc\release
$env:TUNAKVM_SERVER = Join-Path $bin tunakvm-server.exe
cargo test --locked --workspace -- --include-ignored
if ($LASTEXITCODE) { throw 'Tests failed' }
foreach ($name in 'tunakvm-daemon.exe','tunakvm-cli.exe','tunakvm-helper.exe') {
    Copy-Item (Join-Path $bin $name) apps\desktop-ui\src-tauri\resources -Force
}
Push-Location apps\desktop-ui
try {
    npm ci
    if ($LASTEXITCODE) { throw 'npm ci failed' }
    npm run build
    if ($LASTEXITCODE) { throw 'Frontend build failed' }
    npm run tauri -- build --bundles nsis --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE) { throw 'NSIS build failed' }
} finally { Pop-Location }
```

安装器输出目录为 `apps\desktop-ui\src-tauri\target\x86_64-pc-windows-msvc\release\bundle\nsis`。先在隔离 Windows 测试机完成签名、安装和验证。安装目录必须位于 Program Files 且普通用户无写权限。NSIS 当前不自动注册、移除服务。

## 首次迁移

以下命令从仓库根目录执行。使用拥有原配对的同一 Windows 账户，管理员步骤用该账户的提升令牌。脚本适用 Windows PowerShell 5.1 和默认的 .identity 布局。如为新机器，先打开桌面程序完成一次初始化和配对。然后退出托盘和后台。对自定义路径、非管理员账号或既有未知权限的 ProgramData 目录先人工审核，禁止覆盖原身份。

1. 管理员 PowerShell 创建受保护目录。若已有不明目录或 ACL 校验失败，停止部署。

```powershell
.\scripts\provision_windows_service.ps1
```

2. 普通 PowerShell 复制配置、证书、身份及拓扑，逐文件校验 SHA-256 后才写入 profile.ready。原目录保留用于回退。

```powershell
.\scripts\migrate_windows_profile.ps1
```

3. 管理员 PowerShell 注册并启动，实际安装路径不同时修改第一行。禁止手动运行内部 --worker。

```powershell
$exe = "$env:ProgramFiles\TunaKVM\tunakvm-daemon.exe"
& $exe --install-service
if ($LASTEXITCODE) { throw 'Service registration failed' }
& $exe --start-service
if ($LASTEXITCODE) { throw 'Service start failed' }
Get-CimInstance Win32_Service -Filter "Name='TunaKVM'" | Select-Object State,StartMode,StartName,PathName
Get-Process tunakvm-daemon -IncludeUserName | Select-Object Id,SessionId,UserName
```

## 管理员停止和卸载

先退出托盘。升级或卸载应用前必须先停止和删除服务。只需临时停止时执行前两行，恢复时执行 `& $exe --start-service`。

```powershell
$exe = "$env:ProgramFiles\TunaKVM\tunakvm-daemon.exe"
& $exe --stop-service
if ($LASTEXITCODE) { throw 'Service stop failed' }
& $exe --uninstall-service
if ($LASTEXITCODE) { throw 'Service deletion failed' }
Get-Service TunaKVM -ErrorAction SilentlyContinue
```

卸载服务保留配置、诊断和迁移标记。新版独立进程仍用已迁移目录，旧版仅识别原 AppData。回退前必须对照最近的配对撤销和配置变化，避免重新启用旧信任。

## 发布验收清单

- [ ] 注册路径、签名和 ACL 正确，服务 Auto / LocalSystem，登录前仅 Session 0 一个服务进程。无 UI 冷启动后确认正常登录用户的 Worker、日志和中央服务器在线。
- [ ] 对比迁移前后设备指纹、服务器组、两台 PC、边缘、入口显示器与证书。其他普通用户无法读取本账户私有文件。
- [ ] 多次退出和打开托盘均无第二个 Worker。重启后台、增加或移除配对后核对实际在线列表。
- [ ] 终止测试 Worker，确认旧管道、端口和按键释放，服务恢复且只出现一个新 Worker。连续失败有退避和退出码。
- [ ] A → B → A 切换及注销、断开、重连，确认会话、PID、DPAPI 与网络身份一致。没有登录账户时无 Worker。
- [ ] 本地触发锁屏及 UAC。保护期间不注入，不报告可用。解锁或关闭提示后重新取得焦点，确认旧输入不回放，无粘键，紧急释放可用。
- [ ] 两台 PC 和 Mac 逐向测跨屏、热插拔、剪贴板文件、音视频、USB、断网恢复及退出清理。macOS 逐项撤销并重授，独立验证麦克风实际采音和屏幕实际取帧。
- [ ] Android 真机实测解绑、重绑、旋转、拖拽、输入法、音视频。检查退出后无悬浮残留。
- [ ] 验证停止、重启、卸载、回退和重启系统，检查无残余服务、Worker 或测试任务。完成安装包签名与哈希复核后再发布。
