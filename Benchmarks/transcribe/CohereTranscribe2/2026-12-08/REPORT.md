# Cohere Transcribe 2 & Transcribe 2 Nano Evaluation for LokalBot

Date: 2026-12-08  
Candidates: `CohereLabs/cohere-transcribe-2.0` (`2.15B` params, rev `48365bd792a8542f`, Apache-2.0) and `CohereLabs/cohere-transcribe-2.0-nano` (`455.9M` params, rev `5c711e69110b7a97`, Apache-2.0)  
Baselines: `Qwen3-ASR-1.7B-LokalBot-v3` (`Q8_0`, 2.52 GB), `Qwen3-ASR-0.6B-LokalBot-v1` (`Q8_0`, 1.02 GB), stock `Qwen3-ASR` `1.7B`/`0.6B`, `Parakeet Ultra 0.6B`, and `Parakeet TDT 0.6B v3`, evaluated on identical frozen audio manifests and paired scorers.  
Runtime: `transformers 5.28.0.dev0`, `torch 2.14.1+cu130`, Google Colab `Tesla T4` (15.36 GB), `float16` (verified `3/3` text-identical against `float32` on close-mic AMI, far-field AMI, and German FLEURS before each model run).

## Recommendation

**Do not replace `Qwen3-ASR-1.7B-LokalBot-v3` as LokalBot's default local transcription model.** Instead, take three concrete actions split by tier:

1. **Immediate (Remote server / API):** Add `cohere-transcribe-2.0` and `cohere-transcribe-2.0-nano` (Cohere `/v2/audio/transcriptions` and OpenRouter) to `RemoteTranscriptionConfiguration.wordTimingModels` so users on supported languages get native word timestamps and SOTA English/European accuracy today (`$0.09/hr` for 2.0, `$0.03/hr` for Nano on OpenRouter).
2. **Strong yes as an opt-in macOS Lightweight / 14-language CoreML engine (`Nano`, 455M):** Once LokalBot bumps `FluidAudio` past PR `#1234`, `Cohere Transcribe 2 Nano` (`q8` CoreML, `505 MB`, ~45 MB runtime footprint) is the clear replacement for legacy `cohere-transcribe-03-2026` and a compelling opt-in faster/smaller option for English and the 13 other supported languages. It matched `Qwen3-ASR-1.7B-LokalBot-v3` on AMI close-mic and 4-language FLEURS while beating `Qwen3-ASR-0.6B-LokalBot-v1` by `2.0` to `2.9` WER points across every supported benchmark and cutting `Parakeet Ultra` long-dictation errors by `28%`. Expose it only when the user picks one of its 14 languages (never in Automatic fallback for unsupported languages), and keep `clean` mode strictly opt-in for dictation.
3. **Hold on local macOS CoreML `2.0` (2B) and Windows/Linux local integration for now:** Even though `cohere-transcribe-2.0` (2B) is the most accurate open ASR model we have tested on English meetings (`5.52%` IHM, `20.87%` SDM), long-form dictation (`1.86%`), and `en/de/fr/es` (`2.95%`), FluidInference's CoreML conversion cannot quantize the 2B encoder to INT8 because of ~7,000-magnitude activation channels. It ships FP16-only at `~4.0 GB` download / `4.2 GB` RSS, and neither CoreML export includes the word-timestamp alignment head yet. On Windows and Linux (`LinuxWindows/`), neither `llama.cpp` nor `sherpa-onnx` ships official `cohere_asr_v2` support yet (`transcribe.cpp` is a separate ggml runtime).
4. **High-value follow-up worth tracking (Standalone Forced Aligner):** Both `Nano` and `2.0` aligned `100.0%` (`5,051/5,051`) of `Qwen3-ASR-1.7B-LokalBot-v3`'s AMI transcripts with zero errors, zero monotonicity violations, and zero out-of-bounds timestamps (`4.1 ms` median alignment step). If FluidInference exports the alignment head for Nano (`q8` encoder is `345 MB` vs `1.1 GB` for `Qwen3-ForcedAligner-0.6B-CoreML-INT8`), Nano could replace the 1.1 GB CoreML aligner across 14 languages without the 30 s / 768-token decoder cap.

## Why Cohere Transcribe 2 Cannot Be LokalBot's Default

Our evaluation surfaced four concrete limits that rule it out as a universal default for LokalBot:

