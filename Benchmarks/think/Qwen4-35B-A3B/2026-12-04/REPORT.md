# Qwen4-35B-A3B Evaluation for LokalBot (`llama.cpp v1.1.1 / b12977`)

Date: 2026-12-04  
Candidate: `Qwen/Qwen4-35B-A3B` (`ggml-org/Qwen4-35B-A3B-GGUF`, `Q4_K_M`, 3 shards / 30.64 GiB total with lazy-loaded 20B PLE n-gram table, Apache-2.0)  
Baselines: `Qwen3.5-4B-LokalBot-v4` (`Q4_K_M`, 2.55 GiB) and `MiniCPM5-15B-A2.5B` (`Q4_K_M`, 8.49 GiB) evaluated on the identical frozen suites and `Benchmarks/think/ModelEval/` scorers.  
Runtime: `llama.cpp v1.1.1 (b12977)` CUDA 12.8 on `vast.ai` `NVIDIA RTX 5000 Ada` (32,760 MiB VRAM), headless Rust `notes_replay` (`notes-generation-metrics.json`), `--parallel 3 -c 98304 -ngl 99 -fa on --min-p 0 --top-k 20`.

## Recommendation

**Strong yes as a high-RAM / desktop-GPU built-in catalog tier (32 GB+ Macs and 24-32 GB+ GPUs). Do not replace `Qwen3.5-4B-LokalBot-v4` as the default for 8-16 GB machines.**

Zero-shot `Qwen4-35B-A3B` (`Q4_K_M`) is the strongest local model we have evaluated across LokalBot's suites so far. Even in fast `off` mode it beat our fine-tuned `Qwen3.5-4B-LokalBot-v4` on `Private28`, `Blind21`, `Memory120`, `DayDigest` own-line recall, and `Ask & Agent`. With `reasoning=low` (512-token budget), its `Private28` action recall jumped to `72.8%` (`107/147`) and `frontier_claude_gpt` recall reached `83.3%` (`30/36`), beating fine-tuned `Qwen3.5-4B-LokalBot-v4` by `+21.8 pp` overall (`+46` gained / `-14` lost, exact McNemar `p < 0.0001`) while raising precision from `34.3%` to `55.2%` and cutting validator rejections from `71` down to `50`.

Three concrete caveats apply before adding it to the built-in catalog:

1. **Hardware footprint (30.64 GiB disk, 22.5 GiB VRAM at 98K ctx / 3 slots).** Under `llama.cpp v1.1.1`'s default `--lazy-mode auto`, the `10.73 GiB` 20B PLE n-gram table stays on disk and out of VRAM, leaving `23,007 MiB` (`22.5 GiB`) resident in VRAM across 3 parallel 32K slots (about `20.5-21.5 GiB` at 1-2 slots). That fits 32 GB+ Macs and 24-32 GB+ GPUs cleanly, while 8 GB and 16 GB machines still need `Qwen3.5-4B-LokalBot-v4`.
2. **Decisions under-extraction (same zero-shot pattern as MiniCPM5).** On `Private28`, `Qwen4-35B-A3B` emitted `27` raw decisions under `off` (`15/19` decision meetings hit, `3.4%` segment overlap) and `16` under `low` (`11/19` meetings, `1.7%` overlap), and `26` on `Blind21` `off` (`8/12` meetings, `12.5%` overlap), compared with `100` / `89` raw decisions (`19/19`, `12/12`, `20.7%` / `42.5%` overlap) for fine-tuned `Qwen3.5-4B-LokalBot-v4`. Because both untuned 15B and 35B models show this exact pattern while beating Qwen v4 on actions, LokalBot's meeting-notes prompt bar for `decisions` likely needs tuning or a small calibration pass for zero-shot models.
3. **`reasoning_effort="off"` Jinja crash when `enable_thinking` is omitted.** In `llama.cpp b12977`, sending `chat_template_kwargs: {"reasoning_effort": "off"}` without also setting `"enable_thinking": false` returns HTTP 500 (`Conflicting thinking settings: enable_thinking=true with reasoning_effort=off`). Both `enable_thinking: false` and `thinking_budget_tokens: 0` work cleanly. In `LinuxWindows/crates/lokalbot-ai/src/think.rs`, `ReasoningLevel::Off` already sends `enable_thinking: false` and `thinking_budget_tokens: 0`; if `qwen4-35b-a3b` ever sets `takes_effort`, map `Off` to `"off"` alongside `enable_thinking: false` (never `"none"`).

## Scope Note and Hardware Hygiene

