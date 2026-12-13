# TunaKVM 中央组网服务器部署与运维手册 (`SERVER_DEPLOY_GUIDE.md`)

TunaKVM `v0.0.3` 起采用 **「中央服务器控制平面 + 局域网/P2P 优先数据平面 + 按需 Relay 兜底」** 架构。
`tunakvm-server` 是一个极轻量的单文件 Rust 服务（内存占用仅 ~4–6 MiB，零外部数据库依赖），可部署在家庭 Linux 主机、软路由、NAS 或公网 VPS 上。

> 💡 **懒人通道**：如果你想直接让 AI 代理全自动帮你装好，直接复制 [AI_SERVER_DEPLOY_PROMPT.md](AI_SERVER_DEPLOY_PROMPT.md) 中的提示词即可。

---

## 一、一键部署（Linux x86_64）

### 方式 1：局域网主机（普通用户 `systemd --user` 托管，推荐）
```bash
curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
bash deploy_tunakvm_server.sh --group-name HomeStudio --systemd user
```

### 方式 2：公网 VPS（root 系统级 `systemd` 托管）
```bash
curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
sudo bash deploy_tunakvm_server.sh --bind-ip 0.0.0.0 --group-name HomeStudio --systemd system
```

### 方式 3：使用本地已下载二进制离线部署
```bash
bash scripts/deploy_tunakvm_server.sh \
  --bin ./TunaKVM-Server-Linux-x86_64-v0.0.3 \
  --bind-ip 10.50.10.103 \
  --group-name HomeStudio
```

---

## 二、端口与防火墙说明

| 端口 | 协议 | 用途 | 是否需要对外放行 |
|---|---|---|---|
| `24880` | TCP (TLS) | 控制平面（成员注册、心跳、证书与地址协调） | **需要**（对客户端网段或公网放行） |
| `24881` | TCP | Relay 兜底中继转发（跨网直连失败时使用） | **需要** |
| `24882` | TCP (HTTP) | 本机健康探针 `GET /healthz` | **不需要**（仅绑定 `127.0.0.1`） |

`ufw` 放行示例：
```bash
sudo ufw allow 24880/tcp comment "TunaKVM control"
sudo ufw allow 24881/tcp comment "TunaKVM relay"
```

---

## 三、客户端接入方式

部署脚本在首次初始化时会输出并保存 `init_output.json`，包含：
- **中央服务器地址**：`<服务器IP>:24880`
- **高熵加入密钥**：`TKGRP-...`

在 Windows / macOS / Linux 桌面客户端中：
1. 打开 **「协同总控台 → 中央组网服务器 → 配置并加入」**；
2. 填写服务器地址、高熵组密钥和设备名称，点击加入；
3. 同组内在线设备将自动同步 mTLS 证书、主机名并建立优先走 LAN 直连的加密通道。

---

## 四、常用运维与权限管理命令

以下以默认数据目录 `DATA_DIR=~/.local/share/tunakvm-server` 为例：

```bash
# 1. 查看服务与成员概况
tunakvm-server status --data-dir "$DATA_DIR"

# 2. 查看所有设备组
tunakvm-server group list --data-dir "$DATA_DIR"

# 3. 创建新的设备组（可选 --require-approval 开启管理员审批）
tunakvm-server group create --data-dir "$DATA_DIR" --name StudioTeam --require-approval

# 4. 轮换设备组高熵加入密钥（不影响已在线成员）
tunakvm-server group rotate-key --data-dir "$DATA_DIR" --group-id "<GROUP_ID>"

# 5. 查看组内成员列表与权限
tunakvm-server member list --data-dir "$DATA_DIR" --group-id "<GROUP_ID>"

# 6. 审批 / 拒绝 / 吊销成员
tunakvm-server member approve --data-dir "$DATA_DIR" --group-id "<GROUP_ID>" --device-id "<DEVICE_ID>"
tunakvm-server member reject  --data-dir "$DATA_DIR" --group-id "<GROUP_ID>" --device-id "<DEVICE_ID>"
tunakvm-server member revoke  --data-dir "$DATA_DIR" --group-id "<GROUP_ID>" --device-id "<DEVICE_ID>"

# 7. 精细调整单个成员权限（v0.0.3 新增 CLI，默认审批通过后全部为 true）
tunakvm-server member set-permissions --data-dir "$DATA_DIR" \
  --group-id "<GROUP_ID>" --device-id "<DEVICE_ID>" \
  --allow-input true --allow-video true --allow-audio true \
  --allow-file true --allow-pen true --allow-annotate true
```

---

## 五、备份与无损升级

- 只需定期备份 `$DATA_DIR`（包含 `server_identity.json`、`admin.token`、`state.json`）。
- 升级新版本时重新运行 `deploy_tunakvm_server.sh`，脚本会自动备份旧二进制并保留全部已有成员与密钥。
