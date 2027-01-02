# 0005. Transcription and speakers

- Status: Accepted
- Date: 2026-11-20

## Context

Transcription turns a meeting's microphone and system tracks, and dictation, into text, labels who spoke, and lets voice memory name speakers across meetings. The Mac app runs Qwen3-ASR on llama.cpp, Whisper, Parakeet and Apple Speech locally, with a CoreML forced aligner, echo cancellation and FluidAudio diarization; the Windows and Linux app runs Qwen3-ASR 1.7B and the fine-tuned Qwen3-ASR 0.6B on the bundled llama.cpp server alongside sherpa-onnx for Parakeet, Whisper, legacy Qwen3-ASR 0.6B, VAD, pyannote diarization and TitaNet voices. Both can send audio to a transcription server the user approves. These decisions were moved here from code comments when the code stopped carrying comments ([ADR 0001](0001-code-carries-no-comments.md)).

## Engines and models

### Peel Listen 1 runs as an optional English recognizer

The three desktop apps use the same pinned INT8 encoder, decoder, joiner and token list with sherpa-onnx's offline transducer and four active beam paths. The decoder emits punctuation and capitalization as separate markers. We apply them to the preceding word and use the original speech regions for timing and speaker labels. Auto-detect assumes English. An explicit language other than English needs a different model.

We split speech at 15 seconds to bound decoder memory and pad inputs shorter than a second with silence for the encoder, keeping the original region times. The Mac command decodes its input files together, so each invocation takes at most four regions. Windows and Linux reuse an in-process recognizer. No model preset or companion transfer protocol changes.

### Qwen3-ASR runs on the bundled llama.cpp server through `/completion`

Both tiers, 1.7B (`LlamaServerRole.qwenASR`) and 0.6B (`LlamaServerRole.qwenASRCompact`), run ggml-org's Q8_0 GGUFs. Against speech-swift's MLX builds on identical windows (Benchmarks/transcribe/QwenLlamaCpp), 1.7B scored AMI WER 17.76% vs 17.80% and Serbian with `sr` and a vocabulary list 12.4% vs 13.4%, about 10–17% slower, in a 2.3 GB server instead of up to 8.5 GB of MLX allocations; 0.6B against MLX 4-bit scored AMI WER 19.47% vs 20.90% (cpWER −0.74), FLEURS 3–4 points and Serbian 11 points better, about 30% slower, in a 1.6 GB server instead of a 2.5 GB process. llama-server's own `/v1/audio/transcriptions` is not used: it puts the language in a user instruction, ignores the system turn and leaves the `language X<asr_text>` prefix in the text. Each window goes to `/completion` with speech-swift's prompt instead, token for token.

Where: `LokalBot/Engines/QwenLlamaASR.swift` (`QwenLlamaASR`), `LinuxWindows/crates/lokalbot-ai/src/qwen_asr.rs` (`QwenAsrClient`), `LinuxWindows/crates/lokalbot-speech/src/models.rs` (`LlamaWeights`).

### Windows and Linux run Qwen3-ASR 1.7B and LokalBot v1 0.6B on llama.cpp while preserving legacy sherpa-onnx 0.6B

