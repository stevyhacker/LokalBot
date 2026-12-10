# Unified local inference runtime (`lokal-infer`): architecture plan

Date: 2026-12-09. Status: Draft.

**Goal.** Replace LokalBot's seven separate loopback `llama-server` processes with one crash-isolated local inference runtime (`lokal-infer`) shared across macOS, Windows, and Linux. The runtime keeps universal GGUF compatibility through `libllama`/`libggml`, adds a workload-aware scheduler and elastic memory pool tailored to LokalBot's five traffic classes, and exposes a clean `ModelBackend` trait so fast-path backends can accelerate flagship models across every platform without degrading quality or breaking custom Hugging Face GGUFs. In addition to `llama.cpp`, `Strata`, and `Basalt`, the design incorporates lessons from `magnitudedev/magnitude` (Apache-2.0, Rust): 3-tier GPU/RAM/direct-SSD MoE streaming with predictive front-pass prefetch, decode-debt fairness between interactive decode and chunked prefill, transactional copy-on-write KV/recurrent checkpoints, GBNF-to-LLGuidance compilation, and persistent-state precision admission.

## Non-goals

- Do not replace GGUF as LokalBot's canonical download, storage, or Hugging Face browse format.
- Do not build a clean-sheet tensor library across Metal, CUDA, Vulkan, HIP, CPU, embeddings, and speech models.
- Do not ship lossy shortcuts (approximate late-layer prefill, dropped MoE routing tails, or unrotated 4-bit KV cache) enabled by default.
- Do not change LokalBot's remote-inference approval model, subscription plan isolation, or `PRIVACY.md` loopback contract.

## Problem with the current architecture

Today LokalBot runs up to seven independent `llama-server` subprocesses on fixed loopback ports (`17872`–`17878` for release, offset by `+10/+20/+30` per `LocalRuntimeOwner`): `main`, `embedder`, `cotyping`, `granite-asr`, `media-embedder`, `qwen-asr`, and `qwen-asr-compact` (`LokalBot/CLISupport/LlamaServerRole.swift`, `LinuxWindows/crates/lokalbot-ai/src/runtime.rs`). macOS additionally links `libllama` in-process for `LlamaCotypingRuntime` (`LokalBot/Cotyping/Llama/LlamaCotypingRuntime.swift`), while Windows and Linux send every autocomplete keystroke over loopback HTTP.

This layout creates six concrete bottlenecks:

1. **Fragmented memory and slow eviction.** Each subprocess allocates its own Metal residency set or CUDA context. `ModelResidency` (`LokalBot/Engines/ModelResidency.swift`) tracks an estimated 50% physical-RAM budget and evicts by killing an entire `llama-server` process, forcing a 1–6 s cold reload when a 23 GB model (`Qwen4-35B-A3B`) or autocomplete model is needed again.
2. **Non-preemptible prefill stalls.** Main runs `--parallel 2 --kv-unified` (`LlamaServer.swift`), which shares KV across two slots, but a 16K–32K meeting transcript prefill still monopolizes the GPU until completion, blocking interactive Ask, Dictation Compose, or Autocomplete requests.
3. **Unused lossless acceleration.** Neither macOS nor Windows/Linux enables speculative decoding (prompt-lookup / n-gram cache, MTP, DFlash 2, or DSpark), quantized KV cache (`q8_0` / `k8v5`), `LLAMA_LLGUIDANCE=ON` in `Scripts/build/fetch-llama.sh`, or `llama.cpp`'s `--moe-cache-mib` expert cache.
4. **Loopback HTTP and grammar recompile tax.** On Windows and Linux, autocomplete encodes JSON over HTTP and compiles a fresh GBNF token-healing grammar per keystroke (`LinuxWindows/crates/lokalbot-ai/src/autocomplete/client.rs`).
5. **Template-coupled reasoning controls.** Models diverge on `enable_thinking`, `reasoning_effort`, and `thinking_budget_tokens` (`Docs/decisions/0012-models-and-inference.md`), causing HTTP 500 conflicts (Qwen4-35B) or empty thinking loops (Inkling 2 Mini) when controlled only through Jinja templates.
6. **Hardware-specific blind spots.** On 16–24 GB Macs and 8–16 GB PCs, flagship MoE models (`Qwen4-35B-A3B`, `Inkling 2 Mini`) cannot load at all. On weak Intel/AMD Vulkan iGPUs (`Benchmarks/think/LlamaBench/README.md`), Vulkan prefills 7–8x faster than CPU but decodes 2.6x slower than CPU on `Gemma 4 E2B`.

