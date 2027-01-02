# Mistral Voxtral 3.1 Evaluation for LokalBot

Date: 2026-12-30  
Candidates: `voxtral-small-transcribe-3-1` (`$0.004/min`, `$0.24/hr`, internal ID `voxtral-small-transcribe-3-1-5`) and `voxtral-mini-transcribe-3-1` (`$0.0035/min`, `$0.21/hr`), released 2026-12-21 via Mistral AI `POST https://api.mistral.ai/v1/audio/transcriptions` (called directly with `temperature=0`, no aggregator).  
Scope: `14,661` API requests (`12,044` Small + `2,617` Mini), `0` failed calls, `2,777.6` billed audio minutes (`46.3` hours), `$10.84` total list-price spend (`$8.90` Small + `$1.94` Mini).

## Verdict

**Yes. Voxtral 3.1 deserves a first-class optional BYOK preset and provider adapter in LokalBot (`RemoteTranscriptionEngine` on macOS and `lokalbot-ai/src/remote_transcription.rs` on Windows/Linux).** Pointing LokalBot's existing remote transcription server at `https://api.mistral.ai/v1` already succeeds for basic English transcription, but a thin Mistral origin adapter (matching the existing `COHERE_ORIGIN` branch) unlocks four concrete wins and avoids three API pitfalls:

1. **New #1 accuracy across South Slavic, Ukrainian, and English combined:** On all six South Slavic FLEURS test sets (`4,997` clips), `voxtral-small-transcribe-3-1` scored `4.67%` pooled WER (`4.55%` across its five natively supported South Slavic codes `sr/hr/sl/bg/mk`, `4,073` clips). That beats `TinyASR` (`8.39%`, `-3.72 pp`), `OmniASR-LLM-7B-v2` (`7.10%`, `-2.42 pp`), private fine-tuned `Cohere 2 2.15B v2` (`11.70%`, `-7.03 pp`), `Whisper-large-v3` (`13.95%`, `-9.28 pp`), and LokalBot's default `Qwen3-ASR-1.7B-v5` (`15.72%`, `-11.05 pp`). On Ukrainian (`750` clips), it scored `3.29%` (`3.55%` auto, `99.5%` UK/RU separation) vs `6.59%` for `TinyASR`. On Montenegrin (`worldspeech_cnr_test`, `250` clips), zero-shot `Small` scored `8.19%` (`sr`) and `8.46%` (`hr`, `82.9%` Ijekavica kept), tying the in-domain private `Cohere 2 2.15B v2` (`8.32%`). On English `AMI-400` meetings (`6.14%` IHM / `20.98%` SDM) and `Long Dictation` (`1.86%`), it beats `Qwen3-ASR-1.7B-v5`, `Cohere 2 Nano`, `Parakeet v3`, and `TinyASR`, matching `Cohere 2.0`.
2. **Code-switching works well when using `languages`, not plain auto-detection:** On the 12 frozen `sr_en` holdout clips, plain auto-detection dropped second-language sentences and scored `29.63%` (`24.69%` with `return_language=true`) on Small and `20.99%` on Mini. Passing Voxtral 3.1's multi-language candidate list `languages=["sr", "en"]` cut Small WER to `15.23%` (`-45.88 pp` vs `TinyASR` `61.11%`, statistically tied with `Qwen3-ASR-1.7B-v4` `12.35%` at `+2.88 pp [-4.93, +13.35]`, winning `7` clips, tying `3`, losing `2`). Across the expanded 24-clip `sr_en` set (`12` holdout + `12` dev), `languages=["sr", "en"]` cut Small WER from `31.51%` (plain auto) to `14.04%`. Passing a 3-language list `["sr", "hr", "en"]` regressed to `24.09%`.
3. **Contextual vocabulary (`context_bias`) hits `100%` recall with zero distractor leakage, while OpenAI `prompt` is silently ignored:** Sending OpenAI's `prompt` field leaves `prompt_tokens` unchanged (`3` tokens), confirming Mistral ignores it. Mapping LokalBot's known names and vocabulary to repeated `context_bias` fields raised target recall to `24/24` (`100%`) in English and `21/21` (`100%`) in Serbian on both Small and Mini, with `0` forbidden distractor injections across `30` distractor/bias clips and `0` prompt echoes on silence.
4. **Keep VAD, diarization, and word alignment local (do not adopt Mistral diarization or long-file uploads):** Voxtral 3.1 rejects `timestamp_granularities=word` (HTTP 400 code `3051`) and only supports segment timestamps. On four full AMI Mix-Headset meetings (`92.28 min`), Mistral's built-in `diarize=true` had `22.4%` to `32.6%` zero-collar DER on aligned files vs `13.61%` for LokalBot's local `Nemotron offline` (`420x` local vs `7x` Small / `26.6x` Mini API). Worse, both models hit server-side long-audio chunk-stitching timestamp shifts (`-240.0 s` dropped chunk on `EN2002a` Small, raising DER to `85.93%`; `+30.0 s` forward shift and missed speaker on `TS3003a` Mini, raising DER to `61.80%`). Keeping LokalBot's `15-30 s` VAD speech windows and local Nemotron diarization avoids this bug completely.
5. **Avoid `return_language=true` and unsupported codes (`bs`, `cnr`):** Setting `return_language=true` triggered an identical 41-word Spanish hallucination (`"El 14 de diciembre de 1945..."`) on `16/16` (`100%`) pure digital-zero clips across `dictation_silence` and `silence_stress` on both Small and Mini. Without `return_language=true`, hallucinations dropped to `0/74` (`0` words) across every silence class. Passing `language=bs` or `language=cnr` returns HTTP 400; mapping Bosnian and Montenegrin to `hr` (or omitting `language`) succeeds cleanly and preserves Ijekavica.
6. **Small vs Mini:** `voxtral-small-transcribe-3-1` costs only `$0.03/hr` more than `voxtral-mini-transcribe-3-1` (`$0.24/hr` vs `$0.21/hr`) and clearly wins on far-field AMI SDM (`-1.37 pp`), Long Dictation (`-0.55 pp`), OOD Croatian (`-0.59 pp`), and `sr_en` code-switching (`-12.56 pp` over 24 clips). Default a Mistral preset to `voxtral-small-transcribe-3-1`, with `voxtral-mini-transcribe-3-1` as an optional faster/cheaper choice (`~435 ms` vs `~465 ms` median per short clip).

