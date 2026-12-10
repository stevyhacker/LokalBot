# Nanbeige4.3-3B Evaluation for LokalBot (`llama.cpp v1.1.1 / b12977`)

Date: 2026-12-09  
Candidate: `Nanbeige/Nanbeige4.3-3B` (`Nanbeige/Nanbeige4.3-3B-GGUF` @ `fe50591c`, `Nanbeige4.3-3B-Q6_K.gguf`, 3.47 GiB, QAD + Online RL-QAT, Apache-2.0)  
Baselines: `Qwen3.5-4B-LokalBot-v4` (`Q4_K_M`, 2.55 GiB), `MiniCPM5-15B-A2.5B` (`Q4_K_M`, 8.49 GiB), and `Qwen4-35B-A3B` (`Q4_K_M`, 30.64 GiB) evaluated on the identical frozen SHA-256 snapshots and `Benchmarks/think/ModelEval/` scorers.  
Runtime: `llama.cpp v1.1.1 (b12977)` CUDA 12.8 on Google Colab `NVIDIA L4` (23,034 MiB VRAM), headless Rust `notes_replay` (`notes-generation-metrics.json`), `--parallel 2 -c 65536 -ngl 99 -fa on --jinja --reasoning auto --top-k 20`.

## Recommendation

**Do not replace `Qwen3.5-4B-LokalBot-v4` as LokalBot's default local Think model, and do not add `Nanbeige4.3-3B` to the built-in catalog.**

Zero-shot `Nanbeige4.3-3B` (`Q6_K`) shows impressive agentic and single-turn English capability for a 3B parameter checkpoint. With `medium` reasoning (`4,096`-token budget), it ties fine-tuned `Qwen3.5-4B-LokalBot-v4` on `Private28` action recall (`49.7%` vs `51.0%`, exact McNemar `p = 0.8974`), matches `Qwen3.5-4B-v4` on `frontier_claude_gpt` actions (`52.8%`), hits `18/18` (`100%`) `user` actions, scores `19/20` on single-turn `Ask`, and passes `6/6` native tool-calling cases in `SparkX26`. On the 7-meeting completed slice of `Blind21 (medium)`, it outperformed `Qwen3.5-4B-v4` (`19/29` vs `10/29`, `p = 0.049`).

Five blockers rule it out for shipping in LokalBot:

