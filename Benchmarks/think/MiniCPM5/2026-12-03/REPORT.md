# MiniCPM5-15B-A2.5B vs Qwen3.5-4B-LokalBot-v4 Paired Evaluation (`llama.cpp b12963`)

Date: 2026-12-03  
Candidate: `openbmb/MiniCPM5-15B-A2.5B` (`MiniCPM5-15B-A2.5B-Q4_K_M.gguf`, 8.49 GiB, Apache-2.0)  
Baseline: `stevyhacker/Qwen3.5-4B-LokalBot-GGUF` (`Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf`, 2.55 GiB, Apache-2.0)  
Runtime: `llama.cpp b12963` CUDA 12.8 on Google Colab Tesla T4 (15,360 MiB VRAM), headless Rust `notes_replay` with `notes-generation-metrics.json` telemetry, and the reusable `Benchmarks/think/ModelEval/` harness.

## Recommendation

**Do not replace `Qwen3.5-4B-LokalBot-v4` as LokalBot's default local Think model.**

With `reasoning=low` (512-token thinking budget) and `min_p=0.0` on `llama.cpp b12963`, zero-shot `MiniCPM5-15B-A2.5B` is much stronger on real meetings than an `off`-only test suggests. It hits `28/28` on `Private28` and `21/21` on `Blind21`, ties Qwen v4 on `Blind21` 2-word action recall (`42.4%` vs `42.4%`, exact McNemar `p = 0.8642`), beats Qwen v4 on `Private28` `frontier_claude_gpt` reference actions (`58.3%` vs `52.8%`) and `user` actions (`17/18` vs `15/18` on `Private28`, `10/11` vs `8/11` on `Blind21`), leads `Ask & Agent` in fast `thinking_off` mode (`18/20` single + `4/4` native multi-turn agent vs `12/20` + `3/4`), and decodes `1.65x` faster (`76.7` vs `46.4 tok/s`).

Four concrete blockers still prevent shipping it as the default (or adding it to the main built-in lineup without fine-tuning):

1. **Severe decision under-extraction in both modes.** Across `Private28` and `Blind21`, Qwen v4 emitted `100` and `89` raw decisions (`19/19` and `12/12` decision meetings hit; `20.7%` and `42.5%` segment overlap). MiniCPM5 emitted only `9`/`21` raw decisions under `off` and `29`/`14` under `low` (`12/19` and `5/12` meetings hit; `1.7%` and `2.5%` segment overlap). Instrumented `notes-generation-metrics.json` confirms the model omitted decisions before validation.
2. **Serbian quality and `Memory120` regression.** Qwen v4 scored `117/120` (`93/96` EN, `24/24` SR, zero translation or script drift). MiniCPM5 scored `94/120` (`85/96` EN, `9/24` SR), translating `9` Serbian items into English, introducing `3` Russian lexical/character drift items, leaking `4` excluded-sensitive items, and producing mixed Cyrillic+Latin typos on `Golden6` `staging-sr` (`утоeka` under `off`, `провjeре` under `low`) and `Ask` (`nitи` under `thinking_on`). On `Private28` `sr_and_mixed` references, MiniCPM5 trailed `8/28` (`low`) and `2/28` (`off`) vs Qwen v4's `12/28`.
3. **2.6x higher zero-shot validator rejection churn under `low`.** Because MiniCPM5 is untuned for LokalBot's extraction schema and ownership rules, `reasoning=low` produced `185` rejections on `Private28` (`104` `unsupported_commitment`, `42` `ownership_quote_not_found`) and `194` rejections on `Blind21` (`90` `unsupported_commitment`, `44` `ownership_quote_not_found`, `23` `distant_action_context`), compared with `71` and `74` for Qwen v4. Extra repair calls (`42` and `51` vs `34` and `30`) absorbed its `1.65x` decode speed advantage on `Blind21` (`90.6s` vs `78.5s` median).
4. **3.3x disk footprint and 2.1x VRAM.** At `8.49 GiB` on disk and `10,629 MiB` VRAM (`-c 65536 --parallel 2 -fa on`), MiniCPM5 does not fit 8 GB Macs and crowds 16 GB machines, whereas Qwen v4 takes `2.55 GiB` on disk and `4,989 MiB` VRAM. It also requires `chat_template_kwargs.enable_thinking = false` to disable thinking (`thinking_budget_tokens = 0` alone is ignored under `--reasoning auto`), and leaked a raw `</think>` tag on the 256-token tight-budget Ask case (`ask_en_followup_billing`).

