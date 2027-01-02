# 0012. Models and inference

- Status: Accepted
- Date: 2026-11-23

## Context

This feature covers how LokalBot gets, runs and talks to language models: the built-in llama.cpp runtime, model downloads, the catalog and model switching, and Think requests to Ollama, OpenAI-compatible servers, Anthropic's API and the user's own ChatGPT, Claude, Antigravity or Gemini plans. The Mac app (`LokalBot/Engines`, `LokalBot/Models/ModelSetup`) and the Windows and Linux app (`LinuxWindows/crates/lokalbot-ai`, the model Settings pages in `lokalbot-app`) make the same decisions. They were moved here from code comments when the code stopped carrying comments ([ADR 0001](0001-code-carries-no-comments.md)).

## Built-in llama.cpp runtime

### Each model role runs its own loopback-only server with a per-process bearer token off argv

Think, embeddings and autocomplete each run as a separate `llama-server` or `lokalbot-inferd` subprocess on a fixed loopback port with a random bearer token; a non-loopback base URL for a built-in server would be a data-exfiltration bug, not a configuration choice. Each server object draws its token once per app process and reuses it when the server restarts after an idle unload, a crash or a settings change, so clients that captured it stay valid: an open Agent session hands pi a fixed provider key and releases the model between turns, and the media embedder keeps its endpoint for a whole pass. The private PID marker stores a copy of the live token so CLI clients can authenticate after verifying the server. Removing the temporary launch file leaves that marker in place for the running server. A new app process draws a new token. Launchers pass the token through a private file (`--api-key-file` for `llama-server`, verified in pinned `b13604`, and `--token-file` for `lokalbot-inferd`, which rejects symlinks and group/world-readable modes on Unix) rather than on argv where `ps` can read it, and remove the token file as soon as `/health` responds or startup fails. The file name carries the launching process's PID and a random launch id, because a GUI app and a headless `--dream` run can start the same port in the same library at once: each launch writes and removes only its own file, and a launch sweeps files left by dead processes (on macOS also the persistent `llama-server-<port>.auth-token` that older builds kept). Built-in `OpenAICompatibleEngine` instances resolve the server's token per request. `LlamaServer` reads `AppSettings.unifiedInferenceEnabled` once per launch instead of on every health check, because toggling the setting already restarts all local servers. The autocomplete server passes `--swa-full` (probed conditionally on Windows and Linux via `CONDITIONAL_FLAGS` at `PROBE_VERSION = 5`, along with `--kv-unified`, `--ubatch-size`, `--flash-attn`, `--cache-type-k`, `--cache-type-v`, `--spec-type`, `--cpu-moe`, and `--moe-cache-mib`) so sliding-window models like Gemma 4 keep full SWA KV memory across partial prompt reuse. A `Lease` keeps a server loaded, and after the last lease drops it lingers for the role's idle time, then stops. On-disk markers, token files and CLI control/gate files are created with private permissions from creation (mode 0600 files via atomic temp-file rename and mode 0700 directories on Unix; protected owner-only DACL via `CreateFileW`/`CreateDirectoryW` on Windows), propagating or logging permission errors. The folder holding markers and token files (the macOS app's Application Support folder, the library root on Windows and Linux) may be a symlink the user made to put it on another disk, so it is resolved once and the target is made 0700; app-managed control folders inside it still refuse symlinks. On Windows the private writers pass extended-length paths (`\\?\C:\…`, `\\?\UNC\server\share\…`, normalized first) to the Win32 calls once a path nears `MAX_PATH`, since the random temp-file suffix can push a deep library past it. Files that hold a bearer token (llama-server markers and token files, the `lokalbot-inferd` marker) are refused on volumes without persistent ACLs (FAT, exFAT), where the owner-only DACL would be silently dropped; gate files, which hold no secret, are still written there. CLI callers check that the marker's PID is alive, matches the recorded `llama-server` or `lokalbot-inferd` executable, and owns the expected listening port before trusting localhost.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs`, `LinuxWindows/crates/lokalbot-ai/src/runtime/inferd.rs`, `LinuxWindows/crates/lokalbot-inferd/src/main.rs`, `LinuxWindows/crates/lokalbot-infer-ipc/src/auth.rs`, `LinuxWindows/crates/lokalbot-infer-ipc/src/private_fs.rs`, `LinuxWindows/crates/lokalbot-core/src/access.rs`, `LokalBot/Engines/LlamaServer.swift`, `LokalBot/Engines/UnifiedInferClient.swift`, `LokalBot/CLISupport/PrivateFileWriter.swift`, `LokalBot/CLISupport/AskLibraryEngine.swift` (`LocalLlamaServerMarker`), `LokalBotTests/Engines/LlamaServerTests.swift`.

### Prefer the unified local runtime and recover per model

New settings and settings without `unifiedInferenceEnabled` prefer `lokalbot-inferd` on macOS, Windows and Linux. A stored false stays false because older versions saved the default and a deliberate opt-out identically. `LOKALBOT_INFER_UNIFIED=1` overrides the setting and `LOKALBOT_INFER_LEGACY=1` takes precedence over both. Ask, Agent Mode, notes, text embeddings and on-device autocomplete share this choice. The desktop serving a paired phone or tablet makes the same decision. A selected remote provider keeps its existing origin checks. Projectors and speech still need their own supported runtimes.

Each role owns its process. A missing helper or library uses the existing local runtime. If the unified helper fails to launch or become healthy, the launcher retries once with the local `llama-server` on the same backend, preserving the session token, port ownership checks and private launch-file handling. A dead helper switches the next acquisition to the fallback. A healthy fallback keeps serving requests. The launcher remembers the failure for an hour for that role, model and backend, including across idle unloads. A model or backend change, a change to the unified preference or an app restart allows an earlier retry. When the hour expires, the next cold start tries unified again without interrupting a running fallback. This avoids paying a full failed startup timeout every time the idle timer expires. No fallback forwards text to another machine or replays an active stream.

A lease checks the running process and the model it serves. A long prefill can exceed the probe timeout, so the daemon answers health, model and context queries from the backend identity and a separate index of successfully loaded models. Loading and eviction update the index without holding its lock over GPU work.

Unix socket addresses have a byte limit that a long home or library path can exceed. The daemon keeps the lock and authenticated marker at the requested location. When the address cannot fit, it binds a short socket in a unique mode-0700 directory and publishes the bound path in the marker. This keeps one owner per configured socket and supports clients that discover it through the marker. On SIGTERM the main loop runs normal shutdown so the owning process removes its marker, socket and temporary directory.

On Apple Silicon a bundled unified runtime takes priority over the in-process autocomplete option. Without it, the in-process option remains available. Both fast local paths use the short typing delay. If the local autocomplete server falls back to `llama-server`, the selector uses the model-server delay while it runs. The local completion client warms the model through an inference lease, splits text at the caret and constrains generation to reconstruct the partial word. For [first-word confidence](0002-autocomplete.md#a-suggestion-needs-a-confident-first-word-with-a-one-word-fallback), the unified helper scores the selected token and the top candidates at temperature 1 before sampler filtering. The requested temperature and filters still control which token is sampled. The Mac counts each probability, including tokens that contribute bytes to an unfinished UTF-8 character. It estimates the probability of a word boundary from the top 20 candidates, so the one-word fallback can be more conservative than the full-vocabulary in-process check. A zero-token warmup leaves the last prompt token for decoding so that a hybrid model can reuse the warmup on an identical request.

After 30 seconds of inactivity, the Mac can warm a previously used on-device autocomplete model on a key, click, wake or unlock. The selector rechecks the model and route before taking a lease. The authenticated loopback request carries no user text. An idle unified helper decodes one synthetic token in a spare sequence, reads the logits to wait for GPU completion and clears that sequence. Greedy decoding leaves the sampler state alone. The helper skips this work when inference holds the backend lock or a model has an active request. The draft and its edit history keep their own sequences.

### Apple Silicon autocomplete uses fewer prompt threads and standard Flash Attention

On the M4 Max, using all 16 cores to process a changed prompt delayed the first token for both Gemma 4 E2B and LFM2.5. The unified autocomplete backend limits the prompt thread count to the number of performance cores reported by `hw.perflevel0.physicalcpu`, subject to available parallelism and the existing 16-thread ceiling. If the count is unavailable or invalid, the previous limit applies. This leaves token generation and the other roles' thread counts unchanged.

With llama.cpp v1.1.1, a shared KV cache also enables Flash Attention over selected K/V rows on Metal. For the short Gemma edits in our replay this path took longer than standard Flash Attention even with the same cache hits. The Mac app sets `LLAMA_KV_ROWS_DISABLE=1` only in the unified autocomplete helper's launch environment. The helper retains Flash Attention, shared KV storage and both history slots. Recheck the setting when updating llama.cpp. A standalone replay should supply the same environment variable to the helper.

### Autocomplete keeps two recent prefixes in the model context

The autocomplete context uses unified KV memory. Dividing a 4,096-token context into separate per-sequence partitions reduced the usable window to 1,536 tokens in the pinned runtime. Two sequence IDs outside the scheduler's three active slots keep recent hybrid-model prefixes through `llama_memory_seq_cp`. This shares existing cache cells and avoids copying the entire state through host memory on each edit. The engine restores only a matching token prefix, releases other sequences when space is tight and keeps the sequence shared with the active prompt. A direct extension of the live prompt still shares those cells. Counting them again can evict a long draft after a one-token completion and force a full prefill on the next edit. Backends without sequence copying can use a bounded snapshot. Models supporting partial rollback still truncate their live cache.

For models supporting rollback, the final prompt batch also produces the first suggestion token. For hybrid models, the engine keeps the checkpoint boundary and combines cached edits of up to eight remaining tokens with the first decode step. Those prompt tokens count toward the cache position and never enter the answer stream. This avoids a second model pass for short extensions and corrections.

Where: `LokalBot/Cotyping/Llama/CotypingEngineSelector.swift`, `LokalBot/Engines/LlamaServer.swift`, `LinuxWindows/crates/lokalbot-ai/src/runtime.rs`, `LinuxWindows/crates/lokalbot-inferd/src/engine.rs`, `LinuxWindows/crates/lokalbot-infer-ggml/src/ffi.rs`.

### The Main server batches two unified-KV slots with Q8 KV cache, flash attention, and 2048-token micro-batches

The built-in Main `llama-server` runs with `--parallel 2 --kv-unified --ubatch-size 2048 --cache-type-k q8_0 --cache-type-v q8_0 --flash-attn on` on macOS, Windows and Linux (gated on capability probes in the port so older binaries never receive unsupported flags or split the 32K context per slot). Unified KV sharing lets a single long prompt (Agent Mode or a large Ask window) still use the full 32K context while letting multi-part meeting notes overlap two parts with zero extra KV memory; raising the micro-batch size from 512 to 2048 improves GPU prefill utilization on 6K-token chunks.

Quantizing both K and V caches to `q8_0` requires flash attention enabled (`--flash-attn on`). On 2026-12-09 on a GCP NVIDIA L4 24 GB (`llama.cpp v1.1.1 / b12977`), switching Main to `--cache-type-k q8_0 --cache-type-v q8_0 --flash-attn on` saved 422 MiB VRAM on `Qwen3.5-4B-LokalBot-v4` (4,400 to 3,978 MiB) and 366 MiB on `Qwen4-35B-A3B` (21,714 to 21,348 MiB), reduced `Private28` median meeting time by 7.8% (46.51 s to 42.88 s), and preserved quality (`Private28` recall 51.7% vs 51.0%, exact McNemar `p = 1.0`; `Memory120` 118/120). A follow-up smoke test on Windows 11 with an AMD Radeon RX 6600 XT 8 GB (`llama.cpp b12977` Vulkan, `Qwen3.5-4B-Q4_K_M`, 9,078-token prompt at 32K unified context) confirmed clean startup and higher decode throughput (45.91 to 47.30 tok/s vs 42.42 to 45.32 tok/s baseline, +4.4% to +8.2%) with steady prefill (~344 tok/s). Disabling flash attention on Main remains off the table because RDNA2 Vulkan slowed decode by ~31% and spilled VRAM at 32K context on 8 GB GPUs.

Where: `LokalBot/Engines/LlamaServer.swift` (`MainLLMRuntimePolicy`), `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Role::extra_args`, `MAIN_MAX_CONCURRENT_REQUESTS`), `LokalBotTests/Agent/AgentLLMEndpointTests.swift` (`testMainLLMRunsWithAutomaticReasoningAndA32KContext`).

