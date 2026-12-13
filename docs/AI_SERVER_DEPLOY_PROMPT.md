# TunaKVM 中央组网服务器 — AI 全自动部署提示词 (`AI_SERVER_DEPLOY_PROMPT.md`)

你可以直接复制下方整段提示词，粘贴给任意具备终端能力的 AI 编程/运维代理（如 **Antigravity、Codex CLI、Claude Code、Cursor、DeepSeek Harness**），让它在一台 Linux 服务器 / VPS / 软路由 / NAS 上全自动完成 `tunakvm-server` 的安装、初始化、防火墙检查、systemd 托管与健康验收。

---

## 直接复制以下提示词给 AI

```markdown
请在这台 Linux 主机上帮我部署 **TunaKVM v0.0.3 中央组网服务器 (`tunakvm-server`)**，并完成服务托管与健康验收。

### 1. 部署目标与环境要求
- 仓库与发行版：`https://github.com/RiSASic/TunaKVM`（Release Tag：`v0.0.3`）
- 目标二进制：`TunaKVM-Server-Linux-x86_64-v0.0.3`（Linux x86_64；若目标机器为 ARM64/非 x86_64，请从源码 `git clone --branch v0.0.3 https://github.com/RiSASic/TunaKVM.git` 使用 `cargo build --release -p tunakvm-server` 编译）
- 监听端口规划：
  - 控制平面（TLS）：TCP `24880`
  - Relay 兜底转发：TCP `24881`
  - 健康检查（仅本机）：`127.0.0.1:24882`（`GET /healthz`）
- 监听 IP：
  - 若本机用于**家庭/办公室局域网**，自动检测局域网 IP（如 `10.50.10.103` 或 `192.168.x.x`）并绑定该 IP；
  - 若本机为**公网 VPS**，绑定 `0.0.0.0:24880` 与 `0.0.0.0:24881`，并在汇报时告诉我公网 IP。
- 默认设备组名：`HomeStudio`（如我未额外指定，默认免审批自动加入且成员默认开启键鼠/视频/音频/文件/笔/批注权限；若我要求审批模式，则加 `--require-approval`）。

### 2. 严格安全红线
1. **绝不清空或覆盖已有数据目录**：若数据目录中已存在 `server_identity.json` 或 `state.json`，先备份旧二进制和 `state.json`，跳过 `init`，只做二进制平滑升级与重启。
2. 数据目录权限必须设为 `700`，密钥/初始化输出文件权限设为 `600`。
3. 绝不关闭整个系统防火墙；如使用 `ufw` / `firewalld`，仅按需放行 `24880/tcp` 和 `24881/tcp`（并在执行前先告诉我）。

### 3. 推荐执行步骤
1. 检查架构（`uname -m`）、IP（`ip -4 addr`）、端口占用（`ss -tlnp | grep -E '24880|24881|24882'`）与是否已有 `tunakvm-server` 实例。
2. 优先下载官方部署脚本并执行（或按相同步骤手工执行）：
   - 下载：`curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh`
   - 安装（普通用户 systemd 模式）：`bash deploy_tunakvm_server.sh --group-name HomeStudio --systemd user`
   - 若为 root 账号的公网 VPS：`bash deploy_tunakvm_server.sh --bind-ip 0.0.0.0 --group-name HomeStudio --systemd system`
3. 若不使用脚本，则手动完成：
   - 下载 `TunaKVM-Server-Linux-x86_64-v0.0.3` 并核对 `SHA256SUMS.txt`；
   - `tunakvm-server init --data-dir <DATA_DIR> --group-name HomeStudio`（首次）；
   - 配置 systemd `Restart=always` 服务并启动 `tunakvm-server serve --data-dir <DATA_DIR> --bind <IP>:24880 --relay-bind <IP>:24881 --health-bind 127.0.0.1:24882`。

### 4. 必须完成的验收与最终汇报
部署完成后，必须亲自执行以下验收命令并把真实输出汇总给我：
1. `curl -fsS http://127.0.0.1:24882/healthz` 返回 `200 OK`；
2. `tunakvm-server status --data-dir <DATA_DIR>` 返回正常 JSON；
3. `ss -tlnp | grep -E '24880|24881'` 确认两个端口处于 `LISTEN`；
4. 明确给我**客户端接入卡片**：
   - 中央服务器地址：`<公网或局域网IP>:24880`
   - 设备组名：`HomeStudio`
   - 首次生成的高熵组密钥（`TKGRP-...`）与服务端证书指纹（`server_fingerprint`）
   - 常用管理命令（查看成员、审批成员、轮换密钥、调整权限 `member set-permissions`）。
```
