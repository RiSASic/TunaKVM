#!/usr/bin/env bash
# Optional one-time macOS setup script (requires sudo in user's Terminal):
# 1. Creates & trusts a persistent local "TunaKVM Local Signing" code-signing certificate
#    in System.keychain so future TunaKVM.app rebuilds retain macOS TCC permissions.
# 2. Re-signs /Applications/TunaKVM.app with that certificate and resets stale ad-hoc TCC entries.
# 3. Registers the Aqua-session LaunchAgent for background login autostart.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: macOS only" >&2
  exit 1
fi

CERT_NAME="TunaKVM Local Signing"
APP_BUNDLE="/Applications/TunaKVM.app"
USER_NAME="${SUDO_USER:-$(id -un)}"
USER_HOME="$(dscl . -read "/Users/$USER_NAME" NFSHomeDirectory | awk '{print $2}')"
USER_UID="$(id -u "$USER_NAME")"

if ! security find-identity -v -p codesigning /Library/Keychains/System.keychain 2>/dev/null | grep -q "$CERT_NAME"; then
  echo "==> Creating persistent local code-signing certificate: $CERT_NAME"
  TMP="$(mktemp -d)"
  trap 'rm -rf "$TMP"' EXIT
  cat > "$TMP/cert.cnf" <<'EOF'
[ req ]
default_bits       = 2048
distinguished_name = dn
x509_extensions    = codesign_ext
prompt             = no

[ dn ]
CN = TunaKVM Local Signing

[ codesign_ext ]
basicConstraints = critical, CA:false
keyUsage         = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
  openssl req -x509 -newkey rsa:2048 -nodes \
    -keyout "$TMP/key.pem" -out "$TMP/cert.pem" \
    -days 3650 -config "$TMP/cert.cnf" >/dev/null 2>&1
  openssl pkcs12 -export -legacy \
    -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
    -passout pass:tunakvm -out "$TMP/cert.p12" >/dev/null 2>&1
  sudo security import "$TMP/cert.p12" -k /Library/Keychains/System.keychain -P tunakvm -T /usr/bin/codesign
  sudo security add-trusted-cert -d -r trustRoot -p codeSign -k /Library/Keychains/System.keychain "$TMP/cert.pem"
  echo "    Certificate installed and trusted in System.keychain."
else
  echo "==> Certificate '$CERT_NAME' already present in System.keychain."
fi

if [[ -d "$APP_BUNDLE" ]]; then
  echo "==> Signing $APP_BUNDLE with '$CERT_NAME'"
  RES="$APP_BUNDLE/Contents/Resources"
  for bin in tunakvm-daemon tunakvm-cli tunakvm-macos-displayd tunakvm-macos-bridge; do
    [[ -x "$RES/$bin" ]] && sudo codesign --force --sign "$CERT_NAME" --identifier "io.tunakvm.desktop.$bin" "$RES/$bin"
  done
  sudo codesign --force --sign "$CERT_NAME" --deep --identifier io.tunakvm.desktop "$APP_BUNDLE"
  codesign --verify --deep --strict --verbose=2 "$APP_BUNDLE"
  sudo -u "$USER_NAME" tccutil reset All io.tunakvm.desktop || true
fi

PLIST="$USER_HOME/Library/LaunchAgents/io.tunakvm.desktop.login.plist"
mkdir -p "$(dirname "$PLIST")"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>io.tunakvm.desktop.login</string>
<key>AssociatedBundleIdentifiers</key><array><string>io.tunakvm.desktop</string></array>
<key>ProgramArguments</key><array><string>/Applications/TunaKVM.app/Contents/MacOS/tunakvm-desktop-ui</string><string>--minimized</string></array>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>Crashed</key><true/></dict>
</dict></plist>
EOF
chown "$USER_NAME:staff" "$PLIST"
plutil -lint "$PLIST"
sudo -u "$USER_NAME" launchctl bootout "gui/$USER_UID/io.tunakvm.desktop.login" 2>/dev/null || true
sudo -u "$USER_NAME" launchctl bootstrap "gui/$USER_UID" "$PLIST" || true
echo "==> Done! LaunchAgent registered and persistent local signing configured."
