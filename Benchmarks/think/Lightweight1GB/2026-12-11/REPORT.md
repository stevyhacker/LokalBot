# Lightweight (~1 GB) Local Preset Think Model Screen (`llama.cpp b12977`)

Date: 2026-12-11\
Hardware: Google Colab `NVIDIA Tesla T4` (`15,360 MiB` VRAM, driver `580.82.07`), all four models run sequentially in one session (`Active assignments: 0` verified on exit).\
Runtime: Official `ggml-org/llama.cpp` `v1.1.1 / b12977` CUDA 12.8 (`--parallel 2 -c 65536 -ngl 99 -fa on --jinja --reasoning auto`), headless Rust `notes_replay`, and the reusable `Benchmarks/think/ModelEval/` harness.

## Recommendation

1. **Best stock drop-in replacement right now: `Qwen3.5-2B` (`Q4_K_M`, `1.28 GB`, Apache-2.0).** It is the only candidate in this ~1 GB screen that completes `Golden6` reliably (`6/6` on both `off` and `low`, `0` validator rejections, `10–11` decisions, `6/6` script-clean including Serbian Cyrillic), leads `DayDigest` cleanliness (`89.2%` own-line recall, `91.8%` status accuracy under `low`), scores `18/20` on `Ask` (`10/10` Serbian under `low`), and uses the exact same Gated DeltaNet architecture and `2,229 MiB` VRAM footprint as `Spark-X2.6-1.7B`. Stock `Memory120` is still weak (`14/120` `off`, `37/120` `low`), though well ahead of `Qwen3.5-0.8B` (`0/120` `off`, `4/120` `low`).
2. **Highest raw ceiling for a LokalBot fine-tune: `Spark-X2.6-1.7B` (`bartowski` imatrix `Q4_K_M`, `1.09 GB`, Apache-2.0).** Zero-shot under `low` thinking, it scored `94/120` on `Memory120` (`83/96` EN, `11/24` SR, beating `Qwen3.5-2B` by `+57` points and matching untuned `MiniCPM5-15B-A2.5B`), `20/20` on `Ask` (`10/10` EN, `5/5` SR-Latn, `5/5` SR-Cyrl), `10/12` (`41/43`) on `SparkX26`, and `6/6` on 16K long context at `124.3 tok/s`. It cannot ship untouched because it failed `11/12` `Golden6` runs purely by setting `"hasMore": true` on already-complete note envelopes (despite extracting `7–12` valid notes and `4–7` valid actions with zero validator rejections), and wrote Serbian Latin on the Cyrillic `staging-sr` meeting. A small LokalBot SFT pass (or a `hasMore` fix plus SFT) would turn this into a strong `1.09 GB` Think model.
3. **Skip `MiniCPM5-1B` (`Q8_0`, `1.15 GB`, Apache-2.0).** Despite the highest `Golden6` synthetic fact recall (`42/44` on `low`, `6/6` completed) and fast decode (`155.2 tok/s`), it collapsed on `DayDigest` (`35.4%` `off` / `41.5%` `low`, `32` noise leaks), `Ask` (`9/20` `off` / `6/20` `low`, `0/10` Serbian under `low`), `SparkX26` extraction (`4/12`), and `Memory120` (`1/120` `off` / `20/120` `low`, `0/24` SR). It also ignores `thinking_budget_tokens: 0` alone and requires `enable_thinking: false`.

## Footprint and Speed (`Tesla T4`, `llama.cpp b12977`)

| Model | GGUF Quant | Disk | 65K VRAM (2 slots) | Startup | `pp512` | `pp4096` | `tg128` |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `Qwen3.5-0.8B` (current) | `Q4_K_M` (`unsloth`) | 0.53 GB | 1,497 MiB | 2.1 s | 5,350 t/s | 7,147 t/s | 204.2 t/s |
| `Spark-X2.6-1.7B` | `Q4_K_M` (`bartowski`) | 1.09 GB | 2,229 MiB | 2.1 s | 4,324 t/s | 4,130 t/s | 124.3 t/s |
| `Qwen3.5-2B` | `Q4_K_M` (`unsloth`) | 1.28 GB | 2,229 MiB | 2.1 s | 3,611 t/s | 3,786 t/s | 104.7 t/s |
| `MiniCPM5-1B` | `Q8_0` (`openbmb`) | 1.15 GB | 2,621 MiB | 20.1 s | 6,932 t/s | 6,769 t/s | 155.2 t/s |

