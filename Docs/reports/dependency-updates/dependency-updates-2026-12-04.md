# Dependency updates (2026-12-04)

| Priority | Component | Update | Scope |
| --- | --- | --- | --- |
| Medium | [llama.cpp](https://github.com/ggml-org/llama.cpp/releases/tag/v1.1.1) | `v1.1.0` (`b12774`) to `v1.1.1` (`b12977`) | macOS, Linux, Windows runtimes |

Moves from `v1.1.0` (`b12774`) to the tagged `v1.1.1` (`b12977`) release, 203 commits ahead of `v1.1.0`. Upstream adds Qwen4-35B-A3B, MiniCPM5 MoE, Apertus v1.5 text, clef-omni, and Amazon-FMR/Ergo support, updates `ggml` from `1.1.1` to `1.2.0`, and includes core/server fixes (shared SWA cell reuse, KV cache rotation node budgeting, checkpoint replay at temperature 0, multi-origin CORS handling, and Jinja/chat parser updates).

The macOS dylibs keep major version 1 (`lib*.1.dylib`). Linux and Windows clients fetch the new `b12977` archives automatically on update.

## llama.cpp v1.1.1

The annotated tag `v1.1.1` (`731c011799cf4944c5655e333ff055c5b6a29902`) points to commit `1579b02545274244eb159d204218d8dfab37baf0`, which is also build tag `b12977` (published in `v1.1.1`'s `nightly-tag.txt`). macOS builds the `v1.1.1` source archive with build number `12977`, so `llama-server --version` reports `1.1.1 (build 12977, commit v1.1.1)`. Linux and Windows download the `b12977` release assets.

| Field | Value |
| --- | --- |
| macOS archive | `https://github.com/ggml-org/llama.cpp/archive/refs/tags/v1.1.1.tar.gz` |
| macOS archive SHA-256 | `fc070bab744397dba8bff7caf1b14346ff6305418da6a456ac5b74e293e4ed7b` |
| `ubuntu-x64` | 23,770,604 bytes, `59087e9af2e630a53bc41949c297b69a34d8c2b5aa6b60e1aa1fe11804d0a76b` |
| `ubuntu-vulkan-x64` | 36,505,403 bytes, `0c594d3959fc30b3bec61f7a6a488552bc78d97f3793ebd9e96400a4c168381a` |
| `ubuntu-cuda-13.5-x64` | 233,670,050 bytes, `2681e4e0c6ce86cd6ff90130b830a8afbeeb8da66ecb31003c22fd9b3e12b043` |
| `ubuntu-cuda-13.5-x64` libraries | 444,080,262 bytes, `3be25df1d65371c4d7bba014ed12b8c4f2fcc557c3df2202b781503b6b876ba2` |
| `ubuntu-cuda-12.8-x64` | 229,754,183 bytes, `894a5a682bf6dd95782b2f3225da8eb042ec99dc1d934b0d6d8ac1088a2b9ef9` |
| `ubuntu-cuda-12.8-x64` libraries | 594,373,580 bytes, `55bdcd57443b431f9397a7256dc9d292ceb9b001e452405be0d72662bc948964` |
| `win-cpu-x64` | 25,598,865 bytes, `1c61e1b217253870cd32b1f8b066c8d9873776b30a3f26720f33468361dd78f8` |
| `win-vulkan-x64` | 38,599,391 bytes, `7eb25d19b6279242eadcd6bca45a1ffb2660b7de7fe074014ae6e2dc739c511f` |
| `win-cuda-13.5-x64` | 234,761,095 bytes, `9498ee96fc0f1864422d0d9cc82edb0d5e604e3dc1b4dc80560d356a5d623a6e` |
| `win-cuda-13.5-x64` libraries | unchanged, `c2bf4cc202bfbaaa7a0b75f5082457c3811326947bb216059b72839d844e9cba` |
| `win-cuda-12.4-x64` | 375,547,503 bytes, `0a95aeee1a1289fb88b982f40885d9a404a5d924d127c8f8b75e6242a24a9591` |
| `win-cuda-12.4-x64` libraries | unchanged, `8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6` |

All 12 pinned sizes and digests were verified against GitHub's `b12977` release API. Asset names, CUDA toolkits (13.5 and 12.8 on Linux; 13.5 and 12.4 on Windows), and the release workflow's CUDA architecture lists did not change. The Windows CUDA runtime library archives are unchanged.

Upstream changes checked by diffing `v1.1.0` and `v1.1.1`:

- **Public C headers:** `include/llama.h` and `include/llama-cpp.h` are unchanged. The `llama_batch_ext_*` rename in `#33305` is inside `src/llama-ext.h` (internal decision-model staging API) and does not affect `LlamaCotypingRuntime.swift`. `ggml` moved from `1.1.1` to `1.2.0` (`libggml*.1.dylib` major version unchanged).
- **Server flags:** Every CLI flag passed by the macOS, Linux, and Windows apps is present in `llama-server --help`. `common/arg.cpp` only records `--json-schema` in `params.sampling.json_schema` and clears it when `--grammar` is given.
- **Server endpoints and CORS:** `tools/server/server.cpp` adds `/tools/tasks*` routes, which return HTTP 403 unless server tools are enabled (LokalBot never enables them). `tools/server/server-http.cpp` fixes comma-separated `--cors-origins` lists and changes web UI `Cross-Origin-Embedder-Policy` from `require-corp` to `credentialless`; API-key auth behavior is unchanged.
- **Structured output and reasoning:** `tools/server/server-common.cpp` rejects combining `response_format`/`json_schema` with `tools` (neither app sends both together) and accepts `reasoning_effort: "off"` alongside `"none"`.
- **Logging and license:** `common/log.h` and `LICENSE` are unchanged.

## Checks

- **macOS (Apple Silicon):** `Scripts/build/fetch-llama.sh` built `v1.1.1` in 38.4 s (`version: 1.1.1 (build 12977, commit v1.1.1)`) and passed layout, macOS 15.0 deployment target, `@loader_path` rpath, and receipt checks. The app and `LokalBotTests` built cleanly against it in 77.5 s with zero warnings in `LlamaCotypingRuntime`, `LlamaServer`, or `LlamaCore`. `python3 -m unittest discover -s Scripts/tests` (313/313), `swiftlint lint --strict --quiet`, `Scripts/ci/comment-ratchet.py --check` (0 comment lines), and the model-free runtime unit test classes `LlamaCoreSmokeTests`, `LlamaServerTests`, `LlamaServerIsolationTests`, `RuntimeAssetSafetyTests`, and `CotypingEngineSelectorTests` (46 executed, 1 opt-in skipped, 0 failed) all passed. No models were loaded on the MacBook, so `FileMediaEmbedderReferenceTests` and real-model cotyping tests were not run locally (run `FileMediaEmbedderReferenceTests` on a hosted macOS runner before merging to confirm `FileMediaEmbedder.vectorVersion`).
- **Linux (Ubuntu 24.04, Ryzen 7 9700X CPU):** `cargo fmt --all --check`, `cargo clippy -p lokalbot-ai --all-targets --locked -- -D warnings`, and `cargo test -p lokalbot-ai --lib runtime:: --locked` (46/46) passed. All five `e2e_runtime` tests passed sequentially in 78 s against `b12977` (`version: 1.1.1-dev (build 12977, commit 1579b0254)`): Automatic fell back to CPU, `an_update_replaces_the_runtime_an_older_version_installed` replaced an older `b11669` install, and chat, JSON schema, streaming, embeddings, notes, day digest, ask, dictation, and drafting all passed with Qwen3.5 0.8B and EmbeddingGemma 2.
- **b12774 vs b12977 side by side (Linux CPU, Qwen3.5 0.8B and EmbeddingGemma 2):** greedy chat, streaming, JSON schema output, tool call name and arguments, thinking enabled, `reasoning_effort: "none"`, `/completion` with `n_probs: 3` (content and top-3 token IDs), multilingual `/tokenize` (Serbian Latin, Serbian Cyrillic, accented Latin, CJK), auth (`/health` 200 without key, `/v1/models` 401 without key), and verbosity-4 log hygiene (prompt marker absent from logs) matched across both builds. Text embedding cosine similarity between `b12774` and `b12977` was `1.0` across all four inputs (minimum `0.9999999999999976`).
- **Windows (Radeon RX 6600 XT):** `cargo test -p lokalbot-ai --lib runtime:: --locked` passed (38/38). `installs_runtime_downloads_models_and_answers` (`LOKALBOT_E2E_RUNTIME_ONLY=1`) installed and verified `llama-b12977-bin-win-vulkan-x64.zip` in 2.3 s (`Vulkan`, `version: 1.1.1-dev (build 12977, commit 1579b0254)`), and `an_update_replaces_the_runtime_an_older_version_installed` passed in 2.0 s, replacing `b11669-win-vulkan-x64` with `b12977`.