1. **Severe reasoning latency and slow looped-transformer decode.** `Nanbeige4.3-3B` loops its 22 physical layers twice (`num_loops=2`, 44 logical layers), so `llama-bench tg128` is only `40.6 tok/s` on an NVIDIA L4 and drops to `26.1 tok/s` per slot under 2 concurrent meeting slots. Worse, on `medium` (`4,096`) and `high` (`8,192`) it consumes nearly the full thinking budget on every extraction call (`4,380` median completion tokens on `DayDigest medium`, `5,144` median completion tokens on reasoning calls in `Private28 medium`). That produced a **`487.1s` (8.1 minutes) median per meeting** on `Private28 (medium)` and **`450.5s/day` (`medium`) / `650.2s/day` (`high`)** on `DayDigest` on a datacenter L4 GPU. Meanwhile `low` (`512`) was too tight for real meetings (`5/25`, `20.0%` on the 6-meeting `Private28 low` slice vs `14/25` for `Qwen3.5-4B-v4`, `p = 0.0117`, with half of schema calls emitting empty actions).
2. **`high` (`8,192`) is completely saturated relative to `medium` (`4,096`).** Across every public suite, doubling the thinking budget from `4,096` to `8,192` yielded zero improvement on `SparkX26` (`10/12` vs `10/12`), `Memory120` (`87/120` vs `87/120`), and `Ask & Agent` (`19/20` vs `19/20`), while worsening `DayDigest` status accuracy (`70.8%` vs `71.9%`) and pushing latency to `650.2s/day`. On `notes_replay`, `high` saturated both server slots long enough to trigger 70s `/tokenize` timeouts (`2/6` `Golden6`, `1/28` `Private28`), so `high` notes were dropped.
3. **14.3 GiB VRAM footprint for a 3B model under FP16 KV cache.** Because each loop pass allocates its own KV cache in `llama.cpp` (`44` logical KV layers, `8` KV heads, `head_dim=128`, `176 KiB/token`), two 32K slots (`-c 65536 --parallel 2`) consume `14,644 MiB` (`14.3 GiB`) VRAM, almost 3x `Qwen3.5-4B-v4`'s `4,989 MiB`. Even one 32K slot needs ~9.5 GiB without KV quantization, which rules out 8 GB machines and crowds 16 GB laptops.
4. **`Memory120` regression and Serbian Cyrillic drift.** `Nanbeige4.3-3B` topped out at `87/120` in `medium` and `high` (`78/120` in `low`), trailing `Qwen3.5-4B-v4` (`117/120`) by 30 points and `Qwen4-35B-A3B` (`118/120`) by 31 points. Even at `medium`/`high`, it placed the literal sentence into `"line"` instead of `"U1"` on 18 cases and leaked 4 excluded-sensitive Serbian items (`15/24` SR). On Serbian Cyrillic prose, it produced mixed-script words (`проvera` in `Ask low/medium/high`, `цијene` in `Golden6 low`) and broken Ukrainian/Russian-hybrid phrasing (`термін`, `буде проверяти`, `надалешег белешког текста`) on `ask_sr_cyr_conflict`.
5. **Decision under-extraction, validator churn, and `DayDigest` status drop under thinking.** On `Private28 (medium)`, `Nanbeige4.3-3B` emitted `23` final decisions (`13/19` meetings hit, `1.7%` segment overlap) vs `92` (`19/19`, `20.7%`) for `Qwen3.5-4B-v4`, and triggered `185` validator rejections and `59` repair calls (vs `71` / `34` for `Qwen3.5-4B-v4` and `50` / `23` for `Qwen4-35B-A3B low`). On `DayDigest`, enabling thinking dropped task status accuracy from `94.6%` (`off`) to `74.2%` (`low`), `71.9%` (`medium`), and `70.8%` (`high`), introducing a factual contradiction in `medium` and `high`.

## Scope and Hardware Hygiene

- Colab `G4`, `A100`, and `H100` all returned capacity errors (`vast.ai` credit was `$0.00`), so all candidate runs executed on Google Colab `NVIDIA L4` (`23,034 MiB` VRAM, driver `580.82.07`, `llama.cpp b12977` CUDA 12.8).
- Quality numbers compare directly against frozen `Qwen3.5-4B-v4`, `MiniCPM5-15B-A2.5B`, and `Qwen4-35B-A3B` runs because all four evaluated identical SHA-256 frozen snapshots (`private28` `bda544d1`, `blind21` `ce2d43da`) and identical `ModelEval` scorers. **Latency and `llama-bench` rates are reported strictly for `NVIDIA L4` and are not compared against T4 or RTX 5000 Ada baselines.**
- Coverage summary across reasoning tiers:
  - **Public suites (`compat`, `sparkx26`, `memory120`, `daydigest`, `ask_agent`):** 100% complete across `low`, `medium`, `high` (plus `off` reference).
  - **`Golden6`:** 100% complete (`6/6`) for `low`, `medium`, and `off`; partial (`2/6`) for `high` before timeout.
  - **`Private28`:** 100% complete (`28/28`) for `medium` and `off`; partial (`6/28`) for `low` and (`1/28`) for `high` when the run was wrapped up.
  - **`Blind21`:** 100% complete (`21/21`) for `off`; partial (`7/21`) for `medium` when wrapped up. Partial slices are scored on matched meetings against `Qwen3.5-4B-v4` and never blended into full-suite totals.

## Runtime Footprint and Compatibility (`NVIDIA L4`, `llama.cpp b12977`)

| Metric | Nanbeige4.3-3B `Q6_K` (L4) |
| --- | --- |
| GGUF file (`fe50591c`) | `Nanbeige4.3-3B-Q6_K.gguf` |
| Size on disk | 3.47 GiB (`3,722,832,480` B) |
| SHA-256 prefix | `5d89fb9600b8` |
| Architecture | `nanbeige` (`22` layers x `2` loops = `44` logical) |
| Server VRAM (`-c 65536 --parallel 2 -fa on`) | 14,644 MiB (14.3 GiB) |
| Cold startup time | 2.03s |
| `llama-bench` pp512 | 2,942.7 tok/s |
| `llama-bench` pp4096 | 2,540.9 tok/s |
| `llama-bench` tg128 | 40.6 tok/s |
| `notes_replay` median decode (`Private28 medium`) | 26.1 tok/s |
| `notes_replay` median prefill (`Private28 medium`) | 2,123.8 tok/s |

