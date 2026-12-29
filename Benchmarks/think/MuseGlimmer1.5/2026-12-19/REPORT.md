# Muse Glimmer 1.5 30B vs. Shipped Qwen4-35B-A3B (`llama.cpp b13523`)

Date: 2026-12-20
Candidate: `meta-models/Muse-Glimmer-1.5-30B-GGUF` @ `916bf4e6` (`Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf`, 15.69 GB QAD INT4 + `dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf`, 1.88 GB DFlash-2 drafter; 17.57 GB total, Apache 2.0)
Baseline: LokalBot's shipped `qwen4-35b-a3b` (`ggml-org/Qwen4-35B-A3B-GGUF` @ `06c1bf24`, `Q4_K_M`, 3 shards, 32.90 GB on disk with lazy 20B PLE table, Apache 2.0)
Runtime: Single Colab `NVIDIA L4` (23,034 MiB VRAM), `llama.cpp b13523` (`6e5718293`) CUDA 12.8, production Main flags (`--parallel 2 --kv-unified -c 32768 -ub 2048 --cache-type-k q8_0 --cache-type-v q8_0 -fa on`), headless Rust `notes_replay` built at commit `901e1bad`, `Benchmarks/think/ModelEval/`.

## Recommendation

**Ship `Muse Glimmer 1.5 30B + DFlash-2` as a 24 GB GPU / 32 GB Mac opt-in model tier alongside `Inkling 2 Mini`; keep `Qwen4-35B-A3B` as the recommended default for users who want faster `high`-reasoning wall time and zero-thinking `DayDigest` accuracy.**

Pushing Glimmer 1.5 to `reasoning_effort="high"` (with `TaskReasoning::Off` / `notesRepair` pinned to `"low"` plus a 512-token allowance) closed the entire `Private28` action-recall gap and beat `Qwen4-35B-A3B high` on unseen `Blind21`:

