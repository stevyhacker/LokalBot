# TelegramMessenger/TinyASR Evaluation for LokalBot

Date: 2026-12-27  
Candidate: `TelegramMessenger/TinyASR` (HF rev `7a22af6ecb5b28aab96afb92be6b528b079a4d7d`), runtime `dkaraush/tinyasr` (rev `39021c5372df3d311c9968583c60331e03ab097b`, API v10, GPL-3.0-or-later).  
Evaluated packs: `en-ru-uk.tzf.gz` (`31.85 MiB`), `en-es-it-pt.tzf.gz` (`30.71 MiB`), `fr-de.tzf.gz` (`30.78 MiB`), `bg-sr-hr-bs-sl-mk.tzf.gz` (`35.09 MiB`), `tinylid.bin.gz` (`3.70 MiB`), `silero_vad.onnx.gz` (`1.85 MiB`), `tinypar.tpar.gz` (`0.68 MiB`).  
Hardware: Ubuntu 24.04 x86_64, AMD Ryzen 7 9700X (8C/16T, AVX-512 VNNI), 64 GB RAM, `rustc 1.101.0` (`--release`, pure CPU).

## Verdict

**Do not replace `Qwen3-ASR-1.7B-LokalBot-v5` as LokalBot's default transcription engine.** TinyASR is a strong fit as an optional specialist and ultra-lightweight CPU engine, with four clear product takeaways:

1. **Strong opt-in engine for South Slavic, Ukrainian, and CPU-only desktops (macOS, Linux, Windows):** The `35.1 MiB` `bg-sr-hr-bs-sl-mk` pack scored `8.39%` pooled WER across all six full South Slavic FLEURS test sets (`4,997` clips), beating `Qwen3-ASR-1.7B-LokalBot-v5` (`15.72%`, `-7.33 pp`), private `Cohere 2 2.15B v2` (`11.70%`, `-3.31 pp`), `OmniASR-CTC-7B-v2` (`9.36%`, `-0.96 pp`), and `Whisper-large-v3` (`13.95%`, `-5.56 pp`). On Ukrainian (`750` clips), `en-ru-uk` (`31.9 MiB`) hit `6.59%` WER with `99.9%` (`749/750`) `tinylid` separation from Russian. On a Ryzen 7 9700X CPU, single-pack inference ran at `127.7x` realtime (`4` threads, `160 MiB` peak RSS) with native word timestamps, zero silence hallucinations (`74/74` clips), and working hotword context biasing.
2. **Not competitive for English meetings, far-field audio, or long-form English dictation:** On `AMI-400`, `en-ru-uk` scored `14.38%` close-mic IHM (`+5.99 pp` worse than `Qwen3-1.7B-v5`, `+6.87 pp` worse than `Cohere 2 Nano`) and `37.39%` far-field SDM (`+14.63 pp` worse than `v5`, with `38/200` clips dropped empty by internal Silero VAD). On 30-120 s LibriSpeech dictation, it scored `7.54%` (`11.52%` on `test-other`) vs `3.15%` for `Qwen3-1.7B-v3`, `2.58%` for `Cohere 2 Nano`, and `3.95%` for `Parakeet v3`.
3. **Hard architectural constraints for LokalBot's UX:** TinyASR v10 enforces one fixed language per recognition and rejects lists. Bilingual code-switching fails (`46.89%` `en+de`, `48.35-61.11%` `sr+en`) because the decoder silently drops or phonetically mangles the second language. Automatic language routing via `tinylid` works well on `>=30 s` speech (`32/32` on Long Dictation, `99.9%` on Ukrainian), but misroutes `15%` of short `2-12 s` close-mic English clips (`AMI IHM`), `27%` of far-field clips (`AMI SDM`), and `24-41%` of `sr`/`hr`/`bs` clips across sibling dialects. Supporting all 75 languages also means managing 38 separate `.tzf.gz` packs (`~1.3 GB` total) and avoiding `en-es-it-pt` for English (`+6.36 pp` worse on AMI IHM and `+9.92 pp` worse on AMI SDM than `en-ru-uk`).
4. **License split across platforms:** Both TinyASR and desktop LokalBot are `GPL-3.0`, so linking `tinyasr` directly into macOS, Linux, Windows, and Android (Play / direct APK) is license-compatible. Shipping third-party `GPL-3.0` code inside the iOS Companion app on the Apple App Store conflicts with GPLv3 Section 7 / App Store terms unless the copyright holder grants a separate exception, so iOS Companion cannot bundle it without upstream permission (which would break iOS/Android Companion parity if added to Android alone).

