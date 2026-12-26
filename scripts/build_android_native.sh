#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_HOME="$PWD/.toolchain/linux/cargo"
export RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
ndk_bin="$PWD/.toolchain/android-sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndk_bin/aarch64-linux-android26-clang"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$ndk_bin/x86_64-linux-android26-clang"
export CC_aarch64_linux_android="$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"
export CC_x86_64_linux_android="$CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER"
export AR_aarch64_linux_android="$ndk_bin/llvm-ar"
export AR_x86_64_linux_android="$ndk_bin/llvm-ar"
for triple in aarch64-linux-android x86_64-linux-android; do
 "$CARGO_HOME/bin/cargo" rustc -p tunakvm-android-ffi --release --target "$triple" --locked --offline --lib -- -C link-arg=-Wl,-z,max-page-size=16384 -C link-arg=-Wl,-z,common-page-size=16384
 case "$triple" in aarch64*)abi=arm64-v8a;; *)abi=x86_64;;esac
 dest="platforms/android/native-bridge/app/src/main/jniLibs/$abi"
 mkdir -p "$dest"
 cp "target/$triple/release/libtunakvm_android_ffi.so" "$dest/"
done
