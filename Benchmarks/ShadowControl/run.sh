#!/bin/bash
set -euo pipefail
test "$(uname -s)" = Linux
umask 077
ulimit -c 0
assets=${SHADOW_ASSETS:-"$PWD/Local/ShadowControlBench/assets"}
mkdir -p "$PWD/Local"
HOME=$(mktemp -d "$PWD/Local/shadow.XXXXXXXX")
export HOME
export XDG_RUNTIME_DIR="$HOME/runtime"
if (( ${#XDG_RUNTIME_DIR} > 85 )); then
    echo "Use a shorter checkout path for Unix-domain audio sockets." >&2
    exit 2
fi
mkdir -m 700 "$XDG_RUNTIME_DIR"
export LOKALBOT_SHADOW_BENCH="$HOME"
touch "$HOME/synthetic-only"
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" XDG_CACHE_HOME="$HOME/.cache"
export XDG_SESSION_TYPE=x11 SAL_USE_VCLPLUGIN=gtk3 GTK_MODULES=gail:atk-bridge NO_AT_BRIDGE=0 GDK_BACKEND=x11 LANG=C.UTF-8
unset LOKALBOT_STORAGE_ROOT PULSE_SERVER PIPEWIRE_REMOTE XDG_SESSION_ID SSH_AUTH_SOCK WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER XDG_CURRENT_DESKTOP
if [[ "${1:-}" == "--live" ]]; then
    export SHADOW_LIVE=1
fi
if [[ ( "${1:-}" == "--app" || "${1:-}" == "--live" ) && -z "${SHADOW_NO_MODELS:-}" ]]; then
    assets=$(realpath "$assets")
    test -x "$assets/llama-b12977/llama-server"
    runtime="$HOME/runtimes/llama-cpp/b12977-ubuntu-x64"
    speech="$HOME/models/speech/qwen3-asr-0.6b-lokalbot-v1"
    mkdir -p "$runtime" "$speech"
    ln -s "$assets/llama-b12977" "$runtime/bin"
    mount_model() {
        local f=$1
        test -s "$assets/$f"
        ln -s "$assets/$f" "$HOME/models/$f"
        if [[ -s "$assets/$f.sha256" && ! "$assets/$f" -nt "$assets/$f.sha256" ]]; then
            cp "$assets/$f.sha256" "$HOME/models/$f.sha256"
        fi
    }
    if [[ -n "${SHADOW_LIVE_QWEN4:-}" ]]; then
        for f in Qwen4-35B-A3B-Q4_K_M-0000{1,2,3}-of-00003.gguf mmproj-Qwen4-35B-A3B-Q8_0.gguf; do
            mount_model "$f"
        done
    fi
    if [[ -n "${SHADOW_LIVE_VISION:-}" ]]; then
        for f in Qwen3.5-2B-Q4_K_M.gguf Qwen3.5-2B-mmproj-F16.gguf; do
            mount_model "$f"
        done
    fi
    for f in Qwen3-ASR-0.6B-LokalBot-v1-Q8_0.gguf mmproj-Qwen3-ASR-0.6B-Q8_0.gguf; do
        ln -s "$assets/$f" "$speech/$f"
    done
    printf '%s\n' '{"build":"b12977","asset":"llama-b12977-bin-ubuntu-x64.tar.gz","sha256":"59087e9af2e630a53bc41949c297b69a34d8c2b5aa6b60e1aa1fe11804d0a76b","backend":"cpu","server":"bin/llama-server"}' > "$runtime/install.json"
fi
if [[ -n "${SHADOW_DRAFT:-}" && -z "${SHADOW_NO_MODELS:-}" ]]; then
    model=Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf
    test -s "$assets/$model"
    ln -s "$assets/$model" "$HOME/models/$model"
fi
printf 'Using disposable desktop %s\n' "$HOME" >&2
entry=run.py
if [[ "${1:-}" = "--audio-check" ]]; then entry=virtual_audio.py; fi
if [[ "${1:-}" = "--app" || "${1:-}" = "--live" ]]; then entry=app.py; fi
exec xvfb-run -a -s '-screen 0 1440x900x24 -nolisten tcp' dbus-run-session -- /usr/bin/python3 -B "Benchmarks/ShadowControl/$entry" "$@"