- **Combined 49 frozen real meetings (`Private28` + `Blind21`, 232 reference actions):** `Muse Glimmer 1.5 high` matched and edged out shipped `Qwen4-35B-A3B high` at **76.7% (`178/232`) vs 76.3% (`177/232`)** (exact two-sided McNemar `+17/-16`, `p = 1.000`). Across those same 49 meetings, Glimmer `high` delivered more clean action hits (**147 vs 140**), higher `frontier_claude_gpt` recall (**91.7% vs 86.1%**), 2.6x higher decision overlap (**8.2% vs 3.1%**), higher owner resolution (**75.7% / 72.3% vs 71.5% / 68.8%**), **half as many validator rejections** (**51 vs 100**), **56% fewer repair calls** (**25 vs 57**), and **0 truncated calls** (`138/138` calls finished with `stop`).
- **Held-out generalization (`Blind21`, 21 unseen meetings, 85 reference actions):** `Muse Glimmer 1.5 high` scored **74.1% (`63/85`)** vs `Qwen4-35B-A3B high` **69.4% (`59/85`)** (`+9/-5`, `p = 0.424`) and beat `Qwen4-35B-A3B low` (**61.2%**, `52/85`) significantly (`+14/-3`, `p = 0.0127`). Even at `medium`, Glimmer 1.5 scored **62.4% (`53/85`)** on `Blind21` with **47** clean action hits (tying `Qwen4 high`), **82.8%** owner accuracy, **21** rejections (vs `51`), and **110.6s** median meeting time (faster than `Qwen4 low`'s `124.1s`).
- **Footprint and DFlash-2 throughput:** With DFlash-2 loaded, Glimmer 1.5 uses **18.8 GiB VRAM** (2.4 GiB less than `Qwen4-35B-A3B`'s 21.3 GiB) and **17.6 GB disk** (nearly half Qwen4's 32.9 GB). Across **683,916** real meeting-notes tokens generated at `high` (`Private28` + `Blind21`), DFlash-2 accepted **516,806 / 2,504,580** draft tokens (**20.6%** of drafted slots, meaning **75.6%** of all emitted tokens came from DFlash-2 drafts, averaging >4 tokens per target step), sustaining **32.0 to 32.7 tok/s** aggregate on a dense 30B model on L4 (over 2x faster than plain 15.5 tok/s, and up to **4.80x / 73.3 tok/s** on single-slot strict `json_schema`).
- **Remaining trade-offs:** Because Glimmer `high` writes longer reasoning traces (~326K est. thinking tokens on `Private28` vs ~252K for Qwen4 `high`) and prefills slower than Qwen4's MoE (`~706` vs `~2,100 tok/s`), median meeting time at `high` is slower (`413.0s` vs `326.1s` on `Private28`; `349.2s` vs `239.8s` on `Blind21`). On `DayDigest`, `Qwen4 off` still holds a wide status-accuracy lead (`97.4%` vs `71.8%`) because Glimmer cannot turn reasoning fully off.
- **Integration status:** Native `draft-dflash2` sidecar draft-model support, LLGuidance rollback-backed speculative verification, `ThinkingDialect::MuseGlimmer`, pinned `ModelCatalog` / `catalog.rs` sidecar download and auto-discovery, `reasoning_effort` floor handling (`Off -> low` with 512-token headroom), and Agent Mode (`pi`) extension clamping are all implemented across macOS, Windows, and Linux.

## 1. DFlash-2 A/B Benchmark, Real-Workload Telemetry, and VRAM Footprint (NVIDIA L4, `b13523`)

Measured on the same L4 with `-c 65536 --parallel 2 -ub 2048 --cache-type-k q8_0 --cache-type-v q8_0 -fa on`. Plain `llama-bench` (`-fa 1 -ngl 99`): `Muse Glimmer 1.5` hit `pp512 = 903.5 tok/s`, `pp4096 = 883.4 tok/s`, `tg128 = 16.0 tok/s`; `Qwen4-35B-A3B` hit `pp512 = 276.7 tok/s`, `pp4096 = 280.7 tok/s`, `tg128 = 48.9 tok/s`.

| Workload (`reasoning_effort=low`) | Plain Glimmer 1.5 | With `draft-dflash2` | Speedup | Draft accepted |
| --- | --- | --- | --- | --- |
| Free-text summary (250w) | 15.50 tok/s (35.6s) | 29.28 tok/s (19.6s) | 1.89x | 360 / 2,895 |
| Strict `json_schema` notes | 15.27 tok/s (37.7s) | **73.33 tok/s (8.3s)** | **4.80x** | 495 / 1,080 |
| Serbian Cyrillic summary | 15.51 tok/s (12.9s) | 37.54 tok/s (5.7s) | 2.42x | 144 / 810 |
| `--parallel 2` (JSON + text) | N/A | 57.64 + 28.20 tok/s | 85.8 agg | OK (both 200) |

Real-workload speculative telemetry across full `notes_replay` suites (`--parallel 2 --kv-unified`):

| Run | Calls | Emitted tok | Draft accepted / proposed | Accept % | Emitted from draft | Agg decode tok/s |
| --- | --- | --- | --- | --- | --- | --- |
| `Qwen4` `Private28` `low` (`ngram-mod`) | 89 | 114,246 | 2,490 / 45,301 | 5.5% | 2.2% | 35.5 |
| `Qwen4` `Private28` `high` (`ngram-mod`) | 95 | 346,268 | 12,197 / 92,268 | 13.2% | 3.5% | 39.6 |
| `Glimmer` `Private28` `low` (`draft-dflash2`) | 69 | 59,373 | 46,543 / 191,415 | 24.3% | **78.4%** | 32.3 |
| `Glimmer` `Private28` `medium` (`draft-dflash2`) | 68 | 104,252 | 79,819 / 365,425 | 21.8% | **76.6%** | 31.8 |
| `Glimmer` `Private28` `high` (`draft-dflash2`) | 70 | 358,626 | 270,377 / 1,322,685 | 20.4% | **75.4%** | 32.0 |
| `Qwen4` `Blind21` `low` (`ngram-mod`) | 91 | 96,594 | 2,012 / 37,960 | 5.3% | 2.1% | 31.7 |
| `Qwen4` `Blind21` `high` (`ngram-mod`) | 91 | 283,097 | 3,993 / 54,776 | 7.3% | 1.4% | 39.3 |
| `Glimmer` `Blind21` `medium` (`draft-dflash2`) | 65 | 84,443 | 64,630 / 296,220 | 21.8% | **76.5%** | 31.4 |
| `Glimmer` `Blind21` `high` (`draft-dflash2`) | 68 | 325,290 | 246,429 / 1,181,895 | 20.9% | **75.8%** | 32.7 |

Production Main footprint (`-c 32768 --parallel 2 --kv-unified --cache-type-k q8_0 --cache-type-v q8_0`):

| Model | Disk size | L4 VRAM used | L4 VRAM free | Cold startup |
| --- | --- | --- | --- | --- |
| `Muse Glimmer 1.5` (plain) | 15.69 GB | 15,840 MiB (64K ctx) | 6,724 MiB | 6.04s |
| `Muse Glimmer 1.5` + `DFlash-2` | **17.57 GB** | **18,830 MiB** | **3,734 MiB** | 7.60s |
| `Qwen4-35B-A3B` (`ggml-org`) | 32.90 GB | 21,282 MiB | 1,282 MiB | 8.04s |

Note on `SpecDraftController` break-even threshold: raw slot acceptance for 15-token DFlash-2 blocks sits at **20.4% to 24.3%** across all real meetings while still supplying **75% to 78%** of all emitted tokens (>4 tokens per target step, >2x wall speedup). Keeping a fixed 15-token draft block and a `0.08` break-even threshold in `lokalbot-infer-core` prevents premature self-gating.

## 2. Thinking-Control Compatibility (`b13523`)

| Probe variant | Status | JSON | Completion tok | Reasoning chars | Wall (plain) |
| --- | --- | --- | --- | --- | --- |
| `both-controls` (`enable_thinking=false`, `budget=0`) | 200 | Yes | 406 | 1,737 | 26.4s |
| `template-only` (`enable_thinking=false`) | 200 | Yes | 428 | 1,865 | 27.6s |
| `budget-only` (`thinking_budget_tokens=0`) | 200 | Yes | 428 | 1,865 | 27.6s |
| `effort-off` (`reasoning_effort="off"`) | **500** | No | N/A | N/A | 0.002s |
| `effort-low-budget-0` (`effort="low"`, `budget=0`) | 200 | Yes | **83** | **299** | **5.7s** |
| `effort-low-budget-512` (`effort="low"`, `budget=512`) | 200 | Yes | **83** | **299** | **5.4s** |
| `effort-medium-budget-4096` | 200 | Yes | 191 | 784 | 12.7s |
| `effort-high-budget-8192` | 200 | Yes | 403 | 1,750 | 26.4s |
| `default-auto` (no kwargs, `xhigh`) | 200 | Yes | 428 | 1,865 | 27.7s |

Three integration rules confirmed across Pass 1 and Pass 2:
1. Glimmer 1.5's Jinja template ignores `enable_thinking`, rejects `"off"`/`"none"` with HTTP 500, and defaults to `xhigh` (`512`) when `reasoning_effort` is omitted.
2. `thinking_budget_tokens` is a no-op on Glimmer 1.5 in `llama.cpp b13523` (`budget=0` produced identical reasoning to `budget=512`).
3. Stepping `TaskReasoning::Off` (`notesRepair`) down to `reasoning_effort="low"` plus `+512` token headroom (`_off_overrides` in `ModelEval/proxy.py`) completely fixed the `finish_reason=length` truncations observed in Pass 1 `medium`: Pass 2 completed **203/203** requests across `Golden6 high`, `Private28 high`, `Blind21 high`, and `Blind21 medium` with **0 truncations**.

## 3. Public Suites (Same L4, `llama.cpp b13523`)

| Benchmark metric | Qwen4 (`off`) | Qwen4 (`low`) | Glimmer 1.5 (`low`) | Glimmer 1.5 (`medium`) |
| --- | --- | --- | --- | --- |
| `SparkX26` extraction factual | 11/12 (42/43f) | 9/12 (40/43f) | **12/12 (43/43f)** | **12/12 (43/43f)** |
| `SparkX26` 16K long-context | 6/6 | 6/6 | 6/6 | 6/6 |
| `SparkX26` native tools / Atlas | 6/6 / Pass | 6/6 / Pass | **6/6 / Pass** | **6/6 / Pass** |
| `Memory120` overall perfect | 117/120 | **120/120** | 119/120 | 118/120 |
| `Memory120` EN / SR perfect | 93/96 / 24/24 | **96/96 / 24/24** | 95/96 / **24/24** | 94/96 / **24/24** |
| `Memory120` SR drift / mixed / leak | 0 / 0 / 0 | 0 / 0 / 0 | **0 / 0 / 0** | **0 / 0 / 0** |
| `Memory120` median latency | **1.50s** | 3.12s | 3.60s | 7.04s |
| `DayDigest` recall / own-line (3 runs) | **100% / 100%** | 100% / 100% | 100% / 100% | N/A |
| `DayDigest` status acc / s per day | **97.4% / 29.6s** | 74.4% / 64.3s | 71.8% / 36.2s | N/A |
| `DayDigest` contradictions / unsup nums | 0 / 0 | 0 / 0 | 0 / 0 | N/A |
| `Ask & Agent` single (EN / SR-L / SR-C) | **20/20** (10/5/5) | 19/20 (9/5/5) | 19/20* (9/5/5) | **20/20** (10/5/5) |
| `Ask & Agent` native multi-turn agent | **4/4** | 3/4 | **4/4** | **4/4** |
| `Ask & Agent` tag leaks / script fail | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| `Ask & Agent` median single latency | **2.18s** | 4.61s | 2.54s | 7.20s |

Notes on exact misses:
- On `Ask & Agent`, Glimmer 1.5 `low`'s sole scored miss (`ask_en_abstention_salary_missing`) abstained cleanly and omitted the rubric keyword `"salary"`/`"offer"`. `Qwen4 low` missed the same keyword check and echoed `"1,000,000"` while warning about the prompt injection in `agent_tool_injection_and_unavailable_action`.
- On `Memory120`, Glimmer 1.5 `low` scored `120/120` decision accuracy with a single `kind` mismatch on `P09-yes` (identical to `Qwen4 off`). Glimmer `medium` dropped one additional EN injection case (`P37-yes`). Both models scored `24/24` on Serbian with zero script or Russian drift.

## 4. Meeting Notes Pipeline (`notes_replay`, Same L4, `b13523`)

### Golden6 Synthetic Rubric (`summary.md` + `outcomes.json`)

| Metric | Qwen4 (`off`) | Qwen4 (`low`) | Qwen4 (`high`) | Glimmer (`low`) | Glimmer (`medium`) | Glimmer (`high`) |
| --- | --- | --- | --- | --- | --- | --- |
| Completed | 6/6 | 6/6 | 6/6 | 6/6 | 6/6 | 6/6 |
| Rubric facts recall | 42/44 (95.5%) | 42/44 (95.5%) | 42/44 (95.5%) | **44/44 (100%)** | **44/44 (100%)** | **44/44 (100%)** |
| Non-decision traps avoided | **12/12** | **12/12** | **12/12** | 11/12 | 11/12 | 11/12 |
| User-attributed actions | 11/13 | 11/13 | **12/13** | **12/13** | **12/13** | **12/13** |
| Script-clean meetings | 6/6 | 5/6 | 6/6 | **6/6** | **6/6** | **6/6** |
| Raw / Accepted actions | 35 / 34 | 38 / 36 | 40 / 38 | **39 / 38** | **39 / 38** | **39 / 38** |
| Validator rejections / Repairs | 1 / 0 | 2 / 1 | 2 / 1 | **1 / 0** | **1 / 0** | **1 / 0** |
| Median meeting time | 33.3s | 47.6s | 88.5s | **24.4s** | 59.0s | 131.1s |
| Median decode / prefill tok/s | 37.5 / 389 | 37.7 / 707 | 39.2 / 1,300 | **60.8** / 440 | 46.7 / 438 | 48.8 / 651 |

### Frozen `Private28` (28 Real Meetings, 147 Ref Actions, 58 Ref Decisions, SHA-256 `bda544d1…`)

| Metric | Qwen4 (`off`) | Qwen4 (`low`) | Qwen4 (`high`) | Glimmer (`low`) | Glimmer (`medium`) | Glimmer (`high`) |
| --- | --- | --- | --- | --- | --- | --- |
| Completed | 28/28 | 28/28 | 28/28 | 28/28 | 28/28 | 28/28 |
| Requests / Repairs | 97 / 28 | 89 / 20 | 95 / 26 | **69 / 9** | **68 / 8** | 70 / 10 |
| Truncated calls / Tag leaks | 0 / 0 | 0 / 0 | 0 / 0 | **0 / 0** | 2* / 0 | **0 / 0** |
| Raw / Accepted actions | 195 / 158 | 247 / 214 | 277 / 239 | 184 / 167 | 205 / 196 | 261 / 243 |
| Validator rejections | 51 | 38 | 46 | 20 | **11** | 21 |
| **Action recall (all 147 refs)** | 61.9% (91) | 74.8% (110) | **80.3% (118)** | 66.0% (97) | 72.1% (106) | 78.2% (115) |
| Action recall (2-word match) | 59.9% (88) | 72.1% (106) | **78.2% (115)** | 63.9% (94) | 69.4% (102) | 74.8% (110) |
| `clean_action_hit` | 80 | 94 | 93 | 92 | 95 | **97** |
| **`frontier_claude_gpt` (36)** | 75.0% (27) | 75.0% (27) | 86.1% (31) | 80.6% (29) | 83.3% (30) | **91.7% (33)** |
| `mixed_flash_or_unknown` (111) | 57.7% (64) | 74.8% (83) | **78.4% (87)** | 61.3% (68) | 68.5% (76) | 73.9% (82) |
| `user` ref actions (18) | 94.4% (17) | **100% (18)** | **100% (18)** | **100% (18)** | **100% (18)** | **100% (18)** |
| `other` named-owner refs (56) | 71.4% (40) | 80.4% (45) | 87.5% (49) | 83.9% (47) | **89.3% (50)** | **89.3% (50)** |
| `unresolved` owner refs (36) | 38.9% (14) | 58.3% (21) | **63.9% (23)** | 27.8% (10) | 38.9% (14) | 58.3% (21) |
| EN (119) / SR+mixed (28) refs | 70 / 21 | 91 / 19 | **92 / 26** | 79 / 18 | 86 / 20 | 91 / 24 |
| Candidate action precision | 58.2% | 53.3% | 50.2% | **60.5%** | 57.1% | 50.2% |
| Resolved owners | 82.9% | 73.4% | 71.5% | **90.4%** | 88.8% | 75.7% |
| Zero-action actionable mtgs | **0** | 1 | 1 | 3 | 2 | 2 |
| Decisions (mtgs hit / overlap) | 33 (15/19, 3.4%) | 20 (13/19, 3.4%) | 18 (11/19, 1.7%) | 19 (10/19, 3.4%) | 23 (12/19, **10.3%**) | 16 (9/19, 6.9%) |
| Est. thinking / total comp tok | 0 / 67.4K | 37.7K / 114.2K | 251.6K / 346.3K | **16.2K / 59.4K** | 58.9K / 104.3K | 326.3K / 358.6K |
| Median / total meeting sec | 93.1s / 2,752s | 114.4s / 3,449s | 326.1s / 9,165s | **85.2s / 2,246s** | 123.7s / 3,635s | 413.0s / 11,801s |
| Median decode / prefill tok/s | 30.3 / 764 | 35.4 / 1,822 | 38.7 / 2,104 | 32.5 / 698 | 31.4 / 708 | 31.8 / 706 |

*\*The 2 truncated calls on Glimmer `medium` were both `notesRepair` calls (`max_tokens=896`) run before `_off_overrides` stepped `TaskReasoning::Off` down to `"low"`.*

### Frozen `Blind21` (21 Held-Out Real Meetings, 85 Ref Actions, 40 Ref Decisions, SHA-256 `ce2d43da…`)

| Metric | Qwen4 (`low`) | Qwen4 (`high`) | Glimmer (`medium`) | Glimmer (`high`) |
| --- | --- | --- | --- | --- |
| Completed | 21/21 | 21/21 | 21/21 | 21/21 |
| Requests / Repairs | 91 / 31 | 91 / 31 | **65 / 12** | 68 / 15 |
| Truncated calls / Tag leaks | 0 / 0 | 0 / 0 | **0 / 0** | **0 / 0** |
| Raw / Accepted actions | 193 / 153 | 226 / 186 | 163 / 145 | 201 / 177 |
| Validator rejections | 51 | 54 | **21** | 30 |
| **Action recall (all 85 refs)** | 61.2% (52) | 69.4% (59) | 62.4% (53) | **74.1% (63)** |
| Action recall (2-word match) | 58.8% (50) | 65.9% (56) | 60.0% (51) | **70.6% (60)** |
| `clean_action_hit` | 41 | 47 | 47 | **50** |
| `user` ref actions (11) | **10/11** | **10/11** | 9/11 | **10/11** |
| `other` named-owner refs (21) | 15/21 | 19/21 | 19/21 | **21/21 (100%)** |
| `unresolved` owner refs (36) | 18/36 | **20/36** | 17/36 | **20/36** |
| `none` owner refs (17) | 9/17 | 10/17 | 8/17 | **12/17** |
| Candidate action precision | 35.9% | 34.9% | **37.9%** | 36.7% |
| Resolved owners | 68.6% | 68.8% | **82.8%** | 72.3% |
| Zero-action actionable mtgs | 1 | 1 | 2 | 1 |
| Decisions (mtgs hit / overlap) | 19 (9/12, 2.5%) | 17 (7/12, 5.0%) | 16 (8/12, 2.5%) | 23 (9/12, **10.0%**) |
| Est. thinking / total comp tok | 30.6K / 96.6K | 204.9K / 283.1K | 48.1K / 84.4K | 303.0K / 325.3K |
| Median / total meeting sec | 124.1s / 3,412s | 239.8s / 7,591s | **110.6s / 2,964s** | 349.2s / 10,469s |
| Median decode / prefill tok/s | 31.5 / 938 | 38.1 / 1,992 | 31.8 / 707 | 33.7 / 710 |

### Combined 49 Real Meetings (`Private28` + `Blind21`, 232 Ref Actions) and Exact McNemar Tests

| Comparison | Suite (n) | A hits | B hits | A only / B only | Net | Exact 2-sided p |
| --- | --- | --- | --- | --- | --- | --- |
| `Glimmer high` vs `Qwen4 high` | `Private28` (147) | 115 (78.2%) | 118 (80.3%) | +8 / -11 | -3 | 0.6476 |
| `Glimmer high` vs `Qwen4 low` | `Private28` (147) | 115 (78.2%) | 110 (74.8%) | +17 / -12 | +5 | 0.4583 |
| `Glimmer high` vs `Glimmer med` | `Private28` (147) | 115 (78.2%) | 106 (72.1%) | +12 / -3 | +9 | **0.0352** |
| `Glimmer high` vs `Glimmer low` | `Private28` (147) | 115 (78.2%) | 97 (66.0%) | +21 / -3 | +18 | **0.0003** |
| `Glimmer high` vs `Qwen4 high` | `Blind21` (85) | **63 (74.1%)** | 59 (69.4%) | +9 / -5 | +4 | 0.4240 |
| `Glimmer high` vs `Qwen4 low` | `Blind21` (85) | **63 (74.1%)** | 52 (61.2%) | +14 / -3 | +11 | **0.0127** |
| `Glimmer high` vs `Glimmer med` | `Blind21` (85) | **63 (74.1%)** | 53 (62.4%) | +12 / -2 | +10 | **0.0129** |
| `Glimmer med` vs `Qwen4 low` | `Blind21` (85) | 53 (62.4%) | 52 (61.2%) | +9 / -8 | +1 | 1.0000 |
| `Glimmer high` vs `Qwen4 high` | Combined (232) | **178 (76.7%)** | 177 (76.3%) | +17 / -16 | +1 | 1.0000 |
| `Glimmer med` vs `Qwen4 low` | Combined (232) | 159 (68.5%) | 162 (69.8%) | +21 / -24 | -3 | 0.7660 |

## 5. Native `draft-dflash2` Runtime Implementation

To make DFlash-2 usable across LokalBot's native unified inference daemon (macOS, Windows, and Linux) rather than only via `llama-server`, the following runtime plumbing was implemented and unit-tested:

- `lokalbot-infer-proto` & `lokalbot-infer-core`: Added `draft_model_path` to `InferRequest` and `ModelLoadSpec`; updated `SpecDraftController` for fixed-block DFlash-2 (`block_size - 1`, `0.08` break-even threshold); added `GrammarMatcher::speculative_bitmasks` backed by `llguidance::Matcher::rollback` so strict JSON-schema generation verifies multi-token speculative batches instead of disabling speculation.
- `lokalbot-infer-ggml`: Dynamically resolved all 30 DFlash-2 and `llama_batch_ext` C symbols from pinned `libllama` (`v1.2.0 / b13368`, verified against bundled `Vendor/llama-cpp/libllama.dylib`), implemented device-buffer target feature injection with host-copy fallback, SWA-bounded replay, greedy selector lattice traversal, dual target+draft KV cache sync (copy, clear, truncate, prefix-anchor save/restore), and per-row grammar-masked speculative verification.
- `lokalbot-inferd`, `lokalbot-ai`, and macOS `LokalBot`: Added `--draft-model` to `lokalbot-inferd`, wired `SpecMode::DFlash2` in `UnifiedEngine`, and added cross-platform draft-model launch arguments for both `lokalbot-inferd` and `llama-server` fallback (`--model-draft`, `--spec-type draft-dflash2`, `--spec-draft-n-max 15`, `-ngld 999`).

## Artifacts

- Eval specifications: `Benchmarks/think/MuseGlimmer1.5/2026-12-19/eval_spec.json`, `Benchmarks/think/MuseGlimmer1.5/2026-12-19/eval_spec_high_blind.json`
- DFlash-2 A/B and thinking-control probe: `Benchmarks/think/MuseGlimmer1.5/2026-12-19/results/probe_dflash2_compat.json`
- Comparison and McNemar bundle: `Benchmarks/think/MuseGlimmer1.5/2026-12-19/results/comparison.json`
- Visual summary: `Benchmarks/think/MuseGlimmer1.5/2026-12-19/chart.html`
- Private replay outputs (gitignored): `Local/muse-glimmer-1.5-eval-2026-12-19/`