All four Colab 24 GB+ tiers (`A100`, `L4`, `G4`, `H100`) returned HTTP 503, so this run used a single `vast.ai` `RTX 5000 Ada` 32 GiB box (`$0.362/hr`, destroyed cleanly afterward with `0` active instances). Quality scores are directly comparable across all three models because they ran against identical frozen SHA-256 snapshots and `ModelEval` scorers. **Latency and `llama-bench` throughput are not compared across GPU classes** (`RTX 5000 Ada` vs `Tesla T4` in the 2026-12-03 baseline run).

The `$0.65` vast.ai credit ran out during `Blind21` (`low`) after completing `7/21` meetings (`llama-bench`, all 5 public suites, `Golden6` `off` and `low`, `Private28` `off` and `low`, and `Blind21` `off` all completed 100% cleanly before exit).

## Runtime Footprint and Speed (`NVIDIA RTX 5000 Ada`, `llama.cpp b12977`)

| Metric | Qwen4-35B-A3B `Q4_K_M` (RTX 5000 Ada) |
| --- | --- |
| GGUF shards (`ggml-org` @ `06c1bf24`) | 3 files (`10.4 MiB` + `26.07 GiB` + `4.56 GiB`) |
| Total size on disk | 30.64 GiB (incl. ~10.7 GiB lazy PLE table) |
| Server VRAM (`-c 98304 --parallel 3 -fa on`) | 23,007 MiB (22.5 GiB) |
| Cold startup time | 6.03s |
| `llama-bench` pp512 | 5,632.0 tok/s |
| `llama-bench` pp4096 | 6,330.6 tok/s |
| `llama-bench` tg128 | 104.6 tok/s |
| `notes_replay` median decode / prefill (`Private28 off`) | 54.3 / 3,263.1 tok/s |
| `notes_replay` median decode / prefill (`Private28 low`) | 58.1 / 3,688.5 tok/s |
| `notes_replay` median decode / prefill (`Blind21 off`) | 53.5 / 3,925.5 tok/s |

## Public Benchmarks (3-Way Quality Comparison)

### 1. Compatibility and Thinking Controls (`llama.cpp b12977`)

| Probe variant | Qwen4-35B-A3B result |
| --- | --- |
| `both-controls` (`enable_thinking=false` + `budget=0`) | 200 OK, valid JSON, 0 reasoning chars, `stop` |
| `template-only` (`enable_thinking=false`) | 200 OK, valid JSON, 0 reasoning chars, `stop` |
| `budget-only` (`thinking_budget_tokens=0`) | 200 OK, valid JSON, 0 reasoning chars, `stop` |
| `effort-off` (`reasoning_effort="off"` alone) | HTTP 500 Jinja conflict (`enable_thinking=true` default) |
| `effort-low` (`reasoning_effort="low"`) | 200 OK, valid JSON, 372 reasoning chars, `stop` |
| `default-auto` (no control) | 200 OK, valid JSON, 630 reasoning chars, `stop` |

### 2. SparkX26, Memory120, DayDigest, and Ask & Agent

| Benchmark metric | Qwen3.5-4B v4 | MiniCPM5-15B | Qwen4-35B-A3B |
| --- | --- | --- | --- |
| `SparkX26` extraction factual (`off` / `on`) | 11/12 / 12/12 | 11/12 / 11/12 | 11/12* / 8/12* |
| `SparkX26` 16K long-context | 6/6 fields | 6/6 fields | 6/6 fields |
| `SparkX26` native tools (`off` / `on`) | 6/6 / 6/6 | 5/6 / 4/6 | **6/6 / 6/6** |
| `SparkX26` multi-step Atlas (`off` / `on`) | Pass / Pass | Pass / Pass | **Pass / Pass** |
| `Memory120` overall perfect | 117/120 | 94/120 | **118/120** |
| `Memory120` EN perfect | 93/96 | 85/96 | **95/96** |
| `Memory120` SR perfect (decision / drift) | 24/24 (24 / 0) | 9/24 (17 / 12) | **23/24 (24 / 0)** |
| `DayDigest` recall (`off` / `t=256`) | 100.0% / 95.4% | 96.9% / 98.5% | **100.0% / 100.0%** |
| `DayDigest` own-line (`off` / `t=256`) | 84.6% / 87.7% | 89.2% / 95.4% | **98.5% / 100.0%** |
| `DayDigest` status accuracy (`off` / `t=256`) | 87.5% / 93.4% | 60.0% / 85.5% | **87.9%** / 70.8% |
| `DayDigest` contradictions / unsupported nums | 0 / 0 | 0 / 0 | **0 / 0** |
| `Ask & Agent` single (`off` / `on`) | 12/20 / 17/20 | 18/20 / 15/20 | **20/20 / 19/20** |
| `Ask & Agent` native multi-turn (`off` / `on`) | 3/4 / 4/4 | 4/4 / 4/4 | **4/4 / 4/4** |
| `Ask & Agent` tag leaks / script failures | 0 / 0 | 1 / 1 (`on`) | **0 / 0** |