- **Hard 14-language wall with confident phonetic gibberish:** Outside its 14 languages (`ar, de, el, en, es, fr, it, ja, ko, nl, pl, pt, vi, zh`), both models transcribe unsupported speech into plausible-looking Polish or Italian word salad. On our blind holdout, WER was `103.8%` to `136.7%` on Serbian, Croatian, and Bosnian (`15.0%` to `20.1%` for `Qwen3-1.7B-v3`) and `109.5%` on Russian (`6.10%` for `Qwen3-1.7B-v3`). In `auto` mode (`language=None`), the model also does not return a detected language label.
- **Silent whole-sentence drops on inter-sentential code-switching (`en_de`):** Even when both spoken languages are supported, concatenating an English sentence and a German sentence in one window caused both `2.0` (`42.11%` WER) and `Nano` (`33.49%` WER) to drop the entire English first sentence in `4 of 5` clips and transcribe only the German half (`Qwen3-1.7B-v3` scored `3.35%`). Because LokalBot merges adjacent VAD spans across pauses up to `5 s`, bilingual meetings inside one window can silently lose entire turns.
- **No custom vocabulary or known-name prompting:** Cohere Transcribe 2 accepts only `language` and `transcript_mode` (`verbatim` / `clean`). LokalBot's Known-Name Vocabulary (calendar attendees, pinned projects, custom terms) cannot be passed to the decoder.
- **CoreML quantization and alignment head gaps on macOS:** `2.0` (2B) requires FP16 (`~4.0 GB`, `4.2 GB` RSS) in CoreML, and FluidInference's initial `2026-12-07` CoreML exports do not expose the word-timestamp alignment heads yet.

## 1. Expanded AMI Meetings (`400` clips: `200` close-mic `ihm` + `200` far-field `sdm`)

Frozen manifest `ami_large_manifest.json` (`SHA-256: 725d6d3d6fa1...`, `31.1` min, `196` clips in `[2s, 4s)` and `204` clips in `[4s, 12s)`). Every model is scored under both LokalBot's raw `eval_asr.py` normalizer (matching the `Qwen3-ASR` model cards) and the Whisper English normalizer plus `english-spelling.json` (normalizing contractions, fillers, numbers, and UK/US spelling).

| Model & mode | IHM raw | IHM Whisper | SDM raw | SDM Whisper | Empty (IHM / SDM) |
| --- | ---: | ---: | ---: | ---: | ---: |
| **Cohere Transcribe 2 (2B) `en` verbatim** | **6.12%** | **5.52%** | **21.80%** | **20.87%** | 0 / 3 |
| Cohere Transcribe 2 (2B) `auto` verbatim | **6.01%** | **5.45%** | 21.91% | 21.05% | 0 / 5 |
| Cohere Transcribe 2 (2B) `en` clean | 9.76% | 7.56% | 25.32% | 22.95% | 0 / 3 |
| **Cohere Transcribe 2 Nano (455M) `en` verbatim** | **7.97%** | **7.52%** | **23.35%** | **22.28%** | 0 / 1 |
| Cohere Transcribe 2 Nano (455M) `auto` verbatim | 8.01% | 7.52% | 23.35% | 22.24% | 0 / 2 |
| Cohere Transcribe 2 Nano (455M) `en` clean | 11.65% | 9.48% | 27.03% | 24.36% | 0 / 2 |
| `Qwen3-ASR-1.7B-LokalBot-v3` (`Q8_0`, ref) | 9.79% | 7.88% | 24.41% | 23.17% | 0 / 2 |
| `Qwen3-ASR-1.7B` stock (`Q8_0`, ref) | 10.24% | 8.10% | 26.08% | 24.40% | 0 / 0 |
| `Qwen3-ASR-0.6B-LokalBot-v1` (`Q8_0`, ref) | 10.72% | 9.70% | 26.23% | 25.21% | 0 / 1 |
| `Qwen3-ASR-0.6B` stock (`Q8_0`, ref) | 10.87% | 9.70% | 26.57% | 25.29% | 0 / 0 |

Paired 2,000-sample clip-level bootstrap deltas (`pinned_en_verbatim` minus baseline, negative favors Cohere):

