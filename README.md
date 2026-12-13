# TunaKVM

**跨平台软硬件级多机键鼠协同、远程画面与数位屏工作站（Windows / macOS / Linux / Android）**

[中文说明](README.md) · [English](README.en.md) · [中央服务器部署指南](docs/SERVER_DEPLOY_GUIDE.md) · [AI 一键部署服务器提示词](docs/AI_SERVER_DEPLOY_PROMPT.md) · [安装说明](releases/README_INSTALL.md)

---

## v0.0.3 正式版核心亮点

`v0.0.3` 在经历完整的四端实机探索式审计与核心模块重构（`TunaKVM Rescue`）后正式发布：

- **默认中央组网服务器模式（`tunakvm-server`）**：
  - 轻量单文件 Rust 服务端（~4 MiB 内存），负责设备组管理、mTLS 证书同步、成员权限与地址协调；
  - 数据平面 **LAN 局域网直连优先（实测 0.2~5ms）**，跨网按需走 Relay 兜底；中央服务器重启不影响已建立的 LAN 直连；
  - 新审批成员默认开启完整协同权限，配套 `member set-permissions` CLI 与一键部署脚本 + **AI 自动部署提示词**。
- **Windows 双机协同（PC1 ↔ PC2 实机验证）**：
  - 重构低级键鼠钩子与边缘跨屏状态机，彻底修复远程/高 DPI 场景下鼠标键盘无法捕获、边缘滑屏失效与 150% DPI 顶栏裁切问题；
  - 彻底修复 `Ctrl+Alt+F12` 紧急退出会杀死输入线程并永久锁死软件的致命缺陷，退出后随时可再次控制；
  - 全部后台隐藏监听窗口迁移至 `HWND_MESSAGE`，彻底消除左上角异常小窗口；
  - 无虚拟显示器驱动（MttVDD）时，全屏接管自动回退至物理主屏捕获。
- **macOS Apple Silicon 原生优化**：
  - 固定 IPC socket 至 `~/Library/Application Support/TunaKVM/run/daemon.sock`，实现跨会话单实例健康复用与非阻塞状态查询，彻底消除 `Address already in use (os error 48)` 与 `unexpected end of file`；
  - `NativeServer.swift` 完整打通触控板按钮/滚轮、组合修饰键与可恢复紧急退出；支持 Keychain 持久签名证书（`"TunaKVM Local Signing"`）以保持 TCC 权限。
- **Android 平板（荣耀平板 9 Pro 实机验证）**：
  - 修复无线触控板与屏幕批注 FFI 配置契约，实机打通平板触控板实时控制电脑；
  - 修复进入远控画面自动弹出软键盘遮挡半屏问题；
  - 动态读取真实版本号，保留手写笔压感/倾斜/悬停全链路支持。
- **安全性提升**：彻底移除弱安全的 6 位纯数字配对码，全链路强制 ≥ 12 字节高熵密钥与 QUIC mTLS 证书钉扎。

> **关于 `v0.0.2` 的重要说明**：`v0.0.2` Release 中的 Android 与 macOS 安装包因存在严重可用性问题已正式撤下，请全部升级使用 `v0.0.3`。

---

## 快速下载与安装

前往 [GitHub Releases (`v0.0.3`)](https://github.com/RiSASic/TunaKVM/releases/tag/v0.0.3) 下载对应平台安装包，并务必使用 `SHA256SUMS.txt` 校验完整性：

| 平台 | 发行产物 | 说明 |
|---|---|---|
| **Windows x64** | `TunaKVM-Windows-x64-v0.0.3.zip` | 解压即用便携包（含 `tunakvm-desktop-ui.exe` / `tunakvm-daemon.exe` / `tunakvm-cli.exe` / `tunakvm-helper.exe` / `opus.dll`） |
| **macOS Apple Silicon** | `TunaKVM-macOS-AppleSilicon-v0.0.3.dmg` | 拖入 `Applications`；首次运行请在「系统设置 → 隐私与安全性」开启辅助功能、输入监控与屏幕录制 |
| **Android (ARM64/x86_64)** | `TunaKVM-Android-v0.0.3.apk` | 支持平板/手机，含无线触控板、远程镜像、数位屏与手写笔压感 |
| **Linux x86_64 客户端** | `TunaKVM-Linux-x86_64-v0.0.3.tar.gz` | 含 X11 `tunakvm-daemon`、`tunakvm-cli` 与前端静态产物 |
| **中央组网服务器 (Linux x86_64)** | `TunaKVM-Server-Linux-x86_64-v0.0.3` + `TunaKVM-Server-Deploy-v0.0.3.tar.gz` | 单文件服务端 + 一键部署脚本 + AI 部署提示词 |

---

## 一键部署中央组网服务器

### 1. Linux 命令行一键部署
```bash
curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
bash deploy_tunakvm_server.sh --group-name HomeStudio --systemd user
```

### 2. 使用 AI 代理全自动部署（推荐）
将 [docs/AI_SERVER_DEPLOY_PROMPT.md](docs/AI_SERVER_DEPLOY_PROMPT.md) 中的提示词直接发送给 Codex / Antigravity / Claude Code / Cursor，AI 会自动完成下载、校验、初始化、systemd 托管、防火墙检查与健康验收，并输出客户端接入密钥。

详细运维命令与权限管理请参阅 [docs/SERVER_DEPLOY_GUIDE.md](docs/SERVER_DEPLOY_GUIDE.md)。

---

## 常用快捷键

- **`Ctrl + Alt + F12`**：紧急收回本机控制权并立即释放所有远端按键/鼠标状态（退出后可随时再次切换控制，无需重启）。
- **`Ctrl + Alt + F11`**：键盘快捷键在设备间切换焦点（可配合「鼠标滑过边缘自动切换」使用）。

---

## 工程文档与实机验收报告

- [完整代码与实机审计报告 (`RESCUE_AUDIT.md`)](RESCUE_AUDIT.md)
- [架构裁决 (`ARCHITECTURE_DECISION.md`)](ARCHITECTURE_DECISION.md) & [目标架构 (`TARGET_ARCHITECTURE.md`)](TARGET_ARCHITECTURE.md)
- [真实四端设备验收报告 (`REAL_WORLD_TEST_REPORT.md`)](REAL_WORLD_TEST_REPORT.md) & [四端验收矩阵 (`ACCEPTANCE_MATRIX.md`)](ACCEPTANCE_MATRIX.md)
- [Bug 登记簿 (`BUG_REGISTRY.md`)](BUG_REGISTRY.md)

## 开源许可

本项目遵循仓库根目录 [LICENSE](LICENSE) 许可协议。架构设计参考并致谢 Deskflow、Input Leap、RustDesk、scrcpy 等优秀开源项目，严格遵守各项目开源协议。
