#!/usr/bin/env bash
# Bundled macOS privileged setup helper invoked from TunaKVM -> 环境检查
# (via macOS native Administrator / Touch ID authorization dialog) or sudo:
# 1. Creates & trusts a persistent local "TunaKVM Local Signing" code-signing cert in System.keychain.
# 2. Atomically re-signs a staging copy of TunaKVM.app, verifies codesign, and swaps it in place.
# 3. Resets stale ad-hoc TCC entries so the user's grants bind to the permanent certificate.
# 4. Registers the Aqua-session LaunchAgent for background login autostart.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: macOS only" >&2
  exit 1
fi

CERT_NAME="TunaKVM Local Signing"
APP_BUNDLE="${1:-/Applications/TunaKVM.app}"
USER_NAME="${2:-${SUDO_USER:-$(stat -f '%Su' /dev/console 2>/dev/null || id -un)}}"
USER_UID="${3:-$(id -u "$USER_NAME")}"
USER_HOME="${4:-$(dscl . -read "/Users/$USER_NAME" NFSHomeDirectory | awk '{print $2}')}"

# Basic path safety: only sign a real TunaKVM.app bundle.
if [[ ! -d "$APP_BUNDLE" || "$(basename "$APP_BUNDLE")" != "TunaKVM.app" ]]; then
  echo "ERROR: Invalid TunaKVM.app path: $APP_BUNDLE" >&2
  exit 2
fi
if [[ -z "$USER_NAME" || "$USER_NAME" == "root" || ! -d "$USER_HOME" ]]; then
  echo "ERROR: Unable to resolve desktop user account" >&2
  exit 2
fi

find_cert_hash() {
  /usr/bin/security find-identity -p codesigning /Library/Keychains/System.keychain 2>/dev/null \
    | awk -v name="\"$CERT_NAME\"" 'index($0, name) { print $2; exit }'
}

CERT_HASH="$(find_cert_hash || true)"
if [[ -z "$CERT_HASH" ]]; then
  TMP="$(/usr/bin/mktemp -d)"
  chmod 700 "$TMP"
  PASS="$(/usr/bin/openssl rand -hex 16)"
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
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes \
    -keyout "$TMP/key.pem" -out "$TMP/cert.pem" \
    -days 3650 -config "$TMP/cert.cnf" >/dev/null 2>&1
  # Use Apple's /usr/bin/openssl (LibreSSL) which exports macOS-compatible PKCS#12 directly.
  /usr/bin/openssl pkcs12 -export \
    -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
    -passout "pass:$PASS" -out "$TMP/cert.p12" >/dev/null 2>&1

  # Import into System.keychain allowing /usr/bin/codesign without interactive trust prompt.
  # Signing by SHA-1 hash generates a stable leaf-certificate Designated Requirement for TCC
  # without calling SecTrustSettingsSetTrustSettings (which macOS blocks under osascript).
  /usr/bin/security import "$TMP/cert.p12" \
    -k /Library/Keychains/System.keychain \
    -P "$PASS" -T /usr/bin/codesign >/dev/null

  CERT_HASH="$(find_cert_hash || true)"
fi

if [[ -z "$CERT_HASH" ]]; then
  echo "ERROR: Failed to locate imported certificate identity '$CERT_NAME'" >&2
  exit 3
fi

# Atomically re-sign a staging copy to avoid mutating pages of the running executable in place.
PARENT_DIR="$(dirname "$APP_BUNDLE")"
STAGING="$PARENT_DIR/.TunaKVM.resign.$$.app"
BACKUP="$PARENT_DIR/.TunaKVM.backup.$$.app"
cleanup_stage() {
  rm -rf "$STAGING" "$BACKUP"
  [[ -n "${TMP:-}" ]] && rm -rf "$TMP"
}
trap cleanup_stage EXIT

/usr/bin/ditto "$APP_BUNDLE" "$STAGING"
RES="$STAGING/Contents/Resources"
for bin in tunakvm-daemon tunakvm-cli tunakvm-macos-displayd tunakvm-macos-bridge; do
  if [[ -x "$RES/$bin" ]]; then
    /usr/bin/codesign --force --sign "$CERT_HASH" --keychain /Library/Keychains/System.keychain \
      --identifier "io.tunakvm.desktop.$bin" "$RES/$bin"
  fi
done
/usr/bin/codesign --force --sign "$CERT_HASH" --keychain /Library/Keychains/System.keychain \
  --deep --identifier io.tunakvm.desktop "$STAGING"
/usr/bin/codesign --verify --deep --strict "$STAGING"
chown -R "$USER_NAME:admin" "$STAGING"

mv "$APP_BUNDLE" "$BACKUP"
if ! mv "$STAGING" "$APP_BUNDLE"; then
  mv "$BACKUP" "$APP_BUNDLE" || true
  echo "ERROR: Failed to replace $APP_BUNDLE" >&2
  exit 3
fi
rm -rf "$BACKUP"

# Clear stale ad-hoc TCC records so macOS binds future grants to the persistent certificate.
/usr/bin/sudo -u "$USER_NAME" /usr/bin/tccutil reset All io.tunakvm.desktop >/dev/null 2>&1 || true

# Register Aqua-session LaunchAgent for background login autostart.
PLIST="$USER_HOME/Library/LaunchAgents/io.tunakvm.desktop.login.plist"
mkdir -p "$(dirname "$PLIST")"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>io.tunakvm.desktop.login</string>
<key>AssociatedBundleIdentifiers</key><array><string>io.tunakvm.desktop</string></array>
<key>ProgramArguments</key><array><string>$APP_BUNDLE/Contents/MacOS/tunakvm-desktop-ui</string><string>--minimized</string></array>
<key>LimitLoadToSessionType</key><string>Aqua</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>Crashed</key><true/></dict>
</dict></plist>
EOF
chown "$USER_NAME:staff" "$PLIST"
/usr/bin/plutil -lint "$PLIST" >/dev/null
/usr/bin/sudo -u "$USER_NAME" /bin/launchctl enable "gui/$USER_UID/io.tunakvm.desktop.login" >/dev/null 2>&1 || true
if ! /usr/bin/sudo -u "$USER_NAME" /bin/launchctl print "gui/$USER_UID/io.tunakvm.desktop.login" >/dev/null 2>&1; then
  /usr/bin/sudo -u "$USER_NAME" /bin/launchctl bootstrap "gui/$USER_UID" "$PLIST" >/dev/null 2>&1 || true
fi
echo "OK"
