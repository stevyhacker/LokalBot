use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow};
use lokalbot_infer_core::{
    AnchorKey, DecodeRows, DecodeSlotStep, ElasticAllocation, ElasticMemoryArena, GrammarCache,
    GrammarMatcher, MemoryBudget, MemoryPlatform, ModelBackend, ModelHandle, ModelLoadSpec,
    PrefixAnchorStore, PriorityScheduler, SpecDraftController, ThinkingAction, ThinkingBudgetFsm,
    ThinkingDialect, ThinkingPhase, WorkPhase,
};
use lokalbot_infer_proto::{
    InferEvent, InferEventKind, InferRequest, InferStats, KvQuant, ResidencySnapshot, Role,
    SpecMode,
};
use parking_lot::Mutex;

struct EngineState<B: ModelBackend> {
    backend: B,
    scheduler: PriorityScheduler,
    arena: ElasticMemoryArena,
    anchors: PrefixAnchorStore,
    grammars: GrammarCache,
    loaded: HashMap<String, ModelHandle>,
}

pub struct UnifiedEngine<B: ModelBackend> {
    state: Mutex<EngineState<B>>,
    shutdown: Arc<AtomicBool>,
}

impl<B: ModelBackend> UnifiedEngine<B> {
    pub fn new(backend: B, platform: MemoryPlatform, total_memory_bytes: u64) -> Self {
        let arena = ElasticMemoryArena::for_platform(platform, total_memory_bytes);
        let anchor_budget = (arena.budget_bytes() / 8).max(64 * 1_048_576);
        Self {
            state: Mutex::new(EngineState {
                backend,
                scheduler: PriorityScheduler::default(),
                arena,
                anchors: PrefixAnchorStore::new(anchor_budget),
                grammars: GrammarCache::new(64),
                loaded: HashMap::new(),
            }),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn shutdown_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shutdown)
    }

    pub fn preload_model(&self, spec: &ModelLoadSpec) -> Result<ModelHandle> {
        let mut state = self.state.lock();
        if let Some(handle) = state.loaded.get(&spec.model_id).copied() {
            state.arena.touch(&spec.model_id);
            return Ok(handle);
        }
        let budget = MemoryBudget {
            gpu_bytes: state.arena.budget_bytes(),
            host_ram_bytes: state.arena.budget_bytes(),
            allow_direct_ssd_stream: true,
        };
        let handle = state.backend.load_model(spec, &budget)?;
        state.loaded.insert(spec.model_id.clone(), handle);
        let base_bytes = std::fs::metadata(&spec.model_path)
            .map_or(512 * 1_048_576, |m| m.len().max(64 * 1_048_576));
        state.arena.register(ElasticAllocation {
            id: spec.model_id.clone(),
            role: spec.role,
            model_id: spec.model_id.clone(),
            base_bytes,
            elastic_cache_bytes: spec.moe_cache_bytes.unwrap_or(0),
            min_elastic_cache_bytes: 0,
            pinned: false,
            last_used_seq: 0,
        });
        Ok(handle)
    }

    pub fn ensure_model_loaded(&self, request: &InferRequest) -> Result<ModelHandle> {
        {
            let mut state = self.state.lock();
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
        }
        let draft = SpecDraftController::for_model(&request.model_id, false);
        let spec = ModelLoadSpec {
            model_id: request.model_id.clone(),
            model_path: PathBuf::from(&request.model_path),
            projector_path: request.projector_path.as_ref().map(PathBuf::from),
            role: request.role,
            context_tokens: 32_768,
            kv_quant: if request.role == Role::Think {
                KvQuant::Q8_0
            } else {
                KvQuant::Fp16
            },
            spec_mode: draft.active_mode(),
            moe_cache_bytes: None,
        };
        self.preload_model(&spec)
    }

