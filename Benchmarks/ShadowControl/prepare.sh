#!/bin/bash
set -euo pipefail
umask 077
test "$(uname -s)-$(uname -m)" = Linux-x86_64
dir=${SHADOW_ASSETS:-"$PWD/Local/ShadowControlBench/assets"}
mkdir -p "$dir"
cd "$dir"

fetch() {
    local prefix=$1 name=$2 sha=$3
    if [[ ! -f "$name" ]]; then
        curl -q -fsSL --proto '=https' --retry 2 -o "$name.partial" "$prefix/$name"
        echo "$sha  $name.partial" | sha256sum -c -
        mv "$name.partial" "$name"
    else
        echo "$sha  $name" | sha256sum -c -
    fi
}

speech=https://huggingface.co/stevyhacker/Qwen3-ASR-0.6B-LokalBot-GGUF/resolve/4f9e435248343b208223ce33fa1a8b0b2f2e6bc6
writer=https://huggingface.co/stevyhacker/Qwen3.5-2B-LokalBot-GGUF/resolve/4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959
runtime=https://github.com/ggml-org/llama.cpp/releases/download/b12977
fetch "$speech" Qwen3-ASR-0.6B-LokalBot-v1-Q8_0.gguf c7493d2b337bb351f1c562337e7c9fdfef0195a26d4e91cfae805a6416066c3c
fetch "$speech" mmproj-Qwen3-ASR-0.6B-Q8_0.gguf 41a342b5e4c514e968cb756de6cd1b7be39eff43c44c57a2ef5fc6522e36603d
fetch "$writer" Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf 034cc622fa591ed3244a32443c0f7800e938c3d3c46b82a49e968d3e188157e2
fetch "$runtime" llama-b12977-bin-ubuntu-x64.tar.gz 59087e9af2e630a53bc41949c297b69a34d8c2b5aa6b60e1aa1fe11804d0a76b
tar --no-same-owner -xzf llama-b12977-bin-ubuntu-x64.tar.gz
test -x llama-b12977/llama-server
