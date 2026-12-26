# 联合预览版实机复盘与第一阶段设计

2026-12-24 · 源码基准 c7a21d0 · 仅诊断和设计，尚未更改安装包。范围为问题 1 至 6。所有行号以此提交为准。

## 实机证据和边界

Windows 读取 %LOCALAPPDATA%\\TunaKVM\\Diagnostics 当日健康日志及系统事件，排除早期自动化测试。下表为各机本地北京时间。PC1 核实运行路径为 954540f0dba8，PC2 取证时已退出，无法仅凭日志核实该进程镜像。预览包沿用 v0.0.3 UI，托盘还需用匹配源码重建并核实。

|设备|样本|观察|
|---|---|---|
|PC1 PID 6024|20:24:50.223–23:13:42.434，1255 条|发起 25 次切屏，确认 18 次。20:26:54.029 代次 7 出现 desktop_unavailable，约 1 ms 后释放|
|PC2 PID 9176|20:25:07.662–23:00:20.252，1037 条|反向 5 次均确认。21:01:49.560–59.608 代次 17、19、21、23、25 和 21:37:15.431–20.262 代次 27、29、31 共 8 次 input_cancelled，原因为 input_error。PC1 同代次中仅 17 已授权，其余 7 次在确认前归还|
|PC2 代次 59|23:00:20.183 起|inject_failed 后约 6 ms 原生撤销，距首次错误 69 ms 断开。无退出原因，不能判为托盘退出或崩溃|
|荣耀 ROD-W09 调试版 v210|系统 exit-info 和 DropBox，20:27:45.125，PID 10276|前台进程因 CAMERA_DISCONNECTED 未捕获异常退出。之后进程 PID 13396。读取时应用日志环已无相应记录，未发现持久诊断文件或活跃前台服务|

两台 Windows 时钟相差约 2.5–3.6 秒，按方向、会话和代次关联，不跨机相减测延迟。PC2 建连初期发生一次 session_preempted，之后桌面连接维持约 155 分钟。没有证据将此次替换归于平板。Hook 采样峰值分别为 44 和 2 微秒，仅覆盖本程序回调。样本未见队列溢出、慢 Hook 或租约超时，不能排除外部钩子、桌面变化及未采样间隙。

crates/tunakvm-daemon/src/diagnostics.rs:30–90 的字段过滤会丢弃 runtime.rs:1721–1731 的格式化错误。runtime.rs:1770–1781 在可用性检查完成前已处理探测，接收方内部 granted 不能替代控制方收到 ACK。系统日志也未提供对应锁屏或应用挂起证据。因此能确定拒绝发生的阶段，无法追溯八次错误各自的系统原因。以下按证据强度列出缺陷和验证方式。

路径缩写 P 为 crates/tunakvm-platform/src，R 为 crates/tunakvm-core/src/runtime.rs，U 为 apps/desktop-ui/src-tauri/src，A 为 platforms/android/native-bridge/app/src/main/java/org/tunakvm/bridge。

## 1 组合键和所有权

- P/windows/input/safety.rs:506–661 的 key_hook、bypass、raw_keyboard、physical_key 分别处理来源和物理状态。Raw 与 Hook 对通用 VK 的规范化不同。Ctrl+Alt+F12 的按下直接触发 escape，未见普遍吞 Ctrl 抬起的分支。F11 和场景热键只消费按下，可能出现孤立抬起。
- P/traits.rs:60–79 → R:1002–1081 forward_packet → R:1875 receive_input → R:989 inject_peer_packet → P/windows/input.rs:608–654、780–819。协议携带 vk、scan、extended、down。已有扫描码注入和自有标记。scan 为零时 MapVirtualKeyW 结果只保留低字节，扩展位未从 E0 恢复。P/key_state.rs:13–40 和 P/windows/input/ledger.rs:64–85 按 VK 与扩展位区分，通用键与侧键混用时无法配对。
- P/windows/input.rs:412–449 set_forwarding 授权时调用 safety.rs:151–167 release_modifiers，在本机合成抬起，未交接切屏前的按下。按住 Ctrl 越界，再按 C，远端可能只收到 C 和 Ctrl 抬起。R:786–839 队列满时补发可中止。以上均为可构造路径，日志不含键值，无法确认用户当时按键顺序。

改造采用单一规范键身份，按扫描码、前缀和左右侧归一，区分主键盘和小键盘，特殊键单列。首次按下固定归属，重复沿用，抬起使用原注入描述。物理、已发送、成功注入三账分开。切屏前已有按键或鼠标键按下时留在本地，松开后重新越界，避免拆分组合。热键消费成对，逃生仍同步释放。撤销先阻止旧代次输入，再由接收端依据成功台账幂等抬起，独立清理信号不依赖普通队列空位。检查 SendInput 数量并保留失败项到受限重试结束。退出先完成清理屏障再停工作线程。

