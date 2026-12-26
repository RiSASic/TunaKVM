# TunaKVM for Apple Silicon

Run `bash scripts/build_macos_dmg.sh` from the repository root on macOS 14 or later with Rust, Swift, Node and npm installed. The macOS Tauri configuration replaces the Windows resource map and sets the Mac release version. Set `APPLE_SIGNING_IDENTITY` to a valid signing identity for distribution. The ad hoc fallback is intended for local testing only. The build script does not notarize packages.

## Permissions and login

Install TunaKVM.app under /Applications and launch it in the active Aqua session. Choose 环境检查 and open the settings for each required function. Accessibility and Input Monitoring enable keyboard and mouse control. Screen Recording allows desktop capture and system audio. Microphone is needed only for microphone sharing. Enable the app or helper shown by macOS and fully quit and relaunch after changing permissions. Local ad hoc builds may need new approvals after an update.

Settings can register a per-user login agent under ~/Library/LaunchAgents/io.tunakvm.desktop.login.plist. The app and native bridge run as the interactive user. The app does not install a privileged system daemon. Pairing records live under ~/Library/Application Support/TunaKVM. The app never imports peers from an untrusted discovery result automatically.

## Verification and limits

Run `python3 scripts/check_macos_runtime.py` on an idle Mac. The check queries the installed daemon, briefly adds a virtual display, then removes that display. No media capture or synthetic input is started. A passing test does not prove cross-device operation.

The display helper isolates the private CGVirtualDisplay ABI. A daemon child follows its direct parent and exits on reparenting. Standalone probes have a bounded lifetime. The native bridge uses CGEventTap, NSPasteboard, ScreenCaptureKit, AVFoundation and CoreAudio. Audio uses default devices and stereo 48 kHz PCM. The physical screen list is read-only. USB serial port sharing (`usb-serial/1`) supports local `/dev/cu.usb*` authorization, remote UTF-8 read/write, and instant revocation over paired QUIC sessions. Hardware DDC/CI writes and arbitrary full-device USB/IP passthrough remain unavailable on this Mac build. A camera preview can be used as a window source in a separately installed OBS setup.
