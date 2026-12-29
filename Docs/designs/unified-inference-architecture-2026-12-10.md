# Local Inference Speedups & Unified Architecture (`lokalbot-inferd`)

Date: 2026-12-10
Related PRs: [#659](https://github.com/stevyhacker/LokalBot/pull/659) (merged into `master`), [#660](https://github.com/stevyhacker/LokalBot/pull/660) (`feat/unified-inferd-foundation`)
Related docs: [ADR 0012](../decisions/0012-models-and-inference.md), [LLM runtime guide](../development/llm-runtime.md), [Implementation plan](../plans/lokal-infer-plan-2026-12-09.md)

## Why local LLM inference was slow

Running a local model is mostly a memory-bandwidth and queuing problem, not a raw compute problem. Every time the model produces one token (word-piece), the GPU has to stream the entire multi-gigabyte model file from memory just to emit that single token. Most of the speedup across PR #659 and PR #660 comes from cutting wasted memory reads, stopping the model from re-reading the same meeting transcript, and keeping slow background jobs from blocking interactive prompts.

## The 6 levers behind the measured gains

### 1. Smaller scratchpad (`q8_0` KV cache + Flash Attention + Unified KV, PR #659)

While reading a long meeting, the model keeps a working scratchpad in GPU memory called the KV cache. By default it stores that scratchpad in 16-bit floats and reserves a separate full copy for every parallel slot. Switching K and V to 8-bit (`--cache-type-k q8_0 --cache-type-v q8_0`), turning on `--flash-attn on`, and sharing one unified buffer across slots (`--kv-unified`) cuts scratchpad memory roughly in half with virtually zero quality loss. Less memory traffic per token makes long contexts faster and keeps macOS from paging at 32K context.

- Implementation: [`LokalBot/Engines/LlamaServer.swift`](../../LokalBot/Engines/LlamaServer.swift), [`LinuxWindows/crates/lokalbot-ai/src/runtime.rs`](../../LinuxWindows/crates/lokalbot-ai/src/runtime.rs).

### 2. Stop re-reading the same meeting (Shared Prefix Anchors & KV Reuse, PR #660)

LokalBot frequently runs several passes over the same transcript: a summary pass, structured action-item extraction, and follow-up Ask questions. Previously, later passes often re-read the whole prompt from scratch. With shared prefix anchors, the daemon bookmarks the model's KV state right after reading the shared transcript. On Pass 2, it jumps straight past those thousands of tokens and only reads the small new instruction suffix.

- Measured impact: Warm Pass-2 time-to-first-token dropped **15.6x on Apple M4 Max** (`91.3 ms`), **10.4x on AMD RX 6600 XT Vulkan** (`199.1 ms`), and **2.67x on NVIDIA L4 CUDA** (`228.2 ms`).
- Implementation: [`LinuxWindows/crates/lokalbot-infer-core/src/prefix.rs`](../../LinuxWindows/crates/lokalbot-infer-core/src/prefix.rs).

### 3. Let urgent requests cut in line cleanly (Chunked Prefill + Priority Slots, PR #660)

Legacy `llama-server` behaved like a single grocery cashier: if a huge background meeting summary was being scanned into the model, an interactive Ask prompt had to wait behind it. `lokalbot-inferd` slices background prefill into `2,048`-token chunks and reserves separate logical slots (`Interactive`, `Processing`, `Autocomplete`). When Ask arrives during a background summary, the scheduler pauses the background job at the next chunk boundary and runs Ask immediately in its own pinned slot.

- Measured impact: Ask while summarizing in the background sped up **2.64x on M4 Max** (`680.6 ms`), **2.83x on AMD RX 6600 XT** (`935.6 ms`), and **2.99x on NVIDIA L4** (`244.0 ms`).
- Implementation: [`LinuxWindows/crates/lokalbot-infer-core/src/scheduler.rs`](../../LinuxWindows/crates/lokalbot-infer-core/src/scheduler.rs).

### 4. Guess whole phrases at once, check them in one shot (Adaptive Speculative Decoding, PR #660)

Reading a 3 GB model from GPU memory takes almost the same time whether the GPU verifies 1 token or 8 tokens in parallel. `lokalbot-inferd` uses an `NgramDrafter` (n-gram lookback over the prompt and recent output, not a separate draft head) to propose 4 to 16 tokens ahead, then verifies all of them in a single forward pass. Whenever unconstrained notes or completions repeat phrases, speaker names, or transcript wording, the model accepts several tokens per step. `SpecDraftController` tracks live acceptance rate and disables speculation automatically if acceptance drops below 25% or while inside `<think>` blocks, preventing slowdowns on low-overlap output. Grammar-masked requests (including JSON Schema requests) and `n_probs` requests are currently excluded from speculation in [`engine.rs`](../../LinuxWindows/crates/lokalbot-inferd/src/engine.rs).

- Measured impact: `Gemma-4-E2B` speculative decode reached **469.8 tok/s (4.25x)** on M4 Max and **422.2 tok/s (4.16x)** on NVIDIA L4; `Qwen2.5-0.5B` reached **400.8 tok/s (4.44x)** on Ryzen 7 9700X CPU.
- Implementation: [`LinuxWindows/crates/lokalbot-infer-core/src/draft.rs`](../../LinuxWindows/crates/lokalbot-infer-core/src/draft.rs).

### 5. Fast JSON guardrails with per-model `TokTrie` caching (LLGuidance + TokTrie, PR #660)

Structured extraction (JSON schemas for notes, action items, metadata) masks out invalid tokens at every decode step. Legacy GBNF evaluates grammar states slowly on CPU on every token. `lokalbot-inferd` builds and caches the compact vocabulary prefix tree (`TokTrie` / `TokEnv`) once per loaded model, constructs an `llguidance` matcher per request (compiled schema automata are not yet reused across requests; `GrammarCache` currently tracks schema digests and hit counts), computes valid-token masks in tens of microseconds, and fast-forwards mandatory JSON syntax tokens automatically.

- Measured impact: Warm strict JSON Schema latency dropped **35.5% on M4 Max** (`227.1 ms` vs `352.2 ms`), **40.9% on AMD RX 6600 XT** (`589.3 ms` vs `996.5 ms`), and **43.9% on NVIDIA L4** (`393.1 ms` vs `701.2 ms`).
- Implementation: [`LinuxWindows/crates/lokalbot-infer-core/src/grammar.rs`](../../LinuxWindows/crates/lokalbot-infer-core/src/grammar.rs).

### 6. Unified memory arena and target single-daemon architecture (Elastic Arena, PR #660)

Previously, LokalBot spawned separate `llama-server` processes for the main LLM, embeddings, and cotyping autocomplete, each with its own HTTP stack and no shared memory budget. `lokalbot-inferd` includes a central memory arena enforcing explicit caps (70% wired cap on macOS unified memory, 85% VRAM on discrete GPUs, 60% RAM on CPU) that shrinks elastic caches before evicting idle models.

- Current PR #660 integration vs target state: inside a single `lokalbot-inferd` instance (as benchmarked and as designed for multi-role consolidation), models share one engine and arena budget. On macOS today, [`LlamaServer.swift`](../../LokalBot/Engines/LlamaServer.swift) still owns separate per-role instances (`main`, `embedder`, `cotyping`), so unified mode launches one `lokalbot-inferd` process per role, each with its own engine and arena. Consolidating all roles onto one shared daemon process is the planned follow-up step after parity testing.
- Measured impact (single unified daemon): NVIDIA L4 peak VRAM dropped **52.7%** (`4,020 MiB`), and overall 6-workload geometric mean speedups reached **3.11x on M4 Max**, **2.31x on AMD RX 6600 XT**, and **2.09x on NVIDIA L4**.
- Implementation: [`LinuxWindows/crates/lokalbot-infer-core/src/arena.rs`](../../LinuxWindows/crates/lokalbot-infer-core/src/arena.rs).

## Architecture Overview

Instead of treating `llama-server` as a black-box CLI spawned multiple times, inference is split into a shared Rust engine used by macOS, Windows, and Linux while keeping `llama.cpp` / `ggml` as the low-level GPU kernel layer.

```text
+-----------------------------------+    +-----------------------------------+
|      macOS App (Swift / AppKit)   |    |   Windows & Linux App (Rust GPUI) |
|  LlamaServer.swift                |    |   lokalbot-ai/src/runtime/        |
|  UnifiedInferClient.swift         |    |     inferd.rs                     |
+----------------+------------------+    +-----------------+-----------------+
                 |                                         |
                 |  C ABI FFI (lokalbot-infer-ffi)         |  Unix socket /
                 |  or loopback HTTP compat                |  Named Pipe / HTTP
                 v                                         v
+----------------------------------------------------------------------------+
|                        lokalbot-inferd (Single Daemon)                     |
|  HTTP compat (/v1/chat/completions, /v1/embeddings, /completion, /health)  |
|  + native binary IPC (lokalbot-infer-ipc + lokalbot-infer-proto)           |
+-------------------------------------+--------------------------------------+
                                      |
                                      v
+----------------------------------------------------------------------------+
|                      lokalbot-infer-core (Pure Rust Brain)                 |
|  - scheduler.rs : priority slots (Interactive / Processing / Autocomplete) |
|                   + 2048-token chunked prefill + preemption                |
|  - prefix.rs    : shared KV prefix anchor store + LRU eviction             |
|  - grammar.rs   : cached TokTrie + LLGuidance JSON Schema & GBNF-to-Lark   |
|  - draft.rs     : adaptive speculative decoding controller                 |
|  - thinking.rs  : separate thinking vs answer budgets & close-marker guard |
|  - arena.rs     : unified RAM/VRAM budget & elastic cache shrinking        |
+-------------------------------------+--------------------------------------+
                                      |
                                      v
+----------------------------------------------------------------------------+
|                   lokalbot-infer-ggml (Thin libllama Bridge)               |
|  Direct C FFI into libllama / libggml (Metal, CUDA, Vulkan, CPU)           |
|  Zero extra HTTP hop; owns model pool, KV cache slots, logits & sampling   |
+----------------------------------------------------------------------------+
```

### Crate & Client Map

| Component | Path | Responsibility |
|---|---|---|
| Core engine | [`lokalbot-infer-core`](../../LinuxWindows/crates/lokalbot-infer-core/src/lib.rs) | Priority scheduler, prefix anchors, LLGuidance/GBNF cache, adaptive spec controller, thinking budget, memory arena |
| GGML bridge | [`lokalbot-infer-ggml`](../../LinuxWindows/crates/lokalbot-infer-ggml/src/lib.rs) | Direct `libllama` / `libggml` C FFI for Metal, CUDA, Vulkan, and CPU |
| Wire protocol | [`lokalbot-infer-proto`](../../LinuxWindows/crates/lokalbot-infer-proto/src/lib.rs) | Request/response types, binary framing, stable C ABI definitions |
| IPC & HTTP compat | [`lokalbot-infer-ipc`](../../LinuxWindows/crates/lokalbot-infer-ipc/src/lib.rs) | Unix socket / Named Pipe transport, bearer auth, OpenAI + `/completion` HTTP compatibility |
| Unified daemon | [`lokalbot-inferd`](../../LinuxWindows/crates/lokalbot-inferd/src/main.rs) | Single-process daemon combining engine, HTTP compat, and native IPC |
| macOS FFI | [`lokalbot-infer-ffi`](../../LinuxWindows/crates/lokalbot-infer-ffi/src/lib.rs) | C-callable library bridged by [`UnifiedInferClient.swift`](../../LokalBot/Engines/UnifiedInferClient.swift) |
| Desktop client seam | [`inferd.rs`](../../LinuxWindows/crates/lokalbot-ai/src/runtime/inferd.rs) | Daemon launch and local fallback for Windows and Linux |

## Runtime rollout

- **PR #659 (Phase 0, merged):** Keeps the existing `llama-server` process model untouched and enables low-risk runtime improvements immediately (`q8_0` KV cache, Flash Attention, unified KV, selective large-MoE n-gram speculation and MoE cache sizing, LLGuidance-enabled macOS vendor build).
- **PR #660 (Phase 1, opt-in):** Ships `lokalbot-inferd` alongside legacy `llama-server` behind the opt-in environment variable `LOKALBOT_INFER_UNIFIED=1` (`LOKALBOT_INFER_LEGACY=1` forces legacy mode as a kill switch, and `LOKALBOT_INFERD_PATH` overrides the daemon binary path). Prerequisites for opt-in launch are the `lokalbot-inferd` executable (bundled under `Contents/Helpers/lokalbot-inferd` on macOS, beside the desktop binary or under `runtimes/lokalbot-inferd/` on Linux/Windows, or via `LOKALBOT_INFERD_PATH`) and the matching `libllama` / `libggml` shared libraries in the runtime directory; if either is missing, both macOS and Linux/Windows fall back to legacy `llama-server` automatically. This release kept legacy `llama-server` as the default.
- **PR #684** makes unified inference the default for new and unconfigured local text, embedding and autocomplete runtimes. Saved settings retain their value. Missing dependencies or a failed unified startup fall back locally. [ADR 0012](../decisions/0012-models-and-inference.md#prefer-the-unified-local-runtime-and-recover-per-model) describes the routing, overrides and recovery behavior. Synthetic model replays cover the three desktop platforms. Full frozen-corpus evaluation and signed-app dogfooding remain separate release checks.

## macOS Metal Smoke Pass & `llama-server` LLGuidance Finding (2026-12-10)

Verified `Vendor/llama-cpp/llama-server` (`v1.1.1-macos15.0-arm64-generic-llguidance-loader-rpath`) on Apple M4 Max with `Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf` and PR #659's Main flags (`-c 32768 -ngl 99 --parallel 2 --kv-unified --ubatch-size 2048 --cache-ram 2048 --cache-type-k q8_0 --cache-type-v q8_0 --flash-attn on --reasoning auto`):

- **Metal offload & memory:** Ready in `1.80 s`, 34/34 layers on `MTL0`, `flash_attn = enabled`, `kv_unified = true`, `q8_0` K/V (`544.00 MiB` total at 32K unified context), `1,527 MB` physical footprint (`3,954 MiB` RSS).
- **Real meeting summary** (`/v1/chat/completions`, streaming, 436 prompt / 240 output tokens): `TTFT 375.1 ms`, `2,527.7 ms` total, `111.0 tok/s`, clean `stop`.
- **Strict nested JSON schema** (`/v1/chat/completions` `response_format: json_schema`, 433 prompt / 321 output tokens): `3,506.4 ms` cold, `3,202.1 ms` warm (`429/433` cached tokens, `20.4 ms` prompt eval), `101.3 tok/s`, 0 schema errors, Serbian UTF-8 names preserved.
- **Explicit LLGuidance grammar** (`/completion` `%llguidance {}`, `LLGUIDANCE_LOG_LEVEL=2`, 412 prompt / 352 output tokens): `build grammar 648 µs`, `compute_mask 17-137 µs` over the 248k vocab, `110.2 tok/s`, 0 schema errors.
- **Key nuance discovered:** Upstream `llama-server` compiles LLGuidance in and runs it cleanly when given a `%llguidance` grammar prefix, but still routes OpenAI `response_format: {type: "json_schema"}` through legacy GBNF (`101.3 tok/s`) and rebuilds the `toktrie` environment per request (~580 ms cold setup on `%llguidance`). Full automatic `response_format.json_schema` routing into LLGuidance with per-model cached `TokEnv` lives in `lokalbot-inferd` (PR #660).