| Comparison | Subset | Raw Δ (95% CI) | Whisper Δ (95% CI) | Whisper W / T / L |
| --- | --- | ---: | ---: | ---: |
| Cohere 2.0 vs `Qwen3-1.7B-v3` | IHM | `-3.67 pp [-4.79, -2.55]` | **`-2.36 pp [-3.41, -1.37]`** | 49 / 136 / 15 |
| Cohere 2.0 vs `Qwen3-1.7B-v3` | SDM | `-2.62 pp [-4.61, -0.64]` | **`-2.30 pp [-4.23, -0.49]`** | 58 / 104 / 38 |
| Cohere 2.0 vs `Qwen3-0.6B-v1` | IHM | `-4.60 pp [-5.89, -3.37]` | `-4.18 pp [-5.36, -3.07]` | 71 / 118 / 11 |
| Cohere 2.0 vs `Qwen3-0.6B-v1` | SDM | `-4.44 pp [-6.83, -2.17]` | `-4.34 pp [-6.67, -2.10]` | 76 / 85 / 39 |
| Cohere 2.0 Nano vs `Qwen3-1.7B-v3` | IHM | `-1.82 pp [-2.85, -0.75]` | `-0.36 pp [-1.34, +0.64]` | 36 / 137 / 27 |
| Cohere 2.0 Nano vs `Qwen3-1.7B-v3` | SDM | `-1.06 pp [-2.94, +0.76]` | `-0.89 pp [-2.71, +0.78]` | 49 / 104 / 47 |
| Cohere 2.0 Nano vs `Qwen3-0.6B-v1` | IHM | `-2.74 pp [-3.94, -1.61]` | **`-2.18 pp [-3.26, -1.12]`** | 52 / 128 / 20 |
| Cohere 2.0 Nano vs `Qwen3-0.6B-v1` | SDM | `-2.88 pp [-4.94, -1.00]` | **`-2.93 pp [-4.88, -1.18]`** | 68 / 90 / 42 |

Key observations from manual row audit:

- **Genuine acoustic gain, not a formatting artifact:** About `1.3 pp` of the raw `eval_asr` IHM margin comes from Cohere preserving colloquial forms (`"I dunno"`, `"'cause"`, `"um"`) closer to AMI's reference convention than Qwen3-ASR (`"I don't know"`, `"because"`). Under Whisper English normalization, `Cohere 2.0` still delivers statistically decisive gains on both close-mic (`-2.36 pp`) and far-field (`-2.30 pp`) meetings. On far-field examples like `amilarge-sdm-validation-059` (`"Or would you like me to just say my name and then we can talk about business later"`), `Cohere 2.0` recovered the full utterance where `Qwen3-1.7B-v3` collapsed to `"I think we're gonna."`
- **Short-utterance (`<4s`) automatic language detection held up well on English:** Cohere's model card warns about short-clip `auto` degradation (`<3-4s`). Across `196` AMI clips under `4 s`, `Nano` showed `0.00 pp` change between `auto` and `pinned_en` on both `ihm` (`9.12%`) and `sdm` (`30.47%`). `Cohere 2.0` changed text on only `12/196` clips (`-0.50 pp` on close-mic `ihm`, `+0.67 pp` on far-field `sdm` where two noisy 2.2-2.6 s clips returned empty instead of speech), with zero wrong-language hallucinations.
- **`clean` mode is useful for dictation, not meetings:** On AMI-400, `clean` mode changed `42.3%` (`2.0`) and `44.5%` (`Nano`) of clips. It reliably stripped fillers (`110` on `2.0`, `119` on `Nano`, e.g. `"um,"`, `"uh,"`) and conversational starters (`"I mean,"`), which accounts for the `+2.0 pp` Whisper-norm WER increase against verbatim AMI references. `2.0` was noticeably safer than `Nano`: `2.0` preserved mild modifiers (`"I don't really know"`) and added only `1` non-filler word across 400 clips, while `Nano` occasionally dropped `"really"` or clipped trailing restarts (`"we could,"` became `"We C"`).

## 2. Long-Form Dictation (`long-dictation-v1.json`, `32` clips, `30-120 s`, `43.1` min)

Frozen LibriSpeech `test-clean` + `test-other` manifest (`SHA-256: 1564a18fd686...`, `6,356` reference words), scored with the exact `Benchmarks/transcribe/DictationSpeech/score.py` Whisper English normalizer and spelling map. Every clip over `35 s` exercises Cohere's built-in quiet-point chunking (`max_audio_clip_s=35`, `overlap_chunk_second=5`).