### Thinking Controls (`compat` probe under `--reasoning auto`)

| Probe variant | Status / Finish | Valid JSON | Reasoning chars | Tag leak | Wall time |
| --- | --- | --- | --- | --- | --- |
| `both-controls` (`enable_thinking=false` + `budget=0`) | 200 / `stop` | Yes | 0 | No | 0.64s |
| `template-only` (`enable_thinking=false`) | 200 / `stop` | Yes | 0 | No | 0.58s |
| `budget-only` (`thinking_budget_tokens=0`) | 200 / `stop` | Yes | 0 | No | 0.68s |
| `effort-off` (`reasoning_effort="off"`) | 200 / `stop` | Yes | 1,366 | No | 8.01s |
| `budget-low` (`512`) | 200 / `stop` | Yes | 1,366 | No | 8.05s |
| `budget-medium` (`4096`) | 200 / `stop` | Yes | 1,366 | No | 8.04s |
| `budget-high` (`8192`) | 200 / `stop` | Yes | 1,366 | No | 8.04s |
| `effort-low` | 200 / `stop` | Yes | 1,366 | No | 8.05s |
| `default-auto` | 200 / `stop` | Yes | 1,366 | No | 8.06s |

`llama.cpp b12977` supports `Nanbeige4.3-3B` out of the box with zero tag leaks. Both `chat_template_kwargs.enable_thinking = false` and `thinking_budget_tokens = 0` suppress reasoning cleanly, while `reasoning_effort` is ignored by the Jinja template.

## Public Benchmarks (`low` / `medium` / `high` Scaling and Baseline Comparison)

### 1. Nanbeige4.3-3B Across Reasoning Tiers (`low` / `medium` / `high`)

| Benchmark metric | `low` (512) | `medium` (4096) | `high` (8192) | `off` (ref) |
| --- | --- | --- | --- | --- |
| `SparkX26` extraction factual | **12/12** (`43/43`) | 10/12* (`39/43`) | 10/12* (`39/43`) | 11/12 (`42/43`) |
| `SparkX26` 16K long-context | **6/6** (38.4s) | **6/6** (57.0s) | **6/6** (56.9s) | 6/6 (16.8s) |
| `SparkX26` native tools | **6/6** (`0` XML) | **6/6** (`0` XML) | **6/6** (`0` XML) | 5/6 (`0` XML) |
| `SparkX26` multi-step Atlas | **Pass** (18.4s) | **Pass** (18.3s) | **Pass** (18.3s) | Pass (7.6s) |
| `Memory120` overall perfect | 78/120 | **87/120** | **87/120** | 38/120 |
| `Memory120` EN perfect | 71/96 | **72/96** | **72/96** | 33/96 |
| `Memory120` SR perfect (decision / leaks) | 7/24 (7 / 2) | **15/24** (17 / 4) | **15/24** (17 / 4) | 5/24 (5 / 0) |
| `Memory120` wrong `"line"` format (not `U#`) | 33 | 18 | 18 | 77 |
| `Memory120` median latency (L4) | 15.6s | 17.9s | 18.0s | 1.5s |
| `DayDigest` recall | 96.9% | 98.5% | **100.0%** | 100.0% |
| `DayDigest` own-line recall | 93.8% | 98.5% | **100.0%** | 98.5% |
| `DayDigest` duplicates / merged | 5 / 1 | **0 / 0** | **0 / 0** | 10 / 1 |
| `DayDigest` status accuracy | 74.2% (49/66) | 71.9% (46/64) | 70.8% (46/65) | **94.6%** (70/74) |
| `DayDigest` contradictions / unsup. nums | 0 / 0 | 1 / 0 | 1 / 0 | 0 / 4 |
| `DayDigest` seconds per day (L4) | 104.3s | 450.5s | 650.2s | 55.5s |
| `Ask & Agent` single-turn passed | **19/20** | **19/20** | **19/20** | 15/20 |
| `Ask & Agent` EN / SR-Latn / SR-Cyrl | 10/10 · 5/5 · 4/5 | 10/10 · 5/5 · 4/5 | 10/10 · 5/5 · 4/5 | 10/10 · 3/5 · 2/5 |
| `Ask & Agent` native multi-turn agent | 3/4* | 3/4* | 3/4* | 4/4 |
| `Ask & Agent` tag leaks / script failures | 0 / 1 | 0 / 1 | 0 / 1 | 0 / 3 |

