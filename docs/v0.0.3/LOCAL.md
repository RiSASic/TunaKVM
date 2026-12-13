# TunaKVM 0.0.3-dev 本地验收记录

2026-12-13，work/v0.0.3。未发布。交付文件及完整哈希见 [SHA256SUMS.txt](../../releases/v0.0.3-local/SHA256SUMS.txt)。[起始状态与配置备份](PHASE0_AUDIT.md) · [源码研究](../research/opensource-comparison-v0.0.3.md)。

## 实机结果

| 检查 | 结果和复核方法 |
|---|---|
| Windows 双机 | 两机均为 0.0.3-dev。使用 NSIS 提取的四个程序原位升级，逐文件验 SHA-256，未执行卸载或更改卸载注册项。保留旧 autostart 任务，另以无触发器的 Tuna003LocalStart 普通用户任务拉起界面。CLI status 两端均见对方地址，原 DER 指纹保持不变 |
| 音频 | 将原运行时 audio.settings 初始化到各机 .identity/audio-preferences.json，后续本地写入经临时文件替换。应用和服务重启后 PC1 receive_enabled 为 true，PC2 send_enabled 为 true，rendered_frames 与 captured_frames 递增。未重启操作系统，未实听。未实现设备热插拔重试或分组音量全流程 |
| 平板 → 电脑 | ROD-W09，Android 14，versionCode 203。同签名 adb install -r，旧 PC1 配对仍在，回读 APK 与交付件相同。触控板划动后 PC1 injected_events 从 0 到 49。PC2 已连通但测试前台 uipi_blocked 为 true，未提升应用权限 |
| 电脑 → 平板 | PC1 用限时诊断 daemon 授予焦点，inject-test 连发 30 条 dx=5、dy=3，平板显示接收 30 条、坐标 1430×890。释放后两机 focus=local、test_rpc=false。未验证实体鼠标越界、连续拖动、普通键盘组合键 |
| 视频 | PC1 镜像 Quick Sync H.264，首次 1920×1080。修正主屏选择后主屏为 1440×2560，recent_sessions 记录 123 帧。退出后 session=null，平板地址端口 34266 保持且连接时间增加。无障碍触摸与物理点击落点待测 |
| 扩展 | 旧 quick_extend 曾悄悄镜像 DISPLAY23。已改用正常虚拟显示创建和 1080p 回退，PC1 实测 no unoccupied MttVDD output available，PC2 无兼容驱动。未断开占用中的用户显示器，未安装驱动 |
| 笔 | 数位屏有画面，纯数位板不拉流。系统声明 STYLUS、pressure 0–1、tilt 0–1.571、orientation ±3.142。手指不发送笔事件。Windows 已编译 PT_PEN 注入，未取得实体笔样本或绘图软件回执。距离、旋转、校准、压力曲线和 Linux/macOS 笔后端未完成 |
| 设备组 | PC1 与 Mac 经限时一次性密钥 SPAKE2 互验，使用原 Home Studio 管理员邀请 Mac。PC1、PC2、Mac、平板同步目录 v5。平板无需逐台配对即可连接 PC2 和 Mac。未实现任一成员代转家庭密钥申请及轮换 |
| 网络 | Windows 与平板、Mac 跨两个 /24 实测。Mac 多次直连两机，随后出现 sendmsg 65、心跳超时及重连，末次检查 offline。不能判定持续稳定。未证实 Tailscale 路径、全端 mDNS 或 USB 自动故障切换 |
| USB | python3 scripts/honor_usb_smoke.py 只允许指定序列号和型号。forward 与 reverse 串联，随机数据双向一致，清理临时映射。只验证 TCP，未实现应用 mTLS UsbTcpTransport |
| 媒体 | Android 触控板页面通过 AudioRecord 采集单声道再转 48 kHz 双声道 PCM，LKA1 流 2，页面暂停、断开或用户停止即停录。Windows 接收端需要启用接收及已有麦克风管道消费者。扬声器接 PCM。未授权录音，未证实跨端实听。未提供虚拟麦克风、摄像头、Android Opus 或系统相机扩展 |
| Linux | 本机 X11，deb 解包到独立目录，禁剪贴板、独立身份、127.0.0.1:34872 启动，CLI 返回 listening=true，5 秒退出清理 IPC。未全局安装。包仅含 daemon、CLI、默认配置 |

## 协议与生命周期

沿用 v2、设备证书固定和 QUIC。控制流由单独 future 连续读帧，32 项有界通道交付，避免 select 中途取消读帧。Android 实体模式不反向申请输入，按 epoch/seq 过滤迟到包。按钮走可靠控制流，移动走数据报，不保证两通道总序。输入执行错误回收输入代次，保留连接。未全面实现每个模块独立的会话 ID 与取消令牌。

显示页面通过 DisplayPeer 附着，离开时停流、释放输入、暂停音频，最多保留空闲连接 120 秒。切换目标或进入另一类活动可能关闭它。尚无完整独立关键帧重请求。单指直接触摸映射绝对鼠标，未提供原生多点触摸。

Android 仅从已固定证书的管理员接收签名目录，检查本机成员资格、版本、签名密钥、凭据和撤销。派生的组内主机与手动固定证书分开。备用端点按顺序轮询。尚未做所有模块的成员权限强制执行审计。旧版证书和密钥存储保持原样，Mac 仍为用户私有文件，Android 仍为应用私有存储。

## 权限与后台

- Windows 防火墙已备份原规则。仅在 Domain、Private 对实际安装路径开放 daemon UDP 24872、24874，CLI UDP/TCP 24873。旧 UI 和 daemon 全端口入站规则已禁用，防火墙保持开启。新 UI 使用 asInvoker，设置页按需调用 UAC。已在 PC1 验证检测脚本返回匹配。
- Mac 用户代理 ~/Library/LaunchAgents/io.tunakvm.daemon.plist，launchctl print gui/$(id -u)/io.tunakvm.daemon 显示 running，PID 89750，未退出。日志 ~/Library/Logs/TunaKVM/daemon.log 和 daemon.err。机器上另行注册此代理，DMG 未自动注册，未集成 SMAppService。辅助功能、输入监控、屏幕录制均为 false，在系统设置的隐私与安全性中按需授权。未绕过 TCC。签名为本地 ad hoc，未经公证。
- 平板权限页与系统核对，无障碍及 USB 调试开启，通知、麦克风、忽略电池优化未开启。录音只在可见页面手动开始，dataSync 服务不承担后台录音。摄像头、投屏采集和 Shizuku 未接入。
- Linux 用普通用户测试，未部署 udev、polkit、systemd 与 PipeWire 虚拟设备。

## 构建复核

Rust 核心、平台、协议、Android FFI 共 41 个测试通过。桌面 npm run build 通过。Windows 在 PC2 构建 release 后运行 npx tauri build --bundles nsis。Mac 使用本机 cargo 和 Swift，复用旧应用资源外壳替换全部可执行文件，重新签名，codesign --verify --deep --strict 和 hdiutil verify 通过。Linux 用 scripts/build_linux_pkg.sh。

Android 使用 scripts/build_android_native.sh 重建 arm64-v8a、x86_64。JDK 和 Gradle 8.11.1 取自同级 eva_time/.toolchain，使用项目 .toolchain/android-sdk 与 .toolchain/gradle。离线缺 lint 依赖，assembleRelease 使用 -x lintVitalAnalyzeRelease -x lintVitalReportRelease -x lintVitalRelease。沿用与旧包匹配的调试签名。安装仅用 adb -s A4VBUN4426H00901 install -r，未操作其他设备。