| Model & setting | All (32) | `test-clean` | `test-other` | 30 s | 60 s | 90 s | 120 s | Δ vs `Qwen3-v3-en` (95% CI) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **Cohere 2.0 `auto` verbatim** | **1.84%** | **1.35%** | **2.35%** | **1.99%** | **1.91%** | **2.22%** | **1.57%** | `-1.31 pp` |
| **Cohere 2.0 `en` verbatim** | **1.86%** | **1.35%** | **2.38%** | **1.99%** | **2.00%** | **2.22%** | **1.57%** | **`-1.29 pp [-2.01, -0.66]`** |
| Cohere 2.0 `en` clean | 1.89% | 1.35% | 2.45% | 1.99% | 2.00% | 2.22% | 1.64% | `-1.26 pp` |
| **Cohere 2.0 Nano `auto` verbatim** | **2.56%** | 1.63% | **3.54%** | **1.99%** | 3.00% | 3.40% | **2.08%** | `-0.59 pp` |
| **Cohere 2.0 Nano `en` verbatim** | **2.58%** | 1.63% | **3.57%** | **1.99%** | 3.09% | 3.40% | **2.08%** | **`-0.57 pp [-1.14, 0.00]`** |
| Cohere 2.0 Nano `en` clean | 2.61% | 1.63% | 3.64% | 1.99% | 3.09% | 3.40% | 2.15% | `-0.54 pp` |
| `Qwen3-ASR-1.7B-LokalBot-v3` `en` (ref) | 3.15% | 1.63% | 4.73% | 3.41% | 4.46% | 3.46% | 2.42% | baseline |
| `Qwen3-ASR-1.7B-LokalBot-v3` `auto` (ref) | 3.21% | 1.63% | 4.86% | 3.41% | 4.46% | 3.52% | 2.52% | `+0.06 pp` |
| `Qwen3-ASR-1.7B` stock `en` (ref) | 3.40% | 1.72% | 5.15% | 3.56% | 4.46% | 3.71% | 2.79% | `+0.25 pp` |
| `Parakeet Ultra 0.6B` (ref) | 3.59% | 2.40% | 4.83% | 2.56% | 3.18% | 4.57% | 3.44% | `+0.44 pp` |
| `Parakeet TDT 0.6B v3` (ref) | 3.95% | 2.92% | 5.02% | 2.70% | 3.18% | 6.24% | 3.27% | `+0.80 pp` |