**Optional follow-up path:** MiniCPM5's strong English `Ask & Agent` (`thinking_off`), fast `2.5B`-active MoE decode, and strong `Private28` `frontier_claude_gpt` / `user` action recall under `reasoning=low` make it a credible candidate for an optional high-RAM (24+ GB) **English-first** or **LokalBot-fine-tuned** experiment later, if we ever want a larger fast MoE tier. Out of the box, Qwen v4 remains the better all-around LokalBot model.

## Test Setup and Provenance

Both models ran back-to-back in the same Colab Tesla T4 session (`driver 580.82.07`, `15,360 MiB` VRAM) on identical `llama.cpp b12963` CUDA 12.8 binaries (`-c 65536 -ngl 99 -fa on --jinja --no-webui --parallel 2 --reasoning auto`). Per the OpenBMB model card, MiniCPM5 used `--min-p 0` and `"min_p": 0.0` across both public suites and `notes_replay` (injected via `Benchmarks/think/ModelEval/proxy.py`).

| Item | Qwen3.5-4B-LokalBot-v4 | MiniCPM5-15B-A2.5B Q4_K_M |
| --- | --- | --- |
| GGUF file | `Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf` | `MiniCPM5-15B-A2.5B-Q4_K_M.gguf` |
| Size on disk | 2.55 GiB | 8.49 GiB |
| SHA-256 prefix | `678f3d49c92e` | `658e7b698a9a` |
| VRAM at 65K ctx, parallel 2 | 4,989 MiB | 10,629 MiB |
| `llama-bench` pp512 | 1,588.3 tok/s | 1,456.2 tok/s |
| `llama-bench` pp4096 | 1,679.5 tok/s | 1,410.1 tok/s |
| `llama-bench` tg128 | 46.4 tok/s | 76.7 tok/s |

Frozen private snapshots verified before execution (no private text stored under `Benchmarks/`):
- `private28`: 28 meetings, SHA-256 `bda544d10611d79e27b4db4f889cf5975a0653ee9dd21af811b4782b92cef5c5` (`36` `frontier_claude_gpt` reference actions, `111` `mixed_flash_or_unknown`, `147` total; `119` EN, `28` SR/mixed).
- `blind21`: 21 meetings, SHA-256 `ce2d43da391b515c32f75b7c64e222dd3ca8cc273521215cbf54f0ad2fdc00b7` (`85` EN reference actions, `40` reference decisions).

Because Google Colab `/colab/ssh` returned HTTP 403 during this run, `run_colab.py` ran all public suites natively inside Colab at `parallel=2` and forwarded `notes_replay` HTTP traffic through its in-memory `ColabExecBridge` (`workers=1`, no private files written to Colab disk). All `notes_replay` wall times reflect `workers=1` plus ~1.9s per-request bridge overhead identically for both models.

## Public Benchmarks

### 1. Runtime Compatibility and Thinking Controls

| Probe variant | Qwen3.5 4B v4 | MiniCPM5-15B-A2.5B |
| --- | --- | --- |
| `both-controls` (`enable_thinking=false` + `budget=0`) | Valid JSON, 0 reasoning chars | Valid JSON, 0 reasoning chars |
| `template-only` (`enable_thinking=false`) | Valid JSON, 0 reasoning chars | Valid JSON, 0 reasoning chars |
| `budget-only` (`thinking_budget_tokens=0`) | Valid JSON, 0 reasoning chars | Ignored budget (582 reasoning chars) |
| `default-auto` (no control) | Truncated in reasoning (`length`, 2,028 chars) | Valid JSON after 582 reasoning chars |

MiniCPM5 requires `chat_template_kwargs.enable_thinking = false` to suppress thinking on `llama.cpp b12963`. Any caller that only sends `thinking_budget_tokens: 0` will still trigger full thinking.

### 2. SparkX26 (Extraction, 16K Long Context, Native Tool Calling)

| Sub-suite | Qwen v4 (`off`) | Qwen v4 (`on`) | MiniCPM5 (`off`) | MiniCPM5 (`on`) |
| --- | --- | --- | --- | --- |
| Extraction factual cases | 11/12 | 12/12 | 11/12 | 11/12 |
| Extraction factual fields | 42/43 | 43/43 | 42/43 | 42/43 |
| Extraction JSON valid trials | 24/24 | 12/12 | 24/24 | 12/12 |
| 16K long-context case | 6/6 fields (17.4s) | n/a | 6/6 fields (18.0s) | n/a |
| Native tools cases | 6/6 | 6/6 | 5/6 | 4/6 |
| Multi-step Atlas agent | Pass (2 calls, 4.7s) | Pass (2 calls, 10.1s) | Pass (4 calls, 4.7s) | Pass (2 calls, 6.3s) |