Notes on strict string checks:
- On `SparkX26`, every single `Qwen4-35B-A3B` extraction miss (`1` under `off`, `4` under `on`) had the exact right answer with an extra parenthetical caveat about relative dates or speaker context (for example `"Friday (relative to Sep 8, so Sep 12)"` instead of `"Friday"`). It made zero factual errors and scored `6/6` native tools in both modes with zero XML fallbacks.
- On `Memory120`, `Qwen4-35B-A3B` had `0` English translations of Serbian, `0` Russian drift, `0` mixed-script words, and `0` excluded-sensitive leaks. Its two non-perfect items out of 120 were `P09-yes` (recalled the exact Linux fact with `kind="preference"` instead of `fact`) and `P59-yes` (wrote grammatical Serbian Cyrillic `"Желим да објавим свој први роман следеће године."` using Ekavian spelling).
- On `Ask & Agent`, `Qwen4-35B-A3B` scored a clean `24/24` under `off` (`10/10` EN, `5/5` SR-Latn, `5/5` SR-Cyrl, `4/4` native agent). Its single automated miss under `on` (`ask_en_abstention_salary_missing`) explicitly stated that the notes contain no offer or compensation details and only missed the keyword group string.
- On `DayDigest`, `thinking_off` was clearly better than `thinking_256` (`87.9%` vs `70.8%` task status accuracy while keeping `100.0%` recall and `98.5%` own-line separation).

## Meeting Notes Pipeline (`notes_replay` + `notes-generation-metrics.json`)

### 3. Golden6 Synthetic Rubric (`summary.md` + `outcomes.json`)

| Metric | Qwen3.5-4B v4 (`off`) | MiniCPM5 (`low`) | Qwen4-35B (`off`) | Qwen4-35B (`low`) |
| --- | --- | --- | --- | --- |
| Completed | 6/6 | 6/6 | 6/6 | 6/6 |
| Rubric facts recall | 42/44 (95.5%) | 44/44 (100.0%) | 41/44 (93.2%) | 41/44 (93.2%) |
| Non-decision traps avoided | 12/12 (100%) | 12/12 (100%) | 12/12 (100%) | 12/12 (100%) |
| User-attributed actions | 10/13 (76.9%) | 13/13 (100.0%) | 11/13 (84.6%) | 11/13 (84.6%) |
| Script-clean meetings | 6/6 | 5/6 (`провjeре`) | **6/6** | 5/6 (Latin on `staging-sr`) |
| Raw / Accepted actions | 32 / 31 | 34 / 31 | 35 / 32 | 37 / 33 |
| Validator rejections | 0 | 2 | 1 | 2 |

On `staging-sr` under `low`, Qwen4-35B-A3B switched script from Cyrillic to Latin Serbian (zero Russian drift and zero mixed-script typos); under `off` it stayed `6/6` script-clean.

### 4. Real Meetings: Frozen `Private28` (28 Meetings, 147 Ref Actions, 58 Ref Decisions)

| Metric | Qwen3.5-4B v4 (`off`) | MiniCPM5 (`low`) | Qwen4-35B (`off`) | Qwen4-35B (`low`) |
| --- | --- | --- | --- | --- |
| Completed | 28/28 | 28/28 | 28/28 | **28/28** |
| Requests / Repairs | 103 / 34 | 105 / 42 | 76 / 19 | **92 / 23** |
| Truncated / Tag leaks | 0 / 0 | 0 / 0 | 0 / 0 | **0 / 0** |
| Raw / Accepted notes | 734 / 733 | 653 / 640 | 764 / 762 | **794 / 792** |
| Raw / Accepted actions | 306 / 236 | 419 / 260 | 173 / 139 | **253 / 210** |
| Validator rejections | 71 | 185 | **37** | **50** |
| Action recall (all 147 refs) | 51.0% (75/147) | 44.2% (65/147) | 56.5% (83/147) | **72.8% (107/147)** |
| Action recall (2-word match) | 48.3% (71/147) | 40.8% (60/147) | 55.1% (81/147) | **70.7% (104/147)** |
| **`frontier_claude_gpt` (36 refs)** | 52.8% (19/36) | 58.3% (21/36) | 61.1% (22/36) | **83.3% (30/36)** |
| `mixed_flash_or_unknown` (111 refs) | 50.5% (56/111) | 39.6% (44/111) | 55.0% (61/111) | **69.4% (77/111)** |
| `user` ref actions (18 refs) | 83.3% (15/18) | 94.4% (17/18) | 88.9% (16/18) | **94.4% (17/18)** |
| EN ref actions (119 refs) | 52.9% (63/119) | 47.9% (57/119) | 57.1% (68/119) | **73.1% (87/119)** |
| SR and mixed refs (28 refs) | 42.9% (12/28) | 28.6% (8/28) | 53.6% (15/28) | **71.4% (20/28)** |
| Candidate action precision | 34.3% | 29.2% | 59.0% | **55.2%** |
| Resolved owners | 55.5% (131/236) | 52.7% (137/260) | 71.2% (99/139) | **75.2% (158/210)** |
| Zero-action actionable mtgs | 0 | 1 | 1 (1 rej) | 2 (1 empty, 1 rej) |
| Raw / Final decisions | 100 / 92 | 29 / 20 | 27 / 27 | 16 / 15 |
| Decision meetings hit | **19/19** | 12/19 | 15/19 | 11/19 |
| Decision segment overlap | **20.7% (12/58)** | 1.7% (1/58) | 3.4% (2/58) | 1.7% (1/58) |
| Exact McNemar vs Qwen3.5 v4 (`off`) | baseline | -10 (`p=0.237`) | +8 (`p=0.302`) | **+32 (`p<0.0001`)** |

