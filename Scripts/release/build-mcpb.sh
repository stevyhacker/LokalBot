#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."

VERSION=$(sed -n 's/^ *CFBundleShortVersionString: *"\(.*\)"/\1/p' project.yml | head -1)
[ -n "$VERSION" ] || {
  echo "could not read CFBundleShortVersionString from project.yml" >&2
  exit 1
}

WORK=$(mktemp -d /tmp/lokalbot-mcpb.XXXXXX)
trap 'rm -rf "$WORK"' EXIT
STAGE="$WORK/stage"
TOOL_DIR="$WORK/tool"
mkdir -p "$STAGE" "$TOOL_DIR"

cat > "$STAGE/manifest.json" <<MANIFEST
{
  "manifest_version": "0.3",
  "name": "lokalbot",
  "display_name": "LokalBot Meetings",
  "version": "$VERSION",
  "description": "Ask your private, on-device meeting library: list, read, and search meetings, or get synthesized answers from LokalBot's local model. Requires the LokalBot app (www.lokalbot.com).",
  "author": { "name": "LokalBot" },
  "server": {
    "type": "binary",
    "entry_point": "run.sh",
    "mcp_config": {
      "command": "\${__dirname}/run.sh",
      "args": []
    }
  },
  "compatibility": { "platforms": ["darwin"] }
}
MANIFEST

cat > "$STAGE/run.sh" <<'RUNSH'
#!/bin/bash
CLI="/Applications/LokalBot.app/Contents/Helpers/lokalbot-cli"
if [ ! -x "$CLI" ]; then
  echo "LokalBot.app not found in /Applications — install LokalBot first (https://www.lokalbot.com), then re-enable this extension." >&2
  exit 1
fi
exec "$CLI" mcp
RUNSH
chmod +x "$STAGE/run.sh"

cp Scripts/release/mcpb/package.json Scripts/release/mcpb/package-lock.json "$TOOL_DIR/"
(cd "$TOOL_DIR" && npm ci --ignore-scripts --no-audit --no-fund --silent)
MCPB="$TOOL_DIR/node_modules/.bin/mcpb"
"$MCPB" validate "$STAGE/manifest.json"
mkdir -p dist
"$MCPB" pack "$STAGE" dist/LokalBot.mcpb
echo "built dist/LokalBot.mcpb (version $VERSION)"