验证覆盖两侧 Ctrl+C/V/A、Ctrl+Shift+Esc、Alt+Tab、Win+Shift+S、单按及同时按左右 Ctrl/Shift/Alt/Win、方向键、Insert/Delete、右 Alt、按住越界、热键重复、队满、丢连接、逃生及迟到抬起。单测校验编码往返和注入描述，实机检查快捷键只触发一次且释放后普通输入恢复。

## 2 截图层与光标

P/windows/input.rs:424–449 使用全局 1×1 ClipCursor。P/windows/input/safety.rs:168–186、267–302 用布尔值记录本程序曾经裁剪，检查线程、桌面与租约，不能确认当前裁剪仍归自己。input.rs:881–955 消息窗口处理 Raw Input，GetClipCursor 在 1138 附近仅用于诊断。safety.rs:410 边缘检测缺少对其他应用捕获的仲裁，674 起放行移动，依赖裁剪固定位置。截图层进入选区时存在争用和再次越界风险。缺少截图时刻和裁剪变化记录，无法确认具体工具调用顺序。[微软关于共享光标的说明](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-clipcursor)

目标状态流为 本地 → 安全边缘候选 → 待 ACK → 远程 → 撤销 → 回到安全区后重新布防。任意异常直接进入撤销，不等网络。待 ACK 期间不阻塞本机。

1. 本地不裁剪、不隐藏、不回拉。前台切换、菜单或其他窗口捕获、异常裁剪、全屏覆盖、桌面变化均取消候选。使用前台及捕获变化通知和状态复核，不依赖隐藏窗口的 WM_ACTIVATE。未知状态留在本地。远端截图快捷键仍交给远端应用。
2. 移除常态单像素裁剪。先在两机隔离测试中验证仅拦物理移动时 WM_INPUT 是否连续，保留约 1 ms 合并。若缺样或无法控制本机指针，立即退回本地并拒绝独占，禁止在未验证时直接删除裁剪却继续放行物理移动。禁用循环 SetCursorPos 或全局替换系统光标。
3. 第三方注入始终透传并取消边缘候选，自有标记排除回环。截图层接管、焦点变化或 750 ms 失租先解除拦截，再清账并通知对端。任何路径不得清除外部程序新设置的裁剪区。保留物理逃生和独立看门狗。

验收在本地、待确认、远端三态分别测试系统截图、微信或 QQ、Snipaste、PixPin，拖选至屏边、取消及保存各重复 20 次。交叉测试 RustDesk、双屏不同 DPI、1000 Hz、拔网、杀进程。记录捕获状态与退让耗时，要求无误切、无残留拦截，断连一秒内本地可用。

## 3 锁屏和权限边界

P/windows/input.rs:339–360 input_ready/arm_input、1084–1110 check_integrity，P/windows/input/safety.rs:70 desktop_active 及 WTS 分支主动撤销不可用桌面的输入。desktop_unavailable 同时覆盖多种检查失败。Windows 对 SendInput 有完整性级别限制，返回失败也不能单独证明 UIPI。[SendInput 文档](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput)