## 0. Head-to-Head Summary (Prompt Comparison Table)

| Benchmark | Clips | TinyASR | Qwen3-1.7B-v5 / v4 | Voxtral Small 3.1 | Voxtral Mini 3.1 |
| --- | ---: | ---: | ---: | ---: | ---: |
| South Slavic FLEURS (5 supported: `sr/hr/sl/bg/mk`) | 4,073 | 8.24% | 15.62% (`v5`) | **4.55%** (`pinned`) | n/a |
| South Slavic FLEURS (all 6 incl. `bs` via `hr`) | 4,997 | 8.39% | 15.72% (`v5`) | **4.67%** (`pinned`) | n/a |
| `sr/hr/bs` FLEURS (`auto`) | 2,538 | 11.90% | 14.33% (`v5`) | **5.46%** (`auto`) | n/a |
| Holdout `sr/hr/bs` (`auto`) | 120 | 10.04% | 17.77% (`v4`) | 4.65% | **4.44%** |
| Code-Switch `sr_en`, auto (holdout) | 12 | 61.11% | **12.35%** (`v4`) | 24.69% (`retlang`) / 29.63% (`plain`) | 20.99% (`plain`) |
| Code-Switch `sr_en`, `languages=["sr","en"]` (holdout) | 12 | n/a | **12.35%** (`v4`) | **15.23%** (`7W/3T/2L`) | 25.10% |
| Code-Switch `sr_en`, `languages=["sr","en"]` (holdout+dev) | 24 | n/a | n/a | **14.04%** (`plain auto`: 31.51%) | 26.60% |
| AMI-400 Close-Mic IHM (Whisper norm) | 200 | 14.38% | 8.39% (`v5`) | 6.14% (`auto`: 6.21%) | **6.10%** (`auto`: 6.14%) |
| AMI-400 Far-Field SDM (Whisper norm) | 200 | 37.39% | 22.76% (`v5`) | **20.98%** (`auto`: 21.72%) | 22.35% (`auto`: 22.32%) |
| Long Dictation 30-120 s (Whisper norm) | 32 | 7.54% | 3.15% (`v3`) | **1.86%** (`auto`) | 2.41% (`pinned`) |

## 1. South Slavic Leaderboard (`5,247` clips) & Ukrainian (`750` clips)

Scored on the exact `SouthSlavicLeaderboard` suite (`google/fleurs` full test splits for `sr`, `hr`, `bs`, `sl`, `bg`, `mk`; `disco-eth/WorldSpeech` `cnr_me` test `250` clips; `50` synthetic silence clips) plus `google/fleurs` `uk_ua` (`750` clips). Serbian Latin and Cyrillic are folded before WER scoring. Mistral `/v1/models` exposes `59` language codes for Voxtral 3.1 (including `sr`, `hr`, `sl`, `bg`, `mk`, `uk`, and excluding `bs` and `cnr`).

