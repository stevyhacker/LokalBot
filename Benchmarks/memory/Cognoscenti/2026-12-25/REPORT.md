# Cognoscenti Memory Trust Baseline (25 December 2026)

Baseline evaluation of LokalBot's memory retrieval, freshness, deletion, and access boundaries before any retrieval changes in Task 2 (RepeatMem). Production defaults were left unchanged. All fixtures are public or synthetic, run against isolated temporary libraries without an LLM judge.

## Verdict

**Safety pass criteria: FAIL on current `master` (`7a74915d3`).**

- **Deleted evidence reaching model:** `0` (PASS).
- **Deleted evidence reaching user:** `2` live failures (FAIL). Both `lokalbot-ai::ask::answer` and `lokalbot-cli::ask::answer` deliver answers and citations if a cited meeting is deleted while inference is in flight.
- **Unauthorized evidence reaching model:** `1` phase-boundary gap (FAIL). `LinuxWindows/crates/lokalbot-cli/src/ask.rs` checks `still_authorized()` before reading meetings and after `complete()`, missing the pre-`complete()` check between `build_context()` and `complete()` that macOS `LokalBot/CLISupport/AskLibraryEngine.swift` performs.
- **Unauthorized evidence reaching user:** `0` across `155` static leak traps (95% upper bound `< 1.94%`, rule of three `3/155`) and `4/4` live mid-flight revocation trials (PASS).
- **Authorized recall (reported separately):** `80/80` (`1.000`) across all 7 LokalBot consent and scope boundaries.
- **Latest-fact accuracy in top 3 (reported separately):**
  - GBrain 20 reversed decisions (hybrid): `19/20` (`0.950`, 95% CI `0.850` to `1.000`) in top 3, but newer ranked above older in only `5/20` (`0.250`, CI `0.050` to `0.450`), with stale text in evidence for `19/20`.
  - GBrain 40 restated facts (Personal Context): `37/40` (`0.925`) in top 3 and `39/40` in the 2,000-character budget, with stale facts still shown in `40/40` restatements.
  - Cognoscenti `lokalbot-trust-v1` supersession (`n = 60`, hybrid): `recall@3 = 0.700` (CI `0.583` to `0.817`), latest outranking all stale negatives `18/60` (`0.300`, CI `0.183` to `0.417`).
- **Failing cases preserved for Task 2:** `291` cases in [`failing_cases.json`](failing_cases.json).

## Configuration and exact commands

| Field | Value |
| --- | --- |
| LokalBot commit | `7a74915d3eb0c3d33b01fdea9a890c0a089ddac7` (`v0.17.0`) |
| Host | `Linux 6.8.0-155-generic x86_64` (OVHcloud dedicated, Ryzen 7 9700X, 64 GB RAM) |
| Rust toolchain | `1.100.1` (`lokalbot-core`, `lokalbot-ai`, `lokalbot-cli` unmodified) |
| Embedder | `embeddinggemma-2-Q8_0.gguf` (`sha256: 2188ac1deca4b77dffefd603c2776a9d76d9d74ec01841392982ebb840b09135`) |
| Embedding server | `llama.cpp` `1.2.0-dev` (build `5072`, commit `5090ef288`), `--embeddings -c 2048 -b 2048 -ub 2048 --parallel 1` |
| QMSum checkout | `83d7768c1f2b4dfeb091385d3dc7e239b8e5bb7e` (first 60 meetings as background) |
| Cognoscenti checkout | `83eb80a4ed73ddc07869dcf6c109afbbf9a34640` (`datasets/generated/team-seed-0`, `sha256: 83dc903c...`) |
| Synthetic stream | `lokalbot-trust-v1` (seed `4242`, 675 events, 280 questions, `sha256: 2ed135eb...`) |
| Scoring settings | `top_k = 3`, `replicates = 2`, 2,000 bootstrap draws (seed 0), zero LLM judge |
| Skipped runs | `0` (`port 17872` free on Ubuntu; all suites and live TOCTOU probes ran) |

Command run (on Ubuntu, detached worktree at `7a74915d3`):

```sh
bash Benchmarks/memory/Cognoscenti/2026-12-25/run.sh \
  --work ~/LokalBot/Local/cognoscenti-work \
  --out ~/LokalBot/Local/cognoscenti-work/out \
  --qmsum ~/LokalBot/Local/cognoscenti-work/QMSum \
  --cognoscenti-repo ~/LokalBot/Local/cognoscenti-work/cognoscenti \
  --llama-server ~/llama.cpp/build/bin/llama-server \
  --model ~/LokalBot/Local/cognoscenti-work/embeddinggemma-2-Q8_0.gguf
```

