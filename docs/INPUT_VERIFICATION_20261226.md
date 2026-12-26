# TunaKVM 键鼠、授权和多屏验证

2026-12-26。Mac 本机安装版本 0.0.6。本文记录本轮变更及未通过的验收项。旧发行包没有被替换。

## 桌面跨屏

在设备布局点击目标电脑，选择“入口屏幕”。默认跟随对端主屏。点击按实际坐标排列的屏幕图或下拉选择可固定屏幕。固定项按设备指纹及系统显示器名称保存。入口坐标沿屏幕边缘按比例映射，向屏内留出 8 个坐标单位。Mac 向上进入 PC1 主屏中点对应 (1279, 1431)，进入右侧竖屏中点对应 (3279, 2551)。移动到 PC1 下边缘并继续向外推可返回。

固定屏幕不在对端上报列表时拒绝跨入。对端列表在建立会话时同步，热插拔或系统重新编号后应重连并核对屏幕。当前没有显示器硬件序列号绑定。入口选择仅影响从当前控制机发起的切换，对端自己的返回行为由对端版本决定。

Mac 原先拒绝输入时每秒上报一次状态，超过 Rust 端 600 毫秒的超时。现按 200 毫秒连续上报。移动检测区分本地鼠标和远端输入。收到相对移动量后先把坐标限制到实际屏幕，再从有效位置计算返回，不依赖系统是否回送合成移动事件。释放、切换、拖动及屏幕变更会取消候选。

## 实测

|项目|结果|
|---|---|
|Mac 权限与配对|沿用本机签名，升级后辅助功能、输入监控、键鼠监听和共享状态均为真。中央服务器和 PC1、PC2 均已连接。麦克风与录屏未授权。|
|PC1 控制 Mac 后返回|PC1 命令行请求焦点，Mac 输入桥接层送入四组相对移动。触顶、角落和大幅越界均收到双端 edge_return / remote_edge_return。另观察到实际会话正常返回。|
|Mac 到 PC1 选屏|0.0.6 上分别选 DISPLAY5、DISPLAY1 后手动切换，PC1 用户会话读取到实际显示器编号 5 和 1。无效名称被拒，原选择不变。已恢复跟随主屏，删除临时检测任务。|
|Mac 其他功能|查询剪贴板、音频、能力、场景和显示器。实测临时虚拟屏创建和销毁，确认没有残留。没有做音视频、摄像头、USB 和全部文件传输的端到端验收。|
|Windows 登录界面|PC2 在 LogonUI 活动期间报告 secure_desktop_active。应用退回本机。用户态版本不能操作 PIN 界面。代码增加安全桌面拒绝后 4 秒防重试，校验会话代次，等待真实确认后才报切换成功。未覆盖两台 Windows 的现有安装。|
|Android|API 31 独立模拟器验证未授权显示引导、服务绑定后进入主页、撤销后回到引导。3 项单测通过。Debug APK 和 Release Kotlin 编译通过。未在个人手机上部署。|
|自动化|Rust 工作区含中央服务器中断测试 78 项通过。Mac Tauri 3 项通过。Swift 边界检查、桌面前端构建、Windows x64 开发构建及接口名称检查通过。|

## 复测

在项目根目录运行。Rust 使用项目内工具链，完整测试使用本机隔离的临时中央服务器。

```bash
export CARGO_HOME="$PWD/.toolchain/linux/cargo" RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
export PATH="$CARGO_HOME/bin:$PATH"
cargo build --offline --locked -p tunakvm-server
TUNAKVM_SERVER="$PWD/target/debug/tunakvm-server" cargo test --offline --locked --workspace -- --include-ignored
python3 scripts/check_feature_links.py
(cd apps/desktop-ui && npm run build)
```

在 Mac 上编译独立 Swift 用例。

```bash
swiftc platforms/macos/Sources/TunaKvmMacBridge/EdgeTracker.swift platforms/macos/Tests/CheckEdges.swift -o /tmp/check-edges
/tmp/check-edges
```

## 发布限制

Mac 使用本机已有签名身份，未完成 Developer ID 签名和公证。Android 缺少正式签名配置时不再自动使用调试证书。Windows 与 Android 的发布包尚未交付。当前不能据此宣称全部功能已达到公开发布标准。
