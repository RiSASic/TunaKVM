#!/usr/bin/env bash
# 构建 TunaKVM Linux x86_64 发行包（daemon + CLI + 配置 + 可选 Tauri 桌面端）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ -d "$ROOT/.toolchain/linux/cargo/bin" ]]; then
  export CARGO_HOME="$ROOT/.toolchain/linux/cargo"
  export RUSTUP_HOME="$ROOT/.toolchain/linux/rustup"
  export PATH="$CARGO_HOME/bin:$PATH"
fi

echo "==> 1/3 构建 Rust 核心守护进程与 CLI (x86_64 Linux)"
cargo build --release --bin tunakvm-daemon --bin tunakvm-cli --offline

echo "==> 2/3 构建桌面端前端静态资源"
(
  cd apps/desktop-ui
  npm run build
)

echo "==> 3/3 打包 releases/v0.0.3-local/TunaKVM-Linux-x86_64.tar.gz 与 .deb"
mkdir -p releases/v0.0.3-local
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

PKG_DIR="$STAGE/tunakvm-linux-x86_64"
mkdir -p "$PKG_DIR/bin" "$PKG_DIR/share/tunakvm"
cp target/release/tunakvm-daemon "$PKG_DIR/bin/"
cp target/release/tunakvm-cli "$PKG_DIR/bin/"
cp apps/desktop-ui/src-tauri/resources/default_node.toml "$PKG_DIR/share/tunakvm/"
cp -R apps/desktop-ui/dist "$PKG_DIR/share/tunakvm/frontend"
chmod +x "$PKG_DIR/bin/tunakvm-daemon" "$PKG_DIR/bin/tunakvm-cli"

cat > "$PKG_DIR/INSTALL_LINUX.txt" <<'EOF'
TunaKVM Linux x86_64 (X11) 安装与使用说明
========================================
1. 二进制位置：
   - bin/tunakvm-daemon  核心守护进程（X11 键鼠捕获/注入、QUIC、设备组、局域网发现）
   - bin/tunakvm-cli     命令行工具（配对、状态查询、局域网发现）
2. 快速运行：
   mkdir -p ~/.config/tunakvm
   cp share/tunakvm/default_node.toml ~/.config/tunakvm/node.toml
   ./bin/tunakvm-daemon --config ~/.config/tunakvm/node.toml
3. 防火墙放行建议（UFW / firewalld，无需关闭系统防火墙）：
   sudo ufw allow in on <LAN_IFACE> proto udp to any port 24872:24874
4. 说明：
   - 当前 Linux 平台基于 X11（XTest / XRecord / XFixes），Wayland 尚未实现。
   - 如需构建 Tauri 桌面 GUI，请先安装 libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev，
     再执行：cd apps/desktop-ui && npx tauri build --config src-tauri/tauri.linux.conf.json
EOF

TGZ_OUT="$ROOT/releases/v0.0.3-local/TunaKVM-Linux-x86_64.tar.gz"
rm -f "$TGZ_OUT"
tar -C "$STAGE" -czf "$TGZ_OUT" tunakvm-linux-x86_64

if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ROOT="$STAGE/deb"
  mkdir -p "$DEB_ROOT/DEBIAN" "$DEB_ROOT/usr/local/bin" "$DEB_ROOT/usr/local/share/tunakvm"
  cp target/release/tunakvm-daemon "$DEB_ROOT/usr/local/bin/"
  cp target/release/tunakvm-cli "$DEB_ROOT/usr/local/bin/"
  cp apps/desktop-ui/src-tauri/resources/default_node.toml "$DEB_ROOT/usr/local/share/tunakvm/"
  chmod 755 "$DEB_ROOT/usr/local/bin/tunakvm-daemon" "$DEB_ROOT/usr/local/bin/tunakvm-cli"
  cat > "$DEB_ROOT/DEBIAN/control" <<'EOF'
Package: tunakvm
Version: 0.0.3~dev
Section: net
Priority: optional
Architecture: amd64
Maintainer: TunaKVM Maintainers <maintainers@tunakvm.io>
Description: TunaKVM cross-platform LAN KVM daemon and CLI (X11)
 Authenticated mTLS QUIC LAN keyboard/mouse sharing, device groups,
 and multi-path LAN discovery for Linux x86_64 (X11).
EOF
  DEB_OUT="$ROOT/releases/v0.0.3-local/TunaKVM-Linux-x86_64.deb"
  rm -f "$DEB_OUT"
  dpkg-deb --build --root-owner-group "$DEB_ROOT" "$DEB_OUT"
fi

ls -lh "$ROOT/releases/v0.0.3-local"/TunaKVM-Linux-x86_64.*
