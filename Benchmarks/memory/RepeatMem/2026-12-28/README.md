# RepeatMem Cross-Meeting Retrieval Benchmark (28 December 2026)

Benchmark evaluating a RepeatMem-inspired SQLite index (`project`, `participant`, `date`, `action_owner`) with source permissions checked before ranking, compared against LokalBot's unmodified baseline retrieval under identical held-out questions, embeddings (`EmbeddingGemma 2`), and context budgets, followed by a complete Task 1 (Cognoscenti) rerun. Production defaults are unchanged.

## Contents

- `generate_fixtures.py`: builds the deterministic `repeatmem-commitments-v1` suite (60 QMSum background meetings, 60 synthetic work meetings across 6 projects and 10 participants, 6 unauthorized meetings, 6 deleted trap meetings, 120 held-out multi-meeting commitment queries, 24 access/deletion traps) plus the exact Task 1 GBrain and Cognoscenti rerun fixtures.
- `repeatmem-harness/`: standalone Rust harness linking `lokalbot-core`, `lokalbot-ai`, and `lokalbot-cli` against isolated temporary libraries, implementing the RepeatMem SQLite index (`src/repeatmem.rs`), Task 1 retrieval fixes (`src/retrieval.rs`), and Task 1 access/deletion/TOCTOU checks (`src/access_toctou.rs`).
- `score.py`: zero-LLM-judge scorer computing `full_coverage@k`, recall, precision, F1, NDCG, assembled-context fact coverage, 2,000-draw 95% bootstrap CIs, exact McNemar p-values, p50/p95 latency, SQLite index size, and the full Task 1 rerun summary.
- `run.sh`: end-to-end runner that generates fixtures, builds the harness, starts `llama-server` for local embeddings, executes all suites, and writes `results.json` and `REPORT.md`.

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