## Core architectural decisions

### 1. One crash-isolated local daemon (`lokalbot-inferd`) with binary IPC, plus loopback `/v1` shim

A GPU driver fault, Metal residency bug, or out-of-memory kill during inference must never terminate the main LokalBot app or interrupt an active meeting recording. Rather than linking every model role inside the UI process, LokalBot spawns **one** helper daemon (`lokalbot-inferd`) per `LocalRuntimeOwner`:

- **Internal callers (macOS Swift app, Windows/Linux GPUI app):** talk to `lokalbot-inferd` through a thin client crate (`lokalbot-infer-ffi`, packaged for macOS via `UniFFI` + `XCFramework` mirroring `Scripts/build/build-sync-xcframework.sh`) over a private length-prefixed binary stream on a mode-`0600` Unix domain socket (macOS/Linux) or ACL-restricted Named Pipe (Windows). Large payloads (audio PCM frames, image tensors, embeddings) pass via shared-memory ring segments (`shm_open` / `CreateFileMapping`) with zero base64 or JSON copies.
- **External local callers (Agent Mode `pi`, `lokalbot-cli`, MCP `ask_library`):** connect to an optional loopback-only HTTP `/v1` listener hosted inside `lokalbot-inferd` on the existing Main port (`17872 + owner.portOffset`) with the existing random per-start bearer token and mode-`0600` PID marker. No port contracts break.
- **macOS Autocomplete migration gate:** `LlamaCotypingRuntime` stays in-process until `lokalbot-inferd` binary IPC proves equal or lower warm p95 keystroke latency and abort time on `Benchmarks/autocomplete/Cotyping/engine_benchmark.py`. Once proven, macOS drops its duplicate in-process `libllama` instance and shares one unified memory pool.

```text
  macOS (Swift)  ·  Windows / Linux (Rust + GPUI)          pi · lokalbot-cli · MCP
        │                                                            │
        ▼ (UniFFI / Rust client)                                     ▼ (127.0.0.1:17872 /v1)
  lokalbot-infer-ffi  ── binary IPC (UDS / Named Pipe + shm) ──►  lokalbot-inferd (1 helper PID)
                                                                     ├─ Priority Scheduler (P0..P3)
                                                                     ├─ Cooperative Prefill Yielder (2K grid)
                                                                     ├─ Elastic Memory Arena (70% RAM / 85% VRAM)
                                                                     ├─ Role-Pinned KV & Transcript Anchors
                                                                     ├─ Cached LLGuidance + Think-Budget FSM
                                                                     ├─ Speculative Draft Controller
                                                                     └─ ModelBackend Trait Dispatch
                                                                          ├─ [A] lokalbot-infer-magnitude (Apache-2.0 Rust / Seismic: Metal, CUDA, Vulkan, CPU)
                                                                          ├─ [B] lokalbot-infer-metal / blackwell (optional targeted Strata/Basalt kernels)
                                                                          └─ [C] lokalbot-infer-ggml (universal libllama + libmtmd fallback)
```

### 2. Rust workspace crate layout

All runtime code lives in the existing Cargo workspace (`LinuxWindows/Cargo.toml`) so Windows, Linux, and macOS share one implementation, test suite, and protocol definition:

```text
LinuxWindows/crates/
├── lokalbot-infer-proto/     # Wire types, role/priority enums, request/event frames, C-ABI repr structs
├── lokalbot-infer-core/      # Scheduler (priority + decode-debt fairness), prefill yielder, 3-tier elastic arena, CoW prefix anchors, LLGuidance cache, think FSM, draft controller
├── lokalbot-infer-ggml/      # Universal backend wrapping libllama + libggml + libmtmd (all GGUFs, embeddings, vision, ASR)
├── lokalbot-infer-magnitude/ # Phase 2/3 (Apache-2.0): embeddable Magnitude/Seismic backend for flagship families (Qwen3.5, Qwen4, Inkling 2, Gemma 4, LFM2.5, DFlash) across Metal/CUDA/Vulkan/CPU
├── lokalbot-infer-metal/     # Optional Phase 3 fallback (cfg target_os=macos, aarch64): Strata-adapted Metal shaders if Magnitude Metal lags on a model
├── lokalbot-infer-blackwell/ # Optional Phase 3 plugin: dlopen/LoadLibrary wrapper over MIT Basalt C++ core (sm_120/121)
├── lokalbot-infer-ipc/       # UDS / Named Pipe transport, shm ring, bearer handshake, loopback /v1 HTTP compat server
├── lokalbot-infer-ffi/       # Stable C header (lokalbot_infer.h) + UniFFI Swift bindings -> Vendor/lokalbot-infer/
└── lokalbot-inferd/          # Single helper executable replacing llama-server across all 7 roles
```

