#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="$PWD/artifacts/release-1225"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
win="$stage/Windows-x64"
mkdir "$win"
unzip -qj releases/v0.0.3/TunaKVM-Windows-x64-v0.0.3.zip \
  '*/default_node.toml' '*/opus.dll' '*/OPUS_COPYING.txt' -d "$win"
cp apps/desktop-ui/src-tauri/target/x86_64-pc-windows-msvc/debug/tunakvm-desktop-ui.exe "$win/"
cp target/x86_64-pc-windows-msvc/debug/tunakvm-{helper,daemon,cli}.exe LICENSE "$win/"
cd "$stage"
zip -qr TunaKVM-Windows-x64.zip Windows-x64
unzip -tq TunaKVM-Windows-x64.zip
cp TunaKVM-Windows-x64.zip "$out/"
