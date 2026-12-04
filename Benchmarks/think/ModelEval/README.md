# LokalBot Reusable Think Model Evaluation Harness

Unified, reproducible benchmark suite for evaluating any local (`llama.cpp` GGUF) or OpenAI-compatible Think model across all six LokalBot Think roles.

## Reasoning levels

By default every public and meeting-notes suite evaluates across LokalBot's production reasoning tiers: `low` (`512` tokens), `medium` (`4096` tokens), and `high` (`8192` tokens). Pass `--reasoning-levels` (or `reasoning_levels` / `public_reasoning_levels` / `notes_reasoning_levels` in an `eval_spec.json`) to narrow the sweep or add `off` (`0` tokens) / `minimal` (`256` tokens) when comparing against a no-think baseline.

## Suites

1. **Runtime, `llama-bench`, and thinking-control probe (`compat`)**: verifies GGUF SHA-256 across single or split shards, measures `pp512`/`pp4096`/`tg128`, checks VRAM footprint, and tests suppression fallbacks (`both-controls`, `template-only`, `budget-only`, `effort-off`) alongside `budget-low` (`512`), `budget-medium` (`4096`), `budget-high` (`8192`), `effort-low`, and `default-auto` under `--reasoning auto` with strict JSON schema.
2. **Structured extraction, long context, and native tool calling (`sparkx26`)**: reuses the frozen 19-case [SparkX26](../SparkX26/2026-10-20/cases.json) fixture (12 short extraction, 16-20K `long_context_updates`, 6 single-turn tools, and multi-step `Search -> Read -> Cite`) across `--reasoning-levels` (default `low`, `medium`, `high`).
3. **Personal memory retention (`memory120`)**: reuses the frozen 120-case [MemoryRetention](../MemoryRetention/2026-10-23/) suite (96 EN + 24 SR) across `--reasoning-levels` (default `low`, `medium`, `high`), with Serbian failure diagnostics separating line-selection accuracy from English translation, Russian lexical/Cyrillic drift, and mixed-script corruption.
4. **Day Digest (`daydigest`)**: reuses the frozen 3-day [DayDigest](../DayDigest/cases.json) benchmark (5 runs per reasoning level across `--reasoning-levels`, default `low`, `medium`, `high`) and adds status faithfulness, contradiction, and unsupported-number checks ([daydigest_rubric.json](suites/daydigest_rubric.json)).
5. **Ask, synthesis, abstention, bilingual, and multi-turn agent (`ask_agent`)**: 24 frozen cases ([ask_agent.json](suites/ask_agent.json)) covering 10 English Ask cases (temporal conflict, strict abstention, owner disambiguation, prompt injection, cross-source synthesis), 5 Serbian Latin, 5 Serbian Cyrillic (including tight-budget `<think>` tag-leak probes), and 4 multi-turn tool-use agent trajectories across `--reasoning-levels` (default `low`, `medium`, `high`).
6. **Production meeting notes (`notes`)**: runs the instrumented headless Rust `notes_replay` binary through [proxy.py](proxy.py) across `Golden6` (scored on both `summary.md` and `outcomes.json` via [golden6_rubric.json](suites/golden6_rubric.json)) and optional content-SHA-256-verified frozen private snapshots (`private28`, `blind21`, `blind30_v2`, strictly written outside `Benchmarks/` in `Local/`) across `--reasoning-levels` (default `low`, `medium`, `high`). Records `notes-generation-metrics.json` on every meeting (raw vs accepted actions, repair calls, exact validator rejection breakdown, zero-action root cause classification, frontier vs mixed reference tiers, and base-to-candidate exact two-sided McNemar tests).

## Usage

Run scorer unit tests first:

```sh
python3 -m unittest Benchmarks/think/ModelEval/test_scoring.py
```

Build the headless Rust `notes_replay` binary:

```sh
cd LinuxWindows && cargo build --release -p lokalbot-ai --example notes_replay
```

Run public suites against any running OpenAI-compatible server:

```sh
uv run --no-project Benchmarks/think/ModelEval/run_public.py \
  --endpoint http://127.0.0.1:8080 \
  --model-name my-model \
  --bench-root Benchmarks/think/ModelEval \
  --out Local/my-eval/public
```

Run paired candidate + baseline models on Google Colab GPU (or use `run_vast.py` for 24-48 GB+ GPUs on `vast.ai`, both pulling LokalBot's pinned `LLAMA_BUILD` automatically):

```sh
python3 -u Benchmarks/think/ModelEval/run_colab.py \
  --spec path/to/eval_spec.json \
  --public-out Benchmarks/think/MyModel/YYYY-MM-DD/results \
  --private-out Local/my-eval-YYYY-MM-DD \
  --gpu T4 --workers 2
```

Aggregate two or more model runs and compute exact two-sided McNemar tests:

```sh
python3 Benchmarks/think/ModelEval/compare.py \
  --public-root Benchmarks/think/MyModel/YYYY-MM-DD/results \
  --private-root Local/my-eval-YYYY-MM-DD \
  --models baseline-label candidate-label \
  --baseline baseline-label \
  --out-json Benchmarks/think/MyModel/YYYY-MM-DD/results/comparison.json
```

## Privacy and hardware rules

- Never run local model inference on a developer MacBook for benchmarks; point `run_public.py` and `run_notes.py` at a remote GPU or use `run_colab.py`.
- Keep all private frozen snapshot replays (`private28`, `blind21`, `blind30_v2`) under gitignored `Local/`. Only anonymized aggregate scorecards belong under `Benchmarks/`.
- Always compare models on the same GPU class, `llama.cpp` build, and `notes_replay` commit.