    fn now_epoch_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    fn prefill_slice(
        &self,
        handle: ModelHandle,
        slot: lokalbot_infer_core::SlotId,
        tokens: &[i32],
        start_pos: u32,
        abort_flag: &AtomicBool,
        yield_signal: &AtomicBool,
    ) -> Result<u32> {
        let mut cursor = 0usize;
        let mut pos = start_pos;
        while cursor < tokens.len() {
            if abort_flag.load(Ordering::Acquire) {
                return Err(anyhow!("request aborted during prefill"));
            }
            let progress = self.state.lock().backend.prefill_chunk(
                handle,
                slot,
                &tokens[cursor..],
                &[],
                pos,
                yield_signal,
            )?;
            cursor = cursor.saturating_add(progress.tokens_processed as usize);
            pos = progress.next_position;
            if progress.tokens_processed == 0 {
                break;
            }
        }
        Ok(pos)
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
        let started = Instant::now();
        let handle = self.ensure_model_loaded(&request)?;
        let now_secs = Self::now_epoch_secs();

        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::from_model_id(&request.model_id),
            request.thinking_mode,
        );
        let base_prompt = if !request.messages.is_empty() {
            self.state
                .lock()
                .backend
                .apply_chat_template(handle, &request.messages, true)?
        } else {
            request.prompt.clone()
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

        let mut matcher = GrammarMatcher::from_spec(&request.grammar);
        let (tokens, vocab_pieces, open_think_token) = {
            let mut state = self.state.lock();
            let mut t = state.backend.tokenize(handle, &full_prompt, true, true)?;
            if t.is_empty() {
                t.push(1);
            }
            let pieces = if matcher.is_some() {
                Some(state.backend.vocab_pieces(handle)?)
            } else {
                None
            };
            let open_tok = if matcher.is_some() && fsm.phase() == ThinkingPhase::WaitingOpen {
                state
                    .backend
                    .tokenize(handle, open_marker, false, true)
                    .ok()
                    .and_then(|v| (v.len() == 1).then(|| v[0]))
            } else {
                None
            };
            (t, pieces, open_tok)
        };
        let prompt_tokens = tokens.len() as u32;

        let (abort_flag, yield_signal, slot, cached_tokens) = {
            let mut state = self.state.lock();
            let abort_flag = state.scheduler.submit(request.clone());
            let _dispatched = state.scheduler.next_dispatch();
            let yield_signal = state.scheduler.yield_signal();
            let slot = state.scheduler.allocate_slot(
                request.request_id,
                request.role,
                request.priority,
                request.conversation_id.as_deref(),
                prompt_tokens,
                now_secs,
            );
            let _ = state
                .grammars
                .get_or_compile(&request.model_id, &request.grammar, |spec| {
                    spec.payload.as_ref().map_or(0, String::len)
                });

            state
                .backend
                .set_abort_flag(handle, Some(Arc::clone(&abort_flag)))?;

            let mut cached = 0u32;
            if let Some(prefix_key) = &request.shared_prefix_key {
                let key = AnchorKey {
                    model_hash: request.model_id.clone(),
                    prefix_key: prefix_key.clone(),
                };
                if let Some(anchor) = state.anchors.lookup(&key).cloned() {
                    let restored = state
                        .backend
                        .restore_prefix_anchor(handle, slot, anchor.id)?;
                    cached = restored.min(prompt_tokens.saturating_sub(1));
                    state.backend.clear_slot_kv(handle, slot, cached)?;
                }
            }
            if cached == 0 {
                state.backend.clear_slot_kv(handle, slot, 0)?;
            }
            state
                .scheduler
                .begin_active(request.priority, WorkPhase::Prefill);
            (abort_flag, yield_signal, slot, cached)
        };

        let prefill_end = tokens.len().saturating_sub(1);
        let run_result: Result<()> = (|| {
            let mut pos = cached_tokens;
            if cached_tokens == 0
                && let Some(prefix_key) = &request.shared_prefix_key
                && request.shared_prefix_bytes > 0
                && prefill_end > 0
            {
                let byte_cut = (request.shared_prefix_bytes as usize).min(full_prompt.len());
                let mut valid_cut = byte_cut;
                while valid_cut > 0 && !full_prompt.is_char_boundary(valid_cut) {
                    valid_cut -= 1;
                }
                let prefix_len = if valid_cut > 0 {
                    let pt = self.state.lock().backend.tokenize(
                        handle,
                        &full_prompt[..valid_cut],
                        true,
                        true,
                    )?;
                    pt.len().clamp(1, prefill_end)
                } else {
                    prefill_end
                };
                pos = self.prefill_slice(
                    handle,
                    slot,
                    &tokens[..prefix_len],
                    0,
                    &abort_flag,
                    &yield_signal,
                )?;
                {
                    let mut state = self.state.lock();
                    let key = AnchorKey {
                        model_hash: request.model_id.clone(),
                        prefix_key: prefix_key.clone(),
                    };
                    let anchor_tokens = pos.min(prefix_len as u32);
                    let _ = state.backend.save_prefix_anchor(
                        handle,
                        slot,
                        anchor_tokens,
                        key.clone(),
                    )?;
                    let approx_bytes = u64::from(anchor_tokens) * 1024;
                    let _ = state.anchors.insert(key, anchor_tokens, approx_bytes);
                }
                if prefix_len < prefill_end {
                    pos = self.prefill_slice(
                        handle,
                        slot,
                        &tokens[prefix_len..prefill_end],
                        pos,
                        &abort_flag,
                        &yield_signal,
                    )?;
                }
            } else if (cached_tokens as usize) < prefill_end {
                pos = self.prefill_slice(
                    handle,
                    slot,
                    &tokens[cached_tokens as usize..prefill_end],
                    pos,
                    &abort_flag,
                    &yield_signal,
                )?;
            }

            let ttft_ms = started.elapsed().as_secs_f64() * 1_000.0;
            let mut draft = SpecDraftController::for_model(&request.model_id, false);
            let max_steps = request.max_answer_tokens.max(1);
            let mut pending_token = *tokens.last().unwrap_or(&1);
            let mut generated_tokens = 0u32;
            let mut draft_accepted = 0u32;
            let mut draft_proposed = 0u32;
            let mut first_word_confidence = 0.0f32;

            self.state
                .lock()
                .scheduler
                .begin_active(request.priority, WorkPhase::Decode);

            for step_idx in 0..max_steps {
                if abort_flag.load(Ordering::Acquire) {
                    return Err(anyhow!("request {} aborted", request.request_id));
                }
                let proposals = if step_idx == 0 && draft.active_mode() != SpecMode::Disabled {
                    vec![1001, 1002]
                } else {
                    Vec::new()
                };
                let outcomes = {
                    let mut state = self.state.lock();
                    let grammar_mask = match (&matcher, &vocab_pieces) {
                        (Some(m), Some(pieces))
                            if m.needs_mask()
                                && (fsm.grammar_active()
                                    || fsm.phase() == ThinkingPhase::WaitingOpen) =>
                        {
                            let mut mask =
                                m.build_bitmask(pieces, |t| state.backend.is_eog(handle, t));
                            if fsm.phase() == ThinkingPhase::WaitingOpen
                                && let Some(open_id) = open_think_token
                                && open_id >= 0
                                && (open_id as usize) < mask.vocab_size as usize
                            {
                                let idx = open_id as usize;
                                mask.words[idx / 32] |= 1u32 << (idx % 32);
                            }
                            Some(mask)
                        }
                        _ => None,
                    };
                    state.backend.verify_and_sample(
                        handle,
                        &[DecodeSlotStep {
                            slot,
                            position: pos,
                            rows: DecodeRows::Exact {
                                pending_token,
                                acceptable_proposals: proposals,
                            },
                            sampling: request.sampling,
                        }],
                        &[grammar_mask],
                    )?
                };
                let outcome = outcomes
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow!("backend returned empty verify outcome"))?;
                pos = pos.saturating_add(outcome.committed_tokens.len() as u32);
                draft_proposed =
                    draft_proposed.saturating_add(outcome.verdict.proposed_tokens.len() as u32);
                draft_accepted = draft_accepted.saturating_add(outcome.verdict.accepted_prefix);
                let _ = draft.record_step(
                    outcome.verdict.proposed_tokens.len() as u32,
                    outcome.verdict.accepted_prefix,
                );
                if step_idx == 0
                    && let Some(conf) = outcome.first_word_confidence
                {
                    first_word_confidence = conf;
                }
                let emitted = outcome.emitted_token;
                if self.state.lock().backend.is_eog(handle, emitted) {
                    break;
                }
                generated_tokens = generated_tokens.saturating_add(1);
                let piece = self.state.lock().backend.token_to_piece(
                    handle,
                    emitted,
                    !fsm.grammar_active(),
                )?;
                match fsm.on_token(&piece) {
                    ThinkingAction::EmitThinking(text) => {
                        if request.flags.stream_thinking() && !text.is_empty() {
                            emit(InferEvent {
                                request_id: request.request_id,
                                kind: InferEventKind::ThinkingDelta,
                                text,
                                stats: InferStats::default(),
                                error: None,
                            });
                        }
                        pending_token = emitted;
                    }
                    ThinkingAction::EmitAnswer(text) => {
                        if !text.is_empty() {
                            if let Some(m) = matcher.as_mut() {
                                let _ = m.advance(&text);
                            }
                            emit(InferEvent {
                                request_id: request.request_id,
                                kind: InferEventKind::AnswerDelta,
                                text,
                                stats: InferStats::default(),
                                error: None,
                            });
                        }
                        pending_token = emitted;
                        if matcher.as_ref().is_some_and(GrammarMatcher::is_finished) {
                            break;
                        }
                    }
                    ThinkingAction::InjectCloseAndSwitchToAnswer(close_seq) => {
                        let close_tokens = self
                            .state
                            .lock()
                            .backend
                            .tokenize(handle, &close_seq, false, true)?;
                        if close_tokens.len() > 1 {
                            pos = self.prefill_slice(
                                handle,
                                slot,
                                &close_tokens[..close_tokens.len() - 1],
                                pos,
                                &abort_flag,
                                &yield_signal,
                            )?;
                        }
                        pending_token = *close_tokens.last().unwrap_or(&emitted);
                    }
                    ThinkingAction::Suppress => {
                        pending_token = emitted;
                    }
                }
            }

            let total_secs = started.elapsed().as_secs_f64().max(1e-6);
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    first_word_confidence,
                    prompt_tokens,
                    cached_tokens,
                    generated_tokens,
                    draft_accepted,
                    draft_proposed,
                    ttft_ms,
                    decode_tps: f64::from(generated_tokens) / total_secs,
                },
                error: None,
            });
            Ok(())
        })();

        {
            let mut state = self.state.lock();
            let _ = state.backend.set_abort_flag(handle, None);
            state.scheduler.finish_active(request.request_id);
        }
        run_result
    }

    fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
        let dummy = InferRequest {
            request_id: 0,
            role: Role::Embedder,
            priority: lokalbot_infer_proto::Priority::Background,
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
        let mut tokenized = Vec::with_capacity(inputs.len());
        for text in inputs {
            let tokens = self
                .state
                .lock()
                .backend
                .tokenize(handle, text, true, false)?;
            tokenized.push(tokens);
        }
        let slices: Vec<&[i32]> = tokenized.iter().map(Vec::as_slice).collect();
        self.state.lock().backend.embed_batch(handle, &slices)
    }

    fn abort(&self, request_id: u64) -> bool {
        self.state.lock().scheduler.abort(request_id)
    }

    fn residency(&self) -> ResidencySnapshot {
        let state = self.state.lock();
        state.arena.snapshot(3)
    }

    fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
    }
}