## 1. South Slavic Leaderboard (`5,247` clips) & Ukrainian (`750` clips)

Scored on the exact `SouthSlavicLeaderboard` suite (`google/fleurs` full test splits for `sr`, `hr`, `bs`, `sl`, `bg`, `mk`; `disco-eth/WorldSpeech` `cnr_me` test `250` clips; `50` synthetic silence clips) plus `google/fleurs` `uk_ua` (`750` clips). Serbian Latin and Cyrillic are folded before WER scoring, matching prior reports.

| Model | Size / Params | `sr` (700) | `hr` (914) | `bs` (924) | `cnr` (250) | `sl` (834) | `bg` (657) | `mk` (968) | `uk` (750) | Silence (50) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **TinyASR (pinned)** | **35.1 MiB INT4** | **6.48%** | 8.65% | 9.08% | **9.62%** (`bs`) | 11.08% | 9.17% | 6.17% | **6.59%** | **0% (0 w)** |
| TinyASR (`auto_lid`) | 35.1 MiB + 3.7 MiB LID | 12.31% | 12.58% | 10.94% | 12.48% | 14.98% | 10.51% | 8.97% | 6.63% | **0% (0 w)** |
| `Qwen3-ASR-1.7B-v5` (default) | 2.52 GB (`Q8_0`) | 12.90% | 13.48% | 16.19% | 17.35% | 23.20% | 17.79% | 11.76% | n/a | **0% (0 w)** |
| `Cohere 2 2.15B v2` (private) | 2.15B (research) | 8.92% | 10.43% | 11.93% | **8.32%** | 16.08% | 15.46% | 8.42% | n/a | 4% (52 w) |
| `Cohere 2 Nano v2` (private) | 455M (research) | 12.04% | 12.93% | 13.98% | 9.96% | 21.30% | 20.85% | 11.75% | n/a | **0% (0 w)** |
| `Clean Permissive Nano` | 455M (Apache-2.0) | 17.88% | 18.85% | 20.06% | 18.30% | 27.50% | 26.99% | 12.82% | n/a | **0% (0 w)** |
| `OmniASR-LLM-7B-v2` | 7B (Apache-2.0) | **4.98%** | **7.49%** | **7.30%** | 11.71% | **9.05%** | **8.52%** | **5.47%** | n/a | 100% (2,088 w) |
| `OmniASR-CTC-7B-v2` | 7B (Apache-2.0) | 7.47% | 9.62% | 8.81% | 9.86% | 11.86% | 11.94% | 7.14% | n/a | 22% (11 w) |
| `Canary-1B-v2` | 1B (CC-BY-4.0) | 15.65% | 8.53% | 11.06% | 14.31% | 12.24% | 9.32% | 56.41% | n/a | **0% (0 w)** |
| `Whisper-large-v3` | 1.55B (MIT) | 12.19% | 10.78% | 13.28% | 13.73% | 19.02% | 12.75% | 15.24% | n/a | 100% (72 w) |
| `Whisper-v3-Turbo` | 809M (MIT) | 14.49% | 12.44% | 14.85% | 13.56% | 20.52% | 13.59% | 17.62% | n/a | 92% (59 w) |

On Serbian FLEURS (`700` clips), `sr_latn` (`6.48%` WER, `0.00%` non-Latin letters) and `sr` Cyrillic (`6.46%` WER, `99.56%` Cyrillic letters) were tied to within `0.02 pp`.

### Paired 2,000-Sample Bootstrap (`TinyASR - Baseline`, negative favors TinyASR)

