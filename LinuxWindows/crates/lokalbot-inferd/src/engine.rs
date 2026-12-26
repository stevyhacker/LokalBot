use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use lokalbot_infer_core::{
    AUTOCOMPLETE_HISTORY, AnchorId, AnchorKey, ArenaAction, DecodeRows, DecodeSlotStep,
    ElasticAllocation, ElasticMemoryArena, GrammarCache, GrammarFactory, GrammarMatcher,
    MemoryBudget, MemoryPlatform, ModelBackend, ModelHandle, ModelLoadSpec, NgramDrafter,
    PREFILL_CHUNK_TOKENS, PrefixAnchorStore, PriorityScheduler, SlotId, SlotKind,
    SpecDraftController, ThinkingAction, ThinkingBudgetFsm, ThinkingDialect, ThinkingPhase,
    TokenBitmaskRef, Utf8StreamDecoder, WorkPhase,
};
use lokalbot_infer_ggml::{ComputeKind, HardwareProfile, build_launch_plan_with_draft};
use lokalbot_infer_proto::{
    InferEvent, InferEventKind, InferRequest, InferStats, Priority, ResidencySnapshot, Role,
    SamplingParams, SpecMode, ThinkingMode, TokenCandidateProb, TokenProbStep,
};
use parking_lot::{Condvar, Mutex, RwLock};

use crate::system_prefix::{self, RecentPrompts};

const AUTO_CHECKPOINT_MIN_TOKENS: usize = 4;
const AUTO_CHECKPOINT_MAX_TOKENS: usize = 4_096;
const AUTOCOMPLETE_TAIL_TOKENS: u32 = 8;
const USER_PREFIX_BLOCK_TOKENS: usize = 32;

#[derive(Clone, Copy)]
enum CheckpointState {
    Sequence { slot: SlotId, shares_live_kv: bool },
    Snapshot(AnchorId),
}

struct SlotPromptCheckpoint {
    ring_slot: usize,
    tokens: Vec<i32>,
    state: CheckpointState,
}

#[derive(Clone, Copy)]
struct LoadedModel {
    handle: ModelHandle,
    role: Role,
    context_tokens: Option<u32>,
}

type LoadedModels = Arc<RwLock<BTreeMap<String, LoadedModel>>>;

struct EngineState<B: ModelBackend> {
    backend: B,
    hardware: HardwareProfile,
    scheduler: PriorityScheduler,
    arena: ElasticMemoryArena,
    anchors: PrefixAnchorStore,
    grammars: GrammarCache,
    grammar_factories: HashMap<ModelHandle, Arc<GrammarFactory>>,
    loaded: LoadedModels,
    slot_live_tokens: HashMap<(ModelHandle, SlotId), Vec<i32>>,
    slot_checkpoints: HashMap<(ModelHandle, SlotId), Vec<SlotPromptCheckpoint>>,
    slot_checkpoint_cursor: HashMap<(ModelHandle, SlotId), usize>,
    anchor_tokens: HashMap<AnchorId, Vec<i32>>,
    recent_prompts: RecentPrompts,
    active_model_refs: HashMap<String, usize>,
}

enum StreamItem {
    Event(InferEvent),
    Finished(Result<()>),
}

struct SubmittedJob {
    job_id: u64,
    request: InferRequest,
    abort_flag: Arc<AtomicBool>,
    sender: mpsc::Sender<StreamItem>,
}

struct WorkerInbox {
    pending: Vec<SubmittedJob>,
    abort_flags: HashMap<u64, Arc<AtomicBool>>,
    request_to_job: HashMap<u64, u64>,
    active_prefill_priority: Option<Priority>,
    stop: bool,
}

struct SharedWorker {
    inbox: Mutex<WorkerInbox>,
    notify: Condvar,
    yield_signal: Arc<AtomicBool>,
}

enum SlotStage {
    Prefill {
        cursor: usize,
        prefix_anchor_end: Option<usize>,
        system_end: Option<usize>,
        rejoin_splits: bool,
        prefill_end: usize,
    },
    Decode {
        pending_token: i32,
        generated_tokens: u32,
        thinking_tokens: u32,
        answer_tokens: u32,
        draft_accepted: u32,
        draft_proposed: u32,
        first_word_confidence: f32,
        step_idx: u32,
        ttft_ms: f64,
        prompt_ms: f64,
        decode_started: Instant,
        history: Vec<i32>,
        draft: SpecDraftController,
    },
}

struct ActiveSlot {
    job_id: u64,
    request: InferRequest,
    handle: ModelHandle,
    resident_model_id: String,
    slot_id: SlotId,
    abort_flag: Arc<AtomicBool>,
    sender: mpsc::Sender<StreamItem>,
    started: Instant,
    tokens: Vec<i32>,
    prompt_tokens: u32,
    cached_tokens: u32,
    pos: u32,
    fsm: ThinkingBudgetFsm,
    matcher: Option<GrammarMatcher>,
    utf8: Utf8StreamDecoder,
    vocab_size: usize,
    open_think_tokens: Vec<i32>,
    open_think_idx: usize,
    close_think_tokens_len: u32,
    model_context_tokens: u32,
    stage: SlotStage,
}

pub struct UnifiedEngine<B: ModelBackend + 'static> {
    backend_id: &'static str,
    loaded: LoadedModels,
    state: Arc<Mutex<EngineState<B>>>,
    worker: Arc<SharedWorker>,
    next_job_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl<B: ModelBackend + 'static> UnifiedEngine<B> {
    pub fn new(backend: B, platform: MemoryPlatform, total_memory_bytes: u64) -> Result<Self> {
        let ram_mib = total_memory_bytes / 1_048_576;
        let hardware = match platform {
            MemoryPlatform::MacOsUnified => HardwareProfile::metal("Apple Silicon", ram_mib),
            MemoryPlatform::DiscreteGpu => HardwareProfile {
                compute: ComputeKind::Cuda,
                device_name: "Discrete GPU".into(),
                total_vram_mib: Some(ram_mib),
                free_vram_mib: Some(ram_mib),
                system_ram_mib: ram_mib,
                is_weak_igpu: false,
            },
            MemoryPlatform::CpuOnly => HardwareProfile {
                compute: ComputeKind::Cpu,
                device_name: "CPU".into(),
                total_vram_mib: None,
                free_vram_mib: None,
                system_ram_mib: ram_mib,
                is_weak_igpu: false,
            },
        };
        Self::with_hardware(backend, platform, total_memory_bytes, hardware)
    }

    pub fn with_hardware(
        backend: B,
        platform: MemoryPlatform,
        total_memory_bytes: u64,
        hardware: HardwareProfile,
    ) -> Result<Self> {
        let arena = ElasticMemoryArena::for_platform(platform, total_memory_bytes);
        let anchor_budget = (arena.budget_bytes() / 8).max(64 * 1_048_576);
        let scheduler = PriorityScheduler::default();
        let yield_signal = scheduler.yield_signal();
        let backend_id = backend.id();
        let loaded = LoadedModels::default();
        let state = Arc::new(Mutex::new(EngineState {
            backend,
            hardware,
            scheduler,
            arena,
            anchors: PrefixAnchorStore::new(anchor_budget),
            grammars: GrammarCache::new(64),
            grammar_factories: HashMap::new(),
            loaded: Arc::clone(&loaded),
            slot_live_tokens: HashMap::new(),
            slot_checkpoints: HashMap::new(),
            slot_checkpoint_cursor: HashMap::new(),
            anchor_tokens: HashMap::new(),
            recent_prompts: RecentPrompts::default(),
            active_model_refs: HashMap::new(),
        }));
        let worker = Arc::new(SharedWorker {
            inbox: Mutex::new(WorkerInbox {
                pending: Vec::new(),
                abort_flags: HashMap::new(),
                request_to_job: HashMap::new(),
                active_prefill_priority: None,
                stop: false,
            }),
            notify: Condvar::new(),
            yield_signal,
        });
        let worker_state = Arc::clone(&state);
        let worker_shared = Arc::clone(&worker);
        let handle = thread::Builder::new()
            .name("lokalbot-inferd-sched".into())
            .spawn(move || worker_loop(worker_state, worker_shared))
            .map_err(|err| anyhow!("failed to spawn inference scheduler worker: {err}"))?;
        Ok(Self {
            backend_id,
            loaded,
            state,
            worker,
            next_job_id: AtomicU64::new(1),
            shutdown: Arc::new(AtomicBool::new(false)),
            join: Mutex::new(Some(handle)),
        })
    }

    pub fn with_backend_ref<R>(&self, f: impl FnOnce(&B) -> R) -> R {
        let state = self.state.lock();
        f(&state.backend)
    }

    pub fn shutdown_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    pub fn preload_model(&self, spec: &ModelLoadSpec) -> Result<ModelHandle> {
        preload_model_locked(&mut self.state.lock(), spec)
    }

    pub fn ensure_model_loaded(&self, request: &InferRequest) -> Result<ModelHandle> {
        ensure_model_loaded_locked(&mut self.state.lock(), request).map(|(handle, _)| handle)
    }
}

