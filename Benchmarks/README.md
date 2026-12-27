# Benchmarks

These are the measurements behind LokalBot's default models. Each report records the exact model files and revisions, runtime versions, test set, and known limits; the harness that produced it sits in the same folder so the run can be repeated. Unless a report says otherwise, every run used one Apple M4 Max with 48 GB of unified memory. No 16 GB, M1, M2, or M3 results have been measured yet.

Folders are grouped by the model role they measure: [`transcribe/`](transcribe/) (speech to text, speakers, dictation, live text), [`think/`](think/) (notes, summaries, memory, Live Radar), [`autocomplete/`](autocomplete/), [`search/`](search/) (embeddings, OCR, Ask routing), and [`voice/`](voice/) (reading text aloud). A new benchmark goes in the folder of the role it measures.

| Role | Default | Compared with | Result | Report |
| --- | --- | --- | --- | --- |
| Speaker diarization | Nemotron 3, full-precision Core ML | Pyannote Community-1 via FluidAudio (previous default) | 14.6% vs 43.4% DER on 8 AMI recordings, zero collar with overlap scored. Correct speaker count in 8/8 vs 5/8. 500× vs 243× real time. The comparison covers the pinned FluidAudio configuration, not every Pyannote implementation. | [2026-09-23](transcribe/NemotronDiarization/results/2026-09-23/REPORT.md) |
| Summaries and actions | Qwen3.5 4B `Q4_K_M` | MiniCPM5 2B `Q4` | 26-minute meeting in 33.4 s warm and 59.8 s cold; 91-minute meeting in 71.5–74.2 s. About 85 tok/s decode on llama.cpp b10173. MiniCPM5 was rejected for summary and attribution regressions. Against AMI's human summaries of 12 meetings, notes from manual transcripts score ROUGE-Lsum 0.40. They finished 12 of 12 times after the ownership fix, against 6 of 12 before. Decisions are rarely recorded: 4–9 against AMI's 62. | [Timings](think/SummaryEfficiency/results-2026-09-09.json) · [Alternatives](think/ModelAlternatives/2026-09-07/REPORT.md) · [Quality](think/SummaryQuality/results/2026-10-01/REPORT.md) |
| Autocomplete | Gemma 4 E2B Base `Q6_K` | LFM2.5 1.2B Instruct `Q4_K_M` (previous default, now the Lightweight preset); earlier, Gemma 4 E4B Instruct and Qwen3.5 2B and 4B | Engine benchmark (2026-10-15): no unsafe results in 140 checks for either model. Next-word accuracy was 23.1% vs 20.7% on 788 word positions, +2.4 points (95% interval −0.1 to +5.0); English was tied at 25.3% vs 24.2%, while other languages were 14.6% vs 7.3%. Right when shown: 50% vs 43%. Per keystroke: 56/102 ms vs 26/76 ms median/p95. Gemma became the default after Cotabby's held-out corpus (2026-10-02): 34.50% vs 30.43%, before the hybrid decoder and confidence gate. | [Engine benchmark](autocomplete/Cotyping/results/2026-10-15-engine-benchmark/REPORT.md) · [Quality](autocomplete/Cotyping/results/2026-10-02-quality/REPORT.md) · [2026-07-21](autocomplete/Cotyping/results/2026-07-21-model-debounce-benchmark.md) |
| Semantic search | EmbeddingGemma 2 `Q8_0` | Harrier 0.6B `Q8_0` (previous default), Qwen3 Embedding 0.6B `Q8_0` (before that) | On the same llama.cpp build: correct passage ranked first for 43/48 vs 40/48 authored queries, at half the download (0.31 vs 0.64 GB), 9.0 vs 13.1 ms per query, half the idle server memory (0.49 vs 0.97 GiB) and a similar peak while indexing (about 1.3 GiB). The gain is within noise on 48 queries. On a real library the top result answered more meeting queries (+7.1 points), all from Serbian/Montenegrin queries; English and screens tied. Harrier had beaten Qwen3 Embedding 40/48 vs 35/48. | [2026-10-07](search/EmbeddingGemma2/2026-10-07/REPORT.md) · [Real library](search/EmbeddingGemma2/2026-10-07/reallib/REPORT.md) · [Screenshot images](search/EmbeddingGemma2/2026-10-13-screen-images/REPORT.md) · [PyTorch and images](search/EmbeddingGemma2/2026-10-06/REPORT.md) · [2026-09-07](think/ModelAlternatives/2026-09-07/REPORT.md) |
| Screen text | Apple Vision | PP-OCRv5/v6, TrOCR, GOT-OCR 2.0, GLM-OCR, PaddleOCR-VL, DeepSeek-OCR | On synthetic screenshots, Vision scored 0.971 token F1 at 120 ms per image; PP-OCRv6 scored 0.974 at 6.78 s. On real screenshots, Vision averaged 243 ms and the alternatives took 1.3–22 s. | [Synthetic](search/OCR/SYNTHETIC-RESULTS-2026-06-24.md) · [Real screenshots](search/OCR/RESULTS-2026-06-24.md) |
| Transcription | Qwen3-ASR 1.7B, speakers assigned after transcription | Closed speech-to-text APIs and Parakeet TDT 0.6B v3; cutting audio at speaker turns before transcription (previous behaviour) | 17.6% WER on 27 minutes of AMI Mix-Headset audio; only Gemini 3.8 Flash scored lower (16.7%, within the error). With speakers assigned after transcription, the app's path scored 17.7% vs 26.5% AMI WER and 33.9% vs 36.5% speaker-attributed WER, and 4.4% vs 8.3% disagreement on three owner meetings. On Serbian, Croatian and Bosnian FLEURS speech, Whisper large-v3 turbo set to `bs` scored 13.0–22.3% WER, against 17.3–36.8% for Qwen on auto. Routing those tracks to Whisper was not adopted. | [APIs](transcribe/CloudSTT/results/2026-09-30/REPORT.md) · [Speaker attribution](transcribe/QwenSpanLength/results/2026-09-30/REPORT.md) · [Serbian, Croatian, Bosnian](transcribe/DualASR/results/2026-10-07/REPORT.md) |