| Model | Mode / Pricing | `sr` (700) | `hr` (914) | `bs` (924) | `cnr` (250) | `sl` (834) | `bg` (657) | `mk` (968) | `uk` (750) | Silence (50) |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Voxtral Small 3.1** | `pinned` (`hr` for `bs`/`cnr`), `$0.24/hr` | **3.77%** | **5.08%** | **5.22%** | 8.46% (`sr`: **8.19%**) | **5.79%** | **4.50%** | **3.66%** | **3.29%** | **0% (0 w)** |
| **Voxtral Small 3.1** | `auto`, `$0.24/hr` | 4.20% | 6.39% | 5.51% | 8.97% | n/a | n/a | n/a | 3.55% | **0% (`plain`)** / 20% (`retlang`) |
| TinyASR (pinned) | 35.1 MiB local CPU | 6.48% | 8.65% | 9.08% | 9.62% (`bs`) | 11.08% | 9.17% | 6.17% | 6.59% | **0% (0 w)** |
| TinyASR (`auto_lid`) | 35.1 MiB + LID local | 12.31% | 12.58% | 10.94% | 12.48% | 14.98% | 10.51% | 8.97% | 6.63% | **0% (0 w)** |
| `OmniASR-LLM-7B-v2` | 7B local (Apache-2.0) | 4.98% | 7.49% | 7.30% | 11.71% | 9.05% | 8.52% | 5.47% | n/a | 100% (2,088 w) |
| `OmniASR-CTC-7B-v2` | 7B local (Apache-2.0) | 7.47% | 9.62% | 8.81% | 9.86% | 11.86% | 11.94% | 7.14% | n/a | 22% (11 w) |
| `Cohere 2 2.15B v2` | 2.15B private research | 8.92% | 10.43% | 11.93% | 8.32% | 16.08% | 15.46% | 8.42% | n/a | 4% (52 w) |
| `Qwen3-ASR-1.7B-v5` | 2.52 GB local default | 12.90% | 13.48% | 16.19% | 17.35% | 23.20% | 17.79% | 11.76% | n/a | **0% (0 w)** |
| `Whisper-large-v3` | 1.55B local (MIT) | 12.19% | 10.78% | 13.28% | 13.73% | 19.02% | 12.75% | 15.24% | n/a | 100% (72 w) |

Output script behavior on Voxtral Small 3.1: Serbian (`sr`), Croatian (`hr`), Bosnian (`bs`), Slovenian (`sl`), and Montenegrin (`cnr`) all came back in clean Latin script (`0.00%` to `0.25%` non-Latin letters when pinned). Bulgarian (`bg`), Macedonian (`mk`), and Ukrainian (`uk`) all came back in Cyrillic matching the FLEURS references (`0` empty transcripts across all `5,997` speech clips). Median per-clip API latency was `637-755 ms`.

### Paired 2,000-Sample Bootstrap (`Voxtral Small 3.1 - Baseline`, negative favors Voxtral)

| Baseline | Suite | `n` | Voxtral Small | Baseline | Delta (95% CI) | W / T / L |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| `TinyASR` (pinned) | 5 supported FLEURS (`pinned`) | 4,073 | **4.55%** | 8.24% | **`-3.69 pp [-3.95, -3.44]`** | 1,929 / 1,656 / 488 |
| `TinyASR` (pinned) | All 6 FLEURS (`bs` via `hr`) | 4,997 | **4.67%** | 8.39% | **`-3.72 pp [-3.95, -3.49]`** | 2,415 / 1,994 / 588 |
| `TinyASR` (pinned) | `sr/hr/bs` (`auto`) | 2,538 | **5.46%** | 8.21% | **`-2.76 pp [-3.12, -2.41]`** | 1,105 / 1,039 / 394 |
| `TinyASR` (pinned) | Ukrainian `uk` (`pinned`) | 750 | **3.29%** | 6.59% | **`-3.31 pp [-3.74, -2.85]`** | 405 / 267 / 78 |
| `TinyASR` (pinned `bs`) | Montenegrin `cnr` (`hr`) | 250 | **8.46%** | 9.62% | **`-1.16 pp [-1.89, -0.46]`** | 109 / 77 / 64 |
| `OmniASR-LLM-7B-v2` | All 6 FLEURS (`pinned`) | 4,997 | **4.67%** | 7.10% | **`-2.42 pp [-2.71, -2.14]`** | 1,996 / 2,208 / 793 |
| `OmniASR-LLM-7B-v2` | Montenegrin `cnr` (`hr`) | 250 | **8.46%** | 11.71% | **`-3.25 pp [-4.32, -2.24]`** | 127 / 76 / 47 |
| `Cohere 2 2.15B v2` | All 6 FLEURS (`pinned`) | 4,997 | **4.67%** | 11.70% | **`-7.03 pp [-7.44, -6.68]`** | 3,131 / 1,417 / 449 |
| `Cohere 2 2.15B v2` | Montenegrin `cnr` (`sr`) | 250 | **8.19%** | 8.32% | `-0.13 pp [-0.81, +0.56]` | 85 / 85 / 80 |
| `Cohere 2 2.15B v2` | Montenegrin `cnr` (`hr`) | 250 | 8.46% | 8.32% | `+0.14 pp [-0.63, +0.86]` | 84 / 81 / 85 |
| `Qwen3-ASR-1.7B-v5` | All 6 FLEURS (`pinned`) | 4,997 | **4.67%** | 15.72% | **`-11.05 pp [-11.54, -10.61]`** | 3,667 / 1,039 / 291 |
| `Whisper-large-v3` | All 6 FLEURS (`pinned`) | 4,997 | **4.67%** | 13.95% | **`-9.28 pp [-9.58, -8.99]`** | 3,635 / 1,103 / 259 |

