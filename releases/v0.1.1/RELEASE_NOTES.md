平板用完 PC1 后，PC1 可以继续控制 PC2。数位板切到其他应用时会释放控制权，切回来后自动重连。Windows、macOS 和 Linux 现在可以指定一台操作主机，统一安排跨屏方向和共享权限。

## 如何设置操作主机

1. 将参与联动的桌面端都升级到 0.1.1，确认设备已配对并在线。
2. 在主力电脑打开「设置 → 操作主机」，选择「本机作为操作主机」。在「设备布局」中拖动其他电脑。例如把 PC2 放到 PC1 右侧，PC2 就从左侧返回 PC1。
3. 在 PC2 或 Mac 上选择「授权并跟随」对应的主机。主机可以在「管理其他电脑的权限」中调整键鼠与笔、剪贴板与文件、音频、USB 外设四类共享。
4. 需要撤销授权时，在跟随端选择「独立管理」。默认保持独立，主机离线时保留上次同步的方向。本机禁用的功能和操作系统权限始终优先。

## 控制权与重连修复

- **Windows / macOS** 修复平板退出后跨屏切换无法恢复的问题，减少残留输入状态对下一次接管的影响。
- **Android** 数位板返回前台后重新申请输入控制，忽略旧会话的延迟回调。仅向已配对电脑发送笔输入时，可直接选择「仅使用数位板（无需无障碍）」。
- **桌面端** 增加操作主机的授权校验。仅完成配对的电脑无法直接修改另一台电脑的共享权限。

## 下载与覆盖升级

升级前请退出旧版并备份配置和设备身份文件。下载后可用附件 `SHA256SUMS.txt` 核对文件。Android 请按原包名选择，签名不匹配时请保留旧应用和数据。

| 设备 | 选择的附件 | 注意事项 |
|---|---|---|
| Windows x64 | Windows ZIP | 解压覆盖程序目录。本次使用开发构建配置。 |
| Mac Apple Silicon | macOS DMG | 替换应用程序中的 TunaKVM，按需检查辅助功能、输入监控、录屏与麦克风授权。本地签名，未经 Apple 公证。 |
| Android 手机 | Phone APK | 包名 `org.tunakvm.bridge`。 |
| Android 平板 | HD APK | 标准平板版，包名 `org.tunakvm.bridge.hd`，可与手机版并存。 |
| 旧包名平板 | HD-LegacyID APK | 仅供原平板使用 `org.tunakvm.bridge` 时覆盖升级。**会覆盖手机版**。 |
| Linux x86_64 | Linux DEB 或 TAR.GZ | Debian / Ubuntu 可选 DEB，其他发行版可选压缩包。 |
| 自建组网服务器 | Server-Deploy 或 Server-Linux | 前者含部署脚本和指南，后者为独立可执行文件。 |

三个 APK 的版本号为 0.1.1（216），沿用上一版 Android Debug 签名以便覆盖安装。请从本仓库下载。

## 验证范围

- 两台 Windows 电脑、Apple Silicon Mac 和 Android 平板实机覆盖升级。平板连续切换应用 3 次均恢复连接，退出后两台 Windows 电脑完成 3 轮双向切换。Mac 与 Windows 双向切换、未授权拒绝和输入权限开关通过。
- Android 模拟器验证 Phone、HD 从 0.1.0 覆盖升级，HD 完成 4 轮后台恢复。Linux 在隔离 X11 桌面验证覆盖解包、窗口、托盘和后台接口。服务端在本地隔离环境验证升级、身份保留与健康检查。
- Rust 工作区库及服务端共 85 项测试通过。切换测试检查控制权和会话状态，未覆盖所有笔压硬件、录屏和麦克风组合。

[安装说明](https://github.com/RiSASic/TunaKVM/blob/v0.1.1/releases/README_INSTALL.md) · [服务器部署指南](https://github.com/RiSASic/TunaKVM/blob/v0.1.1/docs/SERVER_DEPLOY_GUIDE.md) · [完整变更](https://github.com/RiSASic/TunaKVM/compare/v0.1.0...v0.1.1)