On Windows and Linux, `qwen3-asr-1.7b-lokalbot-v5`, `qwen3-asr-1.7b-lokalbot-v3`, `qwen3-asr-0.6b-lokalbot-v1` and stock `qwen3-asr-1.7b` run the same pinned Hugging Face Q8_0 GGUF + mmproj pairs as macOS on `Role::QwenAsr` (port 17877, 120 s idle timeout, `LLAMA_MEDIA_MARKER=<__media__>`, `--cache-ram 0`, `--ubatch-size 2048`). GPU backends (Vulkan and CUDA) launch with `--parallel 3` and `-c 6144` (matching the RX 6600 XT Vulkan measurement below), while CPU launches drop to `--parallel 1` and `-c 2048` so CPU-only machines do not thrash across parallel slots. Legacy `qwen3-asr-0.6b` stays backed by its existing `sherpa-onnx` archive so already-installed copies keep working without a forced re-download, while `DefaultModelUpgradeOffer` offers existing users a one-click upgrade to the fine-tuned `llama.cpp` defaults.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Role::QwenAsr`), `LinuxWindows/crates/lokalbot-ai/src/qwen_asr.rs`, `LinuxWindows/crates/lokalbot-speech/src/models.rs`, `LinuxWindows/crates/lokalbot-engine/src/speech.rs`.

### The llama.cpp server gets a fixed media marker, three parallel slots and no host prompt cache

llama.cpp randomizes its media marker per process unless it is set, and the prompt must contain the server's marker exactly once. The default 8 GiB host prompt cache grew the benchmark server to 14 GB. Qwen3-ASR requests always send `cache_prompt: false`, because enabling prompt caching across parallel multimodal slots corrupted KV reuse in llama.cpp b12774 and raised Serbian WER from 27.1% to 51-72%; with prompt caching off, `--cache-ram 0` avoids reserving unused host RAM. The server runs with `--parallel 3 --ubatch-size 2048` and `-c 6144` (2,048 tokens per slot), and `QwenLlamaASR.boundedContext` caps the system vocabulary text to the per-slot byte budget remaining after the 512-token audio ceiling, template overhead, and window output limit so oversized manual vocabularies cannot overflow a slot. `SpanTranscription.segments(maxConcurrent:)` reads spans sequentially from `SpanAudioReader` while keeping at most three decode requests in flight and returning segments in span order. Measured on the bundled EN/SR/DE sample tracks (35 spans, 672.1 s of audio), three parallel slots cut wall time from 20.86 s (32.21x RT) to 12.12 s (55.44x RT, 1.72x faster) on Apple M4 Max Metal with identical 13.63% WER, and from 39.27 s (17.12x RT) to 22.16 s (30.33x RT, 1.77x faster) on RX 6600 XT Vulkan with 13.63% vs 13.44% overall WER (+384 MiB GPU KV/compute, -256 MiB host prompt cache).

Where: `LokalBot/Engines/QwenLlamaASR.swift` (`QwenLlamaASR.mediaMarker`, `QwenLlamaASR.maxConcurrentWindows`, `QwenLlamaASR.contextTokens`, `QwenLlamaASR.serverArguments`), `LokalBot/Engines/SpeechActivitySpans.swift` (`SpanTranscription.segments`), `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.transcribe`).

### Pinned models load only reviewed, immutable files

The MLX loader discovers safetensors by extension, so an unreviewed leftover shard in a pinned snapshot is rejected instead of silently joining the pinned weights. WhisperKit searches a nested Hub cache before the model folder and can populate it on a tokenizer parse failure; that mutable fallback is never accepted as the configured pinned tokenizer. The Nemotron diarizer uses the v2 CoreML export, which fixes ANE compilation on M3 and keeps the GA checkpoint weights, from an immutable, integrity-checked cache rather than the upstream downloader's mutable `main` revision.

Where: `LokalBot/Engines/PinnedSpeechModels.swift` (`PinnedModelSnapshot.validateDiscoveredFiles`), `LokalBot/Engines/TranscriptionEngine.swift` (`WhisperEngine.performPreparation`), `LokalBot/Services/Transcription/NemotronDiarizationModels.swift` (`NemotronDiarizationModels`).

### Sherpa speech models pin immutable `csukuangfj` Hugging Face revisions

`k2-fsa/sherpa-onnx` publishes release archives under floating GitHub release tags (`asr-models`, `speaker-segmentation-models`, `speaker-recongition-models`, `tts-models`) and replaces assets in place when re-exporting. Upstream overwrote Parakeet v3 and v2 on 2026-11-07, overwrote Parakeet v3 again on 2026-12-14, and on 2026-12-25 replaced both Parakeet archives with `--external-data` split graphs (`encoder.int8.onnx` + external weights), breaking every shipped binary's SHA-256 check each time.

To stop upstream re-exports from breaking shipped builds, all eight sherpa-onnx speech models that have clean per-file repos under `csukuangfj` (and `csukuangfj2` for legacy Qwen3-ASR 0.6B) pin immutable 40-character Hugging Face commit revisions and per-file byte counts and SHA-256 digests instead of floating GitHub release tarballs: `parakeet-v3` (pinned to the verified 2026-12-14 commit `47ae16ffe8296c615b38407145d645adf5f9e8c0`), `parakeet-v2` (pinned to the verified 2026-11-07 commit `84b478d541cdbf0c296a7ab5f1e20a6f8f998114`), `whisper-large-v3-turbo`, legacy `qwen3-asr-0.6b`, `sense-voice`, `gigaam-russian`, `pyannote-segmentation-3.0`, and `speaker-titanet-small`. Both macOS (`OnnxTranscriptionEngine` for SenseVoice and GigaAM) and Windows/Linux (`lokalbot-speech`) pin the exact same Hugging Face commit URLs and digests, which also enables HF-Mirror / ModelScope routing through `ModelDownloadRouting` and `download_source`.

Two models remain on `k2-fsa/sherpa-onnx` GitHub Releases and continue to be monitored nightly by `Scripts/ci/check-model-pins.py`: `silero-vad` (the verified 643 KB 16 kHz-only export is not published in `csukuangfj/vad`) and `kokoro-82m` (`csukuangfj/kokoro-multi-lang-v1_0` stores 378 loose files including 355 inside `espeak-ng-data/`, making per-file HTTP downloads slow and prone to rate limits). On 2026-12-26 upstream refreshed `kokoro-multi-lang-v1_0.tar.bz2`; every extracted file matches `csukuangfj/kokoro-multi-lang-v1_0` commit `8da34122463e59320677a45b8b86ff182ba07c82`, with 376 of 377 files (`model.onnx`, `voices.bin`, `tokens.txt`, `lexicon-us-en.txt`, and `espeak-ng-data/`) byte-identical to the prior revision and only `lexicon-zh.txt` updated (+41 entries and Mandarin IPA fixes), verified by live `sherpa-onnx` synthesis. Every previously verified GitHub archive SHA-256 stays accepted in `earlier_archives` (Windows/Linux) and `legacyArchiveSHA256` (macOS) so existing installations keep working without re-downloading.

Where: `LinuxWindows/crates/lokalbot-speech/src/models.rs` (`HuggingFaceFiles`, `earlier_archives`), `LokalBot/Engines/OnnxTranscriptionEngine.swift` (`PinnedFile`, `legacyArchiveSHA256`), `LokalBot/Engines/KokoroSpeechEngine.swift`, `Scripts/ci/check-model-pins.py`.

### Desktop TinyASR uses an opt-in CPU engine with per-pack routing

TinyASR (`dkaraush/tinyasr`, rev `39021c5372df3d311c9968583c60331e03ab097b`, API v10) ships 37 regional INT4 packs (`31-39 MB` gzipped each) plus `tinylid.bin.gz` and `silero_vad.onnx.gz`, all pinned by commit SHA and SHA-256 on `TelegramMessenger/TinyASR` (`7a22af6ecb5b28aab96afb92be6b528b079a4d7d`). In `Benchmarks/transcribe/TinyASR/2026-12-27/REPORT.md`, the `35.1 MiB` South Slavic pack scored `8.39%` pooled WER across all six full South Slavic FLEURS splits (`4,997` clips) against `15.72%` for `Qwen3-ASR-1.7B-LokalBot-v5`, Ukrainian scored `6.59%` (`750` clips), CPU throughput hit `127.7x` real time on 4 threads in `160 MiB` peak RSS, and silence hallucination was `0/74`. It stays opt-in while `Qwen3-ASR-1.7B-LokalBot-v5` remains the default because English AMI IHM/SDM WER (`14.38%` / `37.39%`) and long English dictation (`7.54%`) trail Qwen3-ASR and Cohere 2 Nano, and TinyASR v10 enforces one language per decode (no mid-meeting code-switching).

Routing and runtime choices verified in the benchmark:
- English always routes to `en-ru-uk.tzf`, never `en-es-it-pt.tzf` (`+6.36 pp` worse on AMI IHM and `+9.92 pp` worse on AMI SDM).
- Montenegrin (`cnr`) and `bcms` route to `bs` (`9.62%` WER, `88.4%` Ijekavica preserved) instead of `sr_latn` (which rewrote `89.9%` of Montenegrin Ijekavica into Ekavica); Serbian (`sr`) routes to `sr_latn` (`6.48%` WER, `0.00%` Cyrillic) and explicit `sr-Cyrl` routes to `sr`; Ukrainian (`uk`) routes to `uk` in `en-ru-uk.tzf` (`6.59%` WER).
- Automatic language detection runs `tinylid` once per track over up to 30 s of VAD speech, restricted to languages present in installed packs, avoiding the `15-41%` error rate of per-clip detection on short segments.
- Upstream `tinyasr` is linked unmodified without lowering Silero VAD thresholds: a five-point ablation down to full VAD bypass (`0.00/0.00`) still left `39/200` empty AMI SDM clips (`-1.41 pp` SDM, `+0.08 pp` worse IHM), showing the far-field gap lives in the acoustic model rather than VAD.
- TinyASR emits monotonic word timestamps natively, so macOS runs it in `.alignedWords` mode with `providesWordTimings = true` and `allowsForcedAlignment = false` (no 1.1 GB forced aligner), and Linux/Windows attribute speakers directly from those word times. Punctuation-only tokens (such as end-of-turn `...`) attach to the preceding word so word-start matching never drops a segment.
- macOS uses the `lokalbot-tinyasr-ffi` XCFramework. Linux and Windows use `lokalbot-speech` directly. Companion uses the independent pin below.

Where: `LinuxWindows/crates/lokalbot-tinyasr-ffi/src/lib.rs`, `LinuxWindows/crates/lokalbot-speech/src/tinyasr_catalog.rs`, `LinuxWindows/crates/lokalbot-speech/src/tinyasr_engine.rs`, `LokalBot/Engines/TinyASREngine.swift`, `Scripts/build/build-tinyasr-xcframework.sh`.

### Parakeet decodes a span again when its search stops early

Parakeet's greedy TDT search occasionally stops emitting part-way through a span (seen on real spans, fixed by moving the start by a few hundred ms). When the words end well before the audio does, the span is decoded again behind a little silence and the fuller result is kept.

Where: `LinuxWindows/crates/lokalbot-speech/src/asr.rs` (`Asr.decode`).

### Spans shorter than one hop are padded with silence for Qwen

Qwen's mel front end drops the final STFT frame, so fewer than one 160-sample hop (10 ms at 16 kHz) produces zero encoder frames, and speaker boundaries and VAD or split tails can be that short: a 30 s + 11-sample WAV crashed when its final split had no features and `Qwen3AudioEncoder` stacked an empty array. Only the model input is padded; all recorded samples and the original span timestamps are kept, and empty windows stay empty and are skipped by `SpanTranscription` before inference.

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.samplesForInference`), `LokalBotTests/Engines/QwenASREngineTests.swift` (`testSubFrameAudioRetainsSamplesAndProducesEncoderFrames`).

### onnxruntime thread counts are capped

onnxruntime slows down past a few threads: on Linux 4–8 threads were fastest and 16 slower; on Windows (i5-13400F) Qwen3-ASR was fastest at 4 and took 4× longer at 16. Requested thread counts are capped accordingly.

Where: `LinuxWindows/crates/lokalbot-speech/src/transcriber.rs` (`effective_threads`).

### Model setup is single-flight

Swift actors are reentrant at every `await`, so a `guard model == nil` does not stop two callers from downloading or loading the same model concurrently. `AsyncSingleFlight` coalesces overlapping setup calls.

Where: `LokalBot/Engines/TranscriptionEngine.swift` (`AsyncSingleFlight`).

### An urgent speech call is counted only once it holds the model

While the call waits for a pass to give up another model, that pass must not wait for the call, so the call is counted only once its model is in hand.

Where: `LinuxWindows/crates/lokalbot-engine/src/speech.rs` (`SpeechCache::with`).

### A FunASR process's exit is never awaited on the launching thread's run loop

Each `await` in `runBatch` may resume on another thread. While the exit wait depended on the launching thread's run loop, a few dozen runs were enough to strand one forever.

Where: `LokalBotTests/Engines/FunASRNanoRuntimeTests.swift` (`testRepeatedRunsAllReturn`).

### Audio is read one span at a time

`SpanAudioReader` decodes 16 kHz mono Float32 windows straight from the file as each span is needed. Decoding a whole track up front held about 230 MB of samples per recorded hour per track before every speech span was copied out; reading per span keeps at most one span (seconds of audio, a few MB) resident while the ASR model works. It wraps an `AVAudioFile` and is not `Sendable`, so it is created inside the actor-isolated transcribe call and spans are read in order, since reads seek forward only.

Where: `LokalBot/Engines/SpanAudioReader.swift` (`SpanAudioReader`).

### Speaker regions share one open track

