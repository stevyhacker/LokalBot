# Cohere Transcribe 2 & 2 Nano CoreML vs Qwen3-ASR 1.7B LokalBot v3 on Apple M4 Max

Date: 2026-12-20  
Machine: MacBook Pro, Apple M4 Max, 48 GB unified memory, macOS 27.2.1  
Candidates:
- `FluidInference/cohere-transcribe-2.0-nano-coreml` (`q8/`, rev `e7abe35295a4`, `509.9 MB`: `cohere_encoder_v3` + `cohere_cross_kv` + `cohere_decoder_cache_external_v5_int8` + `cohere_alignment_head`, FluidAudio `0.18.8`)
- `FluidInference/cohere-transcribe-2.0-coreml` (`f16/`, rev `3f6bb6d6f043`, `4.34 GB`: `cohere_encoder_v3` + `cohere_cross_kv` + `cohere_decoder_cache_external_v5` + `cohere_alignment_head`, FluidAudio `0.18.8`)

Baseline:
- `Qwen3-ASR-1.7B-LokalBot-v3` (`Q8_0`, `2.52 GB`, `/opt/homebrew/bin/llama-server` build `12977` Metal, `-ngl 99 -c 6144 --parallel 3 --ubatch-size 2048 --cache-ram 0`, identical `/completion` prompt to `QwenLlamaASR`)

Audio manifests: identical SHA-256 frozen manifests from [2026-12-08/eval_spec.json](../2026-12-08/eval_spec.json) (`holdout_manifest.json`, `ami_large_manifest.json`), plus 6 stitched long-form tracks (`31–131 s`, 3 English and 3 Serbian) built from `guard_lang/en` and `south_slavic/sr` with `0.4 s` gaps.

## Recommendation

1. **Keep `Qwen3-ASR-1.7B-LokalBot-v3` as LokalBot's default local transcription model.** Cohere Transcribe 2 supports 14 languages only, fails on Serbian (`94.1–94.6%` WER vs `14.51%` for Qwen3-1.7B v3), drops the English sentence in 4 of 5 `EN+DE` code-switch clips, and has no vocabulary prompting.
2. **Upgrade LokalBot's opt-in macOS `Cohere Transcribe 2 Nano` CoreML integration to FluidAudio `0.18.8` (`v3` + `v5_int8` + `cohere_alignment_head`).** CoreML `q8 + v5_int8` matches Colab PyTorch `fp16` accuracy within `0.00–0.11 pp`, fixes the Neural Engine `pow` RMSNorm bug (#1242), adds native CoreML word timestamps at `12 ms/clip` overhead with zero alignment errors across supported languages, and shrinks the pinned download from `530 MB` to `510 MB`.
3. **Do not ship `Cohere Transcribe 2 (2B)` CoreML `f16` locally yet.** Although 2B achieves the lowest English and European WER, its fixed 35 s FP16 encoder takes `460–470 ms` per window on M4 Max (`594–658 ms` on short clips, `2.6–4.2×` slower than Qwen3-1.7B v3), reaches `7.59 GB` max RSS with word timestamps (`4.08 GB` without), and requires a `4.34 GB` download.

## 1. Accuracy (Paired Core Suite, `237` clips, `41.7 min`)

