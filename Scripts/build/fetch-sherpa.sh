#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION=v1.13.8
ONNXRUNTIME_VERSION=v1.28.2
DEPLOYMENT_TARGET=15.0
ARTIFACT="sherpa-onnx-$VERSION-osx-arm64-shared.tar.bz2"
URL="https://github.com/k2-fsa/sherpa-onnx/releases/download/$VERSION/$ARTIFACT"
ARCHIVE_SHA256=b10e5c7e2c30ea03de9c442655d14860d9edc475c6251d58a8f5f06e913a1d56
SHERPA_LICENSE_URL="https://raw.githubusercontent.com/k2-fsa/sherpa-onnx/$VERSION/LICENSE"
SHERPA_LICENSE_SHA256=cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30
ONNXRUNTIME_LICENSE=LICENSES/onnxruntime-LICENSE.txt
ONNXRUNTIME_LICENSE_SHA256=2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c
DEST=Vendor/sherpa-onnx
BUILD_MARKER="$VERSION-onnxruntime-$ONNXRUNTIME_VERSION-macos$DEPLOYMENT_TARGET-arm64-verified"

verify_sha256() {
  local actual
  actual=$(shasum -a 256 "$1" | cut -d' ' -f1)
  if [ "$actual" != "$2" ]; then
    echo "fetch-sherpa: SHA-256 mismatch for $1" >&2
    echo "  expected: $2" >&2
    echo "  actual:   $actual" >&2
    exit 1
  fi
}

validate_runtime() {
  local asr_help tts_help flag
  test -s "$1/libonnxruntime.dylib" && test -s "$1/libsherpa-onnx-c-api.dylib" || return 1
  local files=("$1/sherpa-onnx-offline" "$1/sherpa-onnx-offline-tts" "$1"/*.dylib)
  if ! file -b "${files[@]}" | awk -v count="${#files[@]}" '
    /Mach-O 64-bit.*arm64/ { valid++ }
    END { exit NR != count || valid != count }
  '; then
    echo "fetch-sherpa: expected $1 to contain only arm64 Mach-O runtimes" >&2
    return 1
  fi
  otool -l "${files[@]}" | awk -v vendor=sherpa -v target="$DEPLOYMENT_TARGET" \
    -f Scripts/build/check-runtime-layout.awk "${files[@]}" || return 1

  asr_help=$(DYLD_LIBRARY_PATH="$1" "$1/sherpa-onnx-offline" --help 2>&1)
  for flag in --model-type --nemo-ctc-model --sense-voice-model --sense-voice-use-itn \
              --encoder --decoder --joiner --decoding-method --max-active-paths; do
    grep -q -- "$flag" <<< "$asr_help" || {
      echo "fetch-sherpa: ASR runtime is missing required option $flag" >&2
      return 1
    }
  done
  tts_help=$(DYLD_LIBRARY_PATH="$1" "$1/sherpa-onnx-offline-tts" --help 2>&1)
  for flag in --kokoro-model --kokoro-voices --kokoro-tokens --kokoro-data-dir; do
    grep -q -- "$flag" <<< "$tts_help" || {
      echo "fetch-sherpa: TTS runtime is missing required option $flag" >&2
      return 1
    }
  done
}

if [ -x "$DEST/sherpa-onnx-offline" ] \
   && [ -x "$DEST/sherpa-onnx-offline-tts" ] \
   && [ "$(cat "$DEST/.lokalbot-build" 2>/dev/null || true)" = "$BUILD_MARKER" ]; then
  validate_runtime "$DEST"
  echo "fetch-sherpa: compatible vendor already present"
  exit 0
fi

echo "fetch-sherpa: downloading sherpa-onnx ${VERSION}..."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/sherpa.tar.bz2" "$URL"
verify_sha256 "$tmp/sherpa.tar.bz2" "$ARCHIVE_SHA256"
curl -fsSL -o "$tmp/LICENSE.sherpa-onnx" "$SHERPA_LICENSE_URL"
verify_sha256 "$tmp/LICENSE.sherpa-onnx" "$SHERPA_LICENSE_SHA256"
cp "$ONNXRUNTIME_LICENSE" "$tmp/LICENSE.onnxruntime"
verify_sha256 "$tmp/LICENSE.onnxruntime" "$ONNXRUNTIME_LICENSE_SHA256"
tar -xjf "$tmp/sherpa.tar.bz2" -C "$tmp"
src="$tmp/${ARTIFACT%.tar.bz2}"

FINAL_DEST="$DEST"
mkdir -p "$(dirname "$DEST")"
DEST=$(mktemp -d "$DEST.staging.XXXXXX")
trap 'rm -rf "$tmp" "$DEST"' EXIT
cp "$src/bin/sherpa-onnx-offline" "$DEST/"
cp "$src/bin/sherpa-onnx-offline-tts" "$DEST/"
cp "$src"/lib/*.dylib "$DEST/"
cp "$tmp/LICENSE.sherpa-onnx" "$DEST/"
cp "$tmp/LICENSE.onnxruntime" "$DEST/"
chmod +x "$DEST/sherpa-onnx-offline"
chmod +x "$DEST/sherpa-onnx-offline-tts"

validate_runtime "$DEST"

printf '%s\n' "$BUILD_MARKER" > "$DEST/.lokalbot-build"
if [ -e "$FINAL_DEST" ]; then mv "$FINAL_DEST" "$tmp/previous"; fi
if ! mv "$DEST" "$FINAL_DEST"; then
  if [ -e "$tmp/previous" ]; then mv "$tmp/previous" "$FINAL_DEST"; fi
  exit 1
fi
echo "fetch-sherpa: compatible vendor ready"