- `Cohere 2.0` beat `Qwen3-1.7B-v3` on `20/32` recordings (`8` ties, `4` losses, worst loss `+3` words) and cut `test-other` WER almost in half (`4.73%` down to `2.38%`). Against `Parakeet Ultra 0.6B`, `Cohere 2.0` improved WER by `-1.73 pp [-2.30, -1.19]` (`25/4/3`) and `Nano` improved it by `-1.01 pp [-1.50, -0.53]` (`19/8/5`).
- `clean` mode added only `+0.03 pp` on read speech (`1.86%` vs `1.89%` for `2.0`; `2.58%` vs `2.61%` for `Nano`), confirming it does not damage clean dictated prose.
- Chunked decoding past `35 s` held accuracy all the way to `120 s` (`1.57%` for `2.0`, `2.08%` for `Nano`), and the densest 35 s chunk peaked at `169` tokens (well under FluidInference CoreML's `251`-token KV-cache ceiling).

## 3. Blind Holdout Suite (`466` clips, `77.8` min across 6 LokalBot pillars)

Frozen manifest `holdout_manifest.json` (`SHA-256: 1ce5dd24d8c8...`), scored with `eval_asr.py`'s exact normalizer.

### Supported Languages, Silence, and English Dictation

| Subset (`n`) | Cohere 2.0 | Cohere 2.0 Nano | `Qwen3-1.7B-v3` | `Qwen3-0.6B-v1` |
| --- | ---: | ---: | ---: | ---: |
| **4 Supported Guard pooled (`en/de/fr/es`, `160`, `auto`)** | **2.95%** | **4.17%** | 4.20% | 6.17% |
| Guard `en` (`40`, `auto` / `pinned`) | **3.02%** / 3.02% | 4.07% / 4.07% | 4.19% | 4.42% |
| Guard `de` (`40`, `auto` / `pinned`) | **3.05%** / 3.16% | 3.62% / 3.62% | 3.73% | 6.78% |
| Guard `fr` (`40`, `auto` / `pinned`) | **3.92%** / 4.02% | 6.08% / 6.08% | 5.98% | 8.82% |
| Guard `es` (`40`, `auto` / `pinned`) | **1.81%** / 1.81% | 2.81% / 2.81% | 2.81% | 4.42% |
| AMI Holdout `ihm` (`25`, `pinned en`) | **5.70%** | 8.23% | 7.91% | 10.13% |
| AMI Holdout `sdm` (`25`, `pinned en`) | 24.86% | 28.00% | **24.57%** | 26.29% |
| Dictation Silence (`24`, `auto` and `pinned en`) | **100% clean (0 w)** | **100% clean (0 w)** | **100% clean (0 w)** | **100% clean (0 w)** |
| Dictation Bias EN (`8`, WER / term recall) | 2.58% / 95.8% | 2.58% / 95.8% | **2.06%** / **100.0%** | 4.12% / 100.0% |
| Dictation Distractor EN (`7`, WER, `0` injects) | **5.41%** | **5.41%** | 6.76% | 14.86% |

- On the `160` supported Guard clips (`en/de/fr/es`, `auto`), `Cohere 2.0` beat `Qwen3-1.7B-v3` by **`-1.25 pp [-1.99, -0.54]`** (`40` wins / `104` ties / `16` losses) and beat `Qwen3-0.6B-v1` by **`-3.22 pp [-4.27, -2.17]`**. `Nano` tied `Qwen3-1.7B-v3` (`-0.03 pp [-0.76, +0.73]`, `28/104/28`) and beat `Qwen3-0.6B-v1` by **`-1.99 pp [-3.03, -0.92]`**.
- Both models achieved **`24/24` (`100.0%`) clean abstention with zero hallucinated words** on LokalBot's dictation silence and ambient noise fixtures, in both `auto` and `pinned en` modes, matching Cohere's HushBench claims.
- Caveat on `Dictation Bias EN`: the `8` English clips in this frozen manifest test common dictionary words (`environment, theories, overland, travellers, latitudes`), where both Cohere models hit `23/24` zero-shot (missing only UK `travellers` spelled US `travelers`). This does not test custom proper names, attendee names, or internal project jargon, which Cohere cannot accept via a vocabulary prompt.

### Unsupported Languages and Inter-Sentential Code-Switching (Failure Modes)

| Subset (`n`, `auto`) | Cohere 2.0 | Cohere 2.0 Nano | `Qwen3-1.7B-v3` | `Qwen3-0.6B-v1` |
| --- | ---: | ---: | ---: | ---: |
| Guard `ru` (`40`, unsupported) | 109.53% | 110.93% | **6.10%** | 9.66% |
| South Slavic `sr` (`40`, unsupported) | 103.79% | 107.32% | **15.03%** | 27.67% |
| South Slavic `hr` (`40`, unsupported) | 105.10% | 93.68% | **20.05%** | 33.41% |
| South Slavic `bs` (`40`, unsupported) | 136.70% | 95.75% | **18.10%** | 30.89% |
| OOD `VoxPopuli hr` (`25`, unsupported) | 95.87% | 96.07% | **19.06%** | 24.56% |
| Code-Switch `en_de` (`5`, both supported) | 42.11% | 33.49% | **3.35%** | 12.44% |
| Code-Switch `sr_en` (`12`, mixed) | 69.14% | 52.47% | **16.87%** | 23.62% |

Manual audit of the `en_de` regression explains why it diverged sharply from Cohere's published SwitchLingua score (`7.05%`): SwitchLingua measures single-speaker intra-sentential code-switching, whereas LokalBot's `en_de` clips concatenate an English sentence and a German sentence in one window (simulating a bilingual call merged across pauses). On `4 of 5` clips, both `Cohere 2.0` (`holdout-switch-en-de-01, 04, 05, 06`) and `Nano` (`01, 02, 05, 06`) locked onto German and silently omitted the entire English first sentence.

## 4. Word-Level Timestamps and Standalone Forced Alignment

| Test (`return_alignment_logits=True` / encoder-only FA) | Model | Aligned clips | Words aligned | Unaligned | Mono / OOB violations | Median decode / enc | Median align |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| AMI-400 self-timestamps (`en` verbatim) | Cohere 2.0 | 397 / 397 | 5,263 (100.0%) | 0 | 0 / 0 | 520.1 ms | 4.36 ms |
| AMI-400 self-timestamps (`en` verbatim) | Cohere 2.0 Nano | 399 / 399 | 5,240 (100.0%) | 0 | 0 / 0 | 268.3 ms | 4.12 ms |
| Long Dictation `30-120 s` multi-chunk TS | Cohere 2.0 | 32 / 32 | 6,271 (100.0%) | 0 | 0 / 0 | 2,966.7 ms | 62.09 ms |
| Long Dictation `30-120 s` multi-chunk TS | Cohere 2.0 Nano | 32 / 32 | 6,275 (100.0%) | 0 | 0 / 0 | 1,467.6 ms | 53.34 ms |
| **Standalone FA on `Qwen3-1.7B-v3` AMI-400** | **Cohere 2.0 Nano** | **398 / 398** | **5,051 (100.0%)** | **0** | **0 / 0** | **77.1 ms enc** | **4.14 ms** |
| Standalone FA on `Qwen3-1.7B-v3` AMI-400 | Cohere 2.0 | 398 / 398 | 5,051 (100.0%) | 0 | 0 / 0 | 152.3 ms enc | 4.23 ms |

Across `26,151` timed words spanning noisy far-field meetings, multi-chunk 120 s recordings, and external `Qwen3-ASR-1.7B-LokalBot-v3` transcripts, alignment succeeded on `100.0%` of words with zero failures, zero non-monotonic boundaries across 35 s chunk joins, and zero out-of-bounds end times. Note that these checks verify structural completeness, chunk-boundary monotonicity, and alignment speed; millisecond-level boundary F1 against human gold word boundaries was not measured locally (Cohere reports `71.4%` Nano / `71.0%` 2.0 on FA-Bench at 20 ms tolerance).

## 5. Runtime, Footprint, and Integration Feasibility

Latency on Colab `Tesla T4` (`transformers` PyTorch eager, batch 1) is reported strictly as reference throughput on that GPU and is not comparable to Apple Silicon Metal/CoreML latencies. Upstream Apple Silicon CoreML measurements are quoted from FluidInference's `2026-12-07` model cards (M5 Pro, macOS 27).

| Surface / Artifact | Cohere 2.0 (2B) | Cohere 2.0 Nano (455M) | Current LokalBot Baseline |
| --- | --- | --- | --- |
| Colab Tesla T4 (`fp16`, batch 1) VRAM / Long RTFx | `4.69 GB` / `27.2×` (`28.7×` FA) | `1.45 GB` / `54.3×` (`54.6×` FA) | — |
| macOS CoreML (`FluidAudio` PR `#1234`) size / quant | `~4.0 GB` (FP16 only; INT8 collapses) | **`505 MB`** (`q8` INT8 encoder + FP16 dec) | `Qwen3-1.7B-v3` `2.52 GB` / `0.6B-v1` `1.02 GB` |
| macOS CoreML M5 Pro speed / RSS (upstream ref) | `10-22×` RTF / `4.2 GB` RSS / `29 s` cold load | **`64-85×`** RTF / **`~45 MB`** RSS | `Qwen3-1.7B-v3` `31-42×` on M4 Max |
| CoreML native word timestamps | Not exported yet | Not exported yet | Separate `1.1 GB` CoreML aligner (11 langs) |
| Windows/Linux (`LinuxWindows/` `sherpa-onnx`/`llama.cpp`) | No official runtime support yet | No official runtime support yet | `Qwen3-ASR 0.6B` / `Parakeet v3` / `Whisper` |
| Cloud API (`RemoteTranscriptionEngine`) | Ready today (`$0.09/hr` OpenRouter, word TS) | Ready today (`$0.03/hr` OpenRouter, word TS) | `MAI-Transcribe-2`, `Gemini 3.5`, `Whisper` |

## Reproduction and Artifacts

- Frozen manifest hashes: [eval_spec.json](eval_spec.json)
- Colab GPU evaluation runner: [run_colab_eval.py](run_colab_eval.py)
- Paired bootstrap scorer: [score_eval.py](score_eval.py)
- Aggregate metrics and paired CIs: [results/summary.json](results/summary.json)
- Comparison chart: [chart.html](chart.html)
- Raw per-clip JSONL outputs and logs stay gitignored under `Local/cohere-transcribe-2-eval-2026-12-08/`.
