# TunaKVM 四端功能实机验收矩阵 (`ACCEPTANCE_MATRIX.md`)

**严格纪律**：仅经过本次真实设备实操验证通过的项目标为 `PASS`；未实测、受阻或尚未重构的项目一律如实标注 `FAIL` / `BLOCKED` / `DEFERRED`。

| 平台 | 功能模块 | Alpha 3 基线 | 当前重构状态 | 最终状态 | 备注与证据 |
|---|---|---|---|---|---|
| **Windows (PC1 & PC2)** | 安装、备份与回滚方案 | PASS | 已建 `TunaAlpha3Backup` + 回滚脚本 | **PASS** | 双机 SHA-256 严格一致 |
| **Windows (PC1 & PC2)** | 深色模式 UI 对比度与状态一致性 | FAIL | 已收口 Store 状态源并修复 Tailwind 类 | **PASS** | `verify_v2_pc2.png` 实证 |
| **Windows (PC1 & PC2)** | 消除左上角异常小窗口 | FAIL (隐患) | `TunaKVMInputSafety`/`PowerMonitor` 挂 `HWND_MESSAGE` | **PASS** | 双机 `EnumWindows` 实测为 0 |
| **Windows (PC1 & PC2)** | 双向鼠标/右键/滚轮/键盘注入 | FAIL (`0` 事件) | 重构低级钩子仅过滤 `MARKER` + 软件位移兜底 | **PASS** | PC2→PC1 `injected=11`, PC1→PC2 `injected=11`, 零卡键 |
| **Windows (PC1 & PC2)** | `Ctrl+Alt+F12` 退出并可再次控制 | FAIL (永久锁死) | 重构 `escape()`/`emergency()` 保留消息循环 | **PASS** | 双机退出后 `emergency_latched=false` |
| **Windows (PC1 & PC2)** | 鼠标边缘自动跨屏 | FAIL | 移除 `lLastX>100` 清零 + 2px 容差 | **PASS** | PC2 右边缘自动切入 PC1 实测通过 |
| **Windows (PC1 & PC2)** | 无虚拟屏主屏全屏接管 | FAIL | 待阶段一增量改造 `video.rs` | **DEFERRED** | 需解除对 MttVDD 的硬依赖 |
| **Windows (PC1 & PC2)** | 30 分钟连续办公探索验收 | 未执行 | 待阶段一全屏接管完成后执行 | **BLOCKED** | 本轮时间与范围尚未执行 |
| **X99 中央服务器** | 新审批成员默认协同权限 | FAIL (全 `false`) | `Permissions::member_default()` + 升级运行 | **PASS** | 5/5 单测通过，保留原成员数据 |
| **X99 中央服务器** | 统一 `device_id` 与 `node_id` | FAIL (两套 ID) | 归入阶段三重构 | **DEFERRED** | BUG-003 |
| **X99 中央服务器** | 清理 6 位配对码 & 内存态 Temporary P2P | FAIL (残留) | 归入阶段三重构 | **DEFERRED** | BUG-014 |
| **macOS (Apple Silicon)** | 单实例启动（无 `os error 48`/EOF） | FAIL | 归入阶段二重写 | **FAIL (P2)** | BUG-004 |
| **macOS (Apple Silicon)** | 单 Bundle 稳定签名与 TCC 保持 | FAIL | 归入阶段二重写 | **FAIL (P2)** | BUG-005 |
| **macOS (Apple Silicon)** | 原生菜单栏与 Mac ↔ Win 双向控制 | FAIL | 归入阶段二重写 | **FAIL (P2)** | 未重构 |
| **Android (荣耀平板 9 Pro)** | 无线触控板连接与手势/平滑滚动 | FAIL (JSON 错) | 归入阶段四重构 | **FAIL (P4)** | BUG-006, BUG-013 |
| **Android (荣耀平板 9 Pro)** | 镜像主屏（无自动弹键盘 + 中央组同步） | FAIL | 归入阶段四重构 | **FAIL (P4)** | BUG-007 |
| **Android (荣耀平板 9 Pro)** | 版本号动态读取与设备在线状态 | FAIL (硬编码 alpha2) | 归入阶段四重构 | **FAIL (P4)** | BUG-012 |
| **Android (荣耀平板 9 Pro)** | 屏幕批注跨端显示 | FAIL (仅本地画布) | 归入阶段四/后续 | **FAIL (P4)** | BUG-006, BUG-013 |
