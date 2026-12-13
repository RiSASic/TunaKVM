# TunaKVM

**一套键鼠无缝控制多台电脑，顺手把安卓平板变成无线触控板、扩展屏和手写数位屏。**

支持 **Windows · macOS (Apple Silicon) · Linux · Android**，开源免费、局域网超低延迟、端到端加密。

[中文](README.md) · [English](README.en.md) · [下载最新版 (`v0.0.3`)](https://github.com/RiSASic/TunaKVM/releases/latest) · [服务器部署指南](docs/SERVER_DEPLOY_GUIDE.md) · [让 AI 帮你部署服务器](docs/AI_SERVER_DEPLOY_PROMPT.md)

---

## 它能帮你做什么？

如果你桌面上同时放着两台电脑（比如一台 Windows 台式机 + 一台 Mac 笔记本），旁边还有一块安卓平板，TunaKVM 可以把它们融合成一套工作站：

- **鼠标滑过屏幕边缘，直接控制另一台电脑**：不用买硬件切换器，不用来回换鼠标。鼠标往屏幕边上一划，光标和键盘就无缝切到旁边那台电脑。
- **跨电脑复制粘贴**：在这台电脑上 `Ctrl+C` 复制一段文字或文件，滑到另一台电脑直接 `Ctrl+V` 粘贴。
- **远程看画面 / 全屏接管**：可以在主电脑上直接查看并接管副机画面，没有虚拟显示器驱动也能直接接管主屏。
- **把安卓平板变成实用外设**：
  - **无线触控板**：支持单指移动、双指滚动与右键、手势快捷键，躺在沙发上也能控电脑。
  - **远程屏幕 / 数位屏**：支持压感手写笔（压力、倾斜、悬停），平板秒变无线数位板/数位屏。
- **自带极简组网服务器，打开就能互相找到**：把 2MB 的小服务端跑在家里任意一台 Linux 电脑、NAS、软路由或云服务器上，所有设备填一次密钥加入同一个设备组，以后开机自动上线；**局域网内优先直连**（不到几毫秒延迟），跨网自动走中继兜底。

---

## 3 分钟快速上手

### 第一步：下载安装

前往 [Releases 页面](https://github.com/RiSASic/TunaKVM/releases/latest) 下载对应系统的安装包：

| 你的设备 | 下载文件 | 怎么装 |
|---|---|---|
| **Windows 电脑 (64位)** | `TunaKVM-Windows-x64-v0.0.3.zip` | 解压到任意文件夹，双击 `tunakvm-desktop-ui.exe` 即可运行 |
| **Mac (M1/M2/M3/M4)** | `TunaKVM-macOS-AppleSilicon-v0.0.3.dmg` | 打开 DMG 把 `TunaKVM.app` 拖进「应用程序」文件夹 |
| **安卓平板 / 手机** | `TunaKVM-Android-v0.0.3.apk` | 直接安装 APK 即可 |
| **Linux 电脑 (x86_64)** | `TunaKVM-Linux-x86_64-v0.0.3.tar.gz` | 解压运行 `tunakvm-daemon` 与 `tunakvm-cli` |
| **自建组网服务器 (Linux)** | `TunaKVM-Server-Deploy-v0.0.3.tar.gz` | 内含服务端程序、一键安装脚本与 AI 自动部署提示词 |

### 第二步：让设备互相连上

推荐用**中央组网服务器**（最省心，适合 2 台以上设备长期使用）：
1. 在任意一台 Linux 主机 / NAS / 云服务器上跑下面这一条命令，脚本会自动装好服务并打印出一串**加入密钥**：
   ```bash
   curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
   bash deploy_tunakvm_server.sh --group-name MyGroup --systemd user
   ```
   > **不想自己敲命令？** 直接复制 [AI 自动部署提示词](docs/AI_SERVER_DEPLOY_PROMPT.md) 发给 Codex / Claude Code / Cursor / Antigravity 等 AI 助手，它会帮你全自动装好并测通。
2. 在每台电脑的 TunaKVM 界面里点 **「中央组网服务器 → 配置并加入」**，填入服务器地址和密钥。
3. 同组设备全部自动上线，互相直连。

### 第三步：开始协同工作

- 在「多屏位置排列」里把副机拖到你主机的左侧、右侧、上方或下方。
- 把鼠标滑过对应屏幕边缘，或直接点击卡片上的 **「切换控制」**，就能控制对方电脑。
- **随时一键收回鼠标**：按 **`Ctrl + Alt + F12`**，立刻把键鼠收回到本机并释放所有按键（之后随时可以再次切过去，不需要重启软件）。

---

## 常见问题

**1. 鼠标卡在另一台电脑回不来了怎么办？**
随时按下 **`Ctrl + Alt + F12`**，会立刻强制释放所有按键并把鼠标收回本机。你也可以用 **`Ctrl + Alt + F11`** 用键盘切换控制的电脑。

**2. Mac 第一次打开后鼠标键盘控不了？**
macOS 出于安全机制，需要你手动在 **「系统设置 → 隐私与安全性」** 中为 `TunaKVM.app` 开启三项权限：**辅助功能**、**输入监控** 和 **屏幕录制**。

**3. 隐私和安全吗？我的键鼠数据会被别人看到吗？**
不会。所有设备间的数据默认在你的局域网内**点对点直连**，并且全程走强加密与设备证书双向校验；自建服务器只运行在你自己的机器上，不经过任何第三方云端。同时已移除容易被猜解的 6 位纯数字配对码，统一使用高强度密钥。

**4. 我之前下过 `v0.0.2` 的安卓或 Mac 版用不了？**
`v0.0.2` 的 Android 和 macOS 包存在严重问题，现已从 Release 撤下，请直接下载安装 **`v0.0.3`**。

---

## 更多文档

- [中央组网服务器部署与运维手册](docs/SERVER_DEPLOY_GUIDE.md)
- [AI 全自动部署服务器提示词](docs/AI_SERVER_DEPLOY_PROMPT.md)
- [各平台安装与校验说明](releases/README_INSTALL.md)

## 开源许可

本项目采用 [LICENSE](LICENSE) 开源许可。感谢 Deskflow、Input Leap、RustDesk、scrcpy 等优秀开源项目带来的设计启发。
