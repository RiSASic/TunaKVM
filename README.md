<div align="center">

# 🐟 TunaKVM

**一套键鼠控多台电脑 · 电脑/平板变无线副屏 · 跨机传声音/大文件/借 U 盘**

*免费开源 · 纯局域网加密直连 · 不经任何云端服务器 · 开箱即用*

[![Release](https://img.shields.io/github/v/release/Ritacuk/TunaKVM?include_prereleases&label=Release&color=2563EB)](https://github.com/Ritacuk/TunaKVM/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981.svg)](./LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Android%20%7C%20Linux%20%7C%20macOS-6366F1)](#支持平台与下载)

**简体中文** | [English](./README.en.md) | [🌐 项目介绍页](https://ritacuk.github.io/TunaKVM/)

</div>

---

> 本地测试版 0.0.3-dev 未发布。[安装与功能状态](docs/v0.0.3/LOCAL.md) · [安装包校验](releases/v0.0.3-local/SHA256SUMS.txt)

## 这软件到底是干嘛的？（讲人话版）

如果你桌上同时摆着**两台电脑**（比如台式机 + 笔记本），或者手里有一台**安卓平板 / 手机**，你可能经常觉得烦：
- 桌面上摆两套键盘鼠标太占地方，来回换手很割裂；
- 想把 A 电脑的文字、截图、甚至几个 G 的大文件传给 B 电脑，还得开微信/插 U 盘；
- 耳机只插在主力机上，副机播视频/开会听不到声音；
- 闲置的笔记本或平板想当主力机的扩展副屏，但买硬件采集卡又贵又麻烦。

**TunaKVM 就是为了解决这些事做的：**
装好之后，只要设备在同一个局域网（Wi-Fi 或网线都行），你只需要用**一套键盘鼠标**，就能像操作同一台电脑一样把它们连成一体——所有数据都在你自家局域网里走 **QUIC 双向证书加密直连**，**不经过任何第三方服务器，断外网也能用**。

---

## 核心功能亮点

### 1. 🖱️ 双机协同：鼠标滑过屏幕边缘直接跨电脑
- 把副机拖放到本机的**左 / 右 / 上 / 下**任意方位，鼠标滑过蓝线就自动切过去控制另一台电脑；
- 不习惯滑边缘？也可以切换为**仅用快捷键 `Ctrl + Alt + F11` 切换**；
- 随时按 **`Ctrl + Alt + F12`** 紧急收回控制权，永不卡键、永不锁死鼠标。

### 2. 🖥️ 无线扩展屏 & 全屏接管
- **扩展屏矩阵**：主机可以创建一块或多块虚拟扩展屏，逐块指定推送给哪台电脑或安卓平板，支持硬件加速编解码（HEVC / H.264）；
- **全屏接管模式**：一键把另一台电脑的画面全屏接过来直接操作（比如合盖笔记本），随时按 `Ctrl + Alt + F12` 一键退出恢复。

### 3. 📋 跨电脑复制粘贴（文字 / 图片 / 超大文件）
- 在 A 电脑 `Ctrl + C`，到 B 电脑直接 `Ctrl + V`；
- 支持纯文本、截图图片，以及**大文件按需流式传输**（复制时几乎零等待，真正粘贴时才按需拉取，不占内存）。

### 4. 🔊 极简跨机声音收发
- 只有两个直白开关：**「发送本机声音」**（可选发送时自动静音本机扬声器）和 **「接收对方声音」**；
- 戴一副耳机就能同时听两台电脑的声音，每台电脑都能单独调音量或一键静音。

### 5. 🔌 外设“隔空借用”（Windows）
- U 盘、移动硬盘、游戏手柄、开发板串口插在一台电脑上，可以一键安全弹出并“借”给另一台电脑直接识别使用；
- 自动过滤主板集线器、系统键鼠和板载网卡，防止误操作把自己的键鼠或断网搞掉。

### 6. 📱 安卓平板 & 手机双形态客户端
- **平板模式**：变身无线扩展副屏或远程终端，支持横竖屏自适应、直接触控、双指触控板、主动式手写笔（压感/倾斜/悬停/防误触）；
- **手机模式**：变身大面积多指远程触控板（单指移动、双指滚动/右键、三指切窗）+ 常用组合键工具栏 + 中文/日文软键盘文字直传。

### 7. 🔒 稳如老狗的连接与零云端隐私
- 首次配对采用 **SPAKE2 密钥协商 + 双向固定证书（mTLS）**，只认你配对过的设备；
- 内置确定性单向重连仲裁、僵尸连接自动抢占、系统休眠唤醒瞬间重连、以及子模块故障隔离，断网恢复后 **2 秒内自动重连**，不用重启软件；
- 关闭主窗口即销毁界面进程，仅留极低内存的系统托盘图标在后台默默工作。

---

## 支持平台与下载

直接前往 [**Releases 页面**](https://github.com/Ritacuk/TunaKVM/releases/tag/v0.0.1) 下载对应安装包：

| 平台 | 下载文件 | 当前状态 |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `TunaKVM-Setup-Windows-x64.exe` | ✅ 稳定版：完整中文安装向导，开箱即用 |
| **Android 11+ (手机 / 平板)** | `TunaKVM-Android-Universal.apk` | ✅ 已修复品牌图标、多路径局域网发现与 SPAKE2/QUIC 连接（内置 `arm64-v8a` + `x86_64`，荣耀平板 9 Pro 实机验证） |
| **Linux x86_64 (X11)** | `TunaKVM-Linux-x86_64.deb` / `TunaKVM-Linux-x86_64.tar.gz` | ✅ 守护进程（X11）、CLI 与前端资源已构建打包；Wayland 尚未实现；Tauri 桌面壳需本机安装 GTK/WebKit2GTK 头文件后按指南构建 |
| **macOS 14+ (Apple Silicon)** | `TunaKVM-macOS-AppleSilicon.dmg` / `TunaKVM-macOS-AppleSilicon.tar.gz` | ✅ 已在 Apple Silicon Mac 实机完成 Rust + Swift (`displayd`/`bridge`) + Tauri `.app` 与 DMG 构建；屏幕录制/辅助功能/输入监控需用户主动授予 TCC 权限 |

> 📚 工程文档：[设备组协议与数据结构](./docs/DEVICE_GROUP_PROTOCOL.md) · [跨平台构建与防火墙指南](./docs/PLATFORM_BUILD_GUIDE.md)

---

## 三步极简上手（以两台 Windows 电脑为例）

1. **下载安装**：在两台电脑上分别双击运行 `TunaKVM-Setup-Windows-x64.exe`，一路下一步装完即可（会自动放行局域网防火墙，无需手动配置）。
2. **输入暗号配对**：
   - 打开 TunaKVM，点 **「扫描局域网设备」** 选中另一台电脑（或直接填它的局域网 IP）；
   - 两台电脑输入**同一串你自己随便编的连接密钥**（比如 `my-desk-2026`），点击 **「立即连接并保存」**；
   - 两边在 120 秒内点完即可自动完成加密握手并永久记住对方。
3. **开始使用**：以后每次开机打开都会自动连上，直接把鼠标滑过屏幕边缘试试吧！

> 💡 **小提示**：
> - 忘记怎么切回来了？随时按 **`Ctrl + Alt + F12`** 立即强制收回本机键鼠并退出任何接管模式。
> - 想用安卓手机/平板？安装 `TunaKVM-Android-Universal.apk`，扫描局域网主机或填电脑 IP + 自定义密钥配对即可。

---

## 从源码自行编译

如果你是开发者，想自己改代码或编译其他平台版本：

```bash
# 1. 克隆仓库
git clone https://github.com/Ritacuk/TunaKVM.git
cd TunaKVM

# 2. 编译 Rust 核心后端（守护进程 / CLI / 辅助进程）
cargo build --release --workspace --exclude tunakvm-android-ffi

# 3. 运行单元测试（包含 10 轮闪断重连压测）
cargo test --workspace

# 4. 编译桌面端界面（需 Node.js 20+ 与 Rust）
cd apps/desktop-ui
npm install
npm run build
npx tauri build
```

- **Android 端构建**：见 [platforms/android/native-bridge/README.md](./platforms/android/native-bridge/README.md) 与 [scripts/build_android_native.sh](./scripts/build_android_native.sh)。
- **macOS 端一键打 DMG**：在 Apple Silicon Mac 上执行 `bash scripts/build_macos_dmg.sh`。
- **协议与接口文档**：见 [protocol/](./protocol/) 与 [docs/UI_RPC_contract.md](./docs/UI_RPC_contract.md)。

---

## 仓库目录一览

```text
TunaKVM/
├── crates/
│   ├── tunakvm-protocol/      # 协议定义、QUIC mTLS 传输、SPAKE2 配对、局域网发现
│   ├── tunakvm-core/          # 核心调度、单向重连仲裁、显示矩阵、剪贴板/音频/外设模块
│   ├── tunakvm-platform/      # Windows / Linux X11 / macOS 原生系统适配层
│   ├── tunakvm-daemon/        # 后台常驻守护进程
│   ├── tunakvm-cli/           # 命令行工具与 JSON-RPC 客户端
│   ├── tunakvm-helper/        # 独立安全看门狗与受限提权助手
│   └── tunakvm-android-ffi/   # Android JNI 原生桥接库
├── apps/desktop-ui/           # Tauri v2 + React + TypeScript 跨平台桌面界面
├── platforms/
│   ├── android/native-bridge/ # Android 原生客户端（平板显示终端 + 手机遥控触控板）
│   └── macos/                 # macOS Swift 原生显示与捕获桥接
├── docs/                      # 协议契约文档与 GitHub Pages 项目介绍页
└── scripts/                   # 本地检查与跨平台打包脚本
```

---

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源，欢迎提 Issue、PR 或 Star 支持！
