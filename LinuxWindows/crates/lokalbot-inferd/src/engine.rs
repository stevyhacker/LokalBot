use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use lokalbot_infer_core::{
    AnchorId, AnchorKey, ArenaAction, DecodeRows, DecodeSlotStep, ElasticAllocation,
    ElasticMemoryArena, GrammarCache, GrammarMatcher, MemoryBudget, MemoryPlatform, ModelBackend,
    ModelHandle, ModelLoadSpec, NgramDrafter, PREFILL_CHUNK_TOKENS, PrefixAnchorStore,
    PriorityScheduler, SlotId, SlotKind, SpecDraftController, ThinkingAction, ThinkingBudgetFsm,
    ThinkingDialect, ThinkingPhase, TokenBitmaskRef, WorkPhase,
};
use lokalbot_infer_ggml::{ComputeKind, HardwareProfile, build_launch_plan};
use lokalbot_infer_proto::{
    InferEvent, InferEventKind, InferRequest, InferStats, Priority, ResidencySnapshot, Role,
    SpecMode,
};
use parking_lot::{Condvar, Mutex};

const AUTO_CHECKPOINT_MIN_TOKENS: usize = 4;
const AUTO_CHECKPOINT_MAX_TOKENS: usize = 4_096;
const AUTO_CHECKPOINT_RING_LEN: usize = 2;

struct SlotPromptCheckpoint {
    ring_slot: usize,
    tokens: Vec<i32>,
    anchor_id: AnchorId,
}

struct EngineState<B: ModelBackend> {
    backend: B,
    hardware: HardwareProfile,
    scheduler: PriorityScheduler,
    arena: ElasticMemoryArena,
    anchors: PrefixAnchorStore,
    grammars: GrammarCache,
    loaded: HashMap<String, ModelHandle>,
    slot_live_tokens: HashMap<(ModelHandle, SlotId), Vec<i32>>,
    slot_checkpoints: HashMap<(ModelHandle, SlotId), Vec<SlotPromptCheckpoint>>,
    slot_checkpoint_cursor: HashMap<(ModelHandle, SlotId), usize>,
    anchor_tokens: HashMap<AnchorId, Vec<i32>>,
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
        prefill_end: usize,
    },
    Decode {
        pending_token: i32,
        generated_tokens: u32,
        draft_accepted: u32,
        draft_proposed: u32,
        first_word_confidence: f32,
        step_idx: u32,
        ttft_ms: f64,
        history: Vec<i32>,
        draft: SpecDraftController,
    },
}

struct ActiveSlot {
    job_id: u64,
    request: InferRequest,
    handle: ModelHandle,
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
    vocab_pieces: Option<Arc<Vec<String>>>,
    open_think_token: Option<i32>,
    stage: SlotStage,
}

pub struct UnifiedEngine<B: ModelBackend + 'static> {
    state: Arc<Mutex<EngineState<B>>>,
    worker: Arc<SharedWorker>,
    next_job_id: AtomicU64,
    shutdown: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl<B: ModelBackend + 'static> UnifiedEngine<B> {
    pub fn new(backend: B, platform: MemoryPlatform, total_memory_bytes: u64) -> Self {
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
    ) -> Self {
        let arena = ElasticMemoryArena::for_platform(platform, total_memory_bytes);
        let anchor_budget = (arena.budget_bytes() / 8).max(64 * 1_048_576);
        let scheduler = PriorityScheduler::default();
        let yield_signal = scheduler.yield_signal();
        let state = Arc::new(Mutex::new(EngineState {
            backend,
            hardware,
            scheduler,
            arena,
            anchors: PrefixAnchorStore::new(anchor_budget),
            grammars: GrammarCache::new(64),
            loaded: HashMap::new(),
            slot_live_tokens: HashMap::new(),
            slot_checkpoints: HashMap::new(),
            slot_checkpoint_cursor: HashMap::new(),
            anchor_tokens: HashMap::new(),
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
            .ok();
        Self {
            state,
            worker,
            next_job_id: AtomicU64::new(1),
            shutdown: Arc::new(AtomicBool::new(false)),
            join: Mutex::new(handle),
        }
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
        ensure_model_loaded_locked(&mut self.state.lock(), request)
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
    if let Some(handle) = state.loaded.get(&spec.model_id).copied() {
        state.arena.touch(&spec.model_id);
        return Ok(handle);
    }
    let base_bytes = std::fs::metadata(&spec.model_path)
        .map_or(512 * 1_048_576, |m| m.len().max(64 * 1_048_576));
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
                if let Some(&handle) = state.loaded.get(id) {
                    let _ = state.backend.resize_elastic_cache(handle, *new_cache_bytes);
                }
                state.arena.apply_action(action);
            }
            ArenaAction::Evict { id, .. } => {
                if let Some(handle) = state.loaded.remove(id) {
                    state.slot_live_tokens.retain(|(h, _), _| *h != handle);
                    state.slot_checkpoints.retain(|(h, _), _| *h != handle);
                    state
                        .slot_checkpoint_cursor
                        .retain(|(h, _), _| *h != handle);
                    let _ = state.backend.unload_model(handle);
                }
                state.arena.apply_action(action);
            }
        }
    }
    let budget = MemoryBudget {
        gpu_bytes: state.arena.budget_bytes(),
        host_ram_bytes: state.arena.budget_bytes(),
        allow_direct_ssd_stream: true,
    };
    let handle = state.backend.load_model(spec, &budget)?;
    state.loaded.insert(spec.model_id.clone(), handle);
    state.arena.register(ElasticAllocation {
        id: spec.model_id.clone(),
        role: spec.role,
        model_id: spec.model_id.clone(),
        base_bytes,
        elastic_cache_bytes,
        min_elastic_cache_bytes: 0,
        pinned: false,
        last_used_seq: 0,
    });
    Ok(handle)
}