| Baseline | Suite | `n` | TinyASR | Baseline | Delta (95% CI) | W / T / L |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `Qwen3-ASR-1.7B-v5` | All 6 FLEURS (pinned) | 4,997 | **8.39%** | 15.72% | **`-7.33 pp [-7.81, -6.87]`** | 3,000 / 1,236 / 761 |
| `Qwen3-ASR-1.7B-v5` | `sr/hr/bs` (pinned) | 2,538 | **8.21%** | 14.33% | **`-6.12 pp [-6.68, -5.61]`** | 1,469 / 631 / 438 |
| `Qwen3-ASR-1.7B-v5` | `sr/hr/bs` (`auto_lid`) | 2,538 | **11.90%** | 14.33% | **`-2.44 pp [-3.17, -1.69]`** | 1,311 / 564 / 663 |
| `Qwen3-ASR-1.7B-v5` | `sl/bg/mk` (pinned) | 2,459 | **8.57%** | 17.09% | **`-8.52 pp [-9.35, -7.84]`** | 1,531 / 605 / 323 |
| `Qwen3-ASR-1.7B-v5` | Montenegrin (`bs` code) | 250 | **9.62%** | 17.35% | **`-7.73 pp [-8.90, -6.62]`** | 181 / 37 / 32 |
| `Cohere 2 2.15B v2` | All 6 FLEURS (pinned) | 4,997 | **8.39%** | 11.70% | **`-3.31 pp [-3.70, -2.99]`** | 2,325 / 1,689 / 983 |
| `Cohere 2 2.15B v2` | Montenegrin (`bs` code) | 250 | 9.62% | **8.32%** | `+1.30 pp [+0.51, +2.05]` | 67 / 82 / 101 |
| `OmniASR-LLM-7B-v2` | All 6 FLEURS (pinned) | 4,997 | 8.39% | **7.10%** | `+1.30 pp [+1.02, +1.57]` | 948 / 2,322 / 1,727 |
| `OmniASR-LLM-7B-v2` | Montenegrin (`bs` code) | 250 | **9.62%** | 11.71% | **`-2.09 pp [-3.08, -1.11]`** | 101 / 85 / 64 |
| `OmniASR-CTC-7B-v2` | All 6 FLEURS (pinned) | 4,997 | **8.39%** | 9.36% | **`-0.96 pp [-1.19, -0.74]`** | 1,687 / 2,121 / 1,189 |
| `Whisper-large-v3` | All 6 FLEURS (pinned) | 4,997 | **8.39%** | 13.95% | **`-5.56 pp [-5.86, -5.28]`** | 2,920 / 1,360 / 717 |

### Montenegrin Dialect Conditioning (`worldspeech_cnr_test`, `250` clips, `129` Ijekavica words)

TinyASR's per-language decoder conditioning enforces standard dialect spelling aggressively. Passing `sr_latn` rewrites `89.9%` of Montenegrin Ijekavica forms into Serbian Ekavica (`vješto` to `vešto`, `uvijek` to `uvek`, `mjere` to `mere`, `prijedlogom` to `predlogom`), while `bs` and `hr` preserve `88.4-89.1%` of Ijekavica and beat `Qwen3-ASR-1.7B-v5` and `OmniASR-LLM-7B-v2` zero-shot.

| TinyASR language tag | WER | CER | Ijekavica kept | Ekavica rewrite | Non-Latin |
| --- | ---: | ---: | ---: | ---: | ---: |
| `pinned bs` | **9.62%** | **3.96%** | 88.4% | **7.8%** | 0.00% |
| `pinned hr` | 9.88% | 3.97% | **89.1%** | **7.8%** | 0.00% |
| `pinned sr_latn` | 11.49% | 4.67% | 6.2% | 89.9% | 0.00% |
| `auto_lid` | 12.48% | 4.80% | 55.8% | 39.5% | 5.61% |

In `auto_lid`, `tinylid` routed Montenegrin clips `38.8%` to `sr_latn`, `38.8%` to `bs`, `16.4%` to `hr`, and `6.0%` to `mk` (which accounts for the `5.61%` Cyrillic output). Any LokalBot integration serving Montenegrin or Ijekavica speakers must map that preference to `bs` or `hr`, not `sr_latn`.

## 2. Expanded AMI Meetings (`400` clips: `200` close-mic IHM + `200` far-field SDM)

Frozen manifest `ami_large_manifest.json` (`31.1 min`). Note on normalization: TinyASR's end-of-turn head appends `...` / `…` to unfinished clips, which HuggingFace's `EnglishTextNormalizer` turns into standalone `.` tokens unless ellipses are stripped first (`+4.69 pp` bogus insertions on IHM before fixing). All Whisper-normalized numbers below strip `…` and `\.{2,}` identically across all models (`0.00 pp` impact on Qwen and Cohere baselines).

