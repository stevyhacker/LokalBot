#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SOURCE="$ROOT/LokalBot/Agent/AgentRuntime.swift"
VERSION=$(sed -nE 's/.*static let bunVersion = "([0-9.]+)".*/\1/p' "$SOURCE")
ZIP_SHA=$(awk '/name: "Bun /{found=1} found && /sha256:/{sub(/.*sha256: "/, ""); sub(/".*/, ""); print; exit}' "$SOURCE")
BIN_SHA=$(sed -nE 's/.*bunBinarySHA256: "([0-9a-f]{64})".*/\1/p' "$SOURCE")
if [[ "${1:-}" == "--print-pins" ]]; then
  echo "$VERSION $ZIP_SHA $BIN_SHA"
  exit 0
fi
[[ -n "$VERSION" && ${#ZIP_SHA} -eq 64 && ${#BIN_SHA} -eq 64 ]] || { echo "Bun pins not found in $SOURCE" >&2; exit 1; }
FALLBACK=
if [[ "${1:-}" == "--allow-path-fallback" ]]; then
  shift
  FALLBACK=$(type -P bun || true)
fi
DEST="${1:-$ROOT/.build/bun}"
mkdir -p "$DEST"
if ! curl -fsSL --retry 3 -o "$DEST/bun.zip" \
  "https://github.com/oven-sh/bun/releases/download/bun-v$VERSION/bun-darwin-aarch64.zip"; then
  [[ -f "$FALLBACK" && -x "$FALLBACK" ]] || exit 1
  echo "::warning::Could not download Bun $VERSION. Running CI tests with $FALLBACK from PATH." >&2
  echo "$FALLBACK"
  exit 0
fi
echo "$ZIP_SHA  $DEST/bun.zip" | shasum -a 256 -c - >/dev/null
rm -rf "$DEST/unzipped"
unzip -q "$DEST/bun.zip" -d "$DEST/unzipped"
install -m 0755 "$DEST/unzipped/bun-darwin-aarch64/bun" "$DEST/bun"
echo "$BIN_SHA  $DEST/bun" | shasum -a 256 -c - >/dev/null
echo "$DEST/bun"
