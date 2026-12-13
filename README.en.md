# TunaKVM

**Cross-platform Multi-Device KVM, Remote Display & Stylus Workstation (Windows / macOS / Linux / Android)**

[中文说明](README.md) · [English](README.en.md) · [Server Deployment Guide](docs/SERVER_DEPLOY_GUIDE.md) · [AI Auto-Deploy Prompt](docs/AI_SERVER_DEPLOY_PROMPT.md)

---

## What's New in `v0.0.3`

`v0.0.3` is a major stabilization and architectural rescue release verified on real hardware across Windows (125% & 150% DPI), Apple Silicon macOS, Android (Honor Pad 9 Pro), and Linux:

- **Central Group Server (`tunakvm-server`) as Default Mode**:
  - Lightweight single-binary Rust server (~4 MiB RAM) for group membership, mTLS certificate distribution, permissions, and LAN-first / Relay-fallback coordination.
  - Approved members now receive full default collaboration permissions, with new `member set-permissions` CLI, a one-click deployment script (`scripts/deploy_tunakvm_server.sh`), and a copy-paste **AI Deployment Prompt** (`docs/AI_SERVER_DEPLOY_PROMPT.md`).
- **Windows Dual-PC Reliability**:
  - Reworked low-level keyboard/mouse hooks, edge switching, and `HWND_MESSAGE` isolation (eliminating stray `(0,0)` windows).
  - Fixed `Ctrl+Alt+F12` emergency release so it safely returns local control without killing the input thread or permanently latching the daemon.
  - Added automatic primary-display fallback for takeover mode when no virtual display driver is installed.
  - Unified central-server state in the desktop UI store, fixed dark-mode active card contrast, and tightened TopBar layout for 150% DPI.
- **macOS Apple Silicon**:
  - Fixed IPC socket path (`~/Library/Application Support/TunaKVM/run/daemon.sock`), non-blocking `Native::status()`, and single-instance detection (`pgrep`), resolving `Address already in use (os error 48)` and `EOF` errors.
  - Fixed `NativeServer.swift` pointer buttons, scroll wheel, key modifiers, and recoverable emergency release.
- **Android**:
  - Fixed `RemoteTouchpadActivity` and `ScreenAnnotationActivity` FFI JSON config schema (verified live touchpad control of Windows PC1).
  - Disabled automatic soft-keyboard popup on entering remote display sessions and replaced hardcoded version strings with dynamic package metadata.
- **Security**: Removed legacy 6-digit pairing codes; enforced high-entropy keys (≥ 12 bytes) and QUIC mTLS certificate pinning.

> **Note on `v0.0.2`**: Broken Android and macOS assets have been removed from the `v0.0.2` release. Please upgrade to `v0.0.3`.

## Quick Server Deployment

```bash
curl -fsSL https://raw.githubusercontent.com/RiSASic/TunaKVM/v0.0.3/scripts/deploy_tunakvm_server.sh -o deploy_tunakvm_server.sh
bash deploy_tunakvm_server.sh --group-name HomeStudio --systemd user
```

Or hand [docs/AI_SERVER_DEPLOY_PROMPT.md](docs/AI_SERVER_DEPLOY_PROMPT.md) directly to your AI coding agent for automated setup and verification.