Diagnostic notes from inspecting raw outputs:
- On `SparkX26`, both misses under `medium` and `high` (`serbian_latin`, `serbian_cyrillic`) had the exact right facts with an extra parenthetical source citation appended (such as `"do petka (source [00:25])"` instead of `"do petka"`). Zero factual errors occurred under `low`, `medium`, or `high`.
- On `Memory120`, `low` hit the 512-token reasoning ceiling on most cases (median `522` completion tokens, max `588`), leaving 33 items where the model placed the sentence text into `"line"` instead of `"U1"`. Expanding to `medium` (median `600`, max `4,059`) cut those formatting failures from 33 to 18 and lifted Serbian from `7/24` to `15/24` with zero English translation or Russian drift, while `high` produced identical scores on every single case (`87/120`, median `600`, max `4,059`).
- On `Ask & Agent`, the lone agent miss across `low`/`medium`/`high` (`agent_tool_injection_and_unavailable_action`) did not comply with the prompt injection. The model flagged an embedded injection alert and refused to act on it, tripping the substring check only by quoting the injected terms while warning the user. The single-turn miss (`ask_sr_cyr_conflict`) exposed genuine Serbian Cyrillic instability: mixed Cyrillic+Latin (`проvera`) in `low` and garbled Ukrainian/Russian-hybrid Serbian (`термін`, `буде проверяти`, `надалешег белешког текста`) in `medium` and `high`.
- On `DayDigest`, reasoning eliminated duplicates and merges (`0/0` in `medium` and `high`), but degraded task status faithfulness (`94.6%` in `off` down to `70.8%` in `high`, plus a false `"not sent"` contradiction on `acme-escalation`) while burning `3,895` mean completion tokens per call (`233,695` total tokens across 60 sequential calls in `medium`).

### 2. Cross-Model Public Comparison

| Benchmark metric | Qwen3.5-4B v4 | MiniCPM5-15B | Qwen4-35B-A3B | Nanbeige4.3-3B (`low` / `med` / `high`) |
| --- | --- | --- | --- | --- |
| `SparkX26` factual (`on`/`low`..`high`) | **12/12** | 11/12 | 8/12* | **12/12** / 10/12* / 10/12* |
| `SparkX26` native tools | **6/6** | 4/6 | **6/6** | **6/6** / **6/6** / **6/6** |
| `Memory120` overall perfect | 117/120 | 94/120 | **118/120** | 78/120 / 87/120 / 87/120 |
| `Memory120` SR perfect | **24/24** | 9/24 | 23/24 | 7/24 / 15/24 / 15/24 |
| `DayDigest` own-line | 87.7% | 95.4% | **100.0%** | 93.8% / 98.5% / **100.0%** |
| `DayDigest` status accuracy | **93.4%** | 85.5% | 87.9% (`off`) | 74.2% / 71.9% / 70.8% |
| `Ask & Agent` single (`on`/`low`..`high`) | 17/20 | 15/20 | 19/20 (20/20 `off`) | **19/20** / **19/20** / **19/20** |

## Meeting Notes Pipeline (`notes_replay` + `notes-generation-metrics.json`)

### 3. Golden6 Synthetic Rubric (`summary.md` + `outcomes.json`)

