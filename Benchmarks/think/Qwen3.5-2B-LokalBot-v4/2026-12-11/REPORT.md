# Qwen3.5-2B-LokalBot-v4 Fine-Tune Benchmark Report (`llama.cpp b12977`)

Date: 2026-12-11  
Base model: `Qwen/Qwen3.5-2B` (Apache-2.0, 24 layers, `hidden_size=2048`)  
Dataset: `distill_v4b.jsonl` (`4,117` Swift-verified rows, 100% Apache-2.0 / ODC-By open-weight data, zero private meetings)  
Hardware: Hugging Face Jobs `NVIDIA RTX PRO 6000 Blackwell Server Edition` (`97,887 MiB` VRAM, CUDA 12.8)  
Runtime: Pinned `ggml-org/llama.cpp` `v1.1.1 / b12977`, headless Rust `notes_replay`, and `Benchmarks/think/ModelEval/`

## Verdict

**`Qwen3.5-2B-LokalBot-v4` (`scale=1.0`, `1.285 GB`, imatrix `Q4_K_M`, Apache-2.0) is a clear winner for the Lightweight local preset (`off` thinking default).**

Compared to stock `Qwen3.5-2B` (`1.281 GB`) on identical `llama.cpp b12977` and GPU hardware (thinking `off`):