| Subset (`n`) | Cohere 2B CoreML `f16` | Cohere 2 Nano CoreML `q8` (`auto`) | `Qwen3-1.7B-v3` (pinned) | `Qwen3-1.7B-v3` (`auto`) |
| --- | ---: | ---: | ---: | ---: |
| Guard EN (`40`, raw / Whisper) | **3.02%** / **4.61%** | 4.19% / 6.03% | 3.49% / 4.96% | 3.49% / 4.96% |
| AMI Holdout IHM (`25`, Whisper) | **5.15%** | 8.48% | 5.76% | 5.76% |
| AMI Holdout SDM (`25`, Whisper) | **21.92%** | 24.66% | 23.56% | 23.56% |
| Long EN `31–101 s` (`3`, Whisper) | **8.24%** | 8.47% | 9.88% | 9.65% |
| Vocab Bias EN (`8`, WER / recall) | 2.58% / 96% | 2.58% / 96% | 2.58% / **100%** | **2.06%** / **100%** |
| Distractor EN (`7`, raw) | **5.41%** | 6.08% | 6.76% | 6.76% |
| Dictation Silence (`24`) | **24/24 (0 w)** | **24/24 (0 w)** | **24/24 (0 w)** | **24/24 (0 w)** |
| Guard DE/FR/ES (`30`, pooled) | **3.62%** | 4.74% | 4.74% | 4.74% |
| Code-Switch `EN+DE` (`5`) | 42.11% | 33.49% | **3.83%** | **3.83%** |
| Serbian FLEURS (`40`) | 94.12% | 94.64% | **14.51%** | 15.16% |
| Vocab Bias SR (`7`, WER / recall) | 85.85% / 5% | 96.23% / 5% | 8.49% / **100%** | **7.55%** / **100%** |
| Distractor SR (`8`) | 89.55% | 97.01% | **14.93%** | 16.42% |
| Code-Switch `SR+EN` (`12`) | 58.85% | 52.26% | **19.34%** | **19.34%** |
| Long SR `31–131 s` (`3`) | 96.96% | 94.85% | 17.33% | **17.10%** |

### CoreML `q8 + v5_int8` Parity vs Colab PyTorch `fp16` (`727` clips, `89.8 min`)

| Benchmark | Nano CoreML `q8 + v5_int8` (M4 Max) | Nano PyTorch `fp16` (Dec 8 Colab) | Drift |
| --- | ---: | ---: | ---: |
| AMI-400 IHM (`200`, Whisper / raw) | `7.63%` / `8.09%` | `7.52%` / `8.01%` | `+0.11 pp` / `+0.08 pp` |
| AMI-400 SDM (`200`, Whisper / raw) | `22.24%` / `23.39%` | `22.24%` / `23.35%` | `0.00 pp` / `+0.04 pp` |
| Guard EN/DE/FR/ES (`160`, `auto`) | `4.17%` | `4.17%` | `0.00 pp` |

## 2. Apple M4 Max Speed, Load Time, Memory, and Word Timestamps

| Metric | Cohere 2B CoreML `f16` | Cohere 2 Nano CoreML `q8` | `Qwen3-1.7B-v3` (`llama.cpp` Metal) |
| --- | ---: | ---: | ---: |
| Download size (with word alignment) | `4.34 GB` | **`0.51 GB`** | `2.52 GB` (+`1.1 GB` CoreML aligner) |
| Cold / warm load | `14.6 s` / `0.20 s` | `15.9 s` / **`0.28 s`** (`0.13 s` no TS) | `5.03 s` / `0.55 s` |
| Core suite (`237` clips, `41.7 min`) | `182.6 s` (`13.7×` RT) | **`40.8 s` (`61.3×` RT)** | `76.7 s` (`32.6×` c=1) / `47.7 s` (`52.5×` c=3) |
| Full suite (`727` clips, `89.8 min`) | — | **`107.8 s` (`49.9×` RT)** | — |
| Short clip median (AMI IHM ~4.3 s) | `594 ms` (`7.3×` RT) | **`119 ms` (`36.6×` RT)** | `158 ms` (`27.9×` RT, c=1) |
| Medium clip median (Guard EN ~9.3 s) | `658 ms` (`13.6×` RT) | **`146 ms` (`61.7×` RT)** | `249 ms` (`36.3×` RT, c=1) |
| Long English (`31–101 s`, single-stream) | `28.7×` RT (`26.7×` no TS) | **`96.3×` RT (`99.3×` no TS)** | `40.1×` RT (c=1) |
| Peak RSS (no TS / with TS) | `4.08 GB` / `7.59 GB` | **`141 MB` / `402–574 MB`** | `3.34 GB` (decoder only) |
| Peak `phys_footprint` (no TS / with TS) | `236 MB` / `815 MB` | **`113 MB` / `737–897 MB`** | `1.43 GB` (decoder only) |
| Word timestamp step median | `14–15 ms` | **`12 ms`** | separate aligner pass |
| EN/EU mono / bounds / align errors | **0 / 0 / 0** | **0 / 0 / 0** | — |
| Capped 251-token windows | `10` (all Serbian) | `1` (Serbian long track) | — |

## Artifacts

- Aggregate metrics and paired bootstrap CIs: [results/summary.json](results/summary.json)
- Comparison chart: [chart.html](chart.html)
