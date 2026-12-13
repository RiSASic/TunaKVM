# v0.0.3 源码对照

本次用本地浅克隆抽查核心文件与许可。链接固定到所查 revision。scrcpy 沿用前次检查点。未引入第三方应用源文件，也未执行第三方项目的构建或测试。下表记录采用部分与限制。

| 项目和版本 | 许可 | 核心路径及行为 | TunaKVM 决策与边界 |
|---|---|---|---|
| [NectarLink 8d7c63be69f7](https://github.com/thtbee/nectarlink/tree/8d7c63be69f7) | 应用 GPL-3.0-or-later 附例外，核心 MPL-2.0，文档 CC BY 4.0 | core/nectarlink-core/src/identity.rs 的 KeyProtector、load_or_create 分离密钥读写和 DPAPI、Keychain，pairing.rs 单独维护 HostMode、UsbCeremony | 保留每机独立证书与配对层，密钥无法解开时不自动换身份。未移植应用、密钥格式或 USB 协议，Mac Keychain 与 Android Keystore 未迁移 |
| [PlumeLink a3999c69cfb4](https://github.com/kuiwaiwai/PlumeLink/tree/a3999c69cfb4) | MIT | src-tauri/src/server/input.rs 在 WebSocket 下组织输入、限流、阶段回执和失败，src-tauri/tests/protocol_contract.rs 对照共享协议 | 移动、长按拖动与滚动独立处理，保留 QUIC，未引入 WebSocket 服务 |
| [QFastTransmission 199f462a3000](https://github.com/kuiwaiwai/QFastTransmission/tree/199f462a3000) | MIT | docs/PROTOCOL.md、src/wire.rs、sender.rs、receiver.rs、pacing.rs 分离线格式、回执、租约及节流 | 采用 epoch 和序号过滤迟到移动，未替换原协议，也未声称点击有累计位移保障 |
| [RustDesk 573e6a600fc5](https://github.com/rustdesk/rustdesk/tree/573e6a600fc5) | AGPL-3.0 | flutter/android/app/src/main/kotlin/com/carriez/flutter_hbb/InputService.kt 以 continueStroke 维护连续手势 | 基础移动用无障碍浮层，拖动按回调推进。不移植完整远控服务 |
| [Sunshine 7b0c4b3f8ef6](https://github.com/LizardByte/Sunshine/tree/7b0c4b3f8ef6) | GPL-3.0 | src/platform/windows/display_base.cpp 处理 DXGI AcquireNextFrame、ReleaseFrame 与超时 | 保留原 Windows 捕获、MFT 和独立视频流，扩展创建失败归还资源。未替换编码器 |
| [Moonlight Android b33c5453ca91](https://github.com/moonlight-stream/moonlight-android/tree/b33c5453ca91) | GPL-3.0 | app/src/main/java/com/limelight/binding/video/MediaCodecDecoderRenderer.java 协调线程后进行解码器恢复 | Surface 与解码器局部释放，独立于身份和连接。未引入 GameStream 或完整恢复阶梯 |
| [Weylus 38a01a8f8e42](https://github.com/H-M-H/Weylus/tree/38a01a8f8e42) | AGPL-3.0-or-later，贡献另见 LICENSE | src/protocol.rs、src/input/uinput_device.rs 分离坐标、压力变换和设备写入 | 仅笔工具进入笔通道，未给应用全局 uinput 权限，Linux 笔未实现 |
| [scrcpy 74aecc00](https://github.com/Genymobile/scrcpy/tree/74aecc00b512969fa3b067ed3cf20e12194206d2) | Apache-2.0 | app/src/adb/adb_tunnel.c 管理序列号、映射方向和清理 | 仅测试指定序列号的 TCP 隧道。无 QUIC 透传或 scrcpy 服务端 |
| [Deskflow 554230c8fd88](https://github.com/deskflow/deskflow/tree/554230c8fd88) | GPL-2.0，另有 LICENSES/LicenseRef-OpenSSL-Exception.txt | src/lib/server/Server.cpp 的 switchComputer 约束目标边界，焦点交接与坐标处理分离 | 保留本项目边缘切换、焦点代次和紧急释放。未复用 GPL 平台适配层、libei 或剪贴板代码 |

## QFT2 核查

实验格式 64 字节小端，Grant、Checkpoint、Action、Cancel、Renew、Ack、CancelAction。session 在认证关联内隔离，lease 限定控制有效期。Action 绑定 version 与三轴累计值，接收端先补足相对已应用总量的差值再执行动作。action_id 标识逻辑动作，serial 区分发送尝试。发送端限制一个未决动作，接收端保留最近终态与最高 ID。到期由宿主驱动 poll，释放失败可重复释放，动作执行结果不明时不得重放。断连后需要全新的关联与租约。CancelAction 区别已提交、已取消与结果未知。该快照没有独立 tests 目录，CI 中看到构建、检查和打包，未验证乱序、回绕、断线及崩溃恢复的测试覆盖。因此保留现有输入格式。

## 官方接口核对与待接入项

- Android [AccessibilityService](https://developer.android.com/reference/android/accessibilityservice/AccessibilityService) 的手势取消行为要求串行投递。[MediaProjection](https://developer.android.com/media/grow/media-projection) 需单次授权。参考 [CameraX](https://developer.android.com/media/camera/camerax)、[AudioRecord](https://developer.android.com/reference/android/media/AudioRecord)、[AudioTrack](https://developer.android.com/reference/android/media/AudioTrack)、[Shizuku API](https://github.com/RikkaApps/Shizuku-API)。录音限可见页面，未申请后台录音。
- Apple [SMAppService](https://developer.apple.com/documentation/servicemanagement/smappservice) 有独立的用户代理、系统守护和批准状态。实机使用用户 launchd。另查 [ScreenCaptureKit](https://developer.apple.com/documentation/screencapturekit) 和 [CoreMediaIO](https://developer.apple.com/documentation/coremediaio)，未安装相机扩展。
- Windows [InjectSyntheticPointerInput](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-injectsyntheticpointerinput) 用于真实指针输入；[MFCreateVirtualCamera](https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/nf-mfvirtualcamera-mfcreatevirtualcamera) 仍需媒体源实现。
- Linux [uinput](https://docs.kernel.org/input/uinput.html)、[PipeWire](https://docs.pipewire.org/)、[ScreenCast Portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) 需分离虚拟输入和用户选择的捕获资源。
- [MagicDNS](https://tailscale.com/kb/1081/magicdns) 用系统解析。[连接类型](https://tailscale.com/kb/1257/connection-types) 包括 direct、peer relay 与 DERP。地址不能证明路径类型。未验证 Tailscale 会话。