Opening an AAC track costs time in proportion to its length, and a diarized track is cut into hundreds of regions, so opening it once per region grew quadratically. `RegionAudioExtractor` is an actor that owns one `SpanAudioReader` for the whole job, because the reader is not `Sendable`. It opens the track at the first region that has speech. Each region is still cut in a detached utility task that calls the actor: calling it straight from the main actor raised the work's priority and changed about 0.05% of the 16-bit samples by one step, for a reason not found. A track replaced or removed while the job runs is read to the end as it was when opened: the speaker turns were computed from that recording, and deleting a meeting cancels its job before the files go.

Where: `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`RegionAudioExtractor`).

### A converted window keeps exactly the source duration

Draining `AVAudioConverter` can emit filter-tail samples beyond the source window (480,011 samples for a 30 s, 48 kHz window). Draining continues, but only the source duration is kept, so the tail cannot lengthen a speaker region or become a tiny extra ASR span.

Where: `LokalBot/Engines/SpanAudioReader.swift` (`SpanAudioReader.convert`).

### The port trims AAC encoder priming itself

Meeting tracks in any format the library selects are read as the 16 kHz mono stream the port's own WAV tracks give; a library recorded on macOS keeps AAC in `mic.m4a`/`system.m4a`, and FLAC reads the same way. Symphonia decodes them but does not trim the priming an AAC encoder adds, so the port trims it from the MP4's edit list or the `iTunSMPB` tag AVFoundation writes, as AVFoundation does on macOS, and transcript times line up with the audio on both platforms.

Where: `LinuxWindows/crates/lokalbot-audio/src/decode.rs`.

### Checkpoints are trusted only on a crash resume of the same setup

A fresh enqueue means "transcribe with today's settings", and checkpoints from an earlier failed attempt may come from a different model, so only a crash resume trusts them. Partial transcripts are invalidated when the diarization model, its weights or the turn policy change.

Where: `LokalBot/Services/Meetings/ProcessingPipeline.swift` (`ProcessingPipeline.process`), `LokalBot/Models/Speakers/DiarizationModel.swift` (`DiarizationModel.checkpointIdentity`).

## Languages

### A language the model can't write is refused, not replaced

The language is checked before reading audio or falling back to detection: a saved Ukrainian choice survives model switches, but a model without it must not silently transcribe in another language. Qwen cannot be told to write Ukrainian and Whisper can, so dictation's stand-in is a downloaded model that fits the language.

Where: `LinuxWindows/crates/lokalbot-speech/src/language.rs` (`validate_language`), `LokalBotTests/Dictation/DictationTranscriptionFallbackTests.swift` (`testTheStandInIsADownloadedModelThatFitsTheLanguage`).

### Serbian is named explicitly to Qwen

Serbian is not on Qwen3-ASR's list, but naming it explicitly measured 14.1% against 17.1% WER on 1.7B and 44.3% against 54.2% on 0.6B, where auto-detection reads it as Croatian (Benchmarks/transcribe/QwenSpanLength). The port does the same on the Mac's measurement.

Where: `LokalBot/Models/Transcription/LanguageCode.swift` (`LanguageCode.transcriptionSupported`), `LinuxWindows/crates/lokalbot-speech/src/asr.rs` (`qwen_language_name`).

### A track's language is voted over its segments by text length

Apple's recognizer judges a long string mostly by its opening, so classifying the joined transcript let one misdetected first window decide a whole track (Benchmarks/transcribe/QwenSpanLength, language section).

Where: `LokalBot/Engines/TranscriptLanguageVote.swift` (`TranscriptLanguageVote`).

### On auto, a track is pinned when one language holds 80% of its text, and a single window never is

With the language on auto, a track is pinned to a supported language that holds at least `minimumShare` (80%) of its text. Mixed-language tracks stay on per-window detection: a 50/50 English–German track votes up to 66% German by text length (Benchmarks/transcribe/QwenSpanLength). A single window's only vote is its own decode, so decoding it again in that language corrects nothing; short dictations are one window, and pinning them doubled their decode time.

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.pinnedLanguage`).

### The first language vote decodes a 12-span sample

Per-window auto-detection misfires on short or accented speech, so a track in one language decodes better pinned to it, and voting on a sample instead of the whole track lets most tracks decode once rather than twice. In Benchmarks/transcribe/QwenLanguageSample, whole AMI meetings and the owner's English and Serbian meetings voted 99–100% one language on any sample of 4 to 16 spans. On code-switched FLEURS tracks the old path left on auto, random samples (one span per group) pinned 4.3% of the time with 8 spans and 2.9% with 12, and 12 costs about 4% of the old decode time more than 8 on long tracks.

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.languageSampleSize`).

### A sample pins the track only at a 90% share

Below it, the track decodes as before sampling: everything on auto, then the whole-track vote at 80%. A sample estimates the share coarsely: at 80%, the sample of a track the whole-track vote left on auto (four Serbian utterances to one English, 79.8%) pinned it; at 85%, random 12-span samples still pinned it 39% of the time, at 90% 23%, and tracks 73% or less in one language almost never. Tracks in one language vote 99–100%, so the stricter share costs them nothing.

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.sampleShare`).

### Serbian, Croatian, Bosnian and Montenegrin vote together and pin to Croatian

To a speech model they are one language. Apple's recognizer reads all of them in Latin script as Croatian (Benchmarks/transcribe/DualASR) and Serbian Cyrillic as Kazakh, with full confidence, or Ukrainian, so Cyrillic text with ђ or ћ (letters only Serbian writes; Macedonian has ѓ and ќ in their place) and none that only another Cyrillic language writes votes Serbian, and the family votes together as Croatian. Croatian is not on Qwen's model card, so these tracks used to stay on auto and slip window by window into Macedonian, Russian or Chinese, with lines in Chinese, Japanese or Hindi script. Pinned to `hr`, Benchmarks/transcribe/DualASR measured 0.1% non-Latin letters, Croatian 24.8% WER against 26.8% on auto and the Montenegrin meeting 38.5% against 38.3%, while `sr` read Serbian better (14.5% against 17.3%) but wrote half of everything in Cyrillic.

Where: `LokalBot/Engines/TranscriptLanguageVote.swift` (`TranscriptLanguageVote.serbianCroatianAliases`), `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.pinnedLanguage`), `LokalBot/Models/Transcription/SerbianLatinScript.swift` (`SerbianLatinScript.isSerbianCyrillic`), `LokalBotTests/Engines/LanguageVoteTests.swift` (`testSerbianCroatianAndBosnianTracksPinToCroatianInEitherScript`), `LokalBotTests/Models/Transcription/SerbianLatinScriptTests.swift` (`SerbianLatinScript.isSerbianCyrillic`).

### Serbian-family meeting transcripts are kept in Latin script

Speech models drift between the two scripts mid-meeting: Qwen3-ASR pinned to Serbian writes about half its windows in Cyrillic, and on auto-detect it slips into Macedonian or Russian spellings of Serbian words. A transcript that switches script line by line is hard to read and to search, so it is kept in Latin script, the script LokalBot's own Serbian interface uses.

Where: `LokalBot/Models/Transcription/SerbianLatinScript.swift` (`SerbianLatinScript`).

### Short windows decode in the track's settled language

Decoding a few seconds at a time, auto-detection drifts into other languages and scripts, so the aligned-word path keeps the track's own language. On auto, a track the aligner cannot time falls back to speaker regions, which are too short to detect the language again (Qwen reads breaths and short replies in them as Chinese, Japanese or Russian), so they decode in the language the whole track settled on.

Where: `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber.alignedWordTranscript`), `LokalBotTests/Services/Transcription/WordAttributionTests.swift` (`testRegionsFallbackDecodesInTheLanguageTheTrackSettledOn`).

### Apple Speech locales are resolved over sorted lists

Apple's `supportedLocales` and `supportedLocale(equivalentTo:)` iterate an unordered set and can return arbitrary regional variants (such as `en_IN` or `en_ZA` for `"en"`). Resolving over sorted locale lists keeps the `SpeechAnalyzer` locale and module selection deterministic across runs and matches LokalBot's language picker.

Where: `LokalBot/Models/Transcription/AppleSpeechLocaleResolver.swift` (`AppleSpeechLocaleResolver`).

## Speaker attribution

### Qwen3-ASR transcribes whole tracks and attributes forced-aligned words

Both Qwen tiers transcribe the whole track, then each forced-aligned word goes to the speaker active at that moment. In Benchmarks/transcribe/QwenSpanLength, speaker regions cost 3.0 and 2.8 points of meeting WER on 1.7B and 0.6B, and 9.0 points of AMI WER on 0.6B, which outweighs the aligner being larger than the compact model.

