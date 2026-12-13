#!/usr/bin/env bash
# TunaKVM 中央组网服务器 (tunakvm-server) 一键部署与升级脚本 (Linux x86_64)
# 用法示例：
#   bash scripts/deploy_tunakvm_server.sh --bind-ip 10.50.10.103 --group-name HomeStudio
#   bash scripts/deploy_tunakvm_server.sh --bind-ip 0.0.0.0 --group-name MyTeam --require-approval --systemd system
set -euo pipefail

VERSION="${TUNAKVM_VERSION:-v0.0.3}"
REPO="${TUNAKVM_REPO:-RiSASic/TunaKVM}"
BIND_IP=""
CONTROL_PORT="24880"
RELAY_PORT="24881"
HEALTH_PORT="24882"
GROUP_NAME="HomeStudio"
REQUIRE_APPROVAL="false"
BIN_SOURCE=""
INSTALL_DIR="${HOME}/.local/bin"
DATA_DIR="${HOME}/.local/share/tunakvm-server"
SYSTEMD_MODE="user" # user | system | none

usage() {
  cat <<EOF
TunaKVM 中央组网服务器一键部署脚本 ($VERSION)

选项：
  --bind-ip <IP>         对外监听 IP（默认自动检测本机局域网 IP，公网 VPS 可填 0.0.0.0 或公网 IP）
  --control-port <PORT>  控制平面 TLS 端口（默认 24880）
  --relay-port <PORT>    Relay 兜底转发端口（默认 24881）
  --health-port <PORT>   本机健康检查 HTTP 端口（默认 24882，仅绑定 127.0.0.1）
  --group-name <NAME>    首次初始化创建的设备组名称（默认 HomeStudio）
  --require-approval     启用成员审批模式（新设备加入需管理员批准）
  --bin <PATH>           使用本地已有的 tunakvm-server 二进制路径（不填则自动从 GitHub Release 下载）
  --install-dir <DIR>    安装目录（user 模式默认 ~/.local/bin，system 模式默认 /usr/local/bin）
  --data-dir <DIR>       数据目录（保存身份密钥/成员名录，升级不覆盖）
  --systemd <MODE>       服务托管方式：user（默认）| system（需 root）| none
  -h, --help             显示帮助
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bind-ip) BIND_IP="$2"; shift 2 ;;
    --control-port) CONTROL_PORT="$2"; shift 2 ;;
    --relay-port) RELAY_PORT="$2"; shift 2 ;;
    --health-port) HEALTH_PORT="$2"; shift 2 ;;
    --group-name) GROUP_NAME="$2"; shift 2 ;;
    --require-approval) REQUIRE_APPROVAL="true"; shift ;;
    --bin) BIN_SOURCE="$2"; shift 2 ;;
    --install-dir) INSTALL_DIR="$2"; shift 2 ;;
    --data-dir) DATA_DIR="$2"; shift 2 ;;
    --systemd) SYSTEMD_MODE="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "未知参数: $1" >&2; usage; exit 1 ;;
  esac
done

if [[ "$SYSTEMD_MODE" == "system" ]]; then
  [[ "$(id -u)" -eq 0 ]] || { echo "ERROR: --systemd system 需要使用 root 权限运行" >&2; exit 1; }
  [[ "$INSTALL_DIR" == "${HOME}/.local/bin" ]] && INSTALL_DIR="/usr/local/bin"
  [[ "$DATA_DIR" == "${HOME}/.local/share/tunakvm-server" ]] && DATA_DIR="/var/lib/tunakvm-server"
fi

if [[ -z "$BIND_IP" ]]; then
  BIND_IP="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for(i=1;i<=NF;i++) if($i=="src") print $(i+1)}' | head -n1 || true)"
  [[ -n "$BIND_IP" ]] || BIND_IP="0.0.0.0"
fi

mkdir -p "$INSTALL_DIR" "$DATA_DIR"
chmod 700 "$DATA_DIR"
TARGET_BIN="${INSTALL_DIR}/tunakvm-server"

echo "==> [1/5] 获取 tunakvm-server 二进制..."
if [[ -n "$BIN_SOURCE" ]]; then
  [[ -f "$BIN_SOURCE" ]] || { echo "ERROR: 找不到指定二进制: $BIN_SOURCE" >&2; exit 1; }
  TMP_BIN="$BIN_SOURCE"
else
  URL="https://github.com/${REPO}/releases/download/${VERSION}/TunaKVM-Server-Linux-x86_64-${VERSION}"
  TMP_BIN="$(mktemp)"
  trap 'rm -f "$TMP_BIN"' EXIT
  echo "    下载: $URL"
  curl -fL --retry 3 "$URL" -o "$TMP_BIN"
