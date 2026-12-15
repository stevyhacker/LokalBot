# Local Shadow latency and replay

This report covers the original **one-shot mode** in [the earlier PR revision](https://github.com/stevyhacker/LokalBot/tree/f418ffea9916bfd4032fca4049cf4e55f62edc12/Benchmarks/ShadowControl). For the continuous session, see the [hands-free benchmark](LIVE.md). Release of a shortcut and the end of audible speech are different starting points.

15 December 2026 · LokalBot 0.16.0 development checkout · base `d497bd7a`

**Formatting became visible in Writer in 50.9 ms after Return and 188.4 ms after voice release** on a warm CPU-only Linux desktop. Timing from the initial shortcut gives 467.9 ms typed and 2.13 s spoken. The native formatting shortcut reached the same visible effect in 16.0 ms. These are medians.

**A spoken request for yesterday’s decision, a spoken revision and an approved insertion took 11.36 s end to end** at the median. That includes both spoken instructions and scripted review time. From release, the warm initial draft took 0.99 s to become visible and the revision took 795.3 ms. The writing model only runs on the meeting path.

[Original Excalidraw board](https://github.com/stevyhacker/LokalBot/blob/f418ffea9916bfd4032fca4049cf4e55f62edc12/Benchmarks/ShadowControl/Local-Shadow.excalidraw) · [Per-trial data](results.json) · [Feature scope](../../Docs/decisions/0025-shadow-mode.md#local-shadow) · [Reproduction](#reproduction)

## Linux desktop

All 520 measured trials completed with the expected outcome, including the seven first-use trials listed separately below. This is a narrow English benchmark on three applications using synthetic speech and notes. It does not establish a speed advantage over Skydive or predict reliability with arbitrary accents, meetings, desktop environments or background noise.

### Direct commands

The first three rows end when the selected text visibly changes. For comparison the following three rows use a separate run that only reads the text attributes. The voice figures exclude the first recognition in each app process.

| Interval | n | p50 ms | p95 ms | Max ms |
| --- | ---: | ---: | ---: | ---: |
| Writer shortcut → visible formatting | 36 | 16.0 | 27.6 | 28.7 |
| Writer Return → visible formatting | 36 | 50.9 | 66.2 | 68.9 |
| Writer voice release → visible formatting | 35 | 188.4 | 223.0 | 226.2 |
| Writer shortcut → text attribute | 36 | 2.1 | 3.0 | 3.3 |
| Writer Return → text attribute | 36 | 41.8 | 50.9 | 52.9 |
| Writer voice release → text attribute | 35 | 179.5 | 209.2 | 216.7 |
| Evince Return → changed zoom percentage | 36 | 13.4 | 17.6 | 18.6 |
| Evince voice release → changed zoom percentage | 35 | 163.4 | 189.0 | 200.9 |
| Mousepad Return → literal review window | 36 | 36.5 | 38.3 | 70.3 |
| Mousepad voice release → literal review window | 36 | 210.2 | 269.9 | 273.6 |
| Mousepad Insert → matching literal text, typed | 36 | 8.7 | 9.3 | 9.8 |
| Mousepad Insert → matching literal text, spoken | 36 | 8.5 | 8.9 | 8.9 |
| Escape → editor refocused with unchanged text | 36 | 2.0 | 2.4 | 2.5 |

Both Writer p95s for visible formatting were within the initial budgets of 150 ms after Return and 300 ms after release. From shortcut press to the input window alone, typed Writer took 124.1 / 156.1 ms at p50 / p95. A voice hold lasted 1925.7 / 2025.5 ms. Shortcut-to-finish time includes user input.

### Meeting drafts and steering

One completed synthetic meeting called **Northwind check-in** took place yesterday. Its notes say the team chose cobalt for onboarding icons and Mira will share a prototype on Thursday. The benchmark sends each request into the active Mousepad document. The editor must still be unchanged in review. The harness explicitly clicks **Insert** and independently reads the resulting text.

| Interval | n | p50 ms | p95 ms | Max ms |
| --- | ---: | ---: | ---: | ---: |
| Typed request → visible draft | 30 | 644.5 | 856.4 | 2835.9 |
| Spoken request → visible draft, model revision run | 30 | 993.5 | 1064.5 | 1095.8 |
| Spoken edit using the writing model → visible revision | 30 | 795.3 | 896.2 | 1217.6 |
| Spoken request → visible draft, sentence removal run | 30 | 983.5 | 1054.7 | 1068.9 |
| Spoken sentence removal → visible revision | 30 | 277.9 | 324.3 | 954.4 |
| Typed request → visible draft, sentence removal run | 30 | 656.0 | 886.8 | 890.9 |
| Typed sentence removal → visible revision | 30 | 68.5 | 136.4 | 141.9 |
| Insert → text change across all four warm groups | 120 | 8.6 | 18.8 | 24.8 |

One warm typed draft took 2.84 s, longer than the first use. The observer had already waited 2830.5 ms when it found the review window, with another 5.4 ms to the first stable image. These external timestamps locate the delay before window detection. They cannot isolate inference, scheduling and window creation. This trial is included.

The typed command is “Draft from meeting Northwind”. The spoken request is “Use yesterday’s Northwind decision to draft two lines here.” The generative revision is “Remove the sentence about Mira. Keep the first sentence.” The shorter revision is “Keep only the first sentence.” LokalBot handles the latter without another generation when the draft has exactly two simple sentences.

Unrevised insertions must retain the original editor prefix and contain cobalt, Mira, prototype and Thursday. Edited insertions must preserve the prefix and cobalt and omit Mira and Thursday. This checks the targeted correction. It is a keyword check, so it cannot rule out every factual or stylistic error. The active window, changed preview pixels and destination text are checked independently of model output and internal completion events.

### From initial shortcut press

| Destination and task | n | p50 s | p95 s |
| --- | ---: | ---: | ---: |
| Writer typed → visible formatting | 36 | 0.47 | 0.51 |
| Writer spoken → visible formatting | 35 | 2.13 | 2.20 |
| Evince typed → zoom | 36 | 0.39 | 0.43 |
| Evince spoken → zoom | 35 | 1.84 | 1.91 |
| Mousepad typed literal → approved text | 36 | 0.74 | 0.78 |
| Mousepad spoken literal → approved text | 36 | 2.56 | 2.66 |
| Typed meeting request → approved text | 30 | 1.80 | 2.15 |
| Spoken meeting request → first visible preview | 30 | 5.27 | 5.34 |
| Spoken request and generated revision → approved text | 30 | 11.36 | 11.51 |
| Spoken request and sentence removal → approved text | 30 | 9.18 | 9.29 |
| Typed request and sentence removal → approved text | 30 | 2.75 | 3.18 |

### Where the two-turn voice time goes

For the spoken meeting request with a generated revision, the three response waits together took **1.81 s** at the median. The rest of the task is mostly the two holds. Each includes microphone startup, playback and a pause before release. Model preparation can overlap them. The review interval also includes moving the pointer and starting the next instruction.

| Time within the same trial | n | p50 s | p95 s |
| --- | ---: | ---: | ---: |
| Both voice holds | 30 | 8.61 | 8.71 |
| Scripted review and input between steps | 30 | 0.87 | 0.88 |
| Both release-to-preview waits and click-to-insertion | 30 | 1.81 | 1.92 |
| Full task, shortcut press → inserted text | 30 | 11.36 | 11.51 |

### First use

| First operation in a fresh app process | ms |
| --- | ---: |
| Writer release → visible formatting | 154.0 |
| Writer release → text attribute | 187.1 |
| Evince release → changed zoom | 169.0 |
| Typed meeting request → visible draft | 2420.5 |
| Typed request → visible draft, typed revision run | 2411.9 |
| Spoken request → visible draft, model revision run | 2741.4 |
| Spoken request → visible draft, sentence removal run | 2770.1 |

## Mac components

The [macOS benchmark](../../LokalBotBenchmarks/Engines/ShadowVoiceBenchmarks.swift) ran in the non-UI test host on an Apple M4 Max with 48 GiB of unified memory and macOS 27.2.1. These intervals start with buffered audio. They exclude live input, Accessibility, rendering and insertion. Speech preparation took 6.40 s. Once speech was ready, the first voice-to-draft request took 5.42 s including the writing model startup.

| Interval | n | p50 ms | p95 ms | Max ms |
| --- | ---: | ---: | ---: | ---: |
| Audio → parsed command or correct rejection | 80 | 45.2 | 70.8 | 75.5 |
| Draft request audio → transcription and parsing | 31 | 119.0 | 119.6 | 120.1 |
| Draft request audio → lookup and generated draft | 31 | 321.8 | 323.6 | 323.6 |
| Revision audio → generated edit | 16 | 250.6 | 338.0 | 338.0 |
| Revision audio → sentence removal | 16 | 76.8 | 77.9 | 77.9 |

All 80 direct clips matched their expected command or rejection. Eight cases used two voices for five rounds. All 32 draft and revision pairs passed the text checks and kept the same source ID. The app builds on Windows, where validation covered non-interactive tests. No desktop latency is reported for Windows or macOS.

## Safety, locality and memory

These were separate runs using the same Linux release binary. The traced runs and guard checks are excluded from the timing tables.

- The native driver verified 50 results, including exclusions, unsupported text replacement, selection changes, Unicode insertion, single-use approval, stale controls, explicit state changes, switching windows and zoom readback.
- In two Writer windows the app left both documents unchanged on a question, a rejected action, spoken stop, Escape during capture or recognition, a window switch and pointer movement. The positive control changed only the selection in the intended document. A second “Turn on Bold” left it on. Guide positioned the marker 6 pixels below the rendered button in both original and moved windows. It did not toggle Bold.
- Cancelling review left the editor unchanged. An approved edited payload reading “Click Send” appeared as literal text. Changing the meeting title on disk or removing the notes blocked drafting. Opening the meeting after a revision cancelled insertion and selected the **Notes** tab. In this separate test the harness used Select All and Copy in the isolated source editor to verify its text exactly matched the synthetic notes file.
- Escape cancelled both a cold draft and an in-progress generated revision. Moving the pointer or saying “stop” during revision also cancelled the pending action. A destination edit after the preview appeared prevented insertion. The next fresh approval inserted text exactly once.
- A separate replay repeated 44 typed draft, revision and approval cycles after the timed runs. All 44 passed. Neither this replay nor the 31 typed and 31 spoken sentence-removal trials logged a missing GPUI window. Only edits needing another generation open a revision progress window.
- For the network check the fixture selected and approved synthetic remote providers for both transcription and writing. `strace -f` observed `connect`, `sendto` and `sendmsg` from the running app and its descendants. All observed IP destinations were `127.0.0.1` in the direct-command pass (2 calls with addresses), spoken draft with revision (7) and interruption pass (10). With models absent there were zero IP destinations. Typed formatting still worked. Speech and meeting generation stopped. This covers the named calls and processes during the replay. It is not an audit of other apps or the whole operating system.
- Each traced run preserved the synthetic clipboard sentinel and left no WAV files in the disposable home. Neither the captured desktop log nor the app log contained the tested command and note strings. A separate read-only check of the SQLite database and write-ahead log found the same two matching search entries in all three fixtures with a meeting, including the one with models missing. These were title metadata and the original note text. No tested command phrases matched. Mousepad created its own autosave file containing inserted text. Check [the privacy contract](../../PRIVACY.md#shortcuts-writing-assistants-and-handoffs) for independent screen memory, sharing and other applications’ own storage.

The supporting suites passed 2,615 tests on Linux and 2,483 on Windows 11. Seven Linux and four Windows tests were ignored. Both runs covered the desktop UI logic, platform adapter tests, core, AI, engine, translations, CLI and sync crates. Linux Clippy passed with warnings denied. Windows Clippy completed with one existing unused `SENSITIVE_TYPES` warning in [clipboard.rs](../../LinuxWindows/crates/lokalbot-platform/src/autocomplete/clipboard.rs). The Mac run passed 520 non-UI tests and skipped the optional legacy Qwen GGUF replay. The two [Local Shadow voice benchmarks](../../LokalBotBenchmarks/Engines/ShadowVoiceBenchmarks.swift) ran with the installed LokalBot weights. Tests cover the shared [command examples](commands.json), no default grant on upgrade, refusal of companion commands and approval boundaries. On Mac a regression test also confirms that an external request cannot restore conversational capture by disabling or resetting the local mode without approval.

A separate replay sampled `/proc/*/smaps_rollup` for the app and its child processes 450 ms after each stage. Each review was cancelled before continuing. Proportional set size (PSS) apportions shared pages. Resident set size (RSS) includes shared pages in each process. These are snapshots on one CPU machine, so leave headroom for peak allocations and the receiving application.

| Stage | Processes | PSS MiB | RSS MiB |
| --- | ---: | ---: | ---: |
| Idle | 1 | 231.3 | 290.9 |
| Typed literal ready for review | 1 | 248.6 | 308.6 |
| Spoken literal ready for review | 2 | 1576.7 | 1642.2 |
| Spoken draft ready with both models loaded | 3 | 3804.4 | 3888.7 |

## What the clocks include

[app.py](app.py) sends the real shortcut to the release desktop app. [desktop.py](desktop.py) observes the other applications over AT-SPI and X11. The app has no benchmark-only dispatch path. The separate [Rust driver](../../LinuxWindows/crates/lokalbot-engine/examples/shadow_control.rs) seeds the isolated meeting and exercises native safeguards. Driver acknowledgments are excluded from every latency result.

- Each input timestamp is sampled with the monotonic clock immediately before XTest sends the chord, Return, release or approval click. The observer polls state at roughly 1 ms intervals plus call time. Finding the active review window uses a 30 ms polling interval plus shell calls. Those delays are in the results.
- For Writer, each triplet shuffles a native keyboard shortcut, a typed instruction and a spoken one with seed `20261215`. Across 36 triplets, Bold, Italic and Underline each appear 12 times per path. The same text in the second paragraph stays selected. Checks include the expected text attribute, toolbar state, foreground app, selected paragraph text and untouched first paragraph.
- The visible pass hashes a small in-memory X11 crop of the selected text in Writer. The time is the first sample equal to the settled image 150 ms after a style change. The image must differ from the starting image and match the last three samples. A separate pass omits image sampling. The PDF and editor results use their actual zoom percentage and text. Escape measures focus returning to the unchanged editor. It does not measure the exact instant an in-flight operation becomes ineligible.
- Meeting preview timing includes finding the active review window and sampling the draft text area. The observer times the start of a stable run of matching images with visible detail. It requires at least three identical samples over 10 ms, observes for at least 180 ms, and fails after two seconds without stability. The final images must differ between draft and revision. Pilot runs exposed two observer errors. A fixed 180 ms cutoff could miss the final image. Checking a window title and then asking for the current window again could sample the editor during a preview transition. The observer now follows one verified incoming window ID through geometry, paint and approval. The tables use only the final observer and one release binary. The test harness discards image data. The isolated desktop logged a few X11 `BadWindow` property queries during transitions and PulseAudio client disconnects during speech runs. A failed window query cannot satisfy the observer. Both voice groups completed with all destination checks passing. No image capture is needed by the feature. These are virtual display timings. Physical scanout, audio hardware and a human deciding what to say or approve are outside the measurements.
- A scripted tap is held for 60 ms. The typed path waits 120 ms after prompt detection, types with xdotool and waits 80 ms before Return. For literal insertion the script pauses 150 ms after review opens and 80 ms after moving to **Insert**. Voice holds include a 680 ms startup allowance, virtual microphone playback, and a 130 ms pause before release. Model preparation can overlap speech. After draft detection, the script allows 500 ms before revising and 250 ms after revision, plus a 120 ms pointer pause before **Insert**. During typed revision it also clicks **Insert** while the revision instruction is pending and checks after 200 ms that the editor is unchanged before submitting with Return. Full-task timings include those waits.
- The first use of a model in each fresh Linux app process is marked `cold`. This includes any loading still outstanding at release. The OS file cache was not flushed. The Mac speech test measures preparation separately. Its draft test starts with ASR ready. The first writing request starts a writing model. The warm Mac revision rows include the first revision because it follows that initial draft.
- p50 is the median. p95 uses the observation at rank `ceil(0.95 × n)`. Each interval is calculated directly from paired timestamps. Summing the medians of different intervals would produce a different statistic. The short runs and two repeated voices describe this workload only. The p95 for 30 samples is the second-slowest result. The Excalidraw timeline is one complete observation. It uses the 16th of 30 warm two-turn runs ordered by full duration so the segments add up to the displayed total before rounding.

## Reproduction

Run desktop UI tests only on an isolated Linux runner. All paths below are relative to the repository root. The runner used Ubuntu 24.04.5 x86-64, an AMD Ryzen 7 9700X with 8 cores and 16 threads, 64 GB of installed memory, Rust 1.99.1 and the CPU backend of llama.cpp b12977. It was a shared machine, with no special CPU affinity or frequency settings. Xvfb ran at 1440 × 900 with Xfwm4 4.18 and the compositor disabled. The apps were LibreOffice Writer 24.2.7 with GTK3, Evince 46.3.1 and Mousepad 0.6.1. Graphics used Mesa software Vulkan. Results depend on these versions, desktop theme, language, screen size and keyboard layout.

Start with the [Linux build dependencies](../../LinuxWindows/README.md#build-from-source). Use the system Python 3.12 with GI and AT-SPI bindings. The runner also needs Xvfb and xauth, XTest, XInput 2.1, XRes, D-Bus, AT-SPI, xfwm4, xdotool, xsel, strace, Mesa lavapipe, the listed apps, PipeWire with PulseAudio compatibility, pactl, paplay and the ALSA Pulse plug-in. [virtual_audio.py](virtual_audio.py) configures WirePlumber 0.4 and verifies that the only sources are the synthetic microphone and its monitor. The measured versions were PipeWire 1.0.5 and WirePlumber 0.4.17.

On a Mac with the offline Samantha and Karen voices installed, generate the 26 synthetic speech fixtures. Copy only the generated audio directory to the same relative path on the test runner. The generated PCM can differ across voice or OS versions.

```sh
bash Benchmarks/ShadowControl/voices.sh
```

On the runner, build the app and driver. [prepare.sh](prepare.sh) is a separate setup step. It fetches pinned model files and the runtime if absent, and checks SHA-256 before use. The timed sessions run from preinstalled assets. Linux uses Qwen3-ASR 0.6B LokalBot v1 Q8_0 with its audio projector and Qwen3.5 2B LokalBot v4 Q4_K_M. The writer uses temperature zero, reasoning off and up to 160 generated tokens.

```sh
(cd LinuxWindows && cargo build --release --locked -p lokalbot-app --bin lokalbot -p lokalbot-engine --example shadow_control)
bash Benchmarks/ShadowControl/prepare.sh
```

[run.sh](run.sh) starts a private X server and D-Bus session with a new home, app settings, library and runtime directory under `Local/`. It leaves the synthetic home, logs and trial records there for inspection. Give it a short checkout path so audio sockets fit. The driver refuses a home without the fixture marker. Use the following commands from a clean shell with no `SHADOW_*` variables set.

```sh
set -eu
bench=Benchmarks/ShadowControl
out=$(mktemp -d "$PWD/Local/replay.XXXXXXXX")
bash "$bench/run.sh"
SHADOW_MEMORY=1 SHADOW_DRAFT=1 bash "$bench/run.sh" --app
SHADOW_DRAFT=1 SHADOW_SOURCE=1 bash "$bench/run.sh" --app
SHADOW_DRAFT=1 SHADOW_INTERRUPTS=1 SHADOW_AUDIT=1 bash "$bench/run.sh" --app
SHADOW_GUIDE=1 bash "$bench/run.sh" --app
SHADOW_SAFETY=1 bash "$bench/run.sh" --app
SHADOW_COUNT=1 SHADOW_AUDIT=1 bash "$bench/run.sh" --app
SHADOW_COUNT=1 SHADOW_AUDIT=1 SHADOW_DRAFT=1 SHADOW_REVISE=revise SHADOW_VOICE_DRAFT=yesterday bash "$bench/run.sh" --app
SHADOW_NO_MODELS=1 SHADOW_AUDIT=1 SHADOW_DRAFT=1 bash "$bench/run.sh" --app
SHADOW_COUNT=31 SHADOW_DRAFT=1 SHADOW_REVISE=typed bash "$bench/run.sh" --app > "$out/typed.out"
SHADOW_COUNT=36 SHADOW_PAINT=1 bash "$bench/run.sh" --app > "$out/paint.out"
SHADOW_COUNT=36 bash "$bench/run.sh" --app > "$out/direct.out"
SHADOW_COUNT=36 SHADOW_SPOKEN=1 bash "$bench/run.sh" --app > "$out/spoken.out"
SHADOW_COUNT=31 SHADOW_DRAFT=1 bash "$bench/run.sh" --app > "$out/draft.out"
SHADOW_COUNT=31 SHADOW_DRAFT=1 SHADOW_REVISE=revise SHADOW_VOICE_DRAFT=yesterday bash "$bench/run.sh" --app > "$out/revise.out"
SHADOW_COUNT=31 SHADOW_DRAFT=1 SHADOW_REVISE=first SHADOW_VOICE_DRAFT=yesterday bash "$bench/run.sh" --app > "$out/first.out"
uv run --no-project python "$bench/report.py" "$out"/*.out
```

The extra transition check repeats the typed revision command with `SHADOW_COUNT=44` and leaves that output outside the timed set.

On macOS the benchmark uses an isolated unit test runtime, already installed Qwen3-ASR 1.7B LokalBot v3 Q8_0 and the default Qwen3.5 4B LokalBot v4 Q4_K_M. The writing model is copied into a temporary library with a synthetic meeting. The benchmark closes the test servers after use. Xcode needs the project and its normal build dependencies. The ordinary UI suite is excluded.

```sh
set -eo pipefail
export TEST_RUNNER_LOKALBOT_SHADOW_AUDIO="$PWD/Local/ShadowControlBench/audio"
xcodebuild -project LokalBot.xcodeproj -scheme LokalBot \
  -destination "platform=macOS,arch=arm64" \
  -derivedDataPath "$(bash Scripts/test/unit-tests.sh --derived-data-path)" \
  -skip-testing:LokalBotUITests -only-testing:LokalBotBenchmarks/ShadowVoiceBenchmarks/testLocalSpeechToCommand \
  -only-testing:LokalBotBenchmarks/ShadowVoiceBenchmarks/testLocalVoiceDraftAndRevision \
  test 2>&1 | tee Local/ShadowControlBench/mac.log
uv run --no-project python Benchmarks/ShadowControl/report.py Local/ShadowControlBench/mac.log
```

Check that both opt-in tests ran. An unavailable fixture can skip an Xcode benchmark. Run the following to recompute the recorded tables without any models or GUI.

```sh
uv run --no-project python Benchmarks/ShadowControl/report.py
```

[results.json](results.json) contains per-trial intervals in milliseconds, success flags, the expected counts, the four aggregate process readings and the release binary hashes. [report.py](report.py) checks counts for the recorded dataset and exits with an error on a failed trial. Standalone output files describe only the rows they contain, so also check the suite exit codes and counts on a new run. [linux-source.sha256](linux-source.sha256) records the source delta used on Ubuntu, including the driver and synthetic replay code. [audio.sha256](audio.sha256) identifies the exact speech fixtures. Use `sha256sum -c` from the root to check either manifest.