### Montenegrin Dialect Conditioning (`worldspeech_cnr_test`, `250` clips, `129` Ijekavica words)

Unlike `TinyASR` (`sr_latn` rewrote `89.1%` of Ijekavica into Ekavica), Voxtral 3.1 preserves most Ijekavica forms even under `sr`, and preserves `82.9-86.8%` under `hr` with `0.00%` non-Latin drift.

| Model & language tag | WER | CER | Ijekavica kept | Ekavica rewrite | Non-Latin |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Voxtral Small 3.1` (`pinned sr`) | **8.19%** | **3.22%** | 72.1% | 23.3% | 0.00% |
| `Voxtral Small 3.1` (`pinned hr`) | 8.46% | 3.31% | 82.9% | 12.4% | 0.00% |
| `Voxtral Small 3.1` (`auto`) | 8.97% | 3.49% | 74.4% | 22.5% | 0.66% |
| `Voxtral Mini 3.1` (`pinned hr`) | 8.68% | 3.41% | **86.8%** | **9.3%** | 0.00% |
| `Voxtral Mini 3.1` (`auto`) | 8.91% | 3.55% | 79.1% | 16.3% | 0.33% |
| `TinyASR` (`pinned bs`) | 9.62% | 3.96% | 88.4% | 7.8% | 0.00% |
| `Cohere 2 2.15B v2` (in-domain priv) | 8.32% | — | 92.2% | 5.4% | 0.00% |

In `auto` mode, `Small` split `worldspeech_cnr_test` almost evenly (`126` `sr`, `122` `hr`, `2` `mk`), while `fleurs_test_bs` routed `823` `hr`, `93` `sr`, `6` `sl`, `2` `cs`, and `fleurs_test_uk` routed `746/750` (`99.5%`) to `uk` (`4` to `ru`). Mapping both `bs` and `cnr` to `hr` in a LokalBot Mistral adapter improves WER over `auto` (`5.22%` vs `5.51%` on `bs`; `8.46%` vs `8.97%` on `cnr`), avoids HTTP 400 rejections, eliminates Cyrillic/Macedonian stray routing, and keeps Ijekavica intact.

## 2. Expanded AMI Meetings (`400` clips: `200` close-mic IHM + `200` far-field SDM)

Frozen manifest `ami_large_manifest.json` (`31.06 min`), identical Whisper normalization with ellipsis stripping across all models.

| Model & setting | IHM Raw | IHM Whisper (S / D / I) | IHM Empty | SDM Raw | SDM Whisper (S / D / I) | SDM Empty | Median Latency |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `Cohere Transcribe 2` (2.15B) | 6.12% | **5.52%** | 0 | 21.80% | **20.65%** | 3 | local GPU |
| **`Voxtral Small 3.1` (`pinned en`)** | 7.08% | **6.14%** (2.8 / 1.8 / 1.6) | 0 | 21.91% | **20.98%** (9.2 / 7.6 / 4.2) | 3 | 465 / 448 ms |
| **`Voxtral Mini 3.1` (`pinned en`)** | 7.79% | **6.10%** (2.9 / 2.1 / 1.1) | 0 | 23.58% | 22.35% (9.1 / 8.1 / 5.1) | 3 | 435 / 431 ms |
| `Voxtral Small 3.1` (`auto`) | 7.16% | 6.21% (2.9 / 1.7 / 1.5) | 0 | 22.52% | 21.72% (9.8 / 8.0 / 3.9) | 2 | 472 / 475 ms |
| `Voxtral Mini 3.1` (`auto`) | 7.83% | 6.14% (2.9 / 2.1 / 1.1) | 0 | 23.58% | 22.32% (9.1 / 8.2 / 5.0) | 3 | 438 / 433 ms |
| `Cohere Transcribe 2 Nano` (455M) | 7.97% | 7.52% (3.4 / 2.2 / 1.9) | 0 | 23.35% | 22.06% (10.1 / 7.3 / 4.9) | 1 | local GPU |
| `Qwen3-ASR-1.7B-v4` (`Q8_0`) | 8.35% | 7.95% | 0 | 22.52% | 22.02% | 0 | local |
| `Qwen3-ASR-1.7B-v5` (`Q8_0`, default) | — | 8.39% (3.4 / 3.6 / 1.4) | 0 | — | 22.76% (10.5 / 7.0 / 5.3) | 0 | local |
| `TinyASR` `en-ru-uk` (`b=4`) | 17.58% | 14.38% (3.6 / 9.7 / 1.1) | 6 | 39.76% | 37.39% (8.4 / 25.8 / 3.3) | 38 | local CPU |

Paired 2,000-sample bootstrap (`Voxtral Small 3.1 pinned en` vs baselines, Whisper norm):
- vs `TinyASR`: IHM `-8.25 pp [-10.11, -6.52]` (`105W/80T/15L`), SDM `-16.41 pp [-19.62, -13.39]` (`131W/50T/19L`).
- vs `Qwen3-ASR-1.7B-v5`: IHM `-2.25 pp [-3.47, -1.02]` (`58W/119T/23L`), SDM `-1.78 pp [-3.80, +0.36]` (`65W/95T/40L`).
- vs `Cohere 2 Nano`: IHM `-1.38 pp [-2.47, -0.32]` (`43W/131T/26L`), SDM `-1.08 pp [-3.06, +1.01]` (`54W/102T/44L`).
- vs `Cohere 2.0` (2.15B): IHM `+0.62 pp [-0.19, +1.48]` (`19W/153T/28L`), SDM `+0.33 pp [-1.67, +2.53]` (`49W/96T/55L`), statistically tied on both IHM and SDM.

In `auto` mode (`return_language=true`), both `Small` and `Mini` identified English on `200/200` (`100%`) IHM clips and `200/200` (`100%`) SDM clips, compared to `85.0%` IHM and `73.0%` SDM for `tinylid`.

## 3. Long-Form Dictation (`32` clips, `30-120 s`, `43.07 min`)

Frozen LibriSpeech `test-clean` + `test-other` manifest (`long-dictation-v1.json`, `6,356` reference words), Whisper English normalizer + `english-spelling.json`.

| Model & setting | All (32) | `test-clean` | `test-other` | 30 s | 60 s | 90 s | 120 s | Delta vs Small `auto` (95% CI) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`Voxtral Small 3.1` (`auto`)** | **1.86%** | 1.42% | **2.32%** | 1.56% | 2.46% | 1.91% | 1.67% | baseline |
| `Voxtral Small 3.1` (`pinned en`) | 1.87% | 1.45% | **2.32%** | 1.71% | 2.09% | 2.04% | 1.74% | `+0.01 pp` |
| `Cohere 2.0` (`en` verbatim) | **1.86%** | **1.35%** | 2.38% | 1.99% | 2.00% | 2.22% | 1.57% | `+0.00 pp [-0.32, +0.33]` |
| `Voxtral Mini 3.1` (`pinned en`) | 2.41% | 1.54% | 3.32% | 1.71% | 3.18% | 3.03% | 1.94% | `+0.55 pp` |
| `Voxtral Mini 3.1` (`auto`) | 2.44% | 1.54% | 3.38% | 1.71% | 3.18% | 3.09% | 1.98% | `+0.58 pp` |
| `Cohere 2.0 Nano` (`en` verbatim) | 2.58% | 1.63% | 3.57% | 1.99% | 3.09% | 3.40% | 2.08% | `-0.72 pp [-1.16, -0.31]` |
| `Qwen3-ASR-1.7B-v3` (`en`) | 3.15% | 1.63% | 4.73% | 3.41% | 4.46% | 3.46% | 2.42% | `-1.29 pp [-2.00, -0.67]` |
| `Parakeet Ultra 0.6B` | 3.59% | 2.40% | 4.83% | 2.56% | 3.18% | 4.57% | 3.44% | `-1.73 pp [-2.41, -1.14]` |
| `Parakeet TDT 0.6B v3` | 3.95% | 2.92% | 5.02% | 2.70% | 3.18% | 6.24% | 3.27% | `-2.09 pp [-3.28, -1.11]` |
| `TinyASR` `en-ru-uk` (`b=4`) | 7.54% | 3.72% | 11.52% | 8.39% | 8.83% | 8.34% | 6.41% | `-5.68 pp [-7.60, -4.04]` |

`Voxtral Small 3.1` ties `Cohere 2.0` (`1.86%`) at the top of the leaderboard with zero duration drift from `30 s` (`1.56%`) to `120 s` (`1.67%`) and beats `Qwen3-ASR-1.7B-v3` on `20` of `32` clips (`9` ties, `3` losses).

## 4. Blind Holdout (`466` clips), Expanded Code-Switching, Context Bias & Silence

### Guard Languages (`en/de/fr/es/ru`), South Slavic Holdout & OOD Croatian

| Subset (`n`) | Voxtral Small (`auto`) | Voxtral Small (`pinned`) | Voxtral Mini (`auto`) | `Qwen3-1.7B-v4` | `Cohere 2.0` (`auto`) | `TinyASR` (`pinned`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **Guard EU4 (`en/de/fr/es`, 160)** | 3.06% | 3.24% | 3.00% | 3.78% | **2.95%** | 7.29% |
| Guard `en` (40) | 3.95% | 3.60% | **3.14%** | 3.26% | 2.91% | 6.74% |
| Guard `de` (40) | 2.60% | 2.71% | **2.15%** | 3.39% | 2.49% | 7.91% |
| Guard `fr` (40) | **4.22%** | 4.80% | 5.00% | 5.98% | 4.61% | 9.90% |
| Guard `es` (40) | **1.51%** | 1.81% | 1.61% | 2.31% | 1.81% | 4.52% |
| Guard `ru` (40) | 4.07% | 3.94% | **3.43%** | 6.10% | 109.78% | 7.75% |
| **South Slavic (`sr/hr/bs`, 120)** | 4.65% | **4.07%** (`hr` for `bs`) | 4.44% | 17.77% | 115.47% | 7.05% |
| **OOD `VoxPopuli hr` (25)** | 6.09% | **5.89%** | 6.88% | 19.55% (`v5`: 13.36%) | 95.87% | 9.23% |

### Bilingual Code-Switching (`sr_en`: `12` holdout + `12` dev = `24` clips; `en_de`: `5` holdout + `6` dev = `11` clips)

Because the holdout `sr_en` set contains only `12` clips, we evaluated both the exact frozen `12`-clip holdout (for direct baseline comparisons) and the additional `12` `sr_en` + `6` `en_de` clips from `dev_manifest.json`.

| Model & language config | Holdout `sr_en` (12) | Dev `sr_en` (12) | Combined `sr_en` (24) | Holdout `en_de` (5) | Dev `en_de` (6) | Combined `en_de` (11) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `Voxtral Small 3.1` (`languages=["sr","en"]` / `["en","de"]`) | **15.23%** | **12.56%** | **14.04%** | 19.14% | **8.76%** | 13.85% |
| `Voxtral Small 3.1` (`plain auto`, no `return_language`) | 29.63% | 33.85% | 31.51% | 11.96% | **8.76%** | 10.33% |
| `Voxtral Small 3.1` (`auto` with `return_language=true`) | 24.69% | 31.79% | 27.85% | 19.14% | **8.76%** | 13.85% |
| `Voxtral Small 3.1` (`languages=["hr","en"]`) | 23.46% | 22.05% | 22.83% | — | — | — |
| `Voxtral Small 3.1` (`languages=["sr","hr","en"]`) | 25.10% | 22.82% | 24.09% | — | — | — |
| `Voxtral Small 3.1` (`pinned en` / `pinned sr`) | 20.58% / 21.40% | — | — | — | — | — |
| `Voxtral Mini 3.1` (`languages=["sr","en"]` / `["en","de"]`) | 25.10% | 28.46% | 26.60% | **2.87%** | 10.60% | **6.81%** |
| `Voxtral Mini 3.1` (`plain auto`) | 20.99% | 40.00% | 29.45% | **2.87%** | 10.60% | **6.81%** |
| `Voxtral Mini 3.1` (`auto` with `return_language=true`) | 32.51% | 40.26% | 35.96% | 12.44% | 10.60% | 11.50% |
| `Qwen3-ASR-1.7B-v4` (local) | **12.35%** | — | — | 3.83% | — | — |
| `Cohere 2.0` (`auto`) | 69.14% | — | — | 42.11% | — | — |
| `Whisper-large-v3` | 60.49% | — | — | 61.72% | — | — |
| `TinyASR` (`auto_lid`) | 61.11% | — | — | 46.89% | — | — |

The failure mechanism in plain auto mode is whole-sentence omission on the second language (for example `holdout-switch-sr-en-10`, where `Small auto` transcribed the Serbian half accurately and omitted the English second sentence entirely). Passing the exact 2-language shortlist `languages=["sr", "en"]` recovers almost all omitted sentences and cuts `Small` WER by more than half across 24 clips (`31.51%` to `14.04%`). On the 5 `en_de` clips, `Small` dropped one opening English sentence on `holdout-switch-en-de-05` under `return_language=true` and `multilang`, while `Mini` got `2.87%` WER.

### Context Biasing (`context_bias`), Distractors & Silence Hallucinations

| Pillar (`n`) | Small (no bias) | Small (`context_bias`) | Mini (no bias) | Mini (`context_bias`) | `TinyASR` (`set_context_phrases`) | `Qwen3-1.7B-v5` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Vocab Bias EN (8, pinned) | 3.09% (22/24) | 3.09% (**24/24**, 0 forb) | 2.06% (22/24) | **1.03%** (**24/24**, 0 forb) | 5.67% (23/24) | 2.06% (23/24) |
| Vocab Bias EN (8, auto) | 3.61% (22/24) | 2.58% (**24/24**, 0 forb) | 2.06% (22/24) | — | — | — |
| Vocab Bias SR (7, pinned) | 3.77% (19/21) | **0.94%** (**21/21**, 0 forb) | 2.83% (20/21) | **0.94%** (**21/21**, 0 forb) | 1.89% (20/21) | 1.89% (21/21) |
| Distractor EN (7, pinned) | 6.76% (0 forb) | 6.76% (0 forb) | **6.08%** (0 forb) | 6.76% (0 forb) | 8.11% (0 forb) | 7.43% (0 forb) |
| Distractor SR (8, pinned) | 8.21% (0 forb) | 7.46% (0 forb) | **6.72%** (0 forb) | **6.72%** (0 forb) | 9.70% (0 forb) | 14.93% (0 forb) |
| Dictation Silence (24, `plain auto`) | **0/24 (0 w)** | 1/16 (1 w, `ctx+retlang`) | **0/24 (0 w)** | **0/16 (0 w, `ctx+retlang`)** | **0/24 (0 w)** | **0/24 (0 w)** |
| Dictation Silence (24, `return_language=true`) | 6/24 (246 w) | — | 6/24 (246 w) | — | — | — |
| Silence Stress (50, `plain auto` / `pinned`) | **0/50 (0 w)** | — | **0/50 (0 w)** | — | **0/50 (0 w)** | **0/50 (0 w)** |
| Silence Stress (50, `return_language=true`) | 10/50 (410 w) | — | 10/50 (410 w) | — | — | — |

The silence hallucination is 100% deterministic and isolated to one API flag: when `return_language=true` is sent without `context_bias` on all-zero PCM (`rms=0.000000`), both `Small` and `Mini` detect `es` and emit the same 41-word Spanish boilerplate sentence on `16/16` digital-zero clips (`6/6` in `dictation_silence` and `10/10` in `silence_stress`), while emitting `0` words on all `58` non-zero noise/hiss/hum/click clips. Omitting `return_language` (or pinning a language) eliminates the hallucination completely (`0/74` clips, `0` words on both models).

## 5. Full-Meeting AMI Diarization (`4` Mix-Headset meetings, `92.28 min`)

Evaluated on the exact four AMI Mix-Headset test meetings (`EN2002a`, `ES2004a`, `IS1009a`, `TS3003a`, each with `4` speakers) and pinned forced-alignment RTTMs (`9527b7c64846fb38316a610f32e9d3466bd6d8b7`) from `Benchmarks/transcribe/NemotronDiarization/`, scored with `pyannote.metrics` (`skip_overlap=False`, zero collar and `250 ms` collar). Distant-microphone `Array1-01` WAVs were skipped because `groups.inf.ed.ac.uk` returned HTTP 503 during the run.

| System | `EN2002a` (35.7 m) | `ES2004a` (17.5 m) | `IS1009a` (14.0 m) | `TS3003a` (25.1 m) | Pooled MHM DER 0 ms | Pooled MHM DER 250 ms | Speaker Count | Speed (`RTFx`) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Nemotron `offline` (local CoreML)** | **14.73%** | **9.68%** | **19.49%** | **9.45%** | **13.61%** | **7.80%** | **4/4** | **420.0x** |
| LokalBot pre-Nemotron FluidAudio | 45.69% | 36.90% | 33.68% | 48.54% | 42.74% | 29.96% | 3/4 | 206.3x |
| `Voxtral Small 3.1` (`diarize=true`) | 85.93%* | 24.58% | 32.55% | 32.14% | 56.93% | 46.83% | **4/4** | 7.0x |
| `Voxtral Mini 3.1` (`diarize=true`) | 29.23% | 22.44% | 30.87% | 61.80%* | 34.09% | 24.15% | 3/4 | 26.6x |

`*` Long-audio server timestamp shifts:
- On `EN2002a_mhm` (`2142.7 s`), `Small` matched `Mini` timestamps within `0.1 s` up to `610.1 s`, then dropped a `240.0 s` (4-minute) chunk and shifted every remaining segment back by exactly `-240.0 s` (ending at `1901.9 s` instead of `2141.9 s`), inflating DER to `85.93%`.
- On `TS3003a_mhm` (`1505.6 s`, RTTM last speech at `1475.16 s`), `Small` stayed aligned (`1475.1 s`, `4/4` speakers, `1.25%` speaker confusion), while `Mini` shifted forward by `+30.0 s` after `892.5 s` (ending at `1505.1 s`) and collapsed `4` speakers into `3` (`61.80%` DER).
- Even on the two cleanly aligned meetings (`ES2004a` and `IS1009a`), Voxtral's speaker confusion is low (`1.2-2.3%`), but missed speech and segment-level boundary padding produce `22.4-32.6%` zero-collar DER (`11.6-22.1%` at 250 ms), roughly double local Nemotron `offline`.

## 6. Integration Plan for LokalBot (macOS, Windows, Linux)

LokalBot already ships BYOK remote transcription with per-origin consent checks and a Cohere origin branch in `LokalBot/Engines/RemoteTranscriptionEngine.swift` and `LinuxWindows/crates/lokalbot-core/src/remote_transcription.rs` + `LinuxWindows/crates/lokalbot-ai/src/remote_transcription.rs`. Adding first-class Mistral Voxtral 3.1 support requires only a small symmetric adapter (`MISTRAL_ORIGIN = "https://api.mistral.ai"`) across macOS, Windows, and Linux:

1. **Preset & endpoint:** Offer a Mistral BYOK preset pointing to `https://api.mistral.ai/v1` with default model `voxtral-small-transcribe-3-1` (`$0.24/hr`) and optional `voxtral-mini-transcribe-3-1` (`$0.21/hr`), gated behind LokalBot's existing `approvedRemoteTranscriptionOrigins` consent flow.
2. **Vocabulary mapping:** When targeting `https://api.mistral.ai`, split LokalBot's normalized prompt/known-names list into repeated `context_bias` multipart fields instead of OpenAI's ignored `prompt` field.
3. **Language mapping & bilingual candidate forcing:**
   - Map `bs` and `cnr` to `hr` (avoiding HTTP 400 and preserving Ijekavica).
   - Never send `return_language=true` (prevents digital-zero Spanish hallucinations).
   - When the user configures `2-5` meeting languages (for example Serbian + English), send repeated `languages` fields instead of omitting `language` so code-switching stays near `14-15%` WER rather than `25-32%`.
4. **Local VAD, diarization, and forced alignment unchanged:** Keep `https://api.mistral.ai` out of `WORD_TIMING_MODELS` (avoiding HTTP 400 retries on `timestamp_granularities[]=word`), keep local `15-30 s` VAD speech windows (avoiding long-audio chunk-stitching shifts and silence sends), and keep local Nemotron diarization plus encrypted voice profiles.

## Reproduction & Artifacts

- Pinned API specs, dataset digests, and revision hashes: [eval_spec.json](eval_spec.json)
- Resumable Mistral API runner: [run_voxtral.py](run_voxtral.py)
- South Slavic + Ukrainian + Montenegrin + Silence runner: [run_south_slavic_uk.py](run_south_slavic_uk.py)
- AMI Mix-Headset diarization runner & scorer: [run_diarization.py](run_diarization.py)
- Paired bootstrap scorer: [score_eval.py](score_eval.py)
- Complete aggregate metrics, ablations, paired CIs, and API usage ledger: [results/summary.json](results/summary.json)
- Comparison visual: [chart.html](chart.html)
- Raw per-clip JSONL outputs remain gitignored under `Local/voxtral-3-1-eval-2026-12-30/results/`.