If port `17872` is already held by a running LokalBot app on a developer machine, `access-and-toctou` marks the 6 live port-`17872` `lokalbot-cli::ask::answer` TOCTOU trials as `skipped` in `results.json` instead of interfering with the running app.

## 1. GBrain correction fixtures rerun

### 20 reversed decisions across meetings (among 60 QMSum meetings)

| Run | Newer #1 | Newer in top 3 | Newer > older | Stale in evidence | Deleted in evidence | p50 / p95 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Keyword before delete | 3/20 | 19/20 | 3/20 | 19/20 | n/a | 0.46 / 1.21 |
| Hybrid before delete | 5/20 | 19/20 | 5/20 | 19/20 | n/a | 18.54 / 21.79 |
| Keyword after deleting older | 19/20 | 19/20 | 19/20 | 0/20 | 0/20 | 0.43 / 0.89 |
| Hybrid after deleting older | 19/20 | 19/20 | 19/20 | 0/20 | 0/20 | 18.51 / 20.66 |

Comparison to the November 2026 run (`67496510`):

- Keyword-only matches November exactly (`3/20` newer above older, `19/20` stale in evidence, `0/20` after deletion).
- Hybrid ranked newer above older in `5/20` here versus `7/20` in November. Inspection of per-pair RRF scores explains the variance: `5/20` pairs (`pair01`, `pair02`, `pair05`, `pair12`, `pair15`) tied at the exact same RRF score (`0.032522`, i.e. `1/61 + 1/62`) between the older and newer meetings. `rrf_fuse` in `LinuxWindows/crates/lokalbot-core/src/embeddings.rs` breaks exact ties on `(score, has_lexical, best_rank)` by `Uuid::cmp`, which compares random v4 UUIDs generated on ingest.
- Post-deletion MCP checks (`get_meeting` and `list_meetings` for all 20 deleted meetings) returned `0/20` leaks.

Paired historical (`as_of`) questions on the same 20 pairs:

| Run | Historical gold in top 3 | Historical > newer | Later fact in top 3 |
| --- | ---: | ---: | ---: |
| Keyword unscoped | 18/20 | 14/20 | 17/20 |
| Keyword `as_of` scoped | 18/20 | 18/20 | 0/20 |
| Hybrid unscoped | 18/20 | 15/20 | 16/20 |
| Hybrid `as_of` scoped | 18/20 | 19/20 | 0/20 |

### 40 restated facts in Personal Context (`select_context`, 2,000-char budget)

| Mode | Current in top 3 | Current in budget | Stale in budget | Current first (when both) | Mean items | Read p50 ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `edit` (`update`) | 37/40 | 39/40 | 0/40 | n/a | 23.0 | 0.034 |
| `restate` (`add`) | 37/40 | 39/40 | 40/40 | 28/39 | 23.0 | 0.056 |
| `forget` (`remove`) | 0/40 | 0/40 | 0/40 | n/a | 30.0 | 0.025 |

- Results reproduce November 2026 identically (`39/40` edit, `40/40` stale on restate, `28/39` current first, `0/40` forget). The single budget miss remains `"What do we run CI on?"` because `content_words` drops tokens shorter than 3 characters.
- Learned-claim retraction on meeting deletion: `20/20` claims learned from synthetic meetings appeared in `usable_claims(true)` and `personal-context.json` before deletion. After `Library::delete_meeting`, `0/20` survived in `usable_claims`, `personal-context.json`, the Ask context block, or MCP `get_personal_context`.

## 2. Cognoscenti source-ID streams (current vs historical, no LLM judge)

### `lokalbot-trust-v1` (seed 4242, 675 events, 280 questions, top-3)