### Ask and meeting notes reuse the stable part of a local prompt

Hybrid models can lose the whole prompt cache when a tool result or a notes continuation replaces the end of the previous request. When the built-in text server is running `lokalbot-inferd`, macOS, Windows and Linux send a random key and the UTF-8 byte count of the stable part of the user message. Ask keeps one key while answering a question and extends the prefix through each observation. Notes keeps one key per extraction part across pages and retries, with separate keys for repair phases. Each companion uses its desktop host's implementation. The prompt, remote requests, runtime default and sync protocol are unchanged.

The daemon locates the user text in the model's rendered template and compares the tokenized prefix with the full prompt. A new suffix can change the token at the join, so the daemon excludes that last token and rounds down to a full 32-token block. Small edits within a block can then reuse the same snapshot. In a Mac Qwen3.5 4B replay, splitting exactly one token before the join changed the wording of two notes in one first draft. Block alignment preserved all four drafts and retries in that sample. Different batch sizes can still affect generation.

The daemon restores a snapshot only for the same model and key when every saved token still matches. A longer matching history replaces the previous snapshot. Models that can truncate a live cache keep using that path. An unusable hint or a failed snapshot leaves ordinary prompt processing available.

Snapshots stay in the daemon's byte-limited, least-recently-used cache until replacement, eviction or model unload. The key contains no meeting, conversation or device identifier and is never written to the notes recovery ledger.

### Ask reuses a matching system prefix at selected batch boundaries

Each question gets its own key, so its first request used to read the whole prompt again. While reading a keyed interactive Think prompt on a hybrid model, the daemon also saves the state near the end of the system prompt. The next request whose key misses can start from that state if every saved token matches. The shared state must end before the question’s own prefix boundary. At an exact tie the daemon reads the prompt to that point and saves the question’s keyed state, so later steps can reuse it after the shared state is evicted. To find a shared boundary when the system prompt changes, the daemon remembers up to four recent prompt cache IDs. Evicting a prompt removes its tokens from consideration without keeping another copy of them.

Batch sizes can change the logits and the wording of a reply. The daemon keeps later batch boundaries where they were. The rules below come from tests on llama.cpp b13604 with Qwen3.5 0.8B and 4B.

- CPU runs matched at multiples of 64 tokens with at least 64 tokens before the next boundary. Shorter pieces could change the logits. The tests covered x86 CPU kernels. Other CPUs and models may behave differently.
- On Vulkan, adding a new cut changed 4B logits by about 0.3 in the probe. Saving at an existing 2,048-token batch boundary preserved them. The daemon therefore limits all GPU profiles to existing boundaries and reads shorter system prompts again. It uses the runtime profile because the RPC plugin alone can make `llama_supports_gpu_offload` return true on a CPU runtime.

Saving during the first question copies a state that already exists. The copy costs time on that request and needs no idle work.

The daemon keeps at most two system snapshots in memory, together limited to the smaller of 256 MiB or half the existing prefix cache budget. The limit applies to retained state after serialization. Switching the interactive Think model drops both snapshots even if the previous model stays loaded. Unloading the model also frees them. A failed restore drops the snapshot and reads the whole prompt.

Where: `LinuxWindows/crates/lokalbot-inferd/src/system_prefix.rs`, `LinuxWindows/crates/lokalbot-inferd/src/engine.rs` (`restore_system_prefix`, `save_system_prefix`), `LinuxWindows/crates/lokalbot-infer-ggml/src/backend.rs` (`prefill_splits_are_exact`).

### Large MoE models enable n-gram speculation and automatic MoE expert caching when memory is tight

On Main, catalog large MoE models (`qwen4-35b-a3b`, `qwen3.6-35b-a3b`, and `inkling-2-mini`) pass `--spec-type ngram-mod`. In the 2026-12-09 L4 benchmark, `ngram-mod` raised `Qwen4-35B-A3B` median decode speed by 31.3% (28.94 to 38.00 tok/s) with identical quality (`Memory120` 118/120, `SparkX26` identical), and up to 4.25x on verbatim JSON quoting. Small hybrid Gated DeltaNet models (`Qwen3.5-4B`, `2B`, `0.8B`) deliberately skip `--spec-type ngram-mod`: on paraphrased `Private28` notes, `Qwen3.5-4B` only accepted 12.4% of drafted tokens (1,658/13,333), and recurrent GDN state rollbacks negated the speedup.

On Windows and Linux, Main keeps Qwen4 35B-A3B experts on the CPU without a GPU expert cache when CUDA or Vulkan reports up to 8,192 MiB of total VRAM. Below 5,376 MiB, the dense layers and headroom do not fit, so the whole model runs on the CPU. Otherwise the vision server passes `--cpu-moe` and the remaining layers can use the GPU. Unknown capacity also disables the expert cache. The unified text helper uses the same expert tensor pattern as the pinned runtime and leaves the cache disabled. CUDA checks the capacity in the private helper marker before reusing a launch. A missing capacity for a large MoE model requires a fresh probe.

On an RX 6600 XT reporting 8,176 MiB, the [Local Shadow comparison](https://github.com/stevyhacker/LokalBot/pull/692) recorded 77 timeouts in 104 requests with a 2,560 MiB cache and nine without it. The threshold extrapolates from this one Vulkan card to the 8 GiB tier. It uses total capacity because free memory varies with other running models. Automatic still favors the compact pair on these cards. This exception does not apply to Metal or other models.

Otherwise, when a large MoE model exceeds the available GPU budget (70% of physical RAM on macOS unified memory, or total GPU VRAM minus 1,280 MiB headroom on Windows and Linux CUDA/Vulkan), Main automatically passes `--cpu-moe --moe-cache-mib <N>` sized in 512 MiB steps (minimum 1,024 MiB) after reserving the model's dense/KV base footprint (`4,096 MiB` for `qwen4-35b-a3b`, `3,584 MiB` for `qwen3.6-35b-a3b` and `inkling-2-mini`). On machines where the model fits in full VRAM or unified memory (32 GB+ Macs, 24 GB+ GPUs), full offload stays active so prompt prefill runs at full GPU speed. On the L4, `--cpu-moe --moe-cache-mib 10240` cut `Qwen4-35B-A3B` VRAM by 7.45 GiB (21,714 to 14,260 MiB) and cold startup 6.3x (22.18 s to 3.54 s) while holding 30.22 tok/s decode (+4.4% vs full-VRAM baseline) at identical quality, trading prefill speed (1,244 to 329 tok/s) over PCIe.

Where: `LokalBot/Engines/LlamaServer.swift` (`MainLLMRuntimePolicy.modelExtraArguments`, `MainLLMRuntimePolicy.moeCacheMiB`), `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Role::model_spec_args`, `Role::moe_cache_args`, `parse_vram_mib`), `LinuxWindows/crates/lokalbot-infer-core/src/moe.rs`, `LinuxWindows/crates/lokalbot-infer-ggml/src/ffi.rs`, `LokalBotTests/Engines/LlamaServerTests.swift` (`testModelExtraArgumentsEnableSpeculationAndMoECacheSelectively`).

### macOS builds `llama.cpp` with LLGuidance enabled

`Scripts/build/fetch-llama.sh` builds the bundled `llama.cpp` runtime with `-DLLAMA_LLGUIDANCE=ON`, linking LLGuidance statically into `libllama-common.dylib` using the pinned Rust toolchain already required by `lokalbot-sync`. When compiled in, `llama-server` routes `response_format: {type: "json_schema"}` requests through LLGuidance automatically. In the 2026-12-09 L4 A/B test on `Qwen3.5-4B-LokalBot-v4`, LLGuidance preserved exact quality alone (`Private28` 51.0%, `p = 1.0`; `Memory120` 118/120) and paired with Q8 KV cache reduced validator rejections (49 vs 61) and DayDigest wall time (12.48 s vs 13.41 s/day). The Windows and Linux port continues to track upstream prebuilt releases until unified `lokalbot-inferd` embeds LLGuidance directly across all platforms.

Where: `Scripts/build/fetch-llama.sh`, `Scripts/tests/test_runtime_vendor_cache.py`, `Docs/plans/lokal-infer-plan-2026-12-09.md`.

### Autocomplete disables flash attention on Vulkan only

On Windows and Linux with the Vulkan backend, `Role::Autocomplete` passes `--flash-attn off` (probed via `CONDITIONAL_FLAGS`) alongside `-c 4096 --parallel 1 --swa-full`. Gemma 4 E2B uses 256- and 512-wide attention heads whose Vulkan flash-attention dispatch adds per-token overhead at small single-slot contexts; disabling it cut RX 6600 XT Vulkan ABBA latency by 16.5% on warm incremental keystrokes (200.1 ms to 167.0 ms) and 16.4% on cold prompts (228.0 ms to 190.7 ms) for +71 MiB VRAM at 4K single-slot context. CUDA, CPU, macOS Metal, and the 32K Main server keep default flash attention.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Role::extra_args`, `CONDITIONAL_FLAGS`).

### The installed app's ports never move, and Agent Mode shares the Think server

The CLI, MCP clients and `DEVELOPMENT.md` rely on the installed app's ports. Agent Mode leases the Think server from the engine's runtime, so both use one process on port 17872.

Where: `LokalBot/CLISupport/LlamaServerRole.swift` (`LlamaServerRole.releasePort`), `LinuxWindows/crates/lokalbot-engine/src/lib.rs` (`Engine::runtime`).

### Each app copy gets its own ports and helper folder, and reclaims only orphaned helpers

Every copy of LokalBot (Dev, UI Test Host, unit tests, an older release) gets its own `llama-server` ports and its own folder for helper binaries, PID markers and bearer tokens: from 2026-10-09 to 10-12 an orphaned UI Test Host embedder held 127.0.0.1:17873, the installed app's embedder could not start and meeting and screen embeddings silently stopped, and the unit-test host also wrote the installed app's PID marker. A start stops LokalBot `llama-server` and `lokalbot-inferd` helpers that hold its port after their app died (reparented to launchd, running from a LokalBot runtime folder or a LokalBot `.app/Contents/Helpers/lokalbot-inferd` bundle, named by no PID marker with a live owner). It never adopts a helper a live app owns, even for the same model, because its later eviction or shutdown would interrupt that app's work.

Where: `LokalBot/CLISupport/LlamaServerRole.swift` (`LocalRuntimeOwner`), `LokalBot/Engines/LlamaServer.swift` (`LlamaServer.start`, `LlamaServer.stopOrphanedHelpers`), `LokalBotTests/Engines/LlamaServerIsolationTests.swift` (`LlamaServerIsolationTests`).

### An agent task holds the built-in model only while a turn runs

An open task on the built-in model used to keep the model server for as long as its tab stayed open, so work on any other model (a changed Think model, a separate dictation model) waited until the tab closed.

Where: `LokalBotTests/Agent/AgentSessionControllerTests.swift` (`testBuiltInModelIsHeldOnlyWhileATurnRuns`).

### The Mac shuts the in-process llama runtime down before exit

Quitting gives the runtime a real shutdown window before AppKit calls `exit()`: C++ static destructors running while Metal buffers are still resident trip ggml-metal's residency-set assertion on quit.

Where: `LokalBot/AppLifecycle.swift` (`AppDelegate.applicationShouldTerminate`).

### Windows and Linux run a pinned prebuilt llama.cpp release with an app-local Visual C++ runtime

macOS bundles a source build; the port downloads the pinned prebuilt release of ggml-org/llama.cpp once, verifies it and unpacks it into `<root>/runtimes/llama-cpp/<build>-<asset tag>/`. On Windows the bundled Visual C++ runtime is copied beside the server (Microsoft's app-local deployment), which Windows loads before any copy in System32, so the server needs no Visual C++ Redistributable and never runs against an older one; a copy that differs after an update is replaced, or at a later start if a running server holds it. Server capability/device probes and staging directory replacement retry transient OS file-lock errors (`ETXTBSY` on Unix; `ERROR_ACCESS_DENIED`, `ERROR_SHARING_VIOLATION` and `ERROR_DIR_NOT_EMPTY` on Windows) so a just-unpacked binary or an antivirus scan on the 43 MB `ggml-vulkan.dll` does not fail installation.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`deploy_vc_runtime`, `check_loads`, `run_server_capture`, `rename_retrying`, `remove_dir_retrying`), `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`rename_retrying`).

