#!/bin/bash
set -euo pipefail
umask 077
test "$(uname -s)" = Linux
bench=Benchmarks/ShadowControl
root=Local/ShadowControlBench
out=${1:-"$root/live-run"}
build=${SHADOW_BUILD:-release}
test -x "LinuxWindows/target/$build/lokalbot"
test -x "LinuxWindows/target/$build/examples/shadow_control"
test -x "$root/baseline/lokalbot"
sha256sum --quiet -c "$bench/audio.sha256" "$bench/live-audio.sha256"
mkdir "$out"
sha256sum "LinuxWindows/target/$build/lokalbot" "$root/baseline/lokalbot" > "$out/binaries.sha256"

trial() {
    local label=$1 count=$2 case_name=$1
    local options=()
    case "$label" in
        previous) case_name=writer; options+=(SHADOW_PREVIOUS=1) ;;
        interrupt-*) case_name=interrupt ;;
    esac
    if [[ "$label" != ocr ]]; then options+=(SHADOW_LIVE_VISION=1); fi
    printf 'Running %s\n' "$label"
    env -u SHADOW_LIVE_VISION -u SHADOW_PREVIOUS -u SHADOW_MEMORY -u SHADOW_AUDIT \
        -u SHADOW_NO_MODELS -u SHADOW_GUIDE SHADOW_DRAFT=1 SHADOW_BUILD="$build" \
        SHADOW_COUNT="$count" SHADOW_CASE="$case_name" "${options[@]}" \
        bash "$bench/run.sh" --live > "$out/$label.log" 2>&1 || {
        tail -18 "$out/$label.log" >&2
        return 1
    }
    echo 'Replay passed' >> "$out/$label.log"
    grep -c '^Trial ' "$out/$label.log"
}

for name in writer previous viewer; do trial "$name" 36; done
for name in motion editor draft grounded ocr canvas; do trial "$name" 12; done
for i in {1..6}; do trial "interrupt-$i" 1; done