macOS builds `lokalbot-inferd` and `Vendor/lokalbot-infer/LokalBotInferFFI.xcframework` via `Scripts/build/build-infer-xcframework.sh`, following the exact input-hashing, `@loader_path` rpath, macOS 15.0 deployment target, and symbol-export verification rules of `Scripts/build/build-sync-xcframework.sh` and `Scripts/build/fetch-llama.sh`.

### 3. Pluggable `ModelBackend` trait

Every execution backend implements one Rust trait inside `lokalbot-infer-core`. Backend selection is automatic and deterministic given `(hardware_probe, model_architecture, quant_format, role)`, always falling back to `lokalbot-infer-ggml` on any unsupported model, quant, or GPU.

```rust
pub struct BackendCapabilities {
    pub supports_cooperative_yield: bool,
    pub supports_elastic_cache_resize: bool,
    pub supports_kv_prefix_anchor: bool,
    pub supports_speculative_verify: bool,
    pub supports_media_borrow: bool,
    pub supported_kv_types: &'static [KvQuant],
    pub max_parallel_slots: u16,
}

pub trait ModelBackend: Send + Sync {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> BackendCapabilities;

    fn load_model(&mut self, spec: &ModelLoadSpec, arena: &MemoryBudget) -> Result<ModelHandle>;
    fn unload_model(&mut self, handle: ModelHandle) -> Result<()>;

    fn resize_elastic_cache(&mut self, handle: ModelHandle, target_bytes: u64) -> Result<u64>;

    fn prefill_chunk(
        &mut self,
        slot: SlotId,
        tokens: &[i32],
        media_slices: &[MediaEmbeddingSlice],
        pos_start: u32,
        yield_requested: &AtomicBool,
    ) -> Result<PrefillProgress>;

    fn verify_and_sample(
        &mut self,
        batch: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>>;

    fn save_prefix_anchor(&mut self, slot: SlotId, token_count: u32, key: AnchorKey) -> Result<AnchorId>;
    fn restore_prefix_anchor(&mut self, slot: SlotId, anchor: AnchorId) -> Result<u32>;

    fn embed_batch(&mut self, handle: ModelHandle, inputs: &[&[i32]]) -> Result<Vec<Vec<f32>>>;
    fn encode_media(&mut self, handle: ModelHandle, media: &MediaInput, scratch_budget: u64) -> Result<MediaEmbeddings>;
}
```

### 4. Stable C-ABI surface (`lokalbot_infer.h`)

`lokalbot-infer-ffi` exposes both ergonomic UniFFI Swift bindings and a stable C-ABI (`lokalbot_infer.h`) for zero-copy streaming and instant abort from Swift or C++ harnesses:

