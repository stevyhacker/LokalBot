# Automatic model selection for Local Shadow

**Use Qwen3.5 2B on this CPU.** It returned a visible result sooner in all 104 matched requests. At the median, a warm answer appeared 1.90 seconds after speech ended with 2B and 5.87 seconds with Qwen4. Both passed 93 of 104 reviewed requests. Qwen4 did better at comparing suppliers and summarizing a changing schedule in Writer. It also made unrequested commitments in all eight invitation replies.

[Open the editable Excalidraw diagram](Automatic.excalidraw) · [Read the routing decision](../../Docs/decisions/0025-shadow-mode.md#choosing-the-hands-free-model) · [Mousepad and Evince results](comparison-results.jsonl) · [Writer results](briefing-results.jsonl)

In **Settings → Ask → Use Local Shadow → Hands-free session → Model**, choose **Automatic**, **Qwen3.5 2B** or **Qwen4 35B-A3B**. Automatic is the default. Hands-free access, document changes and meeting drafts still require separate consent. On activation, Shadow picks one model for window questions, writing and generated revisions. It keeps the choice until the session ends.

- Automatic uses Qwen4 only with the full installed pair, sufficient memory, an eligible accelerator and no recent slowdown. The current thresholds are 48 GiB on Apple silicon, or about 48 GiB of RAM and at least 24,000 MiB of VRAM on a supported CUDA or Vulkan PC. A failed generation or two consecutive slow requests favor the smaller option next time. Shadow times loading and generation together. It treats 1 s or more for text or one image and 2 s or more for two images as slow.
- Otherwise, Automatic selects the installed 2B pair. Without a suitable pair, it can still answer from visible text using an installed local writer. Direct commands can work without a writer.
- A manual choice needs its own weights and projector. Selecting a model does not download anything. The user can download missing files separately. Changing the setting ends the active session.

## Results on Ubuntu X11

Each model faced the same 104 requests in three real applications. The table gives **median / p95** from the last voiced sample to the first visible result unless otherwise indicated. The clocks include recognition, model loading when necessary, generation and painting. Incorrect answers are timed too. Scores include the [review of disputed results](comparison-review.csv). The raw files preserve the original automatic scores.

| Measured across both suites | Qwen3.5 2B | Qwen4 35B-A3B |
| --- | ---: | ---: |
| Correct model turns | 93/104 (89.4%) | 93/104 (89.4%) |
| First request after launch, n = 16 | 3.21 s / 3.99 s | 16.98 s / 19.18 s |
| Warm request, n = 88 | 1.90 s / 2.65 s | 5.87 s / 8.80 s |
| Warm, successful answers only | 1.74 s / 2.61 s | 4.66 s / 8.97 s |
| All turns from speech end | 2.01 s / 3.47 s | 6.42 s / 17.77 s |
| All turns from speech onset | 4.23 s / 5.55 s | 7.92 s / 19.42 s |
| Correct warm replies within 2 s of speech end | 49/88 | 0/88 |
| Correct edits per attempted workflow | 25/32 (78.1%) | 20/32 (62.5%) |
| Model server peak RSS, median | 2.94 GiB | 35.33 GiB |

Both models passed 86 of the same tasks. Only 2B passed 7, only Qwen4 passed 7, and both missed 4. In the 88 warm pairs, 2B was faster 88 times. The median difference within a pair was 3.73 s in favor of 2B. The suites repeat task types, so these are descriptive results for this workload.

### Mousepad and Evince

These medians include first use. The first request is a project lookup in half the cases and a color question in the rest. The diagram separates warm times for those tasks.

| Spoken task | 2B correct | 2B median | Qwen4 correct | Qwen4 median |
| --- | ---: | ---: | ---: | ---: |
| Read the project in Mousepad | 8/8 | 1.51 s | 8/8 | 8.74 s |
| Draft an invitation reply | 7/8 | 1.90 s | 0/8 | 6.02 s |
| Draft from meeting notes | 8/8 | 1.37 s | 8/8 | 3.01 s |
| Remove the follow-up and keep the decision | 8/8 | 1.35 s | 8/8 | 2.79 s |
| Name the large shape’s color | 8/8 | 2.14 s | 8/8 | 10.40 s |
| Compare two PDF views | 8/8 | 2.60 s | 8/8 | 6.76 s |
| Answer the color follow-up | 8/8 | 1.64 s | 8/8 | 4.23 s |
| Read the project in the PDF | 8/8 | 1.04 s | 8/8 | 2.91 s |
| **All model turns** | **63/64** | **1.62 s** | **56/64** | **4.14 s** |

### LibreOffice Writer

The manager question starts a model server in each new process. The other four requests use that server.

| Spoken task | 2B correct | 2B median | Qwen4 correct | Qwen4 median |
| --- | ---: | ---: | ---: | ---: |
| Identify the project manager | 8/8 | 3.49 s | 8/8 | 17.99 s |
| Find the new delivery day | 8/8 | 2.03 s | 8/8 | 6.38 s |
| Calculate the missing boxes | 8/8 | 2.34 s | 8/8 | 7.94 s |
| Choose the lower supplier quote | 2/8 | 2.33 s | 6/8 | 7.14 s |
| Summarize the project manager and due day | 4/8 | 2.53 s | 7/8 | 8.12 s |
| **All model turns** | **30/40** | **2.38 s** | **37/40** | **7.71 s** |

### Where the scores differ

The automatic checks gave 2B **95/104** and Qwen4 **92/104**. Reviewing the answers and the actual insertions changed five answer scores and three workflow scores. The [ledger](comparison-review.csv) records each decision. After review, both models scored **93/104**, with different failures.

- **Invitation replies** account for the entire seven-answer gap in Mousepad and Evince. The prompt gives no decision to accept or decline. Qwen4 promised to follow up. The editor exposed one promise that card OCR missed. One 2B reply also accepted an invitation. In three meeting drafts, 2B repeated information even though the required facts were present.
- **Supplier choice** was correct in six of eight plans with Qwen4 and two of eight with 2B. For example, 2B said the quote of 55 USD was lower than 42 USD. The task checks the supplier name. One Qwen4 answer compared the amounts correctly but called Peak “Peek”. We kept this as a miss. Two others gave the right supplier and the wrong amount. We checked these cases separately in the editor.
- **Summaries** explain the other three answers in Qwen4’s favor in Writer. Two correct Qwen4 drafts put the old date first when explaining a change. One 2B summary had the right day but described a project start instead of the deadline.

The difference in aggregate accuracy is sensitive to the choice of tasks and to how ambiguous answers are scored. The comparison supports choosing 2B for latency on this CPU. It does not establish equivalent ability.

### Checking the supplier answers in Writer

We ran a separate check to distinguish errors in the answers from errors reading the result card. The app wrote the supplier answer into the document after review. The [resulting text](quote-check.csv) comes from Writer’s accessibility interface. These are new observations and do not replace the 104 primary requests.

All **16** answers reached the document. Both models repeated the same supplier outcomes as the first run. When the supplier had to be correct and the answer could contain no wrong price, **2B passed 2/8 and Qwen4 passed 4/8**. Qwen4 named Oak and Winter correctly but wrote 65 USD for 85 USD and 62 USD for 82 USD. Both wrote 64 USD for Stone’s 84 USD in another plan. This confirms that the errors reached the editor. The replay cannot separate the app’s own screen recognition errors from errors made during generation.

<details>
<summary>Repeat the supplier check</summary>

For this check, use a copy of the [Writer driver](briefing.py). Run the same eight documents in the same order with each model and stop after the fourth question (`tasks[:4]`). Keep its supplier check for insertion. Use `flite-slt` for “Insert that”, approval and stop to isolate the result from the speech issue below. Record the `quote` workflow with `inserted` from the editor. The price check requires the correct supplier and rejects any amount absent from the document’s two quotes. The user only asked for the supplier, so a name without an amount is acceptable.

</details>

### Spoken workflows and direct controls

| Complete workflow | 2B correct | 2B median / p95 | Qwen4 correct | Qwen4 median / p95 |
| --- | ---: | ---: | ---: | ---: |
| Read and insert the project name | 8/8 | 6.93 s / 8.15 s | 8/8 | 14.13 s / 21.06 s |
| Compose and insert a reply | 7/8 | 7.05 s / 7.38 s | 0/8 | 11.30 s / 16.03 s |
| Draft, revise and insert meeting text | 8/8 | 11.78 s / 12.21 s | 8/8 | 14.78 s / 16.32 s |
| Summarize and insert a Writer brief | 2/8 | 9.56 s / 10.88 s (n = 5) | 4/8 | 14.99 s / 17.51 s (n = 4) |
| All workflows | 25/32 | 8.06 s / 11.84 s (n = 29) | 20/32 | 14.51 s / 20.90 s (n = 28) |

The three Mousepad workflows and the Writer summary reuse the answers above. The clock starts at the first word of a request and includes review and spoken approval. It ends after both the edit and its verification are visible. The script approves even wrong answers in a disposable document to check what would be written. The workflow score checks the final text, the destination and the success card. An edit can pass even if an earlier response needed revision. All attempted workflows count toward accuracy. The time columns include every attempt that reached a write, even when the content was wrong.

Both models reached the editor on **28 of the same workflows**. The 2B model finished first in all 28. Restricting this to the **18 workflows both completed correctly**, the median from first word to verified edit was **9.52 s with 2B** and **15.03 s with Qwen4**. The difference within each matched pair had a median of 3.49 s.

Seven Writer attempts never reached a draft review, three with 2B and four with Qwen4. All used the RMS voice. These misses count in the workflow totals and have no completion time. A separate offline check passed the same “Insert that” audio through the app’s speech endpoint and local ASR at 16 starting offsets across a 20 ms frame. RMS produced “Inserted that” eight times. SLT produced “Insert that” all 16 times. This is a plausible cause. The live app keeps no transcript log to attribute a specific miss. The strict command rule remains in place.

After the last word of approval, the edited text appeared in 0.39 s / 0.42 s for 2B and 0.39 s / 0.46 s for Qwen4 (median / p95).

The separate control sessions started without a language model and checked that no generative server was left running. Selection and formatting in Writer passed 16/16 with 2B selected and 16/16 with Qwen4 selected. Their medians were 0.418 s and 0.421 s. Evince zoom passed 8/8 and 8/8 with medians of 0.398 s and 0.413 s. These clocks end at the observed selection card, repainted formatting or changed zoom value.

### Local processing checks

Three additional runs configured approved test origins and traced the app and its children with strace. Automatic used the 2B pair for all eight requests with both models installed on the CPU runner. The manual Qwen4 run used Qwen4 for all eight. With Qwen4 absent and 2B present, the Qwen4 pin refused the screen question and a spoken cursor movement still worked. The respective traces recorded 31, 53 and 4 IP socket events, all to loopback (127.0.0.1). Each check found the synthetic clipboard unchanged, no WAV files in the disposable library and none of the targeted content markers in the app logs. These runs are outside the timing and accuracy tables.

The initial driver omitted the repetition count for the last, missing-model check and stopped before that check. We supplied the missing argument, ran that check separately with the same binaries and verified that the two timing exports remained byte-for-byte identical.

## How we measured

The 16 December 2026 test uses the release desktop app, Mousepad 0.6.1, Evince 46.3.1 and LibreOffice Writer 24.2.7. Ubuntu 24.04.5 ran on a shared Ryzen 7 9700X with 8 cores, 16 threads and 64 GB of RAM. The apps ran at 1440 × 900 in Xvfb with Xfwm4 and software rendering. Both language models ran on the CPU with llama.cpp b12977. These measurements do not estimate Apple silicon or GPU performance.

| Stage | Local implementation |
| --- | --- |
| Listen | Same installed Qwen3-ASR 0.6B LokalBot v1 Q8_0 and Q8_0 speech projector for both models |
| Read the permitted window | X11 capture, Tesseract 5.3.4, recent text and up to two window images. Text lookups with matching OCR can skip image encoding. |
| Answer or write with 2B | Qwen3.5 2B Q4_K_M with its F16 projector, 1.95 GB of model files |
| Answer or write with Qwen4 | Qwen4 35B-A3B Q4_K_M in three files with its Q8_0 projector, 33.51 GB of model files |
| Control or insert | Local intent parsing and checked native actions. Generated text can enter a review. Only a separate approval can insert it. |

Both models receive the same task instructions, temperature zero, reasoning off and a limit of 96 output tokens for answers or 160 for drafts and generated edits. The regular 2B weights handle both vision and writing in the small-model trials. The Mousepad and Evince runs also have the LokalBot 2B text fine-tune installed as a potential fallback. The harness checks the actual weights, projector and server process after each successful generation.

### Paired trials

Eight scenarios vary the project name, invitation date, meeting decision, action, due day, shape and color transition. Two prerecorded synthetic voices each cover four scenarios. Each scenario runs once with each model in a fresh app process. Model order reverses across scenarios. Half start with the editor and half with the PDF. The harness prepares the target before the shortcut. From activation to “Stop”, input is spoken. During the change task the fixture replaces the PDF so Evince renders a different color.

A separate Writer suite uses eight warehouse launch plans and English speech generated on Linux by FFmpeg’s Flite filter with the SLT and RMS voices. Each document has a project manager and a backup, old and new delivery days, the target and received box counts, and two supplier quotes. The order of the fields varies. After the shortcut, the driver asks four questions, requests a summary, says “Insert that”, approves the reviewed text and stops. It checks that the original facts in the preceding paragraphs stay unchanged. The Writer task set was added after developing the reply and name instructions.

Each model has eight first requests and 56 warm requests in the Mousepad and Evince suite, plus eight first requests and 32 warm requests in Writer. A first request starts without a language-model server in the app. Filesystem caches remain intact. Warm turns reuse the same server, including across activations in the same app process. These numbers exclude setup, download and activation before speech. The [earlier activation measurements](LIVE.md#activation-and-first-use) are from the prior build.

### Scoring

- Two lookups require the expected project name in Mousepad or Evince and reject competing project names.
- The reply to an invitation needs the requested project and day. A phrase list rejects common refusals, unrequested commitments, model prefaces and claims of availability. It cannot catch every paraphrase.
- A draft from the one named fictional meeting needs the decision keyword, Mira and the due day. A revision must keep the decision keyword and omit Mira and the due day. These are checks for specific facts. They cannot establish that every sentence is accurate.
- For a PDF, the large shape’s color must be correct. A comparison needs the old and new colors in order. A follow-up needs the new color alone. The test includes both directions of change.
- In Writer, the first matching name, day or supplier in the response must be the right one. The shortfall must appear in digits or words. The summary must identify the correct person and day. An answer that mentions a distractor first can fail even if it later explains the distinction.
- The initial model score uses the visible card, including any subsequent pages. We then read the saved results and checked disputed answers against inserted text where available. The [review ledger](comparison-review.csv) names every changed score. The editor score uses the actual text returned by the app’s accessibility interface. A separate Writer and Evince series verifies native selection, formatting and zoom. Those direct commands bypass both language models.

This is a small product regression suite with repeated prompts and synthetic speech. We used development runs to improve reply instructions, spoken name recognition and the editor check. The reported run used one fixed build and scoring rule for both models. These trials do not establish performance on unseen tasks, natural microphones, arbitrary desktop navigation or other hardware.

### Clocks

An independent PulseAudio monitor observes the virtual microphone in 10 ms packets at 16 kHz. It timestamps the first and last samples with absolute amplitude of at least 328 on a signed 16-bit scale. The harness samples the displayed card, records when a new frame appears, waits for at least 95 ms of stability and checks the words with OCR. It uses the original frame time. The observer’s stability wait and OCR are outside the response time.

Response latency starts at the end of speech and includes endpoint detection, local recognition, any remaining window processing, model startup when needed, generation and painting. The speech-onset clock also includes the utterance. For workflows, the clock starts at the first voiced sample of the first request and ends at the later of the visible verification and the observed text change. It includes speaking, page navigation, observer checks, pauses and confirmation. Confirmation-to-text starts at the end of the final approval. Medians average the middle pair for even counts. P95 uses the nearest rank, which is the maximum for a group of eight.

For memory, the harness reads the model server’s Linux high-water mark (VmHWM) after answers and takes the largest observed value per launch. The table reports the median across 16 launches per model. This includes resident file-backed pages. It excludes the app, the speech server and the rest of the system.

The largest gap between microphone packets was 53.4 ms. The largest absolute difference between wall-clock and sample-count speech duration was 4.7 ms. A virtual microphone excludes room noise and physical input hardware.

## Reproduce

Verify the saved [Mousepad and Evince](comparison-results.jsonl) and [Writer](briefing-results.jsonl) records and reproduce the original totals without loading any model or opening a desktop.

```sh
bench=Benchmarks/ShadowControl
uv run --offline --no-project python "$bench/comparison_report.py" "$bench/comparison-results.jsonl"
uv run --offline --no-project python "$bench/comparison_report.py" "$bench/briefing-results.jsonl"
```

For a fresh run, use a disposable Linux x86-64 machine with enough RAM and disk space for the models and a release build. Use the repository root at [the measured source revision](https://github.com/stevyhacker/LokalBot/tree/39a411be858c99ed9c7df702dec253631acd62dc) with no `SHADOW_*` overrides. The source manifest pins the code before the [low-VRAM Qwen4 change](../../Docs/decisions/0012-models-and-inference.md#large-moe-models-enable-n-gram-speculation-and-automatic-moe-expert-caching-when-memory-is-tight). See [desktop dependencies](REPORT.md#reproduction) and [audio fixtures](LIVE.md#reproduce). The harness also needs `python3-cairo`, `strace` and access to the child processes in `/proc`. The Mousepad and Evince suite reuses the checked set of 80 synthetic clips. The separate Writer suite needs only Linux and FFmpeg with the Flite filter. It generates its 18 clips locally and checks [the audio hashes](briefing-audio.sha256).

```sh
set -eu
bench=Benchmarks/ShadowControl
sha256sum --quiet -c "$bench/comparison-source.sha256" "$bench/audio.sha256" "$bench/live-audio.sha256"
SHADOW_LIVE_VISION=1 SHADOW_LIVE_QWEN4=1 bash "$bench/prepare.sh"
(
    cd LinuxWindows
    cargo build --release --locked -p lokalbot-app --bin lokalbot -p lokalbot-engine --example shadow_control
)
bash "$bench/compare.sh" Local/ShadowControlBench/comparison
bash "$bench/compare.sh" Local/ShadowControlBench/briefings --writer
```

To run only the Writer suite, skip the two earlier audio manifests and the first comparison command. Keep the source check and the same build. The [setup script](prepare.sh) verifies pinned model files and the runtime. Setup and building may need network access. The measured app uses local files only. The [comparison driver](compare.sh) requires a new output directory. It leaves synthetic logs, the binary hashes and a JSONL export for [offline analysis](comparison_report.py). The review ledger applies only to the published results. Keep a fresh run’s automatic scores separate. The [source manifest](comparison-source.sha256) covers the benchmark harness, relevant desktop sources and Cargo lockfile. Rust 1.99.1 produced the measured binaries.

| Binary | SHA-256 |
| --- | --- |
| `lokalbot` | `8b877ec7322c31cc00ebd169e52b35d996e576fbe586045d9ca999fb5239175b` |
| `shadow_control` fixture | `c9be88a8eab44e6c08000d4486a92c64f6bea11558198f902a9d0b98da79403e` |

<details>
<summary>Reproduce the reviewed scores and pooled timings in milliseconds</summary>

```sh
uv run --offline --no-project python - <<'PY'
from pathlib import Path
import csv, json, math, statistics

bench = Path("Benchmarks/ShadowControl")
rows = {}
for name in ("comparison", "briefing"):
    for line in (bench / f"{name}-results.jsonl").read_text().splitlines():
        r = json.loads(line)
        if r["suite"] in ("compare", "briefing"):
            key = (r["suite"], r["preference"], str(r["variant"]), r["case"], r["command"])
            assert key not in rows
            rows[key] = r

with (bench / "comparison-review.csv").open(newline="") as f:
    for match in csv.DictReader(f):
        row = rows[tuple(match[k] for k in ("suite", "model", "variant", "case", "command"))]
        assert int(row["success"]) == int(match["raw"])
        row["success"] = bool(int(match["reviewed"]))

for model in ("qwen3.5-2b", "qwen4-35b-a3b"):
    tests = [r for r in rows.values() if r["preference"] == model]
    turns = [r for r in tests if r["case"] == "model"]
    writes = [r for r in tests if r["case"] == "workflow"]
    warm = [r for r in turns if not r["cold"]]
    for group, key in ((turns, "ms"), (warm, "ms"), (writes, "flow_ms")):
        t = sorted(r[key] for r in group if r.get(key) is not None)
        print(model, key, sum(r["success"] for r in group), len(group),
              len(t), statistics.median(t), t[math.ceil(0.95 * len(t)) - 1])

pending = {}
for r in rows.values():
    if r["case"] == "workflow":
        pending.setdefault((r["command"], r["variant"]), {})[r["preference"]] = r

for label in ("reached", "correct"):
    pairs = [(p["qwen3.5-2b"]["flow_ms"], p["qwen4-35b-a3b"]["flow_ms"]) for p in pending.values()
             if all(r.get("flow_ms") is not None and (label == "reached" or r["success"]) for r in p.values())]
    print(label, len(pairs), "2B faster", sum(a < b for a, b in pairs))
    for times in zip(*pairs):
        print(statistics.median(times), sorted(times)[math.ceil(0.95 * len(times)) - 1])
    print("pairwise gap", statistics.median(b - a for a, b in pairs))
PY
```

</details>