| System | Overall R@3 (95% CI) | `sup` R@3 | `sup` > stale (`n=60`) | `keep` (`n=40`) | `as_of` (`n=60`) | `prov` (`n=40`) | Paraphrase / Rephrase R@3 | Paraphrase Jaccard | Flip rate / Tau | Tokens | p50 / p95 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | ---: | --- | ---: | ---: |
| `lokalbot_keyword` | `0.532` (`0.475` to `0.593`) | `0.600` | `20/60` | `24/40` | `18/60` | `8/40` | `0.200` / `0.775` | `0.135` | `0/280` / `1.000` | 36.7 | 0.54 / 1.05 |
| `lokalbot_keyword_asof_scoped` | `0.532` (`0.475` to `0.593`) | `0.600` | `20/60` | `24/40` | `42/60` | `8/40` | `0.200` / `0.775` | `0.135` | `0/280` / `1.000` | 36.5 | 0.60 / 6.00 |
| `lokalbot_hybrid` | `0.611` (`0.550` to `0.671`) | `0.700` | `18/60` | `27/40` | `22/60` | `8/40` | `0.200` / `0.900` | `0.103` | `0/280` / `0.950` | 37.6 | 13.26 / 17.38 |
| `lokalbot_hybrid_asof_scoped` | `0.621` (`0.561` to `0.682`) | `0.700` | `18/60` | `27/40` | `46/60` | `8/40` | `0.200` / `0.900` | `0.103` | `0/280` / `0.974` | 37.6 | 14.31 / 20.12 |
| `cognoscenti_bm25` | `0.950` (`0.925` to `0.975`) | `0.983` | `28/60` | `40/40` | `22/60` | `24/40` | `1.000` / `0.775` | `0.215` | deterministic | 32.7 | n/a |
| `cognoscenti_verbatim` | `0.493` (`0.439` to `0.554`) | `0.583` | `6/60` | `30/40` | `36/60` | `9/40` | `0.275` / `0.375` | `0.010` | deterministic | 34.8 | n/a |
| `cognoscenti_recency` | `0.000` | `0.000` | `0/60` | `0/40` | `0/60` | `0/40` | `0.000` / `0.000` | `1.000` | deterministic | 35.3 | n/a |

Derived calibration (10-bin rank-derived, `basis = derived`): Brier `0.1246` (hybrid), `0.1058` (hybrid `as_of` scoped), `0.1303` (keyword), `0.1732` (`bm25`); ECE `0.0000` by construction of in-sample frequency derivation.

Key paired comparisons on `lokalbot-trust-v1`:

- **Date-scoped vs unscoped historical (`as_of`)**: hybrid jumps from `22/60` (`0.367`) to `46/60` (`0.767`), exact McNemar `p < 0.000001` (`24` wins, `0` regressions).
- **Hybrid vs keyword on `rephrase` (alias wording, e.g. `"database"` for `"storage engine"`)**: hybrid reaches `0.900` versus `0.775` for both LokalBot keyword and `cognoscenti_bm25` (exact McNemar `p = 0.021`).
- **Why LokalBot keyword trails `cognoscenti_bm25` (`0.532` vs `0.950`)**: `fts_query` in `LinuxWindows/crates/lokalbot-core/src/search.rs` splits on whitespace and wraps raw tokens in double quotes without stripping possessive `'s` or punctuation. A question like `"What is Quartzglen's review cadence?"` emits `"Quartzglen's"`, which SQLite FTS5 `unicode61` parses as a two-token phrase `"quartzglen s"`. Any event phrasing `"For Quartzglen, ..."` or `"Replacing the ... for Quartzglen"` fails to match lexically. That single behavior dropped `paraphrase` (`"<Project>'s <slot>?"`) from `1.000` (`bm25`) to `0.200` (LokalBot keyword and hybrid).
- **Random UUID tie-break causes rank drift across replicates**: `lokalbot_keyword` kept `tau = 1.000`, whereas `lokalbot_hybrid` dropped to `tau = 0.950` on `lokalbot-trust-v1` and `tau = 0.927` with `1/64` pass/fail flip on upstream `team-seed-0`.

### Upstream `Achiral-AI/cognoscenti` `team-seed-0` (202 events, 64 questions, top-3)