```c
typedef enum {
    LB_ROLE_THINK = 0,
    LB_ROLE_AUTOCOMPLETE = 1,
    LB_ROLE_EMBEDDER = 2,
    LB_ROLE_MEDIA_EMBEDDER = 3,
    LB_ROLE_ASR = 4,
    LB_ROLE_VISION = 5,
} lb_infer_role_t;

typedef enum {
    LB_PRIO_AUTOCOMPLETE = 0,  /* Preempts prefill at next 2K chunk; instant abort */
    LB_PRIO_INTERACTIVE  = 1,  /* Ask, Dictation Compose, Selection Actions, Agent pi, Live Radar */
    LB_PRIO_PROCESSING   = 2,  /* Meeting Notes, targeted JSON repair */
    LB_PRIO_BACKGROUND   = 3,  /* Day Digest, Dream, background indexing */
} lb_infer_priority_t;

typedef enum {
    LB_GRAMMAR_NONE = 0,
    LB_GRAMMAR_JSON_SCHEMA = 1,   /* Compiled and cached via LLGuidance by SHA-256 */
    LB_GRAMMAR_TOKEN_HEAL_PREFIX = 2,
    LB_GRAMMAR_LARK = 3,
} lb_infer_grammar_kind_t;

typedef struct {
    uint32_t abi_version;
    lb_infer_role_t role;
    lb_infer_priority_t priority;
    const char *model_path;
    const char *projector_path;      /* Nullable */
    const char *prompt_utf8;
    size_t prompt_len;
    const char *shared_prefix_key;   /* Optional transcript/session anchor key */
    uint32_t shared_prefix_bytes;    /* Byte offset to checkpoint KV right after shared material */
    lb_infer_grammar_kind_t grammar_kind;
    const char *grammar_payload;     /* JSON Schema / prefix / Lark */
    int32_t max_answer_tokens;
    int32_t max_thinking_tokens;     /* 0 = hard off; >0 = FSM-enforced budget; -1 = model default */
    float temperature;
    float top_p;
    int32_t top_k;
    float min_p;
    uint32_t flags;                  /* Bit 0: stream_thinking, Bit 1: return_first_word_confidence */
} lb_infer_request_t;

typedef struct {
    uint8_t event_kind;              /* 0=thinking_delta, 1=answer_delta, 2=stats, 3=done, 4=error */
    const char *text_utf8;
    size_t text_len;
    float first_word_confidence;
    uint32_t prompt_tokens;
    uint32_t cached_tokens;
    uint32_t generated_tokens;
    uint32_t draft_accepted;
    uint32_t draft_proposed;
    double ttft_ms;
    double decode_tps;
} lb_infer_event_t;

typedef int (*lb_infer_event_cb)(const lb_infer_event_t *event, void *user_data);

lb_infer_client_t *lb_infer_client_connect(const char *socket_path, const char *bearer_token);
void               lb_infer_client_free(lb_infer_client_t *client);
uint64_t           lb_infer_submit(lb_infer_client_t *client, const lb_infer_request_t *req,
                                   lb_infer_event_cb cb, void *user_data);
void               lb_infer_abort(lb_infer_client_t *client, uint64_t request_id);
int                lb_infer_residency_snapshot(lb_infer_client_t *client, char **json_out);
void               lb_infer_string_free(char *s);
```

## Control-plane subsystems (synthesized from llama.cpp, Strata, Basalt, and Magnitude)

### Priority scheduler, decode-debt fairness, and cooperative prefill yielding

- Requests queue in four strict priority lanes (`P0` Autocomplete through `P3` Background), mirroring the priority intent of `RemoteInferenceGate` (`Docs/decisions/0012-models-and-inference.md`) inside the local engine.
- Long prompt prefills run on a fixed 2,048-token canonical chunk grid (borrowed from Basalt `ModelSession::prefill_yieldable()`). Between chunks, the scheduler checks `yield_requested`. If a `P0` or `P1` request arrives, the prefill parks its committed KV and GDN recurrent state cleanly at the chunk boundary, runs the interactive request in a separate slot, and resumes chunk `k+1` bit-identically.
- **Decode-debt fairness (from Magnitude `scheduler/policy.rs`):** When interactive decode (`P1`) and chunked prefill (`P2`/`P3`) contend, each nanosecond of prefill accrues decode debt scaled by `decode_share / (1 - decode_share)`. Interactive decode drains debt before the next prefill chunk runs, preventing long transcripts from causing decode stutter while also bounding starvation of large meeting jobs. `P0` Autocomplete always bypasses debt and preempts immediately.
- For `P0` Autocomplete, `lb_infer_abort` flips a per-request atomic flag read directly inside the backend's decode callback (matching `LlamaCotypingRuntime`'s `llama_set_abort_callback`), cancelling stale keystrokes in milliseconds.

### Role-pinned KV slots, transactional sequence state, and copy-on-write prefix anchoring

- Learned from Strata's `--parallel 2` slot pinning and Magnitude's `state` store (`accepted -> tentative -> commit | reject`):
  - **Slot 0 (Interactive / Ask / Agent):** pinned for active conversations >= 2,048 tokens used in the last 10 minutes so background title, repair, or digest jobs never evict an active chat's KV prefix.
  - **Slot 1 (Processing / Notes / Digest):** executes multi-part meeting extraction and targeted JSON repair.
  - **Slot 2 (Autocomplete SWA Ring, 4K):** dedicated to `Gemma 4 E2B` / `LFM2.5` with full sliding-window KV (`swa_full`) and incremental prefix reuse.
