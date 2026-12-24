#!/usr/bin/env bash
# Linux cross build using the workspace SDK archives and the NDK LLVM tools.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_HOME="$PWD/.toolchain/linux/cargo" RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
sdk=$PWD/.toolchain/cross
llvm=$PWD/.toolchain/android-sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin
mkdir -p "$sdk/bin-host"
for name in msvc sdk sdk_headers vc_headers; do
  if [[ ! -f "$sdk/.$name" ]]; then
    tar xf ".toolchain/$name.tar.gz" -C "$sdk"
    touch "$sdk/.$name"
  fi
done
for dir in "$sdk"/{lib/x64,um/x64,ucrt/x64,include,ucrt,shared,um}; do
  for file in "$dir"/*; do
    base=${file##*/}
    [[ -e "$dir/${base,,}" ]] || ln -s "$base" "$dir/${base,,}"
  done
done
ln -sf "$llvm/clang" "$sdk/bin-host/clang-cl"
export PATH="$CARGO_HOME/bin:$sdk/bin-host:$llvm:$PATH"
export CC_x86_64_pc_windows_msvc=clang-cl AR_x86_64_pc_windows_msvc=llvm-lib
export CFLAGS_x86_64_pc_windows_msvc="--target=x86_64-pc-windows-msvc -imsvc$sdk/include -imsvc$sdk/ucrt -imsvc$sdk/um -imsvc$sdk/shared"
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-Lnative=$sdk/lib/x64 -Lnative=$sdk/ucrt/x64 -Lnative=$sdk/um/x64 -Cdebuginfo=1 -Ctarget-feature=+crt-static"
cargo "${1:-build}" --locked --offline --target x86_64-pc-windows-msvc --features blake3/pure -p tunakvm-platform -p tunakvm-daemon -p tunakvm-helper -p tunakvm-cli
