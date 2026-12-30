#!/bin/bash
set -euo pipefail

if [ -z "${LOKALBOT_INFER_CLEAN_ENV:-}" ]; then
  rust_path="$HOME/.cargo/bin"
  for tool in cargo rustup; do
    if found=$(command -v "$tool" 2>/dev/null); then
      rust_path="$rust_path:$(dirname "$found")"
    fi
  done
  keep=(
    LOKALBOT_INFER_CLEAN_ENV=1
    "HOME=$HOME"
    "USER=${USER:-$(id -un)}"
    "TMPDIR=${TMPDIR:-/tmp}"
    "TERM=${TERM:-dumb}"
    "PATH=$rust_path:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
  )
  for name in DEVELOPER_DIR RUSTUP_HOME CARGO_HOME CARGO_TARGET_DIR; do
    if [ -n "${!name:-}" ]; then
      keep+=("$name=${!name}")
    fi
  done
  exec /usr/bin/env -i "${keep[@]}" /bin/bash "$0" "$@"
fi

cd "$(dirname "$0")/../.."
ROOT=$(pwd)
WORKSPACE="$ROOT/LinuxWindows"
OUT="$ROOT/Vendor/lokalbot-infer"
TARGET_DIR="${CARGO_TARGET_DIR:-$WORKSPACE/target}"
STAMP="$OUT/.inputs.sha256"
LIB=liblokalbot_infer_ffi.a
HEADER="$ROOT/LinuxWindows/crates/lokalbot-infer-ffi/include/lokalbot_infer.h"
export MACOSX_DEPLOYMENT_TARGET=15.0
TARGET=aarch64-apple-darwin

force=false
case "${1:-}" in
  --force) force=true ;;
  "") ;;
  *) echo "usage: $0 [--force]" >&2; exit 2 ;;
esac

log() { echo "build-infer-xcframework: $*" >&2; }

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
      for crate in lokalbot-infer-proto lokalbot-infer-core lokalbot-infer-ggml lokalbot-infer-ipc lokalbot-infer-ffi lokalbot-inferd; do
        find "LinuxWindows/crates/$crate/src" -type f -print0 || return 1
        printf '%s\0' "LinuxWindows/crates/$crate/Cargo.toml"
      done
      printf '%s\0' \
        LinuxWindows/crates/lokalbot-infer-ffi/include/lokalbot_infer.h \
        LinuxWindows/Cargo.toml \
        LinuxWindows/Cargo.lock \
        LinuxWindows/rust-toolchain.toml \
        Scripts/build/build-infer-xcframework.sh
    } | LC_ALL=C sort -z | xargs -0 "${SHA256[@]}"
  ) | "${SHA256[@]}" | cut -d' ' -f1
}

