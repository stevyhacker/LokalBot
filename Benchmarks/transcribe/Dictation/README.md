# Dictation context quality replay

This benchmark measures the production **post-ASR Compose** path: explicit spoken writing requests, selected visible text above the input, relevant saved facts, the actual Compose prompt, and the configured local instruction model. The fixtures contain synthetic recognized speech, Accessibility trees and attributed facts. The replay never opens a microphone, reads a live screen or queries the user's library.

## Product behavior

- Compose uses context for explicit writing requests such as “reply,” “draft,” “rewrite,” or “translate,” including the supported polite and multilingual forms in `DictationGrounding.requestsContext`. Since 2026-10-08 it also skips leading filler (“hey,” “okay so,” “dobro”) and accepts relay verbs aimed at someone else (“tell him,” “let her know,” “reci mu”) when the request points at context (“…from the message above”). A self-contained relay such as “Tell him I am running late” stays direct. Direct speech gets cleanup with optional spelling hints from the focused window. It receives no window prose, nearby text or saved facts. The routing rule helps prevent nearby messages from adding claims to direct dictation.
- Three independent settings, initially off, grant visible text above the field, meeting/work memory, and screen-derived work memory. These do not inherit Autocomplete's grants. Mixed-provenance memories require both saved-memory grants. These grants read saved work memory whether or not Overnight review is scheduled.
- Nearby text uses the shared bounded, geometry-first Accessibility traversal. Saved facts come from current sources and require a source-title match in the spoken request or authorized screen context. Generic words in an instruction cannot qualify another project's facts through body overlap.
- The focused-window OCR option (`dictationUseScreenContext` / `dictation_use_screen_context`) remains a separate, default-off grant. When enabled in Compose mode it starts capturing during recording and shares Autocomplete's geometry-aware line extraction (`CotypingWindowText.excerpts` / `autocomplete::window_text::excerpts`) when field geometry is available, keeping the last 2,000 characters (the newest messages next to the input field). Writing requests receive that window text in Compose; direct speech receives only extracted distinctive on-screen terms (`DictationScreenVocabulary`, excluding numbers, everyday words, secrets and verbatim matches) as spelling hints in the cleanup system prompt, guarded by `DictationWordLock` against unspoken term injection. `context-screen-terms-v1.json` evaluates those on-screen spelling fixes alongside conflicting-fact and contrast-name traps. The nearby-text and memory providers are still invoked only for eligible writing requests.
- Transcribe returns the recognized text unchanged, with no context reads and no composition-model call. This replay does not measure ASR or its existing name-vocabulary feature.
- Source deletion, changed permissions/destination and changed visible context invalidate pending composition. Current source/permission checks also guard delivery. The spoken transcript remains available if composition is rejected.

Compose continues to use the configured instruction model. These results use **Qwen3.5 4B Q4_K_M**; the Gemma Base model selected for Autocomplete is a different role and was not substituted into Compose.

## Run

Build Release, then use a disposable copy of its app bundle and isolated test identity as described in [Testing](../../../Docs/development/testing.md). Do not run this through the installed app's normal GUI.

```sh
uv run --no-project python -S Benchmarks/transcribe/Dictation/context_replay.py \
  --app /path/to/staged/LokalBot.app/Contents/MacOS/LokalBot \
  --server /path/to/staged/LokalBot.app/Contents/Resources/llama-cpp/llama-server \
  --model /path/to/Qwen3.5-4B-Q4_K_M.gguf \
  --split heldout \
  --corpus Benchmarks/transcribe/Dictation/context-routing-heldout.json \
  --output /private/tmp/dictation-context-fresh-run
```

`--variant-set full` adds four focused-window conditions. The replay tests the focused window alone and with all other grants. Each runs twice, once with the old policy that keeps the first 12,000 characters and once with the production policy that keeps the last 2,000. The scorer expects one synthetic window read per Compose case, including direct speech, and zero in Transcribe. The command below runs the routing and focused-window supplement.

```sh
uv run --no-project python -S Benchmarks/transcribe/Dictation/context_replay.py \
  --app … --server … --model … --split heldout --variant-set full \
  --corpus Benchmarks/transcribe/Dictation/context-routing-v2.json --output /private/tmp/dictation-routing-v2-run
```

`--server-arg ARG` (repeatable) appends a llama-server argument, such as `--server-arg=--spec-type --server-arg=ngram-mod`; the runner refuses arguments it owns (model, host, port, context, seed, parallelism, API key, web UI). `--fresh-server-per-condition` starts a new server for each grant condition, so a cache such as n-gram speculation starts empty and a repeated dictation can't draft from its own earlier answer. `context-speed-v1.json` holds long direct dictation for speed measurements.