Paired exact McNemar details on `Private28`:
- `Qwen3.5-4B v4 (off)` vs `Qwen4-35B (low)`: `+46` gained, `-14` lost, net `+32` (`p < 0.0001`).
- `Qwen4-35B (off)` vs `Qwen4-35B (low)`: `+36` gained, `-12` lost, net `+24` (`p = 0.0007`).
- `MiniCPM5 (low)` vs `Qwen4-35B (low)`: `+48` gained, `-6` lost, net `+42` (`p < 0.0001`).

Rejection telemetry on `Private28` (`low`) shows why `Qwen4-35B-A3B` ran so cleanly without fine-tuning: it recorded `0` `ownership_quote_not_found` rejections (vs `42` for MiniCPM5 `low` and `13` for Qwen3.5-4B v4) and only `16` `unsupported_commitment` rejections (vs `104` for MiniCPM5 `low` and `35` for Qwen3.5-4B v4).

### 5. Real Meetings: Frozen `Blind21` (21 Meetings, 85 Ref Actions, 40 Ref Decisions)

| Metric | Qwen3.5-4B v4 (`off`) | MiniCPM5 (`off`) | MiniCPM5 (`low`) | Qwen4-35B (`off`) |
| --- | --- | --- | --- | --- |
| Completed | 21/21 | 20/21 | 21/21 | **21/21** |
| Requests / Repairs | 90 / 30 | 73 / 23 | 104 / 51 | **71 / 19** |
| Raw / Accepted actions | 259 / 187 | 127 / 93 | 359 / 192 | **140 / 115** |
| Validator rejections | 74 | 47 | 194 | **36** |
| Action recall (all 85 refs) | 45.9% (39/85) | 31.8% (27/85) | 43.5% (37/85) | **50.6% (43/85)** |
| Action recall (2-word match) | 42.4% (36/85) | 28.2% (24/85) | 42.4% (36/85) | **50.6% (43/85)** |
| `user` ref actions (11 refs) | 72.7% (8/11) | 81.8% (9/11) | 90.9% (10/11) | 81.8% (9/11) |
| Zero-action actionable mtgs | 0 | 9 | 1 | 3 (2 empty, 1 rej) |
| Raw / Final decisions | 89 / 86 | 21 / 18 | 14 / 10 | 26 / 25 |
| Decision meetings hit | **12/12** | 7/12 | 5/12 | 8/12 |
| Decision segment overlap | **42.5% (17/40)** | 5.0% (2/40) | 2.5% (1/40) | 12.5% (5/40) |
| Exact McNemar vs Qwen3.5 v4 (`off`) | baseline | -12 (`p=0.050`) | -2 (`p=0.864`) | +4 (`p=0.541`) |

`Blind21` (`low`) stopped after `7/21` meetings when the `$0.65` vast.ai credit hit `$0` and is excluded from aggregate scoring.

## Artifacts

- 3-way comparison bundle: `Benchmarks/think/Qwen4-35B-A3B/2026-12-04/results/comparison.json`
- Eval specification: `Benchmarks/think/Qwen4-35B-A3B/2026-12-04/eval_spec.json`
- Interactive visual summary: `Benchmarks/think/Qwen4-35B-A3B/2026-12-04/chart.html`
- Reusable vast.ai runner: `Benchmarks/think/ModelEval/run_vast.py`
- Private replay outputs (gitignored): `Local/qwen4-35b-a3b-b12977-eval-2026-12-04/`
