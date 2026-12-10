#!/usr/bin/env bash
# 一键在 Apple Silicon Mac (macOS 14+) 上构建 TunaKVM 2.0 通用发行包：
#   releases/TunaKVM-macOS-AppleSilicon.dmg
#   releases/TunaKVM-macOS-AppleSilicon.tar.gz
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: 此脚本必须在 Apple Silicon Mac (macOS 14+) 上运行。" >&2
  exit 1
fi

echo "==> 1/5 构建 Rust 核心守护进程 (tunakvm-daemon / tunakvm-cli)"
cargo build --release --bin tunakvm-daemon --bin tunakvm-cli

echo "==> 2/5 构建 macOS 原生 Swift 桥接 (tunakvm-macos-displayd / tunakvm-macos-bridge)"
(cd platforms/macos && swift build -c release)

echo "==> 3/5 构建桌面端前端并打包 Tauri TunaKVM.app"
(
  cd apps/desktop-ui
  npm ci
  npm run build
  npx tauri build --bundles app
)

APP_BUNDLE="$(find apps/desktop-ui/src-tauri/target/release/bundle/macos -maxdepth 1 -name '*.app' | head -n 1)"
if [[ -z "$APP_BUNDLE" || ! -d "$APP_BUNDLE" ]]; then
  echo "ERROR: 未找到生成的 TunaKVM.app" >&2
  exit 1
fi

echo "==> 4/5 注入核心二进制到 TunaKVM.app/Contents/Resources/"
RES_DIR="$APP_BUNDLE/Contents/Resources"
mkdir -p "$RES_DIR"
cp target/release/tunakvm-daemon "$RES_DIR/"
cp target/release/tunakvm-cli "$RES_DIR/"
cp platforms/macos/.build/release/tunakvm-macos-displayd "$RES_DIR/" || true
cp platforms/macos/.build/release/tunakvm-macos-bridge "$RES_DIR/" || true
chmod +x "$RES_DIR/tunakvm-daemon" "$RES_DIR/tunakvm-cli" || true

echo "==> 5/5 生成通用发行 DMG 与便携 tar.gz"
mkdir -p releases
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP_BUNDLE" "$STAGE/TunaKVM.app"
ln -s /Applications "$STAGE/Applications"

DMG_OUT="$ROOT/releases/TunaKVM-macOS-AppleSilicon.dmg"
TGZ_OUT="$ROOT/releases/TunaKVM-macOS-AppleSilicon.tar.gz"
rm -f "$DMG_OUT" "$TGZ_OUT"

hdiutil create -volname "TunaKVM 2.0" -srcfolder "$STAGE" -ov -format UDZO "$DMG_OUT"
tar -C "$STAGE" -czf "$TGZ_OUT" TunaKVM.app

echo "==> 完成！产物已输出至："
ls -lh "$DMG_OUT" "$TGZ_OUT"