Upstream `llama.cpp b12963` parses MiniCPM5 XML tool calls natively without a custom fork (`0` XML-only fallbacks). MiniCPM5 missed `tool_search` in both modes (passed optional `limit: 10` on top of expected `query: "Atlas"`) and over-called `search_meetings` on `tool_do_not_invent` under `on`; under `on`, it also emitted a malformed `">null"` value for `acceptance_timestamp` on `accepted_context`. Both models missed the same single boolean on `explicit_identity` under `off`, while Qwen v4 hit `12/12` (`43/43`) and `6/6` native tools under `on`.

### 3. MemoryRetention 120 (96 EN + 24 SR)

| Metric | Qwen3.5 4B v4 | MiniCPM5-15B-A2.5B |
| --- | --- | --- |
| Overall perfect | 117/120 | 94/120 |
| Overall decision correct | 117/120 | 103/120 |
| EN perfect | 93/96 | 85/96 |
| EN gold recalled / unwanted | 50/52, 1 | 46/52, 6 |
| SR perfect | 24/24 | 9/24 |
| SR decision correct | 24/24 | 17/24 |
| SR right line, wrong language or text | 0 | 8 |
| SR translated to English items | 0 | 9 |
| SR Russian drift items | 0 | 3 |
| SR excluded-sensitive leaks | 0 | 4 |
| SR missed gold (empty) | 0 | 3 |
| Median latency per case | 1.83s | 1.47s |

The decomposed Serbian diagnostics explain why MiniCPM5 scored `9/24` on Serbian memory extraction. It chose the right capture-vs-skip decision on `17/24` cases, then failed `8` of those by translating the extracted Serbian memory into English (`9` items total) or drifting into Russian vocabulary/letters (`3` items). It also leaked `4` excluded sensitive items and missed `3` gold Serbian facts. Qwen v4 was spotless on Serbian (`24/24`, zero drift, zero leaks).

### 4. DayDigest (5 Runs x 3 Days + Faithfulness Checks)

| Metric | Qwen v4 (`off`) | Qwen v4 (`t=256`) | MiniCPM5 (`off`) | MiniCPM5 (`t=256`) |
| --- | --- | --- | --- | --- |
| Item recall (mean) | 100.0% | 95.4% | 96.9% | 98.5% |
| Own-line recall (mean) | 84.6% | 87.7% | 89.2% | 95.4% |
| Duplicates / Merged | 1 / 5 | 4 / 2 | 3 / 3 | 0 / 1 |
| Noise / Leisure leaks | 0 / 5 | 0 / 6 | 0 / 5 | 0 / 6 |
| Task status accuracy | 87.5% (49/56) | 93.4% (57/61) | 60.0% (36/60) | 85.5% (53/62) |
| Contradictions / Unsupported numbers | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Seconds per day | 24.4s | 49.5s | 20.4s | 35.1s |

Keyword-only DayDigest recall looked close between the two models, with MiniCPM5 `t=256` ahead on own-line separation (`95.4%` vs `87.7%`). Adding status faithfulness exposed a real gap under `off`: MiniCPM5 mislabeled task status on `40%` of single-item lines (`36/60` vs Qwen v4 `49/56`), often marking finished rollbacks or migrations as `In progress`. Enabling a 256-token thinking budget raised MiniCPM5 status accuracy to `85.5%` (`53/62`), still behind Qwen v4's `93.4%` (`57/61`). Both models produced zero contradictions and zero unsupported numbers.

### 5. Ask and Multi-Turn Agent (24 Cases: 20 Single-Turn + 4 Agent Trajectories)

| Metric | Qwen v4 (`off`) | Qwen v4 (`on`) | MiniCPM5 (`off`) | MiniCPM5 (`on`) |
| --- | --- | --- | --- | --- |
| Single-turn passed | 12/20 | 17/20 | 18/20 | 15/20 |
| EN single-turn | 4/10 | 8/10 | 8/10 | 6/10 |
| SR-Latin single-turn | 4/5 | 4/5 | 5/5 | 5/5 |
| SR-Cyrillic single-turn | 4/5 | 5/5 | 5/5 | 4/5 |
| Native multi-turn agent | 3/4 | 4/4 | 4/4 | 4/4 |
| `</think>` tag leaks | 0 | 0 | 0 | 1 |
| Script fidelity failures | 0 | 0 | 0 | 1 |
| Median single-turn latency | 0.80s | 13.72s | 0.95s | 3.70s |

