#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="$PWD/artifacts/preview"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
win="$stage/Windows-x64"
mkdir "$win"
unzip -qj releases/v0.0.3/TunaKVM-Windows-x64-v0.0.3.zip \
  '*/default_node.toml' '*/opus.dll' '*/OPUS_COPYING.txt' -d "$win"
cp apps/desktop-ui/src-tauri/target/x86_64-pc-windows-msvc/debug/tunakvm-desktop-ui.exe "$win/"
cp target/x86_64-pc-windows-msvc/debug/tunakvm-{helper,daemon,cli}.exe \
  LICENSE docs/PREVIEW.md "$win/"
sed 's/$/\r/' scripts/start_input_debug.cmd > "$win/Start-Input-Debug.cmd"
zipfile=TunaKVM-Preview-Windows-x64.zip
apk=TunaKVM-Preview-Android-debug.apk
cp platforms/android/native-bridge/app/build/outputs/apk/debug/app-debug.apk "$stage/$apk"
cd "$stage"
zip -qr "$zipfile" Windows-x64
unzip -tq "$zipfile"
unzip -tq "$apk"
sha256sum "$zipfile" "$apk" > SHA256SUMS.txt
cp "$zipfile" "$apk" SHA256SUMS.txt "$out/"
cd "$out"
sha256sum -c SHA256SUMS.txt