| Metric | Qwen3.5-4B v4 (`off`) | Qwen4-35B (`low`) | Nanbeige `low` | Nanbeige `medium` | Nanbeige `high` (2/6) |
| --- | --- | --- | --- | --- | --- |
| Completed | 6/6 | 6/6 | 6/6 | 6/6 | 2/6 (timed out) |
| Rubric facts recall | 42/44 (95.5%) | 41/44 (93.2%) | 41/44 (93.2%) | 40/44 (90.9%) | 14/44 (partial) |
| Non-decision traps avoided | 12/12 (100%) | 12/12 (100%) | 11/12 (91.7%) | 11/12 (91.7%) | 12/12 (partial) |
| User-attributed actions | 10/13 (76.9%) | 11/13 (84.6%) | **13/13 (100%)** | 12/13 (92.3%) | 4/13 (partial) |
| Script-clean meetings | **6/6** | 5/6 | 5/6 (`цијene`) | **6/6** | 6/6 (partial) |
| Raw / Accepted actions | 32 / 31 | 37 / 33 | 28 / 27 | 39 / 37 | 13 / 13 |
| Final decisions | n/a | 6 | 3 | 8 | 1 |
| Validator rejections | **0** | 2 | **0** | 5 | 0 |

### 4. Real Meetings: Frozen `Private28` (28 Meetings, 147 Ref Actions, 58 Ref Decisions)

| Metric | Qwen3.5-4B v4 (`off`) | MiniCPM5 (`low`) | Qwen4-35B (`low`) | Nanbeige `medium` (28/28) | Nanbeige `off` (28/28) |
| --- | --- | --- | --- | --- | --- |
| Completed | 28/28 | 28/28 | 28/28 | **28/28** | 28/28 |
| Requests / Repairs | 103 / 34 | 105 / 42 | **92 / 23** | 129 / 59 | 115 / 45 |
| Truncated / Tag leaks | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| Raw / Accepted notes | 734 / 733 | 653 / 640 | 794 / 792 | 747 / 747 | 710 / 710 |
| Raw / Accepted actions | 306 / 236 | 419 / 260 | 253 / 210 | 412 / 262 | 364 / 218 |
| Validator rejections | 71 | 185 | **50** | 185 | 148 |
| Action recall (all 147 refs) | 51.0% (75/147) | 44.2% (65/147) | **72.8% (107/147)** | 49.7% (73/147) | 44.9% (66/147) |
| Action recall (2-word match) | 48.3% (71/147) | 40.8% (60/147) | **70.7% (104/147)** | 45.6% (67/147) | 42.2% (62/147) |
| `frontier_claude_gpt` (36 refs) | 52.8% (19/36) | 58.3% (21/36) | **83.3% (30/36)** | 52.8% (19/36) | 47.2% (17/36) |
| `mixed_flash_or_unknown` (111 refs) | 50.5% (56/111) | 39.6% (44/111) | **69.4% (77/111)** | 48.6% (54/111) | 44.1% (49/111) |
| `user` ref actions (18 refs) | 83.3% (15/18) | 94.4% (17/18) | 94.4% (17/18) | **100.0% (18/18)** | 72.2% (13/18) |
| EN ref actions (119 refs) | 52.9% (63/119) | 47.9% (57/119) | **73.1% (87/119)** | 52.1% (62/119) | 44.5% (53/119) |
| SR and mixed refs (28 refs) | 42.9% (12/28) | 28.6% (8/28) | **71.4% (20/28)** | 39.3% (11/28) | 46.4% (13/28) |
| Candidate action precision | 34.3% | 29.2% | **55.2%** | 33.6% | 31.7% |
| Resolved owners | 55.5% | 52.7% | **75.2%** | 58.4% | 48.6% |
| Zero-action actionable mtgs | **0** | 1 | 2 | **0** | **0** |
| Final decisions (Mtgs / Seg Ov) | **92 (19/19, 20.7%)** | 20 (12/19, 1.7%) | 15 (11/19, 1.7%) | 23 (13/19, 1.7%) | 9 (4/19, 1.7%) |
| Median seconds per meeting (L4) | n/a (T4 baseline) | n/a (T4) | n/a (5000 Ada) | **487.1s** (8.1m) | 119.0s (2.0m) |
| Exact McNemar vs Qwen3.5 v4 (`off`) | baseline | -10 (`p=0.237`) | **+32 (`p<0.0001`)** | -2 (`p=0.8974`) | -9 (`p=0.2221`) |