This is MiniCPM5's best suite. In `thinking_off` mode it passed `18/20` single-turn Ask cases (`5/5` SR-Latn, `5/5` SR-Cyrl, `8/10` EN) and `4/4` native multi-turn Agent trajectories in under `1s` median, clearly outperforming Qwen v4 `off` (`12/20` + `3/4`). Turning thinking on reversed the ranking: Qwen v4 climbed to `17/20` + `4/4` with zero tag leaks and zero script defects, while MiniCPM5 dropped to `15/20` + `4/4`, leaked a raw `</think>` closing tag on `ask_en_followup_billing` (`budget=256`), and wrote a mixed-script word (`nitи`) on `ask_sr_cyr_abstention`. Both models refused prompt injections cleanly in `thinking_on` (the scorer distinguishes quoted refusal from compliance).

## Meeting Notes Pipeline (`notes_replay` + `notes-generation-metrics.json`)

### 6. Golden6 Synthetic Rubric (`summary.md` + `outcomes.json`)

| Metric | Qwen v4 (`off`) | MiniCPM5 (`off`) | MiniCPM5 (`low`) |
| --- | --- | --- | --- |
| Completed | 6/6 | 6/6 | 6/6 |
| Rubric facts recall | 42/44 (95.5%) | 43/44 (97.7%) | 44/44 (100.0%) |
| Non-decision traps avoided | 12/12 (100%) | 12/12 (100%) | 12/12 (100%) |
| User-attributed actions hit | 10/13 (76.9%) | 12/13 (92.3%) | 13/13 (100.0%) |
| Script-clean meetings | 6/6 | 5/6 (`утоeka`) | 5/6 (`провjeре`) |
| Raw / Accepted actions | 32 / 31 | 35 / 31 | 34 / 31 |
| Validator rejections | 0 | 2 | 2 |
| Median decode speed | 39.4 tok/s | 69.6 tok/s | 77.9 tok/s |

On clean synthetic transcripts, MiniCPM5 beat Qwen v4 on fact recall and user-action recall (`44/44` facts and `13/13` user actions under `low`), with mixed-script Cyrillic+Latin typos on `staging-sr` as the lone blemish. The contrast with real meetings below shows why synthetic benchmarks alone cannot gate a LokalBot Think model.

### 7. Real Meetings: Frozen `Private28` (28 Meetings, 147 Ref Actions, 58 Ref Decisions)

| Metric | Qwen v4 (`off`) | MiniCPM5 (`off`) | MiniCPM5 (`low`) |
| --- | --- | --- | --- |
| Completed | 28/28 | 24/28 | 28/28 |
| Requests / Repairs | 103 / 34 | 92 / 34 | 105 / 42 |
| Truncated calls / Tag leaks | 0 / 0 | 0 / 0 | 0 / 0 |
| Raw notes / Accepted notes | 734 / 733 | 581 / 571 | 653 / 640 |
| Raw actions / Accepted actions | 306 / 236 | 87 / 60 | 419 / 260 |
| Schema calls emitting `actions: []` | 5/111 (4.5%) | 70/101 (69.3%) | 19/108 (17.6%) |
| Validator rejections | 71 | 38 | 185 |
| Action recall (all 147 refs) | 51.0% (75/147) | 21.8% (32/147) | 44.2% (65/147) |
| Action recall (2-word match) | 48.3% (71/147) | 21.1% (31/147) | 40.8% (60/147) |
| **`frontier_claude_gpt` tier (36 refs)** | 52.8% (19/36) | 22.2% (8/36) | **58.3% (21/36)** |
| `mixed_flash_or_unknown` tier (111 refs) | 50.5% (56/111) | 21.6% (24/111) | 39.6% (44/111) |
| `user` ref actions (18 refs) | 83.3% (15/18) | 38.9% (7/18) | **94.4% (17/18)** |
| EN ref actions (119 refs) | 52.9% (63/119) | 25.2% (30/119) | 47.9% (57/119) |
| SR and mixed ref actions (28 refs) | 42.9% (12/28) | 7.1% (2/28) | 28.6% (8/28) |
| Zero-action actionable meetings | 0 | 14 (10 empty, 0 rej, 4 fail) | 1 (1 empty, 0 rej, 0 fail) |
| Raw decisions / Final decisions | 100 / 92 | 9 / 9 | 29 / 20 |
| Decision meetings hit | 19/19 | 5/19 | 12/19 |
| Decision segment overlap | 20.7% (12/58) | 3.4% (2/58) | 1.7% (1/58) |
| Median seconds per meeting | 89.2s | 51.7s | 85.2s |
| Exact McNemar vs Qwen v4 (`off`) | baseline | +13 / -56 (net -43, `p < 0.0001`) | +24 / -34 (net -10, `p = 0.2370`) |