## Meta hackathon features

Opt-in features built for the Meta hackathon (branch `meta-hackathon`, merged in #427). The numbers below were measured on Meta's models; [the hackathon write-up](../Docs/meta-hackathon/README.md) says which of these features have since moved to the Think model.

| Role | Model | Compared with | Result | Report |
| --- | --- | --- | --- | --- |
| Live commitments, decisions and contradictions (Live Radar) | Muse Spark 1.3 on the Meta Model API, live | Muse Wonder 1.0 live; LokalBot's post-meeting notes from the local Qwen3.5 4B | On 12 AMI meetings (6.4 h, manual transcripts), the radar caught 22/62 of AMI's annotated decisions and 8/20 actions, against 2/62 and 3/20 for the post-meeting notes. EmbeddingGemma 2 matching, τ 0.877. Items appeared a median 23 s after they were said. Requests took a median 1.05 s with 0 failures in 1,007, at $0.49 per meeting hour. On six meetings Wonder caught 23/42 decisions against 13/42 for Spark, at $1.27 per hour. | [2026-10-27](think/MuseRadar/results/2026-10-27/REPORT.md) |

The [Hugging Face Space](https://huggingface.co/spaces/stevyhacker/lokalbot-benchmarks) presents the same numbers with their sources. It is generated from [`Distribution/huggingface/benchmark-summary.md`](../Distribution/huggingface/benchmark-summary.md).

## Opt-in on this Mac

Measured for a setting that is off by default and uses models the app already has.

| Role | Measured | Compared with | Result | Report |
| --- | --- | --- | --- | --- |
| Transcription, ultra-light CPU (opt-in on desktop) | TinyASR v10 (`en-ru-uk`, `bg-sr-hr-bs-sl-mk`, `fr-de`, `en-es-it-pt`, `31-35 MiB` per pack, Ryzen 7 9700X CPU) | Qwen3-ASR-1.7B-LokalBot-v5 (default), Cohere 2 / 2 Nano, OmniASR-7B, Whisper-large-v3, Parakeet v3 | `8.39%` vs `15.72%` pooled WER across six South Slavic FLEURS splits (`4,997` clips), `9.62%` on Montenegrin (`bs`), `6.59%` on Ukrainian (`750` clips), `127.7x` realtime on 4 CPU threads in `160 MiB` peak RSS, native word timestamps, and `0/74` silence hallucinations. Trails default on AMI-400 (`14.38%` IHM, `37.39%` SDM) and long English dictation (`7.54%`), with no mid-meeting code-switching. | [2026-12-27](transcribe/TinyASR/2026-12-27/REPORT.md) |
| Live transcript, turn by turn (opt-in) | The Transcribe model on this Mac, each track cut at pauses | The preview's 4 to 12 second windows; Muse Voice Transcribe 1.0 (fast live text) | On the sample call as two tracks, an M4 Max showed a turn's text a median 0.5 to 0.7 s after its last word and 0.9 s at worst with Parakeet, Granite fast and Qwen3-ASR 1.7B, and 1.3 to 1.4 s with Whisper, against 1.7 to 3.2 s and 3.8 to 5.0 s at worst for windows. Word errors fell too (Qwen English 2.9% vs 8.5%, Whisper Serbian 15.6% vs 24.2%), at no more CPU time. Muse measured 0.74 s on AMI. A streaming recognizer the app links showed words 0.34 s behind the speaker at 4.7% English word error but 43.9% on the Serbian recording. One scripted call per language with synthetic voices. | [Report](transcribe/LiveTurns/results/2026-11-10/REPORT.md) |

## Not adopted

These alternatives were measured against what the app uses and did not replace it. Rejections already noted in the table above, such as Whisper for Serbian, are not repeated here.

| Role | Tried | Compared with | Result | Report |
| --- | --- | --- | --- | --- |
| Memory and retrieval layer | GBrain v0.60.734.0 (PGLite, `query` over MCP), keyword-only and with the same EmbeddingGemma 2 server | LokalBot's Ask retrieval (FTS5, EmbeddingGemma 2, rank fusion) | QMSum, 232 public meetings and 1,576 questions, M4 Max. Meeting R@1 0.280 vs 0.239 and R@4 0.475 vs 0.367 with embeddings; GBrain's keyword-only search beat LokalBot's (R@1 0.253 vs 0.193). GBrain hands over a median 97k characters per question against 1.2k, answers in 255 vs 39 ms at p50 and holds about 1 GB against 50 MB. Explicit corrections and deletions work in both; neither notices a restated contradiction or prefers the later of two conflicting meetings. | [2026-11-17](memory/GBrain/2026-11-17/REPORT.md) |
| Memory writer (personal profile) | Hy-Memory 30B-A3B `Q4_K_M`, LFM2.5 24B-A2B `QAD Q4_0` and Qwen3.5 9B `Q4_K_M` | Qwen3.5 4B `Q4_K_M` (default) | 120 authored English and Serbian cases on a remote CPU host, one greedy pass. Useful memories recalled against unwanted proposals: Qwen 4B 30/52 and 3, Qwen 9B 37/52 and 5, Hy-Memory 52/52 and 76 with 0/44 empty cases correct, LFM2.5 40/52 and 53. Cases and review are assistant-authored; English and Serbian are not pooled. | [2026-10-23](think/MemoryRetention/2026-10-23/REPORT.md) |
| Reading text aloud | Breeze TTS 2 `Q8_0` on audio.cpp | Kokoro 82M, the app's current voice | One listener, not blinded, found Breeze more natural. It took 63.1 vs 27.0 s for a 255-word passage and peaked at 6.4 vs 0.8 GiB. Once loaded, its first audio arrived in 0.84–1.12 s; Kokoro returns only the finished file. Product use needs a separate commercial license. | [2026-09-09](voice/Breeze/2026-09-09/REPORT.md) |
| Transcription and speakers | FunASR: Qwen3-ASR 1.7B on PyTorch with FSMN VAD and CAM++ speakers | The app's Qwen3-ASR with Silero VAD and Pyannote, before Nemotron | On 270 s of AMI meeting audio: 3.2× slower, 31.7% vs 28.3% WER, 43.6% vs 36.6% DER, and a 10.1 vs about 7.0 GiB peak. Its speaker-attributed WER was lower (63.7% vs 66.3%). Word alignment helped both: 53.1% on the app's transcript, 49.8% on FunASR's. | [2026-09-08](transcribe/FunASR/2026-09-08/REPORT.md) |
| Live speaker labels | Muse Voice Transcribe 1.0, realtime `DIARIZATION` (Meta's cloud API) | Nemotron 3 `low` (streaming) and `offline`, local | On the Nemotron study's 8 AMI recordings: 60.4% DER as delivered against 16.5% and 14.6%, mostly false alarm from turns that keep pauses. Cut to reference speech: 21.7% vs 13.9% and 11.8%, with 5.3 vs 3.5 and 1.8 points of speaker confusion. Right speaker count in 5/8. Final text and label arrived 0.74 s after a turn ended (p95 0.83 s). Word accuracy not measured. | [2026-10-27](transcribe/MuseVoiceTranscribe/results/2026-10-27/REPORT.md) |
| Ask or Search for a typed query | Three Laya 0.3.20 classifier checkpoints and their language router | The Swift `AskIntent` rules | On 240 English, Serbian Latin and Serbian Cyrillic queries, the best Laya setup got 71.7% right vs 60.0%, but sent 18.3% of searches to Ask vs 9.2% and failed 4 of 12 existing test cases. Swapping the order of the two options changed 14–38 of 240 answers. The bar was 95% accuracy and at most 2% of searches sent to Ask. | [2026-09-24](search/Laya/results/2026-09-24/REPORT.md) |
| Meeting actions and tool calls | MiniCPM5 2B `Q4_K_M`, with `Q8_0` as a check | Qwen3.5 4B `Q4_K_M` | 7/12 short extraction cases right vs 9/12, at 0.28 vs 0.55 s median; `Q8_0` reached 8/12. It made owner, timestamp and Serbian Cyrillic errors. Tool calls worked (5/6 vs 6/6) with a 42% smaller server footprint. This follows the 2026-09-07 pilot cited above. | [2026-09-10](think/MiniCPM5/2026-09-10/REPORT.md) |
| Meeting actions and extraction | Spark-X2.6-4B `Q4_K_M` | Qwen3.5 4B `Q4_K_M` | Linux CPU screen on a Ryzen 7 9700X at 32K context: 12/12 vs 10/12 short extraction cases and 43/43 vs 41/43 fields at 2.72 vs 2.86 s median, but 5/6 vs 6/6 tool cases — asked to send mail it had no tool for, it searched meetings instead — and 150.08 vs 120.03 s on a ~20K-token input at 7.28 vs 7.18 GiB peak RSS. A pilot for further testing, not a default switch. | [2026-10-20](think/SparkX26/2026-10-20/REPORT.md) |
| Transcription, Whisper ladder | Whisper large-v3 (Argmax) and TheStage turbo S on Core ML + MLX | Whisper large-v3 turbo, the app's Whisper option, on WhisperKit 1.1.0 (the app now pins 1.1.1) | Eight excerpts from two saved meetings, 112.08 s on an M4 Max: full large-v3 took 3.98× as long as the turbo, 45.55 vs 11.45 s. TheStage turbo took 6.48 s, 17.30× vs 9.79× realtime, but word mode shortened two English outputs (23 to 14 words, 40 to 15) and every clip's last word had no end timestamp. Disagreement against the saved Qwen3-ASR text, not true WER: English 9.5% vs 11.7%. Kept the turbo. | [2026-10-08](transcribe/WhisperComparison/results/2026-10-08/REPORT.md) |
| Transcription, small engines | Whistle, native C API | Parakeet Ultra 0.6B on FluidAudio 0.17.5 and Qwen3-ASR 1.7B 8-bit, the app's options | On 44 human-transcribed English clips (810 words, 295 s): 20.25% WER against 8.89% for Parakeet and 7.65% for Qwen, 11.36 points above Parakeet (95% interval 7.42–16.30). Median 31.7 vs 48.0 vs 157.0 ms from a 16.9 MB download against 632 MB and 2.47 GB, and 111.69% WER on the unsupported Serbian probe. Telemetry is on by default; this ran under an enforced network block. | [2026-10-09](transcribe/WhistleComparison/results/2026-10-09/REPORT.md) |

<a id="contribute-hardware-benchmarks"></a>

## Contribute Hardware Benchmarks (M1 / M2 / M3 / Windows / Linux)

Nearly every number above ran on one Apple M4 Max (48 GB). Verified measurements on 8 GB / 16 GB / 24 GB Apple Silicon Macs (M1, M2, M3, M4 base) and Windows or Linux desktops (Vulkan, CUDA, or CPU) are the highest-value community contribution right now. Accepted hardware rows feed the [Local Desktop AI Leaderboard](https://www.lokalbot.com/benchmarks) and calibrate the [Local AI Hardware & RAM Calculator](https://www.lokalbot.com/hardware). Check open [GitHub Issues](https://github.com/stevyhacker/LokalBot/issues) for active hardware benchmark bounties (`$50` per verified M1 / M2 / M3 / Windows / Linux hardware profile when listed).

### Target hardware profiles

| Platform | Target hardware | Priority roles |
| --- | --- | --- |
| macOS (8 GB / 16 GB / 24 GB) | Apple M1, M2, M3, M4 base | Think (`Qwen3.5 4B`), Autocomplete (`Gemma 4 E2B`), ASR (`Qwen3-ASR`) |
| Windows (x64, alpha) | CPU-only, AMD / Intel Vulkan, NVIDIA CUDA | Think (`Qwen3.5 4B`), Autocomplete (`Gemma 4 E2B`) |
| Linux (x86_64, alpha) | CPU-only, AMD / Intel Vulkan, NVIDIA CUDA | Think (`Qwen3.5 4B`), Autocomplete (`Gemma 4 E2B`) |

### 1. Run a reproducible harness

Close heavy background apps and keep the machine plugged in so thermal throttling does not skew numbers. Never commit private recordings, transcripts, or raw model outputs; keep private scratch files in `/tmp` (or `%TEMP%`) and commit only aggregate timings, memory peaks, and hardware specs.

**macOS: meeting summary and action extraction (`SummaryEfficiency`)**

```sh
Scripts/build/fetch-llama.sh
uv run --no-project Benchmarks/think/SummaryEfficiency/run.py \
  --transcript '/absolute/path/to/sample-or-public-transcript.json' \
  --model "$HOME/Library/Application Support/me.dotenv.LokalBot/models/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf" \
  --output /tmp/lokalbot-summary-replay
```

**macOS: inline autocomplete quality and keystroke latency (`Cotyping`)**

```sh
xcodegen generate
xcodebuild build -project LokalBot.xcodeproj -scheme LokalBot \
  -configuration Release -destination 'platform=macOS' \
  -derivedDataPath .build/XcodeDerivedData CODE_SIGNING_ALLOWED=NO
uv run --no-project python -S Benchmarks/autocomplete/Cotyping/quality_replay.py \
  --app .build/XcodeDerivedData/Build/Products/Release/LokalBot.app/Contents/MacOS/LokalBot \
  --model "$HOME/Library/Application Support/me.dotenv.LokalBot/models/Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf" \
  --corpus Benchmarks/autocomplete/Cotyping/quality-cases.json \
  --split all --output /tmp/lokalbot-autocomplete-replay
```

**macOS: `Qwen3-ASR 1.7B` / `0.6B` on `llama.cpp` (`QwenLlamaCpp`)**

Follow [Benchmarks/transcribe/QwenLlamaCpp/README.md](transcribe/QwenLlamaCpp/README.md) to run `./run_backend.sh llama` and `score_backends.py` against public AMI and FLEURS clips.

**Windows & Linux: `llama-bench` throughput and memory check**

Use LokalBot's bundled `llama-server` / `llama-bench` (or matching pinned upstream `llama.cpp` release) against the pinned `Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf` and `Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf` files, recording prefill (`pp512`, `pp4096`), decode (`tg128`), and peak RSS / VRAM:

```sh
llama-bench \
  -m /path/to/Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf \
  -p 512,4096 -n 128 -r 3 -o json
```

### 2. Submit a pull request

1. Put your aggregate report under the matching role folder, for example `Benchmarks/think/SummaryEfficiency/results-YYYY-MM-DD-<chip-ram>.json` or `Benchmarks/autocomplete/Cotyping/results/YYYY-MM-DD-<chip-ram>/REPORT.md`.
2. Record exact machine and build details at the top of the report:
   - Chip / CPU model, GPU model and VRAM (if discrete), total RAM, OS version (plus Linux distro / Mesa or NVIDIA driver version on Linux/Windows)
   - Exact model filename and SHA-256 (`shasum -a 256` or `Get-FileHash`)
   - Exact `llama.cpp` build / LokalBot commit SHA and backend (`Metal`, `Vulkan`, `CUDA`, or `CPU`)
   - Whether the machine was on AC power and ambient/thermal notes if relevant
3. Open a pull request against `master` using [`.github/PULL_REQUEST_TEMPLATE.md`](../.github/PULL_REQUEST_TEMPLATE.md) and link the matching hardware bounty issue if applicable. Do not edit existing M4 Max baseline numbers; add your machine as a separate report file so every row remains reproducible.