impl<B: ModelBackend + 'static> Drop for UnifiedEngine<B> {
    fn drop(&mut self) {
        {
            let mut inbox = self.worker.inbox.lock();
            inbox.stop = true;
            self.worker.notify.notify_all();
        }
        if let Some(join) = self.join.lock().take() {
            let _ = join.join();
        }
    }
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn preload_model_locked<B: ModelBackend>(
    state: &mut EngineState<B>,
    spec: &ModelLoadSpec,
) -> Result<ModelHandle> {
    if let Some(model) = state.loaded.read().get(&spec.model_id) {
        state.arena.touch(&spec.model_id);
        return Ok(model.handle);
    }
    let main_bytes = std::fs::metadata(&spec.model_path)
        .map_or(512 * 1_048_576, |m| m.len().max(64 * 1_048_576));
    let draft_bytes = spec
        .draft_model_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0, |m| m.len());
    let base_bytes = main_bytes.saturating_add(draft_bytes);
    let elastic_cache_bytes = spec.moe_cache_bytes.unwrap_or(0);
    let incoming_total = base_bytes.saturating_add(elastic_cache_bytes);
    let actions = state.arena.plan_fit(&spec.model_id, incoming_total);
    for action in &actions {
        match action {
            ArenaAction::ShrinkElasticCache {
                id,
                new_cache_bytes,
                ..
            } => {
                let model = state.loaded.read().get(id).copied();
                if let Some(model) = model
                    && let Ok(actual_bytes) = state
                        .backend
                        .resize_elastic_cache(model.handle, *new_cache_bytes)
                {
                    state.arena.set_elastic_cache_bytes(id, actual_bytes);
                }
            }
            ArenaAction::Evict { id, .. } => {
                let removed = state.loaded.write().remove(id);
                if let Some(LoadedModel { handle, .. }) = removed {
                    state.slot_live_tokens.retain(|(h, _), _| *h != handle);
                    state.slot_checkpoints.retain(|(h, _), _| *h != handle);
                    state
                        .slot_checkpoint_cursor
                        .retain(|(h, _), _| *h != handle);
                    state.grammar_factories.remove(&handle);
                    state.recent_prompts.forget_model(id);
                    for removed_id in state.anchors.remove_for_model(id) {
                        state.anchor_tokens.remove(&removed_id);
                    }
                    let _ = state.backend.unload_model(handle);
                }
                state.arena.apply_action(action);
            }
        }
    }
    if !state.loaded.read().is_empty()
        && state.arena.used_bytes().saturating_add(incoming_total) > state.arena.budget_bytes()
    {
        return Err(anyhow!(
            "insufficient memory headroom for model {} ({} MiB needed, {} MiB free while active models are pinned)",
            spec.model_id,
            incoming_total / 1_048_576,
            state
                .arena
                .budget_bytes()
                .saturating_sub(state.arena.used_bytes())
                / 1_048_576
        ));
    }
    let budget = MemoryBudget {
        gpu_bytes: state.arena.budget_bytes(),
        host_ram_bytes: state.arena.budget_bytes(),
        allow_direct_ssd_stream: true,
    };
    let handle = state.backend.load_model(spec, &budget)?;
    let supports_resize = state.backend.capabilities().supports_elastic_cache_resize;
    let model = LoadedModel {
        handle,
        role: spec.role,
        context_tokens: state.backend.model_context_tokens(handle),
    };
    state.loaded.write().insert(spec.model_id.clone(), model);
    state.arena.register(ElasticAllocation {
        id: spec.model_id.clone(),
        role: spec.role,
        model_id: spec.model_id.clone(),
        base_bytes,
        elastic_cache_bytes,
        min_elastic_cache_bytes: if supports_resize {
            0
        } else {
            elastic_cache_bytes
        },
        pinned: false,
        last_used_seq: 0,
    });
    Ok(handle)
}

fn ensure_model_loaded_locked<B: ModelBackend>(
    state: &mut EngineState<B>,
    request: &InferRequest,
) -> Result<(ModelHandle, String)> {
    {
        let loaded = state.loaded.read();
        if let Some(model) = loaded.get(&request.model_id) {
            state.arena.touch(&request.model_id);
            return Ok((model.handle, request.model_id.clone()));
        }
        if request.model_path == request.model_id
            && loaded.len() == 1
            && !PathBuf::from(&request.model_path).is_file()
            && let Some((id, model)) = loaded.first_key_value()
        {
            state.arena.touch(id);
            return Ok((model.handle, id.clone()));
        }
    }
    let draft_model_path = request.draft_model_path.as_deref().map(PathBuf::from);
    let plan = build_launch_plan_with_draft(
        request.role,
        &request.model_id,
        &state.hardware,
        false,
        draft_model_path.as_deref(),
    );
    let context_tokens = match request.role {
        Role::Think => {
            if state.hardware.system_ram_mib < 16_384 {
                16_384
            } else {
                32_768
            }
        }
        Role::Autocomplete => 4_096,
        Role::Embedder | Role::MediaEmbedder => 2_048,
        Role::Asr | Role::Vision => 4_096,
    };
    let spec = ModelLoadSpec {
        model_id: request.model_id.clone(),
        model_path: PathBuf::from(&request.model_path),
        projector_path: request.projector_path.as_ref().map(PathBuf::from),
        draft_model_path,
        role: request.role,
        context_tokens,
        kv_quant: plan.kv_quant,
        spec_mode: plan.spec_mode,
        moe_cache_bytes: plan.moe_cache_mib.map(|m| m.saturating_mul(1_048_576)),
    };
    let handle = preload_model_locked(state, &spec)?;
    Ok((handle, spec.model_id))
}

fn target_slot_for_job<B: ModelBackend>(
    state: &EngineState<B>,
    active: &[ActiveSlot],
    request: &InferRequest,
    now_secs: u64,
) -> Option<SlotId> {
    let slot_busy = |id: SlotId| active.iter().any(|slot| slot.slot_id == id);
    let preferred =
        if request.role == Role::Autocomplete || request.priority == Priority::Autocomplete {
            SlotKind::Autocomplete.slot_id()
        } else if request.priority == Priority::Interactive {
            SlotKind::Interactive.slot_id()
        } else {
            let processing = SlotKind::Processing.slot_id();
            let interactive = SlotKind::Interactive.slot_id();
            if !slot_busy(processing) {
                processing
            } else if !slot_busy(interactive)
                && !state
                    .scheduler
                    .slot(SlotKind::Interactive)
                    .is_conversation_pinned(now_secs)
            {
                interactive
            } else {
                return None;
            }
        };
    if slot_busy(preferred) {
        None
    } else {
        Some(preferred)
    }
}

fn cleanup_inbox_job(worker: &SharedWorker, job_id: u64, request_id: u64) {
    let mut inbox = worker.inbox.lock();
    inbox.abort_flags.remove(&job_id);
    if request_id != 0 && inbox.request_to_job.get(&request_id) == Some(&job_id) {
        inbox.request_to_job.remove(&request_id);
    }
}

fn common_prefix_len(a: &[i32], b: &[i32]) -> usize {
    a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count()
}

fn interactive_think(request: &InferRequest) -> bool {
    request.role == Role::Think && request.priority == Priority::Interactive
}

fn user_prefix_bounds<B: ModelBackend>(
    backend: &mut B,
    handle: ModelHandle,
    request: &InferRequest,
    rendered: &str,
    tokens: &[i32],
) -> Option<(usize, usize)> {
    let user = request.messages.last().filter(|m| m.role == "user")?;
    let bytes = request.shared_prefix_bytes as usize;
    if bytes == 0 || !user.content.is_char_boundary(bytes) {
        return None;
    }
    let start = rendered.rfind(&user.content)?;
    let mut stable_tokens = |end: usize| {
        let prefix = backend
            .tokenize(handle, &rendered[..end], true, true)
            .ok()?;
        Some(common_prefix_len(&prefix, tokens).min(prefix.len().saturating_sub(1)))
    };
    let stable = stable_tokens(start + bytes)?;
    let end = stable - stable % USER_PREFIX_BLOCK_TOKENS;
    (end > 0).then(|| (stable_tokens(start).unwrap_or(0), end))
}

fn drop_anchor<B: ModelBackend>(state: &mut EngineState<B>, key: &AnchorKey) {
    if let Some(id) = state.anchors.remove(key) {
        state.anchor_tokens.remove(&id);
        let _ = state.backend.evict_prefix_anchor(id);
    }
}

fn restore_system_prefix<B: ModelBackend>(
    state: &mut EngineState<B>,
    slot_key: (ModelHandle, SlotId),
    model: &str,
    tokens: &[i32],
    user_end: usize,
) -> u32 {
    let exact = state.backend.prefill_splits_are_exact();
    let best = (0..system_prefix::SLOTS)
        .map(|slot| system_prefix::key(model, slot))
        .filter_map(|key| {
            let anchor = state.anchors.peek(&key)?;
            let saved = state.anchor_tokens.get(&anchor.id)?;
            (saved.len() == anchor.token_count as usize
                && tokens.starts_with(saved)
                && system_prefix::keeps_other_splits(saved.len(), user_end, exact))
            .then_some((anchor.token_count, anchor.id, key))
        })
        .max_by_key(|(len, _, _)| *len);
    let Some((len, id, key)) = best else {
        return 0;
    };
    state.slot_live_tokens.remove(&slot_key);
    let restored = state
        .backend
        .restore_prefix_anchor(slot_key.0, slot_key.1, id);
    if restored.is_ok_and(|n| n == len) {
        state.anchors.lookup(&key);
        state
            .slot_live_tokens
            .insert(slot_key, tokens[..len as usize].to_vec());
        len
    } else {
        drop_anchor(state, &key);
        0
    }
}

