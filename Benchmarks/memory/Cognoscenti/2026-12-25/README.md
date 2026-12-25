# Cognoscenti Memory Trust Benchmark (25 December 2026)

Baseline memory-trust evaluation for LokalBot before retrieval changes. Reuses the November 2026 [GBrain correction fixtures](../../GBrain/2026-11-17) and adapts [Achiral-AI/cognoscenti](https://github.com/Achiral-AI/cognoscenti) to score LokalBot by source IDs without an LLM judge.

## Contents

- `lokalbot-harness/`: standalone Rust binary driving the real `lokalbot-core`, `lokalbot-ai`, and `lokalbot-cli` crates against isolated temporary libraries.
- `generate_fixtures.py`: prepares the 20 GBrain reversed decisions (with 20 paired historical `as_of` questions), 40 GBrain restated facts, learned-claim deletion checks, the seeded `lokalbot-trust-v1` Cognoscenti stream (280 questions), and optionally Achiral-AI/cognoscenti's `team-seed-0` stream (64 questions).
- `score.py`: deterministic source-ID scorer (recall@3, latest-fact accuracy, supersession correctness, historical `as_of` accuracy, authorized recall, leak rates with 3/n bounds, derived calibration, stability, and Cognoscenti `bm25`/`recency`/`verbatim` baselines).
- `run.sh`: end-to-end runner for keyword-only or hybrid (`EmbeddingGemma 2`) runs.
- `results.json`: machine-readable baseline measurements.
- `failing_cases.json`: preserved failing cases for Task 2 (RepeatMem).
- `REPORT.md`: summary of configuration, measured results, failures, and recommendations.

## Reproduce

Keyword-only (any Linux or macOS host with Rust 1.100.1+ and Python 3):

```sh
bash Benchmarks/memory/Cognoscenti/2026-12-25/run.sh \
  --work Local/cognoscenti-bench \
  --out Local/cognoscenti-bench/out
```

Full hybrid run with pinned `EmbeddingGemma 2`, public QMSum background meetings, and upstream Cognoscenti `team-seed-0`:

```sh
bash Benchmarks/memory/Cognoscenti/2026-12-25/run.sh \
  --work Local/cognoscenti-bench \
  --out Benchmarks/memory/Cognoscenti/2026-12-25 \
  --qmsum Local/cognoscenti-bench/QMSum \
  --cognoscenti-repo Local/cognoscenti-bench/cognoscenti \
  --llama-server /path/to/llama-server \
  --model /path/to/embeddinggemma-2-Q8_0.gguf
```