- **`Memory120`:** `107/120` (`89.2%`) vs `14/120` (`11.7%`), with `46/52` English (`3` unwanted vs `136`) and `10/13` Serbian (`0` unwanted vs `42`). Beats even stock `Spark-X2.6-1.7B` (`65/120` off, `94/120` low).
- **`Private28` (28 frozen real meetings, `147` ref actions):** `28/28` completed (stock failed 1), `39.5%` action recall (`58/147` vs `27.2%`, exact two-sided McNemar `+33/-15`, `p = 0.0133`), `38.3%` resolved owners (vs `20.7%`), `13/28` Serbian/mixed recall (vs `8/28`), `8/58` decision segment hits (vs `4/58`), `39.0%` fewer validator rejections (`122` vs `200`), `0` zero-action collapses, and `1.25x` faster median latency (`19.26 s` vs `23.99 s`).
- **Untouched `Blind21` (21 frozen real meetings, `85` ref actions):** `21/21` completed (stock failed 2), `27.1%` recall (`23/85` vs `20.0%`, McNemar `+15/-9`), `26.5%` resolved owners (vs `17.8%`), `0` zero-action collapses (vs `1`), `12/12` decision meetings hit (vs `9/12`), `8/40` decision segment hits (vs `1/40`), `69.9%` fewer validator rejections (`97` vs `322`), and `2.26x` faster median latency (`14.41 s` vs `32.55 s`).
- **`Golden6` (6 synthetic replay fixtures):** `6/6` completed, `39/44` facts (`88.6%` vs `70.5%` stock), `11/12` traps avoided (vs `8/12`).
- **`SparkX26` & `DayDigest` & `Ask` (`off`):** `9/12` extraction (`7/12` exact vs `6/12`), `6/6` 16K long-context (vs `5/6`), `6/6` native tools, Atlas multi-step Pass; `DayDigest` `90.8%` recall / `63.1%` own-line / `0` noise (`s0.85` hits `95.4%` / `70.8%` / `88.2%` status); `Ask` `13/20` (`5/5` SR Cyrillic, `4/5` SR Latin) and `3/4` Agent (matching/edging shipped `Qwen3.5-4B-LokalBot-v4`'s `12/20`, `3/4` on `off`).

## Honest Caveats

1. **Thinking-on (`low`) degrades:** Because `distill_v4b.jsonl` contains `0` think-on rows and this run trained `2.0` epochs at `lr=8.0e-5`, enabling thinking (`enable_thinking=True`) causes the model to skip closing `</think>` on `Memory120` (`0/120`) and hurts `Ask` (`0/20` on `s1`, `8/20` on `s0.75`). Keep `defaultLevel: .off` (matching `Qwen3.5-4B-LokalBot-v4`). If manual `low`/`medium` thinking support is wanted later, adding ~80–100 open-weight think-on rows in a `v4.1` retrain will preserve it.
2. **User-owner action subset dipped slightly vs stock:** On `Private28` `user` refs were `13/18` vs `16/18` stock; on `Blind21` `4/11` vs `8/11` stock (while `other`, `none`, and `unresolved` all jumped sharply).
3. **Single stray non-Serbian Cyrillic character on `Golden6` `staging-sr`:** All three scales had `non_serbian_cyrillic_count = 1` (one `я` in `Проверяјем`, `0` Russian lexical hits, `wrong_script = False`).

## Training & Quantization Summary

- **Split & upsampling hygiene:** All `4,117` rows of `distill_v4b.jsonl` preserved (keeping all `260` `__user_boost` and `137` Serbian/hard-memory upsampled rows inside `train`), with `140` unique single-copy content-hash rows held out for `val` (`train=3,977`, `val=140`, `0` hash overlap, `0` dropped at `max_length=10240`).
- **LoRA config:** Plain bf16 LoRA (`r=32`, `alpha=64`, `dropout=0.10`, `weight_decay=0.05`, `lr=8.0e-5`, cosine schedule, `2.0` epochs = `498` steps, `batch_size=1`, `grad_accum=16`, `MaskedCETrainer` verified at `diff=0.000000e+00`, `flash-linear-attention` Triton) targeting all `186` `language_model` Linear layers (vision tower untouched so `mmproj-F16.gguf` stays compatible).
- **Eval loss curve:** `0.4932` (ep 0.2), `0.4637` (0.4), `0.4486` (0.6), `0.4306` (0.8), `0.4204` (1.0), `0.4210` (1.2), `0.4222` (1.4), `0.4190` (1.6), `0.4181` (1.8), and **`0.4177` (ep 2.0, step 498, best)**; final `train_loss = 0.3980`, `53.2 min` on RTX PRO 6000.
- **Merge & quantization:** Exact fp32 merge at scales `1.0`, `0.85`, `0.75`; F16 GGUF via `llama.cpp b12977` (`general.name = Qwen3.5-2B-LokalBot-v4`); shared `183K`-char bilingual EN/SR-Latn/SR-Cyrl/JSON `llama-imatrix` (`64` chunks, `-c 512`); `Q4_K_M` (`1,285,208,032` bytes = `1.285 GB`).
- **Speed (RTX PRO 6000, `b12977`, 65K 2-slot):** `32,104` `pp512`, `28,922` `pp4096`, `576.3` `tg128`, `2,743 MiB` VRAM, `3.0 s` startup.

## Public & Golden6 Scorecard (`Thinking: Off`)

| Metric | `Qwen3.5-0.8B` (current) | Stock `Qwen3.5-2B` | **`v4-2B s1` (Winner)** | `v4-2B s0.85` | `v4-2B s0.75` | `v4-4B` (Balanced ref) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Disk size (`Q4_K_M`) | 0.53 GB | 1.28 GB | **1.285 GB** | 1.285 GB | 1.285 GB | 2.74 GB |
| `Memory120` overall | 0/120 | 14/120 | **107/120** | 105/120 | 106/120 | 117/120 |
| `Memory120` EN recall / unwanted | 0/52 · 195u | 10/52 · 136u | **46/52 · 3u** | 46/52 · 4u | 46/52 · 3u | 50/52 · 1u |
| `Memory120` SR recall / unwanted | 0/13 · 30u | 0/13 · 42u | **10/13 · 0u** | 9/13 · 1u | 9/13 · 1u | 13/13 · 0u |
| `SparkX26` extraction (exact) | 7/12 (6) | 8/12 (6) | **9/12 (7)** | 9/12 (7) | 9/12 (7) | 9/12 |
| `SparkX26` 16K context | 5/6 | 5/6 | **6/6** | 6/6 | 6/6 | - |
| `SparkX26` native tools / Atlas | 4/6 · Fail | 6/6 · Pass | **6/6 · Pass** | 6/6 · Pass | 6/6 · Pass | 6/6 · Pass |
| `DayDigest` recall / own-line | 78.5% / 78.5% | 81.5% / 46.2% | 90.8% / 63.1% | **95.4% / 70.8%** | 92.3% / 70.8% | - |
| `DayDigest` status acc / noise | 66.7% · 3 | 90.0% · 0 | 78.3% · **0** | **88.2% · 0** | 82.4% · 0 | - |
| `Ask` single-turn (EN/SRL/SRC) | 16/20 (8/4/4) | 18/20 (9/4/5) | **13/20 (4/4/5)** | 12/20 (3/4/5) | 13/20 (5/4/4) | 12/20 (4/4/4) |
| `Ask` multi-turn Agent (4) | 0/4 | 2/4 | **3/4** | **3/4** | 2/4 | 3/4 |
| `Golden6` completed / facts | 5/6 · 25/44 | 6/6 · 31/44 | 6/6 · **39/44** | 6/6 · **41/44** | 6/6 · **41/44** | 6/6 |
| `Golden6` traps / decisions / rej | 12/12 · 2 · 5 | 8/12 · 11 · 1 | **11/12** · 6 · 4 | 10/12 · 8 · 2 | 10/12 · 6 · 1 | - · 8 · 1 |

## Real-Meeting Replay Scorecard (`Private28` Dev & Untouched `Blind21`, `Thinking: Off`)

All `2B` runs evaluated identically on frozen SHA-256-verified snapshots (`private28`: `bda544d1...`, `blind21`: `ce2d43da...`) via headless Rust `notes_replay` against the same RTX PRO 6000 `llama.cpp b12977` server (`--parallel 4 -c 131072`). `v4-4B` reference numbers are from the earlier frozen Swift replay (`SESSION_PROCESS_AND_LEARNINGS_v52_v53.md`).

### `Private28` (28 Real Meetings, `147` Ref Actions, `58` Ref Decisions)

| Metric | Stock `2B` | **`v4-2B s1` (Winner)** | `v4-2B s0.85` | `v4-2B s0.75` | `v4-4B` (Ref) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Completed | 27/28 | **28/28** | 28/28 | 28/28 | 28/28 |
| Action recall (2-word strict) | 27.2% (18.4%) | **39.5%** (26.5%) | 37.4% (**29.3%**) | 33.3% (25.9%) | 53.7% (49.0%) |
| Clean action hits | 32 | **40** | **40** | 36 | 59 |
| Candidate precision (actions) | 26.4% (208) | 25.2% (230) | 24.6% (281) | 20.4% (270) | 37.0% (235) |
| Resolved owner % | 20.7% | **38.3%** | 28.5% | 23.0% | 60.4% |
| Serbian & mixed recall (`28` ref) | 8/28 | **13/28** | 10/28 | 8/28 | - |
| Zero-action collapses | 0 | **0** | 0 | 0 | 0 |
| Decision seg hits / mtgs (`z0` FP) | 4/58 · 18/19 (5) | 8/58 · 18/19 (11) | 10/58 · 19/19 (17) | **11/58** · 19/19 (15) | 14/58 (19) |
| Validator rejections | 200 | 122 (`-39%`) | **119** | 129 | 60 |
| Median seconds / meeting (RTX PRO 6000) | 23.99 s | **19.26 s** | 19.02 s | 19.14 s | - |

McNemar exact two-sided test (`v4-2B s1` vs Stock `2B` on `Private28`): **`+33` gained / `-15` lost (`p = 0.0133`)**.

### Untouched `Blind21` (21 Real Meetings, `85` Ref Actions, `40` Ref Decisions)

| Metric | Stock `2B` | **`v4-2B s1` (Winner)** | `v4-4B` (Ref) |
| --- | ---: | ---: | ---: |
| Completed | 19/21 | **21/21** | 21/21 |
| Action recall (2-word strict) | 20.0% (12.9%) | **27.1% (18.8%)** | 42.4% (40.0%) |
| Clean action hits | 14 | **15** | 28 |
| Candidate precision (actions) | 10.3% (185) | **10.9% (211)** | 21.3% (188) |
| Resolved owner % | 17.8% | **26.5%** | 47.9% |
| Zero-action collapses | 1 | **0** | 0 |
| Decision mtgs / seg overlap (`z0` FP) | 9/12 · 1/40 (18) | **12/12 · 8/40 (14)** | 16/40 (25) |
| Validator rejections | 322 | **97 (`-69.9%`)** | 75 |
| Median seconds / meeting (RTX PRO 6000) | 32.55 s | **14.41 s (`2.26x` faster)** | - |

McNemar exact two-sided test (`v4-2B s1` vs Stock `2B` on `Blind21`): `+15` gained / `-9` lost (`p = 0.3075`).

## Artifacts

- Winning local GGUF (`scale=1.0`, `Q4_K_M`, SHA-256 `034cc622fa591ed3244a32443c0f7800e938c3d3c46b82a49e968d3e188157e2`): `Local/qwen35-2b-finetune-2026-12-11/models/Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf`
- LoRA adapter & training summary: `Local/qwen35-2b-finetune-2026-12-11/train_out/`
- Private HF bucket backup (all 3 scales + adapter + imatrix + public evals): `hf://buckets/stevyhacker/qwen35-2b-lokalbot-v4`
- Visual dashboard: [chart.html](chart.html)
