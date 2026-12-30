# TunaKVM 中文说明 (`v0.1.1`)

[主使用指南](README.md) · [English README](README.en.md) · [官网主页](https://risasic.github.io/TunaKVM/) · [下载 `v0.1.1`](https://github.com/RiSASic/TunaKVM/releases/tag/v0.1.1)

## `v0.1.1` 各平台完成项

| 平台 | 本次完成 |
|---|---|
| **Windows x64** | 平板释放控制后，可继续用本机键鼠切换到其他电脑。 |
| **macOS Apple Silicon** | 恢复桌面边缘切换，支持跟随操作主机的布局。 |
| **Linux x86_64** | 支持设置操作主机，管理已授权电脑的共享权限。 |
| **Android Phone / HD** | 数位板切到后台时释放控制，返回时自动重连。 |
| **Android HD LegacyID** | 仅供使用原手机版包名的旧平板覆盖升级，与手机版互相覆盖。 |

在「设置 → 操作主机」选择「本机作为操作主机」，再在其他已配对电脑上选择跟随它。在主机的「设备布局」中拖动设备即可调整方向。选择「独立管理」可撤销授权。

## 相关文档

- [各平台安装与校验说明](releases/README_INSTALL.md)
- [Windows 服务与会话分离部署说明](docs/windows_service.md)
- [跨平台 USB 串口、Android 与 Linux 验收记录](docs/usb_mobile_linux_rc.md)
- [中央组网服务器部署与运维手册](docs/SERVER_DEPLOY_GUIDE.md)
- [AI 全自动部署服务器提示词](docs/AI_SERVER_DEPLOY_PROMPT.md)
