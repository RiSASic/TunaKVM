#!/usr/bin/env bash
# X11 desktop distribution. Keep the daemon, CLI and UI in the same directory.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -d .toolchain/linux/cargo/bin ]]; then
 export CARGO_HOME="$PWD/.toolchain/linux/cargo" RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
 export PATH="$CARGO_HOME/bin:$PATH"
fi
[[ $(uname -sm) == "Linux x86_64" ]]
out="$PWD/artifacts/usb-rc/linux"
mkdir -p "$out"
cargo build --release --locked --bin tunakvm-daemon --bin tunakvm-cli
(cd apps/desktop-ui; npm run build)
cargo build --manifest-path apps/desktop-ui/src-tauri/Cargo.toml --locked --release
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
dir="$stage/deb/usr/lib/tunakvm"
mkdir -p "$dir" "$stage/deb/usr/bin" "$stage/deb/DEBIAN" "$stage/deb/usr/share/applications"
install -m755 target/release/tunakvm-{daemon,cli} apps/desktop-ui/src-tauri/target/release/tunakvm-desktop-ui "$dir/"
install -m644 apps/desktop-ui/src-tauri/resources/default_node.toml LICENSE "$dir/"
for f in "$dir"/tunakvm-*; do
  deps=$(ldd "$f")
  if grep -q 'not found' <<<"$deps"; then echo "$deps"; exit 1; fi
done
ln -s ../lib/tunakvm/tunakvm-desktop-ui "$stage/deb/usr/bin/tunakvm"
for name in tunakvm-cli tunakvm-daemon; do ln -s "../lib/tunakvm/$name" "$stage/deb/usr/bin/$name"; done
install -Dm644 apps/desktop-ui/src-tauri/icons/128x128.png "$stage/deb/usr/share/icons/hicolor/128x128/apps/tunakvm.png"
cat > "$stage/deb/usr/share/applications/tunakvm.desktop" <<'DESKTOP'
[Desktop Entry]
Name=TunaKVM
Exec=tunakvm
Type=Application
Icon=tunakvm
Terminal=false
Categories=Network;Utility;
DESKTOP
cat > "$stage/deb/DEBIAN/control" <<'CONTROL'
Package: tunakvm
Version: 0.0.7~rc1
Section: net
Priority: optional
Architecture: amd64
Maintainer: TunaKVM Maintainers <maintainers@tunakvm.io>
Depends: libc6 (>= 2.39), libgtk-3-0t64, libwebkit2gtk-4.1-0, libayatana-appindicator3-1, libx11-6, libxtst6, libopus0, python3-gi, gir1.2-gtk-3.0, x11-xserver-utils, pulseaudio-utils, ffmpeg
Description: TunaKVM X11 desktop, daemon and CLI
 Authenticated LAN KVM, media and USB serial terminal.
CONTROL
tar -C "$stage/deb/usr/lib" -czf "$out/TunaKVM-Linux-x86_64.tar.gz" tunakvm
dpkg-deb --build --root-owner-group "$stage/deb" "$out/TunaKVM-Linux-amd64.deb"
(cd "$out" && sha256sum *.deb *.tar.gz > SHA256SUMS)