fn save_system_prefix<B: ModelBackend>(state: &mut EngineState<B>, slot: &ActiveSlot) {
    let saved = &slot.tokens[..slot.pos as usize];
    let model = &slot.resident_model_id;
    let mut oldest = None;
    for index in 0..system_prefix::SLOTS {
        let key = system_prefix::key(model, index);
        let used = state.anchors.peek(&key);
        if used.is_some_and(|a| {
            state
                .anchor_tokens
                .get(&a.id)
                .is_some_and(|t| t.as_slice() == saved)
        }) {
            return;
        }
        let seq = used.map_or(0, |a| a.last_used_seq);
        if oldest.as_ref().is_none_or(|(best, _)| seq < *best) {
            oldest = Some((seq, key));
        }
    }
    let Some((_, key)) = oldest else { return };
    drop_anchor(state, &key);
    let Ok((id, bytes)) =
        state
            .backend
            .save_prefix_anchor(slot.handle, slot.slot_id, slot.pos, key.clone())
    else {
        return;
    };
    if bytes > system_prefix::max_snapshot_bytes(state.anchors.max_bytes()) {
        let _ = state.backend.evict_prefix_anchor(id);
        return;
    }
    state.anchor_tokens.insert(id, saved.to_vec());
    for evicted in state
        .anchors
        .insert_with_id(id, key, slot.pos, bytes.max(1))
    {
        state.anchor_tokens.remove(&evicted);
        let _ = state.backend.evict_prefix_anchor(evicted);
    }
}

fn grammar_factory_locked<B: ModelBackend>(
    state: &mut EngineState<B>,
    handle: ModelHandle,
) -> Result<Arc<GrammarFactory>> {
    if let Some(existing) = state.grammar_factories.get(&handle) {
        return Ok(Arc::clone(existing));
    }
    let vocab_bytes = state.backend.vocab_token_bytes(handle)?;
    let eog_tokens: Vec<i32> = (0..vocab_bytes.len())
        .filter_map(|idx| {
            let tok = idx as i32;
            state.backend.is_eog(handle, tok).then_some(tok)
        })
        .collect();
    let factory = Arc::new(GrammarFactory::new(vocab_bytes, eog_tokens)?);
    state.grammar_factories.insert(handle, Arc::clone(&factory));
    Ok(factory)
}

fn singleton_mask(vocab_size: usize, token: i32) -> Option<TokenBitmaskRef> {
    if token < 0 || (token as usize) >= vocab_size || vocab_size == 0 {
        return None;
    }
    let mut words = vec![0u32; vocab_size.div_ceil(32)];
    let idx = token as usize;
    words[idx / 32] |= 1u32 << (idx % 32);
    Some(TokenBitmaskRef {
        vocab_size: vocab_size as u32,
        words,
    })
}

fn admit_job<B: ModelBackend>(
    state: &mut EngineState<B>,
    job: SubmittedJob,
    now_secs: u64,
) -> Result<ActiveSlot> {
    let started = Instant::now();
    let (handle, resident_model_id) = ensure_model_loaded_locked(state, &job.request)?;
    if interactive_think(&job.request)
        && let Some(previous) = state.recent_prompts.select_model(&resident_model_id)
    {
        for index in 0..system_prefix::SLOTS {
            drop_anchor(state, &system_prefix::key(&previous, index));
        }
    }
    let model_context_tokens = state.backend.model_context_tokens(handle).unwrap_or(4_096);

    let dialect = if job.request.messages.is_empty() {
        ThinkingDialect::None
    } else {
        state
            .backend
            .thinking_dialect_override(handle)
            .unwrap_or_else(|| ThinkingDialect::from_model_id(&job.request.model_id))
    };
    let fsm = ThinkingBudgetFsm::new(dialect, job.request.thinking_mode);
    let base_prompt = if !job.request.messages.is_empty() {
        state.backend.apply_chat_template_with_effort(
            handle,
            &job.request.messages,
            true,
            job.request.reasoning_effort.as_deref(),
        )?
    } else {
        job.request.prompt.clone()
    };
    let prefix = fsm.prompt_prefix();
    let open_marker = fsm.dialect().open_marker();
    let close_marker = fsm.dialect().close_marker();
    let full_prompt = if prefix.is_empty() || base_prompt.ends_with(prefix) {
        base_prompt
    } else if !open_marker.is_empty()
        && (base_prompt.ends_with(open_marker) || base_prompt.trim_end().ends_with(open_marker))
    {
        format!("{base_prompt}\n{close_marker}")
    } else {
        format!("{base_prompt}{prefix}")
    };

    let (matcher, vocab_size) =
        if job.request.grammar.kind != lokalbot_infer_proto::GrammarKind::None {
            let factory = grammar_factory_locked(state, handle)?;
            let vocab_size = factory.vocab_size();
            let matcher = GrammarMatcher::from_spec(&factory, &job.request.grammar)?;
            (matcher, vocab_size)
        } else {
            (None, 0)
        };
    let mut tokens = if full_prompt.is_empty() && !job.request.prompt_suffix_tokens.is_empty() {
        Vec::new()
    } else {
        state.backend.tokenize(handle, &full_prompt, true, true)?
    };
    if !job.request.prompt_suffix_tokens.is_empty() {
        tokens.extend_from_slice(&job.request.prompt_suffix_tokens);
    }
    if tokens.is_empty() {
        tokens.push(1);
    }
    let open_think_tokens = if matcher.is_some()
        && fsm.phase() == ThinkingPhase::WaitingOpen
        && !open_marker.is_empty()
    {
        state
            .backend
            .tokenize(handle, open_marker, false, true)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let close_think_tokens_len = if close_marker.is_empty() {
        0
    } else {
        state
            .backend
            .tokenize(handle, close_marker, false, true)
            .map_or(1, |v| v.len().max(1) as u32)
    };
    let prompt_tokens = tokens.len() as u32;

    let slot_id = state.scheduler.allocate_slot(
        job.job_id,
        job.request.role,
        job.request.priority,
        job.request.conversation_id.as_deref(),
        prompt_tokens,
        now_secs,
    );
    let _ = state
        .grammars
        .get_or_compile(&job.request.model_id, &job.request.grammar, |spec| {
            spec.payload.as_ref().map_or(0, String::len)
        });

    let prefill_end = if job.request.prefill_only && job.request.role != Role::Autocomplete {
        tokens.len()
    } else {
        tokens.len().saturating_sub(1)
    };
    let slot_key = (handle, slot_id);
    let kv_setup = (|| -> Result<(u32, Option<usize>, Option<usize>, bool)> {
        let mut cached_tokens = 0u32;
        let mut shared_sequence = None;
        let user_prefix = job.request.flags.user_prefix_bytes();
        let user_bounds = if user_prefix
            && !job.request.skip_kv_reuse
            && job.request.shared_prefix_key.is_some()
            && !state.backend.supports_partial_kv_rollback(handle)
        {
            user_prefix_bounds(
                &mut state.backend,
                handle,
                &job.request,
                &full_prompt,
                &tokens[..prefill_end],
            )
        } else {
            None
        };
        let user_end = user_bounds.map(|(_, end)| end);
        if !job.request.skip_kv_reuse
            && (!user_prefix || user_end.is_some())
            && let Some(prefix_key) = &job.request.shared_prefix_key
        {
            let key = AnchorKey {
                model_hash: resident_model_id.clone(),
                prefix_key: format!("explicit:{prefix_key}"),
            };
            if let Some(anchor) = state.anchors.lookup(&key).cloned() {
                let tokens_match = state.anchor_tokens.get(&anchor.id).is_some_and(|saved| {
                    saved.len() == anchor.token_count as usize
                        && saved.len() <= user_end.unwrap_or(prefill_end)
                        && tokens.starts_with(saved)
                });
                if tokens_match {
                    state.slot_live_tokens.remove(&slot_key);
                    if let Ok(restored) = state
                        .backend
                        .restore_prefix_anchor(handle, slot_id, anchor.id)
                        && restored == anchor.token_count
                    {
                        cached_tokens = restored;
                        state
                            .slot_live_tokens
                            .insert(slot_key, tokens[..restored as usize].to_vec());
                    }
                }
            }
        }
        let hit_explicit_anchor = cached_tokens > 0;
        if !job.request.skip_kv_reuse && cached_tokens == 0 && prefill_end > 0 {
            let live_lcp = state
                .slot_live_tokens
                .get(&slot_key)
                .map(|prev| (common_prefix_len(&tokens[..prefill_end], prev), prev.len()));
            if let Some((lcp, prev_len)) = live_lcp
                && lcp > 0
            {
                if lcp == prev_len {
                    cached_tokens = lcp as u32;
                } else if state
                    .backend
                    .truncate_slot_kv(handle, slot_id, lcp as u32)?
                {
                    if let Some(live) = state.slot_live_tokens.get_mut(&slot_key) {
                        live.truncate(lcp);
                    }
                    cached_tokens = lcp as u32;
                }
            }
        }
        let retained_live_tokens = if hit_explicit_anchor {
            0
        } else {
            cached_tokens as usize
        };
        if !job.request.skip_kv_reuse
            && cached_tokens == 0
            && prefill_end > 0
            && let Some((checkpoint, cp_len)) =
                state.slot_checkpoints.get(&slot_key).and_then(|list| {
                    list.iter()
                        .filter(|cp| {
                            !cp.tokens.is_empty()
                                && cp.tokens.len() <= prefill_end
                                && tokens[..cp.tokens.len()] == cp.tokens[..]
                        })
                        .max_by_key(|cp| cp.tokens.len())
                        .map(|cp| (cp.state, cp.tokens.len()))
                })
            && match checkpoint {
                CheckpointState::Sequence { slot, .. } => state
                    .backend
                    .copy_slot_kv(handle, slot, slot_id)
                    .unwrap_or(false),
                CheckpointState::Snapshot(id) => state
                    .backend
                    .restore_prefix_anchor(handle, slot_id, id)
                    .is_ok_and(|n| n as usize == cp_len),
            }
        {
            if let CheckpointState::Sequence { slot, .. } = checkpoint {
                shared_sequence = Some(slot);
            }
            cached_tokens = cp_len as u32;
            state
                .slot_live_tokens
                .insert(slot_key, tokens[..cached_tokens as usize].to_vec());
        }
        let mut system_end = None;
        let mut rejoin_splits = false;
        if cached_tokens == 0
            && interactive_think(&job.request)
            && let Some((system_len, user_end)) = user_bounds
        {
            cached_tokens =
                restore_system_prefix(state, slot_key, &resident_model_id, &tokens, user_end);
            rejoin_splits = cached_tokens > 0;
            system_end = state
                .recent_prompts
                .boundary(
                    &state.anchor_tokens,
                    &tokens[..system_len],
                    user_end,
                    state.backend.prefill_splits_are_exact(),
                )
                .filter(|&end| end > cached_tokens as usize);
        }
        if cached_tokens == 0 {
            state.backend.clear_slot_kv(handle, slot_id, 0)?;
            state.slot_live_tokens.entry(slot_key).or_default().clear();
        }
        if let Some(checkpoints) = state.slot_checkpoints.get_mut(&slot_key) {
            let mut available = model_context_tokens
                .saturating_sub(prompt_tokens)
                .saturating_sub(job.request.max_answer_tokens)
                as usize;
            for cp in checkpoints.iter_mut() {
                if let CheckpointState::Sequence {
                    slot,
                    shares_live_kv,
                } = &mut cp.state
                {
                    *shares_live_kv = shared_sequence == Some(*slot)
                        || (*shares_live_kv && cp.tokens.len() <= retained_live_tokens);
                    if *shares_live_kv {
                        continue;
                    }
                    if cp.tokens.len() <= available {
                        available -= cp.tokens.len();
                    } else {
                        state.backend.clear_slot_kv(handle, *slot, 0)?;
                        cp.tokens.clear();
                    }
                }
            }
            checkpoints.retain(|cp| !cp.tokens.is_empty());
        }
        let prefix_anchor_end = if user_prefix {
            user_end.filter(|&end| end > cached_tokens as usize)
        } else if !hit_explicit_anchor
            && !job.request.skip_kv_reuse
            && job.request.shared_prefix_key.is_some()
            && job.request.shared_prefix_bytes > 0
            && prefill_end > 0
        {
            let mut valid_cut = (job.request.shared_prefix_bytes as usize).min(full_prompt.len());
            while valid_cut > 0 && !full_prompt.is_char_boundary(valid_cut) {
                valid_cut -= 1;
            }
            let prefix_len = if valid_cut > 0 {
                let pt = state
                    .backend
                    .tokenize(handle, &full_prompt[..valid_cut], true, true)?;
                pt.len().clamp(1, prefill_end)
            } else {
                prefill_end
            };
            (prefix_len > cached_tokens as usize).then_some(prefix_len)
        } else {
            None
        };
        Ok((cached_tokens, prefix_anchor_end, system_end, rejoin_splits))
    })();
    let (cached_tokens, prefix_anchor_end, system_end, rejoin_splits) = match kv_setup {
        Ok(setup) => setup,
        Err(err) => {
            state.scheduler.release_slot(job.job_id);
            return Err(err);
        }
    };

    let refs = state
        .active_model_refs
        .entry(resident_model_id.clone())
        .or_insert(0);
    *refs = refs.saturating_add(1);
    state.arena.set_pinned(&resident_model_id, true);

    let mut prefill_end = prefill_end;
    if job.request.role == Role::Autocomplete
        && !job.request.prefill_only
        && job.request.shared_prefix_key.is_none()
    {
        let remaining = prefill_end.saturating_sub(cached_tokens as usize);
        if state.backend.supports_partial_kv_rollback(handle) {
            prefill_end -= remaining % PREFILL_CHUNK_TOKENS as usize;
        } else if cached_tokens > 0 && remaining < AUTOCOMPLETE_TAIL_TOKENS as usize {
            prefill_end = cached_tokens as usize;
        }
    }
    let stage = if job.request.prefill_only || (cached_tokens as usize) < prefill_end {
        SlotStage::Prefill {
            cursor: cached_tokens as usize,
            prefix_anchor_end,
            system_end,
            rejoin_splits,
            prefill_end,
        }
    } else {
        let pending_token = *tokens.last().unwrap_or(&1);
        let draft = build_draft_controller(&state.backend, handle, &job.request);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        SlotStage::Decode {
            pending_token,
            generated_tokens: 0,
            thinking_tokens: 0,
            answer_tokens: 0,
            draft_accepted: 0,
            draft_proposed: 0,
            first_word_confidence: 0.0,
            step_idx: 0,
            ttft_ms: elapsed_ms,
            prompt_ms: elapsed_ms,
            decode_started: Instant::now(),
            history: tokens.clone(),
            draft,
        }
    };

    Ok(ActiveSlot {
        job_id: job.job_id,
        request: job.request,
        handle,
        resident_model_id,
        slot_id,
        abort_flag: job.abort_flag,
        sender: job.sender,
        started,
        tokens,
        prompt_tokens,
        cached_tokens,
        pos: cached_tokens,
        fsm,
        matcher,
        utf8: Utf8StreamDecoder::default(),
        vocab_size,
        open_think_tokens,
        open_think_idx: 0,
        close_think_tokens_len,
        model_context_tokens,
        stage,
    })
}

fn finish_slot<B: ModelBackend>(
    state: &mut EngineState<B>,
    worker: &SharedWorker,
    slot: ActiveSlot,
    outcome: Result<()>,
) {
    if let Some(count) = state.active_model_refs.get_mut(&slot.resident_model_id) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            state.active_model_refs.remove(&slot.resident_model_id);
            state.arena.set_pinned(&slot.resident_model_id, false);
        }
    }
    state.scheduler.finish_active(slot.job_id);
    cleanup_inbox_job(worker, slot.job_id, slot.request.request_id);
    let _ = slot.sender.send(StreamItem::Finished(outcome));
}

