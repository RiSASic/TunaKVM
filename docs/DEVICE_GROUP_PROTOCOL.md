# TunaKVM 设备组协议与数据结构说明

## 1. 设计目标与去中心化原则

TunaKVM 设备组用于解决多台设备（Windows / Linux / macOS / Android）逐台重复输入配对密钥的痛点，同时严格坚持**去中心化点对点直连架构**：

- **设备组只负责身份、成员目录、发现与授权，不是中心转发服务器**。
- 新设备只需通过任意一台现有组成员完成一次原有 SPAKE2 配对，获批后即可获得签名后的全组成员目录（`GroupRoster`），并依据各成员独立证书直接建立点对点 QUIC mTLS 连接。
- 任意节点（包括组管理员）离线后，其余组成员依然可以直接互通。
- 完全兼容原有静态 `[[trusted_peers]]` 单独配对模式，已配对的 Windows 设备无需重新配对。

## 2. 核心数据结构（`crates/tunakvm-protocol/src/group.rs`）

| 结构/字段 | 说明 |
| --- | --- |
| `GroupID` (`group_id`) | 设备组唯一随机标识（`grp-<32位十六进制>`） |
| `GroupName` (`group_name`) | 设备组人类可读名称 |
| `DeviceID` (`device_id`) | 设备独立 X.509 DER 证书的 SHA-256 指纹（64 位十六进制），不依赖 IP |
| `DeviceCertificate` (`device_certificate_hex`) | 设备独立 DER 证书，供组内其他设备固定证书直连 |
| `MembershipCredential` (`membership`) | 由组管理员 Ed25519 私钥签发的组成员凭据（含 `group_id`、`device_id`、`role`、`permissions`、`issued_at_unix`、`issuer_device_id`、`signature_hex`） |
| `GroupRole` (`role`) | `admin`（组管理员）、`member`（普通成员）、`restricted`（受限成员） |
| `DevicePermissions` (`permissions`) | 设备级独立权限：`can_invite`、`allow_input`、`allow_display`、`allow_clipboard`、`allow_audio`、`allow_files` |
| `PeerEndpoints` (`endpoints`) | 同一设备的多个可达局域网地址列表（`IP:PORT`），DHCP 变更时刷新而不丢失身份 |
| `RosterVersion` (`roster_version`) | 单调递增的成员目录版本号，防旧目录回放 |
| `revoked_device_ids` | 已撤销成员设备指纹列表 |

## 3. 安全模型与凭据存储

1. **绝不共享私钥**：每台设备始终保留独立的 mTLS 证书与私钥；组管理员的 Ed25519 签发私钥仅保存在管理员本机，绝不复制到任何其他成员。
2. **禁止仅凭 Group ID 加入**：新设备必须先与已有授权成员完成 SPAKE2 配对（绑定双方真实 TLS 证书），随后由管理员签发 `MembershipCredential` 与新版 `GroupRoster`。
3. **撤销生效**：成员被移除或离开组后，其 `device_id` 写入 `revoked_device_ids` 并递增 `roster_version`；各端收到同步目录后立即断开该成员活跃 QUIC 连接并从 mTLS 信任集移除（**运行期热更新，无需重启守护进程**）。
4. **各平台安全存储**：
   - Windows：DPAPI（`CryptProtectData`）
   - macOS：Keychain / 权限受限封装存储
   - Linux：权限 `0600` 本地封装存储
   - Android：应用私有目录 `0600` + Android 身份目录隔离

## 4. IPC RPC 与组内点对点同步

- 本地 IPC JSON-RPC 方法：
  - `group.status`：查看当前设备组状态、成员列表、在线/离线状态与权限
  - `group.create`：创建设备组，本机成为组管理员
  - `group.invite`：批准已 SPAKE2 配对的设备加入并签发凭据
  - `group.import_roster`：验证管理员签名并导入成员目录，立即热更新 QUIC 信任集
  - `group.remove_member`：移除并撤销成员
  - `group.set_permissions`：修改成员角色与邀请/设备权限
  - `group.sync`：向所有在线组成员广播最新签名目录
  - `group.leave`：退出当前设备组
- 远端 QUIC 控制信道：`Control::ModuleRequest` 支持 `group.roster.sync`，接收端强制校验管理员 Ed25519 签名与单调 `roster_version` 后才接受更新。


## 0.0.3-dev 本地补充

[设备组与签名目录](v0.0.3/LOCAL.md)
