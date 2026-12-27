# Linux CUDA reference · Tesla T4 · 2026-12-27 UTC

On this Google Colab VM, Qwen3.5 4B decoded at 46.27–49.28 tokens/s and Gemma 4 E2B at 66.45–66.86 tokens/s. These are synthetic throughput measurements on a hosted accelerator. Keep them separate from desktop recommendations. VM scheduling, driver versions, device power limits and thermal conditions can all affect the result.

## Environment

- Ubuntu 24.04.5 LTS, Linux 6.6.159+ x86_64. Intel Xeon CPU @ 2.00 GHz as exposed to the guest, two logical CPUs available, 12.67 GiB visible RAM.
- NVIDIA Tesla T4 (compute capability 7.5), driver 580.82.07. `nvidia-smi` reported 15,360 MiB total. `llama-bench --list-devices` reported 14,912 MiB on CUDA0 with 14,807 MiB free at the check. Host power source and ambient temperature were unavailable.
- The [Linux CUDA 12.8 build pinned by LokalBot](https://github.com/stevyhacker/LokalBot/blob/407302f7d312461804190990b24be9316407e1a3/LinuxWindows/crates/lokalbot-ai/src/runtime/cuda.rs) comes from llama.cpp b13604 (`eab7ba7ffcc21ecc0ec05004cf14c7ebdfc3cb2d`). The first process logged CUDA driver API 13.0 and runtime 12.8. All runs reported one CPU thread. The Windows report uses the same model files and build number with a different CUDA distribution.

## Throughput

Tokens/s, mean ± sample standard deviation over five repetitions in each cell. Each row used a fresh process. Pass A ran Qwen then Gemma. Pass B reversed that order. No prompts, recordings or application data were used.

| Model | Pass | pp512 | pp4096 | tg128 |
| --- | --- | ---: | ---: | ---: |
| Qwen | A | 1631.26 ± 197.86 | 1654.04 ± 13.75 | 49.28 ± 0.87 |
| Gemma | A | 5145.12 ± 1039.11 | 6780.24 ± 18.22 | 66.86 ± 0.64 |
| Gemma | B | 5060.53 ± 825.57 | 6482.24 ± 71.56 | 66.45 ± 0.95 |
| Qwen | B | 1587.06 ± 3.97 | 1546.44 ± 9.14 | 46.27 ± 0.20 |

## Memory and temperature

| Process | Peak RSS (MiB) | Device VRAM first → peak (MiB) | GPU first → peak (°C) | Samples | Wall time (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Qwen A | 2978.07 | 0 → 3403 | 42 → 72 | 1988 | 199.588 |
| Gemma A | 4070.47 | 0 → 2559 | 72 → 82 | 1349 | 135.271 |
| Gemma B | 4070.15 | 0 → 2559 | 82 → 83 | 174 | 17.119 |
| Qwen B | 2977.29 | 0 → 3403 | 79 → 79 | 341 | 33.919 |

Peak RSS is the child's Linux `wait4` maximum resident set size in KiB divided by 1024. Each GPU trace started about 350 ms before process launch and ended at process exit. The GPU figures include all device users. Sampling can miss short peaks. Wall time includes loading and all three tests.

The first process for each model took substantially longer than the second. Qwen fell from 199.6 to 33.9 seconds and Gemma from 135.3 to 17.1 seconds. The measurements do not isolate the reason. The throughput table uses the timed repetitions, so the process durations are unsuitable for predicting interactive token latency.

## Reproduction

Check sizes and SHA-256 before extracting both release archives into a fresh directory. Save the two models as `qwen.gguf` and `gemma.gguf` at the root of that directory.

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| [Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf](https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF/resolve/b7c9e3308abcf996350e35c9dc97d9590bf6a00a/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf) | 2741241952 | `678f3d49c92ece8cd9425bad9e30cd626d35149b00f5dc2b661cb78ad9346ab0` |
| [Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf](https://huggingface.co/stevyhacker/Gemma-4-E2B-LokalBot-GGUF/resolve/e089648312aee558514a13dbbd4efb19a0b3eb25/Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf) | 3845323008 | `ea8c01dd28abaae0a6664eb9c1324f6bf6cd0ffef99dace496510f7cceb40581` |
| [llama-b13604-bin-ubuntu-cuda-12.8-x64.tar.gz](https://github.com/ggml-org/llama.cpp/releases/download/b13604/llama-b13604-bin-ubuntu-cuda-12.8-x64.tar.gz) | 253991135 | `b77186bc392700b68f9311bb98b4b8ae6fdd4d204137d0604b86e8c51fd3b33f` |
| [cudart-llama-b13604-bin-ubuntu-cuda-12.8-x64.tar.gz](https://github.com/ggml-org/llama.cpp/releases/download/b13604/cudart-llama-b13604-bin-ubuntu-cuda-12.8-x64.tar.gz) | 594379775 | `94bf11288e492c9150e781fda0fdda5f7f2ce565dd8fb1d6da6c86c8244ecee5` |

Run this in the extraction directory. Python locates the extracted executable and shared libraries without relying on an existing installation. For the separate memory and temperature trace, sample concurrently with `nvidia-smi --query-gpu=memory.used,temperature.gpu --format=csv,noheader,nounits --loop-ms=100`.

```sh
python3 - <<'PY'
import json, os, subprocess
from pathlib import Path

root = Path.cwd()
bench, = (p for p in root.rglob("llama-bench") if p.is_file())
libs = sorted({str(p.parent) for p in root.rglob("*.so*") if p.is_file()})
env = os.environ.copy()
env["LD_LIBRARY_PATH"] = os.pathsep.join(filter(None, [*libs, env.get("LD_LIBRARY_PATH")]))
for name in ("qwenA", "gemmaA", "gemmaB", "qwenB"):
    model = root / (name[:-1] + ".gguf")
    result = subprocess.check_output(
        [str(bench), "-m", str(model), "-ngl", "99", "-p", "512,4096", "-n", "128",
         "-r", "5", "-o", "json"], env=env
    )
    if len(json.loads(result)) != 3:
        raise ValueError(f"Unexpected benchmark output for {name}")
    (root / (name + ".json")).write_bytes(result)
PY
```

<details>
<summary>Elapsed nanoseconds for all 60 repetitions</summary>

For each sample divide the token count times 1,000,000,000 by the elapsed nanoseconds. All 12 means and sample standard deviations recomputed this way agreed with `avg_ts` and `stddev_ts` to within 0.000002 tokens/s.

| Run | Test | 1 | 2 | 3 | 4 | 5 |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Qwen A | pp512 | 400804275 | 296339734 | 298003881 | 298011050 | 298546139 |
| Qwen A | pp4096 | 2449322934 | 2469123285 | 2471765648 | 2488799884 | 2503501858 |
| Qwen A | tg128 | 2540918498 | 2576342593 | 2587668637 | 2625727300 | 2659751915 |
| Gemma A | pp512 | 123824405 | 118728795 | 107367709 | 81952255 | 81760588 |
| Gemma A | pp4096 | 603168941 | 602506214 | 603474590 | 604800325 | 606608215 |
| Gemma A | tg128 | 1924668794 | 1890331641 | 1904431861 | 1915353767 | 1937689869 |
| Gemma B | pp512 | 125813343 | 120321242 | 89431581 | 92359051 | 89679207 |
| Gemma B | pp4096 | 627146648 | 630996281 | 644334913 | 628157129 | 629079748 |
| Gemma B | tg128 | 1946085804 | 1938766505 | 1953452406 | 1895983315 | 1898223391 |
| Qwen B | pp512 | 323367868 | 322340192 | 322495828 | 323390001 | 321458356 |
| Qwen B | pp4096 | 2662446994 | 2662591310 | 2653693008 | 2637178396 | 2627810230 |
| Qwen B | tg128 | 2779401439 | 2771371974 | 2769547593 | 2762583084 | 2747911686 |

</details>