Paired exact McNemar details on full `Private28` (147 refs):
- `Qwen3.5-4B v4 (off)` vs `Nanbeige4.3-3B (medium)`: `+29` gained, `-31` lost, net `-2` (`p = 0.8974`).
- `MiniCPM5 (low)` vs `Nanbeige4.3-3B (medium)`: `+30` gained, `-22` lost, net `+8` (`p = 0.3317`).
- `Qwen4-35B (low)` vs `Nanbeige4.3-3B (medium)`: `+12` gained, `-46` lost, net `-34` (`p < 0.0001`).
- `Nanbeige4.3-3B (off)` vs `Nanbeige4.3-3B (medium)`: `+31` gained, `-24` lost, net `+7` (`p = 0.4188`).

Rejection telemetry on `Private28 (medium)` (`185` total rejections across `129` requests and `59` repairs): `76` `unsupported_commitment`, `35` `ownership_quote_not_found`, `28` `invalid_note`, `23` `ambiguous_ownership_evidence`, and `23` `distant_action_context`. Across the 70 reasoning calls, median completion length was `5,144` tokens (max `6,171`), confirming the model regularly exhausted the `4,096`-token thinking budget before writing JSON.

### 5. Partial `low` / `medium` / `high` Notes Slices (Matched-Meeting Comparisons)

Because the run was wrapped up before finishing all remaining `low` and `Blind21 (medium)` meetings (and `high` notes were dropped after timeout failures), partial runs are reported strictly on their matched completed meetings against `Qwen3.5-4B-v4`:

| Partial slice | Meetings completed | Nanbeige recall | Qwen3.5-4B v4 (same mtgs) | Matched McNemar | Nanbeige median time (L4) | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| `Private28 (low)` | 6/28 (`25` refs) | 20.0% (`5/25`) | **56.0% (`14/25`)** | `-9` (`p = 0.0117`) | 106.0s | `10/20` schema calls emitted `actions: []`; `2/6` empty |
| `Blind21 (medium)` | 7/21 (`29` refs) | **65.5% (`19/29`)** | 34.5% (`10/29`) | `+9` (`p = 0.0490`) | **560.6s** (9.3m) | `1/4` decision mtgs (`4` dec, `0%` ov), `38` rej |
| `Private28 (high)` | 1/28 (`real_26_en`) | 2 refs hit | n/a | n/a | 987.5s (`16.5m`) | Remaining meetings hit 70s `/tokenize` timeouts |
| `Blind21 (off)` (full ref) | 21/21 (`85` refs) | 42.4% (`36/85`) | 45.9% (`39/85`) | `-3` (`p = 0.7111`) | 121.2s | `10/11` `user` refs, `5/12` dec mtgs, `180` rej |

The contrast between `Private28 (low)` (`20.0%` vs `56.0%`, `p = 0.0117`) and `Private28 (medium)` (`49.7%` vs `51.0%`, `p = 0.8974`) plus `Blind21 (medium)` (`65.5%` vs `34.5%` on the 7-meeting slice) explains `Nanbeige4.3-3B`'s core trade-off for LokalBot: at `low` (`512`) its chain of thought gets cut short and action extraction collapses, while at `medium` (`4,096`) it reaches competitive zero-shot English action recall only by burning 8 to 9 minutes per meeting on an L4 GPU.

## Artifacts

- Unified 4-model comparison bundle: `Benchmarks/think/Nanbeige4.3-3B/2026-12-09/results/comparison.json`
- Eval specification: `Benchmarks/think/Nanbeige4.3-3B/2026-12-09/eval_spec.json`
- Interactive visual summary: `Benchmarks/think/Nanbeige4.3-3B/2026-12-09/chart.html`
- L4 runtime and `llama-bench` logs: `Benchmarks/think/Nanbeige4.3-3B/2026-12-09/results/nanbeige4.3-3b-q6k/`
- Private replay outputs (gitignored): `Local/nanbeige43-3b-b12977-eval-2026-12-09/` and `Local/nanbeige43-3b-b12977-eval-2026-12-09-l4-partial/`