| Model & setting | IHM Raw | IHM Whisper (S / D / I) | IHM Empty | SDM Raw | SDM Whisper (S / D / I) | SDM Empty |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `Cohere Transcribe 2` (2.15B) | 6.12% | **5.52%** | 0 | 21.80% | **20.65%** | 3 |
| `Cohere Transcribe 2 Nano` (455M) | 7.97% | 7.52% (3.4 / 2.2 / 1.9) | 0 | 23.35% | 22.06% (10.1 / 7.3 / 4.9) | 1 |
| `Qwen3-ASR-1.7B-v4` (`Q8_0`) | 8.35% | 7.95% | 0 | 22.52% | 22.02% | 0 |
| `Qwen3-ASR-1.7B-v5` (`Q8_0`, default) | — | 8.39% (3.4 / 3.6 / 1.4) | 0 | — | 22.76% (10.5 / 7.0 / 5.3) | 0 |
| `Qwen3-ASR-0.6B-v2` (`Q8_0`) | 9.24% | 8.86% | 0 | 26.00% | 25.18% | 3 |
| **TinyASR `en-ru-uk` `Session` (`b=4`)** | 17.32% | **14.06%** (3.8 / 9.1 / 1.2) | 2 | 38.86% | **36.43%** (8.8 / 24.3 / 3.3) | 36 |
| **TinyASR `en-ru-uk` `file` (`b=4`)** | 17.58% | **14.38%** (3.6 / 9.7 / 1.1) | 6 | 39.76% | **37.39%** (8.4 / 25.8 / 3.3) | 38 |
| TinyASR `en-ru-uk` `file` (`b=1` greedy) | 17.69% | 14.60% (3.8 / 9.2 / 1.6) | 4 | 40.71% | 38.28% (10.6 / 23.4 / 4.3) | 32 |
| TinyASR `en-es-it-pt` `file` (`b=4`) | 23.70% | 20.74% (4.4 / 15.3 / 1.1) | 14 | 49.17% | 47.31% (7.5 / 37.6 / 2.2) | 65 |
| TinyASR `en-ru-uk` `auto_lid` (`b=4`) | 23.63% | 21.00% (3.8 / 16.2 / 0.9) | 22 | 45.98% | 43.82% (7.4 / 33.5 / 2.9) | 58 |

Paired bootstrap (`TinyASR en-ru-uk file b=4` vs baselines, Whisper norm):
- vs `Qwen3-1.7B-v5`: IHM `+5.99 pp [+4.59, +7.53]` (`8W/106T/86L`), SDM `+14.63 pp [+11.72, +17.58]` (`23W/47T/130L`).
- vs `Qwen3-0.6B-v2`: IHM `+5.52 pp [+3.94, +7.22]`, SDM `+12.22 pp [+9.45, +15.25]`.
- vs `Cohere 2 Nano`: IHM `+6.87 pp [+5.33, +8.58]`, SDM `+15.34 pp [+12.44, +18.31]`.

Diagnostic breakdown of the AMI gap:
- **Deletions explain nearly all the deficit.** On close-mic IHM, TinyASR's substitution rate (`3.6%`) nearly matches `Qwen3-1.7B-v5` (`3.4%`) and `Cohere 2 Nano` (`3.4%`), and its insertion rate (`1.1%`) is lower. On far-field SDM, its substitution rate (`8.4%`) is actually lower than both `v5` (`10.5%`) and `Nano` (`10.1%`). The gap comes from deletions (`9.7%` vs `3.6%` IHM; `25.8%` vs `7.0%` SDM), driven by TinyASR's internal Silero VAD dropping `38/200` (`19%`) quiet far-field turns completely (`non-empty SDM WER` drops to `29.04%`) and clipping quiet turn openings, plus aggressive filler/stutter omission from YouTube-caption (`YODAS v3`) training.
- **English pack quality varies sharply.** `en-es-it-pt` (`30.7 MiB`, 4 languages) is `+6.36 pp` worse on IHM (`14` empty) and `+9.92 pp` worse on SDM (`65/200` = `32.5%` empty!) than `en-ru-uk` (`31.9 MiB`, 3 languages). Any English integration must pin `en-ru-uk`, never `en-es-it-pt`.