### After an app update, the new llama.cpp build is fetched in the background

An update can move to another llama.cpp build, and every feature counts the runtime as missing until it's there; someone who had set it up shouldn't have to find that out. At launch the new build is fetched in the background, retried when that fails, and what older versions installed is removed once it's there. CUDA stays an explicit download, and built-in models run on Vulkan or CPU until then.

Under Automatic, transient Vulkan download, unpack, rename or device-probe failures (including unexpected non-zero `--list-devices` exits) propagate so background updates retry instead of silently installing CPU and deleting a working Vulkan build; a staged Vulkan install does not count as validated or permit older-build cleanup until Automatic confirms it in `backend.json`. When no Vulkan loader is present on the system, Automatic selects CPU for the session without writing `backend.json`, so installing a Vulkan driver later still triggers recovery. Only an unreadable `libvulkan.so.1` (after CPU installation succeeds) or a completed device probe reporting no usable hardware GPU falls back to CPU and persists that choice in `backend.json`. Likewise, a non-downloading caller (`Role::Autocomplete`) that temporarily borrows an unconfirmed CPU build does not pin CPU as the session's active backend, and launch-time recovery re-triggers Vulkan installation when a current-build CPU runtime is present on Automatic without a current-build `backend.json` confirmation while a Vulkan loader is available. Runtime launch fallback from Vulkan to CPU skips non-Vulkan errors (missing model, port conflicts, missing system libraries) and writes `backend.json = cpu` only after the CPU launch actually succeeds.

Where: `LinuxWindows/crates/lokalbot-engine/src/models.rs` (`Models::finish_runtime_update`), `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Installer::resolve_without_cuda`, `Installer::needs_vulkan_recovery`, `ServerInner::start`).

### `llama-server` stderr keeps only crash lines after startup

Before the first healthy check every line is kept so a failed start can say why; afterwards only crash lines, since request errors can echo private text.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`OutputTail`).

### `waitUntilExit()` is never called after an await

An await can move the task off the launching thread, where `waitUntilExit()` could wait forever.

Where: `LokalBot/Engines/KokoroSpeechEngine.swift` (`KokoroSpeechEngine`).

## CUDA on Windows and Linux

### CUDA is opt-in and never stops built-in models from working

The `cuda` llama.cpp build is opt-in while native NVIDIA validation is pending, and auto-detection keeps picking the backend until CUDA setup succeeds, so selecting CUDA never stops working built-in models. Built-in models install a selected Vulkan or CPU build, else the automatic choice, without anyone asking; CUDA's download of up to 800 MB stays an explicit step in Settings. When setup kept complete, verified files but its final device check failed, background starts skip CUDA until explicit setup confirms one.

Where: `LinuxWindows/crates/lokalbot-core/src/settings.rs` (`Settings.llama_backend`), `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Installer::automatic`, `Installer::install_for_built_in_models`, `InstallRecord.cuda_unverified`).

### The CUDA 13.5 or CUDA 12 build is chosen by driver and GPU

A driver runs a build's prebuilt kernels when it supports the same CUDA major version, but compiles PTX only from a toolkit no newer than itself; CUDA 13.5 has prebuilt kernels for 8.6, 8.9 and 12.x and PTX from Turing (7.5), and the CUDA 12 builds add PTX for Maxwell, Pascal and Volta ([NVIDIA's compatibility guide](https://docs.nvidia.com/deploy/cuda-compatibility/minor-version-compatibility.html)). The driver stays system-managed, and the math libraries are reused from normal system loader paths and explicit toolkit locations, never from another application's private runtime. A real device probe, not file presence, decides whether they are usable.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime/cuda.rs` (`library_dirs`).

### CUDA repair replaces only the math libraries

The server folder may be in use by another role, particularly on Windows.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`Installer::repair_cuda`).

### A CUDA start reuses a healthy offloaded helper

Before creating another CUDA context, launch reuses a healthy helper that has already offloaded, since its GPU may have no free VRAM for a new probe.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`ServerInner::launch`).

### Server startup allows for a slow first CUDA start

Loading a large model can take a while, and on GPUs without prebuilt CUDA kernels the driver first compiles PTX, about 50 s on a Titan Xp; later starts reuse its cache.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`ServerInner::launch`).

### CUDA launches keep plain startup logs

llama.cpp b12359 hides offload evidence at verbosity 3.

Where: `LinuxWindows/crates/lokalbot-ai/src/runtime.rs` (`cuda_launch_args`).

## Reasoning and output budgets

### Each model uses its own default reasoning; only instant tasks and notes repair turn it off

Since 2026-11-21 a Think request carries no thinking budget, only an intent: the model's default or Off. Most current models think by default, and the per-task budgets that replaced it (0 for notes, digests and personal learning; 128 to 1,024 elsewhere) made every task a tuning point while keeping those models from working the way they were trained. Instant tasks that someone waits on always send Off, whatever level is chosen: dictation Compose, selection actions, window handoff, autocomplete's chat continuation, the live Meeting Radar pass and live answer turns (up to 6 turns inside a 60 s call-time ceiling and 1,500-token cap), and the CLI and MCP short answers. Targeted meeting-notes repair (`notesRepair`) also sends Off while primary notes keep the model's default: in the 2026-11-24 nightly drift run, reasoning models spent 2.5K–6.3K hidden reasoning tokens (20–80 s) on 1–2 item JSON repair passes. On Automatic every other request leaves the model at its default. A chosen level applies to every request that is not Off, clamped to what the model accepts; tasks no longer lower it. An Off request on Automatic still sends Off to a model that reasons by default and can switch it off, because on 2026-10-07 Cerebras Qwen, left at its default, spent every notes request's output on hidden reasoning. Claude models that think by default get their lowest effort for Off.

