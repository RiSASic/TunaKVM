# TunaKVM 2.0 通用全系列发行包安装与使用说明

本目录包含 **TunaKVM 2.0** 的标准通用发行安装包（100% 零硬编码、零预设配置，首次安装启动自动读取当前设备真实主机名、局域网网卡 IP、显示器拓扑与外接设备，支持任意品牌与任意局域网网段）。

---

## 一、交付产物清单

| 平台 | 文件名 | 说明 |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `TunaKVM-Setup-Windows-x64.exe` | 标准 NSIS 简体中文安装向导，内置 `tunakvm-desktop-ui.exe`、`tunakvm-daemon.exe`、`tunakvm-helper.exe`、`tunakvm-cli.exe` 与 `opus.dll` |
| **Android 11+ (手机 / 平板)** | `TunaKVM-Android-Universal.apk` | 正式签名 Release APK，内置 `arm64-v8a` + `x86_64` 双 ABI 原生 JNI 库 |
| **macOS 14+ (Apple Silicon)** | 见 `scripts/build_macos_dmg.sh` | 在 Apple Silicon Mac (macOS 14+) 上运行 `bash scripts/build_macos_dmg.sh` 即可一键生成 `TunaKVM-macOS-AppleSilicon.dmg` 与 `.tar.gz` |

所有安装包校验哈希见同目录 `SHA256SUMS.txt`。

---

## 二、安装与首次配对指南

### 1. Windows 安装（任意 Windows 10 / 11 x64 电脑）
1. 双击运行 `TunaKVM-Setup-Windows-x64.exe`，按中文向导完成安装（默认安装至 `C:\Program Files\TunaKVM\`，自动创建桌面快捷方式与开始菜单项）。
2. 首次启动会自动申请管理员权限、静默放行 Windows 防火墙（UDP 24872 / TCP 24873 / UDP 24874）、并在 `%APPDATA%\TunaKVM\` 初始化全新独立身份证书与配置。
3. 在「添加常用电脑并连接」卡片中：
   - 点击 **「扫描局域网设备」** 直接点击发现的设备填入 IP，或手动输入对方局域网 IP；
   - 两台电脑输入**同一串自定义连接密钥**，点击 **「立即连接并保存」**（支持 120 秒异步双向等待窗口，无 3 次误锁）；
   - 配对成功后永久存入「常用电脑」，以后每次开机自动加密直连，断网或休眠唤醒后 `<= 2 秒` 全自动重连，无需重启软件。
4. 紧急退出/收回控制快捷键：**`Ctrl + Alt + F12`**；快捷键切屏：**`Ctrl + Alt + F11`**（即使其他软件如 Intel 核显控制面板占用了全局热键，底层键盘钩子仍可可靠生效）。

### 2. Android 安装（任意 Android 11+ 手机或平板）
1. 将 `TunaKVM-Android-Universal.apk` 传至手机或平板并安装。
2. 首次打开自动生成独立证书身份并自适应当前设备形态（平板优先推荐显示终端，手机优先推荐遥控终端，随时可切换）。
3. 点击 **「扫描局域网 TunaKVM 主机」** 或手动输入电脑 IP + 自定义密钥完成配对保存，之后一键进入：
   - **平板扩展屏/接管模式**：支持横竖屏自适应、MediaCodec 硬件 H.264/HEVC 解码（不支持硬解机型自动平滑回退兼容解码器）、直接触摸 / 双指触控板 / 主动式手写笔（压感/倾斜/悬停/防误触）及顶部快捷控制条。
   - **手机遥控触控板模式**：大面积多指触控板（单指移动/单击、双指滚动/右键、三指切窗）、常用组合键工具栏（`Ctrl`/`Alt`/`Win/Cmd`/`Shift`/`Tab`/`Esc`/`Enter`/`F12`）与中/日/英文软键盘文本直传（`INPUT_TEXT`）。

### 3. macOS 构建与安装（Apple Silicon Mac，macOS 14+）
待 Mac 接入后，在仓库根目录执行：
```bash
bash scripts/build_macos_dmg.sh
```
打开生成的 `releases/TunaKVM-macOS-AppleSilicon.dmg`，将 `TunaKVM.app` 拖入 `/Applications` 启动，并在「设置 → macOS 系统权限向导」中一键跳转授予 **屏幕录制、辅助功能、输入监控** 三项 TCC 权限即可使用。