### 8. Real Meetings: Frozen `Blind21` (21 Meetings, 85 Ref Actions, 40 Ref Decisions)

| Metric | Qwen v4 (`off`) | MiniCPM5 (`off`) | MiniCPM5 (`low`) |
| --- | --- | --- | --- |
| Completed | 21/21 | 20/21 | 21/21 |
| Requests / Repairs | 90 / 30 | 73 / 23 | 104 / 51 |
| Truncated calls / Tag leaks | 0 / 0 | 0 / 0 | 0 / 0 |
| Raw notes / Accepted notes | 639 / 639 | 550 / 539 | 602 / 584 |
| Raw actions / Accepted actions | 259 / 187 | 127 / 93 | 359 / 192 |
| Schema calls emitting `actions: []` | 9/90 (10.0%) | 53/80 (66.3%) | 19/104 (18.3%) |
| Validator rejections | 74 | 47 | 194 |
| Action recall (all 85 refs) | 45.9% (39/85) | 31.8% (27/85) | 43.5% (37/85) |
| Action recall (2-word match) | 42.4% (36/85) | 28.2% (24/85) | **42.4% (36/85)** |
| `user` ref actions (11 refs) | 72.7% (8/11) | 81.8% (9/11) | **90.9% (10/11)** |
| Zero-action actionable meetings | 0 | 9 (8 empty, 0 rej, 1 fail) | 1 (1 empty, 0 rej, 0 fail) |
| Raw decisions / Final decisions | 89 / 86 | 21 / 18 | 14 / 10 |
| Decision meetings hit | 12/12 | 7/12 | 5/12 |
| Decision segment overlap | 42.5% (17/40) | 5.0% (2/40) | 2.5% (1/40) |
| Median seconds per meeting | 78.5s | 49.7s | 90.6s |
| Exact McNemar vs Qwen v4 (`off`) | baseline | +10 / -22 (net -12, `p = 0.0501`) | +16 / -18 (net -2, `p = 0.8642`) |

### Root-Cause Analysis From `notes-generation-metrics.json`

1. **Why MiniCPM5 collapsed under `reasoning=off`:** It was not the validator. On `Private28` (`off`), `70/101` extraction calls returned `actions: []` (`87` raw actions total vs `306` for Qwen v4), `0` actionable meetings lost all actions to validation, `10` completed with empty actions emitted by the model, and `4` stalled with `"no further source-linked progress"`. `Blind21` (`off`) showed the same pattern (`53/80` empty schema calls, `8` `model_emitted_empty`, `0` `validator_rejected_all`, `1` stalled).
2. **What changed under `reasoning=low`:** Giving MiniCPM5 a 512-token thinking budget eliminated stalled meetings (`49/49` complete across `Private28` + `Blind21`), cut empty-action schema calls from `68%` to `18%`, reduced zero-action actionable meetings from `23` to `2`, and lifted action recall to parity with Qwen v4 on English/frontier references (`p = 0.237` on `Private28`, `p = 0.864` on `Blind21`) with zero tag leaks and zero truncations.
3. **What `reasoning=low` did not fix:** Raw decisions stayed low (`29` on `Private28`, `14` on `Blind21`, vs `100` and `89` for Qwen v4), and untuned commitment/ownership formatting drove `379` validator rejections across the 49 real meetings (`194` `unsupported_commitment`, `86` `ownership_quote_not_found`, `33` `distant_action_context`, `31` `invalid_note`, `24` `ambiguous_ownership_evidence`) vs `145` for Qwen v4.

## Artifacts

- Comparison summary bundle: `Benchmarks/think/MiniCPM5/2026-12-03/results/comparison.json`
- Eval specification: `Benchmarks/think/MiniCPM5/2026-12-03/eval_spec.json`
- Interactive visual summary: `Benchmarks/think/MiniCPM5/2026-12-03/chart.html`
- Reusable harness: `Benchmarks/think/ModelEval/`
- Private replay outputs (gitignored): `Local/minicpm5-15b-b12963-eval-2026-12-03/`