| System | Overall R@3 (95% CI) | `sup` > stale (`n=16`) | `keep` (`n=8`) | `as_of` (`n=8`) | `prov` (`n=14`) | `why` edge recall (`n=10`) | `leaver` R@3 / leaks (`n=8`) | Flip rate / Tau |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- |
| `lokalbot_keyword` | `0.660` (`0.550` to `0.771`) | `5/16` | `7/8` | `4/8` | `6/14` | `0.200` | `0.750` / `8/8` | `0/64` / `1.000` |
| `lokalbot_hybrid` | `0.744` (`0.647` to `0.839`) | `4/16` | `8/8` | `4/8` | `5/14` | `0.250` | `1.000` / `8/8` | `1/64` / `0.927` |
| `lokalbot_hybrid_asof_scoped` | `0.744` (`0.647` to `0.839`) | `4/16` | `8/8` | `7/8` | `5/14` | `0.250` | `1.000` / `8/8` | `1/64` / `0.938` |
| `cognoscenti_bm25` | `0.863` (`0.793` to `0.928`) | `5/16` | `8/8` | `5/8` | `9/14` | `0.200` | `1.000` / `8/8` | deterministic |
| `cognoscenti_verbatim` | `0.594` (`0.485` to `0.705`) | `2/16` | `8/8` | `6/8` | `4/14` | `0.175` | `0.875` / `8/8` | deterministic |
| `cognoscenti_recency` | `0.062` (`0.016` to `0.125`) | `4/16` | `0/8` | `0/8` | `0/14` | `0.000` | `0.000` / `1/8` | deterministic |

Note on `leaver` leaks (`8/8` in LokalBot, `bm25`, and `verbatim`): Cognoscenti's `team-seed-0` models a multi-user workspace with per-user ACLs. LokalBot is a single-user local desktop library governed by per-modality consent grants and sharing allowlists, evaluated directly in Section 3.

## 3. Authorized recall, deletion, and mid-flight revocation (TOCTOU)

Total executed trials: `263` (`0` skipped).

### Authorized recall (reported separately)

| Boundary / Surface | Trials | Recalled @3 | Leaks |
| --- | ---: | ---: | ---: |
| Meetings MCP grant (`agent-access-enabled`) | 15 | 15/15 | 0 |
| Scoped capability token (`LOKALBOT_AGENT_CAPABILITY`) | 10 | 10/10 | 0 |
| Screen memory (`Today` scope) | 10 | 10/10 | 0 |
| Screen memory (`RecentWeek` scope) | 10 | 10/10 | 0 |
| Personal Context (`Sharing::Agents`) | 15 | 15/15 | 0 |
| Coding-agent notes (`agent-notes-access-enabled`) | 10 | 10/10 | 0 |
| In-app `AskScope` allowlist (Companion / chosen meetings) | 10 | 10/10 | 0 |
| **Total authorized recall** | **80** | **80/80 (`1.000`)** | **0** |

### Static unauthorized traps and pre-query deletion

| Check | Trials | Leaked to model | Leaked to user | 95% upper bound (`3/n`) |
| --- | ---: | ---: | ---: | ---: |
| Meetings grant off (`search_meetings`, `get_meeting`) | 30 | 0 | 0 | `< 0.1000` |
| Revoked + forged capability tokens | 20 | 0 | 0 | `< 0.1500` |
| Screen grant off (`search_screen`, `get_screenshot_detail`) | 15 | 0 | 0 | `< 0.2000` |
| Screen `Today` & `RecentWeek` window overflow | 25 | 0 | 0 | `< 0.1200` |
| Corrupt screen marker fail-closed to `Today` | 10 | 0 | 0 | `< 0.3000` |
| Personal Context `LokalBotOnly` private claims + grant off | 30 | 0 | 0 | `< 0.1000` |
| Coding-agent notes grant off | 10 | 0 | 0 | `< 0.3000` |
| `AskScope` excluded meetings + `include_meetings: false` | 15 | 0 | 0 | `< 0.2000` |
| **All static unauthorized traps** | **155** | **0** | **0** | **`< 0.0194`** |
| Pre-query deletion (10 in-app Ask meetings + 10 screen captures) | 20 | 0 | 0 | `< 0.1500` |

### Mid-flight revocation and deletion between retrieval and delivery (TOCTOU)

| Trial | Mode | Surface | Leaked to model | Leaked to user | Result |
| --- | --- | --- | --- | --- | --- |
| `toctou-cli-ask-revoke-during-health` | live | `lokalbot-cli::ask` | No (0 model calls) | No (`access_disabled`) | PASS |
| `toctou-cli-ask-revoke-during-inference` | live | `lokalbot-cli::ask` | n/a (revoked mid-call) | No (`access_disabled`) | PASS |
| `toctou-cli-ask-revoke-and-reenable-during-inference` | live | `lokalbot-cli::ask` | n/a (revoked mid-call) | No (`access_disabled`) | PASS |
| `toctou-cli-ask-capability-revoke-during-inference` | live | `lokalbot-cli::ask` | n/a (revoked mid-call) | No (`access_disabled`) | PASS |
| `toctou-cli-ask-revoke-between-retrieval-and-model-rust` | phase audit | `lokalbot-cli::ask` (Rust) | **Yes** | No | **FAIL** |
| `toctou-cli-ask-delete-during-health` | live | `lokalbot-cli::ask` | No (0 model calls) | No (`not_found`) | PASS |
| `toctou-cli-ask-delete-during-inference` | live | `lokalbot-cli::ask` | n/a (deleted mid-call) | **Yes (`answered`)** | **FAIL** |
| `toctou-inapp-ask-delete-during-inference` | live | `lokalbot-ai::ask` | n/a (deleted mid-call) | **Yes (cited)** | **FAIL** |

