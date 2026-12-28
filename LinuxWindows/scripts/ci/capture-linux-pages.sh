#!/usr/bin/env bash
set -euo pipefail

bin="$1"
out="$2"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
LOKALBOT_STORAGE_ROOT="$work/seed" "$bin" --seed-demo

capture_group() {
  local dir="$work/$1"
  shift
  mkdir -m 700 "$dir"
  cp -R "$work/seed" "$dir/library"
  export XDG_RUNTIME_DIR="$dir" TMPDIR="$dir" CAPTURE_DISPLAY=auto CAPTURE_WAIT=10
  if [ "${CAPTURE_SUFFIX:-}" = -dark ]; then
    python3 - "$dir/library/settings.json" <<'PY'
import json
from pathlib import Path
import sys

path = Path(sys.argv[1])
settings = json.loads(path.read_text()) if path.exists() else {}
settings["appTheme"] = "dark"
path.write_text(json.dumps(settings))
PY
  fi
  "$(dirname "$0")/capture-linux.sh" "$bin" "$dir/library" "$out" "$@"
}

capture_group main today actions meetings timeline people &
pids=($!)
capture_group tools projects ask agent quick-recall &
pids+=($!)
capture_group settings settings settings-models settings-files settings-devices settings-personal-context &
pids+=($!)
CAPTURE_SUFFIX=-dark capture_group dark today meetings ask &
pids+=($!)

failed=0
for pid in "${pids[@]}"; do
  wait "$pid" || failed=1
done
exit "$failed"