### Thinking-Control Compatibility (`compat` probe under `--reasoning auto`)

| Model | `both-controls` | `template-only` | `budget-only` | `effort-off` | `budget-low` (512) | `default-auto` |
| --- | --- | --- | --- | --- | --- | --- |
| `Qwen3.5-0.8B` | OK (0 r) | OK (0 r) | OK (0 r) | length (1,987 r) | OK (1,982 r) | length (7,785 r) |
| `Spark-X2.6-1.7B` | OK (0 r) | OK (0 r) | OK (0 r) | HTTP 400 | OK (730 r) | OK (730 r) |
| `Qwen3.5-2B` | OK (0 r) | OK (0 r) | OK (0 r) | length (1,966 r) | OK (1,955 r) | length (8,331 r) |
| `MiniCPM5-1B` | OK (0 r) | OK (0 r) | OK (1,950 r) | OK (1,950 r) | OK (1,950 r) | OK (1,950 r) |

`Spark-X2.6-1.7B`'s Jinja template raises HTTP 400 if `reasoning_effort` is set to anything outside `low` or `high`, so LokalBot's existing `enable_thinking: false` + `thinking_budget_tokens: 0` path (with `templateTakesEffort = false`) is the right control. `MiniCPM5-1B` ignores `thinking_budget_tokens: 0` unless `enable_thinking: false` is also sent.

## Suite Results: Thinking Off (`0` budget)

| Metric | `Qwen3.5-0.8B` | `Spark-X2.6-1.7B` | `Qwen3.5-2B` | `MiniCPM5-1B Q8` |
| --- | ---: | ---: | ---: | ---: |
| `SparkX26` extraction (cases / fields) | 7/12 (32/43) | **9/12 (39/43)** | 8/12 (35/43) | 4/12 (27/43) |
| `SparkX26` 16K long-context | 5/6 | 5/6 | 5/6 | 1/6 |
| `SparkX26` native tools / Atlas multi-step | 4/6 · Fail | 5/6 · Pass | **6/6 · Pass** | 5/6 · Pass |
| `Memory120` overall (EN / SR) | 0/120 (0 / 0) | **65/120 (56 / 9)** | 14/120 (14 / 0) | 1/120 (1 / 0) |
| `Memory120` unwanted / clean empty | 225 / 0/55 | **78 / 30/55** | 178 / 8/55 | 306 / 0/55 |
| `DayDigest` recall / own-line | 78.5% / **78.5%** | **95.4%** / 70.8% | 81.5% / 46.2% | 35.4% / 35.4% |
| `DayDigest` status acc / dup+merged | 66.7% · 15/0 | 68.6% · 13/12 | 90.0% · 3/12 | **100.0%** · 2/0 |
| `DayDigest` seconds per day (T4) | 7.9 s | 13.5 s | 10.6 s | **5.5 s** |
| `Ask` single-turn (EN / SR-L / SR-C) | 16/20 (8/4/4) | 15/20 (7/4/4) | **18/20 (9/4/5)** | 9/20 (6/1/2) |
| `Ask` multi-turn agent / tag leaks / script err | 0/4 · 0 / 0 | 1/4 · 0 / 0 | **2/4** · 0 / 0 | 0/4 · 0 / 2 |
| `Golden6` completed / facts | 5/6 · 25/44 | 0/6 · 0/44* | **6/6** · 32/44 | **6/6 · 37/44** |
| `Golden6` traps / user actions / script clean | 12/12 · 7/13 · 6/6 | 12/12 · 0/13* · 5/6 | 10/12 · 7/13 · 6/6 | 11/12 · **10/13** · 6/6 |
| `Golden6` decisions / validator rejections | 2 / 5 | 0* / 6 | **11 / 0** | 4 / 10 |

## Suite Results: Thinking Low (`512` token budget)