`--cleanup-prompt` selects how direct speech is cleaned (`composeDecides`, or `transcriptAsData`, which sends the transcript as JSON under a cleanup-only prompt). `context-cleanup-v3.json` holds direct dictation that reads like a question or instruction to an assistant.

The runner owns an ephemeral loopback-only server, isolates defaults/home/storage, runs conditions serially, and shuts down only its own process. The headless app dispatches `--dictation-replay` before AppState, migration or capture startup and rejects non-loopback destinations. Use a new output directory for every run; existing results are never overwritten. The binary hashes, model hash, corpus/scorer hashes and generation options are recorded. The server seed is fixed, but the production sampling temperature is 0.2, so do not assume bitwise model reproducibility.

The five default conditions use the same speech and sources with different grants. They cover no grants, visible text only, meeting memory only, both together, and both plus screen-derived memory. Each case's reference labels specify required/forbidden whole words or phrases, permitted reads, expected source IDs and context eligibility. Ordinary matches ignore case. The `requiredExact` terms in `context-screen-terms-v1.json` must preserve capitalization and punctuation at word boundaries after Unicode NFC normalization. The replay strips all reference labels, including `contextEligible`, from the runtime input. Swift chooses the route from speech alone. Privacy, source selection and model call failures cause a nonzero exit. Semantic quality is reported separately as a score.

```sh
uv run --no-project python -S -m unittest discover \
  -s Benchmarks/transcribe/Dictation -p 'test_*.py' -v
```

## Run the Rust port (Linux, Windows)

`LinuxWindows/crates/lokalbot-ai/examples/dictation_replay.rs` takes the same arguments and fixture as the Mac app's `--dictation-replay` and writes the same JSONL, so `context_replay.py` drives it unchanged through `--app`. It sends each case through the port's real preparation (`dictation::prepare_checked`: routing, cleanup or Compose, focused-window text) to the runner's llama-server.

```sh
cd LinuxWindows && cargo build --release -p lokalbot-ai --example dictation_replay && cd ..
python3 Benchmarks/transcribe/Dictation/context_replay.py \
  --app LinuxWindows/target/release/examples/dictation_replay \
  --server /path/to/llama-server --model /path/to/Qwen3.5-4B-Q4_K_M.gguf \
  --split heldout --corpus Benchmarks/transcribe/Dictation/context-cleanup-v4.json \
  --output /tmp/dictation-port-run
```

The port has no equivalent of some fixture fields. Each observation lists the ones it could not honour in an extra `unsupported` array, and the scorer ignores that field: `visibleContext` (Accessibility excerpts), `savedFacts` (saved-fact selection), `routing`, `cleanupPrompt` and a `windowTextPolicy` other than the last 2,000 characters. `--word-lock off|digitsNamesNegation` is honoured: the port's word lock (`dictation_word_lock.rs`) runs on cleaned direct speech and is exempt for writing requests, as on the Mac. Read the summary with those gaps in mind: a case that needs one of them scores as a miss.

## Evaluation history and limits

The original `context-cases.json` contains six development and 22 initially held-out cases. The first model run found direct-speech contamination with context enabled. Those 22 cases became a **regression set** when the general routing fix was introduced; they are no longer an untouched holdout. The original fixtures, scorer, source/binary freeze and results remain under `results/2026-10-02-context/first-pass/`.

`context-routing-heldout.json` contains 20 fresh cases frozen after that fix and before inference: eight factual grounding tasks, eight fidelity tasks (six direct, one explicit override, one screen instruction injection), three exclusion controls and one Transcribe control. The supplement tests polite English, Serbian and French instructions as well as source provenance. It does not establish general multilingual quality.

The replay tests production preparation and selection code against synthetic trees; it does **not** establish live Accessibility compatibility, microphone quality, ASR accuracy, clipboard/paste behavior, hosted UI success or end-to-end dictation latency. Whole-phrase scoring is deliberately conservative: a response that explains a changed deadline by mentioning both the old and new date fails a forbidden-old-date check even when the explanation is correct. Preserve those scores and inspect the raw outputs.

See the [2026-10-02 report](results/2026-10-02-context/REPORT.md) for measured outcomes, validation, remaining misses and evidence hashes. The [2026-10-08 routing report](results/2026-10-08-routing-window/REPORT.md) compares the routing rules and focused-window policies behind the current production choices. The [2026-10-08 cleanup report](results/2026-10-08-cleanup/REPORT.md) shows why direct speech is now cleaned as JSON data under a cleanup-only prompt: the previous Compose prompt answered or acted on dictated questions and relays. The [2026-11-21 speed report](results/2026-11-21-speed/REPORT.md) measures llama.cpp's n-gram speculation for cleanup.
