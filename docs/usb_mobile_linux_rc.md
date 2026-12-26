# TunaKVM 跨平台候选版验收记录

2026-12-26。构建输出见 [候选目录](../artifacts/usb-rc/)，该目录仅在本地工作区保留。尚未达到正式发布条件。Windows 部署、服务管理与验收见 [服务说明](windows_service.md)。

## USB 串口共享

原有 USB/IP 后端只覆盖 Windows。macOS 和 Linux 现在可以通过已有配对连接共享串口。双方均需实现 usb-serial/1，旧版和 Windows USB/IP 无法消费该流。适用于开发板、USB 转串口等，接收端为应用内 UTF-8 文本终端，不创建系统虚拟串口。U 盘、摄像头和任意 USB 设备整机透传尚未实现。通用透传还需要解决主机端设备独占、系统驱动占用和接收端虚拟设备枚举，参见 [Apple USBDriverKit](https://developer.apple.com/documentation/usbdriverkit)。

1. 两端先完成配对并直连。在设备所在端确认当前用户可访问 /dev/cu.usbserial*、/dev/cu.usbmodem*、/dev/cu.wchusbserial* 或 Linux 的 /dev/ttyUSB*、/dev/ttyACM*。关闭占用该端口的软件。
2. 在 USB 串口面板刷新并选择端口、波特率和指定对端。使用 8N1。发起一次授权，另一端在 60 秒内连接。会话限时 30 分钟。
3. 发送已知测试文本，核对回显和换行。撤销、拔线、断网后验证停止传输，重连须重新授权。不要在生产控制器上发送测试指令。
4. 已通过伪终端和两个真实 QUIC 端点验证未授权拒绝、双向传输和撤销。Mac 上未发现可用的 USB 串口，需补两台真机实测。

## Android 手机与 HD

手机版保留 org.tunakvm.bridge，HD 使用 org.tunakvm.bridge.hd。各自拥有独立数据和授权，支持并存。手机采用底部导航，平板采用左侧导航和多列工具。截图见 [验收目录](../artifacts/usb-rc/evidence/)。

- USB 有线直连需要数据线和系统 USB 网络共享，无需 USB 调试。确认电脑识别 USB 网卡，在应用中输入电脑该网卡的同网段 IPv4 地址。首次按提示配对，已有配对校验原设备身份。无接口时先进入网络设置。需实测关闭 Wi-Fi 后传输、拔线恢复及换网后证书校验。
- 蓝牙触控板需要系统支持 [BluetoothHidDevice](https://developer.android.com/reference/android/bluetooth/BluetoothHidDevice)。Android 9 及以上先在系统配对电脑，Android 12 及以上允许连接附近设备。在前台选定电脑，检查移动、点击、滚轮、断开和重新连接。仅提供鼠标输入。模拟器验证了注册流程，未验证真实电脑接收。
- 两个变体各 8 项单测通过，Release 构建与 lintVital 通过。两个 ABI 均检查 ELF LOAD 对齐和 APK zipalign。模拟器使用临时签名副本验证启动和无障碍服务实际绑定，尚需 16 KB 页真机、权限撤回和旧版覆盖升级测试。未签名 APK 无法直接安装。发布环境通过凭据管理器配置 TUNAKVM_KEYSTORE_PATH、TUNAKVM_KEYSTORE_PASSWORD、TUNAKVM_KEY_ALIAS 和 TUNAKVM_KEY_PASSWORD，使用原发布证书重建并验证签名。

## 复现构建

在仓库根目录执行。Linux 需 Rust、npm 依赖、GTK3、WebKitGTK 4.1、AppIndicator、X11 开发库和 Xvfb。Android 使用工作区预置的 JDK、SDK、NDK、Rust 交叉目标和离线缓存。

```bash
cargo build --locked --bin tunakvm-server
TUNAKVM_SERVER="$PWD/target/debug/tunakvm-server" cargo test --workspace --locked -- --include-ignored
bash scripts/build_linux_pkg.sh
python3 scripts/test_linux_package.py

export JAVA_HOME="$PWD/.toolchain/jdk" ANDROID_HOME="$PWD/.toolchain/android-sdk"
export ANDROID_USER_HOME="$PWD/.toolchain/android-user" GRADLE_USER_HOME="$PWD/.toolchain/gradle"
bash scripts/build_android_native.sh
.toolchain/gradle-8.11.1/bin/gradle -p platforms/android/native-bridge --max-workers=3 testPhoneDebugUnitTest testHdDebugUnitTest assembleRelease
```

Apple Silicon Mac 安装 Xcode、Rust、Node 和前端依赖后运行以下命令。现有 DMG 仅用本地身份签名，未完成 Developer ID 签名和公证。

```bash
bash scripts/build_macos_dmg.sh
```

Linux Rust 91 项、Mac Rust 88 项通过。Linux x86_64 的 deb 在独立 X11 环境解包验证启动、显示器、串口状态、剪贴板与退出。未验证系统安装升级、Wayland 或跨机实控。使用以下命令核验本轮文件。

```bash
(cd artifacts/usb-rc && sha256sum -c SHA256SUMS)
```