Where: `LokalBot/Engines/TranscriptionEngine.swift` (`SpeakerAttributionStrategy.alignedWords`), `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.speakerAttribution`).

### Word timings come from speech-swift's CoreML Qwen3 forced aligner

The CoreML export replaced the MLX 4-bit aligner after attributing as well on identical text (AMI cpWER −0.10, −0.58…+0.36) at about a quarter of the memory (0.9 GB against 3.5–4.1 GB peak footprint; Benchmarks/transcribe/QwenSpanLength/results/2026-11-15). Its shapes are fixed: at most 30 s of audio, and one 768-token pass that holds the prompt, 13 audio tokens a second, and each word with two timestamp slots. Only compiled bundles ship, because an `.mlpackage` would compile on every load.

Where: `LokalBot/Engines/QwenWordAligner.swift` (`QwenWordAligner`), `LokalBotTests/Services/Transcription/WordAttributionTests.swift` (`testAlignerLanguagesAndPinnedSnapshot`).

### Cohere Transcribe 2 Nano uses v3 + v5_int8 and native CoreML word timestamps without Qwen's forced aligner

FluidAudio 0.18.8 ships `cohere_encoder_v3` (fixing the Neural Engine fp16 `pow` RMSNorm bug from #1242 and exposing alignment block states), `cohere_cross_kv` + `cohere_decoder_cache_external_v5_int8` (76 MB INT8 decoder), and `cohere_alignment_head` (54 MB FP32 CTC/boundary head) in 509.9 MB total. On Apple M4 Max (`Benchmarks/transcribe/CohereTranscribe2/2026-12-20/REPORT.md`), the CoreML `q8 + v5_int8` build matched Colab PyTorch `fp16` accuracy within 0.00–0.11 pp across AMI-400 and Guard EN/DE/FR/ES while running at 61.3× RT on the core suite (96.3× RT on long English), adding 12 ms per clip for word timestamps with zero monotonicity or bounds failures across supported languages. `CohereEngine.transcribe2Nano` therefore runs in `.alignedWords` mode with `providesWordTimings = true` and `allowsForcedAlignment = false`, so diarized meetings split speakers word by word without downloading or running the 1.1 GB Qwen aligner, and preparation removes superseded `cohere_encoder.mlmodelc` and `cohere_decoder_cache_external_v3.mlmodelc` bundles after verifying the upgraded snapshot. `Qwen3-ASR-1.7B-LokalBot-v5` (succeeding `v3`) remains the default because Cohere Transcribe 2 is restricted to 14 languages (94%+ WER on Serbian), drops English sentences in inter-sentential `EN+DE` windows, and accepts no custom vocabulary prompt.

Where: `LokalBot/Engines/TranscriptionEngine.swift` (`CohereEngine`), `LokalBot/Engines/TranscriptionModelStore.swift` (`TranscriptionModelStore.isDownloaded`), `LokalBot/Resources/ModelAssets/pinned-speech-models.json` (`cohere2Nano`), `LokalBotTests/Engines/Cohere2NanoTests.swift`.

### Each aligner pass runs in its own autorelease pool

Each CoreML pass returns about 12 MB of autoreleased `MLMultiArray`s, mostly logits, and a track aligns in one task; without a pool per pass they piled up, and the footprint grew from 0.8 GB to 4.6 GB over 101 minutes of audio. An opt-in hardware test checks that many passes over segments of different lengths keep the footprint flat.

Where: `LokalBot/Engines/QwenWordAligner.swift` (`QwenWordAligner.align`), `LokalBotTests/Services/Transcription/WordAttributionTests.swift` (`testCachedAlignerKeepsFootprintFlatAcrossSegments`).

### Decode windows merge to 30 s for 1.7B and stay at 15 s for 0.6B

Word-attribution windows are VAD spans merged across short pauses, and each is one forced-aligner segment. 1.7B gains from long windows, but the CoreML aligner takes at most 30 s, so it merges to 30 s rather than the 60 s it used with the MLX aligner; on AMI the two were within noise. 0.6B decoded long windows 5–10× slower for a small gain, so it stays at 15 s (Benchmarks/transcribe/QwenSpanLength).

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.wordAttributionWindows`), `LokalBotTests/Services/Transcription/WordAttributionTests.swift` (`testQwenTiersAttributeAlignedWordsWithTheirMeasuredWindows`).

### A word within 1 s of a speaker turn takes that speaker

Diarizer turn edges and aligner word edges disagree by a few hundred milliseconds; on AMI a 1 s tolerance gave 34.5% cpWER against 51.1% for a strict midpoint rule (Benchmarks/transcribe/QwenSpanLength).

Where: `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber.wordGapTolerance`).

### Without word timings, diarization cuts the audio before recognition

The track is cut at every turn boundary before ASR, so text is never divided proportionally across speakers and overlapping voices never inherit a majority label. The microphone gives `local`, `local N` and `local unclear`; system audio gives `them`, `them N` and `them unclear`. In the port a server that times words is the exception: its clips span turns, and `attribute_words` splits its text at the words where the speaker changes.

Where: `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber`), `LinuxWindows/crates/lokalbot-speech/src/attribution.rs`.

### Loops over a transcript read speaker names from one roster

An unnamed speaker's label depends on the attribution of every segment it has, so looking up one name scans the whole transcript, and doing that per segment is quadratic. A loop takes the roster once and passes it to the lookup. The roster is a local value that is never stored, so a rename cannot leave it stale.

Where: `LokalBot/Models/Transcription/Transcript.swift` (`Transcript.displaySpeaker(for:roster:)`), `LinuxWindows/crates/lokalbot-core/src/model/transcript.rs` (`Transcript::speaker_name_in`).

### Diarization allows one speaker at a time

Each transcript word must have one owner, and FluidAudio 0.18.2 changed the community default to keep overlaps.

Where: `LokalBot/Services/Transcription/NeuralDiarizationEngine.swift` (`NeuralDiarizationEngine.configuration`).

### TitaNet-small clusters at a 0.7–0.8 threshold

A lower threshold keeps more voices apart. 0.7–0.8 separated 2 and 4 synthetic voices correctly, where 0.5 split one voice in two.

Where: `LinuxWindows/crates/lokalbot-speech/src/diarize.rs` (`CLUSTER_THRESHOLD`).

### Slivers too short for an engine are skipped, not failed

Turn boundaries leave slivers shorter than some engines accept: Parakeet rejects audio under 0.3 s, and OpenAI rejects audio under 0.1 s, which holds no words. Losing one sliver is far better than failing the track, and with it the whole meeting, so a failing sliver is skipped, and the port does not send a server any clip under 0.1 s.

Where: `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber.attributedTranscript`), `LinuxWindows/crates/lokalbot-speech/src/transcriber.rs` (`SERVER_MINIMUM_SAMPLES`).

## Echo and speaker bleed

### Echo is removed only from the copy the models hear

The Mac writes a 16 kHz mono echo-cancelled sidecar of the microphone track for the ASR engines, which resample to exactly that anyway; the original `mic.m4a` is never touched and stays the recording the user plays back. Working on the recorded files rather than in the capture path costs a codec generation, since both tracks are AAC by then, but meetings already in the library can be cleaned by re-running transcription, which a capture-time canceller never could. In the port, mic frames whose energy is explained by the system signal, delayed the few tens of milliseconds the bleed takes, are attenuated by 30 dB in the models' copy, like the residual suppressor in the Mac's `EchoCanceller`, and nothing is gated unless the two envelopes show a clear, consistent bleed.

Where: `LokalBot/Services/Audio/EchoCancelledTrack.swift` (`EchoCancelledTrack`), `LinuxWindows/crates/lokalbot-speech/src/bleed_gate.rs`.

### The Mac cancels echo with an adaptive NLMS filter fed by the system track

LokalBot records the raw input device, so the meeting app's own echo cancellation never touches the mic track: with the user on speakers, the remote voice comes back through the room into the microphone and is transcribed a second time as the user. On a real 49-minute call the user's voice sat only 8.2 dB above that echo, enough for VAD and ASR to treat it as a second speaker, and a quarter of the mic transcript was the other side repeated back. The system-audio process tap gives the signal the echo was made from, so an adaptive FIR filter learns the path from the speakers through the room into the microphone, and what it does not predict is the user. It is normalized LMS rather than a fixed filter because the path moves: the two capture clocks drift (10 ms over 45 minutes) and the room changes whenever the laptop moves.

Where: `LokalBot/Services/Audio/EchoCanceller.swift` (`EchoCanceller`).

### The reference is aligned by loudness-envelope correlation first

The two tracks come through different Core Audio paths with their own buffering, and the sound also travels from the speakers to the mic: on a real call the microphone ran about 146 ms behind. An adaptive filter can only look backwards, so the reference is shifted into rough alignment first. Loudness envelopes are correlated rather than waveforms because the bulk delay is a property of the energy contour, which survives AAC encoding and room colouring, and 10 ms frames make the search cheap enough to run on probes from across the whole track.

Where: `LokalBot/Services/Audio/EchoCanceller.swift` (`EchoDelayEstimator`).

### Filter adaptation freezes during double-talk

A microphone louder than the reference could explain is the user talking, and a filter left adapting would learn to cancel them. A first attempt without this guard diverged to -17 dB.

Where: `LokalBot/Services/Audio/EchoCanceller.swift` (`EchoCanceller.Configuration.doubleTalkMargin`).

### Echo-only frames are pushed down, not gated to silence or filled with comfort noise

Subtraction alone leaves the echo about 13 dB down, which speech models still transcribe, so frames that were nothing but echo go down to -30 dB on the Mac and to the noise floor in the port. On a real meeting, gating them to digital silence made ASR hallucinate more (40 invented English segments against 27), because the abrupt edges read as speech onsets and the release clipped real word beginnings. Comfort noise at the room's own floor cut the residual echo further but masked quiet speech, costing a third of the user's real words.

Where: `LokalBot/Services/Audio/EchoCanceller.swift` (`EchoCanceller.Configuration`), `LinuxWindows/crates/lokalbot-speech/src/echo.rs` (`EchoCanceller.suppress_residual`).

### An echo-cancelled track is used only with a clear return-loss margin

Voice Isolation produced only 2.6–3.1 dB of echo return loss on the recordings used to validate this stage, while Standard mode produced at least 12.9 dB. The accepted minimum keeps a deliberate gap between those ranges: a marginal result is more safely transcribed from the untouched microphone track.

Where: `LokalBot/Services/Audio/EchoCancelledTrack.swift` (`EchoCancelledTrack.minimumAcceptedEchoReturnLossDB`).

### Words alone never delete microphone text as echo

A genuine repetition can have identical words and timing. The Mac removes a microphone segment only when a complete, precisely timed remote segment carries the same utterance at the same time: overlap cannot locate a phrase inside a long ASR block, and trimming text without word timestamps would leave the surviving words on false timestamps, so an ambiguous segment survives unchanged and the raw system track stays the clean source. Waveform evidence is a narrow fallback for near-identical digital echoes, with normal room echo left to echo cancellation; in the port words alone only mark uncertainty, and removing a row also takes waveform evidence that the speech crate measures from the tracks.

Where: `LokalBot/Models/Speakers/SpeakerBleedFilter.swift` (`SpeakerBleedFilter`), `LokalBot/Services/Audio/EchoWaveformEvidence.swift` (`EchoWaveformEvidence`), `LinuxWindows/crates/lokalbot-core/src/speaker_bleed.rs`, `LinuxWindows/crates/lokalbot-speech/src/echo_evidence.rs`.

### Suspected echo withholds the microphone's identity instead of deleting text

Microphone segments that mostly repeat simultaneous remote speech need no exact span or token equality and never lose text: callers only withhold the microphone's default identity, so a remote participant's words cannot become the user's evidence. In the notes view, mixed voices and suspected echo cannot outvote the speaker.

Where: `LokalBot/Models/Speakers/SpeakerBleedFilter.swift` (`SpeakerBleedFilter.nearDuplicateEchoIndices`), `LinuxWindows/crates/lokalbot-ai/src/notes/view.rs` (`View::new`).

## Vocabulary, silence and hallucinations

### The vocabulary prompt reads only local, name-level sources

Speech models that take a vocabulary prompt (Whisper, Qwen and Granite 5) are offered names and terms already in the library: calendar attendee display names (never addresses or names derived from addresses), speaker names the user applied in related meetings, project names (Dream projects on the Mac; pinned overnight-review projects and tracked projects in the port) and distinctive meeting-title terms. Speaker evidence, suggestions and voice-profile links are not read.

Where: `LokalBot/Models/Transcription/TranscriptionVocabulary.swift` (`TranscriptionVocabulary`), `LinuxWindows/crates/lokalbot-core/src/vocabulary.rs`.

### Only projects the person pinned become vocabulary

Unpinned Dream projects are model labels, often built from earlier mishearings ("Ave vault accounting and compliance"); as speech-model vocabulary they biased the next transcript toward the same errors. The port reads the pins from `memory/memory.json`.

Where: `LokalBot/Models/Transcription/TranscriptionVocabulary.swift` (`TranscriptionVocabulary.endorsedProjectNames`), `LinuxWindows/crates/lokalbot-core/src/vocabulary.rs` (`endorsed_project_names`).

### Generic title words and placeholder speaker labels stay out of the vocabulary

Department and format words still relate a series' meetings ("Product standup") but are ordinary words a speech model spells on its own; as vocabulary, "Product" came back in prompt-echo rows. Placeholder labels ("Them 6", "Speaker unclear", "Local speaker") and collective words carry no spelling value, and fed to a recognizer a label came back as transcript rows on silent spans.

Where: `LinuxWindows/crates/lokalbot-core/src/vocabulary.rs` (`COMMON_TITLE_WORDS`, `is_placeholder_name`).

### Words imported from Wispr Flow join the person's own vocabulary within the automatic list's budget

An import from Wispr Flow's `flow.sqlite` adds its dictionary to the person's own vocabulary. Snippets, which are text expansions that can hold addresses or signatures, and deleted entries never come in; an entry with a replacement but no snippet flag counts as a snippet; a replacement contributes its replacement only when that is a term of at most four words. One-word everyday English words stay out for the same echo reason as generic title words, words already listed are skipped, and at most 40 words and 480 characters come in, starred and most used first. The database opens like other apps' databases ([ADR 0006](0006-meetings-and-notes.md)) and only its `Dictionary` table is read. Tested with Wispr Flow 1.6.1483, whose schema runs through migration `20261106120000-add-meetings-live-captured-ms`.

Where: `LokalBot/CLISupport/MeetingImport/WisprFlowLibrary.swift` (`WisprFlowLibrary.dictionary`), `LokalBot/Models/Transcription/WisprVocabularyImport.swift` (`WisprVocabularyImport.plan`), `LokalBot/Views/ModelSetup/ModelSupportingSettings.swift` (`ModelTranscriptionOptionsSheet`), `LokalBotTests/CLISupport/MeetingImport/WisprFlowLibraryTests.swift`, `LokalBotTests/Models/Transcription/WisprVocabularyImportTests.swift`.

### Rows that echo the vocabulary prompt are dropped by one definition

On a near-silent span, prompt-capable recognizers (Qwen3-ASR, Whisper) return the hint itself or its tail ("Them 6 · source 2, Mila Novak, Orion Launch, Acme.") as a row of 8–12 words, which forced alignment packs into a sub-second row of its own. Such rows are not speech: they reach the notes model as evidence, fill speaker review and vote in language detection. The Qwen engine drops them so dictation never types the list and the language vote hears only speech, and the track transcriber, `TranscriptSanitizer` and the port's `PromptEcho` drop them by the same definition for engines that don't.

Where: `LokalBot/Models/Transcription/TranscriptionPromptEcho.swift` (`TranscriptionPromptEcho`), `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.withoutPromptEchoes`), `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber.transcribe`), `LinuxWindows/crates/lokalbot-speech/src/text.rs` (`PromptEcho`).

### Audio with no detected speech is not decoded

Feeding silence to an ASR model can make it hallucinate words; given a silent stretch, Whisper writes a stock phrase such as "Thank you.", and decoding it is wasted time. A track with no detected speech (a mic muted the whole call) is skipped only on a confident "nothing here": a VAD error returns nil and the track is transcribed anyway, so real audio is never dropped. Speaker regions also cover the pauses between turns, which keeps unattributed speech, so a region without detected speech is not decoded.

Where: `LokalBot/Services/Meetings/ProcessingPipeline.swift` (`ProcessingPipeline.transcribeTrack`), `LokalBot/Services/Transcription/AttributedTrackTranscriber.swift` (`AttributedTrackTranscriber.attributedTranscript`), `LokalBotTests/Services/Transcription/WordAttributionTests.swift` (`testRegionsWithoutDetectedSpeechAreNotDecoded`).

### Silence is a finished result, not a failure to retry

An empty transcript means nothing was said; failing instead kept silent recordings in the failed list and re-ran the speech model on every launch. In the port a merged-gap repair request is recorded before it is queued, so a span that stays empty (silence, for example) is not transcribed again on every launch.

Where: `LokalBot/Services/Meetings/ProcessingPipeline.swift` (`ProcessingPipeline.process`), `LinuxWindows/crates/lokalbot-core/src/health.rs` (`mark_gap_repair_requested`).

### Whisper's English stock phrases are dropped from non-English tracks

Whisper answers audio it cannot make out (a pause, a breath, a faint voice leaking from the other side of a call) with an English stock phrase from its subtitle-heavy training data, whatever language it was set to: on Serbian speech set to Bosnian it still writes "Thank you." where Qwen3-ASR writes nothing. In a track that is not in English such a row is not speech and is dropped; English tracks keep theirs, since there it can be what someone said.

Where: `LokalBot/Models/Transcription/WhisperStockPhrases.swift` (`WhisperStockPhrases`).

### Implausibly fast rows are dropped only when precisely timed

The forced aligner packs words a model made up for a near-silent gap into a fraction of a second (8–12 words in under one), so a precisely timed row with at least `implausibleRateMinimumWords` words at that rate is not speech. Coarse or unknown timing never authorizes removal, and a collapsed filler loop is judged by the words it keeps.

Where: `LokalBot/Models/Transcription/TranscriptSanitizer.swift` (`TranscriptSanitizer.implausibleRateMinimumWords`).

### The sanitizer removes runaway repetition loops

llama.cpp decodes Qwen3-ASR greedily without speech-swift's repetition block: on the 0.6B benchmark one 8.3 s window looped "hey," until the token cap (Benchmarks/transcribe/QwenLlamaCpp/results/2026-11-16-0.6b). `TranscriptSanitizer` removes such loops.

Where: `LokalBot/Engines/QwenASREngine.swift` (`QwenASREngine.wordAttributionWindows`), `LokalBotTests/Models/Transcription/TranscriptSanitizerTests.swift` (`TranscriptSanitizer.sanitize`).

### Repeated digits are never collapsed

Extreme verbal emphasis is collapsed, but numeric runs are not: repeated digits can be an amount, an identifier or exact quoted evidence.

Where: `LokalBot/Models/Transcription/TranscriptSanitizer.swift` (`TranscriptSanitizer.collapseExtremeCharacterRuns`).

### Live chunking treats subsonic rumble as no speech

The live mic tee carried strong 10–50 Hz drift whose changing amplitude cleared the dynamics gate and made Granite emit fluent sentences in random languages. Such audio has no speech-band energy.

Where: `LokalBotTests/Services/Transcription/LiveTranscriptChunkerTests.swift` (`testAmplitudeModulatedSubsonicRumbleHasNoSpeech`).

## Transcription servers

### Audio goes only to an origin approved for transcription

A speech-to-text server the user configures speaks OpenAI's `/audio/transcriptions` API. Audio leaves the computer only for an origin approved for transcription: loopback needs no approval, plain HTTP is accepted only on the user's own network or tailnet, and redirects are not followed, so a clip cannot leave the approved origin. These approvals are separate from Think's: approving a Think server never sends it audio.

Where: `LinuxWindows/crates/lokalbot-core/src/remote_transcription.rs`, `LinuxWindows/crates/lokalbot-ai/src/remote_transcription.rs`.

### Consent is checked before every upload

An engine is built from a settings snapshot, and one meeting keeps it for hundreds of uploads, so each upload asks `RemoteTranscriptionConsent` what the person allows right now; revoking the server after the first upload keeps the rest of the audio on the Mac. `SettingsStore` is the one place consent enters the process, as with `ModelDownloadRouting.source`.

Where: `LokalBot/Engines/RemoteTranscriptionEngine.swift` (`RemoteTranscriptionConsent`), `LokalBotTests/Engines/RemoteTranscriptionEngineTests.swift` (`testUploadsStopOnceTheServerIsRevoked`).

### A withdrawn-server error outranks earlier track errors

When the microphone track failed with a server error and the server was then revoked during the system track, the first error used to win, and the meeting was marked failed instead of starting over.

Where: `LokalBotTests/Engines/WithdrawnTranscriptionServerTests.swift` (`ProcessingPipeline.trackFailure`).

### Speech detection and speaker separation stay local with a server

Even with a transcription server configured, speech detection and speaker separation run on this computer.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_setup.rs` (`ModelPatch.needs`).

### Speech is uploaded in windows of about 1 MB and attributed by words

Neighbouring speech is packed into windows (`lineWindows`, or `attributionWindows` before word attribution), each uploaded as a 16 kHz WAV of at most about 1 MB, so long meetings stay far below provider upload limits (25 MB) and per-request timeouts (60 s upstream at OpenRouter). Speaker turns are attributed word by word after transcription, as for Qwen3-ASR: cutting the audio at every turn sent each turn as its own request, one after another, without the context around it. Servers in `wordTimingModels` return the word times; for the rest, the local forced aligner finds them.

Where: `LokalBot/Engines/RemoteTranscriptionEngine.swift` (`RemoteTranscriptionEngine`).

### Word timings are requested only from models checked to return them

The models checked to return word times for `response_format=verbose_json` with `timestamp_granularities[]=word` are listed by origin; other servers get plain `json`, because several reject those fields (OpenAI's gpt-4o-transcribe models accept only `json` and `text`). On OpenRouter on 2026-10-19 the listed models placed every speaker turn within 0.25 s of its onset in 30 s windows, whichever provider served them. whisper-large-v3 is left out: one of its providers stretched a word across the pause before the next speaker.

Where: `LokalBot/Engines/RemoteTranscriptionEngine.swift` (`RemoteTranscriptionConfiguration.wordTimingModels`), `LinuxWindows/crates/lokalbot-core/src/remote_transcription.rs` (`WORD_TIMING_MODELS`).

### A server that rejects word-timing fields is asked again with plain `json`

Each upload is retried on rate limits, server errors and dropped connections. A server that answers the word-timing fields with HTTP 400 is asked again with plain `json`, and when that succeeds its origin and model are not asked for word times again until the app quits.

Where: `LokalBot/Engines/RemoteTranscriptionEngine.swift` (`RemoteTranscriptionEngine.upload`), `LinuxWindows/crates/lokalbot-ai/src/remote_transcription.rs` (`Client::upload`).

## Voice memory

### Naming a speaker teaches a voice profile that other meetings use

Naming a speaker teaches an encrypted voice profile, and later meetings offer or apply the name. A newly remembered voice can also name speakers in other recent meetings.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/mod.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/meetings/naming.rs` (`NamingSheet::save`).

### Voice files are sealed with a per-install key

`speaker-profiles/profiles.sealed` under the library root and `speaker-evidence/identity.sealed` in a meeting's folder hold the `Codable` JSON sealed with AES-256-GCM as `nonce ‖ ciphertext ‖ tag`, with the file's path under the root as associated data, on macOS and in the port alike. The key is per install and lives in the system credential store, so a Mac's files don't open in the port; that reads as an error, never as empty, so the files are not overwritten.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/mod.rs`.

### Only vectors from the same voice model are compared

Every sample and profile names the voice model that made it. The port uses TitaNet where the Mac uses pyannote, and the two spaces are not comparable, so only vectors of `VOICE_MODEL` are ever scored or added to, whatever the other samples' length, and a model whose vectors aren't `VOICE_DIMENSION` long fails to load so it cannot write samples under `VOICE_MODEL`. On the Mac the sample fingerprint is a compatibility identifier, not the current library version: FluidAudio 0.17.5 keeps the pinned pyannote weights, preprocessing and 256-D space, and `NemotronRuntimeTests` verifies cross-version vectors on public AMI audio.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/mod.rs`, `LinuxWindows/crates/lokalbot-core/src/voice/tests.rs` (`profiles_of_another_voice_model_are_never_compared_or_added_to`), `LinuxWindows/crates/lokalbot-speech/src/voice.rs` (`VoiceExtractor::load`), `LokalBot/Models/Speakers/SpeakerVoiceProfile.swift` (`SpeakerVoiceSample.fingerprint`).

### Diarizer slots map to voice samples by time, never by slot ID

Nemotron slots are anonymous, not identity embeddings, so the existing 256-D voice space is kept and `AttributedTrackTranscriber` maps samples by clean temporal coverage, never by a cross-model slot ID.

Where: `LokalBot/Services/Transcription/NeuralDiarizationEngine.swift` (`NeuralDiarizationEngine.diarizeDetailed`).

### Microphone samples count only when no call audio could have reached the microphone

A microphone is an audio source, not a person, as in the Mac's `SpeakerMicrophoneEvidence` and `AttributedTrackTranscriber`.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/evidence.rs`.

### Imported audio is system audio, and its voices are never enrolled

An imported audio or video file becomes the meeting's system track, so it is diarized like call audio and, like any remote participant's, its voices are never enrolled or matched against voice profiles. The original file is only read and the meeting keeps its own AAC copy. A recording from a paired phone or tablet takes the same path but becomes the microphone track (`importDeviceRecording`).

Where: `LokalBot/Services/Meetings/MeetingImportService.swift` (`MeetingImportService`).

### Call voices are compared by each speaker's average

Call audio arrives codec-compressed, so a single 3–10 s chunk varies too much to compare on its own, and the old all-pairs chunk gate rejected every real call voice. A speaker's average over many turns is stable: on real Google Meet standups the same person scored 0.77–0.94 across meetings and different people at most 0.57.

Where: `LokalBot/Services/Speakers/SpeakerVoiceMatcher.swift` (`SpeakerVoiceMatcher.Call`), `LinuxWindows/crates/lokalbot-core/src/voice/matcher.rs` (`call`), `LokalBotTests/Models/Meetings/MeetingSpeakerIdentityTests.swift` (`SpeakerVoiceMatcherTests.testCallVoiceMatchesByItsAverageWhenSingleChunksDisagree`).

### The port shows strong voice matches for a person to apply

The port's match scores are the Mac's, measured there on pyannote vectors from real calls. On TitaNet, `voice_calibration` and `voice_meeting_check` (LibriSpeech dev-clean, 40 speakers, through Opus and varied channels) made no wrong automatic decision, but different people reached 0.72 through one narrow noisy channel, and no real call has been measured. A wrong name attributes words to the wrong person, so `NAME_SPEAKERS_AUTOMATICALLY` stays off until TitaNet is measured on real calls, and a person confirms each strong match with Apply Names.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/matcher.rs`, `LinuxWindows/crates/lokalbot-engine/src/voice.rs` (`NAME_SPEAKERS_AUTOMATICALLY`).

### One serial store commits speaker decisions before they reach a transcript

Evidence, assignment journals and profile mutations go through one serial authority, and a durable decision is committed before its public transcript projection. Even a writer refreshed to the latest assignment revision cannot reintroduce deleted evidence from its original snapshot.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/store.rs`, `LokalBotTests/Services/Speakers/MeetingSpeakerEvidenceStoreTests.swift` (`MeetingSpeakerEvidenceStore`).

### Voice-memory errors never fail transcription

A caller keeps its transcript and shows the service's notice.

Where: `LokalBot/Services/Speakers/MeetingSpeakerIdentityService.swift` (`MeetingSpeakerIdentityService.process`), `LinuxWindows/crates/lokalbot-core/src/voice/service.rs` (`VoiceMemory`).

### Deleting a meeting takes its voices, and its sources' voices, out of profiles

On the Mac every retained source's profile contributions are revoked, not just the generated parent's, and the parent is deleted last so a partial failure cannot restore the sources. In the port the delete goes ahead when remembered voices can't be opened (the credential store out of reach, say), because it is what the person asked for; the returned text says so rather than claiming it happened, and the upkeep pass removes the meeting's contributions the next time the voices can be opened.

Where: `LokalBot/AppState.swift` (`AppState.deleteMeetings`), `LinuxWindows/crates/lokalbot-engine/src/voice.rs` (`delete_meeting`), `LinuxWindows/crates/lokalbot-core/src/voice/service.rs` (`VoiceMemory.revoke_removed_meetings`).

### Voice samples expire with screen retention

A merge keeps its sources on disk and out of the library list, and their voice samples expire with the screen retention period all the same. Another computer's file can't be opened here and stays as it is during expiry, without holding back every meeting after it.

Where: `LokalBotTests/Services/Speakers/MeetingSpeakerIdentityServiceTests.swift` (`MeetingSpeakerIdentityService`), `LinuxWindows/crates/lokalbot-core/src/voice/store.rs` (`Store.expire`).

### Voice profiles have no one-click remove-all

Profiles are built from speakers confirmed across many meetings and cannot be brought back, so one click next to Done must not remove them all.

Where: `LokalBot/Views/Meetings/SpeakerIdentityViews.swift` (`SpeakerProfilesView.body`).

## Speaker names

### Speaker evidence stays out of the transcript and everything built on it

Voice evidence and the sealed speaker journal stay out of the transcript model and its search and export paths, the CLI and prompts; only names a person accepts reach them. Review lives inside the existing Name speaker sheet, and in the port the journal, when this computer can open it, reaches only the speaker sheet and the recognized-voices line. Names recognized from earlier meetings start picked in the naming sheet and are applied only when the person saves.

Where: `LokalBot/Views/Meetings/SpeakerIdentityViews.swift` (`SpeakerIdentityReview`), `LinuxWindows/crates/lokalbot-app/src/pages/meetings/speaker_identity.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/meetings/model.rs` (`MeetingDoc.identity`), `LinuxWindows/crates/lokalbot-core/src/voice/mod.rs`.

### Calendar attendance suggests names but never identifies a voice

The meeting's calendar guests and name hints are picker choices in Name speaker, never a speaker attribution: even one invitee and one mixed remote track do not prove who spoke.

Where: `LokalBot/Services/Speakers/SpeakerAutoNamer.swift` (`SpeakerAutoNamer`), `LinuxWindows/crates/lokalbot-core/src/calendar/suggestion.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/meetings/speaker_suggestions.rs`.

### A chosen calendar guest is kept by its opaque id, never its address

Choosing a guest saves its opaque identity with the name (`speakerCalendarIdentityIDs`), so same-named guests stay apart.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/meetings/speaker_suggestions.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/meetings/dialogs.rs` (`NameSpeakerSheet::save`).

### Names carry to a new transcription of the same audio by time, not by label

Diarization labels can change between runs, so names carry by retained turns in the same audio revision; in the port a speaker takes a name when at least 80% of its speech overlaps one named speaker on the same track and no other named speaker. A clean split can inherit; a merge of different people or any ambiguous overlap cannot. Ambiguous and unnamed speakers keep their defaults, so a name the user removed stays removed.

Where: `LokalBot/Services/Speakers/SpeakerIdentityResolver.swift` (`SpeakerIdentityResolver.remap`), `LinuxWindows/crates/lokalbot-core/src/voice/resolver.rs` (`remap`), `LinuxWindows/crates/lokalbot-core/src/model/transcript.rs` (`Transcript::carry_speaker_names_from`).

### A voice match never silently replaces a different name

Voice matches apply only to an unprotected assignment, and a match for a different name is withdrawn into review.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/resolver.rs` (`apply`).

### The latest human decision is reapplied just before each transcript write

The final projection runs synchronously immediately before the write, so an automatic result that finishes after a human correction cannot overwrite it.

Where: `LokalBot/Services/Speakers/MeetingSpeakerIdentityService.swift` (`MeetingSpeakerIdentityService.applyingLatestDecision`), `LinuxWindows/crates/lokalbot-core/src/voice/service.rs` (`VoiceMemory.applying_latest_decision`).

### A correction first revokes the old confirmation

The old confirmation is revoked before the correction is recorded. A failure leaves a visible pending state instead of training on the wrong person.

Where: `LinuxWindows/crates/lokalbot-core/src/voice/service.rs` (`VoiceMemory.choose`).

### "My microphone is me" is one value for the whole process

As on macOS (`SpeakerAttribution.microphoneIsUser`), the meeting view, `transcript.md`, search and Ask all label microphone speech the same way.

Where: `LinuxWindows/crates/lokalbot-core/src/model/transcript.rs` (`MICROPHONE_IS_USER`).

### Friendlier speaker labels are display-only

Stored keys, aliases, owners, prompts and exports keep the canonical names ("Me", "Them 2"). "Local speaker" stays as it is, because that voice is not yet confirmed as the user.

Where: `LokalBot/Views/Meetings/MeetingSpeakerPresentation.swift` (`SpeakerDisplayName`).

### One participant can have several voice labels

The meeting header shows the user once. The header and naming dialog group other named voices by calendar identity when available, otherwise by the case-insensitive name. Distinct calendar guests with the same name stay separate. Unnamed voices keep their own labels. The transcript retains every voice key so a person can correct an individual attribution there.

Speaker review prefers a clear excerpt and falls back to a brief reply with valid timing and visible speech. A voice with no such turn is omitted from the list and its count. If the recording has expired, people can still assign names from the transcript. Playback stops at the end of the turn or after twelve seconds, whichever comes first.

The action owner menu uses every attributed speaker in the transcript. A named participant remains selectable as an owner even if the speaker review has no usable excerpt for them.

The same synthetic meeting shows the [header](../../LinuxWindows/docs/screenshots/meetings/linux-speakers.png) and the [first](../../LinuxWindows/docs/screenshots/meetings/linux-name-speakers.png) and [last](../../LinuxWindows/docs/screenshots/meetings/linux-name-speakers-scrolled.png) rows in the Linux dialog. Previously, the [header repeated names](../../LinuxWindows/docs/screenshots/meetings/linux-speakers-before.png) and the [dialog had no playable examples or scrolling](../../LinuxWindows/docs/screenshots/meetings/linux-name-speakers-before.png).

Where: `LokalBot/Models/Meetings/MeetingDetailPresentation.swift`, `LokalBot/Models/Speakers/MeetingSpeakerReviewItem.swift`, `LinuxWindows/crates/lokalbot-app/src/pages/meetings/model.rs` and `presentation.rs`.

## Consequences

- Many numbers here (Qwen window lengths, language shares, the 1 s word tolerance, echo gains, the cluster threshold, voice-match scores) come from named runs under `Benchmarks/transcribe/` or from real calls; changing one means measuring again, not tuning by feel.
- Text leaves a transcript only on strong timed or waveform evidence, or through the shared definitions for prompt echoes, stock phrases, loops and silence; anything uncertain is marked or withheld, never deleted.
- Voice evidence and profiles are private, sealed per install and tied to one voice model, and never reach the transcript, search, exports, the CLI or prompts; a human decision always outranks an automatic one, and voice-memory failures never fail transcription.

### Companion dictation keeps speech in memory

The waveform button starts an editor with a private copy of the current field.
Only **Use text** writes back to Ask or Meetings. Ask still needs an explicit
send. A standalone draft disappears on dismissal. The user can ask the
local 2B model for an edit. An edit needs separate acceptance and never falls
back to summarizing a long passage.

Live dictation bypasses the meeting recorder. Otherwise the sync queue could
treat a private draft as a meeting. The foreground microphone feeds one
TinyASR session through a bounded queue. If input overruns the decoder, the
app abandons that take instead of silently skipping words. Existing edits
survive the error. The user selects a single language before speaking so the
decoder can start without a saved clip or a second pass. It shares the
verified packs and speech lock with recorded transcription.

### Companion transcribes saved recordings on demand

The mobile build uses the Apache-2.0 [TinyASR runtime](https://github.com/dkaraush/tinyasr/tree/ded454fb883c967cbb970a866170ada4b7f85fc9) and [model revision](https://huggingface.co/TelegramMessenger/TinyASR/tree/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239). The `phone-asr` feature in `lokalbot-sync` keeps those pins independent of desktop speech recognition. The Apple sync package needs identical UniFFI symbols in its macOS, iOS and simulator slices.

Both apps use one mobile catalog of 37 packs. It covers 94 distinct TinyASR codes including script and regional variants. Montenegrin is an additional choice routed to Bosnian. The Persian pack contains only the Persian decoder. Each app stores the user's language choice. The device locale sets the initial suggestion. The user can change it before downloading or transcribing. Manual selection works without TinyLID.

Detection is off by default. When enabled, opening the transcription sheet for a saved recording runs TinyLID locally. A missing detector or pack requires a separate tap to download. Restricting predictions to installed packs would hide missing languages. Instead, score all labels, map the best match to a supported decoder and honor a compatible script or regional preference. Of 79 labels in this revision, 74 map to decoders. Catalan, Nepali, Swahili, Tagalog and `other` have no match. Never substitute the saved language for an uncertain or unsupported result.

The quick check runs Silero VAD on successive ten-second windows. Stop at 15 seconds of voiced samples or the end of the recording. The first 1.5 seconds of voiced audio in the Serbian test clip favored Croatian at 0.71. The full clip favored Serbian at 0.88. Require at least 1.5 seconds of speech. Below four seconds require a top score of 0.80. For longer samples use 0.60. These thresholds are heuristics. Choosing a language manually turns detection off. Detection leaves saved text alone and waits for the user to start transcription.

**Multiple languages** runs a separate full scan when the user requests it for a recording. A switch after 26 seconds of English escaped the quick check. The scan keeps about 30 seconds of audio in memory and carries unfinished speech into the next window. Group Silero's padded ranges across gaps under 150 ms so a hesitation needn't end a phrase. For continuous speech over nine seconds, look for a quiet 240 ms interval with at least four seconds on each side. Treat intervals below about −45 dBFS as equally quiet and favor a balanced split. Waiting for enough speech on the far side of a cut avoids losing the last switch near a window boundary.

Score each phrase with the same detector and confidence rules as the quick check. Merge consecutive matches. Uncertain phrases stay with the preceding language, or the first confident match for leading audio. If nothing matches, offer manual selection. The scan can miss brief switches or assign speech near a boundary to the wrong language. It cannot reliably follow individual borrowed words.

TinyASR takes one decoder code per session. Plan packs starting with the languages with the fewest compatible packs so English and Spanish can share a download. Keep sample offsets in memory while the sheet is open. After each approved download, check which pack is missing next. On **Transcribe**, read the AAC again, run one session per language section and reuse a loaded pack across adjacent compatible sections. Only one pack is in memory at a time. Keep the original order, start a new paragraph at a language change and replace the saved preview only after every section produces text.

The first pack listed for a code is the default. If it is absent, reuse a compatible installed pack for English or Bengali. Check sizes to list downloaded languages without hashing every installed model each time. Verify TinyLID, the selected pack and the shared Silero voice detector by length and SHA-256 before use. Request only missing or damaged assets over HTTPS after a tap. Verify compressed files, bound expansion and verify the expanded files before moving them into place. Keep Silero while any pack or TinyLID remains installed. Each device runs one job at a time on a worker thread.

Decode the recorder's original mono ADTS AAC in small blocks, resample to 16 kHz and drain the streaming decoder. An interrupted recording may end partway through an ADTS frame. After at least one valid frame, treat an unexpected end of input while reading the next packet as the end of the recording. Keep the decoded tail. Other read and decoder errors still fail the job. On a stress case with 16 consecutive copies of Serbian FLEURS clip `10293592125004386044.wav`, beam width 4 lost most repetitions. Greedy decoding recovered all 16. This checks for omissions on repetitive input. Accuracy on natural meetings can vary.

The transcript is a local preview. Save it next to the audio, carry it along when pairing moves the recording to the upload queue and delete it on discard or confirmed receipt. Only the audio and existing metadata cross the encrypted link. Desktop transcription and summary settings stay authoritative. A cancelled job cannot recreate a deleted recording.

The shared implementation lives in `LinuxWindows/crates/lokalbot-sync/src/phone_asr/`. The two screens are `PhoneTranscript.swift` and `PhoneTranscript.kt`.

### Local summaries and dictation cleanup share one model

The Companion apps use the [same 2B weights](../../Companion/summary/README.md) on both platforms. The user requests a download separately from speech packs. The apps keep the GGUF in private storage excluded from backups and check its size and SHA-256 before installation and each load. No transcript accompanies the request. The Rust transcription call returns and drops its recognizer before the recording exposes the summary action.

Release builds require a CPU runtime. Swift imports the static module for the target SDK. Gradle generates the two JNI libraries separately from emulator builds so a developer's AVX settings cannot leak into a release. The JNA names must survive R8 because the app looks them up at runtime. CI checks the packages before signing. The model remains an optional download so users who only want transcription never need to store it.

The shared CPU runtime loads one model for one request and frees it when the request ends. Pass transcript text to the tokenizer with special tokens disabled. Use greedy decoding with thinking off. Keep the instructions brief. A longer prompt led the 2B model to copy its instructions into the notes for a repeated multilingual reminder.

Reserve 3,584 of 4,096 tokens for each passage. Prefer breaks between lines or sentences and preserve the original UTF-8 bytes for review. Clear model state between passages. If the model reaches 192 output tokens without ending, retry that passage once with a one-sentence prompt. Reject an unfinished retry. The model can lose details across passages, so the screen exposes the source of each draft and keeps generated text out of the shared library and action queue.
