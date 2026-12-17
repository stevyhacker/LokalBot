# Hands-free Local Shadow on a live desktop

See [Automatic mode and the matched Qwen comparison](AUTOMATIC.md) for the current model selection rules and measurements. The results below describe the earlier hands-free implementation. For a fresh run of this earlier suite, use a checkout of [`7ea2c384`](https://github.com/stevyhacker/LokalBot/commit/7ea2c3849c643e804f5a0fbc2f3a6e84f13425ac). Its 67 source files match the original manifest.

On a Ryzen 7 9700X running Ubuntu X11, a spoken formatting command changed the selected text in LibreOffice Writer **416 ms after speech ended** at the warm median. From the start of speech the median was **1.28 s**. Comparing two views took **2.45 s after speech**. Asking for a meeting draft, revising it and approving it took **8.98 s** from the first word to the verified edit, including the time spent speaking and reviewing.

[Editable Excalidraw board](Local-Shadow.excalidraw) · [Raw observations](live-results.json) · [Feature and permissions](../../Docs/decisions/0025-shadow-mode.md#local-shadow) · [Reproduce](#reproduce)

## Same-machine comparison

The 15 December 2026 run compared the hands-free desktop at [`13e697d4`](https://github.com/stevyhacker/LokalBot/commit/13e697d42d3f01067e712fcf36078869e773c164) with the prior hold-to-speak desktop at [`f418ffea`](https://github.com/stevyhacker/LokalBot/commit/f418ffea9916bfd4032fca4049cf4e55f62edc12). Both builds applied all 36 Writer commands correctly. The hands-free build reduced the median wait after speech by **103.3 ms (19.9%)** on the 35 subsequent commands with identical voices, phrases and order. The prior build needed a scripted release. Its 175.6 ms release-to-repaint median omits the time between finishing speech and releasing. These results apply to the two LokalBot builds and this replay. We did not time OpenAI’s Skydive.

The suite verified **404 observations** across 14 live sessions and one previous-build process. These include 14 activations, 354 live spoken events and 36 previous-build commands. Spoken events also include interruptions, intentional refusals and stops. Each workflow had to finish with its app still running. One utterance can be part of a larger task.

All table times are in **milliseconds** unless noted. The first Writer command in each process is separated out below. The other command rows include all repeats.

| Task and observed endpoint | n | From speech end p50 | p95 | From speech start p50 | p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Hands-free Writer, selected text repaint after first use | 35 | 415.8 | 439.8 | 1277.2 | 1375.1 |
| Previous hold, selected text repaint after first use | 35 | 519.1 | 589.7 | 1381.3 | 1480.4 |
| Hands-free Writer, including first use | 36 | 415.4 | 439.8 | 1243.3 | 1375.1 |
| Previous hold, including first use | 36 | 519.6 | 589.7 | 1381.3 | 1480.4 |
| Evince zoom value | 36 | 409.8 | 444 | 1001.7 | 1089.9 |
| Select Northwind, confirmation card | 12 | 415.6 | 434.6 | 1487.5 | 1568.9 |
| Make this bold or turn it off, Writer pixels | 24 | 409.5 | 436.3 | 1193.5 | 1435 |
| Clear selection, confirmation card | 12 | 416.3 | 426.1 | 1449.9 | 1500.3 |
| Stop, session card closes | 8 | 338.7 | 379.4 | 843.5 | 878.4 |
| Stop while reading an image, card closes | 6 | 399.6 | 428.6 | 1325.6 | 1356 |

## Screen understanding and writing

The 11-observation rows exclude the first use of that answer path in a fresh process. Other rows include all repeats. The 13th literal proposal was cancelled. “Yes”, “Do not confirm insert” and “Do not insert the draft” left the first proposal pending. After the spoken editor answer had been inserted, “Select Northwind” found multiple matches and left the text unselected in all 12 repetitions.

| Task and observed endpoint | n | From speech end p50 | p95 | From speech start p50 | p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Read a named field in Mousepad, answer | 11 | 1035.4 | 1235.2 | 3166 | 3267.3 |
| Read the project label in a raster, vision model absent | 11 | 625.5 | 672 | 2739.9 | 2797.7 |
| Read the square color, answer | 11 | 1523.7 | 1708.6 | 3057.9 | 3242.6 |
| Compare two views, answer | 12 | 2454.9 | 2504.5 | 3768.3 | 3922.2 |
| Ask about the new color, answer | 12 | 1544.4 | 1674.5 | 2725.5 | 2811 |
| Read the project label in the same visual session | 12 | 1016.8 | 1085.5 | 3125.3 | 3182.7 |
| Insert that, review | 12 | 376 | 416.9 | 1165.6 | 1249.5 |
| Insert the answer, verified insertion card | 12 | 377.6 | 423.2 | 1402.6 | 1501.7 |
| Insert hello there, review | 13 | 411.6 | 425.5 | 1417.9 | 1503.4 |
| Confirm literal text, verified insertion card | 12 | 381.8 | 418.5 | 1404.3 | 1500.7 |
| Draft from yesterday’s Northwind meeting, review | 11 | 1151.3 | 1208.4 | 4362.6 | 4410.4 |
| Keep only the first sentence, updated review | 12 | 429.7 | 436.7 | 2089.5 | 2141.9 |
| Confirm revised draft, verified insertion card | 12 | 382.5 | 412.6 | 1405 | 1495.3 |

### Full workflows

The clock starts at the first voiced sample and ends at the verified insertion card. It includes speech, response times, automated reading of the reviews, scripted pauses and startup of the following clips. These 11 warm flows per task exclude the initial flow. The first literal flow includes three extra deliberate refusals. The first meeting flow took 10.50 s.

| Complete spoken sequence | n | p50 | p95 | Slowest |
| --- | ---: | ---: | ---: | ---: |
| Dictate literal text → approve | 11 | 3464.8 | 3519 | 3519 |
| Ask about a field → review the answer → approve | 11 | 6583.9 | 6655.1 | 6655.1 |
| Request meeting draft → revise → approve | 11 | 8982.9 | 9056.9 | 9056.9 |

The [third Excalidraw frame](Local-Shadow.excalidraw) follows the actual median meeting flow, run 10 of 12 with Karen. The 8.98 seconds break down into 6.01 s of speech, 1.97 s from the three speech endings to their cards and 1.00 s between turns. The first request asked for two lines from yesterday’s Northwind decision. “Keep only the first sentence” removed the second sentence. Only “Insert the draft” changed the editor.

### Activation and first use

The first clock starts with the foreground application and LokalBot already running. Listening means the input is open and a permitted frame was captured. Local model preparation can overlap the first utterance. The mixed first-turn row includes the harness checking Listening and starting playback. The first endpoint depends on the scenario. In the six interruption runs it is the Reading indicator.

| Observation | n | p50 | p95 | Slowest |
| --- | ---: | ---: | ---: | ---: |
| Shortcut press to Listening | 14 | 138.5 | 269.4 | 269.4 |
| Shortcut press through first observed endpoint, mixed tasks | 14 | 2081.8 | 6524 | 6524 |

| First request in this category | End to result | Start to result | Later median from end |
| --- | ---: | ---: | ---: |
| Writer pixels, hands-free | 404 | 1013.3 | 415.8 |
| Writer pixels, previous hold | 569.7 | 1184.3 | 519.1 |
| Mousepad field | 2973.6 | 5000.3 | 1035.4 |
| Raster label, vision absent | 2369 | 4401.1 | 625.5 |
| Color answer | 3446 | 4979.9 | 1523.7 |
| Meeting review | 2969.7 | 6163.2 | 1151.3 |

### Independent desktop observations

Attribute and editor clocks start at speech end unless the row names the shortcut. The editor value is checked in Mousepad separately from the card. The press and release clocks apply to the prior build.

| Observation | n | p50 | p95 | Slowest |
| --- | ---: | ---: | ---: | ---: |
| Writer formatting attribute, hands-free after first use | 35 | 398.5 | 420.5 | 427 |
| Writer formatting attribute, previous hold after first use | 35 | 510.5 | 577.7 | 579.3 |
| Previous hold, release to selected text repaint | 35 | 175.6 | 225.4 | 257.5 |
| Previous hold, shortcut press to repaint | 35 | 2092.7 | 2181 | 2195.5 |
| Mousepad literal text change after approval | 12 | 341.5 | 402.8 | 402.8 |
| Mousepad screen answer change after approval | 12 | 375 | 412.9 | 412.9 |
| Mousepad meeting draft change after approval | 12 | 378.3 | 412.7 | 412.7 |

## What the clocks include

The replay drives the release app in a real X11 session on a virtual display. The virtual microphone carries actual speech waveforms through PipeWire and the app’s Linux input stack. No request is injected into the parser, speech model or action handler. The test prepares a window, then taps **Ctrl+Alt+J** once. Every subsequent command in the live timing set, including confirmation, cancellation and stop, arrives as audio. In the canvas test a separate fixture repaints its own window while the user speaks or waits. Safety tests deliberately interrupt the session with other input.

- [live_audio.py](live_audio.py) plays each clip and independently reads the same microphone with `parec` in 10 ms blocks of signed 16 kHz mono PCM. The first and last samples with magnitude at least 328 define the speech interval, including pauses within it. Arrival times use the same monotonic clock as the desktop observer with a sample offset within the packet. This is an estimate at the virtual source. It omits physical microphone and panel latency. PipeWire buffering, packet scheduling and polling affect the readings.
- The **last sample** columns include turn detection, remaining ASR, intent resolution, local inference where needed, native action and observation. The detector can begin recognition after 160 ms of quiet and completes a turn after 360 ms. Its adaptive speech threshold differs from the observer’s fixed threshold. A quiet tail can overlap endpoint detection. The **first sample** columns also include speaking. Percentiles are calculated independently on individual trials. Differences between columns need not equal the median speech duration.
- [live.py](live.py) samples Writer’s selected text region roughly every 2 ms. It timestamps the first frame matching the final changed pixels and checks that the last three match, formatting attributes are correct, the selection and document text are intact, and the intended toolbar toggle alone changed. It separately measures the first accessible attribute observation. The previous build receives a scripted hold about 680 ms before starting playback and a release about 130 ms after the player exits. This is one reproducible release policy. Human release timing will vary.
- For Evince the endpoint is the changed zoom percentage over AT-SPI. For the editor the observer checks the document through AT-SPI and separately timestamps the success card. For status, review and answer cards it samples window pixels with a 5 ms sleep between reads. It records the change time of a stable frame whose text subsequently passes OCR checks. The stability wait and OCR check do not extend that frame’s timestamp. They can delay noticing another frame or playing the next clip. Stop is timed to the card closing. The raw fields `ms`, `end_to_paint_ms` and `voice_to_paint_ms` use the relevant endpoint, including the annotated accessibility endpoint for zoom.
- [canvas.py](canvas.py) displays a raster with a changing square and a project label. The test asks about the color, waits for the Reading card, turns the square green, then checks the answer against the original view. After changing to the other final color it asks what changed. The reply must mention the original and new colors and omit green. It then asks a follow-up about the current color and reads the label. A separate process tests the label with no vision model installed. The marker check measures its position relative to the window.
- `n` counts observations. p50 is the median. p95 uses the nearest rank, so p95 is the slowest observation in small groups. The first use of each measured model path is shown separately where indicated. File caches were left intact. The measured voices are the offline Samantha and Karen voices in English. These semantic checks cover the fixtures. They do not measure accuracy in a noisy room, open-ended task success or speaker identification.

Across 390 spoken events the largest gap between microphone monitor packets was 21.27 ms. The p95 absolute difference between voiced duration by sample count and by monitor time was 3.57 ms, with a maximum of 4.68 ms. This checks clock consistency, without measuring any fixed audio-stack offset.

## Local processing, interruption and memory

A separate instrumented replay ran 15 scenarios against the same hands-free release with fictional remote transcription and writing endpoints configured and approved. The synthetic home disabled unrelated capture, sharing and indexing. The timing tables above exclude these runs.

- `strace -D -f` followed the app and its descendants for `connect`, `sendto` and `sendmsg`. The 103 observed calls with an IP destination all used `127.0.0.1`. There were no such addresses for an excluded app or absent models. The latter showed the installed-models message without starting capture or fetching weights. This check covers the observed calls, processes and interval. It cannot establish the behavior of the entire OS or other apps.
- In each scenario the clipboard sentinel survived. The disposable home had no WAV files. None of the selected synthetic content markers or inline JPEG prefixes appeared in the desktop and app logs checked by [app.py](app.py). The app stopped when the fixture posted a synthetic password on screen. Recognition is fallible. Screen questions and private content still require care.
- Guide mode left Writer’s selection and formatting unchanged. Approval before the last page was refused. After “Next page”, “Previous page”, “Next page” and a fresh approval, the full long text appeared. Escape, pointer movement and a window switch each cancelled pending approval without an insertion. A requested screen reply was reviewed and then cancelled with the buffer unchanged.
- A new spoken question interrupted an in-progress visual answer. The card described the newly red square and stayed red after the cancelled reply had time to complete. The long timed canvas run separately checked that overnight review produced no review file during the session. A fresh process also passed 12 consecutive start and spoken-stop cycles.

| Scenario | IP calls | Scenario | IP calls | Scenario | IP calls |
| --- | ---: | --- | ---: | --- | ---: |
| `excluded` | 0 | `pages` | 9 | `interrupt` | 5 |
| `secret` | 1 | `compose` | 8 | `editor` | 9 |
| `missing` | 0 | `redirect` | 10 | `grounded` | 12 |
| `guide` | 6 | `draft` | 8 | `ocr` | 7 |
| `safety` | 4 | `canvas` | 13 | `writer` | 11 |

These are process-tree snapshots in **GiB of PSS / RSS** approximately 450 ms after each stage in the instrumented runs. Proportional set size apportions shared pages. Resident set size sums them per process. The readings include software rendering and the app’s model workers.

| Workload | Before | Listening | First result | After stop |
| --- | ---: | ---: | ---: | ---: |
| Writer after Bold | 0.23 / 0.28 | 1.54 / 1.61 | 1.53 / 1.60 | 1.57 / 1.64 |
| Literal insertion review | 0.23 / 0.29 | 1.50 / 1.56 | 1.54 / 1.60 | 1.54 / 1.61 |
| Meeting draft | 0.23 / 0.29 | 1.50 / 1.56 | 3.71 / 3.79 | 3.71 / 3.79 |
| Color answer | 0.23 / 0.29 | 1.50 / 1.56 | 4.27 / 4.36 | 4.42 / 4.51 |

Stopping ends live input and clears the active session state. Inference workers can remain resident for reuse. The readings do not measure peak usage or prove that memory was securely erased. An independent recorder or the destination app may keep its own copy of material under its own settings. See [privacy boundaries](../../PRIVACY.md#shortcuts-writing-assistants-and-handoffs).

## Mac speech path

On an Apple M4 Max with 48 GiB of unified memory and macOS 27.2.1, the [non-UI benchmark](../../LokalBotBenchmarks/Engines/ShadowVoiceBenchmarks.swift) recognized all 56 [paced clips](live-mac.csv) as the expected intent and target. Installed Qwen3-ASR 1.7B LokalBot v3 took 2.81 s to prepare in the isolated test runtime. The median from speech end to intent was **363.2 ms** and p95 was 375.2 ms. From the start of speech the median was 1348.2 ms and p95 was 2495.8 ms.

This component replay paces 20 ms blocks of the same synthetic audio through the Mac speech detector, recognition and parser. Its clock starts at the scheduled first or last voiced sample. Maximum block delivery lag before the result was 15.5 ms. The test checks that each clip produces one expected intent. For spoken names, the target checks use the app’s whole-word selection and meeting lookup rules. For instance, both “North Wind” and “Northwind” can resolve to the same unique label. The test excludes microphone hardware, screen capture, model answers, native editing and rendering. Windows and Mac have no full desktop timing in this report.

After generating the clips in [Reproduce](#reproduce), run this single benchmark on a Mac with the local speech model installed and the regular project and unit test dependencies available.

```sh
set -eo pipefail
export TEST_RUNNER_LOKALBOT_SHADOW_LIVE_AUDIO="$PWD/Local/ShadowControlBench/audio"
xcodebuild -project LokalBot.xcodeproj -scheme LokalBot \
  -destination "platform=macOS,arch=arm64" \
  -derivedDataPath "$(bash Scripts/test/unit-tests.sh --derived-data-path)" \
  -only-testing:LokalBotBenchmarks/ShadowVoiceBenchmarks/testPacedLiveSpeech \
  -skip-testing:LokalBotUITests -skip-testing:LokalBotTests test 2>&1 | tee Local/ShadowControlBench/paced.log
grep '^Shadow live prepare' Local/ShadowControlBench/paced.log
awk 'BEGIN {OFS=","; print "clip,start_to_intent_ms,end_to_intent_ms,delivery_lag_ms,matched"}
    /^Shadow live clip / {print $4,$5,$6,$7,$8; seen[$4]++; n++; if ($8 != "true" || seen[$4] != 1) bad=1}
    END {exit (bad || n != 56)}' Local/ShadowControlBench/paced.log > Local/ShadowControlBench/paced.csv
```

## Reproduce

The checked-in [trial records](live-results.json) contain binary hashes, labels and timings. There are no recordings, images or transcripts. Use [live_report.py](live_report.py) with the standard library to check the sequence, successful endpoints and clocks before computing percentiles. Run from the repository root.

```sh
uv run --offline --no-project python Benchmarks/ShadowControl/live_report.py
```

For a fresh replay, use a disposable Linux x86-64 runner with a short checkout path. The measured machine ran Ubuntu 24.04.5 with a Ryzen 7 9700X, 8 cores, 16 threads and 64 GB of RAM. It was shared, with no CPU pinning. Rust 1.99.1 built both releases. Xvfb at 1440 × 900, Xfwm4 without compositing and Mesa software Vulkan hosted LibreOffice Writer 24.2.7, Evince 46.3.1 and Mousepad 0.6.1. See the [desktop dependencies](REPORT.md#reproduction). This test also uses XComposite, GTK 3 and GdkPixbuf GI bindings, Pillow, DejaVu Sans, Tesseract 5.3.4 and its English data. The desktop fixture uses the system Python with GI bindings.

Generate only synthetic audio on a machine with both macOS voices installed. Copy the resulting `Local/ShadowControlBench/audio` directory to the same relative location on the runner. Voice assets may differ by OS version. The two audio manifests identify the exact 80 files used here.

```sh
bash Benchmarks/ShadowControl/voices.sh
bash Benchmarks/ShadowControl/live-voices.sh
```

On the isolated runner use a clean shell with no `SHADOW_*` overrides. The [source manifest](live-linux-source.sha256) covers the changed Rust crate files against `f49206ad`, workspace manifests, fixtures and harness. The app runs with the CPU backend of llama.cpp b12977, Qwen3-ASR 0.6B LokalBot v1 Q8_0 with the speech projector, Qwen3.5 2B LokalBot v4 Q4_K_M for writing and the optional Qwen3.5 2B Q4_K_M with an F16 vision projector. The [setup step](prepare.sh) downloads pinned assets if missing and verifies hashes before the replay. Builds and setup require network access unless cached. The measured sessions use installed files.

```sh
set -eu
bench=Benchmarks/ShadowControl
root=Local/ShadowControlBench
previous=f418ffea9916bfd4032fca4049cf4e55f62edc12
sha256sum --quiet -c "$bench/live-linux-source.sha256" "$bench/audio.sha256" "$bench/live-audio.sha256"
mkdir -p "$root/baseline"
prior=$(mktemp -d "$PWD/Local/prior.XXXXXXXX")
git archive "$previous" LinuxWindows LokalBot/Resources/SampleMeeting LokalBot/Resources/pi \
    .agents/skills/lokalbot-cli/SKILL.md Companion/protocol/fixtures Benchmarks/ShadowControl | tar -x -C "$prior"
(cd "$prior/LinuxWindows" && cargo build --release --locked -p lokalbot-app --bin lokalbot)
cp "$prior/LinuxWindows/target/release/lokalbot" "$root/baseline/lokalbot"
(cd LinuxWindows && cargo build --release --locked -p lokalbot-app --bin lokalbot -p lokalbot-engine --example shadow_control)
SHADOW_LIVE_VISION=1 bash "$bench/prepare.sh"
out="$root/live-run"
bash "$bench/live-suite.sh" "$out"
uv run --offline --no-project python "$bench/live_report.py" "$out" --save "$out/results.json"
```

Choose a new output directory on repeat runs. [live-suite.sh](live-suite.sh) executes the workloads serially with tracing disabled. [run.sh](run.sh) sets up a new home, library, audio server and D-Bus session for each process. Keep the disposable homes and logs under `Local/` private. Run the separate instrumented checks after timing, on the same build.

```bash
set -eu
for name in excluded secret missing guide safety pages compose redirect draft canvas interrupt editor grounded ocr writer; do
    count=1
    options=()
    case "$name" in
        guide) options+=(SHADOW_GUIDE=1) ;;
        missing) options+=(SHADOW_NO_MODELS=1) ;;
        writer) count=6 ;;
    esac
    if [ "$name" != ocr ]; then options+=(SHADOW_LIVE_VISION=1); fi
    env "${options[@]}" SHADOW_CASE="$name" SHADOW_COUNT="$count" SHADOW_AUDIT=1 SHADOW_MEMORY=1 \
        SHADOW_DRAFT=1 bash Benchmarks/ShadowControl/run.sh --live
done
SHADOW_CASE=stress SHADOW_COUNT=12 SHADOW_DRAFT=1 SHADOW_LIVE_VISION=1 bash Benchmarks/ShadowControl/run.sh --live
```
