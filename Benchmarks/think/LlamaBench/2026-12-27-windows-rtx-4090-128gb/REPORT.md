# Windows 11 · RTX 4090 · llama-bench · 2026-12-27

On this desktop, Qwen3.5 4B decoded at 250 tokens/s and Gemma 4 E2B at 273–274 tokens/s. Reversing the run order changed each model's mean decode rate by less than 0.5%. The largest variation within a run was Gemma's 512-token prefill. Its first repetition was the slowest in both passes. All repetitions are included.

## Machine and runtime

- Intel Core Ultra 9 285K, 128 GiB installed RAM, Windows 11 Pro for Workstations 10.0.26300, AC power. A remote desktop session and ordinary desktop applications remained open.
- NVIDIA GeForce RTX 4090, 24 GiB (24,564 MiB reported by `nvidia-smi`), WDDM, driver 621.24. The logs identified one CUDA device with compute capability 8.9 and loaded the CUDA 13.5 backend. Both the CUDA driver API and runtime reported 13.5.
- [LokalBot runtime pin](https://github.com/stevyhacker/LokalBot/blob/407302f7d312461804190990b24be9316407e1a3/LinuxWindows/crates/lokalbot-ai/src/runtime/cuda.rs) and [upstream llama.cpp b13604](https://github.com/ggml-org/llama.cpp/releases/tag/b13604), commit `eab7ba7ffcc21ecc0ec05004cf14c7ebdfc3cb2d`. The earlier rows in the parent directory used b12774.

## Throughput

Mean ± sample standard deviation in tokens/s, five repetitions per cell. Each row is a separate process. Pass A ran Qwen then Gemma. Pass B reversed the order. The tests use synthetic tokens and measure prompt processing and generation separately.

| Model | Pass | pp512 | pp4096 | tg128 |
| --- | --- | ---: | ---: | ---: |
| Qwen3.5 4B Q4_K_M | A | 17754.45 ± 804.21 | 17336.34 ± 325.10 | 250.32 ± 4.91 |
| Gemma 4 E2B i1-Q6_K | A | 41958.06 ± 4250.36 | 49424.11 ± 950.63 | 274.09 ± 2.43 |
| Gemma 4 E2B i1-Q6_K | B | 42067.16 ± 3506.92 | 49811.00 ± 645.75 | 272.86 ± 4.88 |
| Qwen3.5 4B Q4_K_M | B | 18020.21 ± 902.60 | 17342.48 ± 295.43 | 249.89 ± 4.68 |

## Memory and temperature

| Model | Pass | Peak working set (MiB) | Device VRAM before → peak (MiB) | GPU before → peak (°C) | GPU samples |
| --- | --- | ---: | ---: | ---: | ---: |
| Qwen | A | 3164.41 | 897 → 4591 | 28.34 → 41.85 | 255 |
| Gemma | A | 2727.91 | 913 → 3703 | 32.42 → 39.25 | 50 |
| Gemma | B | 2727.77 | 913 → 3703 | 28.77 → 34.85 | 46 |
| Qwen | B | 3164.09 | 913 → 4591 | 30.94 → 43.82 | 56 |

For each process, a PowerShell loop refreshed the process object and kept the highest observed `PeakWorkingSet64` divided by 2²⁰ as the Windows RSS measure. Each iteration queried `nvidia-smi --query-gpu=memory.used,temperature.gpu --format=csv,noheader,nounits` and then slept for 50 ms. The actual interval includes query time. VRAM is device-wide and includes the display and background applications. Sampling can miss brief peaks. The peaks cover loading and all three tests together. These numbers do not measure end-to-end application latency or quality.

## Reproduction

File sizes and SHA-256 digests matched the pinned downloads before extraction or use. The two GGUFs were saved locally as `qwen.gguf` and `gemma.gguf` respectively.

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| [Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF/resolve/b7c9e3308abcf996350e35c9dc97d9590bf6a00a/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf) | 2741241952 | `678f3d49c92ece8cd9425bad9e30cd626d35149b00f5dc2b661cb78ad9346ab0` |
| [Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF/resolve/e089648312aee558514a13dbbd4efb19a0b3eb25/Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf) | 3845323008 | `ea8c01dd28abaae0a6664eb9c1324f6bf6cd0ffef99dace496510f7cceb40581` |
| [llama-b13604-bin-win-cuda-13.5-x64.zip](https://github.com/ggml-org/llama.cpp/releases/download/b13604/llama-b13604-bin-win-cuda-13.5-x64.zip) | 239839375 | `ecafe7f65b38f072e49aa40532f163727fffd5a2a4e89ef3c6dc3935622420c8` |
| [cudart-llama-bin-win-cuda-13.5-x64.zip](https://github.com/ggml-org/llama.cpp/releases/download/b13604/cudart-llama-bin-win-cuda-13.5-x64.zip) | 426314199 | `c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba` |

Extract both archives to the same directory. With the two models in that directory, run these commands in PowerShell. For pass B, reverse the order and use separate output paths.

```powershell
.\llama-bench.exe -m qwen.gguf -ngl 99 -p '512,4096' -n 128 -r 5 -o json > qwen.json
.\llama-bench.exe -m gemma.gguf -ngl 99 -p '512,4096' -n 128 -r 5 -o json > gemma.json
```

All four processes exited with code 0. The JSON reported `backends=CUDA`, `n_gpu_layers=99`, `n_threads=24`, `n_batch=2048`, `n_ubatch=512`, `type_k=f16`, `type_v=f16` and `flash_attn=-1`. The layer count is the requested offload setting.

<details>
<summary>Per-repetition timing checks (nanoseconds)</summary>

For each elapsed time below, divide the token count × 10⁹ by the elapsed nanoseconds. The arithmetic mean and sample standard deviation of the five rates reproduce the corresponding JSON fields `avg_ts` and `stddev_ts` to six decimal places.

| Run | Test | 1 | 2 | 3 | 4 | 5 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Qwen A | pp512 | 31168900 | 28879900 | 28608900 | 28171500 | 27606900 |
| Qwen A | pp4096 | 240596400 | 231918900 | 232030800 | 236048900 | 241071000 |
| Qwen A | tg128 | 503844800 | 521867100 | 504331900 | 523246200 | 504242700 |
| Gemma A | pp512 | 14850800 | 11470700 | 11757600 | 11984200 | 11529100 |
| Gemma A | pp4096 | 85224000 | 83833500 | 81700300 | 81361200 | 82377400 |
| Gemma A | tg128 | 468337700 | 468994600 | 464346700 | 472000600 | 461454500 |
| Gemma B | pp512 | 14158300 | 12220500 | 11888300 | 11361400 | 11598400 |
| Gemma B | pp4096 | 84034300 | 81647800 | 81206100 | 82167000 | 82154900 |
| Gemma B | tg128 | 477605600 | 459509000 | 474410600 | 460990700 | 473576500 |
| Qwen B | pp512 | 31106300 | 28428700 | 27646400 | 27601000 | 27583600 |
| Qwen B | pp4096 | 240034400 | 232917600 | 231861800 | 235660500 | 240715600 |
| Qwen B | tg128 | 504522000 | 523602400 | 505483600 | 522259100 | 505951900 |

</details>