fn run_prefill_step<B: ModelBackend>(
    state_lock: &Arc<Mutex<EngineState<B>>>,
    worker: &Arc<SharedWorker>,
    slot: &mut ActiveSlot,
) -> Result<bool> {
    let SlotStage::Prefill {
        cursor,
        prefix_anchor_end,
        system_end,
        rejoin_splits,
        prefill_end,
    } = &mut slot.stage
    else {
        return Ok(false);
    };
    let chunk_limit = match *prefix_anchor_end {
        Some(anchor_end) if *cursor < anchor_end => anchor_end,
        _ => *prefill_end,
    };
    let slice_cap = match slot.request.priority {
        Priority::Processing | Priority::Background => 512usize,
        Priority::Interactive | Priority::Autocomplete => PREFILL_CHUNK_TOKENS as usize,
    };
    let slice_end = if *rejoin_splits {
        system_prefix::next_split(*cursor)
    } else {
        *cursor + slice_cap
    };
    let end = match *system_end {
        Some(system_end) if *cursor < system_end => slice_end.min(chunk_limit).min(system_end),
        _ => slice_end.min(chunk_limit),
    };
    let chunk = &slot.tokens[*cursor..end];

    let mut processed = 0usize;
    if !chunk.is_empty() {
        {
            let mut inbox = worker.inbox.lock();
            inbox.active_prefill_priority = Some(slot.request.priority);
            worker.yield_signal.store(false, Ordering::Release);
        }

        let progress = {
            let mut state = state_lock.lock();
            state
                .scheduler
                .begin_active(slot.request.priority, WorkPhase::Prefill);
            state
                .backend
                .set_abort_flag(slot.handle, Some(Arc::clone(&slot.abort_flag)))?;
            let res = state.backend.prefill_chunk(
                slot.handle,
                slot.slot_id,
                chunk,
                &[],
                slot.pos,
                &worker.yield_signal,
            );
            let _ = state.backend.set_abort_flag(slot.handle, None);
            res
        };

        worker.inbox.lock().active_prefill_priority = None;

        let progress = match progress {
            Ok(p) => p,
            Err(err) => {
                state_lock
                    .lock()
                    .slot_live_tokens
                    .remove(&(slot.handle, slot.slot_id));
                return Err(err);
            }
        };
        processed = (progress.tokens_processed as usize).min(chunk.len());
        {
            let mut state = state_lock.lock();
            state
                .slot_live_tokens
                .entry((slot.handle, slot.slot_id))
                .or_default()
                .extend_from_slice(&chunk[..processed]);
        }
        *cursor = cursor.saturating_add(processed);
        slot.pos = progress.next_position;
        *rejoin_splits = false;
    }

    let at_system_end = system_end.is_some_and(|end| end == *cursor);
    if at_system_end {
        *system_end = None;
        *rejoin_splits = true;
        save_system_prefix(&mut state_lock.lock(), slot);
    }
    let SlotStage::Prefill {
        cursor,
        prefix_anchor_end,
        prefill_end,
        ..
    } = &mut slot.stage
    else {
        return Ok(false);
    };

    if let Some(anchor_end) = *prefix_anchor_end
        && *cursor >= anchor_end
    {
        if let Some(prefix_key) = &slot.request.shared_prefix_key {
            let mut state = state_lock.lock();
            let key = AnchorKey {
                model_hash: slot.resident_model_id.clone(),
                prefix_key: format!("explicit:{prefix_key}"),
            };
            let anchor_tokens = slot.pos.min(anchor_end as u32);
            if let Ok((anchor_id, saved_bytes)) = state.backend.save_prefix_anchor(
                slot.handle,
                slot.slot_id,
                anchor_tokens,
                key.clone(),
            ) {
                state
                    .anchor_tokens
                    .insert(anchor_id, slot.tokens[..anchor_tokens as usize].to_vec());
                let evicted =
                    state
                        .anchors
                        .insert_with_id(anchor_id, key, anchor_tokens, saved_bytes.max(1));
                for evicted_id in evicted {
                    state.anchor_tokens.remove(&evicted_id);
                    let _ = state.backend.evict_prefix_anchor(evicted_id);
                }
                if interactive_think(&slot.request)
                    && slot.request.flags.user_prefix_bytes()
                    && state.anchor_tokens.contains_key(&anchor_id)
                {
                    state.recent_prompts.remember(anchor_id);
                }
            }
        }
        *prefix_anchor_end = None;
    }

    if *cursor >= *prefill_end || processed == 0 {
        if *cursor >= *prefill_end
            && !slot.request.flags.user_prefix_bytes()
            && !slot.request.skip_kv_reuse
            && (AUTO_CHECKPOINT_MIN_TOKENS..=AUTO_CHECKPOINT_MAX_TOKENS).contains(prefill_end)
        {
            let mut state = state_lock.lock();
            if !state.backend.supports_partial_kv_rollback(slot.handle) {
                let slot_key = (slot.handle, slot.slot_id);
                let target_tokens = &slot.tokens[..*prefill_end];
                let already_saved = state
                    .slot_checkpoints
                    .get(&slot_key)
                    .is_some_and(|list| list.iter().any(|cp| cp.tokens == target_tokens));
                if !already_saved {
                    let ring_slot = {
                        let c = state.slot_checkpoint_cursor.entry(slot_key).or_insert(0);
                        let chosen = *c % AUTOCOMPLETE_HISTORY.len();
                        *c = c.wrapping_add(1);
                        chosen
                    };
                    let seq = AUTOCOMPLETE_HISTORY[ring_slot];
                    let saved = if slot.request.role == Role::Autocomplete
                        && state
                            .backend
                            .copy_slot_kv(slot.handle, slot.slot_id, seq)
                            .unwrap_or(false)
                    {
                        Some(CheckpointState::Sequence {
                            slot: seq,
                            shares_live_kv: true,
                        })
                    } else {
                        let key = AnchorKey {
                            model_hash: slot.resident_model_id.clone(),
                            prefix_key: format!(
                                "auto:{}:{}:{}",
                                slot.handle.0, slot.slot_id.0, ring_slot
                            ),
                        };
                        state
                            .backend
                            .save_prefix_anchor(slot.handle, slot.slot_id, *prefill_end as u32, key)
                            .ok()
                            .map(|(id, _)| CheckpointState::Snapshot(id))
                    };
                    let list = state.slot_checkpoints.entry(slot_key).or_default();
                    list.retain(|cp| cp.ring_slot != ring_slot);
                    if let Some(saved) = saved {
                        list.push(SlotPromptCheckpoint {
                            ring_slot,
                            tokens: target_tokens.to_vec(),
                            state: saved,
                        });
                    }
                }
            }
        }
        let elapsed_ms = slot.started.elapsed().as_secs_f64() * 1_000.0;
        if slot.request.prefill_only {
            let _ = slot.sender.send(StreamItem::Event(InferEvent {
                request_id: slot.request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    prompt_tokens: slot.prompt_tokens,
                    cached_tokens: slot.cached_tokens,
                    ttft_ms: elapsed_ms,
                    prompt_ms: elapsed_ms,
                    ..Default::default()
                },
                error: None,
                token_prob: None,
            }));
            return Ok(true);
        }
        let pending_token = *slot.tokens.last().unwrap_or(&1);
        let draft = {
            let state = state_lock.lock();
            build_draft_controller(&state.backend, slot.handle, &slot.request)
        };
        slot.stage = SlotStage::Decode {
            pending_token,
            generated_tokens: 0,
            thinking_tokens: 0,
            answer_tokens: 0,
            draft_accepted: 0,
            draft_proposed: 0,
            first_word_confidence: 0.0,
            step_idx: 0,
            ttft_ms: elapsed_ms,
            prompt_ms: elapsed_ms,
            decode_started: Instant::now(),
            history: slot.tokens.clone(),
            draft,
        };
    }
    Ok(false)
}

