#!/usr/bin/env bash
set -euo pipefail
[[ "${CI:-}" == "true" ]] || { echo "generate.sh writes the app's real defaults and Keychain; run it only in CI" >&2; exit 2; }
VERSION="${1:?version}"
OUT="${2:?output dir}"
ROOT_DIR="$(cd "$(dirname "$0")/../../.." && pwd)"
WORK=$(mktemp -d)
LIB="$WORK/library"
DOMAIN=me.dotenv.LokalBot

git -C "$ROOT_DIR" show "v$VERSION:Scripts/test/seed_demo_library.py" > "$WORK/seed.py" 2>/dev/null \
  || git -C "$ROOT_DIR" show "v$VERSION:Scripts/seed_demo_library.py" > "$WORK/seed.py"
python3 "$WORK/seed.py" "$LIB"
if [[ -f "$LIB/memory/personal-model.json" ]]; then
  swift "$ROOT_DIR/Scripts/test/upgrade-fixtures/seal.swift" \
    "$(python3 "$ROOT_DIR/Scripts/test/upgrade-fixtures/settings.py" key chat-key)" \
    "$LIB/memory/personal-model.json" "$LIB/memory/personal-model.json.enc"
  rm "$LIB/memory/personal-model.json"
fi

defaults delete "$DOMAIN" >/dev/null 2>&1 || true
SETTINGS=$(python3 "$ROOT_DIR/Scripts/test/upgrade-fixtures/settings.py" "$VERSION")
defaults write "$DOMAIN" lokalbotv3.settings -data "$(printf '%s' "$SETTINGS" | xxd -p | tr -d '\n')"
for account in screenshot-key chat-key; do
  security delete-generic-password -s "$DOMAIN" -a "$account" >/dev/null 2>&1 || true
  security add-generic-password -A -s "$DOMAIN" -a "$account" \
    -X "$(python3 "$ROOT_DIR/Scripts/test/upgrade-fixtures/settings.py" key "$account")"
done

gh release download "v$VERSION" --repo stevyhacker/LokalBot \
  --pattern "LokalBot-$VERSION-macos-arm64.dmg" --output "$WORK/LokalBot.dmg" 2>/dev/null \
  || gh release download "v$VERSION" --repo stevyhacker/LokalBot --pattern LokalBot.dmg --dir "$WORK"
MOUNT=$(hdiutil attach -nobrowse -readonly "$WORK/LokalBot.dmg" | tail -1 | awk -F'\t' '{print $NF}')
cp -R "$MOUNT/LokalBot.app" "$WORK/LokalBot.app"
hdiutil detach "$MOUNT" -quiet

APP_BIN="$WORK/LokalBot.app/Contents/MacOS/LokalBot"
CLI_BIN="$WORK/LokalBot.app/Contents/Helpers/lokalbot-cli"
if grep -aq -- '--export-diagnostics' "$APP_BIN"; then
  LOKALBOT_STORAGE_ROOT="$LIB" "$APP_BIN" --export-diagnostics "$WORK/diagnostics.zip" \
    > "$WORK/open.log" 2>&1 || { cat "$WORK/open.log"; exit 1; }
  if [[ -x "$CLI_BIN" ]]; then
    mkdir -p "$LIB/control"
    touch "$LIB/control/agent-access-enabled"
    LOKALBOT_STORAGE_ROOT="$LIB" "$CLI_BIN" search "caching" \
      > "$WORK/search.log" 2>&1 || { cat "$WORK/search.log"; exit 1; }
    grep -qi "caching" "$WORK/search.log" || { cat "$WORK/search.log"; exit 1; }
    rm -f "$LIB/control/agent-access-enabled"
    rmdir "$LIB/control" 2>/dev/null || true
  fi
else
  LOKALBOT_STORAGE_ROOT="$LIB" "$APP_BIN" --search "caching" \
    > "$WORK/search.log" 2>&1 || { cat "$WORK/search.log"; exit 1; }
fi

mkdir -p "$OUT"
rsync -a --exclude models --exclude debug.log --exclude 'debug.log.*' --exclude .instance.lock "$LIB/" "$OUT/library/"
for db in "$OUT"/library/*.sqlite; do
  sqlite3 "$db" 'PRAGMA wal_checkpoint(TRUNCATE)' >/dev/null
  rm -f "$db-wal" "$db-shm"
done
defaults export "$DOMAIN" "$OUT/defaults.plist"
python3 - "$VERSION" "$OUT/manifest.json" <<'PY'
import json, sys, datetime
json.dump({"version": sys.argv[1], "keyDerivation": "sha256('lokalbot-upgrade-fixture-<account>')",
           "accounts": ["screenshot-key", "chat-key"],
           "generatedAt": datetime.datetime.now(datetime.timezone.utc).isoformat(),
           "note": "Synthetic library and test-only keys. Safe to commit."}, open(sys.argv[2], "w"), indent=2)
PY
defaults delete "$DOMAIN" >/dev/null 2>&1 || true
for account in screenshot-key chat-key; do
  security delete-generic-password -s "$DOMAIN" -a "$account" >/dev/null 2>&1 || true
done
echo "$OUT"
