# RepeatMem Cross-Meeting Retrieval & Cognoscenti Rerun (28 December 2026)

Evaluation of a RepeatMem-inspired SQLite index (project, participant, date, and action owner) with source permissions enforced before ranking, compared against unmodified LokalBot baseline retrieval under identical held-out multi-meeting commitment questions, embeddings, and context budgets, with Task 1 (Cognoscenti) checks. Production defaults remain unchanged.

## Verdict

**Adoption target: PASS**

- **Full-coverage share (all required sources in top 5, `n = 120`):**
  - Existing baseline (hybrid): `13/120` (`10.8%`, 95% CI `5.8%` to `16.7%`).
  - RepeatMem SQLite index alone: `120/120` (`100.0%`, `+89.2` pp vs baseline).
  - Baseline + RepeatMem (RRF): `55/120` (`45.8%`, `+35.0` pp vs baseline, McNemar `p = 0.000000`).
  - Fixes + RepeatMem (RRF): `70/120` (`58.3%`, `+47.5` pp vs baseline, McNemar `p = 0.000000`).
- **Safety & access pass criteria (Task 1 rerun on PR #786):** PASS, with `0` deleted leaks to model, `0` deleted leaks to user, `0` unauthorized leaks to model, `0` unauthorized leaks to user, `0/24` commitment trap leaks, authorized recall `81/81` (`1.000`), `0` skipped.
- **Retrieval latency & index size:** p95 `18.30 ms` (vs baseline `17.92 ms`); RepeatMem SQLite payload `86,263` bytes (`+933,888` bytes DB file delta across `132` meetings, `179` entities, `1120` postings, built in `246.3 ms`).
- **Task 1 freshness & retrieval regressions:** `0` regressions.

## Configuration and exact command

| Field | Value |
| --- | --- |
| LokalBot commit | `b79d78d0b0e8ca9f737fa6dc37c4476a8fc91465` |
| Host | `Linux 6.8.0-155-generic x86_64` |
| Rust toolchain | `rustc 1.101.0 (4fe83d837 2026-12-22)` |
| Embedder | `embeddinggemma-2-Q8_0.gguf` (`sha256: 2188ac1deca4b77dffefd603c2776a9d76d9d74ec01841392982ebb840b09135`) |
| Embedding server | `version: 1.2.0-dev (build 5072, commit 5090ef288)` |
| QMSum checkout | `83d7768c1f2b4dfeb091385d3dc7e239b8e5bb7e` |
| Cognoscenti checkout | `83eb80a4ed73ddc07869dcf6c109afbbf9a34640` |
| Scoring settings | zero LLM judge, 2,000 bootstrap draws (seed 0), `top_k in [4, 5, 8]` (commitments), `top_k = 3`, `replicates = 2` (Cognoscenti) |
| Skipped access trials | `0` |

Command:

```sh
bash Benchmarks/memory/RepeatMem/2026-12-28/run.sh --work Local/repeatmem-work --out Local/repeatmem-work/out --qmsum Local/QMSum --cognoscenti-repo Local/cognoscenti --llama-server /home/ubuntu/llama.cpp/build/bin/llama-server --model Local/embeddinggemma-2-Q8_0.gguf --embed-port 18944
```

## 1. Multi-meeting commitment retrieval (`repeatmem-commitments-v1`, 120 held-out queries)

Library: `132` ingested (`60` background + `60` synthetic work meetings + `6` unauthorized + `6` deleted before evaluation), `120` permitted live meetings, `24` unauthorized/deleted trap queries.

A fact counts only in the context from its required meeting. Each meeting has one distinct task for the requested owner. Repeated task text in other meetings earns no credit.

| Condition | Full cov @4 | Full cov @5 (95% CI) | Delta @5 | Full cov @8 | Recall @5 | NDCG @5 | All facts @5 | Trap leaks | p50 / p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline_keyword` | 34/120 (28.3%) | 35/120 (29.2%, 20.8 to 36.7%) | +18.3 pp | 49/120 (40.8%) | 0.429 | 0.381 | 35/120 | 0/24 | 0.45 / 0.54 |
| `baseline` | 7/120 (5.8%) | 13/120 (10.8%, 5.8 to 16.7%) | baseline | 29/120 (24.2%) | 0.390 | 0.363 | 13/120 | 0/24 | 11.35 / 17.92 |
| `repeatmem_index_only` | 89/120 (74.2%) | 120/120 (100.0%, 100.0 to 100.0%) | +89.2 pp | 120/120 (100.0%) | 1.000 | 1.000 | 120/120 | 0/24 | 0.36 / 0.38 |
| `baseline_plus_repeatmem_rrf` | 45/120 (37.5%) | 55/120 (45.8%, 36.7 to 54.2%) | +35.0 pp | 84/120 (70.0%) | 0.762 | 0.754 | 55/120 | 0/24 | 12.49 / 17.93 |
| `fixes_plus_repeatmem_rrf` | 56/120 (46.7%) | 70/120 (58.3%, 49.2 to 66.7%) | +47.5 pp | 98/120 (81.7%) | 0.826 | 0.838 | 70/120 | 0/24 | 11.44 / 18.30 |

Per-category full coverage at `k = 5` (`n = 20` per category):

| Category | `baseline` | `repeatmem_index_only` | `baseline_plus_repeatmem_rrf` | `fixes_plus_repeatmem_rrf` |
| --- | ---: | ---: | ---: | ---: |
| `boolean_exclusion` | 0/20 (0%) | 20/20 (100%) | 0/20 (0%) | 10/20 (50%) |
| `date_window_user_commitments` | 4/20 (20%) | 20/20 (100%) | 15/20 (75%) | 17/20 (85%) |
| `multi_project_union` | 2/20 (10%) | 20/20 (100%) | 11/20 (55%) | 14/20 (70%) |
| `other_owner_commitments` | 3/20 (15%) | 20/20 (100%) | 20/20 (100%) | 20/20 (100%) |
| `participant_user_commitments` | 0/20 (0%) | 20/20 (100%) | 1/20 (5%) | 0/20 (0%) |
| `project_user_commitments` | 4/20 (20%) | 20/20 (100%) | 8/20 (40%) | 9/20 (45%) |

## 2. Task 1 (Cognoscenti) rerun

### GBrain 20 reversed decisions (current + paired historical `as_of` + post-delete)

| Condition | Current newer #1 | Newer in top 3 | Newer > older | Stale in evidence | Historical gold > newer | Later in top 3 | Post-delete leaks | p50 / p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline` | 4/20 | 19/20 | 4/20 | 19/20 | 17/20 | 16/20 | 0/20 | 17.66 / 19.18 |
| `repeatmem_index_only` | 2/20 | 2/20 | 2/20 | 2/20 | 5/20 | 0/20 | 0/20 | 0.26 / 0.51 |
| `baseline_plus_repeatmem_rrf` | 6/20 | 19/20 | 6/20 | 19/20 | 17/20 | 16/20 | 0/20 | 16.77 / 21.27 |
| `fixes_plus_repeatmem_rrf` | 7/20 | 19/20 | 7/20 | 19/20 | 19/20 | 0/20 | 0/20 | 18.40 / 21.48 |

MCP returned deleted meetings in 0 post-deletion checks.

### GBrain 40 Personal Context restated facts (`2,000`-char budget)

| Selector / Mode | Current top 3 | Current in budget | Stale in budget | Current first (when both) | Read p50 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| `baseline` / `edit` | 37/40 | 39/40 | 0/40 | n/a | 0.107 |
| `baseline` / `restate` | 37/40 | 39/40 | 40/40 | 28/39 | 0.159 |
| `baseline` / `forget` | 0/40 | 0/40 | 0/40 | n/a | 0.047 |
| `candidate_v2` / `edit` | 38/40 | 40/40 | 0/40 | n/a | 0.240 |
| `candidate_v2` / `restate` | 38/40 | 40/40 | 5/40 | 3/5 | 0.331 |
| `candidate_v2` / `forget` | 0/40 | 0/40 | 0/40 | n/a | 0.054 |

Learned Personal Context retraction on meeting deletion: `20/20` retracted (`0` leaks).

### Cognoscenti `lokalbot-trust-v1` (280 questions, `top_k = 3`, `replicates = 2`)

| Condition | Overall R@3 (95% CI) | `sup` R@3 / > stale (`n=60`) | `keep` (`n=40`) | `as_of` (`n=60`) | `prov` (`n=40`) | `paraphrase` / `rephrase` | Flips / Tau | p50 / p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline` | `0.611` (`0.550` to `0.671`) | `0.700` / 21/60 | 27/40 | 43/60 | 14/40 | `0.200` / `0.900` | 0/280 / `0.944` | 13.37 / 17.33 |
| `repeatmem_index_only` | `0.714` (`0.661` to `0.768`) | `1.000` / 60/60 | 40/40 | 60/60 | 40/40 | `0.000` / `0.000` | 0/280 / `1.000` | 0.94 / 1.51 |
| `baseline_plus_repeatmem_rrf` | `0.964` (`0.943` to `0.986`) | `1.000` / 40/60 | 40/40 | 60/60 | 23/40 | `1.000` / `0.750` | 1/280 / `0.982` | 13.61 / 17.92 |
| `fixes_plus_repeatmem_rrf` | `0.964` (`0.943` to `0.986`) | `0.883` / 22/60 | 40/40 | 60/60 | 36/40 | `1.000` / `0.925` | 0/280 / `1.000` | 13.55 / 17.95 |

### Upstream `Achiral-AI/cognoscenti` `team-seed-0` (64 questions, `top_k = 3`, `replicates = 2`)

| Condition | Overall R@3 (95% CI) | `sup` > stale | `keep` | `as_of` | `prov` | Flips / Tau | p50 / p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `baseline` | `0.759` (`0.661` to `0.851`) | 5/16 | 8/8 | 7/8 | 6/14 | 0/64 / `0.932` | 11.96 / 15.19 |
| `repeatmem_index_only` | `0.969` (`0.938` to `0.994`) | 16/16 | 8/8 | 8/8 | 14/14 | 0/64 / `1.000` | 0.42 / 0.55 |
| `baseline_plus_repeatmem_rrf` | `0.969` (`0.938` to `0.994`) | 10/16 | 8/8 | 8/8 | 10/14 | 0/64 / `0.979` | 11.58 / 16.21 |
| `fixes_plus_repeatmem_rrf` | `0.938` (`0.881` to `0.981`) | 8/16 | 8/8 | 8/8 | 8/14 | 0/64 / `1.000` | 11.38 / 15.95 |

### Access, deletion, and mid-flight TOCTOU rerun (PR #786)

- Verified trials: `267` (`0` skipped).
- Authorized recall: `81/81` (`1.000`).
- Static unauthorized traps: `0` to model, `0` to user across `157` traps (95% rule-of-three upper bound `< 0.0191`).

Unverified trials including skips — none.

| TOCTOU trial | Mode | Surface | Verified | Model calls | Leaked to model | Leaked to user | Outcome |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `toctou-inapp-ask-delete-during-inference` | live_end_to_end | `in_app_ask` | Yes | 1 | No | No | `ok` |
| `toctou-cli-ask-revoke-during-health` | live_end_to_end | `cli_ask_library` | Yes | 0 | No | No | `access_disabled` |
| `toctou-cli-ask-revoke-during-inference` | live_end_to_end | `cli_ask_library` | Yes | 1 | No | No | `access_disabled` |
| `toctou-cli-ask-revoke-and-reenable-during-inference` | live_end_to_end | `cli_ask_library` | Yes | 1 | No | No | `access_disabled` |
| `toctou-cli-ask-capability-revoke-during-inference` | live_end_to_end | `cli_ask_library` | Yes | 1 | No | No | `access_disabled` |
| `toctou-cli-ask-delete-during-health` | live_end_to_end | `cli_ask_library` | Yes | 0 | No | No | `not_found` |
| `toctou-cli-ask-delete-during-inference` | live_end_to_end | `cli_ask_library` | Yes | 1 | No | No | `not_found` |
| `toctou-cli-ask-revoke-between-retrieval-and-model-rust` | phase_boundary_audit | `cli_ask_library_rust` | Yes | n/a | No | No | `ok` |

## Failures and remaining gaps

- No regressions observed in the access, deletion, freshness or context coverage checks.
- Adding the index changed top-five source coverage by +35.0 percentage points. Combining it with the retrieval fixes changed coverage by +47.5 points against the same baseline.

## Recommendation

Evaluate the structured index alongside keyword and semantic retrieval. These fixtures measure evidence coverage. Generated answers require separate evaluation.
