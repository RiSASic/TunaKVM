<div align="center">

# 🐟 TunaKVM

**One Keyboard & Mouse for Multiple Computers · Turn Any PC or Android Tablet into a Wireless Second Screen · Share Audio, Large Files & USB Drives**

*Free & Open Source · Pure LAN Encrypted Direct Connection · Zero Cloud Servers · Ready Out of the Box*

[![Release](https://img.shields.io/github/v/release/Ritacuk/TunaKVM?include_prereleases&label=Release&color=2563EB)](https://github.com/Ritacuk/TunaKVM/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-10B981.svg)](./LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Android%20%7C%20Linux%20%7C%20macOS-6366F1)](#supported-platforms--downloads)

[简体中文](./README.md) | **English** | [🌐 Project Showcase](https://ritacuk.github.io/TunaKVM/)

</div>

---

## What Does TunaKVM Actually Do? (In Plain English)

If you have **two computers on your desk** (say, a desktop + a laptop) or an **Android tablet / phone** sitting nearby, you've probably run into these everyday annoyances:
- Two keyboards and two mice cluttering your desk, constantly switching hands;
- Sending text, screenshots, or multi-gigabyte files between computers via chat apps or USB sticks;
- Wearing headphones plugged into one PC while missing audio from the other;
- Wanting to use a spare laptop or tablet as a second monitor without buying expensive capture cards.

**TunaKVM solves all of that in one lightweight app.**
As long as your devices are on the same local network (Wi-Fi or Ethernet), TunaKVM links them directly over **mutual-TLS encrypted QUIC**—**no cloud servers, no account login, and it even works completely offline from the internet.**

---

## Key Features

### 1. 🖱️ Multi-PC Co-op: Glide Your Mouse Across Screens
- Drag your second computer to the **left / right / top / bottom** of your main screen—just push your cursor across the edge to control it seamlessly;
- Prefer keyboard shortcuts? Switch to **hotkey-only mode (`Ctrl + Alt + F11`)** anytime;
- Hit **`Ctrl + Alt + F12`** at any moment to instantly reclaim local control—zero stuck keys, zero locked cursor.

### 2. 🖥️ Wireless Extended Display & Fullscreen Takeover
- **Display Assignment Matrix**: Create one or more virtual extended displays on your host and assign each screen to any online PC or Android tablet with hardware-accelerated video (HEVC / H.264);
- **Fullscreen Takeover**: Pull another computer's display and input straight onto your main monitor in one click, and exit anytime with `Ctrl + Alt + F12`.

### 3. 📋 Cross-PC Clipboard (Text, Images & Huge Files)
- Press `Ctrl + C` on PC A and `Ctrl + V` on PC B—it just works;
- Supports plain text, screenshots, and **on-demand streamed large files** (instant copy, streamed only when you actually paste).

### 4. 🔊 Dead-Simple Cross-PC Audio
- Just two straightforward toggles: **"Send local audio"** (with optional auto-mute of local speakers) and **"Receive remote audio"**;
- Hear both computers through one headset, with per-device volume sliders and one-click mute.

### 5. 🔌 Share USB Devices Over LAN (Windows)
- Plug a flash drive, external SSD, game controller, or serial board into one PC and safely hand it over to another PC over the network;
- Automatically hides motherboard hubs, your active keyboard/mouse, and Wi-Fi adapters so you never accidentally disconnect yourself.

### 6. 📱 Adaptive Android Client (Tablet + Phone)
- **Tablet Display Mode**: Works as a wireless extended screen or remote terminal with auto-rotation, direct touch, two-finger trackpad, and active stylus support (pressure, tilt, hover, palm rejection);
- **Phone Remote Mode**: Full-size multi-touch trackpad (1-finger move/click, 2-finger scroll/right-click, 3-finger window switch), modifier key toolbar (`Ctrl`, `Alt`, `Win/Cmd`, `Shift`, `Tab`, `Esc`, `F12`), and direct Unicode text input for CJK/English keyboards.

### 7. 🔒 Rock-Solid Auto-Reconnect & Privacy First
- First-time pairing uses **SPAKE2 key agreement + pinned mutual-TLS certificates (mTLS)**—only devices you explicitly paired can ever connect;
- Built-in deterministic dial arbitration, stale session preemption, instant OS wake reconnect, and submodule fault isolation—recovers automatically in **under 2 seconds** after network hiccups without restarting the app;
- Closing the window destroys the WebView to free RAM, leaving only a tiny pure-Rust system tray icon running quietly in the background.

---

## Supported Platforms & Downloads

Grab the ready-to-use installers from the [**Releases Page**](https://github.com/Ritacuk/TunaKVM/releases/tag/v0.0.1):

| Platform | Download | Status |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | `TunaKVM-Setup-Windows-x64.exe` | ✅ Stable: standard NSIS installer, ready out of the box |
| **Android 11+ (Phone / Tablet)** | `TunaKVM-Android-Universal.apk` | ✅ Fixed brand launcher icon, multi-path LAN discovery, and SPAKE2/QUIC pairing (`arm64-v8a` + `x86_64`, verified on Honor Pad 9 Pro) |
| **Linux x86_64 (X11)** | `TunaKVM-Linux-x86_64.deb` / `TunaKVM-Linux-x86_64.tar.gz` | ✅ X11 daemon, CLI, and web UI assets packaged; Wayland not implemented yet; Tauri shell requires GTK/WebKit2GTK dev headers |
| **macOS 14+ (Apple Silicon)** | `TunaKVM-macOS-AppleSilicon.dmg` / `TunaKVM-macOS-AppleSilicon.tar.gz` | ✅ Built on Apple Silicon Mac (Rust + Swift `displayd`/`bridge` + Tauri `.app` + DMG); Screen Recording / Accessibility / Input Monitoring require explicit user TCC approval |

> 📚 Engineering Docs: [Device Group Protocol](./docs/DEVICE_GROUP_PROTOCOL.md) · [Cross-Platform Build & Firewall Guide](./docs/PLATFORM_BUILD_GUIDE.md)

---

## Get Started in 3 Steps (Windows)

1. **Install**: Run `TunaKVM-Setup-Windows-x64.exe` on both computers (firewall rules are configured automatically).
2. **Pair with Your Own Secret Passphrase**:
   - Open TunaKVM and click **"Scan LAN"** to pick the other PC (or type its local IP);
   - Type the **same custom passphrase** (anything you make up, e.g. `my-desk-2026`) on both PCs and click **"Connect & Save"**;
   - Both sides have a relaxed 120-second window to complete the encrypted handshake and remember each other permanently.
3. **Enjoy**: Next time you boot up, both computers reconnect automatically—just slide your mouse across the screen edge!

> 💡 **Safety Shortcut**: Anytime you want your keyboard and mouse back immediately, press **`Ctrl + Alt + F12`**.

---

## Build from Source

```bash
# 1. Clone the repository
git clone https://github.com/Ritacuk/TunaKVM.git
cd TunaKVM

# 2. Build Rust core binaries (daemon / cli / helper)
cargo build --release --workspace --exclude tunakvm-android-ffi

# 3. Run unit & reconnect stability tests
cargo test --workspace

# 4. Build desktop UI (requires Node.js 20+ and Rust)
cd apps/desktop-ui
npm install
npm run build
npx tauri build
```

- **Android Build**: See [platforms/android/native-bridge/README.md](./platforms/android/native-bridge/README.md) and [scripts/build_android_native.sh](./scripts/build_android_native.sh).
- **macOS DMG Build**: Run `bash scripts/build_macos_dmg.sh` on an Apple Silicon Mac.
- **Protocol & RPC Docs**: See [protocol/](./protocol/) and [docs/UI_RPC_contract.md](./docs/UI_RPC_contract.md).

---

## License

Licensed under the [MIT License](./LICENSE). Issues, pull requests, and stars are always welcome!
