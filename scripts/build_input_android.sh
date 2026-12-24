#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$PWD/.toolchain/linux/cargo/bin:$PATH"
export JAVA_HOME="$PWD/.toolchain/jdk"
export ANDROID_HOME="$PWD/.toolchain/android-sdk" ANDROID_USER_HOME="$PWD/.toolchain/android-user"
export GRADLE_USER_HOME="$PWD/.toolchain/gradle"
bash scripts/build_android_native.sh
"${GRADLE_BIN:-$PWD/.toolchain/gradle-8.11.1/bin/gradle}" -p platforms/android/native-bridge --offline assembleDebug
