#!/usr/bin/env bash
set -euo pipefail
if [ -z "${LOKALBOT_LIVE_BUS:-}" ]; then
  exec env LOKALBOT_LIVE_BUS=1 dbus-run-session -- "$0" "$@"
fi
cd "$(dirname "$0")/../../.."
binary="$(cargo test -q --locked -p lokalbot-platform --test live_input_method --no-run --message-format=json |
  python3 -c 'import json, sys
executables = [a["executable"] for a in map(json.loads, sys.stdin)
               if a.get("executable") and a["target"]["name"] == "live_input_method"]
if len(executables) != 1:
    sys.exit(f"Expected one live_input_method executable, found {len(executables)}")
print(executables[0])')"
runtime="$(mktemp -d)"
chmod 700 "$runtime"
helper="$runtime/input-method"
printf '#!/usr/bin/env bash\nexec %q --ignored --exact plasma_input_method_host --test-threads=1 --nocapture\n' "$binary" >"$helper"
chmod 700 "$helper"
export XDG_RUNTIME_DIR="$runtime"
unset DISPLAY WAYLAND_DISPLAY SWAYSOCK HYPRLAND_INSTANCE_SIGNATURE
export KWIN_COMPOSE=Q XDG_CURRENT_DESKTOP=KDE XDG_SESSION_TYPE=wayland
kwin_wayland --virtual --socket wayland-kwin --width 1280 --height 800 \
  --no-lockscreen --no-global-shortcuts --inputmethod "$helper" >"$runtime/kwin.log" 2>&1 &
pids=($!)
trap 'kill "${pids[@]}" 2>/dev/null || true; rm -rf "$runtime"' EXIT
for _ in $(seq 100); do
  [ -S "$runtime/wayland-kwin" ] && [ -S "$runtime/lokalbot/kwin-input-method.sock" ] && break
  sleep 0.1
done
[ -S "$runtime/lokalbot/kwin-input-method.sock" ] || { cat "$runtime/kwin.log" >&2; exit 1; }
export WAYLAND_DISPLAY=wayland-kwin GDK_BACKEND=wayland

"$binary" --ignored --test-threads=1 --nocapture kwin