fi

# 备份旧版本（如存在）
if [[ -x "$TARGET_BIN" ]]; then
  cp -p "$TARGET_BIN" "${TARGET_BIN}.bak.$(date +%Y%m%d%H%M%S)"
fi

# 先停止旧进程再替换，避免 Text file busy
if [[ "$SYSTEMD_MODE" == "user" ]] && systemctl --user is-active --quiet tunakvm-server.service 2>/dev/null; then
  systemctl --user stop tunakvm-server.service
elif [[ "$SYSTEMD_MODE" == "system" ]] && systemctl is-active --quiet tunakvm-server.service 2>/dev/null; then
  systemctl stop tunakvm-server.service
fi

install -m 755 "$TMP_BIN" "$TARGET_BIN"
echo "    已安装: $TARGET_BIN (SHA-256: $(sha256sum "$TARGET_BIN" | awk '{print $1}'))"

echo "==> [2/5] 初始化数据目录与默认设备组（已有数据绝不覆盖）..."
INIT_OUT_FILE="${DATA_DIR}/init_output.json"
if [[ ! -f "${DATA_DIR}/server_identity.json" ]]; then
  INIT_ARGS=(init --data-dir "$DATA_DIR" --group-name "$GROUP_NAME")
  if [[ "$REQUIRE_APPROVAL" == "true" ]]; then
    INIT_ARGS+=(--require-approval)
  fi
  "$TARGET_BIN" "${INIT_ARGS[@]}" | tee "$INIT_OUT_FILE"
  chmod 600 "$INIT_OUT_FILE"
  echo "    首次初始化完成！请妥善保存上方 join_key 与 server_fingerprint（也已保存在 ${INIT_OUT_FILE}）。"
else
  echo "    检测到已有身份与成员数据（${DATA_DIR}/server_identity.json），跳过初始化以保护现有设备组。"
fi

echo "==> [3/5] 配置服务托管（模式: ${SYSTEMD_MODE}）..."
EXEC_CMD="${TARGET_BIN} serve --data-dir ${DATA_DIR} --bind ${BIND_IP}:${CONTROL_PORT} --relay-bind ${BIND_IP}:${RELAY_PORT} --health-bind 127.0.0.1:${HEALTH_PORT}"

if [[ "$SYSTEMD_MODE" == "user" ]]; then
  UNIT_DIR="${HOME}/.config/systemd/user"
  mkdir -p "$UNIT_DIR"
  cat > "${UNIT_DIR}/tunakvm-server.service" <<EOF
[Unit]
Description=TunaKVM Central Group & Relay Server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=${EXEC_CMD}
Restart=always
RestartSec=2
LimitNOFILE=65536

[Install]
WantedBy=default.target
EOF
  systemctl --user daemon-reload
  systemctl --user enable --now tunakvm-server.service
elif [[ "$SYSTEMD_MODE" == "system" ]]; then
  cat > /etc/systemd/system/tunakvm-server.service <<EOF
[Unit]
Description=TunaKVM Central Group & Relay Server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=${EXEC_CMD}
Restart=always
RestartSec=2
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF
  systemctl daemon-reload
  systemctl enable --now tunakvm-server.service
else
  nohup $EXEC_CMD >"${DATA_DIR}/server.log" 2>&1 </dev/null &
  echo "    已以 nohup 后台启动，日志位于 ${DATA_DIR}/server.log"
fi

echo "==> [4/5] 验收服务健康状态..."
sleep 1.5
if curl -fsS "http://127.0.0.1:${HEALTH_PORT}/healthz" >/dev/null 2>&1; then
  echo "    健康探针 PASS: http://127.0.0.1:${HEALTH_PORT}/healthz -> $(curl -fsS "http://127.0.0.1:${HEALTH_PORT}/healthz")"
else
  echo "    WARNING: 健康探针未响应，请检查日志（journalctl -u tunakvm-server 或 ${DATA_DIR}/server.log）" >&2
fi

echo "==> [5/5] 部署完成！客户端接入信息："
echo "    中央服务器地址 : ${BIND_IP}:${CONTROL_PORT}"
echo "    Relay 转发端口 : ${BIND_IP}:${RELAY_PORT} (TCP)"
echo "    数据目录       : ${DATA_DIR}"
echo "    请确认防火墙已放行 TCP ${CONTROL_PORT} 与 TCP ${RELAY_PORT}。"
echo "    查看设备组列表 : ${TARGET_BIN} group list --data-dir ${DATA_DIR}"
echo "    轮换高熵组密钥 : ${TARGET_BIN} group rotate-key --data-dir ${DATA_DIR} --group-id <GROUP_ID>"