### 2.1 Silero VAD Threshold Ablation (Part 3)

To check whether relaxing or bypassing `tinyasr`'s internal Silero VAD (`start=0.50`, `end=0.35`) recovers the dropped far-field AMI SDM clips without causing silence hallucinations, we swept five VAD settings on `en-ru-uk` and compared default vs full bypass on `en-es-it-pt` across `AMI-400` and all `74` silence clips (`50` silence stress + `24` dictation silence).

| Pack & VAD config (`start/end`) | AMI IHM Whisper | IHM Empty | AMI SDM Whisper | SDM Empty | Silence (`74` clips) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `en-ru-uk` default (`0.50/0.35`) | **14.38%** | 6 | 37.39% | 38 | **0/74 (0 w)** |
| `en-ru-uk` soft (`0.25/0.15`) | 14.46% | 6 | 36.72% | 37 | **0/74 (0 w)** |
| `en-ru-uk` ultrasoft (`0.10/0.06`) | 14.49% | 6 | 36.24% | 38 | **0/74 (0 w)** |
| `en-ru-uk` tiny (`0.03/0.01`) | 14.46% | 6 | 36.06% | 39 | **0/74 (0 w)** |
| `en-ru-uk` bypass (`0.00/0.00`) | 14.46% | 6 | **35.98%** | 39 | **0/74 (0 w)** |
| `en-es-it-pt` default (`0.50/0.35`) | 20.74% | 14 | 47.31% | 65 | **0/74 (0 w)** |
| `en-es-it-pt` bypass (`0.00/0.00`) | 21.03% | 15 | 45.75% | 65 | **0/74 (0 w)** |

Even with Silero VAD completely bypassed (`0.00/0.00`), `en-ru-uk` still returned `39/200` empty SDM clips (`-1.41 pp` SDM delta and `+0.08 pp` worse IHM) and `en-es-it-pt` still returned `65/200` empty SDM clips (`-1.56 pp` SDM, `+0.29 pp` worse IHM). The far-field deletion gap comes from the RNN-T acoustic model emitting blank tokens on low-SNR speech, not Silero VAD gating. LokalBot therefore links upstream `dkaraush/tinyasr` unmodified without carrying a VAD fork.

## 3. Long-Form Dictation (`32` clips, `30-120 s`, `43.1 min`)

Frozen LibriSpeech `test-clean` + `test-other` manifest (`long-dictation-v1.json`, `6,356` reference words), Whisper English normalizer + `english-spelling.json`.

| Model & setting | All (32) | `test-clean` | `test-other` | 30 s | 60 s | 90 s | 120 s | Delta vs TinyASR `b=4` (95% CI) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `Cohere 2.0` (`en` verbatim) | **1.86%** | **1.35%** | **2.38%** | 1.99% | 2.00% | 2.22% | 1.57% | `+5.68 pp [+4.03, +7.57]` |
| `Cohere 2.0 Nano` (`en` verbatim) | 2.58% | 1.63% | 3.57% | 1.99% | 3.09% | 3.40% | 2.08% | `+4.96 pp [+3.54, +6.62]` |
| `Qwen3-ASR-1.7B-v3` (`en`) | 3.15% | 1.63% | 4.73% | 3.41% | 4.46% | 3.46% | 2.42% | `+4.39 pp [+3.01, +5.95]` |
| `Parakeet Ultra 0.6B` | 3.59% | 2.40% | 4.83% | 2.56% | 3.18% | 4.57% | 3.44% | `+3.95 pp [+2.47, +5.66]` |
| `Parakeet TDT 0.6B v3` | 3.95% | 2.92% | 5.02% | 2.70% | 3.18% | 6.24% | 3.27% | `+3.59 pp [+1.80, +5.50]` |
| **TinyASR `en-ru-uk` `file` (`b=4`)** | **7.54%** | **3.72%** | **11.52%** | 8.39% | 8.83% | 8.34% | 6.41% | baseline (`auto_lid` identical) |
| TinyASR `en-ru-uk` `file` (`b=1`) | 8.17% | 3.79% | 12.75% | 8.39% | 9.28% | 8.89% | 7.29% | `+0.63 pp` vs `b=4` |
| TinyASR `en-ru-uk` `Session` (`b=4`) | 8.24% | 4.09% | 12.58% | 8.25% | 10.28% | 9.64% | 6.71% | `+0.70 pp` vs `b=4` |
| TinyASR `en-es-it-pt` `file` (`b=4`) | 9.20% | 5.14% | 13.45% | 10.81% | 9.83% | 10.75% | 7.73% | `+1.66 pp` vs `en-ru-uk` |

