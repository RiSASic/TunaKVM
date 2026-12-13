# 0.0.3-dev1 集成检查点（未验收）

2026-12-13，work/v0.0.3。基线为 6d4c7d5 和本轮开始前的全部工作区改动。未提交、未推送、未更换任何设备安装。禁止用此检查点作为 Alpha 发布凭据。

## 本轮实现

- POSIX 对启动时尚不可用的明确监听地址在 60 秒内退避重试。其他绑定错误仍立即返回。默认常驻 Mac Bridge 由 owner PID 控制，测试模式保留时限。原生拓扑和视频探测失败可降级建立连接。
- 静态与组目录按指纹去重拨号，刷新时重新读取地址。已知设备的 UDP 发现结果作为 90 秒临时提示，30 秒内至多一次自动刷新。QUIC 仍校验目标指纹。撤销优先于静态信任，关闭连接后由当前会话释放资源。
- Windows 根据空闲输出获取模式，激活后确认新桌面与申请分辨率。只对持有记录且设备键匹配的虚拟输出做恢复。新增启动音频恢复重试，新请求到达后停止重试。新建自启任务改为普通用户级别，未改现有任务。
- Android 实体模式按目标平台将鼠标动作和按键放入有序流。无障碍笔画在按下时开始，后续通过 continueStroke 续接。右键映射返回。Android 13+ 当前编辑器可接收部分 VK 键和修饰键。没有全局键盘或 Shizuku 注入。解码器初始化失败后释放，退出显示抑制迟到的视频请求。
- Linux/macOS Tauri 改用同 UID Unix socket，增加单实例唤醒。退出使用本地 daemon.shutdown，移除按进程名强杀。现有配置无效时保留原文件，按证书指纹维护配对，配置写入经临时文件替换。
- Antigravity CLI gemini-4-neon-medium 生成桌面诊断卡和 Android 工作台组件。集成时拒绝把所有布尔值解释为授权，修正 pad 标签及手机布局。版本对齐 Cargo、npm、Tauri 与 Android。

## 证据

|对象|结果|
|---|---|
|Rust|工作区 44 项通过，含会话抢占、十轮重连、延迟绑定、组撤销、地址过期、音频偏好恢复。桌面独立 crate 另有 2 项通过|
|Linux|前端 tsc 与 Vite、桌面 Tauri 调试程序、daemon 和 CLI 构建通过。Xvfb 隔离 X11 下连续两次通过本地 IPC 查询状态、权限和正常退出，身份相同。未验证真实桌面交互。WebKitGTK 使用本地 sysroot|
|Windows|daemon、平台和 Helper 通过 x86_64-pc-windows-msvc 的 cargo check。未链接 Windows 安装包。未在运行中的桌面注入输入|
|macOS|SSH 可达，现有应用通过 codesign 校验。五个 Swift Bridge 源文件合并输入 swiftc -typecheck 通过。新 Rust macOS 目标和应用包未构建|
|Android|离线 assembleRelease，跳过 lintVital，arm64-v8a 和 x86_64 JNI 已重建。签名与旧包一致，沿用原调试证书，版本码 204。内部包 artifacts/pre-dev1.jWse/dev1.apk，SHA-256 eb7dd81f5552174436e8f07821aac1eb0d240f3c3e72bc620195d871a415e9b1。未安装|

## 实机基线和回滚

- 本轮本地目录 artifacts/pre-dev1.jWse/ 权限 0700。source.tar 保存修改前跟踪文件与非忽略未跟踪文件，校验见 hash。还原时解到新目录，先逐文件比较。不要直接覆盖当前工作区。dev1-source.tar 是本轮检查点。配置备份不要提交或外传。
- 两台 Windows 设备各自的 %LOCALAPPDATA%\TunaKVM-Backups\pre-dev1-jWse\TunaKVM 保存配置及 .identity；同级有任务 XML。已校验设备证书、密钥文件、组目录、音频偏好和 config.toml。原身份匹配旧记录，Home Studio v5。PC1 接收开，PC2 发送开。升级失败时先核对机器、用户与指纹，正常退出服务后只恢复该机相应文件和任务。
- Mac 的 ~/TunaKVM-Backups/pre-dev1-jWse 保存 TunaKVM 配置、LaunchAgent 和日志。配置目录逐文件比对通过，Home Studio v5。Keychain 未复制、未修改。恢复时限原用户、原路径和相同身份，避免覆盖新配对。
- 荣耀 ROD-W09 仅用指定序列号，已存 installed.apk 和签名摘要。现有包版本码 203，系统不允许 run-as。APK 不能恢复私有数据。升级前需完成应用内授权备份或受支持的系统备份。不得通过卸载解决签名问题。

## 尚未满足的门槛

1. PC1 现有 MttVDD 配置 count=1，已附加。WMI 未提供有效签名结论，驱动仓库 CAT 和 DLL 的 Authenticode 均 Valid，CAT 发布者为 SignPath Foundation。不得占用该屏。PC2 缺 MttVDD。两机尚未完成独立输出增配、创建、释放和断线恢复测试。
2. Windows OS 重启待确认保存工作，尚未验证音频实际播放恢复。UIPI 授权输入 Helper 未完成。
3. Mac 原 LaunchAgent 退出码 1，日志含 errno 49 和原生 socket 不可用。原 Bridge 探针的三项 TCC 均为 false。需系统授权、实机重连和后台启动验证。未完成 SMAppService 注册和 Keychain 迁移。
4. 平板的长按、双击、拖动、滚轮、按键释放、焦点切换与镜像退出待实测。USB 认证、Tailscale 路径、笔、媒体和完整权限中心未验收。没有进入 Alpha 冻结或部署。

参见 [架构决策](../research/v0.0.3-architecture-decisions.md) 与 [上游许可](../research/v0.0.3-upstream-license-audit.md)。

## Mac 恢复诊断与补丁

启动了当时已停止的原 LaunchAgent，未替换任何二进制。Mac 的状态查询出现两条 Windows 会话，但两台 Windows 的同轮查询仅见彼此，不能计为互联通过。daemon.err 出现 7 条 clipboard.rs:53 嵌套运行时 panic。同步 publish 立即调用 RemoteReader.read_at，之前会在 QUIC 异步线程上执行 Handle.block_on。现在各会话只保留最新待处理 offer，阻塞发布交给 spawn_blocking，控制通道继续读取，状态忽略已关闭的发送端。会话抢占回归已包含双端 mTLS 传送 UTF-16 字节、同步读取、十轮重连。实机运行的旧版仍有此故障。

Windows 的两份原自启任务均为 Highest，未修改。两端原守护进程同时可见对方，PC1 有播放帧计数、PC2 有采集帧计数，不证明重启恢复或可听。驱动脚本已通过 Windows PowerShell Parser 和 Add-Type 的静态检查。新装需登录桌面并正常 UAC，预留第二输出前要求核对安装包签名、版本和现有数量，备份 XML。不允许把解析通过当作驱动安装成功。
