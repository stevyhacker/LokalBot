# RepeatMem Cross-Meeting Retrieval Benchmark (28 December 2026)

Benchmark evaluating a RepeatMem-inspired SQLite index (`project`, `participant`, `date`, `action_owner`) with source permissions checked before ranking, compared against LokalBot's unmodified baseline retrieval under identical held-out questions, embeddings (`EmbeddingGemma 2`), and context budgets, followed by a complete Task 1 (Cognoscenti) rerun. The archived report describes the experiment at the time it ran. Use the production replay below to check the current retrieval implementation.

## Contents

- `generate_fixtures.py`: builds the deterministic `repeatmem-commitments-v1` suite (60 QMSum background meetings, 60 synthetic work meetings across 6 projects and 10 participants, 6 unauthorized meetings, 6 deleted trap meetings, 120 held-out multi-meeting commitment queries, 24 access/deletion traps) plus the exact Task 1 GBrain and Cognoscenti rerun fixtures.
- `repeatmem-harness/`: standalone Rust harness linking `lokalbot-core`, `lokalbot-ai`, and `lokalbot-cli` against isolated temporary libraries, implementing the RepeatMem SQLite index (`src/repeatmem.rs`), Task 1 retrieval fixes (`src/retrieval.rs`), and Task 1 access/deletion/TOCTOU checks (`src/access_toctou.rs`).
- `score.py`: zero-LLM-judge scorer computing `full_coverage@k`, recall, precision, F1, NDCG, assembled-context fact coverage, 2,000-draw 95% bootstrap CIs, exact McNemar p-values, p50/p95 latency, SQLite index size, and the full Task 1 rerun summary.
- `run.sh`: end-to-end runner that generates fixtures, builds the harness, starts `llama-server` for local embeddings, executes all suites, and writes `results.json` and `REPORT.md`.

## What the checks cover

Each query pairs its required meetings with the requested owner's task in each meeting. The generator checks that the task identifies one action in that meeting. Other meetings may repeat that text. Only the paired meeting earns credit, and only if its evidence fits the context budget.

An embedding run requires a free loopback port (default 18944) and the lsof utility. The runner checks the listening process and the served model before sending fixtures. The CLI trials need port 17872. A busy port leaves those trials unverified. Health checks must change access before any model call. Inference trials must reach the model with the target evidence and verify the change before delivery. The Rust and Swift pre-completion check is a source audit paired with a live Rust retrieval and revocation check.

A full verdict requires both Cognoscenti streams, hybrid retrieval and all 267 access trials, including 81 authorized recalls. Missing checks prevent adoption. Deleted results, access leaks and losses in current or stale fact handling across edit, restate and forget also block adoption. The retrieval target is a gain of at least 10 percentage points in top-five meeting coverage.

Run the regression tests from the repository root.

```sh
here=Benchmarks/memory/RepeatMem/2026-12-28
uv run --no-project python -m unittest discover -s "$here"
(cd "$here/repeatmem-harness" && cargo test --locked)
```

## Running

```sh
bash Benchmarks/memory/RepeatMem/2026-12-28/run.sh \
  --work Local/repeatmem-work \
  --out Local/repeatmem-work/out \
  --qmsum /path/to/QMSum \
  --cognoscenti-repo /path/to/cognoscenti \
  --llama-server /path/to/llama-server \
  --model /path/to/embeddinggemma-2-Q8_0.gguf
```

## Replay the commitment questions through production retrieval

Run these commands from the repository root with the fixtures from the run above. The replay creates a temporary library, saves the initial actions and deletes the trap meetings through the library APIs, and uses the desktop meeting search and ranking code. It skips the experimental index, embedding server and answer generation.

```sh
here=Benchmarks/memory/RepeatMem/2026-12-28
work=Local/repeatmem-work
cargo run --locked --manifest-path "$here/repeatmem-harness/Cargo.toml" -- \
  commitments "$work/repeatmem_commitments.json" "$work/production.json" --production
```

Each row in `production.json` records whether the top five distinct meetings include every required source and whether each fact appears in the snippet from its required meeting. The replay also checks all returned meetings and snippets for forbidden IDs and tokens on the trap questions. These checks measure evidence retrieval. They do not measure generated answers or general topical search.