TinyASR's chunked sliding-window pass holds steady across 120 s recordings with zero drift (`8.39%` at 30 s to `6.41%` at 120 s) and `32/32` (`100%`) `tinylid` English detection on `>=30 s` clips, but its `test-other` error rate (`11.52%`) is more than double `Parakeet v3` (`5.02%`) and `Qwen3-1.7B-v3` (`4.73%`).

## 4. Blind Holdout Suite (`466` clips): Guard EU/RU, Code-Switching, Silence & Vocab Bias

### Guard Languages (`en/de/fr/es/ru`) & OOD Croatian

| Subset (`n`) | TinyASR (pinned) | TinyASR (`auto_lid`) | `Qwen3-1.7B-v4` | `Qwen3-0.6B-v2` | `Cohere 2 Nano` |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Guard EU4 (`en/de/fr/es`, 160)** | 7.29% | 7.82% | **3.78%** | 5.64% | 4.17% |
| Guard `en` (40) | 6.74% (`en-es-it-pt`: 8.49%) | 6.74% | **3.26%** | 4.30% | 4.07% |
| Guard `de` (40) | 7.91% | 10.17% | **3.39%** | 5.99% | 3.62% |
| Guard `fr` (40) | 9.90% | 9.90% | **5.98%** | 8.14% | 6.08% |
| Guard `es` (40) | 4.52% | 4.52% | **2.31%** | 3.92% | 2.81% |
| Guard `ru` (40) | 7.75% | 10.29% | **6.10%** | 10.42% | 110.93% |
| **South Slavic (`sr/hr/bs`, 120)** | **7.05%** | **10.04%** | 18.29% | 28.83% | 98.71% |
| **OOD `VoxPopuli hr` (25)** | **9.23%** | **11.00%** | 19.55% (`v5`: 13.36%) | 25.34% | 96.07% |
| Code-Switch `en_de` (5) | 46.89% (`de`) / 56.46% (`en`) | 46.89% | **3.83%** | 4.31% | 33.49% |
| Code-Switch `sr_en` (12) | 48.35% (`en`) / 65.23% (`sr`) | 61.11% | **12.35%** | 27.57% | 52.47% |

On bilingual clips (`en_de` 5/5 in `de` mode; several `sr_en` clips in `sr`/`bs` mode), TinyASR drops the foreign sentence completely; when forced to decode Serbian speech in `en` mode (`holdout-switch-sr-en-08`), it emits English phonetic gibberish.

### Context Biasing (`set_context` / `set_context_phrases`) & Dictation Silence

| Pillar (`n`) | TinyASR (`none`) | TinyASR (`set_context`) | TinyASR (`set_context_phrases`) | `Qwen3-1.7B-v4` | `Qwen3-1.7B-v5` |
| --- | ---: | ---: | ---: | ---: | ---: |
| Vocab Bias EN (8, pinned) | 8.25% (19/24, 79.2%) | 6.19% (22/24, 91.7%) | **5.67% (23/24, 95.8%)** | 2.58% (24/24) | **2.06%** (23/24) |
| Vocab Bias SR (7, pinned) | 2.83% (19/21, 90.5%) | **1.89% (20/21, 95.2%)** | **1.89% (20/21, 95.2%)** | 7.55% (21/21) | **1.89%** (21/21) |
| Vocab Bias SR (7, `auto_lid`) | 13.21% (17/21) | 13.21% (17/21) | 13.21% (17/21) | — | — |
| Distractor EN (7, pinned) | 8.11% (0 injects) | 8.11% (0 injects) | 8.11% (0 injects) | **6.08%** (0) | 7.43% (0) |
| Distractor SR (8, pinned) | **9.70%** (0 injects) | **9.70%** (0 injects) | **9.70%** (0 injects) | 14.93% (0) | 14.93% (0) |
| Dictation Silence (24, `auto` / `pinned_en`) | **24/24 empty (0 w)** | **16/16 empty (0 w)** | **16/16 empty (0 w)** | 24/24 (0 w) | 24/24 (0 w) |