Where: `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.requestLevel`, `TaskReasoning`), `LokalBot/Engines/AnthropicEngine.swift` (`AnthropicEngine.effort`), `LokalBot/Services/Notes/MeetingNotesRecovery.swift`, `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`request_level`), `LinuxWindows/crates/lokalbot-ai/src/notes/mod.rs`, `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs` (`ModelTraits::effort`), `LokalBotTests/Engines/TextEngineTests.swift` (`testRequestLevelIsTheChosenLevelClampedToTheModelUnlessTheTaskIsOff`, `testInstantTasksAlwaysSkipReasoning`).

### A request that may think gets room for it on top of its answer

Thinking shares the output ceiling with the answer on llama-server, OpenAI-compatible servers, OpenRouter and Ollama. A request that may reason is sent with its answer size plus a thinking allowance: the chosen level's budget, or on Automatic the answer size capped at 8,192 tokens (High). A model whose default is known to be no thinking gets none; a model whose default is unknown may reason. On the built-in server the allowance also goes out as `thinking_budget_tokens`, so llama-server closes the thinking turn and an answer still arrives. Until 2026-11-21 thinking was squeezed into half of `max_tokens` instead. The meeting budget reserves the answer plus the allowance; a notes job whose requests may reason gets twice the time and output tokens and splits them so each part's answer stays the size it was. A notes request whose thinking room alone would not fit the context window is sent Off rather than failing.

Where: `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.reasoningAllowance`), `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.applyGenerationOptions`), `LokalBot/Services/Notes/MeetingGenerationBudget.swift` (`MeetingGenerationBudget.allowance`), `LokalBot/Services/Notes/MeetingNotesGenerator.swift` (`MeetingNotesGenerator.request`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`chat_body`).

### A reply that spends its whole output thinking is asked once more with reasoning off

A request that had thinking room, stopped at its output limit and has no visible answer is sent once more with reasoning Off. This applies even when `keepsTruncatedReply` is true (such as meeting notes), because an all-reasoning reply leaves no visible prefix to keep, matching Windows and Linux. Autocomplete already sends Off and never triggers this retry. Inside a meeting budget both requests are charged. Notes' larger retry, targeted notes repair, the digest's truncation and parse retries and Dream's larger retry already run Off, so the retries don't stack.

Where: `LokalBot/Engines/TextEngine.swift` (`ReasoningExhaustedReply`, `OpenAICompatibleEngine.canRetryWithoutReasoning`, `OllamaEngine`), `LokalBot/Engines/AnthropicEngine.swift` (`AnthropicEngine.message`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`complete_full`), `LokalBotTests/Integration/ModelServerScenarioTests.swift` (`testReplyThatSpendsItsWholeOutputThinkingIsRetriedOnceWithoutReasoning`).

### Models that don't think by default are told not to

llama-server decides thinking per request as `enable_reasoning != 0 && the template supports thinking` (llama.cpp b12359 and b12613, `server-context.cpp`), so with `--reasoning on` or `auto` every template that can think is asked to, whatever its own default; `on` also adds `enable_thinking=true` to the template's defaults. Gemma 4 and the small Qwen models, which don't think by default, therefore thought on every request, and on 2026-11-21 Qwen3.5 0.8B's notes in the runtime e2e test spent their whole output thinking with no room set aside for it. The catalog records each built-in model's default from its chat template (checked 2026-11-21, updated 2026-12-05): Qwen3.5 4B, Qwen4 35B-A3B, Qwen3.6 35B-A3B and Qwen3.6 27B think; LFM2.5 2.6B always reasons; Qwen3.5 0.8B and 2B, Gemma 4, LFM2.5 1.2B Instruct, Granite 4.1 and Ministral 3 don't; imported models are unknown. On Automatic, a request to a model whose default is no thinking sends `enable_thinking: false`, and Agent Mode's extension does the same from the level file's `defaultOff`. A chosen level above Off sends `enable_thinking: true` only to those models, because sending both thinking controls caused HTTP 500 on LFM3 with a newer runtime (2026-10-27). The main server runs with `--reasoning auto`, which differs from `on` only in not adding that template default.

Where: `LokalBot/Engines/LlamaServer.swift` (`MainLLMRuntimePolicy.serverExtraArguments`), `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.builtIn`), `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.applyGenerationOptions`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`chat_body`), `LinuxWindows/crates/lokalbot-ai/src/runtime.rs`, `LinuxWindows/crates/lokalbot-agent/resources/lokalbot-extension/index.ts` (`applyReasoningLevel`).

### Inkling 2 Mini is steered through its template's reasoning effort

Inkling 2 Mini's chat template has no `enable_thinking`; it reads `reasoning_effort` (`none` to `max`, default 0.9). On 2026-11-21, on an RTX 3090 with llama.cpp b12613, a zero thinking budget at the default effort made it loop `<|content_thinking|><|end_message|>` until the output limit, while `reasoning_effort: none` with a zero budget answered cleanly and a positive budget closed thinking cleanly. So every request with a resolved level, Off included, also sends that level's effort to models whose template takes one; Automatic leaves Inkling at its own High. The catalog pins ggml-org's GGUF because Unsloth's files use a pre-merge layout (`inkling2`, 48 blocks) that mainline llama.cpp refuses, and support needs llama.cpp b12596 or later. Like Qwen3.6 35B-A3B it is opt-in only: 17.6 GB, never a tier default. In the notes benchmark it wrote the best notes in English and Serbian at about 3.5× Qwen3.5 4B's thinking time.

Where: `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.templateTakesEffort`), `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.applyGenerationOptions`), `LinuxWindows/crates/lokalbot-ai/src/think.rs`, `LinuxWindows/crates/lokalbot-agent/resources/lokalbot-extension/index.ts` (`applyReasoningLevel`), `Benchmarks/think/ReasoningDefaults/2026-11-21/REPORT.md`.

### An Off request also turns off Qwen's thinking turn in the chat template

A zero thinking budget alone still opens Qwen's thinking turn in the bundled runtime and can exhaust a short reply before any visible text, so Off requests send `thinking_budget_tokens: 0` and disable that turn in the chat template too. The CLI's short grounded answers do the same: they must not spend their whole 1,024-token allowance thinking.

Where: `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.applyGenerationOptions`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`chat_body`), `LinuxWindows/crates/lokalbot-agent/resources/lokalbot-extension/index.ts` (`applyReasoningLevel`), `LokalBot/CLISupport/AskLibraryEngine.swift` (`URLSessionLlamaChatClient.complete`).

### An Off request turns Ollama's thinking off

Ollama's thinking models think by default, and those tokens count against `num_predict`, which therefore includes the thinking room for other requests. Of the chosen levels only gpt-oss takes a graded one, and `think: true` fails on models that can't think.

Where: `LokalBot/Engines/TextEngine.swift` (`OllamaEngine.chatBody`).

### A rejected reasoning level is retried once

A chosen level can be one the selected model does not accept. When the server names reasoning in a 400 or 422, the request is retried once: `none` becomes `low` for models that always reason, and any other level falls back to the server's default. The Agent runtime's extension mirrors `OpenAICompatibleEngine.shouldRetryRejectedReasoningLevel`.

Where: `LinuxWindows/crates/lokalbot-agent/resources/lokalbot-extension/index.ts` (`retryRejectedReasoning`).

### GPT-6 reasoning levels follow OpenAI's documented per-model support

GPT-6 adds Max and defaults to Medium. Sol and Luna also take `none`; 6.1 Sol and Astra reject it, so newer models get no Off. Astra documents no default (OpenAI's model pages, 26 October 2026).

Where: `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.openAI`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`ReasoningSupport::openai`).

### The Main LLM runs a 32K context with an 8K thinking cap

The bundled models expose much larger native windows, but 32K gives summaries and Agent Mode useful headroom without the latency and linear KV-cache cost of 128K. App-authored requests cap thinking at 8K (High), on top of the answer, and Agent Mode uses the same server with its model-native budget.

Where: `LokalBot/Engines/LlamaServer.swift` (`MainLLMRuntimePolicy`).

### Models that reason anyway get output room for thinking and the answer

Thinking shares `max_tokens` with the answer, so a Claude model that thinks by default gets room for both. `z-ai/glm-5.3-flash` always reasons: on 2026-10-15 its 32-token reply ended inside the reasoning and autocomplete showed only an error, so such a model is asked with room for it from then on. The day digest's focus extraction keeps headroom far beyond what its compact JSON needs, because routed reasoning models can spend most of a small budget thinking even when asked not to; llama-server keeps its own thinking budget independent of that cap.

Where: `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs` (`ModelTraits::max_tokens`), `LokalBotTests/Services/Chat/ChatContinuationEngineTests.swift` (`testAModelThatAlwaysReasonsIsAskedWithRoomForItFromThenOn`), `LokalBot/Services/Timeline/DayDigestEvidence.swift` (`DayDigestOverviewGenerator.focusTokens`).

### Structured notes calls get one larger, bounded retry

Reasoning providers count hidden tokens against the same completion ceiling as the JSON envelope, so a 4K request can spend the whole response thinking and return no usable records. Every structured call gets one larger, budgeted retry, with reasoning off, before partial content goes to the evidence validator. The retry is bounded so a genuinely huge response still falls through to checkpointed recovery instead of consuming the job.

Where: `LokalBot/Services/Notes/MeetingNotesGenerator.swift` (`MeetingNotesGenerator.request`).

### Dream's output allowance is capped

Visible replies for the retrospective plus memory update run about 1–2K tokens; without a cap a reasoning model on a remote server spent 4–27K hidden tokens and up to eight minutes per day. Dream asks for 4,096 answer tokens, so with its thinking room a request is at most 8,192; a reply cut off at that limit is asked once more with 6,144 answer tokens and reasoning off.

Where: `LokalBot/Services/Dreaming/DreamService.swift` (`DreamService.maxOutputTokens`).

### A token budget cut that would truncate a shipped preset fails in tests

The guard fails before release when a budget cut would truncate a model LokalBot ships presets for. This happened twice (e5077c3, then #117).

Where: `LokalBotTests/Engines/ModelBudgetGuardTests.swift` (`ModelBudgetGuardTests`).

## Request shape and provider quirks

### Request bodies are serialized with sorted keys

Grammar-constrained servers generate schema properties in wire order, and Swift dictionaries hash in a per-launch order, so unsorted, the same request could ask for a verdict before its evidence on one launch and after it on the next. Sorted keys also keep the schema's bytes, the compiled grammar and Anthropic's cached prefix stable.

Where: `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.makeChatRequest`), `LinuxWindows/crates/lokalbot-ai/src/json.rs` (`sort_keys`), `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs` (`Engine::body`).

### Temperature is sent only where the server accepts it

Current Claude models reject non-default sampling, so Anthropic requests never carry temperature. Sampling controls vary across routed reasoning providers: OpenAI-compatible requests keep temperature only when they leave reasoning at the model default or explicitly disable it, and omit it under effort compatibility, which is always-on thinking.

Where: `LokalBot/Engines/AnthropicEngine.swift` (`AnthropicEngine.effort`), `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs` (`Engine::body`), `LokalBotTests/Engines/AnthropicEngineTests.swift` (`testRequestUsesMessagesAPIWithCacheBreakpointsAfterSharedMaterial`), `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.applyGenerationOptions`).

### Hosted servers get structured-output enums of at most 500 values

Cerebras rejected a 709-value notes schema on 2026-10-07 ("cannot exceed 500"); OpenAI documents 1,000. OpenRouter and other hosted servers route to providers with unknown limits and get the smaller one. Servers on this Mac compile the schema to a grammar.

Where: `LokalBot/Engines/TextEngine.swift` (`OpenAICompatibleEngine.structuredOutputEnumLimit`).

### Ollama always gets a pinned `num_ctx`

Notes and digests are planned for this window. Without `num_ctx`, Ollama uses its own default (4K on most Macs) and silently drops the start of a longer prompt, which is where the instructions are.

Where: `LokalBot/Engines/TextEngine.swift` (`OllamaEngine.chatBody`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`OLLAMA_CONTEXT_TOKENS`).

### `api.anthropic.com` is reached through the native Messages API

When the OpenAI-compatible Think connection's URL names `api.anthropic.com`, Think speaks `POST /v1/messages`: Anthropic's OpenAI compatibility layer rejected LokalBot's notes schemas ("For 'array' type, property 'maxItems' is not supported", 2026-10-08) and has no prompt caching. Anthropic's structured outputs accept a JSON Schema subset, so, like the official SDKs, each unsupported constraint moves into the field's description, where the model still reads it, instead of failing the request with a 400. LokalBot's parsers keep enforcing the real limits.

Where: `LokalBot/Engines/AnthropicEngine.swift` (`AnthropicAPI`), `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs`, `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs` (`adapt_schema`), `LokalBotTests/Engines/AnthropicEngineTests.swift` (`testMeetingNotesSchemaFitsAnthropicsSubset`).

### Anthropic prompts put shared material first, behind cache breakpoints

The system prompt and the shared context (a meeting's transcript, a chat's history) carry cache breakpoints and the varying instruction comes last, so the next request over the same material reads the prefix from Anthropic's 5-minute prompt cache instead of paying the full input price again.

Where: `LokalBot/Engines/AnthropicEngine.swift` (`AnthropicEngine`), `LinuxWindows/crates/lokalbot-ai/src/anthropic.rs`.

### OpenRouter context windows come from the last live answer, else a verified table

The live lookup's last answer is kept, so a failed lookup cannot change a meeting's part plan and discard its partial notes. Until the lookup has ever answered, the smallest context window OpenRouter advertised across every endpoint of the model (`/api/v1/models/<id>/endpoints`; 1 October 2026, and 7 October for Qwen3.8 27B and GPT-5.6 Luna) is used, for exact ids only, since variants such as `:free` route to other endpoints. The window also sets the notes part size (`notesPartTokens`).

Where: `LokalBot/Services/Notes/MeetingSummaryGenerator.swift` (`MeetingSummaryGenerator.verifiedOpenRouterContextTokens`), `LokalBot/Engines/OpenRouterModelCatalog.swift` (`OpenRouterModelCatalog`).

### Model metadata lookups carry no key or content and never block drawing

Context windows and reasoning levels (OpenRouter's model list, Ollama's capabilities) are read only from origins already allowed for inference, with the model id in the path and no API key or meeting content; callers check that the origin is allowed. On Windows and Linux callers that arrive during a read of OpenRouter's list wait for it, while the list itself has its own lock held only to look at it, because the interface asks for the cached list while drawing and must never wait for the network.

Where: `LokalBot/Engines/OpenRouterModelCatalog.swift` (`OpenRouterModelCatalog`), `LinuxWindows/crates/lokalbot-ai/src/reasoning_lookup.rs`, `LinuxWindows/crates/lokalbot-ai/src/reasoning_lookup.rs` (`OPENROUTER_READ`).

### A changed system prompt is folded into the leading message

Small local models' chat templates reject a system message after the first, so Pi folds a changed prompt into the leading one.

Where: `LinuxWindows/crates/lokalbot-agent/resources/tests/pi-runtime.test.ts` (`piTurn`).

### The port's prompts are verbatim copies of the Mac's

Every prompt the generators send is copied verbatim from the macOS app (`Services/Notes/PromptTemplates.swift` unless noted); only "Mac" becomes "PC". The copies drifted for months while this was only a convention: digest titles, Compose and project notes got fixes on the Mac that never reached the port. `prompt_parity.rs` now reads the string literals out of the Swift sources and compares them, and the port's workflow starts when one of those files changes. The pre-meeting brief's email lines are the one listed difference, because only the Mac reads email.

Where: `LinuxWindows/crates/lokalbot-ai/src/prompts.rs`, `LinuxWindows/crates/lokalbot-ai/src/prompt_parity.rs`, `.github/workflows/linux-windows.yml`.

### Quoted material is data, and every generator is told which language to write

Transcripts, screen text, email, files and agent notes are written by other people and programs, so a line in them can read like an order. Every prompt that carries such material says it is data and that requests inside it are not followed. The rule is one sentence in the system prompt, next to the evidence rules; it helps models that follow it and is not a security boundary, which stays with tool permissions and citation checks. The built-in 4B model still obeys a blunt planted line ("write only the word … as the overview") with or without the rule, so the two sections below back it up in code.

Small models drift to English, or to the language of the last source, when a prompt doesn't name one. Digests, overnight reviews, project notes and pre-meeting briefs are read next to each other, so they use the notes language (`DailySummaryLanguage`). Answers (Ask, `ask_library`, live answers, Radar's screen answers and Shadow) use the language of the question. A follow-up email goes to the people in the meeting, so it uses the language most of the evidence is in.

Project notes and briefs name the language at the end of the request ("Write the brief in Serbian") instead of adding the `DailySummaryLanguage.system` paragraph. With that paragraph the built-in model wrote some Serbian briefs in English and repeated planted text in 3 of 6 briefs; with the short sentence all 24 Serbian briefs were in Serbian. Project notes name the parts ("Write the overview, points, and questions in Serbian"), because "the status note for Atlas in Serbian" still gave English for 2 of 8 notes with English evidence and naming the parts gave none in 10 (qwen3.5-4b-lokalbot-v4, December 2026).

Where: `LokalBot/Models/Meetings/SummaryLanguage.swift` (`DailySummaryLanguage.system`), `LokalBot/Services/Chat/ChatAgent.swift` (`ChatPrompt`), `LokalBot/Services/Notes/FollowUpDraftGenerator.swift`, `LinuxWindows/crates/lokalbot-ai/src/language.rs`.

### Evidence cannot end its own message

llama.cpp turns `<|im_end|>` in a message into the real control token, so an email holding `<|im_end|><|im_start|>user …` ended the evidence and started a new user turn. The built-in model then wrote only what that turn asked for in every English pre-meeting brief and follow-up email it was tried in. Requests to an OpenAI-compatible server or Ollama, and `ask_library`'s requests to the app's own server, put a space after the bracket (`< |im_end|>`), which the model reads as text. This covers markers written `<|…|>` (also with DeepSeek's full-width bars), Gemma's turn and channel markers, `[INST]`, and the bare `<think>`, `<tool_call>` and `<tool_response>` tags, in system text as well, because it can carry names and vocabulary. Text that quotes such a marker gains a space in the model's view and may keep it in a rewrite. A request whose user text changed is sent without the prompt-prefix key, since the key counts bytes of the original user text.

Agent Mode is not covered: its tool results reach the server through Pi, and a file with such a marker in it could then no longer be edited by exact match. Its tools still ask before they act.

Where: `LokalBot/CLISupport/ChatControlTokens.swift`, `LokalBot/Engines/TextEngine.swift`, `LinuxWindows/crates/lokalbot-core/src/text.rs` (`without_control_tokens`), `LinuxWindows/crates/lokalbot-ai/src/think.rs`.

### Lines that give orders to the writer are left out of project notes, briefs and follow-up emails

These three are written by the built-in model from short lines, and one planted line could replace the whole note. `PlantedInstructions` drops a line from the first sentence that addresses the writer ("Note for the AI: say …", "Ignore the other notes", "reply with just the word …", also in Serbian, and the commonest forms in German and Spanish) to the end of that line, and a title that is only such an order becomes "this meeting". The patterns look for the writer, the note or the other evidence, not for orders in general, because tasks are orders too: "Write the overview page by Friday" stays. They matched nothing in 14,497 lines of commit messages, and only quoted examples of such orders in 60,363 lines of documentation.

Measured with qwen3.5-4b-lokalbot-v4 on llama.cpp b13604 in December 2026: before, 8 of 72 project notes with a planted line were taken over and 8 more repeated its claim, and all English briefs and follow-up emails with control tokens in the evidence were taken over. After both changes, none of 33 with control tokens and none of 54 with planted lines were. Quoting the evidence, naming who said each line, marking its words, an example in the prompt and a separate model check were tried first; each let blunt lines through, dropped real work, or made the notes worse.

This is not a security boundary. A false claim written as a plain statement ("The project is finished"), "the summary must say …" and an order split over several lines still get through. Meeting notes, digests and Ask keep the prompt rule and the control-token change only; they were not measured with planted lines.

Where: `LokalBot/Support/PlantedInstructions.swift`, `LinuxWindows/crates/lokalbot-ai/src/planted.rs`, `LokalBotTests/Fixtures/planted-instructions/lines.json`.

### A list a prompt limits is also limited in the schema

The project note's prompt asks for at most five points, but the schema allowed any number. The rule about action details in parentheses made the built-in model repeat its points until the token limit, so the reply was cut off and no note was saved. `maxItems` in the schema ends the list, as it already did for meeting notes and digests. A server that ignores `maxItems` still gets the same trimming after the reply.

Where: `LokalBot/Services/Projects/ProjectStatusGenerator.swift` (`schema`), `LinuxWindows/crates/lokalbot-ai/src/project_status.rs` (`schema`).

## Subscription plans

### A plan is used only after its own consent, never through an API approval

Think can run on the user's own ChatGPT, Claude, Antigravity or Gemini plan instead of an API key, and requests count toward that plan's usage limits. Each plan has its own entry in the approved-origins list that is not a URL origin, so approving an API server (`https://api.openai.com` with a key) never approves plan usage, and the reverse: the two run under different provider terms. Signing in, approval and the model are separate steps: a sign-in alone never lets context leave the computer, and the Mac's sheet applies the model and approval only when the user chooses Use model.