服务设计限于生命周期管理。SCM 托管低权限非交互服务，负责自启、健康和版本状态。每个已登录用户的普通桌面代理独立运行，UI 只通过受 ACL 限制且校验会话身份的本机 IPC 读状态与发控制请求。服务不接收键鼠载荷、凭据或桌面内容。[Windows 服务会话隔离](https://learn.microsoft.com/en-us/windows/win32/services/interactive-services)

锁屏、安全桌面、目标完整性过高或检测失败均拒绝 ACK、停止续租并归还控制，解锁后必须重新确认，禁止重放。分别记录 desktop_locked、desktop_unknown、integrity_denied、inject_failed。服务在线与允许控制分开显示。此方案不提供 PIN、密码、UAC 或高权限窗口的远程输入。验收仅检查边界退让、解锁恢复和无旧输入重放。

## 4 托盘单击退出

tray-icon 0.27.0 的 src/platform_impl/windows/mod.rs:586–599 已调用 SetForegroundWindow、TrackPopupMenu 和 WM_NULL。P/windows/input.rs:213–231 stop 已投递 WM_QUIT。U/tray.rs:331、379–401 区分仅退出界面和全部退出。U/daemon.rs:256–269 最多轮询 50 × 100 ms，U/ipc.rs:56 RPC 超时可达 30 秒。crates/tunakvm-core/src/ipc.rs:168–172 先 ACK 再通知退出，crates/tunakvm-daemon/src/main.rs:332–351 在 native.stop 前等待其他子系统。存在明确长等待路径，缺少菜单事件时间，无法认定第二次点击唤醒了哪个线程。

将退出请求变为一次性、幂等的命令，UI 线程立即关闭菜单并唤醒独立协调器。全部退出优先撤销输入、卸钩、清账，再并行关闭其他资源。仅关闭 UI 保持 daemon。退出登录单独核实身份清理语义。记录菜单事件、IPC 到达、输入释放、托盘消失和进程退出五个时刻。用阻塞 RPC、重复点击、无后续窗口消息、音频活跃及后台传输测试；实机单击后不移动鼠标，分别计时，完整退出超过 300 ms 仍判失败，不能仅凭图标消失验收。

## 5 macOS 静态结论

platforms/macos/Sources/TunaKvmMacBridge/NativeServer.swift:100–130 installTap 已检查权限，处理两种 tap 禁用、相对 delta、三类拖动及点击。164 附近仅切换转发标志，未发现光标分离。滚轮按整行乘 120，连续细粒度滚动可能丢失。27 附近 emit 未反馈写失败。P/macos/mod.rs:243–290 的 read_exact 超时后继续，部分帧可能导致失步，解析失败丢弃，blocking_send 可阻塞读循环。P/traits.rs:104–110 默认就绪和 R:1150–1161 普通 Input 路径缺少原生代次保障。P/windows/input.rs:592–606、820 起已有位移处理，未证明 Windows 收到包后隐藏了光标。

改用 tap 已授权且启用、订阅活跃和桥接心跳均成立才允许确认。采用保留半帧的有界读取和代次隔离，桥断开先恢复本机再重订阅。相对位移与连续滚动分开累计余量，离散按钮保持顺序。Windows 分别计数接收、映射、成功注入和 GetCursorInfo 可见状态，不盲目调用 ShowCursor。后续 Mac 实机验收覆盖权限撤销恢复、轻移、拖动、双指惯性、Retina 到混合 DPI、tap 超时、桥重启和返回边界。本轮未运行 macOS。

## 6 荣耀平板上线模型

- A/MainActivity.kt:81–85 onPause 明确调用 A/EntityControlManager.kt:105–119 stop，关闭实体控制连接。页面失焦可主动断开这条链路。A/TunaKvmForegroundService.kt:48–109 的 START_STICKY 缺少重建用户意图的逻辑。
- A/CameraBridgeActivity.kt:571 onOpened 在异步回调中创建请求。外层 openCamera 的异常处理不能捕获该回调错误。系统确证一次该异常终止进程，不能解释其余掉线。
- A/EntityControlManager.kt:84、238，A/DisplayPeer.kt:28、40 及 A/RemoteTouchpadActivity.kt:550 各自连接。R:1316–1368 同身份只有一个会话槽，存在互相替换风险。crates/tunakvm-android-ffi/src/client.rs:150–204 固定等待 1500 ms，心跳超时 2500 ms，桌面端为 5000 ms。调试包未出现在电池优化豁免列表，未证实 Doze 杀连接。A/HostStore.kt:50、129 已持久化配对。

单一前台服务持有上线意图，每个已配对目标只有一个连接所有者，页面只订阅状态。状态流为 OFF → 等网络 → 连接中 → 在线 → 退避 → 连接中。ON 时持久化意图并显示通知，注册 NetworkCallback，网络恢复或唤醒合并触发一次重试，退避 1、2、4、8、16、30 秒封顶并加抖动，稳定在线后复位。服务重建读取意图。后台输入不可用时只撤销输入租约，不关闭传输。传输心跳与 200 ms 续租、750 ms 失租分开。功能动态注册，旧代次回调不能清除新连接。相机断开只清理该功能及资源，禁止自动重开敏感采集。

OFF 先持久化并使旧代次失效，再限时发送下线和释放帧，关闭连接、回调、定时器及前台通知。测试旋转、切后台、锁屏恢复、Wi-Fi 切换、桌面重启、服务重建、连续开关、旧回调迟到、相机断开及多页面并用。要求一次配对、在线意图不丢、恢复后单连接、OFF 后零重拨。系统强行停止与普通网络中断分开记录。

## 实施和发布门禁

先补无内容诊断和复现测试，再改按键与捕获、桌面退让、退出、Mac 桥、Android 上线。按模块独立提交。日志只保留短期会话代次、枚举原因、计数、时长及系统错误码，不记录键值、窗口标题、地址、凭据或剪贴板内容。

保护基线。PC1 有 33 次剪贴板导出和 30 次 ACK，PC2 有 30 次应用，未确认差额原因。PC2 音频采集 dropped 为 0，PC1 有 underruns，不能宣称无中断。保留来源识别、音频代次及重连、剪贴板确认和回环测试。每批运行工作区检查和测试、Windows 平台测试、Android 单测与打包、Mac 条件编译及静态复核。两台 Windows 和荣耀只部署同一验证批次，保留旧包回滚。问题 7 等底层验收后另行确认。