Hotword biasing (`set_context_phrases`) works cleanly in both English (`-2.58 pp`, `+4` target hits) and Serbian (`-0.94 pp`, `+1` target hit) with zero distractor injections and zero prompt echoes across all 16 prompted silence clips.

## 5. `tinylid` Language Identification Audit

Candidate list tested: `en,ru,uk,es,it,pt,fr,de,bg,sr_latn,hr,bs,sl,mk` (`14` languages across 4 packs; median latency `7.3 ms` per clip on 4 threads).

| Suite (`n`) | Top-1 Exact Match | Main Confusions |
| --- | ---: | --- |
| Long Dictation `en` (`>=30 s`, 32) | **100.0%** (32/32) | none |
| FLEURS `uk` (750) | **99.9%** (749/750) | `ru`: 1 |
| Silence Stress (50) + Dictation Silence (24) | **100.0%** (74/74 `nospeech`) | none |
| FLEURS `bg` (657) | **97.4%** (640/657) | `hr`: 5, `ru`: 4, `sr_latn`: 3 |
| FLEURS `mk` (968) | **95.9%** (928/968) | `sl`: 17, `hr`: 11 |
| FLEURS `sl` (834) | **92.3%** (770/834) | `hr`: 43, `mk`: 8 |
| AMI IHM `en` (`2-12 s`, 200) | **85.0%** (170/200) | `de`: 17, `bs`: 4, `fr`: 3, `uk`: 3, `sl`: 2 |
| FLEURS `hr` (914) | **76.0%** (695/914) | `bs`: 108, `mk`: 48, `sr_latn`: 32, `uk`: 11 |
| AMI SDM `en` (far-field `2-12 s`, 200) | **73.0%** (146/200) | `de`: 23, `nospeech`: 11, `uk`: 7, `sl`: 6 |
| FLEURS `bs` (924) | **69.7%** (644/924) | `sr_latn`: 134, `hr`: 115, `sl`: 18 |
| FLEURS `sr` (700) | **59.3%** (415/700) | `bs`: 171, `hr`: 47, `sl`: 39, `uk`: 19 |

