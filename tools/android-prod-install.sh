#!/usr/bin/env bash
#
# Build the production (release) APK for one connected Android device, copy it
# into the project root so it is easy to share, and install it on that device.
#
# Usage:
#   tools/android-prod-install.sh [device-id]
#   tools/android-prod-install.sh adb-3B166F005RX00000-cd8YY4._adb-tls-connect._tcp
#
# Without a device id, the first connected non-emulator device is used (or the
# only connected device). The target ABI is read from the device, so only that
# one is compiled. Signing is configured by
# src-tauri/gen/android/keystore.properties (gitignored).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
GRADLE_DIR="$ROOT_DIR/src-tauri/gen/android"
BUILT_APK="$GRADLE_DIR/app/build/outputs/apk/universal/release/app-universal-release.apk"

# The version comes from the Tauri config, so shared files are distinguishable.
CONF="$ROOT_DIR/src-tauri/tauri.conf.json"
VERSION=""
if [ -f "$CONF" ]; then
  VERSION="$(awk -F'"' '/^[[:space:]]*"version"[[:space:]]*:/ { print $4; exit }' "$CONF")"
fi
VERSION="${VERSION:-dev}"

info() { printf '       %s\n' "$*"; }
step() { printf '\n== %s\n' "$*"; }
fail() { printf '[fail] %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<USAGE
Usage: ${0##*/} [device-id]

Builds the production (release) APK for the given adb device, copies it to
${ROOT_DIR#"$ROOT_DIR"/}/duologue-${VERSION}-<abi>.apk, and installs it.
The target ABI is read from the device.

Example:
  ${0##*/} adb-3B166F005RX00000-cd8YY4._adb-tls-connect._tcp
USAGE
}

case "${1:-}" in
  -h | --help) usage; exit 0 ;;
esac
[ "$#" -le 1 ] || { usage >&2; exit 2; }

# --- Android SDK / NDK / JDK -------------------------------------------------

if [ -z "${ANDROID_HOME:-}" ] && [ -z "${ANDROID_SDK_ROOT:-}" ]; then
  for sdk in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk" "$HOME/Android"; do
    if [ -d "$sdk/platform-tools" ]; then
      export ANDROID_HOME="$sdk"
      export ANDROID_SDK_ROOT="$sdk"
      break
    fi
  done
fi
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
[ -n "$SDK" ] || fail "Android SDK not found. Set ANDROID_HOME."

if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -z "${NDK_HOME:-}" ]; then
  ndk="$(ls -d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -1 || true)"
  [ -n "$ndk" ] || fail "Android NDK not found under $SDK/ndk."
  export ANDROID_NDK_HOME="$ndk"
  export NDK_HOME="$ndk"
fi
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-${NDK_HOME:-}}"
export NDK_HOME="${NDK_HOME:-${ANDROID_NDK_HOME:-}}"

if [ -z "${JAVA_HOME:-}" ]; then
  for jdk in /opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home /Library/Java/JavaVirtualMachines/*/Contents/Home; do
    if [ -x "$jdk/bin/java" ]; then
      export JAVA_HOME="$jdk"
      break
    fi
  done
fi
[ -n "${JAVA_HOME:-}" ] && export PATH="$JAVA_HOME/bin:$PATH"

# Project-local CMake (used by llama.cpp/tesseract-rs build scripts) and pnpm.
for dir in "$ROOT_DIR/.tools/py/cmake/data/bin" "$ROOT_DIR/node_modules/.bin" "$SDK/platform-tools" "$HOME/.local/share/pnpm" "$HOME/Library/pnpm"; do
  [ -d "$dir" ] && export PATH="$dir:$PATH"
done
command -v cmake >/dev/null || fail "cmake not found in PATH."
command -v pnpm >/dev/null || fail "pnpm not found in PATH."
ADB="$(command -v adb || true)"
[ -n "$ADB" ] || fail "adb not found."

# --- Device selection / ABI -------------------------------------------------

DEVICE="${1:-}"
if [ -z "$DEVICE" ]; then
  DEVICE="$("$ADB" devices | awk 'NR>1 && $2=="device" {print $1}' | grep -v '^emulator-' | head -1 || true)"
  [ -n "$DEVICE" ] || DEVICE="$("$ADB" devices | awk 'NR>1 && $2=="device" {print $1}' | head -1 || true)"
fi
[ -n "$DEVICE" ] || fail "no connected Android device; pass its adb serial."

state="$("$ADB" -s "$DEVICE" get-state 2>/dev/null || true)"
[ "$state" = "device" ] || fail "device '$DEVICE' is not connected (adb get-state: ${state:-offline})."

abi="$("$ADB" -s "$DEVICE" shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r')"
case "$abi" in
  arm64-v8a)   target="aarch64" ;;
  armeabi-v7a) target="armv7" ;;
  x86_64)      target="x86_64" ;;
  x86)         target="i686" ;;
  *)           fail "unsupported device ABI: ${abi:-unknown}" ;;
esac

model="$("$ADB" -s "$DEVICE" shell getprop ro.product.model 2>/dev/null | tr -d '\r' || true)"
[ -f "$GRADLE_DIR/keystore.properties" ] ||
  fail "missing $GRADLE_DIR/keystore.properties; release signing is not configured."
[ -d "$ROOT_DIR/node_modules" ] || fail "node_modules is missing; run 'pnpm install' first."

SHARED_APK="$ROOT_DIR/duologue-${VERSION}-${abi}.apk"

# --- Build ------------------------------------------------------------------

step "Building Duologue ${VERSION} release for ${model:-device} (${abi} -> ${target})"
(
  cd "$ROOT_DIR"
  pnpm tauri android build --apk --target "$target" --ci --features embedded-llm
)

[ -f "$BUILT_APK" ] || fail "build finished but the APK was not found at $BUILT_APK"

# --- Publish the shareable copy --------------------------------------------

cp "$BUILT_APK" "$SHARED_APK"
info "apk: $SHARED_APK ($(du -h "$SHARED_APK" | awk '{print $1}'))"

# --- Install ----------------------------------------------------------------

step "Installing on $DEVICE"
"$ADB" -s "$DEVICE" install -r "$SHARED_APK"

info "installed: $SHARED_APK"
info "copy this file to share it with someone else."
