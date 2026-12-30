# TunaKVM

**一套键鼠无缝控制多台电脑，把安卓手机/平板变成无线与蓝牙触控板、扩展屏和手写数位屏，并支持跨机 USB 串口共享。**

支持 **Windows · macOS (Apple Silicon) · Linux · Android 手机 · Android HD 平板**，开源免费、局域网超低延迟、端到端加密。

[中文](README.md) · [English](README.en.md) · [官网主页](https://risasic.github.io/TunaKVM/) · [下载最新版 (`v0.1.1`)](https://github.com/RiSASic/TunaKVM/releases/latest) · [服务器部署指南](docs/SERVER_DEPLOY_GUIDE.md) · [让 AI 帮你部署服务器](docs/AI_SERVER_DEPLOY_PROMPT.md)

---

## `v0.1.1` 更新亮点

| 平台 | 本次完成 |
|---|---|
| **Windows x64** | 平板释放控制后，可继续用本机键鼠切换到其他电脑。 |
| **macOS Apple Silicon** | 恢复桌面边缘切换，支持跟随操作主机的布局。 |
| **Linux x86_64** | 支持设置操作主机，管理已授权电脑的共享权限。 |
| **Android Phone / HD** | 数位板切到后台时释放控制，返回时自动重连。 |
| **Android HD LegacyID** | 仅供使用原手机版包名的旧平板覆盖升级，与手机版互相覆盖。 |

在「设置 → 操作主机」选择「本机作为操作主机」，再在其他已配对电脑上选择跟随它。在主机的「设备布局」中拖动设备即可调整方向。选择「独立管理」可撤销授权。

---

## 它能帮你做什么？

如果你桌面上同时放着多台电脑（Windows 台式机、Mac 笔记本、Linux 工作站），旁边还有安卓手机或平板，TunaKVM 可以把它们融合成一套统一工作站：

- **鼠标滑过屏幕边缘，直接控制另一台电脑**：不用买硬件切换器，不用来回换鼠标。鼠标往屏幕边上一划，光标和键盘就无缝切到旁边那台电脑。
- **跨电脑复制粘贴与文件互传**：在这台电脑上 `Ctrl+C` 复制文字、截图或文件，滑到另一台电脑直接 `Ctrl+V` 粘贴。
- **跨平台 USB 串口共享（macOS / Linux）**：把接在开发机上的开发板或 USB 转串口设备授权给已配对对端远程读写，支持随时撤销授权、断线自动停止。
- **远程看画面 / 全屏接管**：可以在主电脑上直接查看并接管副机画面，没有虚拟显示器驱动也能直接接管主屏。
- **Android 手机 & Android HD 平板双版本**：
  - **独立手机版与平板版可并存**：手机版（`org.tunakvm.bridge`）采用底部导航与紧凑布局，Android HD（`org.tunakvm.bridge.hd`）采用侧边导航与多列布局。
  - **多种连接方式**：支持局域网 / 中央组网、USB 数据线直连（无需 USB 调试）以及标准蓝牙 HID 触控板模式。
  - **远程屏幕 / 压感数位屏**：支持手写笔压力、倾斜、悬停，平板秒变无线副屏与数位板。
- **Windows Service + Worker 分离架构**：SCM 服务与登录用户会话 Worker 解耦，支持用户切换会话管理、锁屏/UAC 隔离与专用输入线程重试，提高长期驻留稳定性。
- **Linux 完整桌面体验**：提供桌面客户端、后台服务、系统托盘与 `.deb` / `.tar.gz` 双形态安装包。
- **自带极简组网服务器**：把 ~2MB 服务端跑在家里任意一台 Linux 电脑、NAS、软路由或云服务器上，所有设备填一次密钥加入同一个设备组，**局域网内优先直连**，跨网自动走中继兜底。

---

## 3 分钟快速上手

### 第一步：下载安装

前往 [Releases 页面 (`v0.1.1`)](https://github.com/RiSASic/TunaKVM/releases/latest) 下载对应系统的安装包：

| 你的设备 | 下载文件 | 怎么装 |
|---|---|---|
| **Windows 电脑 (64位)** | `TunaKVM-Windows-x64-v0.1.1.zip` | 解压到目录后双击 `tunakvm-desktop-ui.exe`；需要系统服务模式见 [Windows 服务说明](docs/windows_service.md) |
| **Mac (M1/M2/M3/M4)** | `TunaKVM-macOS-AppleSilicon-v0.1.1.dmg` | 打开 DMG 把 `TunaKVM.app` 拖进「应用程序」文件夹 |
| **Android 手机** | `TunaKVM-Android-Phone-v0.1.1.apk` | 直接安装 APK（独立手机界面，支持 USB 直连与蓝牙触控板） |
| **Android HD 平板** | `TunaKVM-Android-HD-v0.1.1.apk` | 直接安装 APK（独立平板应用，侧边导航与多列布局，可与手机版并存） |
| **旧包名平板** | `TunaKVM-Android-HD-LegacyID-v0.1.1.apk` | 与手机版使用同一包名，常规平板请选择 HD |
| **Linux (Debian/Ubuntu)** | `TunaKVM-Linux-amd64-v0.1.1.deb` | 执行 `sudo apt install ./TunaKVM-Linux-amd64-v0.1.1.deb` 安装桌面客户端与托盘 |
| **Linux (通用 x86_64)** | `TunaKVM-Linux-x86_64-v0.1.1.tar.gz` | 解压运行桌面客户端、`tunakvm-daemon` 与 `tunakvm-cli` |
| **自建组网服务器 (Linux)** | `TunaKVM-Server-Deploy-v0.1.1.tar.gz` | 内含服务端程序、一键安装脚本与 AI 自动部署提示词 |

### 第二步：让设备互相连上

推荐用**中央组网服务器**（最省心，适合 2 台以上设备长期使用）：
1. 在任意一台 Linux 主机 / NAS / 云服务器上跑下面这一条命令，脚本会自动装好服务并打印出一串**加入密钥**：
   ```bash
   curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.1.1/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
   bash deploy_tunakvm_server.sh --group-name MyGroup --systemd user
   ```
   > **不想自己敲命令？** 直接复制 [AI 自动部署提示词](docs/AI_SERVER_DEPLOY_PROMPT.md) 发给 Codex / Claude Code / Cursor / Antigravity 等 AI 助手，它会帮你全自动装好并测通。
2. 在每台电脑的 TunaKVM 界面里点 **「中央组网服务器 → 配置并加入」**，填入服务器地址和密钥。
3. 同组设备全部自动上线，互相直连。

### 第三步：开始协同工作

- 在「多屏位置排列」里把副机拖到你主机的左侧、右侧、上方或下方。
- 把鼠标滑过对应屏幕边缘，或直接点击卡片上的 **「切换控制」**，就能控制对方电脑。
- 在 macOS / Linux 端的 **USB 串口面板** 选择端口与波特率发起授权，对端即可远程读写，随时一键撤销。
- **随时一键收回鼠标**：按 **`Ctrl + Alt + F12`**，立刻把键鼠收回到本机并释放所有按键（之后随时可以再次切过去，不需要重启软件）。

---

## 常见问题

**1. 鼠标卡在另一台电脑回不来了怎么办？**
随时按下 **`Ctrl + Alt + F12`**，会立刻强制释放所有按键并把鼠标收回本机。你也可以用 **`Ctrl + Alt + F11`** 用键盘切换控制的电脑。

**2. Mac 第一次打开后鼠标键盘控不了？**
macOS 出于安全机制，需要你手动在 **「系统设置 → 隐私与安全性」** 中为 `TunaKVM.app` 开启权限：**辅助功能**、**输入监控** 和 **屏幕录制**（需要共享麦克风时再开 **麦克风**）。应用内「环境检查」页面可直接一键引导授权。

**3. Android 手机版和 Android HD 平板版有什么区别？**
两者包名独立（`org.tunakvm.bridge` 与 `org.tunakvm.bridge.hd`），可并存安装：手机版针对竖屏单手操作优化（底部导航），HD 版针对大屏平板提供侧边导航与多列工具布局；两者均支持 USB 网络共享直连与蓝牙 HID 触控板。

**4. 隐私和安全吗？我的键鼠数据会被别人看到吗？**
不会。所有设备间的数据默认在你的局域网内**点对点直连**，并且全程走 mTLS 强加密与设备证书双向校验；自建服务器只运行在你自己的机器上，不经过任何第三方云端。

---

## 更多文档

- [官网产品主页](https://risasic.github.io/TunaKVM/)
- [中央组网服务器部署与运维手册](docs/SERVER_DEPLOY_GUIDE.md)
- [AI 全自动部署服务器提示词](docs/AI_SERVER_DEPLOY_PROMPT.md)
- [Windows 服务与会话分离部署说明](docs/windows_service.md)
- [跨平台 USB 串口、Android 与 Linux 验收记录](docs/usb_mobile_linux_rc.md)
- [各平台安装与校验说明](releases/README_INSTALL.md)

## 开源许可

本项目采用 [LICENSE](LICENSE) 开源许可。感谢 Deskflow、Input Leap、RustDesk、scrcpy 等优秀开源项目带来的设计启发。