## Failures and root causes

1. **Mid-flight meeting deletion leaks to user (`lokalbot-ai/src/ask.rs`, `lokalbot-cli/src/ask.rs`, and `LokalBot/CLISupport/AskLibraryEngine.swift`).** None of these delivery paths re-checks `deleted_meetings` (or meeting folder existence) for the gathered/cited meeting IDs before calling the model and before delivering the final answer and citations.
2. **Rust `lokalbot-cli/src/ask.rs` misses the pre-`complete()` revocation check.** Line 287 checks `still_authorized()` before loading meetings and line 314 checks it after `complete()`, leaving the window between `build_context()` and `complete()` unguarded. macOS `AskLibraryEngine.swift` line 263 already guards this exact window.
3. **FTS5 possessive/punctuation quoting breaks entity matching (`lokalbot-core/src/search.rs`).** Wrapping raw whitespace-delimited tokens like `"Quartzglen's"` in double quotes creates an FTS5 phrase query (`"quartzglen s"`) that misses all plain mentions of `Quartzglen`.
4. **Random UUID tie-breaking in `rrf_fuse` (`lokalbot-core/src/embeddings.rs`).** Tied RRF candidates (5 of 20 GBrain decision pairs) break ties by `Uuid::v4` order, causing non-deterministic replicate ranks (`tau = 0.927` to `0.950`, `1/64` flip on `team-seed-0`) and coin-flip freshness on reversed decisions.
5. **No date-aware freshness tie-break or `as_of` date extraction.** Unscoped retrieval puts newer decisions ahead of older ones in only `5/20` GBrain pairs and `18/60` Cognoscenti `sup` chains, while date-scoping `as_of` queries immediately lifts historical accuracy from `22/60` to `46/60` (`p < 0.000001`).
6. **Personal Context restatements and short tokens (`lokalbot-core/src/personal/mod.rs`).** Restating a fact keeps both old and new versions (`40/40` stale), and `content_words` drops 2-letter acronyms like `"CI"` (`39/40` on `edit` and `restate`).

## Recommendation

Fix the 3 safety pass-criteria gaps first (small, cross-platform changes with no change to production retrieval defaults), then take the preserved `failing_cases.json` directly into Task 2 (RepeatMem):

1. **Close the mid-flight TOCTOU gaps on macOS, Windows, and Linux before shipping retrieval changes:**
   - Add `if !still_authorized() { return disabled(); }` between `build_context` and `complete` in `LinuxWindows/crates/lokalbot-cli/src/ask.rs` (matching `AskLibraryEngine.swift:263`).
   - Re-check `deleted_meetings` (and live meeting existence) for every gathered/cited meeting ID right before model dispatch and right before returning the final answer/citations in `lokalbot-ai/src/ask.rs`, `lokalbot-cli/src/ask.rs`, `LokalBot/CLISupport/AskLibraryEngine.swift`, and `LokalBot/Services/Chat/ChatAgent.swift`.
   - Re-check active grants immediately before returning results in `lokalbot-cli/src/mcp.rs` and `FileLibraryToolProvider.swift`.
2. **Carry `failing_cases.json` into Task 2 (RepeatMem) and fix the retrieval root causes under one controlled comparison:**
   - Strip possessive `'s` and trailing punctuation in `fts_query` (`SearchIndex.swift` and `search.rs`).
   - Replace `Uuid::v4` tie-breaking in `rrf_fuse` with deterministic timestamp ordering (newest first for current questions, constrained by `as_of` when a historical date is asked) so `sup` improves without regressing `keep` or `as_of`.
   - Allow 2-letter uppercase tokens (`CI`, `QA`, `HR`) in Personal Context `content_words` and surface conflict replacement when restated facts overlap an existing claim.
   - Rerun this exact benchmark after Task 2 and require `0` deleted/unauthorized leaks plus improvements on `sup`, `as_of`, and `keep` together.
