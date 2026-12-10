# LanKVM 架构（R1～R5）

## 分层与进程

`lankvm-protocol` 提供有界帧、TLS/QUIC、证书身份及独立 CLI 配对传输；`lankvm-core` 通过 `Desktop`、`LocalListener`、`LocalIo` 等接口维护焦点、连接、按键状态和 JSON-RPC，不导入 Win32。
`lankvm-platform/src/windows/` 包含输入/拓扑/DPAPI/Named Pipe 及 R0 只读硬件诊断。OLE 对象仅由专用 STA 线程持有，通过 Send + Sync 的 ClipboardService/ReadAt 边界接入核心。

daemon 在已登录用户 Session 运行，持有网络与本地 IPC。独立桌面消息线程拥有隐藏窗口、Raw Input、全局钩子和热键；Tokio 两个工作线程负责通信，未控制远端时鼠标合并任务阻塞等待通知。
helper 不监听网络，R1 不执行任何提权操作。CLI 提供管道管理、独立受限配对与测试诊断。临时输入验证窗口只用于验收，不是产品前端。

## 本地安全与状态所有权

控制端 `sent` 与接收端 `held.keys` 都包含 256 位虚拟键状态表；额外保存扫描码及扩展标志，主 Enter 与小键盘 Enter 同时按住时不会互相覆盖。按钮另有位图；所有释放均按保留的扫描码发 KeyUp。
物理捕获另有状态表，用于在本地按下事件被抑制时仍能检测紧急组合键。紧急停用卸钩后清空该表。

Ctrl+Alt+F12 同时由 WH_KEYBOARD_LL 和 RegisterHotKey 检测，先原子切回本地并 ClipCursor(NULL)、卸钩，再异步通知核心。回调内不等待网络，也不等待 SendInput 使用的注入锁，避免回调与注入互等；消息线程退出后立即按保留位图释放注入状态。
紧急锁定不可被迟到网络指令解除，恢复捕获需重启。Ctrl+Alt+F11 为焦点切换快捷键。

焦点切换、WTS 锁屏/离开会话、连接退出和心跳截止都会释放状态。控制帧包含焦点 epoch；接收端只接受当前 epoch 的输入。Datagram 另有单调 seq，旧 epoch/乱序/重复包被丢弃。
正常退出和 Ctrl+C 经同一释放流程；Native Guard 的 Drop 停止并 join 桌面线程。异常终止、断电或内核故障不能承诺执行 Rust Drop，用户态热键也不是固件级中断。本版本的所有实机测试均带 30～60 秒寿命。

## Windows 输入与 DPI

入口首先设置 Per-Monitor DPI V2。桌面线程通过 QueryDisplayConfig/EnumDisplayMonitors 获取活动拓扑，并以同一线程上的隐藏 DPI 探测窗口读取 GetDpiForWindow。RPC、网络握手和边缘判断读取缓存，显示/DPI 变化时由桌面线程刷新，避免异步工作线程重复创建 GUI 上下文。
显示器矩形以物理虚拟桌面像素表示，另提供实际宽高和 effective DPI。跨设备按相对高度比例映射到目标主屏内侧；回切时将源光标放回边缘内侧。

WH_KEYBOARD_LL 传键盘和扩展扫描码，WH_MOUSE_LL 传按钮/滚轮并做边缘判断；Raw Input 采集相对鼠标增量，原子累加后在活动控制期间按约 1 ms 窗口发 Datagram。注入有专用标记，避免回环。
SendInput 使用扫描码、扩展标志与 KeyUp 标志；源机捕获期间 ClipCursor 固定本地光标。前台完整性级别高于本进程，或 SendInput 返回不足时，返回有上下文错误、记录警告并暴露 uipi_blocked。

## QUIC 与信任

设备身份为持久化 ECDSA 自签名证书；现有实机身份使用 P-384，验证支持 P-256/P-384。私钥以当前用户 DPAPI 加密落盘。设备 ID 是证书 SHA-256，IP 改变不改变身份。
常规输入连接仅允许 TLS 1.3、双向证书认证、预先信任的证书及精确指纹匹配。R1 选择 AES-128-GCM、X25519、ECDSA，关闭 0-RTT；没有无条件信任证书的生产路径。
六位码配对由独立 CLI 的 SPAKE2 完成，60 秒、最多三次尝试，HMAC 确认绑定双方实际 TLS 证书和协议角色。只有确认成功才保存公开证书；配对专用验证器不接入 daemon。

单 UDP 端口运行一个可靠双向控制流与实时 Datagram。心跳间隔 250 ms，对最后心跳使用绝对 1000 ms 截止；其他控制消息不能无限延后截止。静态拨号重试 200 ms 起、上限 1000 ms；对端恢复后重新认证，保持本地待机，不自动夺回焦点。
QUIC 采用即时 ACK 策略减少小包延迟；锁文件中的 quinn-proto 0.11.19 已包含 ACK_FREQUENCY 已知 panic 修复。RTT 使用 QUIC 本地测量，未将不同步的双机时钟当作单向延迟依据。

File/USB 独立可靠流、PCM/Opus Datagram 已启用。文件共享令牌桶按 RTT 在 16/32 MiB/s 调节，文件优先级 -10、USB 100、Control 最高；共享拥塞窗口并不意味着物理拥塞消失。实测见统一验收报告。

## Named Pipe JSON-RPC

固定管道 `\\.\pipe\lankvm-daemon`，SDDL 的 DACL 只授予当前用户 SID，拒绝远程客户端，第一实例独占。帧为四字节小端长度加 UTF-8 JSON，最大 256 KiB；单次连接处理一个请求/通知或最多 32 项 batch，最多 16 个并发处理，有 30 秒请求截止。

公开方法：status/node.status、topology、switch、release。status 含真实 node_id、监听地址、连接列表、QUIC RTT、焦点、资源、注入状态与 UIPI 提示。
测试方法仅在 `--enable-test-rpc` 打开时存在；未启用返回 JSON-RPC Method not found。非法帧/请求/参数分别返回标准错误；运行时失败为 server error。
未来 Tauri 直接使用该合同，无需接触网络密钥或 Win32 钩子。helper 的用户 SID 管道、持久白名单、卷安全卸载与动态 WFP 已实现。扩展服务合同和生命周期详见 [R2～R5 设计](R2_R5_design.md)。
