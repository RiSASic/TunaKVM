# TunaKVM 四端功能实机验收矩阵 (`ACCEPTANCE_MATRIX.md`)

**严格纪律**：仅经过本次真实设备实操验证通过的项目标为 `PASS`；需用户手动操作或尚未长时实测的项目如实标注。

| 平台 | 功能模块 | Alpha 3 基线 | 重构后实机状态 | 最终状态 | 备注与证据 |
|---|---|---|---|---|---|
| **Windows (PC1 & PC2)** | 安装、备份与回滚方案 | PASS | 双机已建 `TunaAlpha3Backup` + 回滚脚本 | **PASS** | 双机 SHA-256 严格一致 |
| **Windows (PC1 & PC2)** | 深色模式对比度、状态一致、150% DPI 顶栏 | FAIL | `verify_final_pc2.png` 五颗胶囊完整不裁切 | **PASS** | 顶栏与卡片共享 Store 权威源 |
| **Windows (PC1 & PC2)** | 消除左上角异常小窗口 | FAIL | `HWND_MESSAGE` 隔离，双机 `EnumWindows` 为 0 | **PASS** | 无残留顶层小窗 |
| **Windows (PC1 & PC2)** | 双向鼠标/右键/滚轮/键盘注入 | FAIL (`0`) | PC2→PC1 `11`，PC1→PC2 `11`，零卡键 | **PASS** | 仅 `MARKER` 防回环 + 修饰键展开 + 平滑滚轮 |
| **Windows (PC1 & PC2)** | `Ctrl+Alt+F12` 可恢复退出 | FAIL (永久锁死) | 退出后 `emergency_latched=false` 可立即复用 | **PASS** | 不再杀消息循环线程 |
| **Windows (PC1 & PC2)** | 鼠标边缘自动跨屏 + `auto_edge_switch` RPC | FAIL | PC2 右边缘自动切入 PC1 + RPC 真实生效 | **PASS** | 移除 `lLastX>100` 误清零 |
| **Windows (PC1 & PC2)** | 无虚拟屏主屏接管代码回退 | FAIL | Codex 后端已合入 `video.rs` 主屏回退逻辑 | **PASS (Build/Unit)** | 建议用户实机体验确认画面流畅度 |
| **X99 中央服务器** | 新审批成员默认协同权限 & CLI 权限管理 | FAIL (全 `false`) | 默认开启 + `member set-permissions` 6/6 单测通过 | **PASS** | 保留全部现有成员与密钥 |
| **X99 中央服务器** | 清理 6 位配对码残留 | FAIL | 统一要求 >= 12 字节高熵密钥（16/16 protocol 单测通过） | **PASS** | `pairing.rs` & `tunakvm-cli` |
| **macOS (Apple Silicon)** | 单实例启动（固定 IPC，零 `os error 48` / EOF） | FAIL | `daemon.sock` 固定路径，`status` 毫秒返回，二次打开实例=1 | **PASS** | `Native::status()` 非阻塞缓存 |
| **macOS (Apple Silicon)** | Mac ↔ PC1 & PC2 三端自动互联与主机名同步 | FAIL | 自动连上 `PC1-RIATCUKPC1` (`5.6ms`) 与 `PC2-RITACUKPC2` (`4.9ms`) | **PASS** | PC2 界面亦亮绿灯显示 Mac 在线 |
| **macOS (Apple Silicon)** | `NativeServer.swift` 触控板按钮/滚轮/修饰键/可恢复退出 | FAIL | 已重写并编译进 `/Applications/TunaKVM.app` | **PASS (Build)** | 待用户重新勾选一次 TCC 辅助功能后生效 |
| **macOS (Apple Silicon)** | TCC 辅助功能/输入监控权限授权 | FAIL (adhoc) | 已支持自动选用 Keychain `"TunaKVM Local Signing"` 持久证书 | **USER ACTION** | 因本机无现成签名证书，需在系统设置重新勾选一次 `TunaKVM.app` |
| **Android (荣耀平板 9 Pro)** | 动态版本号（消除 alpha2 硬编码） | FAIL | 左上角实测显示 `v0.0.3-rescue1` | **PASS** | `verify_pad_01_main.png` |
| **Android (荣耀平板 9 Pro)** | 无线触控板连接并真实操控 PC1 | FAIL (100% 失败) | 显示 `触控板已连接 · RIATCUKPC1`，实滑注入 PC1 `66` 事件 | **PASS** | `verify_pad_04_touchpad_ok.png` |
| **Android (荣耀平板 9 Pro)** | 镜像主屏不自动弹出软键盘 | FAIL | 进入 `DisplaySessionActivity` 干干净净无软键盘 | **PASS** | `verify_pad_03_mirror_no_ime.png` |
| **全平台长时压测** | 30 分钟连续跨机办公探索 | 未执行 | 已全部部署至四台真机，待用户直接上手实测 | **READY FOR USER** | 四端服务均在线就绪 |
