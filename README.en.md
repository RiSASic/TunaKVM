# TunaKVM

**Control all your computers with one keyboard and mouse — and turn your Android tablet into a wireless trackpad, second display, or pressure-sensitive drawing screen.**

Supports **Windows · macOS (Apple Silicon) · Linux · Android**. Open source, ultra-low latency on LAN, end-to-end encrypted.

[中文](README.md) · [English](README.en.md) · [Download Latest (`v0.0.3`)](https://github.com/RiSASic/TunaKVM/releases/latest) · [Server Deployment Guide](docs/SERVER_DEPLOY_GUIDE.md) · [AI Auto-Deploy Prompt](docs/AI_SERVER_DEPLOY_PROMPT.md)

---

## What can TunaKVM do?

- **Glide across screens seamlessly**: Move your cursor past the edge of one computer to control another Windows, Mac, or Linux machine right next to it.
- **Shared clipboard**: Copy text or files on one machine and paste directly on another.
- **Remote screen & takeover**: View and control a secondary computer's screen directly — even without installing a virtual display driver.
- **Turn your Android tablet into an accessory**:
  - **Wireless trackpad**: Smooth pointer movement, two-finger scroll, right-click, and gestures.
  - **Remote display & stylus tablet**: Full stylus pressure, tilt, and hover support.
- **Tiny self-hosted group server**: Run a ~2 MB server on any Linux box, NAS, router, or VPS so all your devices discover each other automatically. Traffic stays **direct on your LAN** whenever possible, falling back to relay only when needed.

---

## Quick Start (3 Minutes)

1. **Download** the package for your device from [GitHub Releases (`v0.0.3`)](https://github.com/RiSASic/TunaKVM/releases/latest):
   - Windows x64: `TunaKVM-Windows-x64-v0.0.3.zip` (unzip and run `tunakvm-desktop-ui.exe`)
   - macOS Apple Silicon: `TunaKVM-macOS-AppleSilicon-v0.0.3.dmg` (drag `TunaKVM.app` to Applications, then grant Accessibility, Input Monitoring, and Screen Recording permissions in System Settings)
   - Android: `TunaKVM-Android-v0.0.3.apk`
   - Linux x86_64: `TunaKVM-Linux-x86_64-v0.0.3.tar.gz`
2. **Deploy your group server** (one command on any Linux machine):
   ```bash
   curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
   bash deploy_tunakvm_server.sh --group-name MyGroup --systemd user
   ```
   Or simply copy [docs/AI_SERVER_DEPLOY_PROMPT.md](docs/AI_SERVER_DEPLOY_PROMPT.md) to your favorite AI coding agent to install and verify it automatically.
3. **Connect & go**: Enter your server address and join key in TunaKVM. Press **`Ctrl + Alt + F12`** at any time to immediately reclaim local mouse and keyboard control.

> **Note**: Broken Android and macOS assets from `v0.0.2` have been removed. Please use `v0.0.3`.

## License

See [LICENSE](LICENSE).
