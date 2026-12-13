# TunaKVM v0.0.3 安装与使用说明

## 1. Windows x64 (`TunaKVM-Windows-x64-v0.0.3.zip`)
1. 将压缩包解压到任意目录（例如 `C:\Program Files\TunaKVM` 或 `D:\TunaKVM`）。
2. 双击运行 `tunakvm-desktop-ui.exe`（会自动拉起同目录 `tunakvm-daemon.exe`）。
3. 按 `Ctrl+Alt+F12` 可随时紧急收回本机键鼠控制，退出后无需重启即可再次控制对端。

## 2. macOS Apple Silicon (`TunaKVM-macOS-AppleSilicon-v0.0.3.dmg`)
1. 打开 DMG，将 `TunaKVM.app` 拖入右侧 `Applications`（应用程序）。
2. 若浏览器下载后系统提示无法验证开发者，可右键「打开」或在终端对已核对 SHA-256 的应用移除隔离属性：`xattr -dr com.apple.quarantine /Applications/TunaKVM.app`。
3. 首次运行请在 **「系统设置 → 隐私与安全性」** 中为 `TunaKVM.app` 开启 **辅助功能、输入监控、屏幕录制**。

## 3. Android (`TunaKVM-Android-v0.0.3.apk`)
1. 直接安装 APK（支持 Android 8.0+，含荣耀/华为/小米等平板横屏适配）。
2. 连接同一局域网下已运行 TunaKVM 的电脑，进入「工作空间」使用无线触控板、远程镜像或压感数位屏。

## 4. 中央组网服务器 (`TunaKVM-Server-Linux-x86_64-v0.0.3` / `TunaKVM-Server-Deploy-v0.0.3.tar.gz`)
- Linux 主机一键部署：
  ```bash
  bash scripts/deploy_tunakvm_server.sh --group-name HomeStudio --systemd user
  ```
- 或将 `docs/AI_SERVER_DEPLOY_PROMPT.md` 直接发给任意 AI 代理全自动部署与验收。