hash=$(inputs_hash)
if ! $force && [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$hash" ] \
  && [ -f "$OUT/Package.swift" ] \
  && [ -f "$OUT/LokalBotInferFFI.xcframework/Info.plist" ] \
  && [ -x "$OUT/bin/lokalbot-inferd" ]; then
  log "up to date"
  exit 0
fi

cd "$WORKSPACE"
channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
if ! rustup toolchain list | grep -q "^$channel-"; then
  log "installing Rust $channel"
  rustup toolchain install "$channel" --profile minimal
fi
installed=$(rustup target list --installed --toolchain "$channel")
if ! grep -qx "$TARGET" <<<"$installed"; then
  log "adding the $TARGET target"
  rustup target add --toolchain "$channel" "$TARGET"
fi

log "building $TARGET"
cargo rustc --release --locked -p lokalbot-infer-ffi --lib --target "$TARGET" --crate-type staticlib
cargo build --release --locked -p lokalbot-inferd --bin lokalbot-inferd --target "$TARGET"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

printf '_lb_infer_*\n' > "$work/exports.txt"
grep -oE '\blb_infer_[A-Za-z0-9_]+\(' "$HEADER" \
  | tr -d '(' | sed 's/^/_/' | LC_ALL=C sort -u > "$work/declared.txt"

fw="$work/LokalBotInferFFI.framework"
mkdir -p "$fw/Versions/A/Headers" "$fw/Versions/A/Modules" "$fw/Versions/A/Resources"
cp "$HEADER" "$fw/Versions/A/Headers/lokalbot_infer.h"
cat > "$fw/Versions/A/Modules/module.modulemap" <<'MODULEMAP'
framework module LokalBotInferFFI {
    header "lokalbot_infer.h"
    export *
    use "Darwin"
    use "_Builtin_stddef"
    use "_Builtin_stdint"
}
MODULEMAP
bundle_version() {
  local plist="$ROOT/LokalBot/Info.plist"
  local version=""
  if [ -x /usr/libexec/PlistBuddy ]; then
    version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist" 2>/dev/null || true)
  fi
  if [ -z "$version" ] && command -v python3 >/dev/null; then
    version=$(python3 -c 'import plistlib, sys; print(plistlib.load(open(sys.argv[1], "rb"))["CFBundleShortVersionString"])' "$plist")
  fi
  if [ -z "$version" ]; then
    log "could not read CFBundleShortVersionString from $plist"
    exit 1
  fi
  printf '%s\n' "$version"
}

SHORT_VERSION=$(bundle_version)
cat > "$fw/Versions/A/Resources/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>LokalBotInferFFI</string>
  <key>CFBundleIdentifier</key>
  <string>me.dotenv.LokalBotInferFFI</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>LokalBotInferFFI</string>
  <key>CFBundlePackageType</key>
  <string>FMWK</string>
  <key>CFBundleShortVersionString</key>
  <string>${SHORT_VERSION}</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>MinimumOSVersion</key>
  <string>15.0</string>
</dict>
</plist>
PLIST

xcrun clang -dynamiclib -arch arm64 \
  -mmacosx-version-min="$MACOSX_DEPLOYMENT_TARGET" \
  -isysroot "$(xcrun --sdk macosx --show-sdk-path)" \
  -install_name "@rpath/LokalBotInferFFI.framework/Versions/A/LokalBotInferFFI" \
  -Wl,-exported_symbols_list,"$work/exports.txt" \
  -Wl,-force_load,"$TARGET_DIR/$TARGET/release/$LIB" \
  -Wl,-dead_strip \
  -o "$fw/Versions/A/LokalBotInferFFI"

xcrun nm --no-llvm-bc -gUj "$fw/Versions/A/LokalBotInferFFI" | grep '^_' | LC_ALL=C sort -u > "$work/exported.txt"
if ! cmp -s "$work/declared.txt" "$work/exported.txt"; then
  log "$TARGET exports differ from the header's functions:"
  diff "$work/declared.txt" "$work/exported.txt" | head -n 20 >&2
  exit 1
fi

ln -s A "$fw/Versions/Current"
ln -s Versions/Current/LokalBotInferFFI "$fw/LokalBotInferFFI"
ln -s Versions/Current/Headers "$fw/Headers"
ln -s Versions/Current/Modules "$fw/Modules"
ln -s Versions/Current/Resources "$fw/Resources"

package="$work/package"
mkdir -p "$package/bin"
install -m 755 "$TARGET_DIR/$TARGET/release/lokalbot-inferd" "$package/bin/lokalbot-inferd"
xcrun xcodebuild -create-xcframework \
  -framework "$fw" \
  -output "$package/LokalBotInferFFI.xcframework" >/dev/null

cat > "$package/Package.swift" <<'SWIFT'
// swift-tools-version:5.10
import PackageDescription

let package = Package(
    name: "LokalBotInferFFI",
    platforms: [.macOS("15.0")],
    products: [
        .library(name: "LokalBotInferFFI", targets: ["LokalBotInferFFI"]),
    ],
    targets: [
        .binaryTarget(name: "LokalBotInferFFI", path: "LokalBotInferFFI.xcframework"),
    ]
)
SWIFT
echo "$hash" > "$package/.inputs.sha256"

rm -rf "$OUT"
mkdir -p "$(dirname "$OUT")"
mv "$package" "$OUT"
log "wrote ${OUT#"$ROOT"/}"
