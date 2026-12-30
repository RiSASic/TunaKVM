# TunaKVM v0.1.1 安装与使用说明

所有安装包均可在 [GitHub Releases (`v0.1.1`)](https://github.com/RiSASic/TunaKVM/releases/tag/v0.1.1) 下载，并附带 `SHA256SUMS.txt` 校验文件（Linux/macOS 可执行 `sha256sum -c SHA256SUMS.txt` 或 `shasum -a 256 -c SHA256SUMS.txt` 核验）。

升级前退出应用和后台服务，备份配置与设备身份文件。建议所有桌面端同步升级，再配置[操作主机](v0.1.1/RELEASE_NOTES.md)。

## 1. Windows x64 (`TunaKVM-Windows-x64-v0.1.1.zip`)
- 平板释放控制后，可继续用本机键鼠切换到其他电脑。
1. 将压缩包解压到固定目录（如 `C:\Program Files\TunaKVM` 或 `D:\TunaKVM`）。
2. 普通用户模式：直接双击运行 `tunakvm-desktop-ui.exe`（自动拉起同目录 `tunakvm-daemon.exe`）。
3. 系统服务模式（Service + Worker 分离）：按 [docs/windows_service.md](../docs/windows_service.md) 依次执行包内附带的 `provision_windows_service.ps1`、`migrate_windows_profile.ps1` 与 `tunakvm-daemon.exe --install-service`。
4. 按 `Ctrl+Alt+F12` 可随时紧急收回本机键鼠控制，退出后无需重启即可再次控制对端。

## 2. macOS Apple Silicon (`TunaKVM-macOS-AppleSilicon-v0.1.1.dmg`)
- 恢复桌面边缘切换，支持跟随操作主机的布局。
1. 打开 DMG，将 `TunaKVM.app` 拖入右侧 `Applications`（应用程序）。
2. 若浏览器下载后系统提示无法验证开发者，可右键「打开」或在终端对已核对 SHA-256 的应用移除隔离属性：`xattr -dr com.apple.quarantine /Applications/TunaKVM.app`。
3. 首次运行请在 **「系统设置 → 隐私与安全性」** 中为 `TunaKVM.app` 开启 **辅助功能、输入监控、屏幕录制**（需要共享麦克风时开启 **麦克风**）。
4. 在应用内 USB 串口面板可刷新 `/dev/cu.usb*` 端口，指定波特率与对端发起授权并随时一键撤销。

## 3. Android 手机 (`TunaKVM-Android-Phone-v0.1.1.apk`)
- 数位板切到后台时释放控制，返回时自动重连。
1. 包名 `org.tunakvm.bridge`，直接安装 APK（支持从 `v0.0.3` 覆盖升级）。
2. 支持局域网 / 中央组网连接、数据线开启系统 USB 网络共享后的有线直连（无需 USB 调试），以及蓝牙 HID 触控板模式（Android 9+，Android 12+ 需授予附近设备权限）。

## 4. Android HD 平板 (`TunaKVM-Android-HD-v0.1.1.apk`)
- 数位板切到后台时释放控制，返回时自动重连。
1. 包名 `org.tunakvm.bridge.hd`，独立数据与授权，可与手机版并存安装。
2. 针对横屏大屏平板提供左侧导航栏与多列工具布局，支持无线/蓝牙触控板、USB 直连、远程镜像与压感数位屏。

**旧包名平板** 若原平板端包名是 `org.tunakvm.bridge`，请选择 `TunaKVM-Android-HD-LegacyID-v0.1.1.apk` 保留配对。此包会覆盖手机版。标准 HD 包名为 `org.tunakvm.bridge.hd`。签名不匹配请暂停安装，卸载会清除应用数据。

## 5. Linux x86_64 (`TunaKVM-Linux-amd64-v0.1.1.deb` / `TunaKVM-Linux-x86_64-v0.1.1.tar.gz`)
- 支持设置操作主机，管理已授权电脑的共享权限。
1. Debian / Ubuntu 系列推荐安装 `.deb`：
   ```bash
   sudo apt install ./TunaKVM-Linux-amd64-v0.1.1.deb
   ```
2. 其他发行版可解压 `TunaKVM-Linux-x86_64-v0.1.1.tar.gz`，运行桌面客户端、`tunakvm-daemon` 与 `tunakvm-cli`。
3. 使用 USB 串口共享时确认当前用户对 `/dev/ttyUSB*` 或 `/dev/ttyACM*` 拥有读写权限（如加入 `dialout` 用户组）。

## 6. 中央组网服务器 (`TunaKVM-Server-Linux-x86_64-v0.1.1` / `TunaKVM-Server-Deploy-v0.1.1.tar.gz`)
- Linux 主机一键部署：
  ```bash
  bash scripts/deploy_tunakvm_server.sh --group-name HomeStudio --systemd user
  ```
- 或将 `docs/AI_SERVER_DEPLOY_PROMPT.md` 直接发给任意 AI 代理全自动部署与验收。