fn ensure_model_loaded_locked<B: ModelBackend>(
    state: &mut EngineState<B>,
    request: &InferRequest,
) -> Result<ModelHandle> {
    if let Some(handle) = state.loaded.get(&request.model_id).copied() {
        state.arena.touch(&request.model_id);
        return Ok(handle);
    }
    if request.model_path == request.model_id
        && !PathBuf::from(&request.model_path).is_file()
        && state.loaded.len() == 1
        && let Some(&single) = state.loaded.values().next()
    {
        return Ok(single);
    }
    let plan = build_launch_plan(request.role, &request.model_id, &state.hardware, false);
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
        role: request.role,
        context_tokens,
        kv_quant: plan.kv_quant,
        spec_mode: plan.spec_mode,
        moe_cache_bytes: plan.moe_cache_mib.map(|m| m.saturating_mul(1_048_576)),
    };
    preload_model_locked(state, &spec)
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

fn admit_job<B: ModelBackend>(
    state: &mut EngineState<B>,
    job: SubmittedJob,
    now_secs: u64,
) -> Result<ActiveSlot> {
    let started = Instant::now();
    let handle = ensure_model_loaded_locked(state, &job.request)?;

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
        state
            .backend
            .apply_chat_template(handle, &job.request.messages, true)?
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

    let matcher = GrammarMatcher::from_spec(&job.request.grammar);
    let mut tokens = state.backend.tokenize(handle, &full_prompt, true, true)?;
    if tokens.is_empty() {
        tokens.push(1);
    }
    let vocab_pieces = if matcher.is_some() {
        Some(state.backend.vocab_pieces(handle)?)
    } else {
        None
    };
    let open_think_token = if matcher.is_some() && fsm.phase() == ThinkingPhase::WaitingOpen {
        state
            .backend
            .tokenize(handle, open_marker, false, true)
            .ok()
            .and_then(|v| (v.len() == 1).then(|| v[0]))
    } else {
        None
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

    let prefill_end = tokens.len().saturating_sub(1);
    let slot_key = (handle, slot_id);
    let mut cached_tokens = 0u32;
    let mut hit_explicit_anchor = false;
    if let Some(prefix_key) = &job.request.shared_prefix_key {
        let key = AnchorKey {
            model_hash: job.request.model_id.clone(),
            prefix_key: prefix_key.clone(),
        };
        if let Some(anchor) = state.anchors.lookup(&key).cloned() {
            let tokens_match = state.anchor_tokens.get(&anchor.id).is_none_or(|saved| {
                saved.len() <= prefill_end && tokens[..saved.len()] == saved[..]
            });
            if tokens_match {
                let restored = state
                    .backend
                    .restore_prefix_anchor(handle, slot_id, anchor.id)?;
                cached_tokens = restored.min(prefill_end as u32);
                if restored > cached_tokens {
                    state
                        .backend
                        .clear_slot_kv(handle, slot_id, cached_tokens)?;
                }
                state
                    .slot_live_tokens
                    .insert(slot_key, tokens[..cached_tokens as usize].to_vec());
                hit_explicit_anchor = true;
            }
        }
    }
    if cached_tokens == 0 && prefill_end > 0 {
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
    if cached_tokens == 0
        && prefill_end > 0
        && let Some((anchor_id, cp_len)) = state.slot_checkpoints.get(&slot_key).and_then(|list| {
            list.iter()
                .filter(|cp| {
                    !cp.tokens.is_empty()
                        && cp.tokens.len() <= prefill_end
                        && tokens[..cp.tokens.len()] == cp.tokens[..]
                })
                .max_by_key(|cp| cp.tokens.len())
                .map(|cp| (cp.anchor_id, cp.tokens.len()))
        })
        && let Ok(restored) = state
            .backend
            .restore_prefix_anchor(handle, slot_id, anchor_id)
    {
        cached_tokens = restored.min(cp_len as u32);
        state
            .slot_live_tokens
            .insert(slot_key, tokens[..cached_tokens as usize].to_vec());
    }
    if cached_tokens == 0 {
        state.backend.clear_slot_kv(handle, slot_id, 0)?;
        state.slot_live_tokens.entry(slot_key).or_default().clear();
    }
    let prefix_anchor_end = if !hit_explicit_anchor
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

    let stage = if (cached_tokens as usize) < prefill_end {
        SlotStage::Prefill {
            cursor: cached_tokens as usize,
            prefix_anchor_end,
            prefill_end,
        }
    } else {
        let pending_token = *tokens.last().unwrap_or(&1);
        let draft = if job.request.flags.enable_speculative() {
            SpecDraftController::with_mode(SpecMode::NgramMod)
        } else {
            SpecDraftController::for_model(&job.request.model_id, false)
        };
        SlotStage::Decode {
            pending_token,
            generated_tokens: 0,
            draft_accepted: 0,
            draft_proposed: 0,
            first_word_confidence: 0.0,
            step_idx: 0,
            ttft_ms: started.elapsed().as_secs_f64() * 1_000.0,
            history: tokens.clone(),
            draft,
        }
    };

    Ok(ActiveSlot {
        job_id: job.job_id,
        request: job.request,
        handle,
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
        vocab_pieces,
        open_think_token,
        stage,
    })
}

fn finish_slot<B: ModelBackend>(
    state: &mut EngineState<B>,
    worker: &SharedWorker,
    slot: ActiveSlot,
    outcome: Result<()>,
) {
    state.scheduler.finish_active(slot.job_id);
    cleanup_inbox_job(worker, slot.job_id, slot.request.request_id);
    let _ = slot.sender.send(StreamItem::Finished(outcome));
}

fn run_prefill_step<B: ModelBackend>(
    state_lock: &Arc<Mutex<EngineState<B>>>,
    worker: &Arc<SharedWorker>,
    slot: &mut ActiveSlot,
) -> Result<()> {
    let SlotStage::Prefill {
        cursor,
        prefix_anchor_end,
        prefill_end,
    } = &mut slot.stage
    else {
        return Ok(());
    };
    let chunk_limit = match *prefix_anchor_end {
        Some(anchor_end) if *cursor < anchor_end => anchor_end,
        _ => *prefill_end,
    };
    let slice_cap = match slot.request.priority {
        Priority::Processing | Priority::Background => 512usize,
        Priority::Interactive | Priority::Autocomplete => PREFILL_CHUNK_TOKENS as usize,
    };
    let end = (*cursor + slice_cap).min(chunk_limit);
    let chunk = &slot.tokens[*cursor..end];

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
    let processed = (progress.tokens_processed as usize).min(chunk.len());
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

    if let Some(anchor_end) = *prefix_anchor_end
        && *cursor >= anchor_end
    {
        if let Some(prefix_key) = &slot.request.shared_prefix_key {
            let mut state = state_lock.lock();
            let key = AnchorKey {
                model_hash: slot.request.model_id.clone(),
                prefix_key: prefix_key.clone(),
            };
            let anchor_tokens = slot.pos.min(anchor_end as u32);
            let anchor_id = state.backend.save_prefix_anchor(
                slot.handle,
                slot.slot_id,
                anchor_tokens,
                key.clone(),
            )?;
            let approx_bytes = u64::from(anchor_tokens) * 1024;
            let evicted = state
                .anchors
                .insert_with_id(anchor_id, key, anchor_tokens, approx_bytes);
            for evicted_id in evicted {
                state.anchor_tokens.remove(&evicted_id);
            }
            state
                .anchor_tokens
                .insert(anchor_id, slot.tokens[..anchor_tokens as usize].to_vec());
        }
        *prefix_anchor_end = None;
    }

    if *cursor >= *prefill_end || progress.tokens_processed == 0 {
        if *cursor >= *prefill_end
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
                        let chosen = *c % AUTO_CHECKPOINT_RING_LEN;
                        *c = c.wrapping_add(1);
                        chosen
                    };
                    let auto_key = AnchorKey {
                        model_hash: slot.request.model_id.clone(),
                        prefix_key: format!(
                            "__slot_auto_{}_{}_{}",
                            slot.handle.0, slot.slot_id.0, ring_slot
                        ),
                    };
                    if let Ok(anchor_id) = state.backend.save_prefix_anchor(
                        slot.handle,
                        slot.slot_id,
                        *prefill_end as u32,
                        auto_key,
                    ) {
                        let list = state.slot_checkpoints.entry(slot_key).or_default();
                        if let Some(existing) = list.iter_mut().find(|cp| cp.ring_slot == ring_slot)
                        {
                            existing.tokens = target_tokens.to_vec();
                            existing.anchor_id = anchor_id;
                        } else {
                            list.push(SlotPromptCheckpoint {
                                ring_slot,
                                tokens: target_tokens.to_vec(),
                                anchor_id,
                            });
                        }
                    }
                }
            }
        }
        let pending_token = *slot.tokens.last().unwrap_or(&1);
        let draft = if slot.request.flags.enable_speculative() {
            SpecDraftController::with_mode(SpecMode::NgramMod)
        } else {
            SpecDraftController::for_model(&slot.request.model_id, false)
        };
        slot.stage = SlotStage::Decode {
            pending_token,
            generated_tokens: 0,
            draft_accepted: 0,
            draft_proposed: 0,
            first_word_confidence: 0.0,
            step_idx: 0,
            ttft_ms: slot.started.elapsed().as_secs_f64() * 1_000.0,
            history: slot.tokens.clone(),
            draft,
        };
    }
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

    let mut steps: Vec<DecodeSlotStep> = Vec::with_capacity(batch_indices.len());
    let mut masks: Vec<Option<TokenBitmaskRef>> = Vec::with_capacity(batch_indices.len());

    for &idx in batch_indices {
        let slot = &active[idx];
        let SlotStage::Decode {
            pending_token,
            generated_tokens,
            history,
            draft,
            ..
        } = &slot.stage
        else {
            continue;
        };
        let max_steps = slot.request.max_answer_tokens.max(1);
        let remaining_after_one = max_steps
            .saturating_sub(*generated_tokens)
            .saturating_sub(1) as usize;
        let grammar_mask = match (&slot.matcher, &slot.vocab_pieces) {
            (Some(m), Some(pieces))
                if m.needs_mask()
                    && (slot.fsm.grammar_active()
                        || slot.fsm.phase() == ThinkingPhase::WaitingOpen) =>
            {
                let mut mask = m.build_bitmask(pieces, |t| state.backend.is_eog(target_handle, t));
                if slot.fsm.phase() == ThinkingPhase::WaitingOpen
                    && let Some(open_id) = slot.open_think_token
                    && open_id >= 0
                    && (open_id as usize) < mask.vocab_size as usize
                {
                    let bit_idx = open_id as usize;
                    mask.words[bit_idx / 32] |= 1u32 << (bit_idx % 32);
                }
                Some(mask)
            }
            _ => None,
        };
        let proposals = if batch_indices.len() == 1
            && grammar_mask.is_none()
            && draft.active_mode() != SpecMode::Disabled
            && remaining_after_one > 0
        {
            let cap = draft.current_draft_len().min(remaining_after_one);
            drafter.propose_up_to(history, cap)
        } else {
            Vec::new()
        };
        steps.push(DecodeSlotStep {
            slot: slot.slot_id,
            position: slot.pos,
            rows: DecodeRows::Exact {
                pending_token: *pending_token,
                acceptable_proposals: proposals,
            },
            sampling: slot.request.sampling,
        });
        masks.push(grammar_mask);
    }

    if batch_indices.len() == 1 {
        let _ = state.backend.set_abort_flag(
            target_handle,
            Some(Arc::clone(&active[first_idx].abort_flag)),
        );
    }
    let outcomes = state
        .backend
        .verify_and_sample(target_handle, &steps, &masks);
    if batch_indices.len() == 1 {
        let _ = state.backend.set_abort_flag(target_handle, None);
    }

    let outcomes = match outcomes {
        Ok(list) => list,
        Err(err) => {
            let msg = err.to_string();
            for &idx in batch_indices {
                state
                    .slot_live_tokens
                    .remove(&(target_handle, active[idx].slot_id));
                completed.push((idx, Err(anyhow!("{msg}"))));
            }
            return completed;
        }
    };

    for (&idx, outcome) in batch_indices.iter().zip(outcomes) {
        let slot = &mut active[idx];
        let max_steps = slot.request.max_answer_tokens.max(1);
        let SlotStage::Decode {
            pending_token,
            generated_tokens,
            draft_accepted,
            draft_proposed,
            first_word_confidence,
            step_idx,
            ttft_ms,
            history,
            draft,
        } = &mut slot.stage
        else {
            continue;
        };

        state
            .slot_live_tokens
            .entry((target_handle, slot.slot_id))
            .or_default()
            .extend_from_slice(&outcome.committed_tokens);
        slot.pos = slot
            .pos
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
        let mut slot_err: Option<anyhow::Error> = None;
        for tok in step_emitted {
            if state.backend.is_eog(target_handle, tok) {
                stop_now = true;
                break;
            }
            *generated_tokens = generated_tokens.saturating_add(1);
            history.push(tok);
            let piece =
                match state
                    .backend
                    .token_to_piece(target_handle, tok, !slot.fsm.grammar_active())
                {
                    Ok(p) => p,
                    Err(err) => {
                        slot_err = Some(err);
                        stop_now = true;
                        break;
                    }
                };
            match slot.fsm.on_token(&piece) {
                ThinkingAction::EmitThinking(text) => {
                    if slot.request.flags.stream_thinking() && !text.is_empty() {
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::ThinkingDelta,
                            text,
                            stats: InferStats::default(),
                            error: None,
                        }));
                    }
                    *pending_token = tok;
                }
                ThinkingAction::EmitAnswer(text) => {
                    if !text.is_empty() {
                        if let Some(m) = slot.matcher.as_mut() {
                            let _ = m.advance(&text);
                        }
                        let _ = slot.sender.send(StreamItem::Event(InferEvent {
                            request_id: slot.request.request_id,
                            kind: InferEventKind::AnswerDelta,
                            text,
                            stats: InferStats::default(),
                            error: None,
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
                }
                ThinkingAction::InjectCloseAndSwitchToAnswer(close_seq) => {
                    match state
                        .backend
                        .tokenize(target_handle, &close_seq, false, true)
                    {
                        Ok(close_tokens) => {
                            if close_tokens.len() > 1 {
                                let no_yield = AtomicBool::new(false);
                                match state.backend.prefill_chunk(
                                    target_handle,
                                    slot.slot_id,
                                    &close_tokens[..close_tokens.len() - 1],
                                    &[],
                                    slot.pos,
                                    &no_yield,
                                ) {
                                    Ok(progress) => {
                                        let added = (progress.tokens_processed as usize)
                                            .min(close_tokens.len() - 1);
                                        state
                                            .slot_live_tokens
                                            .entry((target_handle, slot.slot_id))
                                            .or_default()
                                            .extend_from_slice(&close_tokens[..added]);
                                        slot.pos = progress.next_position;
                                    }
                                    Err(err) => {
                                        slot_err = Some(err);
                                        stop_now = true;
                                        break;
                                    }
                                }
                            }
                            *pending_token = *close_tokens.last().unwrap_or(&tok);
                            history.extend_from_slice(&close_tokens);
                        }
                        Err(err) => {
                            slot_err = Some(err);
                            stop_now = true;
                            break;
                        }
                    }
                }
                ThinkingAction::Suppress => {
                    *pending_token = tok;
                }
            }
            if *generated_tokens >= max_steps {
                stop_now = true;
                break;
            }
        }

        if let Some(err) = slot_err {
            completed.push((idx, Err(err)));
        } else if stop_now {
            let total_secs = slot.started.elapsed().as_secs_f64().max(1e-6);
            let _ = slot.sender.send(StreamItem::Event(InferEvent {
                request_id: slot.request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    first_word_confidence: *first_word_confidence,
                    prompt_tokens: slot.prompt_tokens,
                    cached_tokens: slot.cached_tokens,
                    generated_tokens: *generated_tokens,
                    draft_accepted: *draft_accepted,
                    draft_proposed: *draft_proposed,
                    ttft_ms: *ttft_ms,
                    decode_tps: f64::from(*generated_tokens) / total_secs,
                },
                error: None,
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
                let res = run_prefill_step(&state_lock, &worker, &mut active[idx]);
                if let Err(err) = res {
                    let slot = active.remove(idx);
                    let mut state = state_lock.lock();
                    finish_slot(&mut state, &worker, slot, Err(err));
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
        self.state.lock().backend.id().to_string()
    }

    fn loaded_models(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.state.lock().loaded.keys().cloned().collect();
        ids.sort();
        ids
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
