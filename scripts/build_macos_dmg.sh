#!/usr/bin/env bash
# 一键在 Apple Silicon Mac (macOS 14+) 上构建 TunaKVM 通用发行包：
#   releases/v${VERSION}/TunaKVM-macOS-AppleSilicon.dmg
#   releases/v${VERSION}/TunaKVM-macOS-AppleSilicon.tar.gz
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "ERROR: 此脚本必须在 Apple Silicon Mac (macOS 14+) 上运行。" >&2
  exit 1
fi

export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

VERSION="$(node -p "require('./apps/desktop-ui/src-tauri/tauri.macos.conf.json').version || require('./apps/desktop-ui/src-tauri/tauri.conf.json').version")"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9.-]+)?$ ]]

echo "==> 1/5 构建 Rust 核心守护进程 (tunakvm-daemon / tunakvm-cli)"
cargo build --locked --release --bin tunakvm-daemon --bin tunakvm-cli

echo "==> 2/5 构建 macOS 原生 Swift 辅助进程 (tunakvm-macos-displayd / tunakvm-macos-bridge)"
(cd platforms/macos && swift build -c release)

for bin in \
  target/release/tunakvm-daemon \
  target/release/tunakvm-cli \
  platforms/macos/.build/release/tunakvm-macos-displayd \
  platforms/macos/.build/release/tunakvm-macos-bridge; do
  if [[ ! -x "$bin" ]]; then
    echo "ERROR: 必需的二进制产物缺失或不可执行: $bin" >&2
    exit 1
  fi
done

echo "==> 3/5 构建桌面端前端并打包 Tauri TunaKVM.app"
(
  cd apps/desktop-ui
  if [[ ! -d node_modules ]]; then
    npm install --no-audit --no-fund
  fi
  npm run build
  npx tauri build --bundles app --config src-tauri/tauri.macos.conf.json
)

APP_BUNDLE="apps/desktop-ui/src-tauri/target/release/bundle/macos/TunaKVM.app"
if [[ -z "$APP_BUNDLE" || ! -d "$APP_BUNDLE" ]]; then
  echo "ERROR: 未找到生成的 TunaKVM.app" >&2
  exit 1
fi

echo "==> 4/5 清理跨平台残留并严格注入核心与 Swift 辅助二进制到 TunaKVM.app/Contents/Resources/"
RES_DIR="$APP_BUNDLE/Contents/Resources"
mkdir -p "$RES_DIR"
# 清除因 tauri.conf.json 合并可能带入的 Windows 二进制，保持 macOS 包纯净
rm -f "$RES_DIR"/*.exe "$RES_DIR"/*.dll "$RES_DIR/OPUS_COPYING.txt"

cp -f target/release/tunakvm-daemon "$RES_DIR/tunakvm-daemon"
cp -f target/release/tunakvm-cli "$RES_DIR/tunakvm-cli"
cp -f platforms/macos/.build/release/tunakvm-macos-displayd "$RES_DIR/tunakvm-macos-displayd"
cp -f platforms/macos/.build/release/tunakvm-macos-bridge "$RES_DIR/tunakvm-macos-bridge"
cp -f scripts/setup_macos_local_signing.sh "$RES_DIR/setup_macos_local_signing.sh"
chmod 755 \
  "$RES_DIR/tunakvm-daemon" \
  "$RES_DIR/tunakvm-cli" \
  "$RES_DIR/tunakvm-macos-displayd" \
  "$RES_DIR/tunakvm-macos-bridge" \
  "$RES_DIR/setup_macos_local_signing.sh"

for required in tunakvm-daemon tunakvm-cli tunakvm-macos-displayd tunakvm-macos-bridge; do
  if [[ ! -x "$RES_DIR/$required" ]]; then
    echo "ERROR: 打包校验失败，缺少可执行文件: $RES_DIR/$required" >&2
    exit 1
  fi
done

echo "==> 4.5/5 对辅助进程与 TunaKVM.app 执行完整 Bundle 密封签名与校验"
SIGN_ID="${APPLE_SIGNING_IDENTITY:-}"
SIGN_KEYCHAIN=""
LOCAL_CERT_USED=false
if [[ -z "$SIGN_ID" ]]; then
  LOCAL_HASH="$(security find-identity -p codesigning /Library/Keychains/System.keychain 2>/dev/null | awk '/"TunaKVM Local Signing"/{print $2; exit}' || true)"
  if [[ -n "$LOCAL_HASH" ]]; then
    SIGN_ID="$LOCAL_HASH"
    SIGN_KEYCHAIN="/Library/Keychains/System.keychain"
    LOCAL_CERT_USED=true
  elif security find-identity -v -p codesigning 2>/dev/null | grep -q "TunaKVM Local Signing"; then
    SIGN_ID="TunaKVM Local Signing"
    LOCAL_CERT_USED=true
  else
    SIGN_ID="-"
  fi
fi
echo "    使用签名身份: $SIGN_ID${SIGN_KEYCHAIN:+ (keychain: $SIGN_KEYCHAIN)}"
SIGN_ARGS=(--force --sign "$SIGN_ID")
if [[ -n "$SIGN_KEYCHAIN" ]]; then
  SIGN_ARGS+=(--keychain "$SIGN_KEYCHAIN")
fi
if [[ "$SIGN_ID" != "-" && "$LOCAL_CERT_USED" != "true" ]]; then
  SIGN_ARGS+=(--options runtime --timestamp)
fi
for bin in tunakvm-daemon tunakvm-cli tunakvm-macos-displayd tunakvm-macos-bridge; do
  codesign "${SIGN_ARGS[@]}" --identifier "io.tunakvm.desktop.$bin" "$RES_DIR/$bin"
done
codesign "${SIGN_ARGS[@]}" --deep --identifier io.tunakvm.desktop "$APP_BUNDLE"
codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"

echo "==> 5/5 生成通用发行 DMG 与便携 tar.gz"
mkdir -p "releases/v${VERSION}"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP_BUNDLE" "$STAGE/TunaKVM.app"
ln -s /Applications "$STAGE/Applications"
cat > "$STAGE/首次打开说明.txt" <<'EOF'
TunaKVM macOS (Apple Silicon) 首次打开说明
========================================
1. 将 TunaKVM.app 拖入右侧 Applications（应用程序）文件夹。
2. 若系统报告签名或完整性问题，请停止安装，核对安装包来源和校验值，保留系统安全设置。
3. 首次运行请在「系统设置 -> 隐私与安全性」中按需开启：屏幕录制、辅助功能、输入监控。
EOF

DMG_OUT="$ROOT/releases/v${VERSION}/TunaKVM-macOS-AppleSilicon.dmg"
TGZ_OUT="$ROOT/releases/v${VERSION}/TunaKVM-macOS-AppleSilicon.tar.gz"
if [[ -e "$DMG_OUT" || -e "$TGZ_OUT" ]]; then
  echo "已有同版本产物，请先核对并归档。" >&2
  exit 1
fi

hdiutil create -volname "TunaKVM" -srcfolder "$STAGE" -format UDZO "$DMG_OUT"
hdiutil verify "$DMG_OUT"
tar -C "$STAGE" -czf "$TGZ_OUT" TunaKVM.app

echo "==> 完成！产物已输出至："
ls -lh "$DMG_OUT" "$TGZ_OUT"
