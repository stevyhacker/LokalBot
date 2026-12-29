#!/bin/bash
set -euo pipefail
umask 077
test "$(uname -s)" = Linux
bench=Benchmarks/ShadowControl
root=Local/ShadowControlBench
out=${1:-"$root/comparison"}
app=LinuxWindows/target/release/lokalbot
test -x "$app"
test -x LinuxWindows/target/release/examples/shadow_control
suite=compare
if [[ "${2:-}" == "--writer" ]]; then
    suite=briefing
    /usr/bin/python3 -B "$bench/briefing.py"
    sha256sum --quiet -c "$bench/briefing-audio.sha256"
else
    test -z "${2:-}"
    sha256sum --quiet -c "$bench/audio.sha256" "$bench/live-audio.sha256"
fi
mkdir "$out"
sha256sum "$app" LinuxWindows/target/release/examples/shadow_control > "$out/binaries.sha256"
export SHADOW_BUILD=release SHADOW_LIVE_VISION=1 SHADOW_LIVE_QWEN4=1
if [[ "$suite" == compare ]]; then export SHADOW_DRAFT=1; else unset SHADOW_DRAFT; fi
unset SHADOW_GUIDE SHADOW_PREVIOUS SHADOW_MEMORY SHADOW_NO_MODELS SHADOW_AUDIT SHADOW_MISSING_PAIR SHADOW_DIRECT_ONLY

trial() {
    local model=$1 case_name=$2 variant=$3 count=$4 label=$5
    local file="$out/$label-$model-$variant.log"
    printf 'Running %s\n' "$file"
    SHADOW_LIVE_MODEL="$model" SHADOW_VARIANT="$variant" SHADOW_COUNT="$count" SHADOW_CASE="$case_name" \
        bash "$bench/run.sh" --live > "$file" 2>&1 || {
        tail -25 "$file" >&2
        return 1
    }
    echo 'Replay finished' >> "$file"
    grep -c '^Trial ' "$file"
}

small=qwen3.5-2b
large=qwen4-35b-a3b
for variant in {0..7}; do
    if (( variant % 4 == 0 || variant % 4 == 3 )); then
        order=("$small" "$large")
    else
        order=("$large" "$small")
    fi
    for model in "${order[@]}"; do
        trial "$model" "$suite" "$variant" 1 "$suite"
    done
done
if [[ "$suite" == compare ]]; then
    for model in "$small" "$large"; do
        SHADOW_DIRECT_ONLY=1 trial "$model" motion 0 4 motion
    done
    for model in "$large" "$small"; do
        SHADOW_DIRECT_ONLY=1 trial "$model" viewer 0 8 viewer
    done
    for model in automatic "$large"; do
        SHADOW_AUDIT=1 trial "$model" compare 0 1 audit
    done
    SHADOW_LIVE_QWEN4="" SHADOW_AUDIT=1 SHADOW_MISSING_PAIR=1 trial "$large" compare 0 1 missing
    grep -q '^Check missing pin refused' "$out/missing-$large-0.log"
fi
sha256sum --quiet -c "$out/binaries.sha256"
/usr/bin/python3 -B "$bench/comparison_report.py" "$out"
