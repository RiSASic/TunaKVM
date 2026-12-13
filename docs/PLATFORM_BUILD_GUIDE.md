# TunaKVM 跨平台构建与防火墙配置指南

## 1. Android 构建说明

### 前置依赖
- Rust 工具链（已安装 `aarch64-linux-android` 与 `x86_64-linux-android` 目标）
- Android SDK（compileSdk 35）与 NDK r27（`27.2.12479018`）
- JDK 17+ 与 Gradle 8.11.1

### 构建步骤
```bash
# 1. 编译 ARM64 与 x86_64 双架构 Rust JNI 动态库
bash scripts/build_android_native.sh

# 2. 打包 APK（发布签名必须通过外部环境变量传入，禁止在仓库中硬编码密码）
export TUNAKVM_KEYSTORE_PATH=/path/to/your/release.keystore
export TUNAKVM_KEYSTORE_PASSWORD=...
export TUNAKVM_KEY_ALIAS=tunakvm
export TUNAKVM_KEY_PASSWORD=...

cd platforms/android/native-bridge
gradle assembleRelease --no-daemon
```
> 若未提供外部发布签名环境变量，Gradle 会安全回退至 Debug 签名用于开发验收，绝不内置默认密码。

## 2. Linux (x86_64 / X11) 构建说明

### 前置依赖
- Rust 工具链（`x86_64-unknown-linux-gnu`）
- Node.js 22+
- 运行时 X11 库（XTest / XRecord / XFixes；Wayland 暂未实现）
- 如需构建 Tauri 桌面 GUI：`libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev`

### 构建步骤
```bash
# 构建 daemon + CLI + 前端静态资源，并输出 .tar.gz 与 .deb
bash scripts/build_linux_pkg.sh

# 如已安装 GTK/WebKit2GTK 开发头文件，可额外构建 Tauri 桌面端
cd apps/desktop-ui && npx tauri build --config src-tauri/tauri.linux.conf.json
```

### Linux 防火墙配置建议（不关闭防火墙，仅放行局域网端口）
```bash
# UFW (Ubuntu / Linux Mint / Debian)
sudo ufw allow in on <你的局域网网卡名> proto udp to any port 24872:24874

# firewalld (Fedora / RHEL / openSUSE)
sudo firewall-cmd --zone=home --add-port=24872-24874/udp --permanent
sudo firewall-cmd --reload
```

## 3. macOS (Apple Silicon) 构建说明

### 前置依赖
- Apple Silicon Mac（macOS 14+）、Xcode Command Line Tools（Swift 5.9+）
- Rust 工具链（`aarch64-apple-darwin`）、Node.js 20+

### 构建步骤
```bash
# 在 Apple Silicon Mac 上一键构建：
# Rust daemon/cli + Swift displayd/bridge + Tauri TunaKVM.app + DMG + tar.gz
bash scripts/build_macos_dmg.sh
```
脚本会严格校验 `tunakvm-daemon`、`tunakvm-cli`、`tunakvm-macos-displayd`、`tunakvm-macos-bridge` 全部存在并具备可执行权限后注入 `TunaKVM.app/Contents/Resources/`，任何缺失都会直接失败而非静默跳过。

### macOS 防火墙与 TCC 隐私权限说明
- 无需关闭 SIP，无需长期以 root 运行。
- 首次使用时需由用户在「系统设置 -> 隐私与安全性」中主动授权：**屏幕录制**、**辅助功能**、**输入监控**。
- 如开启了 macOS 应用层防火墙，允许 `TunaKVM.app` / `tunakvm-daemon` 接收局域网 UDP 24872~24874 入站连接即可。


## 0.0.3-dev 本地补充

[Android 构建、Mac 用户代理与 Linux 安装测试](v0.0.3/LOCAL.md)
