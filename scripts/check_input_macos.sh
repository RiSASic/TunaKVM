#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_HOME="$PWD/.toolchain/linux/cargo" RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
export PATH="$CARGO_HOME/bin:$PWD/.toolchain/android-sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin:$PATH"
export CC_aarch64_apple_darwin=clang AR_aarch64_apple_darwin=llvm-ar
export CFLAGS_aarch64_apple_darwin="-isysroot $PWD/.toolchain/apple/MacOSX11.3.sdk --target=arm64-apple-macos11"
cargo check --locked --offline --target aarch64-apple-darwin -p tunakvm-platform -p tunakvm-daemon --features blake3/pure
