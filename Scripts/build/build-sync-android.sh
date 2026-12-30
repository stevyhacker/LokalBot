#!/usr/bin/env bash
set -euo pipefail

if ! command -v cargo >/dev/null; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

cd "$(dirname "$0")/../.."
ROOT=$(pwd)
WORKSPACE="$ROOT/LinuxWindows"
CRATE=LinuxWindows/crates/lokalbot-sync
OUT="$ROOT/Companion/android/sync/build/rust"
TARGET_DIR="${CARGO_TARGET_DIR:-$WORKSPACE/target}"
STAMP="$OUT/.inputs.sha256"
LIB=liblokalbot_sync.so
KOTLIN=me/dotenv/lokalbot/sync/lokalbot_sync.kt
MIN_SDK=29
ABIS=(arm64-v8a x86_64)
RUST_TARGETS=(aarch64-linux-android x86_64-linux-android)

force=false
case "${1:-}" in
  --force) force=true ;;
  "") ;;
  *) echo "usage: $0 [--force]" >&2; exit 2 ;;
esac

log() { echo "build-sync-android: $*" >&2; }

if ! command -v cargo >/dev/null || ! command -v rustup >/dev/null; then
  log "cargo and rustup are needed; install Rust from https://rustup.rs"
  exit 1
fi

SHA256=(shasum -a 256)
if command -v sha256sum >/dev/null; then SHA256=(sha256sum); fi

inputs_hash() {
  (
    cd "$ROOT"
    {
      find "$CRATE/src" LinuxWindows/crates/lokalbot-retrieval -type f -not -path "$CRATE/src/tests/*" -print0 || return 1
      printf '%s\0' "$CRATE/Cargo.toml" "$CRATE/uniffi.toml" LinuxWindows/Cargo.toml \
        LinuxWindows/Cargo.lock LinuxWindows/rust-toolchain.toml Scripts/build/build-sync-android.sh
    } | LC_ALL=C sort -z | xargs -0 "${SHA256[@]}"
  ) | "${SHA256[@]}" | cut -d' ' -f1
}

outputs_present() {
  local abi
  for abi in "${ABIS[@]}"; do
    [ -s "$OUT/jniLibs/$abi/$LIB" ] || return 1
  done
  [ -s "$OUT/kotlin/$KOTLIN" ]
}

hash=$(inputs_hash)
if ! $force && [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$hash" ] && outputs_present; then
  log "up to date"
  exit 0
fi

find_ndk() {
  local dir sdk newest
  for dir in "${ANDROID_NDK_HOME:-}" "${ANDROID_NDK_ROOT:-}"; do
    if [ -n "$dir" ] && [ -f "$dir/source.properties" ]; then
      echo "$dir"
      return
    fi
  done
  for sdk in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}" "$HOME/Library/Android/sdk" "$HOME/android-sdk" "$HOME/Android/Sdk"; do
    [ -n "$sdk" ] && [ -d "$sdk/ndk" ] || continue
    newest=$(find "$sdk/ndk" -mindepth 2 -maxdepth 2 -name source.properties -exec dirname {} \; | sort -V | tail -n 1)
    if [ -n "$newest" ]; then
      echo "$newest"
      return
    fi
  done
  return 1
}

if ! ndk=$(find_ndk); then
  log "no Android NDK found; install one with the SDK Manager or set ANDROID_NDK_HOME"
  exit 1
fi
export ANDROID_NDK_HOME="$ndk"
log "using the NDK at $ndk"

cd "$WORKSPACE"
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
if ! rustup toolchain list | grep -q "^$channel-"; then
  log "installing Rust $channel"
  rustup toolchain install "$channel" --profile minimal
fi
installed=$(rustup target list --installed --toolchain "$channel")
for target in "${RUST_TARGETS[@]}"; do
  if ! grep -qx "$target" <<<"$installed"; then
    log "adding the $target target"
    rustup target add --toolchain "$channel" "$target"
  fi
done
if ! cargo ndk --version >/dev/null 2>&1; then
  log "installing cargo-ndk"
  cargo install cargo-ndk --locked
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

abi_args=()
for abi in "${ABIS[@]}"; do
  abi_args+=(-t "$abi")
done
log "building ${ABIS[*]}"
cargo ndk "${abi_args[@]}" --platform "$MIN_SDK" -o "$work/jniLibs" \
  build --release --locked -p lokalbot-sync --features phone-asr --lib
for abi in "${ABIS[@]}"; do
  if [ ! -s "$work/jniLibs/$abi/$LIB" ]; then
    log "cargo-ndk did not produce $abi/$LIB"
    exit 1
  fi
done

log "generating the Kotlin bindings"
cargo build --locked -p lokalbot-sync --features bindgen --bin uniffi-bindgen
"$TARGET_DIR/debug/uniffi-bindgen" generate --no-format --language kotlin \
  --out-dir "$work/kotlin" "$TARGET_DIR/${RUST_TARGETS[0]}/release/liblokalbot_sync.a"
if [ ! -s "$work/kotlin/$KOTLIN" ]; then
  log "the binding generator did not write $KOTLIN"
  exit 1
fi

rm -rf "$OUT"
mkdir -p "$OUT"
mv "$work/jniLibs" "$work/kotlin" "$OUT/"
echo "$hash" > "$STAMP"
log "wrote ${OUT#"$ROOT"/}"
