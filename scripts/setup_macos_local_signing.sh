#!/usr/bin/env bash
# Bundled macOS privileged signing helper invoked via macOS Administrator / Touch ID prompt.
# Focused strictly on operations requiring admin rights:
#   1. Ensure a persistent "TunaKVM Local Signing" code-signing identity exists in System.keychain.
#   2. Atomically re-sign a staging copy of TunaKVM.app, verify it strictly, and swap it in place.
#   3. Reset stale ad-hoc TCC entries so macOS binds future grants to the persistent leaf certificate.
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: macOS only" >&2
  exit 1
fi

CERT_NAME="TunaKVM Local Signing"
APP_BUNDLE="${1:-/Applications/TunaKVM.app}"
USER_NAME="${2:-${SUDO_USER:-$(stat -f '%Su' /dev/console 2>/dev/null || id -un)}}"

if [[ ! -d "$APP_BUNDLE" || "$(basename "$APP_BUNDLE")" != "TunaKVM.app" ]]; then
  echo "ERROR: Invalid TunaKVM.app path: $APP_BUNDLE" >&2
  exit 2
fi
if [[ -z "$USER_NAME" || "$USER_NAME" == "root" ]]; then
  echo "ERROR: Unable to resolve desktop user account" >&2
  exit 2
fi

TMP=""
STAGING=""
BACKUP=""
cleanup() {
  local rc=$?
  [[ -n "$STAGING" && -e "$STAGING" ]] && rm -rf "$STAGING" || true
  [[ -n "$BACKUP" && -e "$BACKUP" && -d "$APP_BUNDLE" ]] && rm -rf "$BACKUP" || true
  [[ -n "$TMP" && -e "$TMP" ]] && rm -rf "$TMP" || true
  exit "$rc"
}
trap cleanup EXIT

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
  /usr/bin/openssl pkcs12 -export \
    -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
    -passout "pass:$PASS" -out "$TMP/cert.p12" >/dev/null 2>&1
  /usr/bin/security import "$TMP/cert.p12" \
    -k /Library/Keychains/System.keychain \
    -P "$PASS" -T /usr/bin/codesign >/dev/null
  CERT_HASH="$(find_cert_hash || true)"
fi

if [[ -z "$CERT_HASH" ]]; then
  echo "ERROR: Failed to locate certificate identity '$CERT_NAME' in System.keychain" >&2
  exit 3
fi

PARENT_DIR="$(dirname "$APP_BUNDLE")"
STAGING="$PARENT_DIR/.TunaKVM.resign.$$.app"
BACKUP="$PARENT_DIR/.TunaKVM.backup.$$.app"

/usr/bin/ditto "$APP_BUNDLE" "$STAGING"
RES="$STAGING/Contents/Resources"
for bin in tunakvm-daemon tunakvm-cli tunakvm-macos-displayd tunakvm-macos-bridge; do
  if [[ -x "$RES/$bin" ]]; then
    /usr/bin/codesign --force --sign "$CERT_HASH" --keychain /Library/Keychains/System.keychain \
      --identifier "io.tunakvm.desktop.$bin" "$RES/$bin" >/dev/null 2>&1
  fi
done
/usr/bin/codesign --force --sign "$CERT_HASH" --keychain /Library/Keychains/System.keychain \
  --deep --identifier io.tunakvm.desktop "$STAGING" >/dev/null 2>&1
/usr/bin/codesign --verify --deep --strict "$STAGING"
if [[ "$(id -u)" -eq 0 ]]; then
  chown -R "$USER_NAME:admin" "$STAGING"
fi

mv "$APP_BUNDLE" "$BACKUP"
if ! mv "$STAGING" "$APP_BUNDLE"; then
  mv "$BACKUP" "$APP_BUNDLE" || true
  echo "ERROR: Failed to swap re-signed bundle into $APP_BUNDLE" >&2
  exit 4
fi
STAGING=""
rm -rf "$BACKUP"
BACKUP=""

if [[ "$(id -u)" -eq 0 ]]; then
  /usr/bin/sudo -u "$USER_NAME" /usr/bin/tccutil reset All io.tunakvm.desktop >/dev/null 2>&1 || true
fi
echo "OK:$CERT_HASH"