Implication for LokalBot: running `tinylid` per short dictation utterance (`2-12 s`) across a wide candidate list is unsafe (`15%` wrong language on close-mic English, `41%` dialect/language drift on Serbian). On whole recorded meetings, running `tinylid` once over the first 30 s of VAD-filtered track speech (or restricting candidates to the user's configured languages, plus collapsing `sr`/`hr`/`bs` according to user script/dialect preference) avoids most of this degradation.

## 6. Word Timestamps, CPU Speed & Memory Footprint

### Native Word Timestamps

Across all `400` AMI clips (`4,400` words, `356/356` non-empty clips aligned) and all `32` Long-Dictation clips (`6,261` words in `file` mode, `6,260` in `Session` mode), TinyASR emitted **`0` monotonicity violations, `0` negative-duration words, and `0` out-of-bounds timestamps**. Word timestamps are emitted natively without a separate forced aligner (removing the `1.1 GB` CoreML aligner dependency for supported languages).

### Uncontended CPU Performance (AMD Ryzen 7 9700X, AVX-512 VNNI, single pack `en-ru-uk`)

Cold load times: `tinylid.bin` + `silero_vad.onnx` `15.0 ms` (`+14.5 MB` RSS); one `.tzf` pack `85-89 ms` (`+49.7 MB` RSS; `66.7 MiB` total idle RSS for 1 pack + LID + VAD); all four packs loaded simultaneously `365 ms` (`208 MiB` idle RSS).

| Workload | Mode | Threads | Wall Time | Throughput (`RTFx`) | End RSS / Peak HWM |
| --- | --- | ---: | ---: | ---: | ---: |
| Long Dictation (`32` clips, `43.1 min`) | `file` (`beam=4`) | 1 | 44.19 s | 58.5x | 88 / 124 MiB |
| Long Dictation (`32` clips, `43.1 min`) | `file` (`beam=4`) | 2 | 27.86 s | 92.8x | 130 / 135 MiB |
| Long Dictation (`32` clips, `43.1 min`) | `file` (`beam=4`) | 4 | **20.24 s** | **127.7x** | 149 / 160 MiB |
| Long Dictation (`32` clips, `43.1 min`) | `file` (`beam=4`) | 8 | 18.75 s | 137.8x | 167 / 176 MiB |
| Long Dictation (`32` clips, `43.1 min`) | `file` (`beam=1`) | 4 | 16.06 s | 160.9x | 104 / 141 MiB |
| AMI-400 (`400` clips, `31.1 min`) | `file` (`beam=4`) | 1 | 30.55 s | 61.0x | 90 / 97 MiB |
| AMI-400 (`400` clips, `31.1 min`) | `file` (`beam=4`) | 4 | **15.14 s** | **123.1x** | 99 / 112 MiB |
| AMI-400 (`400` clips, `31.1 min`) | `Session` (`beam=4`) | 4 | 125.33 s | 14.9x | 106 / 117 MiB |

Four threads is the clear scaling knee (`2.18x` over 1T; 8T adds only `7.9%` more throughput). Even live streaming `Session` mode (re-decoding open sentences every `0.32 s`) runs at `14.9x` realtime on CPU in `117 MiB` peak RAM.

## 7. Integration & Platform Notes for LokalBot

- **Desktop Linux & Windows (`LinuxWindows/`):** Cleanest integration surface. `tinyasr` is a zero-dependency Rust crate (`edition = "2024"`, `GPL-3.0-or-later`), matching the workspace license and language. Compiles in `~15 s` with runtime AVX-512 / AVX2 / NEON dispatch and fixes the biggest pain point on CPU-only Windows/Linux machines (where Qwen3-ASR 1.7B on CPU is heavy and slow) plus adds native Ukrainian and top-tier 6-language South Slavic transcription in `32-35 MiB` per pack.
- **Desktop macOS (`LokalBot/`):** Integrates via `cargo build --release --features c-api` (`libtinyasr.a` + `include/tinyasr.h` / `include/tinylid.h`, same pattern as `Vendor/lokalbot-sync`), license-compatible (`GPL-3.0`), and usable as an opt-in specialist / ultra-lightweight engine alongside `Qwen3-ASR`, `Cohere 2 Nano`, and `Parakeet`.
- **Companion Apps (iOS / iPadOS & Android):** Technically tiny enough for phones (`35 MiB` download, `~46-120 MiB` RAM, built-in streaming + EOU), and Telegram ships it in Telegram Android under GPL-3.0. However, LokalBot's iOS Companion ships on the Apple App Store (`id6836773709`), where distributing third-party `GPL-3.0` binaries conflicts with GPLv3 Section 7 unless the upstream author (`dkaraush` / Telegram) grants an explicit App Store exception or permissive license.
- **Pack & UX considerations:** Because TinyASR ships 38 regional packs (`~30-38 MiB` each) rather than one multilingual checkpoint, LokalBot would need per-pack on-demand downloads (pinned by HF commit SHA + `.tzf.gz` SHA-256), explicit pack priority (`en-ru-uk` over `en-es-it-pt` for English), a Montenegrin / Ijekavica mapping to `bs`/`hr` instead of `sr_latn`, and clear UX labeling that TinyASR runs in single-language mode (no mid-meeting code-switching) and trades English far-field meeting recall for tiny size and CPU speed.

## Reproduction & Artifacts

- Pinned revisions, SHA-256 digests, and dataset specs: [eval_spec.json](eval_spec.json)
- Rust evaluation harness: [harness/Cargo.toml](harness/Cargo.toml), [harness/src/main.rs](harness/src/main.rs)
- South Slavic + Ukrainian runner: [run_south_slavic_uk.py](run_south_slavic_uk.py)
- Paired bootstrap scorer: [score_eval.py](score_eval.py)
- Full aggregate metrics and paired CIs: [results/summary.json](results/summary.json)
- Comparison visual: [chart.html](chart.html)
- Raw per-clip JSONL outputs remain gitignored under `Local/tinyasr-eval-2026-12-27/`.