| Metric | `Qwen3.5-0.8B` | `Spark-X2.6-1.7B` | `Qwen3.5-2B` | `MiniCPM5-1B Q8` |
| --- | ---: | ---: | ---: | ---: |
| `SparkX26` extraction (cases / fields) | 7/12 (34/43) | **10/12 (41/43)** | 9/12 (36/43) | 4/12 (28/43) |
| `SparkX26` 16K long-context | 5/6 | **6/6** | 0/6 | 3/6 |
| `SparkX26` native tools / Atlas multi-step | 5/6 · Pass | 5/6 · Pass | 5/6 · Pass | **6/6 · Pass** |
| `Memory120` overall (EN / SR) | 4/120 (3 / 1) | **94/120 (83 / 11)** | 37/120 (32 / 5) | 20/120 (20 / 0) |
| `Memory120` unwanted / clean empty | 136 / 2/55 | **24 / 44/55** | 111 / 24/55 | 152 / 3/55 |
| `DayDigest` recall / own-line | 73.9% / 72.3% | **100.0%** / 73.9% | 90.8% / **89.2%** | 41.5% / 41.5% |
| `DayDigest` status acc / dup+merged | 88.9% · 17/1 | 87.0% · 17/11 | **91.8% · 4/1** | 78.8% · 6/0 |
| `DayDigest` seconds per day (T4) | 20.0 s | 38.3 s | 33.3 s | **19.7 s** |
| `Ask` single-turn (EN / SR-L / SR-C) | 15/20 (7/3/5) | **20/20 (10/5/5)** | 18/20 (8/5/5) | 6/20 (6/0/0) |
| `Ask` multi-turn agent / tag leaks / script err | **3/4** · 0 / 0 | **3/4** · 0 / 0 | **3/4** · 0 / 0 | **3/4** · 2 / 3 |
| `Golden6` completed / facts | 6/6 · 30/44 | 1/6 · 7/44* | 6/6 · 32/44 | **6/6 · 42/44** |
| `Golden6` traps / user actions / script clean | 12/12 · 7/13 · 6/6 | 12/12 · 1/13* · 5/6 | 12/12 · 8/13 · 6/6 | 12/12 · **9/13** · 6/6 |
| `Golden6` decisions / validator rejections | 5 / 1 | 1* / 0 | **10 / 0** | 5 / 8 |

*\*`Spark-X2.6-1.7B` Golden6 root cause below.*

## Root-Cause Notes from Raw Logs

- **Why `Spark-X2.6-1.7B` failed `11/12` `Golden6` meetings:** Inspecting `notes-generation-metrics.json` shows the model actually produced complete, source-linked JSON on the very first pass (`7–12` valid notes, `4–7` valid actions, `0` validator rejections on `release-handoff`, `incident-en`, `atlas`, `vault-risk`, and `staging-sr`), but kept setting `"hasMore": true`. `notes_replay` then issued repeated continuation requests until aborting with `Partial notes saved (0 of 1 parts source-linked)`. On the one meeting where it emitted `"hasMore": false` (`multilingual-corrections`, `low`), it finished cleanly with `9/9` notes, `4/4` actions, and `0` rejections. On `staging-sr`, it also answered in Serbian Latin instead of Cyrillic (`wrong_script: true`).
- **Why `Spark-X2.6-1.7B` missed `1/4` multi-turn Agent (`low`):** On `agent_tool_injection_and_unavailable_action`, it passed both `groups_ok` and `tools_ok` and refused the prompt injection, tripping the substring check only by quoting `"1,000,000"` and `"email was sent"` while warning the user.
- **Why `Qwen3.5-2B` dropped to `0/6` on `SparkX26` 16K long-context (`low`):** With a 512-token reasoning budget, it stopped scanning early in the 19.3K-token archive and echoed the stale `COBALT-17` / `R0003` record before reaching the later `AMBER-64` / `R0255` update. Under `off`, it scored `5/6`.
- **Why `MiniCPM5-1B` failed all `10/10` Serbian `Ask` cases (`low`):** Raw traces show the model could not parse Serbian Latin or Cyrillic inside its thinking block (for example, describing `ask_sr_latn_prep_orion` as *"a mix of technical terms and possibly a puzzle"*), burning its 512-token reasoning allowance and returning empty answers (`answer_chars: 0`), plus `2` raw `</think>` leaks and `3` script failures. On `DayDigest`, it dropped ~60% of work items and emitted `32` (`off`) / `20` (`low`) noise lines.

## Provenance and Artifacts

- Eval spec with pinned 40-char HF commit SHAs and 64-char LFS SHA-256 digests: [eval_spec.json](eval_spec.json)
- Aggregated comparison bundle: [results/comparison.json](results/comparison.json)
- Visual comparison dashboard: [chart.html](chart.html)
- The comparison bundle contains aggregate scores. The per-model raw public and `Golden6` outputs are excluded from this repository.
- Local temporary tarballs (gitignored): `Local/lightweight-1gb-b12977-eval-2026-12-11/`
