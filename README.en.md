# TunaKVM

**Control all your computers with one keyboard and mouse — turn your Android phone or tablet into a wireless/Bluetooth trackpad, second display, or pressure-sensitive drawing screen, and share USB serial ports across machines.**

Supports **Windows · macOS (Apple Silicon) · Linux · Android Phone · Android HD Tablet**. Open source, ultra-low latency on LAN, end-to-end encrypted.

[中文](README.md) · [English](README.en.md) · [Website](https://risasic.github.io/TunaKVM/) · [Download Latest (`v0.1.1`)](https://github.com/RiSASic/TunaKVM/releases/latest) · [Server Deployment Guide](docs/SERVER_DEPLOY_GUIDE.md) · [AI Auto-Deploy Prompt](docs/AI_SERVER_DEPLOY_PROMPT.md)

---

## What's New in `v0.1.1`

| Platform | Highlights |
|---|---|
| **Windows x64** | Resume switching to other computers after the tablet releases control. |
| **macOS Apple Silicon** | Restore edge switching and follow the controller’s layout. |
| **Linux x86_64** | Choose a controller and manage sharing on computers that opt in. |
| **Android Phone / HD** | Drawing mode releases control in the background and reconnects on return. |
| **Android HD LegacyID** | For tablets using the original phone package ID only. Installing it replaces the phone app. |

Choose one desktop as the controller in Settings. On each paired computer, select that controller to follow its layout and delegate sharing controls. Local restrictions still apply.

---

## What can TunaKVM do?

- **Glide across screens seamlessly**: Move your cursor past the edge of one computer to control another Windows, Mac, or Linux machine right next to it.
- **Shared clipboard & file transfer**: Copy text, screenshots, or files on one machine and paste directly on another.
- **USB serial port sharing (macOS / Linux)**: Authorize paired peers to remotely read and write local USB serial devices (`/dev/cu.usb*`, `/dev/ttyUSB*`, `/dev/ttyACM*`) with one-click revocation.
- **Remote screen & takeover**: View and control a secondary computer's screen directly — even without installing a virtual display driver.
- **Dedicated Android Phone & Android HD Tablet apps**:
  - **Phone & HD side-by-side**: Compact bottom-nav phone UI (`org.tunakvm.bridge`) and sidebar multi-column HD tablet app (`org.tunakvm.bridge.hd`).
  - **Flexible connectivity**: LAN / group server, USB tethering direct link (no USB debugging required), and Bluetooth HID mouse/trackpad mode.
  - **Remote display & stylus tablet**: Full stylus pressure, tilt, and hover support.
- **Tiny self-hosted group server**: Run a ~2 MB server on any Linux box, NAS, router, or VPS so all your devices discover each other automatically. Traffic stays **direct on your LAN** whenever possible, falling back to relay only when needed.

---

## Quick Start (3 Minutes)

1. **Download** the package for your device from [GitHub Releases (`v0.1.1`)](https://github.com/RiSASic/TunaKVM/releases/latest):
   - **Windows x64**: `TunaKVM-Windows-x64-v0.1.1.zip` (unzip and run `tunakvm-desktop-ui.exe`; see [docs/windows_service.md](docs/windows_service.md) for Service + Worker setup)
   - **macOS Apple Silicon**: `TunaKVM-macOS-AppleSilicon-v0.1.1.dmg` (drag `TunaKVM.app` to Applications, then grant Accessibility, Input Monitoring, and Screen Recording permissions in System Settings)
   - **Android Phone**: `TunaKVM-Android-Phone-v0.1.1.apk`
   - **Android HD Tablet**: `TunaKVM-Android-HD-v0.1.1.apk`
   - **Android HD LegacyID** (replaces Phone): `TunaKVM-Android-HD-LegacyID-v0.1.1.apk`
   - **Linux x86_64**: `TunaKVM-Linux-amd64-v0.1.1.deb` or `TunaKVM-Linux-x86_64-v0.1.1.tar.gz`
   - **Central Group Server**: `TunaKVM-Server-Deploy-v0.1.1.tar.gz`
2. **Deploy your group server** (one command on any Linux machine):
   ```bash
   curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.1.1/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
   bash deploy_tunakvm_server.sh --group-name MyGroup --systemd user
   ```
   Or simply copy [docs/AI_SERVER_DEPLOY_PROMPT.md](docs/AI_SERVER_DEPLOY_PROMPT.md) to your favorite AI coding agent to install and verify it automatically.
3. **Connect & go**: Enter your server address and join key in TunaKVM. Press **`Ctrl + Alt + F12`** at any time to immediately reclaim local mouse and keyboard control.

## License

See [LICENSE](LICENSE).
