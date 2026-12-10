#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_HOME="$PWD/.toolchain/linux/cargo"
export RUSTUP_HOME="$PWD/.toolchain/linux/rustup"
"$CARGO_HOME/bin/cargo" check --workspace --offline
"$CARGO_HOME/bin/cargo" test --workspace --offline
"$CARGO_HOME/bin/cargo" check -p tunakvm-platform --target x86_64-pc-windows-msvc --features blake3/pure --offline