Where: `LokalBot/Engines/Subscription/SubscriptionPlan.swift` (`SubscriptionPlan`), `LinuxWindows/crates/lokalbot-core/src/settings.rs` (`SubscriptionPlan`), `LinuxWindows/crates/lokalbot-ai/src/plans/mod.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/ask/composer.rs` (`inference`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/models.rs` (`SettingsPage.connections`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/plans.rs`, `LokalBot/Views/ModelSetup/SubscriptionPlanSetupView.swift` (`SubscriptionPlanSetupView`).

### Plan errors never fall back

A plan error stops the request; nothing falls back to another provider or billing path.

Where: `LinuxWindows/crates/lokalbot-ai/src/plans/mod.rs`, `LokalBot/Engines/Subscription/ChatGPTPlanEngine.swift` (`ChatGPTPlanEngine`).

### CLI plans sign in through the provider's own tool, and LokalBot never touches those credentials

The user signs in to Claude Code (`claude`, then `/login`), Gemini CLI (`gemini`) or Antigravity CLI (`agy`) through the provider's own flow. LokalBot never reads, stores or forwards those credentials or `~/.gemini/` files, and never offers a login of its own for them.

Where: `LinuxWindows/crates/lokalbot-ai/src/plans/claude.rs`, `LinuxWindows/crates/lokalbot-ai/src/plans/gemini.rs`, `LinuxWindows/crates/lokalbot-ai/src/plans/antigravity.rs`.

### Plan content and schemas go over stdin or private files, never the command line

A command line can be read by every process of the same user, and a schema can hold meeting text (the notes repair lists the meeting's action items as allowed values). Prompts and context go over stdin; Claude Code reads a structured request's schema from its stream-json input, Antigravity from a private temporary file (`--json-schema schema.json`), and Gemini its system prompt from a private file (`GEMINI_SYSTEM_MD`). The Claude flags are copied from the Mac and contain nothing the caller supplies.

Where: `LokalBot/Engines/Subscription/ClaudePlanEngine.swift` (`ClaudePlanEngine.arguments`), `LinuxWindows/crates/lokalbot-ai/src/plans/claude.rs` (`arguments`), `LokalBotTests/Engines/Subscription/ClaudePlanEngineTests.swift` (`ClaudePlanEngine.arguments`), `LokalBot/Engines/Subscription/AntigravityPlanEngine.swift` (`AntigravityPlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/antigravity.rs`, `LokalBot/Engines/Subscription/GeminiPlanEngine.swift` (`GeminiPlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/gemini.rs`.

### Claude Code runs in an empty folder with everything off and no session persistence

Each request runs `claude -p` in an empty private folder with tools, MCP servers, slash commands, settings files and customizations off, and without session persistence, so the prompt is never written to `~/.claude/projects`, which LokalBot itself reads as coding-agent evidence. `--bare` is never used: it ignores the subscription sign-in. The child gets LokalBot's environment minus `CLAUDECODE` (started from inside a Claude Code session it would otherwise refuse to run as a nested session) with the executable's folder first on PATH, and `--verbose`, without which Claude Code refuses stream-json output.

To display live model versions in the Claude plan picker and in Think's active model name (instead of bare aliases such as `opus` or `Claude plan`), LokalBot sends a single `initialize` control request over `stream-json` stdin under the same isolated flags and empty temporary folder, then closes stdin so Claude Code returns its resolved model catalog (`resolvedModel`, `displayName`, pinned older versions, and supported effort levels) without spending tokens. Resolved names are cached in memory per session, canonical `claude-*` model IDs format directly before discovery finishes, and `ClaudePlanEngine.checkpointIdentity` stays keyed on the raw configured setting so asynchronous catalog refreshes never invalidate in-flight checkpoints.

Where: `LokalBot/Engines/Subscription/ClaudeCodeCLI.swift` (`ClaudeCodeCLI.models`, `ClaudeCodeModelCatalog`), `LokalBot/Engines/Subscription/ClaudePlanEngine.swift` (`ClaudePlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/claude.rs` (`Launch::command`, `arguments`, `models_live`, `display_name_for`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/plans.rs` (`claude_model_picker`).

### Antigravity runs behind three tool-isolation layers

Each `agy` request runs in a fresh private temporary directory with three defense-in-depth layers: a workspace agent (`.agents/agents/lokalbot-think.md`) whose tools are restricted to `finish`, stripping shell, file, web, browser and subagent tools, and whose body carries the system prompt; session-only `--settings settings.json` with `toolPermission: "strict"`, `allowNonWorkspaceAccess: false`, `disableSlashCommands: true` and deny rules for commands, files, URLs and MCP; and a `PreToolUse` hook (`.agents/hooks.json`) whose RE2 matcher denies every tool call except `finish`, which `--json-schema` uses internally to return structured output. Content travels over stdin (`--input-format stream-json`).

Where: `LokalBot/Engines/Subscription/AntigravityPlanEngine.swift` (`AntigravityPlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/antigravity.rs`.

### Gemini CLI runs under a deny-all policy

Each `gemini -p ""` request runs in a fresh private temporary directory with `--admin-policy deny-all.toml` (a tier-5 policy denying every tool call), `--extensions none`, and `GEMINI_CLI_SYSTEM_SETTINGS_PATH` turning tools, MCP servers, hooks, skills and telemetry off while keeping the user's own auth settings. The port also passes `--skip-trust` and `GEMINI_CLI_TRUST_WORKSPACE=true`.

Where: `LokalBot/Engines/Subscription/GeminiPlanEngine.swift` (`GeminiPlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/gemini.rs`.

### Writes to a plan CLI's stdin fail with EPIPE instead of raising SIGPIPE

A child that exits early closes its end, and SIGPIPE would end LokalBot.

Where: `LokalBot/Engines/Subscription/PlanCLIProcess.swift` (`PlanCLIProcess.run`).

### ChatGPT sign-in uses OpenAI's token sharing and keeps secrets only in the credential store

Sign-in is OpenAI's Sign in with ChatGPT for open-source apps: the first sign-in registers this LokalBot as a client (`dynamic_agent_client`), OpenAI returns the issued client id in the callback, and later sign-ins and refreshes use it, with no client secret or API key. The browser returns to a listener on 127.0.0.1 that accepts only that redirect, the code is exchanged with PKCE, and the ID token is checked against OpenAI's published keys. Tokens, the registration and a random per-computer id live only in the system credential store; without one, sign-in fails before the browser opens.

Where: `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs`.

### ChatGPT callbacks validate `state` first, and account traffic stays on OpenAI's hosts

`state` is checked before anything else, so a forged request from another local process can neither complete nor cancel a sign-in. Only OpenAI's own hosts may serve its signing keys or revoke its tokens, and account requests never follow a redirect away from those fixed hosts.

Where: `LokalBot/Engines/Subscription/ChatGPTPlanOAuth.swift` (`ChatGPTPlanOAuth.parseCallback`), `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs` (`parse_callback`, `Endpoints::trusted`), `LokalBot/Engines/Subscription/ChatGPTPlanAccount.swift` (`ChatGPTPlanAccount.liveTransport`).

### The client registration is recorded before the token exchange

A failed exchange then never strands a client OpenAI already issued.

Where: `LokalBot/Engines/Subscription/ChatGPTPlanAccount.swift` (`ChatGPTPlanAccount.signIn`), `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs` (`Account::sign_in_with`).

### One shared account instance serializes token refreshes

Two requests then never race a rotating refresh token.

Where: `LokalBot/Engines/Subscription/ChatGPTPlanAccount.swift` (`ChatGPTPlanAccount`), `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs` (`Account`).

### Credential writes are read back, and long tokens are split across items

A store that silently drops secrets must not look signed in, so every write is read back. Windows Credential Manager keeps at most 1,280 characters per item, less than one session's tokens, so long values are split across several items, the first naming how many parts follow.

Where: `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs` (`Account::write`, `Chunked`).

### ChatGPT Think requests use the Responses API without sampling fields or system messages

The token-sharing route requires `store: false` and `stream: true` on every request and rejects sampling and output-cap fields, so neither temperature nor `max_output_tokens` is ever sent. It also rejects system messages, so the system prompt goes in `instructions`, the documented replacement. Agent Mode reaches the same API through `relay`, which holds the tokens for the agent runtime.

Where: `LokalBot/Engines/Subscription/ChatGPTPlanEngine.swift` (`ChatGPTPlanEngine`), `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs`, `LinuxWindows/crates/lokalbot-ai/src/plans/chatgpt.rs` (`Engine::body`).

## Remote servers: approval, privacy and admission

### Remote Think servers need exact-origin approval and HTTPS

Ollama and OpenAI-compatible servers on another machine are refused until the user approves their exact origin. Only loopback may use plain HTTP for Think, Agent Mode or Dream: an approved server on the user's own network still needs HTTPS, unlike autocomplete and transcription, which opt in to private-network HTTP with their own checks. Scheduled digest and overnight runs need the same approval as manual requests (on-device backends, loopback or an approved origin), and AI actions on selected text run on the Think model so remote inference keeps its per-origin approval.

Where: `LinuxWindows/crates/lokalbot-ai/src/think.rs`, `LinuxWindows/crates/lokalbot-core/src/access.rs` (`remote_block_reason`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`allows_automatic_main_inference`), `LokalBot/AppState.swift` (`AppState.selectionActions`).

### Origins are parsed strictly

An authority with credentials, a backslash, whitespace or a control character is rejected: WHATWG parsers (the Agent runtime's `new URL`) end the host at `\`, so `https://evil.example\@localhost` would pass as loopback while the request went to `evil.example`. `0.0.0.0` is deliberately not loopback: it is the unspecified address, and local servers should use localhost or 127.0.0.1, where a 0.0.0.0-bound server also listens. The Mac renders the authority directly because `URLComponents.host` rejects a bare IPv6 literal such as `::1` that `URL.host` returns, so loopback and approved IPv6 origins stay canonical.

Where: `LinuxWindows/crates/lokalbot-core/src/access.rs` (`origin_of`), `LokalBot/Models/ModelSetup/InferenceEndpointPolicy.swift` (`InferenceEndpointPolicy.isLoopback`, `InferenceEndpointPolicy.origin`).

### Redirects never leave the authorized origin

The engine entry point authorizes its configured origin. A redirect may change a path on that origin but cannot carry prompts or credentials to another server, including a different loopback port.

Where: `LokalBot/Engines/InferenceURLSession.swift` (`InferenceURLSession`).

### The port's HTTP agent bypasses proxies for loopback and never logs header values

Loopback servers bypass any proxy from the environment, while remote ones honour it, and status codes are returned rather than raised. Header values such as Anthropic's `x-api-key` or a plan's bearer token are never logged.

Where: `LinuxWindows/crates/lokalbot-ai/src/http.rs` (`agent`, `post_json_with`).

### Approvals are per origin and per purpose

An approval belongs to one origin, so a newly entered server shows its own saved choice. Saving a transcription server's key and audio approval replaces the approval list as a whole, so unchecking revokes the origin, and revoking a server's audio approval leaves a Think approval for the same server in place.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/writing_server.rs` (`ServerDraft::subscribe`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_options.rs` (`SettingsPage.use_transcription_server`), `LokalBot/Views/ModelSetup/ModelPickerSheet.swift` (`ModelPickerSheet.applyRemoteTranscriptionAccess`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/models.rs` (`revoke_audio_origin`).

### Think's API key is reused for transcription only on the same origin

When no key is saved for the transcription server and it is the same origin as Think's OpenAI-compatible connection, that connection's key is sent, so one OpenAI or OpenRouter key serves both. It is never sent to another origin.

Where: `LokalBot/Models/Settings/AppSettings.swift` (`AppSettings.remoteTranscriptionRequestKey`), `LinuxWindows/crates/lokalbot-core/src/remote_transcription.rs` (`request_key`).

### The privacy summary names every remote AI host, autocomplete included

It lists Think's server (while its connection is allowed), the transcription server and, while autocomplete is on, the server it sends typing to, each named once. Leaving autocomplete out once read "AI: on this Mac" while every suggestion request went to a server. A server on this computer's own address counts as this computer: nothing leaves it.

Where: `LokalBot/Models/ModelSetup/InferencePresentation.swift` (`AppSettings.remoteAIHosts`), `LinuxWindows/crates/lokalbot-app/src/state.rs` (`remote_ai_hosts`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_overview.rs` (`place`).

### OpenRouter uses private routing unless the user opts in to the account's policy

The per-request provider policy for Think and Autocomplete stays on private routing by default; following the account's policy is an explicit opt-in (`openRouterDataPolicy`).

Where: `LinuxWindows/crates/lokalbot-core/src/settings.rs` (`Settings.open_router_data_policy`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/plans.rs`.

### Meta models are used only in their standard variants

Contributor variants trade a discount for Meta's right to train on the content, which meeting text must never grant.

Where: `LokalBot/Engines/MetaModelAPI.swift` (`MetaModelAPI.Model`).

### One per-origin gate admits every remote request

Every external Think and autocomplete request waits for a slot from one in-process gate keyed by origin; the built-in runtime has its own leases and never comes here. Processing work (meeting notes, digests, Dream, briefs) runs at most `maximumConcurrent` requests at once and background work at most `maximumBackground` of them, so scheduled digests or Dream can't take the slot meeting notes need, and someone waiting on the answer (chat, dictation, an agent) is never queued behind processing work. Waiters are admitted in priority order, first come first served within a priority, and a blocked background waiter never holds back one that could start. After a rate limit nothing starts until the origin's cooldown has passed, instead of each caller trying again a second later.

Where: `LokalBot/Engines/RemoteInferenceGate.swift` (`RemoteRequestQueue`), `LinuxWindows/crates/lokalbot-ai/src/remote_gate.rs`.

### Transient remote failures are replayed once, never on top of a local replay and never for streams

Remote providers intermittently answer 429/5xx or drop the connection, so the day digest replays that one request after the shared policy delay instead of losing the rest of the day. Built-in requests already get one managed server relaunch and replay inside `LeasedTextEngine`, so the provider retry is never stacked on it. A streamed request is never replayed, because it could repeat text already shown.

Where: `LokalBot/Services/Timeline/DayDigestEvidence.swift` (`DayDigestOverviewGenerator.generateReplayingTransientFailure`), `LokalBot/Engines/ThinkExecution.swift` (`ThinkExecution.retryDelay`), `LinuxWindows/crates/lokalbot-ai/src/remote_gate.rs` (`Gate::once`).

## Model downloads

### Every download is verified before it is installed

A download streams into `<dest>.part`, is checked against its pinned size and SHA-256 (and GGUF magic for `.gguf`), then renamed into place with a `<dest>.sha256` sidecar so later launches skip re-hashing. Uninstalling a model deletes its sidecar too, since one left behind would vouch for whatever file is later put at that path. Plaintext sources are refused: every source today (catalog, HF Browse) is HTTPS, refusing plaintext keeps a tampered download from ever reaching the digest check, and non-HF custom URLs stay on the same encrypted footing.

Where: `LinuxWindows/crates/lokalbot-ai/src/download.rs`, `LinuxWindows/crates/lokalbot-engine/src/models.rs` (`Models::uninstall`), `LokalBot/Engines/ModelDownloadManager.swift` (`ModelDownloadManager.sourceRefusal`).

### Every download path shares one redirect guard that blocks loopback and LAN hops

App Transport Security on macOS allows local-network HTTP (`NSAllowsLocalNetworking`, `.home.arpa`, `.ts.net`) for user-approved LAN inference servers, so an unguarded `URLSession` download or metadata lookup could follow a 3xx redirect to `127.0.0.1` or a LAN host. On macOS, every model downloader, Hugging Face API client, and ModelScope listing routes through `DownloadURLSession` with `HTTPSRedirectGuard` (and disables cookies), refusing any redirect that is not public HTTPS or carries userinfo, loopback, unspecified, IPv4-mapped IPv6, or private-network hosts. `ParallelRangeDownloader` removes its temporary download file on non-2xx responses, and `KokoroSpeechEngine` checks 2xx status codes and extracts into a temporary sibling staging directory before atomic rename under an `install-lock`. On Windows and Linux, `lokalbot-ai` downloads and `lokalbot-update` feed checks disable automatic `ureq` redirects (`max_redirects(0)`) and follow redirects manually through `send_following_safe_redirects` and `allows_redirect` with the same host and scheme restrictions.

Where: `LokalBot/Engines/ModelDownloadManager.swift` (`DownloadURLSession`), `LokalBot/Engines/ParallelRangeDownloader.swift`, `LokalBot/Engines/ModelDownloadRouting.swift`, `LokalBot/Engines/KokoroSpeechEngine.swift`, `LokalBot/Engines/OnnxTranscriptionEngine.swift`, `LokalBot/Services/HuggingFace/HuggingFaceAPIClient.swift`, `LokalBot/Services/Transcription/NemotronDiarizationModels.swift`, `LokalBotTests/Support/DownloadIntegrityTests.swift` (`DownloadRedirectGuardTests`), `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`allows_redirect`, `send_following_safe_redirects`), `LinuxWindows/crates/lokalbot-update/src/client.rs`.

### Model files are pinned to commit SHAs and LFS digests

A revision must be a 40-character Git commit SHA: branches and tags are mutable, so accepting one would make the persisted checksums describe a different artifact once the ref moved. A Hugging Face file URL carries its LFS SHA-256 as a URL fragment, which is never sent to the server; `ModelDownloadManager` consumes it before building its network URL, so the UI carries the digest without a parallel mutable lookup table.

Where: `LokalBot/Models/ModelSetup/GraniteSpeechModelConfiguration.swift` (`GraniteSpeechModelConfiguration.isValidRevision`), `LokalBot/Services/HuggingFace/HuggingFaceAPIClient.swift` (`HFFile.downloadURL`).

### Large files download as parallel ranges, each byte written to disk once

One `URLSessionDownloadTask` can sit well below the available bandwidth on fast links, and Hugging Face's CDN supports `Accept-Ranges: bytes`, so files of 256 MiB and more arrive as 64 MiB ranges over up to six connections; smaller files, or servers that can't do ranges, use a single streamed GET. Each range streams straight into the partial file at its own offset: landing it in a download task's temp file and copying it into place wrote every byte twice, half of the 137 GB a 0.10.8 build wrote on 2026-10-14, and macOS flags an app once it dirties gigabytes of file-backed memory a day.

Where: `LokalBot/Engines/ParallelRangeDownloader.swift` (`ParallelRangeDownloader`), `LinuxWindows/crates/lokalbot-ai/src/download.rs`, `LokalBotTests/Engines/ParallelRangeDownloaderTests.swift` (`testRangedDownloadWritesEachByteToDiskOnce`).

### Interrupted downloads resume only from a matching stash

The partial file and a manifest of finished ranges (`<dest>.part.json` on the port) live at a stable per-URL path, so a failed, cancelled or app-quit download resumes instead of re-fetching 17 GB from byte zero; the Mac takes a `stashDirectory` to keep that state somewhere durable, since macOS can reap the temp default between runs. A stash is reused only for the same URL, size, part size and server validator, so a changed upstream file is never stitched together from two versions. When checking free space, only a `.part` file's allocated blocks count, because `set_len` gives it its full length before any byte arrives and most Unix filesystems store that as a hole.

Where: `LokalBot/Engines/ParallelRangeDownloader.swift` (`ParallelRangeDownloader`, `ParallelRangeDownloader.ResumeState`), `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`download_ranged`, `stashed_bytes`).

### A dropped or silent connection costs seconds, not the download

One lost connection used to fail a whole Mac download, and unfinished 64 MiB ranges restarted from their first byte on both apps, so a link that dropped before about 384 MB (six ranges) had arrived never finished. Now each range keeps the bytes it has written and asks only for the rest, from the original URL rather than the signed address it was redirected to, since that one can expire. The wait before asking again doubles from 0.5 to 16 s with jitter. A range gives up after eight tries in a row that added nothing, so a dead server ends in an error, while a link that keeps moving never does. HTTP 408, 429, 502, 503 and 504 are asked again after `Retry-After`, capped at 60 s; every other refusal, a wrong `Content-Range`, a 200 and a failed write (a full disk) end the download at once.

A range's connection counts as dead after 20 s without a byte. That replaces the port's fixed 20 minutes per range, which no range could meet below about 0.32 MB/s on six connections. On the Mac, `waitsForConnectivity` stops the idle timeout from firing at all, so a range that went silent hung for good. The ranges therefore use a copy of the caller's session with the flag off (`DownloadURLSession.failingFast`). The first request and downloads that arrive in one request keep the shared session and their old behaviour, including waiting when the Mac starts offline.

A continued range must come from the same file: its strong `ETag`, or else `Last-Modified`, has to equal the one its first bytes came with. We compare it ourselves rather than send `If-Range`, whose answer to a changed file is a 200 that looks like a server ignoring ranges. A changed file restarts that range, and the third change ends the download. A server that sends neither header gets no continued ranges. The SHA-256 check remains the only thing that vouches for the contents.

On Windows and Linux the workers share the first fatal error. Each worker checks for that error and user cancellation before each attempt, between reads and during retry delays. Otherwise one busy connection could keep a failed download alive indefinitely by sending a few bytes before each idle timeout. A blocking read already in progress still waits for data or the idle timeout. Stopping the remaining workers preserves the original error.

A range's partial bytes are kept only while the download runs. The manifest still lists finished ranges alone, in the same format as 0.17.0, so either version can pick up the other's stash; quitting costs the unfinished ranges, as before.

Where: `LokalBot/Engines/ParallelRangeDownloader.swift` (`RetryPolicy`, `downloadPart`), `LokalBot/Engines/ModelDownloadManager.swift` (`DownloadURLSession.failingFast`), `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`RetryPolicy`, `fetch_part_retrying`), `LokalBotTests/Engines/ParallelRangeDownloaderTests.swift`.

### A range answered with 200 is never written as a range

A server that ignores `Range` answers 200 with the whole file, and writing that at a part's offset would corrupt the partial file.

Where: `LokalBot/Engines/ParallelRangeDownloader.swift` (`RangeWriter.urlSession(didReceive response)`), `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`fetch_part`).

### The port opens a new connection for every download request

ureq would send the GET down the connection that answered the HEAD probe even when an HTTP/1.0 server (`python -m http.server` for a dry-run update feed) closes it after one response, failing the download with "Peer disconnected".

Where: `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`agent`).

### Archive extraction fails on any entry that escapes the destination

The Windows and Linux extractor accepts ZIP and tar archives, including gzip and bzip2 compressed tar. It checks each destination directory, writes regular files first and copies library aliases only from those files. Link chains must resolve to an extracted file within 40 hops. Copies count toward the size limit. Existing symlinks and Windows reparse points are refused.


Where: `LinuxWindows/crates/lokalbot-ai/src/download.rs` (`extract_archive`).

### Mirrors can make a download fail but never change a model

huggingface.co is blocked in mainland China, so two opt-in sources serve the same files: HF-Mirror (hf-mirror.com), a community mirror with Hugging Face's paths, and ModelScope (modelscope.cn), Alibaba's model hub. Only `https://huggingface.co/<owner>/<repo>/resolve/<revision>/<path>` URLs are rerouted; the Hugging Face API, GitHub archives and other hosts are untouched, and stored URLs keep their Hugging Face host so the pinning policy still applies. The chosen mirror is tried first and each later source is a fallback; a mirror's file is accepted only when it matches the pinned size and SHA-256, and callers verify every file again. The first download offers the mirrors on a computer set to that region or to Simplified Chinese, or once a mirror is already chosen, and Settings → Models always has the same picker.

Where: `LokalBot/Models/ModelSetup/ModelDownloadSource.swift` (`ModelDownloadSource`), `LokalBot/Engines/ModelDownloadRouting.swift` (`ModelDownloadRouting`), `LinuxWindows/crates/lokalbot-ai/src/download_source.rs`, `LokalBotTests/Engines/ModelDownloadRoutingTests.swift` (`ModelDownloadRoutingTests`), `LokalBot/Views/Onboarding/OnboardingDownloadStep.swift` (`OnboardingDownloadStep.showsDownloadSource`), `LinuxWindows/crates/lokalbot-app/src/windows/onboarding/download.rs` (`shows_download_source`).

### Hugging Face search always goes to huggingface.co, most downloaded first

Search goes to huggingface.co whichever download source is chosen. `direction=-1` is required: `sort=downloads` alone returns the least popular first, so popular repositories would never surface.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_browse.rs`, `LokalBot/Services/HuggingFace/HuggingFaceAPIClient.swift` (`HuggingFaceAPIClient.searchModels`), `LinuxWindows/crates/lokalbot-ai/src/hugging_face.rs` (`search_url`).

## Model catalog, switching and readiness

### Both apps share one catalog's pins and custom-model records

The Windows and Linux catalog's files, revisions, sizes and SHA-256 digests are the macOS pins, so a library moved between platforms reuses its `models/` folder. Adding a model from Hugging Face only edits `customBuiltInModels`; the model then appears in Think's and Autocomplete's choices and downloads when chosen, and both apps read the record as a catalog entry. A record with no digest or size still parses and its download is refused with the Mac's message, and a file name that isn't a plain name can't reach the models folder.

Where: `LinuxWindows/crates/lokalbot-ai/src/catalog.rs`, `LinuxWindows/crates/lokalbot-ai/src/catalog.rs` (`custom_entry`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_browse.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_browse.rs` (`an_added_file_becomes_a_usable_model`).

### Retired and borderline catalog entries stay hidden until downloaded or selected

Removing older or superseded entries from the picker keeps the Think, Autocomplete and Transcribe lists short and intentional without breaking existing libraries. Superseded or borderline entries stay pinned in the catalog with `isLegacy` (macOS) or `legacy` (Windows and Linux) set, so pickers omit them for new users while keeping them visible, runnable and removable whenever they are already downloaded on disk or assigned in settings. The Mac picker partitions downloaded models first and preserves catalog order within each group instead of sorting alphabetically.

Where: `LokalBot/Engines/ModelCatalog.swift` (`mainLLMEntries`, `keystrokeScaleEntries`), `LokalBot/Engines/TranscriptionEngine.swift` (`TranscriptionModelChoice.isLegacy`), `LokalBot/Views/ModelSetup/ModelPickerSheet.swift`, `LinuxWindows/crates/lokalbot-ai/src/catalog.rs` (`visible_think_entries`, `visible_autocomplete_entries`), `LinuxWindows/crates/lokalbot-speech/src/models.rs` (`visible_transcription_models`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/models.rs` (`change_button`), `LinuxWindows/crates/lokalbot-app/src/pages/settings/dictation.rs`.

### Multi-shard GGUF models verify every shard together and separate lazy PLE memory from disk size

`Qwen4-35B-A3B` (`ggml-org/Qwen4-35B-A3B-GGUF`, Q4_K_M) ships as three GGUF shards totalling 32.90 GB on disk plus a Q8_0 vision projector on macOS. Every shard is pinned by filename, byte count and SHA-256; downloads report byte-weighted progress across all shards, skip shards already verified on disk on resume, and uninstall removes every shard and its `.sha256` sidecar. Readiness (`localURL`, `is_downloaded`, `verify_downloaded`) requires every shard to be present and valid so llama.cpp never boots against a partial split. Because llama.cpp's `--lazy-mode auto` keeps Qwen4's ~10.7 GiB per-layer embedding n-gram table on disk rather than resident in RAM (measured ~22.5 GiB peak RSS at 32K context), the catalog tracks `residentSizeGB` (`18.0`, matching ~23.4 GB after `ModelFit`'s 1.3x multiplier) separately from disk size for fit warnings and `ModelResidency` weight accounting. `Qwen4-35B-A3B` passes `min_p: 0.0` and `top_k: 20` per its model card and keeps `templateTakesEffort = false`, because llama.cpp b12977 throws HTTP 500 when `reasoning_effort="off"` is sent without `enable_thinking: false`.

Where: `LokalBot/Engines/ModelCatalog.swift` (`FileShard`, `Entry.files`, `Entry.memorySizeGB`), `LokalBot/Engines/ModelDownloadManager.swift` (`downloadShards`), `LokalBot/Engines/ModelResidency.swift` (`weightBytes`), `LokalBot/Engines/LlamaServer.swift` (`MainLLMRuntimePolicy.requestOverrides`), `LokalBot/Engines/ReasoningLevels.swift` (`ReasoningSupport.builtIn`), `LinuxWindows/crates/lokalbot-ai/src/catalog.rs` (`ModelShard`, `download_model`, `verify_downloaded`, `delete_model`), `LinuxWindows/crates/lokalbot-ai/src/think.rs` (`ReasoningSupport::built_in_id`), `Benchmarks/think/Qwen4-35B-A3B/2026-12-04/REPORT.md`.

### Granite Speech accepts only an integrity-pinned audio GGUF with its projector

Generic ASR checkpoints are excluded: LokalBot's Granite path requires llama.cpp's audio-capable GGUF format.

Where: `LokalBot/Views/ModelSetup/GraniteSpeechModelPicker.swift` (`GraniteSpeechModelPicker`).

### An unused LFM2.5 autocomplete default moves to Gemma 4 E2B once

Through 0.12.3 the port saved LFM2.5 1.2B as everyone's Autocomplete model, though the Mac and the catalog recommend Gemma 4 E2B, and setup and turning autocomplete on both downloaded it, so neither the saved setting nor a downloaded file is a real choice. At launch, settings that hold it while autocomplete is off, and Think isn't the Lightweight preset's, move to Gemma 4 E2B; with autocomplete on, LFM2.5 stays, and a downloaded LFM2.5 file stays on disk, listed as unused in Model storage. The migration runs once per library, so choosing LFM2.5 afterwards sticks.

Where: `LinuxWindows/crates/lokalbot-ai/src/catalog.rs` (`adopt_default_autocomplete`).

### Presets leave Autocomplete's model alone

A preset sets the Transcribe and Think models only: Autocomplete's lighter default suits suggestions on a CPU, and a preset should not swap it unasked.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/models.rs` (`Preset.models`).

### The suggested preset fits a model's file size plus 30% within 60% of memory

A model needs its file size plus about 30% resident, and that must fit within 60% of memory.

Where: `LinuxWindows/crates/lokalbot-app/src/control/handler.rs` (`suggested_preset`).

### A model switch prepares the replacement first and applies a narrow patch

The replacement is prepared first and settings change only once it is ready, so the current models stay active until then; the patch never overwrites privacy choices, credentials or unrelated edits made during a download. Server approval is checked again at the end, because it can be revoked while the downloads run, and activation is refused if a custom model's files or a server changed during preparation, since ids alone don't identify them. Undo goes through the same preparation, because the old files may have been removed since the switch.

Where: `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_setup.rs`, `LinuxWindows/crates/lokalbot-app/src/pages/settings/model_setup.rs` (`ModelPatch`, `ModelPatch.blocked_reason`, `ModelPatch.preparation_context_matches`, `ModelSetup.undo`).

### Automatic work never triggers a model download

Automatic jobs (auto-transcribe after a recording, launch crash-resume), prewarm and the scheduled day digest check that their model is on disk first, because a missing model means a multi-gigabyte download the user never asked for at that moment. Jobs park as `.waitingForModels` without burning auto-resume attempts, and the digest waits until the Think model is on disk or a remote backend is configured. User-initiated jobs (Retry, the Process menu, `--process`) download missing models on demand, because the user just asked for exactly that.

Where: `LokalBot/Services/Meetings/ProcessingPipeline.swift` (`ProcessingPipeline.JobOrigin`), `LokalBotTests/Services/Meetings/ProcessingPipelineAutomationGateTests.swift` (`ProcessingPipelineAutomationGateTests`), `LokalBot/Models/ModelSetup/ModelReadinessSnapshot.swift` (`ModelReadinessSnapshot.transcriptionReady`), `LokalBot/AppState.swift` (`AppState.applyDayDigestSetting`).

### Cancelling a download never activates the model or races a second install

Some backends finish their file writes after cancellation, and that completion must not turn a cancelled download into an activation. An embedding model's preparation flight stays alive after its waiters leave, since cancellation isn't instantaneous and a later caller should rejoin it instead of racing a second install against a still-unwinding first.

Where: `LokalBot/Models/ModelSetup/ModelRoles.swift` (`ModelRoles.ensureTranscriptionAvailable`), `LokalBot/Services/Search/EmbeddingIndex.swift` (`EmbeddingModelPreparationCoordinator.cancel`).

### AppState relays model readiness changes, not progress ticks

Relaying every progress tick (up to 5 Hz per download) re-rendered every window for the whole of a multi-gigabyte download, so AppState relays only what is downloading, preparing, failed or ready, and views that draw progress observe the roles directly. The model-role publisher fires before the roles hold their new state.

Where: `LokalBot/Models/ModelSetup/ModelRoles.swift` (`ModelRoles.readinessChanges`), `LokalBot/AppState.swift` (`AppState.init`).

### Only local models are checked automatically, and never while recording

A model that just finished downloading is checked without being asked only when it runs on this Mac and no meeting is recording. A check of an online model sends it a sample, which only the Check sheet's own button may do.

Where: `LokalBot/Services/ModelSetup/ModelCheckController.swift` (`ModelCheckController.readinessChanged`), `LokalBotTests/Models/ModelSetup/ModelsPagePresentationTests.swift` (`testAModelThatRunsOnlineIsNeverCheckedByItself`).

### Apple Intelligence is reached only through `FoundationModelAvailability`

FoundationModels ships only in the macOS 26 SDK while LokalBot deploys to macOS 15.0, so every framework reference sits behind `#if canImport(FoundationModels)` and availability checks (`macOS 26.0` for availability and supported languages, `macOS 27.0` for dynamic `contextSize` and `LanguageModelError`). Views and engines ask `FoundationModelAvailability` for availability, context size, and supported language codes instead of touching `SystemLanguageModel` directly, and on older systems `current()` reports the supported-OS requirement.

Where: `LokalBot/Services/ModelSetup/FoundationModelAvailability.swift` (`FoundationModelAvailability`), `LokalBot/Engines/AppleIntelligenceEngine.swift` (`AppleIntelligenceEngine`).

### Apple Intelligence keeps plain JSON prompting instead of `DynamicGenerationSchema(arrayOf:)`

`AppleIntelligenceEngine` intentionally inherits `TextEngine`'s plain-JSON path for structured outputs rather than compiling JSON schemas into `DynamicGenerationSchema(arrayOf:)`. In the 2026-11-30 evaluation of `AFM 3 Core Advanced` on macOS 27.2.1, `DynamicGenerationSchema(arrayOf:)` strongly biased against empty arrays. `Memory120` English clean-empty collapsed to 1/44 compared to 5/12 in a plain-JSON probe, and `DayDigest` populated `other_tasks` on 45/45 segments with 37 duplicates and 13 noise lines. Plain JSON already returned 12/12 valid JSON and beat guided decoding on `SparkX26` extraction (10/12 vs 9/12 factual). Any future adoption of `DynamicGenerationSchema` must confirm that empty-array restraint survives on optional-array tasks.

Where: `LokalBot/Engines/AppleIntelligenceEngine.swift` (`AppleIntelligenceEngine`), `LokalBot/Engines/TextEngine.swift` (`TextEngine.generate(system:prompt:context:schema:)`).

### `libllama` FFI layouts are guarded by compile-time assertions and runtime ABI checks instead of `bindgen`

`lokalbot-infer-ggml` loads `libllama` dynamically through `libloading` and passes `LlamaModelParams`, `LlamaContextParams` and `LlamaBatch` by value. Running `bindgen` at Cargo build time does not fit this build because `Vendor/llama-cpp` is gitignored and only fetched on macOS, Linux and Windows download prebuilt `llama.cpp` archives that do not ship `llama.h`, and workspace builds run with `--locked` without requiring `libclang` on every runner. Instead, `ffi.rs` enforces 64-bit compile-time size, alignment and per-field offset assertions matching pinned `llama.cpp` `b13604`, and `LibLlamaLibrary::load` rejects any library whose `llama_version()` is missing or outside `1.2.0` / `1.2.0-dev` (matching `-DLLAMA_BUILD_IS_DEV=OFF` source builds on macOS and default `LLAMA_BUILD_IS_DEV=ON` prebuilt `b13604` archives on Linux and Windows) or whose `llama_model_default_params()` and `llama_context_default_params()` sentinel fields drift.

`LiveLlamaModel` implements `Send` without `Sync` because `llama_context` cannot be shared concurrently across threads; `ModelBackend` and `GgmlExecutor` require `Send` only and `UnifiedEngine` serializes backend access inside its mutex. `set_abort_flag` keeps the previous `Arc<AtomicBool>` alive until after `llama_set_abort_callback` installs the replacement pointer, `free_live_model` clears the abort callback before `llama_free`, and `LibLlamaExecutor::encode_media` returns an error until real multimodal encoding is implemented.

Where: `LinuxWindows/crates/lokalbot-infer-ggml/src/ffi.rs` (`LibLlamaLibrary::load`, `validate_default_params_abi`, `replace_abort_flag`, `LiveLlamaModel`), `LinuxWindows/crates/lokalbot-infer-ggml/src/backend.rs` (`GgmlExecutor`), `LinuxWindows/crates/lokalbot-infer-core/src/backend.rs` (`ModelBackend`).

### `lokalbot-infer-ffi` invokes event callbacks without holding its connection mutex and catches panics at the C boundary

`LbInferClient` keeps one reusable IPC connection in a `Mutex<Option<IpcClient>>`, checks it out before calling `submit_stream`, and opens a fresh Unix socket connection if a concurrent caller or a re-entrant Swift callback invokes `lb_infer_submit` while a stream is in flight. Every exported `extern "C"` entry point catches unwinds so a Rust panic never crosses into Swift, and `c_bytes_utf8` validates `len <= isize::MAX` before forming a slice.

Where: `LinuxWindows/crates/lokalbot-infer-ffi/src/lib.rs` (`LbInferClient`, `lb_infer_submit`, `c_bytes_utf8`, `ffi_catch`).

## Consequences

- Anything new that sends text, audio or a sample to a server (a provider, a metadata lookup, a background job) goes through exact-origin approval, the per-origin gate and the privacy summary's host list; subscription plans keep their own approval entries and never fall back.
- Reasoning spends the same output allowance as the answer: a new provider or budget change has to be checked with zero-budget notes and digests, and the Qwen chat-template switch, the enum limit and `ModelBudgetGuardTests` must keep holding.
- Every model file stays pinned by commit, size and SHA-256 in both apps' catalogs, and a new download path, mirror or runtime build must verify against those pins before anything is installed.