fn build_draft_controller<B: ModelBackend>(
    backend: &B,
    handle: ModelHandle,
    request: &InferRequest,
) -> SpecDraftController {
    if let Some(mode) = backend.active_spec_mode(handle) {
        match backend.draft_block_limit(handle) {
            Some(limit) => SpecDraftController::with_mode_and_limit(mode, limit),
            None => SpecDraftController::with_mode(mode),
        }
    } else if request.flags.enable_speculative() {
        SpecDraftController::with_mode(SpecMode::NgramMod)
    } else {
        SpecDraftController::for_model(&request.model_id, false)
    }
}

fn flush_slot_tail(slot: &mut ActiveSlot) {
    let tail_utf8 = slot.utf8.finish();
    if !tail_utf8.is_empty() {
        match slot.fsm.on_token(&tail_utf8) {
            ThinkingAction::EmitThinking(text) => {
                if slot.request.flags.stream_thinking() && !text.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::ThinkingDelta,
                        text,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::EmitAnswer(text) => {
                if !text.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::EmitThinkingAndAnswer { thinking, answer } => {
                if slot.request.flags.stream_thinking() && !thinking.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::ThinkingDelta,
                        text: thinking,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
                if !answer.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text: answer,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::InjectCloseAndSwitchToAnswer(_) | ThinkingAction::Suppress => {}
        }
    }
    if let Some(action) = slot.fsm.flush() {
        match action {
            ThinkingAction::EmitThinking(text) => {
                if slot.request.flags.stream_thinking() && !text.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::ThinkingDelta,
                        text,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::EmitAnswer(text) => {
                if !text.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::EmitThinkingAndAnswer { thinking, answer } => {
                if slot.request.flags.stream_thinking() && !thinking.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::ThinkingDelta,
                        text: thinking,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
                if !answer.is_empty() {
                    let _ = slot.sender.send(StreamItem::Event(InferEvent {
                        request_id: slot.request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text: answer,
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    }));
                }
            }
            ThinkingAction::InjectCloseAndSwitchToAnswer(_) | ThinkingAction::Suppress => {}
        }
    }
}

fn inject_close_sequence<B: ModelBackend>(
    state: &mut EngineState<B>,
    slot_key: (ModelHandle, SlotId),
    slot_pos: &mut u32,
    pending_token: &mut i32,
    history: &mut Vec<i32>,
    sampled_tok: i32,
    close_seq: &str,
) -> Result<()> {
    let (target_handle, slot_id) = slot_key;
    let close_tokens = state
        .backend
        .tokenize(target_handle, close_seq, false, true)?;
    let mut sequence = Vec::with_capacity(1 + close_tokens.len());
    sequence.push(sampled_tok);
    sequence.extend_from_slice(&close_tokens);
    if sequence.len() > 1 {
        let prefill_slice = &sequence[..sequence.len() - 1];
        let no_yield = AtomicBool::new(false);
        let progress = state.backend.prefill_chunk(
            target_handle,
            slot_id,
            prefill_slice,
            &[],
            *slot_pos,
            &no_yield,
        )?;
        let added = (progress.tokens_processed as usize).min(prefill_slice.len());
        state
            .slot_live_tokens
            .entry((target_handle, slot_id))
            .or_default()
            .extend_from_slice(&prefill_slice[..added]);
        *slot_pos = progress.next_position;
    }
    *pending_token = *sequence.last().unwrap_or(&sampled_tok);
    history.extend_from_slice(&close_tokens);
    Ok(())
}

fn run_decode_batch_step<B: ModelBackend>(
    state_lock: &Arc<Mutex<EngineState<B>>>,
    active: &mut [ActiveSlot],
    batch_indices: &[usize],
) -> Vec<(usize, Result<()>)> {
    let mut completed: Vec<(usize, Result<()>)> = Vec::new();
    let Some(&first_idx) = batch_indices.first() else {
        return completed;
    };
    let target_handle = active[first_idx].handle;
    let lead_priority = active[first_idx].request.priority;
    let drafter = NgramDrafter::default();

    let mut state = state_lock.lock();
    state
        .scheduler
        .begin_active(lead_priority, WorkPhase::Decode);

    let mut valid_indices: Vec<usize> = Vec::with_capacity(batch_indices.len());
    let mut steps: Vec<DecodeSlotStep> = Vec::with_capacity(batch_indices.len());
    let mut masks: Vec<Option<TokenBitmaskRef>> = Vec::with_capacity(batch_indices.len());
    let mut single_slot_row_masks: Option<Vec<TokenBitmaskRef>> = None;
    let abort_installed = if batch_indices.len() == 1 {
        let _ = state.backend.set_abort_flag(
            target_handle,
            Some(Arc::clone(&active[batch_indices[0]].abort_flag)),
        );
        true
    } else {
        false
    };

    for &idx in batch_indices {
        let slot = &mut active[idx];
        let SlotStage::Decode {
            pending_token,
            thinking_tokens,
            answer_tokens,
            step_idx,
            history,
            draft,
            ..
        } = &slot.stage
        else {
            continue;
        };
        let max_steps = slot.request.max_answer_tokens.max(1);
        let remaining_after_one =
            max_steps.saturating_sub(*answer_tokens).saturating_sub(1) as usize;
        let prompt_prefix = if *step_idx == 0 && slot.request.role == Role::Autocomplete {
            slot.tokens
                .get(slot.pos as usize..slot.tokens.len().saturating_sub(1))
                .unwrap_or_default()
                .to_vec()
        } else {
            Vec::new()
        };
        let can_propose_spec = prompt_prefix.is_empty()
            && batch_indices.len() == 1
            && slot.request.n_probs == 0
            && draft.active_mode() != SpecMode::Disabled
            && state.backend.supports_partial_kv_rollback(target_handle);
        let spec_cap = if !can_propose_spec {
            0
        } else if slot.fsm.phase() == ThinkingPhase::Answer {
            draft.current_draft_len().min(remaining_after_one)
        } else if slot.fsm.phase() == ThinkingPhase::InThinking
            && draft.active_mode() == SpecMode::DFlash2
        {
            let think_cap = match slot.request.thinking_mode {
                ThinkingMode::BudgetTokens(limit) => limit
                    .saturating_sub(slot.fsm.thinking_tokens())
                    .saturating_sub(1)
                    as usize,
                ThinkingMode::ModelDefault => {
                    let default_cap = slot.model_context_tokens.saturating_sub(
                        slot.prompt_tokens
                            .saturating_add(max_steps)
                            .saturating_add(slot.close_think_tokens_len),
                    );
                    default_cap
                        .saturating_sub(*thinking_tokens)
                        .saturating_sub(1) as usize
                }
                ThinkingMode::HardOff => 0,
            };
            draft.current_draft_len().min(think_cap)
        } else {
            0
        };
        let propose_raw = |state: &mut EngineState<B>, cap: usize| -> Vec<i32> {
            if cap == 0 {
                return Vec::new();
            }
            if draft.active_mode() == SpecMode::DFlash2 {
                state
                    .backend
                    .propose_draft_tokens(
                        target_handle,
                        slot.slot_id,
                        slot.pos,
                        *pending_token,
                        cap,
                    )
                    .unwrap_or_default()
            } else {
                drafter.propose_up_to(history, cap)
            }
        };

        let mut proposals = Vec::new();
        let grammar_mask = if let Some(m) = slot.matcher.as_mut()
            && m.needs_mask()
        {
            if slot.fsm.grammar_active() {
                if spec_cap > 0 {
                    let raw = propose_raw(&mut state, spec_cap);
                    if raw.is_empty() {
                        match m.build_bitmask() {
                            Ok(mask) => Some(mask),
                            Err(err) => {
                                completed.push((idx, Err(err)));
                                continue;
                            }
                        }
                    } else {
                        match m.speculative_bitmasks(&raw) {
                            Ok((valid, row_masks)) => {
                                if !valid.is_empty() && row_masks.len() == valid.len() + 1 {
                                    proposals = valid;
                                    single_slot_row_masks = Some(row_masks);
                                    None
                                } else {
                                    row_masks.into_iter().next()
                                }
                            }
                            Err(err) => {
                                completed.push((idx, Err(err)));
                                continue;
                            }
                        }
                    }
                } else {
                    match m.build_bitmask() {
                        Ok(mask) => Some(mask),
                        Err(err) => {
                            completed.push((idx, Err(err)));
                            continue;
                        }
                    }
                }
            } else if slot.fsm.phase() == ThinkingPhase::WaitingOpen {
                if slot.fsm.is_buffering_open() {
                    slot.open_think_tokens
                        .get(slot.open_think_idx)
                        .and_then(|&tok| singleton_mask(slot.vocab_size, tok))
                } else {
                    match m.build_bitmask() {
                        Ok(mut mask) => {
                            if let Some(&open_id) = slot.open_think_tokens.first()
                                && open_id >= 0
                                && (open_id as usize) < mask.vocab_size as usize
                            {
                                let bit_idx = open_id as usize;
                                mask.words[bit_idx / 32] |= 1u32 << (bit_idx % 32);
                            }
                            Some(mask)
                        }
                        Err(err) => {
                            completed.push((idx, Err(err)));
                            continue;
                        }
                    }
                }
            } else {
                if spec_cap > 0 {
                    let raw = propose_raw(&mut state, spec_cap);
                    let mut sim_fsm = slot.fsm.clone();
                    let mut sim_utf8 = slot.utf8.clone();
                    for tok in raw {
                        if state.backend.is_eog(target_handle, tok) {
                            break;
                        }
                        let Ok(bytes) = state.backend.token_to_bytes(target_handle, tok, true)
                        else {
                            break;
                        };
                        let piece = sim_utf8.push(&bytes);
                        if !piece.is_empty() {
                            let action = sim_fsm.on_token(&piece);
                            if sim_fsm.phase() != ThinkingPhase::InThinking
                                || matches!(
                                    action,
                                    ThinkingAction::EmitAnswer(_)
                                        | ThinkingAction::EmitThinkingAndAnswer { .. }
                                        | ThinkingAction::InjectCloseAndSwitchToAnswer(_)
                                )
                            {
                                break;
                            }
                        }
                        proposals.push(tok);
                    }
                }
                None
            }
        } else {
            if spec_cap > 0 {
                proposals = propose_raw(&mut state, spec_cap);
            }
            None
        };
        steps.push(DecodeSlotStep {
            slot: slot.slot_id,
            position: slot.pos,
            prompt_prefix,
            rows: DecodeRows::Exact {
                pending_token: *pending_token,
                acceptable_proposals: proposals,
            },
            sampling: slot.request.sampling,
            n_probs: slot.request.n_probs,
            compute_confidence: *step_idx == 0,
        });
        masks.push(grammar_mask);
        valid_indices.push(idx);
    }

    if valid_indices.is_empty() {
        if abort_installed {
            let _ = state.backend.set_abort_flag(target_handle, None);
        }
        return completed;
    }

    let outcomes = if let Some(row_masks) = single_slot_row_masks.as_deref()
        && steps.len() == 1
    {
        state
            .backend
            .verify_and_sample_masked(target_handle, &steps[0], row_masks)
            .map(|o| vec![o])
    } else {
        state
            .backend
            .verify_and_sample(target_handle, &steps, &masks)
    };
    if abort_installed {
        let _ = state.backend.set_abort_flag(target_handle, None);
    }

    let outcomes = match outcomes {
        Ok(list) => list,
        Err(err) => {
            let msg = err.to_string();
            for &idx in &valid_indices {
                state
                    .slot_live_tokens
                    .remove(&(target_handle, active[idx].slot_id));
                completed.push((idx, Err(anyhow!("{msg}"))));
            }
            return completed;
        }
    };

    for ((&idx, step), outcome) in valid_indices.iter().zip(steps).zip(outcomes) {
        let slot = &mut active[idx];
        let max_steps = slot.request.max_answer_tokens.max(1);
        let model_default_thinking_cap = slot.model_context_tokens.saturating_sub(
            slot.prompt_tokens
                .saturating_add(max_steps)
                .saturating_add(slot.close_think_tokens_len),
        );
        let SlotStage::Decode {
            pending_token,
            generated_tokens,
            thinking_tokens,
            answer_tokens,
            draft_accepted,
            draft_proposed,
            first_word_confidence,
            step_idx,
            ttft_ms,
            prompt_ms,
            decode_started,
            history,
            draft,
        } = &mut slot.stage
        else {
            continue;
        };

        if !step.prompt_prefix.is_empty() {
            *ttft_ms = slot.started.elapsed().as_secs_f64() * 1_000.0;
            *prompt_ms = *ttft_ms;
            *decode_started = Instant::now();
        }
        let live = state
            .slot_live_tokens
            .entry((target_handle, slot.slot_id))
            .or_default();
        live.extend_from_slice(&step.prompt_prefix);
        live.extend_from_slice(&outcome.committed_tokens);
        slot.pos = slot
            .pos
            .saturating_add(step.prompt_prefix.len() as u32)
            .saturating_add(outcome.committed_tokens.len() as u32);
        *draft_proposed =
            draft_proposed.saturating_add(outcome.verdict.proposed_tokens.len() as u32);
        *draft_accepted = draft_accepted.saturating_add(outcome.verdict.accepted_prefix);
        let _ = draft.record_step(
            outcome.verdict.proposed_tokens.len() as u32,
            outcome.verdict.accepted_prefix,
        );
        if *step_idx == 0
            && let Some(conf) = outcome.first_word_confidence
        {
            *first_word_confidence = conf;
        }
        *step_idx = step_idx.saturating_add(1);

        let mut step_emitted = Vec::with_capacity(outcome.committed_tokens.len());
        if outcome.committed_tokens.len() > 1 {
            step_emitted.extend_from_slice(&outcome.committed_tokens[1..]);
        }
        step_emitted.push(outcome.emitted_token);

        let mut stop_now = false;
        let mut hit_length_limit = false;
        let mut slot_err: Option<anyhow::Error> = None;
        let last_emitted_idx = step_emitted.len().saturating_sub(1);
        for (emit_pos, tok) in step_emitted.into_iter().enumerate() {
            if state.backend.is_eog(target_handle, tok) {
                stop_now = true;
                break;
            }
            history.push(tok);
            let piece_bytes =
                match state
                    .backend
                    .token_to_bytes(target_handle, tok, !slot.fsm.grammar_active())
                {
                    Ok(b) => b,
                    Err(err) => {
                        slot_err = Some(err);
                        stop_now = true;
                        break;
                    }
                };
            let token_prob = if slot.request.n_probs > 0 && emit_pos == last_emitted_idx {
                let mut top_candidates = Vec::with_capacity(outcome.top_logprobs.len());
                for &(cand_id, cand_lp) in &outcome.top_logprobs {
                    let cand_bytes = if state.backend.is_eog(target_handle, cand_id) {
                        Vec::new()
                    } else {
                        state
                            .backend
                            .token_to_bytes(target_handle, cand_id, false)
                            .unwrap_or_default()
                    };
                    top_candidates.push(TokenCandidateProb {
                        id: cand_id,
                        bytes: cand_bytes,
                        logprob: cand_lp,
                    });
                }
                Some(TokenProbStep {
                    id: tok,
                    bytes: piece_bytes.clone(),
                    logprob: outcome.emitted_logprob.unwrap_or(0.0),
                    top_logprobs: top_candidates,
                })
            } else {
                None
            };

            let phase_before = slot.fsm.phase();
            let open_idx_before = slot.open_think_idx;
            let piece = slot.utf8.push(&piece_bytes);

            if piece.is_empty() {
                if phase_before == ThinkingPhase::Answer {
                    *answer_tokens = answer_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    if let Some(m) = slot.matcher.as_mut()
                        && let Err(err) = m.consume_token(tok, &piece_bytes)
                    {
                        slot_err = Some(err);
                        stop_now = true;
                        break;
                    }
                    if token_prob.is_some() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::AnswerDelta,
                            text: String::new(),
                            stats: InferStats::default(),
                            error: None,
                            token_prob,
                        }));
                    }
                    *pending_token = tok;
                    if slot
                        .matcher
                        .as_ref()
                        .is_some_and(GrammarMatcher::is_finished)
                    {
                        stop_now = true;
                        break;
                    }
                    if *answer_tokens >= max_steps {
                        hit_length_limit = true;
                        stop_now = true;
                        break;
                    }
                } else {
                    *thinking_tokens = thinking_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    *pending_token = tok;
                }
                continue;
            }

            match slot.fsm.on_token(&piece) {
                ThinkingAction::EmitThinking(text) => {
                    *thinking_tokens = thinking_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    if slot.request.flags.stream_thinking() && !text.is_empty() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::ThinkingDelta,
                            text,
                            stats: InferStats::default(),
                            error: None,
                            token_prob: None,
                        }));
                    }
                    *pending_token = tok;
                    if slot.request.thinking_mode == ThinkingMode::ModelDefault
                        && *thinking_tokens >= model_default_thinking_cap
                    {
                        let close_seq = slot.fsm.dialect().close_marker().to_string();
                        if !close_seq.is_empty() {
                            let required_after_close =
                                slot.pos.saturating_add(1 + slot.close_think_tokens_len);
                            if required_after_close > slot.model_context_tokens {
                                hit_length_limit = true;
                                stop_now = true;
                                break;
                            }
                            if let Err(err) = inject_close_sequence(
                                &mut state,
                                (target_handle, slot.slot_id),
                                &mut slot.pos,
                                pending_token,
                                history,
                                tok,
                                &close_seq,
                            ) {
                                slot_err = Some(err);
                                stop_now = true;
                                break;
                            }
                            let _ = slot.fsm.on_token(&close_seq);
                        }
                    }
                }
                ThinkingAction::EmitAnswer(text) => {
                    *answer_tokens = answer_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    slot.open_think_idx = 0;
                    if let Some(m) = slot.matcher.as_mut() {
                        let res = if phase_before == ThinkingPhase::Answer
                            || (phase_before == ThinkingPhase::WaitingOpen && open_idx_before == 0)
                        {
                            m.consume_token(tok, &piece_bytes)
                        } else {
                            m.consume_bytes(text.as_bytes())
                        };
                        if let Err(err) = res {
                            slot_err = Some(err);
                            stop_now = true;
                            break;
                        }
                    }
                    if !text.is_empty() || token_prob.is_some() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::AnswerDelta,
                            text,
                            stats: InferStats::default(),
                            error: None,
                            token_prob,
                        }));
                    }
                    *pending_token = tok;
                    if slot
                        .matcher
                        .as_ref()
                        .is_some_and(GrammarMatcher::is_finished)
                    {
                        stop_now = true;
                        break;
                    }
                    if *answer_tokens >= max_steps {
                        hit_length_limit = true;
                        stop_now = true;
                        break;
                    }
                }
                ThinkingAction::EmitThinkingAndAnswer { thinking, answer } => {
                    *thinking_tokens = thinking_tokens.saturating_add(1);
                    *answer_tokens = answer_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    slot.open_think_idx = 0;
                    if slot.request.flags.stream_thinking() && !thinking.is_empty() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::ThinkingDelta,
                            text: thinking,
                            stats: InferStats::default(),
                            error: None,
                            token_prob: None,
                        }));
                    }
                    if let Some(m) = slot.matcher.as_mut()
                        && let Err(err) = m.consume_bytes(answer.as_bytes())
                    {
                        slot_err = Some(err);
                        stop_now = true;
                        break;
                    }
                    if !answer.is_empty() || token_prob.is_some() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::AnswerDelta,
                            text: answer,
                            stats: InferStats::default(),
                            error: None,
                            token_prob,
                        }));
                    }
                    *pending_token = tok;
                    if slot
                        .matcher
                        .as_ref()
                        .is_some_and(GrammarMatcher::is_finished)
                    {
                        stop_now = true;
                        break;
                    }
                    if *answer_tokens >= max_steps {
                        hit_length_limit = true;
                        stop_now = true;
                        break;
                    }
                }
                ThinkingAction::InjectCloseAndSwitchToAnswer(close_seq) => {
                    *thinking_tokens = thinking_tokens.saturating_add(1);
                    *generated_tokens = generated_tokens.saturating_add(1);
                    slot.open_think_idx = 0;
                    if slot.pos.saturating_add(1 + slot.close_think_tokens_len)
                        > slot.model_context_tokens
                    {
                        hit_length_limit = true;
                        stop_now = true;
                        break;
                    }
                    if let Err(err) = inject_close_sequence(
                        &mut state,
                        (target_handle, slot.slot_id),
                        &mut slot.pos,
                        pending_token,
                        history,
                        tok,
                        &close_seq,
                    ) {
                        slot_err = Some(err);
                        stop_now = true;
                        break;
                    }
                }
                ThinkingAction::Suppress => {
                    if phase_before == ThinkingPhase::WaitingOpen && slot.fsm.is_buffering_open() {
                        slot.open_think_idx = slot.open_think_idx.saturating_add(1);
                    } else {
                        slot.open_think_idx = 0;
                    }
                    if phase_before == ThinkingPhase::InThinking {
                        *thinking_tokens = thinking_tokens.saturating_add(1);
                    }
                    *generated_tokens = generated_tokens.saturating_add(1);
                    *pending_token = tok;
                }
            }
        }

        if let Some(err) = slot_err {
            completed.push((idx, Err(err)));
        } else if stop_now {
            let final_stats = InferStats {
                first_word_confidence: *first_word_confidence,
                prompt_tokens: slot.prompt_tokens,
                cached_tokens: slot.cached_tokens,
                generated_tokens: *generated_tokens,
                thinking_tokens: *thinking_tokens,
                answer_tokens: *answer_tokens,
                draft_accepted: *draft_accepted,
                draft_proposed: *draft_proposed,
                ttft_ms: *ttft_ms,
                prompt_ms: *prompt_ms,
                decode_tps: if *generated_tokens > 0 {
                    f64::from(*generated_tokens) / decode_started.elapsed().as_secs_f64().max(1e-6)
                } else {
                    0.0
                },
                hit_length_limit,
            };
            flush_slot_tail(slot);
            let _ = slot.sender.send(StreamItem::Event(InferEvent {
                request_id: slot.request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: final_stats,
                error: None,
                token_prob: None,
            }));
            completed.push((idx, Ok(())));
        }
    }

    completed
}