- **Transactional advances & zero-copy forks:** A sequence advance reserves private tentative destinations and commits logical position only after completion and grammar validation succeed. When `shared_prefix_bytes > 0` (meeting system prompt + speaker roster + transcript chunk), the engine checkpoints KV and recurrent GDN state at that exact token boundary (`save_prefix_anchor`). Multi-pass extraction and targeted JSON repair fork that checkpoint by sharing ownership of the committed history spans instead of copying KV bytes or reprocessing thousands of tokens. If memory pressure evicts an idle job's physical KV slabs, its logical record (prompt + accepted tokens + grammar cursor) survives for transparent replay.

### 3-tier elastic memory arena and zero-idle-VRAM multimodal staging

- Replaces `ModelResidency`'s process-kill eviction with a single budget-aware arena across GPU VRAM, host RAM, and read-only direct-I/O NVMe SSD (synthesizing Strata's `--vram-elastic` and Magnitude's 3-tier MoE bank):
  - **macOS Unified Memory:** hard cap at 70% of physical RAM for wired/resident buffers (reserving at least 30–40% headroom for macOS, matching Strata's M5 Max findings that prevent compressor thrashing and watchdog panics).
  - **Discrete GPUs (CUDA/Vulkan/HIP):** target 85% of free VRAM (or total VRAM minus 1,280 MiB reserve) with dynamic KV slab shrinking when sessions go idle (from Magnitude).
- **Live MoE cache shrinking and 3-tier spillover:** When Autocomplete (3 GB) or EmbeddingGemma 2 (0.4 GB) needs residency while a 35B MoE Think model is loaded, `lokal-infer` calls `resize_elastic_cache` to demote cold routed experts from VRAM to host RAM (and in M3, to read-only direct uncached SSD reads with zero flash wear and predictive front-pass prefetch) in <100 ms rather than killing the Think model.
- **Dynamic vision and ASR staging (from Basalt `--vision dynamic`):** Vision projectors (`mmproj`, 0.2–1.1 GB) and ASR encoders stay in mmap/page-locked RAM at rest (0 GPU memory), borrowing the idle prompt scratch buffer during encoding and releasing it immediately afterward.
- **Weak iGPU split routing:** On integrated GPUs where startup micro-probes detect GPU decode slower than CPU decode (such as Intel Arc 140V / Iris Xe Vulkan in `Benchmarks/think/LlamaBench/README.md`), the ggml backend runs prompt prefill on GPU and token decode on CPU threads automatically.

### Cached LLGuidance grammar (JSON Schema + GBNF) and native thinking-budget FSM

- `lokalbot-infer-core` embeds `llguidance` directly in Rust (`~50 µs` per token mask on 128K vocabularies), caching compiled grammar automata by `(schema_sha256, vocab_hash)` across requests and roles. Following Magnitude's `magnitude-grammar`, both JSON Schema (structured notes/memory) and GBNF token-healing grammars (autocomplete) compile into certified Lark automata and share one cache.
- For thinking models (`Qwen4-35B-A3B`, `Inkling 2 Mini`, `Qwen3.5-4B`), a native state machine tracks `<think>` / `<|channel>thought` / `<|content_thinking|>` tokens:
  - Grammar masking activates strictly on the visible answer span after the thinking-close token (learned from Basalt's Inkling 2 serving path), preventing schema constraints from breaking reasoning tokens.
  - When `max_thinking_tokens` is reached, the FSM injects the exact model-specific close token sequence and hands generation straight to the constrained answer block, eliminating Jinja 500 mismatches and runaway reasoning retries.
  - `max_thinking_tokens == 0` injects the empty-thought prefix deterministically so instant tasks (Dictation Compose, Selection Actions, Autocomplete, targeted notes repair) never burn tokens thinking.

### Unified decode/verify/prefetch rows and lossless speculative draft controller

All speculative decoding inside `lokal-infer` uses exact target-model verification (0.000 KLD, bitwise-identical greedy output), unified under Magnitude's `Rows` model (`Plain`, `Verify(k proposals)`, and `FrontPrefetch(k lookahead guesses)` emitting an `AheadVerdict` for both draft acceptance and MoE expert prefetch):

1. **Prompt-lookup / suffix n-gram drafter (universal, 0 MB extra weights):** enabled selectively for large MoE models (`Qwen4-35B-A3B`, `Qwen3.6-35B-A3B`, `Inkling 2 Mini`), NOT small hybrid-GDN models (`Qwen3.5-4B`).
2. **Native MTP / DFlash 2 / DSpark block drafters (flagship models):** auto-enabled when a model pack carries a verified drafter (supported in both `llama.cpp` and Magnitude's `dflash` family), using a reduced candidate draft vocabulary plus active context tokens (learned from Basalt).
3. **Self-gating acceptance tracker:** tracks rolling acceptance rate and verify cost per request class; automatically backs off to disabled when acceptance drops below break-even.

## Security, privacy, and lifecycle invariants

- **Owner isolation:** Each `LocalRuntimeOwner` (`release`, `development`, `uiTestHost`, `unitTests`) gets its own helper folder, Unix socket / Named Pipe name, PID/ownership lockfile, and loopback `/v1` port. `lokalbot-inferd` reclaims only orphaned helpers reparented to `launchd`/`init` from a LokalBot runtime folder whose owner PID is dead.
- **Zero network exposure:** Binary IPC uses local sockets/pipes only (mode `0600`); the `/v1` shim binds strictly to `127.0.0.1` and refuses `0.0.0.0` or non-loopback hosts.
- **No private text in logs:** After the initial healthy readiness line, stderr keeps only crash/fatal diagnostics, matching `ADR 0012` (`OutputTail`).
- **Clean shutdown:** App exit sends an explicit graceful `Shutdown` frame and waits up to 2 s before terminating `lokalbot-inferd`, preventing ggml-metal residency-set assertions on quit (`AppDelegate.applicationShouldTerminate`).
- **Pinned binaries and checksums:** Any optional fast-path plugin (`lokalbot-infer-blackwell`) uses the exact SHA-256 verification and explicit opt-in download flow established for CUDA in `LinuxWindows/crates/lokalbot-ai/src/runtime.rs`.

## Quality preservation and release gates

Every backend change and fast-path plugin must pass two mandatory gates before enabling by default:

1. **Precision gate (adapted from Basalt's quality suite and Magnitude's `precision.md`):**
   - Bitwise greedy token identity with speculative drafting on vs off and solo vs batched slots.
   - Multi-step persistent-state validation: added reference loss `KL(ref || cand) - KL(ref || default)` and teacher-forced KLD <= `0.015` (top-1 agreement >= `98%`) evaluated across subsequent generation steps (not just single-step logits, because KV and GDN recurrent state errors compound across tokens) against the FP16-KV `llama.cpp` baseline for any KV compression (`q8_0` / `k8v5`) or custom kernel change.
2. **LokalBot task gate (frozen snapshots, same GPU class):**
   - Zero statistically significant regression (`exact McNemar p >= 0.05` and no recall drop > 1 pp) on frozen `Private28`, `Blind21`, `Memory120` (EN + SR Latin/Cyrillic), `SparkX26`, `DayDigest`, `Ask & Agent`, and `Cotyping` (`engine_benchmark.py` + `quality_replay.py`).
   - Zero increase in validator rejections, tag leaks, or Serbian script drift.

## Rollout milestones

| Milestone | Scope | Ship criterion | Rollback |
| --- | --- | --- | --- |
| **M0 · Phase 0 flags** (1–2 wks) | Enable `LLAMA_LLGUIDANCE=ON`, `-ctk/-ctv q8_0 -fa on`, prompt-lookup/n-gram speculation, and `--moe-cache-mib` in existing `llama-server` | Measured speedup + zero quality drop on GCP L4 Phase 0 suite (`Private28`, `Memory120`, `SparkX26`, `DayDigest`) | Flag toggle per role |
| **M1 · Unified `lokalbot-inferd` + ggml** (4–6 wks) | Build `lokalbot-infer-{proto,core,ggml,ipc,ffi}` + `lokalbot-inferd`; migrate Windows/Linux Autocomplete + Think + Embedder off 7 `llama-server` processes | `7 -> 1` process; Win/Linux autocomplete p95 drops >= 25%; cooperative prefill yield < 150 ms interactive preempt; all unit + replay tests pass | `LOKALBOT_INFER_LEGACY=1` falls back to `llama-server` |
| **M2 · macOS adoption** (2–3 wks) | Ship `LokalBotInferFFI.xcframework`; migrate macOS Main, Embedder, ASR, and (after p95 parity) `LlamaCotypingRuntime` to `lokalbot-inferd` | Zero macOS watchdog panics under 70% RAM cap; Cotyping warm p95 <= current in-process `libllama`; clean quit with zero Metal assertions | `LOKALBOT_INFER_LEGACY=1` |
| **M3 · Cross-platform fast-path backend (Magnitude/Seismic)** (4–8 wks) | Integrate Apache-2.0 `magnitudedev/magnitude` (`lokalbot-infer-magnitude`) behind `ModelBackend` for flagship families (`Qwen4-35B`, `Qwen3.5-4B`, `Inkling 2 Mini`, `Gemma 4`, `LFM2.5`) across Metal, CUDA, Vulkan, and CPU: on-chip kernel auto-tuning, 3-tier GPU/RAM/SSD MoE streaming with front-pass prefetch, and DFlash drafting; keep `lokalbot-infer-ggml` for arbitrary GGUFs, embeddings, vision, and ASR | >= 1.4x decode speedup on Apple Silicon & desktop GPUs; `Qwen4-35B` streams smoothly on 16–24 GB Macs and 8–16 GB GPUs with zero flash wear; passes multi-step KLD + frozen `Private28`/`Cotyping` gates | Auto-fallback to `lokalbot-infer-ggml` |
| **M4 · Targeted hardware accelerators (Strata / Basalt)** (optional, 4–6 wks) | Only if `lokalbot-infer-magnitude` leaves a measured gap on a flagship target: add targeted Strata macOS 26 MPP prompt kernels or opt-in Basalt Blackwell (`sm_120`/`sm_121`) NVFP4/FP8 kernels behind `ModelBackend` | >= 25% verified win over Magnitude + `ggml` on the target hardware; passes multi-step KLD + `Private28` gates | Opt-in setting; fallback to Magnitude / `ggml` |

## Phase 0 empirical findings (2026-12-09, GCP NVIDIA L4 24 GB, `llama.cpp b12977`)

Measured back-to-back on one `europe-west1-c` `g2-standard-8` NVIDIA L4 (`sm_89`, driver `580.196.07`) using official `b12977` `libggml-cuda.so` and a `GGML_BACKEND_DL=ON` + `LLAMA_LLGUIDANCE=ON` server build:

- **`-ctk q8_0 -ctv q8_0 -fa on` is an unconditional win:** cuts Main server VRAM by 422 MiB on `Qwen3.5-4B` (4,400 to 3,978 MiB) and 366 MiB on `Qwen4-35B-A3B` (21,714 to 21,348 MiB), lowers `Private28` median meeting time by 7.8% (46.51 s to 42.88 s), and shows zero quality loss (`Private28` recall 51.7% vs 51.0%, exact McNemar `p = 1.0`; `Memory120` 118/120).
- **`LLAMA_LLGUIDANCE=ON` preserves quality with cleaner combined output:** exact parity alone (`Private28` 51.0%, `p = 1.0`, `Memory120` 118/120); paired with Q8 KV and `ngram-mod`, `Private28` reached 52.4% recall (77/147, `p = 0.6875`) with fewer validator rejections (49 vs 61) and faster DayDigest (12.48 s vs 13.41 s/day).
- **`--spec-type ngram-mod` is model- and workload-dependent:** delivers +31.3% decode on `Qwen4-35B-A3B` (28.9 to 38.0 tok/s, `Memory120` 118/120) and 4.25x on verbatim JSON quotes (73.4 to 312.1 tok/s), but only 12.4% draft acceptance (1,658/13,333) on paraphrased `Qwen3.5-4B` `Private28` notes where hybrid Gated DeltaNet recurrent state rollbacks (`server-context.cpp:4948`) cancel the gain. Do not enable n-gram speculation by default on 4B hybrid-GDN models; reserve it for 35B MoE and build weight-level drafters (MTP / DFlash 2 / DSpark) in `lokal-infer`.
- **`-cmoe --moe-cache-mib 10240` unlocks 35B MoE on 16–24 GB hardware:** drops `Qwen4-35B-A3B` VRAM by 7.45 GiB (21,714 to 14,260 MiB) and cold startup 6.3x (22.18 s to 3.54 s) while holding 30.2 tok/s decode (+4.4% over full-VRAM stock) at identical quality (`Memory120` 117/120, `SparkX26` 11/12 + 6/6 + 6/6). The tradeoff is prefill dropping from 1,244 to 329 tok/s over PCIe, confirming the value of Strata-style async overlapped MoE prefill and cooperative prefill yielding in M1/M3.
