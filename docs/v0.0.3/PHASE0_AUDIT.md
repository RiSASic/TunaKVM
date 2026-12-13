# 2026-12-13 本地开发检查点

从 main 6d4c7d5 创建 work/v0.0.3。原有 12 个修改项及未跟踪 Android 资源、活动、服务、诊断文档连同 configs 已存入项目同级 TunaBackup.kTCTp5/before.tgz。旧安装包保留。未检查到可调用的 Neon。

## 设备边界

两台 Windows 和 Mac 指定 SSH 连接均在创建 socket 时返回 EPERM。仅对 A4VBUN4426H00901 执行 get-state，本地 ADB listener 无法启动。未取得设备身份、配对、网络或授权状态，未备份远端配置，未安装。下一步先逐台核对证书、配对和配置，备份后再升级。Mac 旧诊断不能替代当前日志。

## 本次变更

- Packet 内部标签 kind 与 Android 旧解析不一致。按 motion、wheel.vertical 和 button 0/1/2 解析，接入可靠 key 包里的鼠标按钮。主线程处理，手势回调串行调度。跨通道排序、键盘和连续拖动未完成。
- Surface 销毁只清理解码器。Activity 销毁仍回收连接，关键帧恢复未验证。
- 本地音频 IPC 在应用设置前同目录临时文件替换 audio-preferences.json。远端临时命令不落盘。Windows 服务初始化后尝试恢复，麦克风不自动恢复。设备恢复后的重试待做。
- 核心离线测试 14 通过，重连测试 EPERM。新增模拟音频服务重建测试通过。桌面 tsc 和 Vite 通过。

## 构建

Gradle daemon 受 socket 限制。使用 SDK 35 aapt2、Kotlin 2.0.21、D8、zipalign、apksigner 离线打包，复用已有 arm64-v8a 和 x86_64 JNI 库。调试证书与仓库旧包匹配，安装前仍需核对平板。Linux deb 仅包含 daemon、CLI 和默认配置，已解包运行 CLI 帮助。校验见 releases/v0.0.3-local/SHA256SUMS.txt。

## 续作复核，2026-12-13

以上为前次离线检查点。续作开始时仍在 work/v0.0.3，HEAD 6d4c7d5，前两次为 9c5b2ea、f03aba9。保留已有工作区、未跟踪文件和旧发布目录。增量备份 /tmp/tuna003b/pre.tgz 仅含 configs、crates、桌面 src 和 Android Java 源，属临时副本。此前目录已有 APK、deb、tar.gz，尚无 Windows 与 Mac 包。

本次 SSH 与指定 ADB 均恢复。Windows 原有 0.0.2 UI、daemon、helper，用户启动任务 TunaKVM_Autostart。两机各有 %USERPROFILE%\Tuna003Backup 下的 bin、config、status.json、old-firewall.json。PC1 旧配置已信任 PC2 与平板，PC2 已信任 PC1。原防火墙规则覆盖 Private 和 Public。两机地址均为 /24。Mac 和平板在另一 /24，Mac 经 en0 和 10.50.20.1 到 PC1。无全网扫描。

| 设备 | 地址 | 证书 SHA-256 |
|---|---|---|
| PC1 | 10.50.10.101 | 8a4752db4b8a6029584f236b66095d97d436427953c932a9d76c83dbbc24d153 |
| PC2 | 10.50.10.102 | 11652d344c51561ce61413729e6f4fe8cb6a7622641a6f249d41a6d80bfe91b7 |
| HONOR ROD-W09 | 10.50.20.123 | 81da0053c30f95c5fdf801504187c73bbd05405e8b951eb97496833c84f13f25 |
| Mac arm64 | 10.50.20.179 | 93194ed03ea51fc99e84f71ed219725df0672fd6cd6273347f36de0e8a43c772 |

Mac 初始 0.0.2，~/Library/Application Support/TunaKVM/.identity 和 peers 均空。~/Tuna003Backup 保留原包和配置。表中 Mac 为解决助手启动问题后首次落盘的身份，重开后未变。原包与新包均 ad hoc，Team ID 为空。旧版查找不存在的 ~/Applications/TunaKVMBridge.app，NSCocoaErrorDomain 260、POSIX 2。另复现中止后 UNIX socket 拒绝连接，存活检查和互斥锁已加入。

平板 Android 14，旧包 202，不可 run-as，禁止系统备份。保留旧 APK /tmp/tuna003b/old.apk，未导出私有数据。通过应用界面和 PC1 已固定证书核对身份，旧配对仅 PC1。旧新签名均为 30c5033c5f52b79cebd30b4e9d64b9eb6b38b6ba2f6f0f4fe8c7a6e2365fb438。屏幕投影无活动会话。未使用其他 Android 设备。

Android 输入原问题包含 Packet 标签不一致和模式切入时反向申请焦点。控制流旧 select 可丢弃未完成的分帧读取。Windows 旧音频状态仅在运行期存在。详见 [本地部署记录](LOCAL.md)。