fn worker_loop<B: ModelBackend>(state_lock: Arc<Mutex<EngineState<B>>>, worker: Arc<SharedWorker>) {
    let mut queued: [VecDeque<SubmittedJob>; 4] = std::array::from_fn(|_| VecDeque::new());
    let mut active: Vec<ActiveSlot> = Vec::new();

    loop {
        {
            let mut inbox = worker.inbox.lock();
            loop {
                if !inbox.pending.is_empty() {
                    for job in inbox.pending.drain(..) {
                        let lane = job.request.priority.lane_index();
                        queued[lane].push_back(job);
                    }
                    break;
                }
                let has_queued = queued.iter().any(|lane| !lane.is_empty());
                if !active.is_empty() || has_queued {
                    break;
                }
                if inbox.stop {
                    return;
                }
                worker.notify.wait(&mut inbox);
            }
        }

        let mut aborted_indices = Vec::new();
        for (idx, slot) in active.iter().enumerate() {
            if slot.abort_flag.load(Ordering::Acquire) {
                aborted_indices.push(idx);
            }
        }
        for idx in aborted_indices.into_iter().rev() {
            let slot = active.remove(idx);
            let req_id = slot.request.request_id;
            let mut state = state_lock.lock();
            finish_slot(
                &mut state,
                &worker,
                slot,
                Err(anyhow!("request {req_id} aborted")),
            );
        }

        let now_secs = now_epoch_secs();
        for lane in &mut queued {
            while let Some(front) = lane.front() {
                if front.abort_flag.load(Ordering::Acquire) {
                    if let Some(job) = lane.pop_front() {
                        cleanup_inbox_job(&worker, job.job_id, job.request.request_id);
                        let _ = job.sender.send(StreamItem::Finished(Err(anyhow!(
                            "request {} aborted",
                            job.request.request_id
                        ))));
                    }
                    continue;
                }
                let can_admit = {
                    let state = state_lock.lock();
                    target_slot_for_job(&state, &active, &front.request, now_secs).is_some()
                };
                if !can_admit {
                    break;
                }
                let Some(job) = lane.pop_front() else {
                    break;
                };
                let job_id = job.job_id;
                let req_id = job.request.request_id;
                let sender_clone = job.sender.clone();
                let admitted = {
                    let mut state = state_lock.lock();
                    admit_job(&mut state, job, now_secs)
                };
                match admitted {
                    Ok(slot) => active.push(slot),
                    Err(err) => {
                        cleanup_inbox_job(&worker, job_id, req_id);
                        let _ = sender_clone.send(StreamItem::Finished(Err(err)));
                    }
                }
            }
        }

        if active.is_empty() {
            continue;
        }

        let prefill_indices: Vec<usize> = active
            .iter()
            .enumerate()
            .filter_map(|(i, s)| matches!(s.stage, SlotStage::Prefill { .. }).then_some(i))
            .collect();
        let decode_indices: Vec<usize> = active
            .iter()
            .enumerate()
            .filter_map(|(i, s)| matches!(s.stage, SlotStage::Decode { .. }).then_some(i))
            .collect();

        let best_prefill = prefill_indices
            .iter()
            .copied()
            .min_by_key(|&i| active[i].request.priority.lane_index());
        let urgent_prefill = best_prefill.filter(|&i| {
            matches!(
                active[i].request.priority,
                Priority::Autocomplete | Priority::Interactive
            )
        });
        let contended = !prefill_indices.is_empty() && !decode_indices.is_empty();

        let chosen_phase = if urgent_prefill.is_some() {
            WorkPhase::Prefill
        } else {
            state_lock
                .lock()
                .scheduler
                .fairness_mut()
                .choose_phase(!decode_indices.is_empty(), !prefill_indices.is_empty())
                .unwrap_or(WorkPhase::Decode)
        };

        let step_started = Instant::now();
        match chosen_phase {
            WorkPhase::Prefill => {
                let Some(idx) = urgent_prefill.or(best_prefill) else {
                    continue;
                };
                match run_prefill_step(&state_lock, &worker, &mut active[idx]) {
                    Ok(true) => {
                        let slot = active.remove(idx);
                        let mut state = state_lock.lock();
                        finish_slot(&mut state, &worker, slot, Ok(()));
                    }
                    Ok(false) => {}
                    Err(err) => {
                        let slot = active.remove(idx);
                        let mut state = state_lock.lock();
                        finish_slot(&mut state, &worker, slot, Err(err));
                    }
                }
            }
            WorkPhase::Decode => {
                let Some(&lead_idx) = decode_indices
                    .iter()
                    .min_by_key(|&&i| active[i].request.priority.lane_index())
                else {
                    continue;
                };
                let target_handle = active[lead_idx].handle;
                let mut batch: Vec<usize> = decode_indices
                    .iter()
                    .copied()
                    .filter(|&i| active[i].handle == target_handle)
                    .collect();
                batch.sort_by_key(|&i| active[i].request.priority.lane_index());

                let mut done = run_decode_batch_step(&state_lock, &mut active, &batch);
                done.sort_by_key(|a| std::cmp::Reverse(a.0));
                if !done.is_empty() {
                    let mut state = state_lock.lock();
                    for (idx, result) in done {
                        let slot = active.remove(idx);
                        finish_slot(&mut state, &worker, slot, result);
                    }
                }
            }
        }
        let elapsed_ns = step_started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        state_lock
            .lock()
            .scheduler
            .fairness_mut()
            .record_completion(chosen_phase, elapsed_ns, contended);
    }
}

impl<B: ModelBackend + 'static> lokalbot_infer_ipc::IpcHandler for UnifiedEngine<B> {
    fn backend_id(&self) -> String {
        self.backend_id.to_owned()
    }

    fn loaded_models(&self) -> Vec<String> {
        self.loaded.read().keys().cloned().collect()
    }

    fn context_tokens(&self, model: Option<&str>) -> Option<u32> {
        let loaded = self.loaded.read();
        model
            .and_then(|id| loaded.get(id))
            .or_else(|| loaded.values().next())?
            .context_tokens
    }

    fn warm_autocomplete(&self) -> Result<bool> {
        let Some(mut state) = self.state.try_lock() else {
            return Ok(false);
        };
        if !state.active_model_refs.is_empty() {
            return Ok(false);
        }
        let model = self
            .loaded
            .read()
            .values()
            .find(|m| m.role == Role::Autocomplete)
            .copied();
        let Some(LoadedModel { handle, .. }) = model else {
            return Ok(false);
        };
        let scratch = SlotKind::Processing.slot_id();
        if state.slot_live_tokens.contains_key(&(handle, scratch)) {
            return Ok(false);
        }
        let tokens = state.backend.tokenize(handle, ".", true, false)?;
        let Some(token) = tokens.first() else {
            return Ok(false);
        };
        let step = DecodeSlotStep {
            slot: scratch,
            position: 0,
            prompt_prefix: Vec::new(),
            rows: DecodeRows::Exact {
                pending_token: *token,
                acceptable_proposals: Vec::new(),
            },
            sampling: SamplingParams {
                temperature: 0.0,
                ..Default::default()
            },
            n_probs: 0,
            compute_confidence: false,
        };
        let result = state.backend.verify_and_sample(handle, &[step], &[None]);
        state.backend.clear_slot_kv(handle, scratch, 0)?;
        Ok(result?.len() == 1)
    }

    fn tokenize(&self, model: Option<&str>, content: &str, add_special: bool) -> Result<Vec<i32>> {
        let mut state = self.state.lock();
        let loaded = self.loaded.read();
        let handle = model
            .and_then(|id| loaded.get(id))
            .or_else(|| loaded.values().next())
            .map(|entry| entry.handle)
            .ok_or_else(|| anyhow!("no model loaded for tokenization"))?;
        drop(loaded);
        state.backend.tokenize(handle, content, add_special, true)
    }

    fn submit(&self, request: InferRequest, emit: &mut dyn FnMut(InferEvent)) -> Result<()> {
        let job_id = self.next_job_id.fetch_add(1, Ordering::Relaxed);
        let abort_flag = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        {
            let mut inbox = self.worker.inbox.lock();
            if inbox.stop {
                return Err(anyhow!("unified inference engine is shutting down"));
            }
            if let Some(running) = inbox.active_prefill_priority
                && request.priority.triggers_prefill_yield(running)
            {
                self.worker.yield_signal.store(true, Ordering::Release);
            }
            inbox.abort_flags.insert(job_id, Arc::clone(&abort_flag));
            if request.request_id != 0 {
                inbox.request_to_job.insert(request.request_id, job_id);
            }
            inbox.pending.push(SubmittedJob {
                job_id,
                request,
                abort_flag,
                sender,
            });
            self.worker.notify.notify_all();
        }

        while let Ok(item) = receiver.recv() {
            match item {
                StreamItem::Event(event) => emit(event),
                StreamItem::Finished(result) => return result,
            }
        }
        Err(anyhow!("unified inference scheduler worker exited"))
    }

    fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        let dummy = InferRequest {
            request_id: 0,
            role: Role::Embedder,
            priority: Priority::Background,
            model_id: model.to_string(),
            model_path: model.to_string(),
            projector_path: None,
            prompt: String::new(),
            messages: Vec::new(),
            conversation_id: None,
            shared_prefix_key: None,
            shared_prefix_bytes: 0,
            grammar: Default::default(),
            max_answer_tokens: 0,
            thinking_mode: lokalbot_infer_proto::ThinkingMode::HardOff,
            sampling: Default::default(),
            flags: Default::default(),
            ..Default::default()
        };
        let handle = self.ensure_model_loaded(&dummy)?;
        let mut state = self.state.lock();
        let mut tokenized = Vec::with_capacity(inputs.len());
        for text in inputs {
            let tokens = state.backend.tokenize(handle, text, true, false)?;
            tokenized.push(tokens);
        }
        let slices: Vec<&[i32]> = tokenized.iter().map(Vec::as_slice).collect();
        state.backend.embed_batch(handle, &slices)
    }

    fn abort(&self, request_id: u64) -> bool {
        let inbox = self.worker.inbox.lock();
        let job_id = inbox
            .request_to_job
            .get(&request_id)
            .copied()
            .unwrap_or(request_id);
        let Some(flag) = inbox.abort_flags.get(&job_id) else {
            return false;
        };
        flag.store(true, Ordering::Release);
        self.worker.notify.notify_all();
        true
    }

    fn residency(&self) -> ResidencySnapshot {
        let state = self.state.lock();
        state.arena.snapshot(3)
    }

    fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }
}
