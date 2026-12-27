use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result, anyhow};
use libloading::Library;
use lokalbot_infer_core::{
    AUTOCOMPLETE_HISTORY, AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput,
    MemoryBudget, ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef,
    VerifyOutcome,
};
use lokalbot_infer_proto::{ChatMessage, KvQuant, Role, SamplingParams, SpecMode};
use serde::{Deserialize, Serialize};

use crate::backend::{
    GgmlExecutor, format_chatml_fallback, format_gemma_turn_fallback, format_gemma4_fallback,
    format_muse_glimmer_fallback,
};

const GGML_TYPE_F16: c_int = 1;
const GGML_TYPE_Q5_0: c_int = 6;
const GGML_TYPE_Q8_0: c_int = 8;
const LLAMA_FLASH_ATTN_TYPE_AUTO: c_int = -1;
const LLAMA_FLASH_ATTN_TYPE_DISABLED: c_int = 0;
const LLAMA_FLASH_ATTN_TYPE_ENABLED: c_int = 1;
const MAX_DECODE_OUTPUT_ROWS: u32 = 32;
const PINNED_LLAMA_VERSION: &str = "1.2.0";
pub const PINNED_LLAMA_BUILD: &str = "b13604";
const LLAMA_DFLASH_VARIANT_DFLASH2: c_int = 1;
const LLAMA_PROCESS_TYPE_DECODE: c_int = 1;
const DFLASH2_DEFAULT_BLOCK_SIZE: usize = 16;
const DFLASH2_STATE_MAGIC: &[u8; 4] = b"LBD2";
const CPU_MOE_TENSOR_PATTERN: &CStr = c"\\.ffn_(up|down|gate|gate_up)_(ch|)exps";

#[cfg(not(target_pointer_width = "64"))]
compile_error!("lokalbot-infer-ggml FFI layouts require a 64-bit target matching llama.cpp b13604");

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LlamaModelTensorBuftOverride {
    pub pattern: *const c_char,
    pub buft: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LlamaModelParams {
    pub devices: *mut *mut c_void,
    pub tensor_buft_overrides: *const LlamaModelTensorBuftOverride,
    pub n_gpu_layers: i32,
    pub split_mode: c_int,
    pub load_mode: c_int,
    pub lazy_mode: c_int,
    pub main_gpu: i32,
    pub tensor_split: *const f32,
    pub progress_callback: Option<unsafe extern "C" fn(f32, *mut c_void) -> bool>,
    pub progress_callback_user_data: *mut c_void,
    pub kv_overrides: *const c_void,
    pub vocab_only: bool,
    pub check_tensors: bool,
    pub use_extra_bufts: bool,
    pub no_host: bool,
    pub no_alloc: bool,
    pub load_mtp: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LlamaContextParams {
    pub n_ctx: u32,
    pub n_batch: u32,
    pub n_ubatch: u32,
    pub n_seq_max: u32,
    pub n_rs_seq: u32,
    pub n_outputs_max: u32,
    pub n_outputs_max_per_seq: u32,
    pub n_threads: i32,
    pub n_threads_batch: i32,
    pub ctx_type: c_int,
    pub rope_scaling_type: c_int,
    pub pooling_type: c_int,
    pub attention_type: c_int,
    pub flash_attn_type: c_int,
    pub rope_freq_base: f32,
    pub rope_freq_scale: f32,
    pub yarn_ext_factor: f32,
    pub yarn_attn_factor: f32,
    pub yarn_beta_fast: f32,
    pub yarn_beta_slow: f32,
    pub yarn_orig_ctx: u32,
    pub cb_eval: Option<unsafe extern "C" fn(*mut c_void, bool, *mut c_void) -> bool>,
    pub cb_eval_user_data: *mut c_void,
    pub type_k: c_int,
    pub type_v: c_int,
    pub moe_cache_size: usize,
    pub moe_cache_cpu_share: f32,
    pub kv_offload_dir: *const c_char,
    pub abort_callback: Option<unsafe extern "C" fn(*mut c_void) -> bool>,
    pub abort_callback_data: *mut c_void,
    pub embeddings: bool,
    pub offload_kqv: bool,
    pub no_perf: bool,
    pub op_offload: bool,
    pub swa_full: bool,
    pub kv_unified: bool,
    pub samplers: *mut c_void,
    pub n_samplers: usize,
    pub ctx_other: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LlamaBatch {
    pub n_tokens: i32,
    pub token: *mut i32,
    pub embd: *mut f32,
    pub pos: *mut i32,
    pub n_seq_id: *mut i32,
    pub seq_id: *mut *mut i32,
    pub logits: *mut i8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LlamaChatMessage {
    pub role: *const c_char,
    pub content: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LlamaEmbd {
    data: *const f32,
    n_rows: usize,
    n_embd: usize,
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};

    assert!(size_of::<LlamaModelTensorBuftOverride>() == 16);
    assert!(align_of::<LlamaModelTensorBuftOverride>() == 8);
    assert!(offset_of!(LlamaModelTensorBuftOverride, pattern) == 0);
    assert!(offset_of!(LlamaModelTensorBuftOverride, buft) == 8);

    assert!(size_of::<LlamaModelParams>() == 80);
    assert!(align_of::<LlamaModelParams>() == 8);
    assert!(offset_of!(LlamaModelParams, devices) == 0);
    assert!(offset_of!(LlamaModelParams, tensor_buft_overrides) == 8);
    assert!(offset_of!(LlamaModelParams, n_gpu_layers) == 16);
    assert!(offset_of!(LlamaModelParams, split_mode) == 20);
    assert!(offset_of!(LlamaModelParams, load_mode) == 24);
    assert!(offset_of!(LlamaModelParams, lazy_mode) == 28);
    assert!(offset_of!(LlamaModelParams, main_gpu) == 32);
    assert!(offset_of!(LlamaModelParams, tensor_split) == 40);
    assert!(offset_of!(LlamaModelParams, progress_callback) == 48);
    assert!(offset_of!(LlamaModelParams, progress_callback_user_data) == 56);
    assert!(offset_of!(LlamaModelParams, kv_overrides) == 64);
    assert!(offset_of!(LlamaModelParams, vocab_only) == 72);
    assert!(offset_of!(LlamaModelParams, check_tensors) == 73);
    assert!(offset_of!(LlamaModelParams, use_extra_bufts) == 74);
    assert!(offset_of!(LlamaModelParams, no_host) == 75);
    assert!(offset_of!(LlamaModelParams, no_alloc) == 76);
    assert!(offset_of!(LlamaModelParams, load_mtp) == 77);

    assert!(size_of::<LlamaContextParams>() == 184);
    assert!(align_of::<LlamaContextParams>() == 8);
    assert!(offset_of!(LlamaContextParams, n_ctx) == 0);
    assert!(offset_of!(LlamaContextParams, n_batch) == 4);
    assert!(offset_of!(LlamaContextParams, n_ubatch) == 8);
    assert!(offset_of!(LlamaContextParams, n_seq_max) == 12);
    assert!(offset_of!(LlamaContextParams, n_rs_seq) == 16);
    assert!(offset_of!(LlamaContextParams, n_outputs_max) == 20);
    assert!(offset_of!(LlamaContextParams, n_outputs_max_per_seq) == 24);
    assert!(offset_of!(LlamaContextParams, n_threads) == 28);
    assert!(offset_of!(LlamaContextParams, n_threads_batch) == 32);
    assert!(offset_of!(LlamaContextParams, ctx_type) == 36);
    assert!(offset_of!(LlamaContextParams, rope_scaling_type) == 40);
    assert!(offset_of!(LlamaContextParams, pooling_type) == 44);
    assert!(offset_of!(LlamaContextParams, attention_type) == 48);
    assert!(offset_of!(LlamaContextParams, flash_attn_type) == 52);
    assert!(offset_of!(LlamaContextParams, rope_freq_base) == 56);
    assert!(offset_of!(LlamaContextParams, rope_freq_scale) == 60);
    assert!(offset_of!(LlamaContextParams, yarn_ext_factor) == 64);
    assert!(offset_of!(LlamaContextParams, yarn_attn_factor) == 68);
    assert!(offset_of!(LlamaContextParams, yarn_beta_fast) == 72);
    assert!(offset_of!(LlamaContextParams, yarn_beta_slow) == 76);
    assert!(offset_of!(LlamaContextParams, yarn_orig_ctx) == 80);
    assert!(offset_of!(LlamaContextParams, cb_eval) == 88);
    assert!(offset_of!(LlamaContextParams, cb_eval_user_data) == 96);
    assert!(offset_of!(LlamaContextParams, type_k) == 104);
    assert!(offset_of!(LlamaContextParams, type_v) == 108);
    assert!(offset_of!(LlamaContextParams, moe_cache_size) == 112);
    assert!(offset_of!(LlamaContextParams, moe_cache_cpu_share) == 120);
    assert!(offset_of!(LlamaContextParams, kv_offload_dir) == 128);
    assert!(offset_of!(LlamaContextParams, abort_callback) == 136);
    assert!(offset_of!(LlamaContextParams, abort_callback_data) == 144);
    assert!(offset_of!(LlamaContextParams, embeddings) == 152);
    assert!(offset_of!(LlamaContextParams, offload_kqv) == 153);
    assert!(offset_of!(LlamaContextParams, no_perf) == 154);
    assert!(offset_of!(LlamaContextParams, op_offload) == 155);
    assert!(offset_of!(LlamaContextParams, swa_full) == 156);
    assert!(offset_of!(LlamaContextParams, kv_unified) == 157);
    assert!(offset_of!(LlamaContextParams, samplers) == 160);
    assert!(offset_of!(LlamaContextParams, n_samplers) == 168);
    assert!(offset_of!(LlamaContextParams, ctx_other) == 176);

    assert!(size_of::<LlamaBatch>() == 56);
    assert!(align_of::<LlamaBatch>() == 8);
    assert!(offset_of!(LlamaBatch, n_tokens) == 0);
    assert!(offset_of!(LlamaBatch, token) == 8);
    assert!(offset_of!(LlamaBatch, embd) == 16);
    assert!(offset_of!(LlamaBatch, pos) == 24);
    assert!(offset_of!(LlamaBatch, n_seq_id) == 32);
    assert!(offset_of!(LlamaBatch, seq_id) == 40);
    assert!(offset_of!(LlamaBatch, logits) == 48);

    assert!(size_of::<LlamaChatMessage>() == 16);
    assert!(align_of::<LlamaChatMessage>() == 8);
    assert!(offset_of!(LlamaChatMessage, role) == 0);
    assert!(offset_of!(LlamaChatMessage, content) == 8);

    assert!(size_of::<LlamaEmbd>() == 24);
    assert!(align_of::<LlamaEmbd>() == 8);
    assert!(offset_of!(LlamaEmbd, data) == 0);
    assert!(offset_of!(LlamaEmbd, n_rows) == 8);
    assert!(offset_of!(LlamaEmbd, n_embd) == 16);
};

type FnVersion = unsafe extern "C" fn() -> *const c_char;

type FnBackendInit = unsafe extern "C" fn();
type FnBackendFree = unsafe extern "C" fn();
type FnGgmlBackendLoadAllFromPath = unsafe extern "C" fn(*const c_char);
type FnGgmlBackendCpuBufferType = unsafe extern "C" fn() -> *mut c_void;
type FnSupportsFlag = unsafe extern "C" fn() -> bool;
type FnMaxSize = unsafe extern "C" fn() -> usize;
type FnTimeUs = unsafe extern "C" fn() -> i64;
type FnModelDefaultParams = unsafe extern "C" fn() -> LlamaModelParams;
type FnContextDefaultParams = unsafe extern "C" fn() -> LlamaContextParams;
type FnModelLoadFromFile = unsafe extern "C" fn(*const c_char, LlamaModelParams) -> *mut c_void;
type FnModelFree = unsafe extern "C" fn(*mut c_void);
type FnInitFromModel = unsafe extern "C" fn(*mut c_void, LlamaContextParams) -> *mut c_void;
type FnContextFree = unsafe extern "C" fn(*mut c_void);
type FnModelGetVocab = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnVocabNTokens = unsafe extern "C" fn(*const c_void) -> i32;
type FnVocabIsEog = unsafe extern "C" fn(*const c_void, i32) -> bool;
type FnTokenize =
    unsafe extern "C" fn(*const c_void, *const c_char, i32, *mut i32, i32, bool, bool) -> i32;
type FnTokenToPiece = unsafe extern "C" fn(*const c_void, i32, *mut c_char, i32, i32, bool) -> i32;
type FnDecode = unsafe extern "C" fn(*mut c_void, LlamaBatch) -> i32;
type FnGetLogitsIth = unsafe extern "C" fn(*mut c_void, i32) -> *mut f32;
type FnGetMemory = unsafe extern "C" fn(*const c_void) -> *mut c_void;
type FnMemorySeqCp = unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32);
type FnMemorySeqRm = unsafe extern "C" fn(*mut c_void, i32, i32, i32) -> bool;
type FnSetAbortCallback = unsafe extern "C" fn(
    *mut c_void,
    Option<unsafe extern "C" fn(*mut c_void) -> bool>,
    *mut c_void,
);
type FnStateSeqGetSize = unsafe extern "C" fn(*mut c_void, i32) -> usize;
type FnStateSeqGetData = unsafe extern "C" fn(*mut c_void, *mut u8, usize, i32) -> usize;
type FnStateSeqSetData = unsafe extern "C" fn(*mut c_void, *const u8, usize, i32) -> usize;
type FnModelNEmbdOut = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelIsRecurrent = unsafe extern "C" fn(*const c_void) -> bool;
type FnModelIsHybrid = unsafe extern "C" fn(*const c_void) -> bool;
type FnGetEmbeddingsSeq = unsafe extern "C" fn(*mut c_void, i32) -> *mut f32;
type FnGetEmbeddingsIth = unsafe extern "C" fn(*mut c_void, i32) -> *mut f32;
type FnModelChatTemplate = unsafe extern "C" fn(*const c_void, *const c_char) -> *const c_char;
type FnChatApplyTemplate = unsafe extern "C" fn(
    *const c_char,
    *const LlamaChatMessage,
    usize,
    bool,
    *mut c_char,
    i32,
) -> i32;
type FnModelDFlashVariant = unsafe extern "C" fn(*const c_void) -> c_int;
type FnModelDFlashSelectorTopK = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelTargetLayerIds = unsafe extern "C" fn(*const c_void) -> *const i32;
type FnModelTargetLayerIdsN = unsafe extern "C" fn(*const c_void) -> u32;
type FnModelNEmbd = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelMetaValStr =
    unsafe extern "C" fn(*const c_void, *const c_char, *mut c_char, usize) -> i32;
type FnVocabMask = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelNSwa = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelNLayer = unsafe extern "C" fn(*const c_void) -> i32;
type FnModelNLayerSwa = unsafe extern "C" fn(*const c_void) -> i32;
type FnNRsSeq = unsafe extern "C" fn(*const c_void) -> u32;
type FnNUbatch = unsafe extern "C" fn(*const c_void) -> u32;
type FnNCtxSeq = unsafe extern "C" fn(*const c_void) -> u32;
type FnMemorySeqPosMax = unsafe extern "C" fn(*mut c_void, i32) -> i32;
type FnSetEmbeddingsLayerInp = unsafe extern "C" fn(*mut c_void, u32, bool);
type FnGetEmbeddingsLayerInp = unsafe extern "C" fn(*mut c_void, u32) -> *const f32;
type FnSetEmbeddingsLayerInpDev = unsafe extern "C" fn(*mut c_void, bool);
type FnSupportsEmbdRow = unsafe extern "C" fn(*const c_void) -> bool;
type FnSetEmbeddingsNextn = unsafe extern "C" fn(*mut c_void, bool, bool);
type FnGetEmbeddingsNextn = unsafe extern "C" fn(*mut c_void) -> *const f32;
type FnSetCausalAttn = unsafe extern "C" fn(*mut c_void, bool);
type FnBatchExtInit = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
type FnBatchExtFree = unsafe extern "C" fn(*mut c_void);
type FnBatchExtClear = unsafe extern "C" fn(*mut c_void);
type FnBatchExtAddToken = unsafe extern "C" fn(*mut c_void, i32, i32) -> i32;
type FnBatchExtAddEmbd = unsafe extern "C" fn(*mut c_void, i32, LlamaEmbd) -> i32;
type FnBatchExtAddEmbdRow = unsafe extern "C" fn(*mut c_void, i32, i32) -> i32;
type FnBatchExtSetPos = unsafe extern "C" fn(*mut c_void, i32, *const i32) -> bool;
type FnBatchExtSetOutputLogits = unsafe extern "C" fn(*mut c_void, i32, bool) -> bool;
type FnProcess = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void) -> i32;

#[derive(Clone, Copy)]
struct DFlash2Fns {
    model_dflash_variant: FnModelDFlashVariant,
    model_dflash_selector_top_k: FnModelDFlashSelectorTopK,
    model_target_layer_ids: FnModelTargetLayerIds,
    model_target_layer_ids_n: FnModelTargetLayerIdsN,
    model_n_embd: FnModelNEmbd,
    model_meta_val_str: FnModelMetaValStr,
    vocab_mask: FnVocabMask,
    model_n_swa: FnModelNSwa,
    model_n_layer: FnModelNLayer,
    model_n_layer_swa: FnModelNLayerSwa,
    n_rs_seq: FnNRsSeq,
    n_ubatch: FnNUbatch,
    n_ctx_seq: FnNCtxSeq,
    memory_seq_pos_max: FnMemorySeqPosMax,
    set_embeddings_layer_inp: FnSetEmbeddingsLayerInp,
    get_embeddings_layer_inp: FnGetEmbeddingsLayerInp,
    set_embeddings_layer_inp_dev: FnSetEmbeddingsLayerInpDev,
    supports_embd_row: FnSupportsEmbdRow,
    set_embeddings_nextn: FnSetEmbeddingsNextn,
    get_embeddings_nextn: FnGetEmbeddingsNextn,
    set_causal_attn: FnSetCausalAttn,
    batch_ext_init: FnBatchExtInit,
    batch_ext_free: FnBatchExtFree,
    batch_ext_clear: FnBatchExtClear,
    batch_ext_add_token: FnBatchExtAddToken,
    batch_ext_add_embd: FnBatchExtAddEmbd,
    batch_ext_add_embd_row: FnBatchExtAddEmbdRow,
    batch_ext_set_pos: FnBatchExtSetPos,
    batch_ext_set_output_logits: FnBatchExtSetOutputLogits,
    process: FnProcess,
}

impl DFlash2Fns {
    fn resolve(library: &Library) -> Option<Self> {
        unsafe {
            Some(Self {
                model_dflash_variant: *library
                    .get::<FnModelDFlashVariant>(b"llama_model_dflash_variant\0")
                    .ok()?,
                model_dflash_selector_top_k: *library
                    .get::<FnModelDFlashSelectorTopK>(b"llama_model_dflash_selector_top_k\0")
                    .ok()?,
                model_target_layer_ids: *library
                    .get::<FnModelTargetLayerIds>(b"llama_model_target_layer_ids\0")
                    .ok()?,
                model_target_layer_ids_n: *library
                    .get::<FnModelTargetLayerIdsN>(b"llama_model_target_layer_ids_n\0")
                    .ok()?,
                model_n_embd: *library.get::<FnModelNEmbd>(b"llama_model_n_embd\0").ok()?,
                model_meta_val_str: *library
                    .get::<FnModelMetaValStr>(b"llama_model_meta_val_str\0")
                    .ok()?,
                vocab_mask: *library.get::<FnVocabMask>(b"llama_vocab_mask\0").ok()?,
                model_n_swa: *library.get::<FnModelNSwa>(b"llama_model_n_swa\0").ok()?,
                model_n_layer: *library
                    .get::<FnModelNLayer>(b"llama_model_n_layer\0")
                    .ok()?,
                model_n_layer_swa: *library
                    .get::<FnModelNLayerSwa>(b"llama_model_n_layer_swa\0")
                    .ok()?,
                n_rs_seq: *library.get::<FnNRsSeq>(b"llama_n_rs_seq\0").ok()?,
                n_ubatch: *library.get::<FnNUbatch>(b"llama_n_ubatch\0").ok()?,
                n_ctx_seq: *library.get::<FnNCtxSeq>(b"llama_n_ctx_seq\0").ok()?,
                memory_seq_pos_max: *library
                    .get::<FnMemorySeqPosMax>(b"llama_memory_seq_pos_max\0")
                    .ok()?,
                set_embeddings_layer_inp: *library
                    .get::<FnSetEmbeddingsLayerInp>(b"llama_set_embeddings_layer_inp\0")
                    .ok()?,
                get_embeddings_layer_inp: *library
                    .get::<FnGetEmbeddingsLayerInp>(b"llama_get_embeddings_layer_inp\0")
                    .ok()?,
                set_embeddings_layer_inp_dev: *library
                    .get::<FnSetEmbeddingsLayerInpDev>(b"llama_set_embeddings_layer_inp_dev\0")
                    .ok()?,
                supports_embd_row: *library
                    .get::<FnSupportsEmbdRow>(b"llama_supports_embd_row\0")
                    .ok()?,
                set_embeddings_nextn: *library
                    .get::<FnSetEmbeddingsNextn>(b"llama_set_embeddings_nextn\0")
                    .ok()?,
                get_embeddings_nextn: *library
                    .get::<FnGetEmbeddingsNextn>(b"llama_get_embeddings_nextn\0")
                    .ok()?,
                set_causal_attn: *library
                    .get::<FnSetCausalAttn>(b"llama_set_causal_attn\0")
                    .ok()?,
                batch_ext_init: *library
                    .get::<FnBatchExtInit>(b"llama_batch_ext_init\0")
                    .ok()?,
                batch_ext_free: *library
                    .get::<FnBatchExtFree>(b"llama_batch_ext_free\0")
                    .ok()?,
                batch_ext_clear: *library
                    .get::<FnBatchExtClear>(b"llama_batch_ext_clear\0")
                    .ok()?,
                batch_ext_add_token: *library
                    .get::<FnBatchExtAddToken>(b"llama_batch_ext_add_token\0")
                    .ok()?,
                batch_ext_add_embd: *library
                    .get::<FnBatchExtAddEmbd>(b"llama_batch_ext_add_embd\0")
                    .ok()?,
                batch_ext_add_embd_row: *library
                    .get::<FnBatchExtAddEmbdRow>(b"llama_batch_ext_add_embd_row\0")
                    .ok()?,
                batch_ext_set_pos: *library
                    .get::<FnBatchExtSetPos>(b"llama_batch_ext_set_pos\0")
                    .ok()?,
                batch_ext_set_output_logits: *library
                    .get::<FnBatchExtSetOutputLogits>(b"llama_batch_ext_set_output_logits\0")
                    .ok()?,
                process: *library.get::<FnProcess>(b"llama_process\0").ok()?,
            })
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibLlamaCapabilities {
    pub library_path: PathBuf,
    pub llama_version: String,
    pub supports_mmap: bool,
    pub supports_mlock: bool,
    pub supports_gpu_offload: bool,
    pub max_devices: usize,
    pub max_parallel_sequences: usize,
    pub core_symbols_resolved: usize,
}

const REQUIRED_CORE_SYMBOLS: &[&[u8]] = &[
    b"llama_version\0",
    b"llama_backend_init\0",
    b"llama_backend_free\0",
    b"llama_model_default_params\0",
    b"llama_context_default_params\0",
    b"llama_model_load_from_file\0",
    b"llama_model_free\0",
    b"llama_init_from_model\0",
    b"llama_free\0",
    b"llama_model_get_vocab\0",
    b"llama_model_n_embd_nextn\0",
    b"llama_vocab_n_tokens\0",
    b"llama_vocab_is_eog\0",
    b"llama_tokenize\0",
    b"llama_token_to_piece\0",
    b"llama_decode\0",
    b"llama_get_logits_ith\0",
    b"llama_get_memory\0",
    b"llama_memory_seq_rm\0",
    b"llama_memory_seq_cp\0",
    b"llama_set_abort_callback\0",
    b"llama_state_seq_get_size\0",
    b"llama_state_seq_get_data\0",
    b"llama_state_seq_set_data\0",
    b"llama_supports_mmap\0",
    b"llama_supports_mlock\0",
    b"llama_supports_gpu_offload\0",
    b"llama_max_devices\0",
    b"llama_max_parallel_sequences\0",
    b"llama_time_us\0",
];

pub struct LibLlamaLibrary {
    path: PathBuf,
    library: Library,
    ggml_library: Option<Library>,
    ggml_base_library: Option<Library>,
    has_vulkan_backend: bool,
    capabilities: LibLlamaCapabilities,
    fn_tokenize: FnTokenize,
    fn_decode: FnDecode,
    fn_get_logits_ith: FnGetLogitsIth,
    fn_vocab_is_eog: FnVocabIsEog,
    fn_token_to_piece: FnTokenToPiece,
    fn_get_memory: FnGetMemory,
    fn_memory_seq_rm: FnMemorySeqRm,
    fn_memory_seq_cp: FnMemorySeqCp,
    fn_set_abort_callback: FnSetAbortCallback,
    fn_state_seq_get_size: FnStateSeqGetSize,
    fn_state_seq_get_data: FnStateSeqGetData,
    fn_state_seq_set_data: FnStateSeqSetData,
    dflash2: Option<DFlash2Fns>,
}

impl LibLlamaLibrary {
    pub fn default_library_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        }
    }

    fn ggml_library_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "libggml.dylib"
        } else if cfg!(windows) {
            "ggml.dll"
        } else {
            "libggml.so"
        }
    }

    fn ggml_base_library_name() -> &'static str {
        if cfg!(target_os = "macos") {
            "libggml-base.dylib"
        } else if cfg!(windows) {
            "ggml-base.dll"
        } else {
            "libggml-base.so"
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        check_runtime_build_metadata(path)?;
        let ggml_library = path.parent().and_then(|dir| {
            let candidate = dir.join(Self::ggml_library_name());
            if candidate.is_file() {
                unsafe { Library::new(&candidate).ok() }
            } else {
                None
            }
        });
        let ggml_base_library = path.parent().and_then(|dir| {
            let candidate = dir.join(Self::ggml_base_library_name());
            if candidate.is_file() {
                unsafe { Library::new(&candidate).ok() }
            } else {
                None
            }
        });
        if let (Some(ggml), Some(dir)) = (&ggml_library, path.parent())
            && let Ok(c_dir) = CString::new(dir.to_string_lossy().as_bytes())
        {
            unsafe {
                if let Ok(load_all) =
                    ggml.get::<FnGgmlBackendLoadAllFromPath>(b"ggml_backend_load_all_from_path\0")
                {
                    load_all(c_dir.as_ptr());
                }
            }
        }

        let has_vulkan_backend = path.parent().is_some_and(|dir| {
            let has_vulkan =
                dir.join("ggml-vulkan.dll").is_file() || dir.join("libggml-vulkan.so").is_file();
            let has_cuda =
                dir.join("ggml-cuda.dll").is_file() || dir.join("libggml-cuda.so").is_file();
            has_vulkan && !has_cuda
        });

        let library = unsafe { Library::new(path) }
            .with_context(|| format!("failed to load libllama from {}", path.display()))?;
        let mut resolved = 0usize;
        for name in REQUIRED_CORE_SYMBOLS {
            unsafe {
                let _sym = library.get::<*const c_void>(name).with_context(|| {
                    format!(
                        "missing required symbol {} in {}",
                        String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]),
                        path.display()
                    )
                })?;
            }
            resolved += 1;
        }
        let llama_version = unsafe {
            let version_fn = *library.get::<FnVersion>(b"llama_version\0")?;
            check_llama_version_ptr(version_fn(), path)?
        };
        unsafe {
            let model_defaults =
                *library.get::<FnModelDefaultParams>(b"llama_model_default_params\0")?;
            let context_defaults =
                *library.get::<FnContextDefaultParams>(b"llama_context_default_params\0")?;
            validate_default_params_abi(&model_defaults(), &context_defaults(), path)?;
        }
        let capabilities = unsafe {
            let supports_mmap = *library.get::<FnSupportsFlag>(b"llama_supports_mmap\0")?;
            let supports_mlock = *library.get::<FnSupportsFlag>(b"llama_supports_mlock\0")?;
            let supports_gpu_offload =
                *library.get::<FnSupportsFlag>(b"llama_supports_gpu_offload\0")?;
            let max_devices = *library.get::<FnMaxSize>(b"llama_max_devices\0")?;
            let max_parallel_sequences =
                *library.get::<FnMaxSize>(b"llama_max_parallel_sequences\0")?;
            LibLlamaCapabilities {
                library_path: path.to_path_buf(),
                llama_version,
                supports_mmap: supports_mmap(),
                supports_mlock: supports_mlock(),
                supports_gpu_offload: supports_gpu_offload(),
                max_devices: max_devices(),
                max_parallel_sequences: max_parallel_sequences(),
                core_symbols_resolved: resolved,
            }
        };
        let (
            fn_tokenize,
            fn_decode,
            fn_get_logits_ith,
            fn_vocab_is_eog,
            fn_token_to_piece,
            fn_get_memory,
            fn_memory_seq_rm,
            fn_memory_seq_cp,
            fn_set_abort_callback,
            fn_state_seq_get_size,
            fn_state_seq_get_data,
            fn_state_seq_set_data,
        ) = unsafe {
            (
                *library.get::<FnTokenize>(b"llama_tokenize\0")?,
                *library.get::<FnDecode>(b"llama_decode\0")?,
                *library.get::<FnGetLogitsIth>(b"llama_get_logits_ith\0")?,
                *library.get::<FnVocabIsEog>(b"llama_vocab_is_eog\0")?,
                *library.get::<FnTokenToPiece>(b"llama_token_to_piece\0")?,
                *library.get::<FnGetMemory>(b"llama_get_memory\0")?,
                *library.get::<FnMemorySeqRm>(b"llama_memory_seq_rm\0")?,
                *library.get::<FnMemorySeqCp>(b"llama_memory_seq_cp\0")?,
                *library.get::<FnSetAbortCallback>(b"llama_set_abort_callback\0")?,
                *library.get::<FnStateSeqGetSize>(b"llama_state_seq_get_size\0")?,
                *library.get::<FnStateSeqGetData>(b"llama_state_seq_get_data\0")?,
                *library.get::<FnStateSeqSetData>(b"llama_state_seq_set_data\0")?,
            )
        };
        let dflash2 = DFlash2Fns::resolve(&library);
        Ok(Self {
            path: path.to_path_buf(),
            library,
            ggml_library,
            ggml_base_library,
            has_vulkan_backend,
            capabilities,
            fn_tokenize,
            fn_decode,
            fn_get_logits_ith,
            fn_vocab_is_eog,
            fn_token_to_piece,
            fn_get_memory,
            fn_memory_seq_rm,
            fn_memory_seq_cp,
            fn_set_abort_callback,
            fn_state_seq_get_size,
            fn_state_seq_get_data,
            fn_state_seq_set_data,
            dflash2,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn capabilities(&self) -> &LibLlamaCapabilities {
        &self.capabilities
    }

    pub fn has_vulkan_backend(&self) -> bool {
        self.has_vulkan_backend
    }

    pub fn supports_dflash2(&self) -> bool {
        self.dflash2.is_some()
    }

    pub fn init_backend(&self) -> Result<()> {
        unsafe {
            let init = *self.library.get::<FnBackendInit>(b"llama_backend_init\0")?;
            init();
        }
        Ok(())
    }

    pub fn free_backend(&self) -> Result<()> {
        unsafe {
            let free = *self.library.get::<FnBackendFree>(b"llama_backend_free\0")?;
            free();
        }
        Ok(())
    }

    pub fn time_us(&self) -> Result<i64> {
        unsafe {
            let now = *self.library.get::<FnTimeUs>(b"llama_time_us\0")?;
            Ok(now())
        }
    }

    fn cpu_buffer_type(&self) -> Option<*mut c_void> {
        let sym = b"ggml_backend_cpu_buffer_type\0";
        unsafe {
            if let Some(ggml) = &self.ggml_library
                && let Ok(f) = ggml.get::<FnGgmlBackendCpuBufferType>(sym)
            {
                return Some(f());
            }
            if let Some(ggml_base) = &self.ggml_base_library
                && let Ok(f) = ggml_base.get::<FnGgmlBackendCpuBufferType>(sym)
            {
                return Some(f());
            }
            if let Ok(f) = self.library.get::<FnGgmlBackendCpuBufferType>(sym) {
                return Some(f());
            }
        }
        None
    }
}

fn check_runtime_build_metadata(path: &Path) -> Result<()> {
    let Some(lib_dir) = path.parent() else {
        return Ok(());
    };
    let marker_path = lib_dir.join(".lokalbot-build");
    if marker_path.is_file() {
        let contents = std::fs::read_to_string(&marker_path)
            .with_context(|| format!("failed to read {}", marker_path.display()))?;
        let first_line = contents
            .lines()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("");
        let found = first_line.trim().split('-').next().unwrap_or("");
        if found != PINNED_LLAMA_BUILD {
            return Err(anyhow!(
                "incompatible libllama build marker {found:?} in {}; expected {PINNED_LLAMA_BUILD}",
                marker_path.display()
            ));
        }
    }
    let mut candidate_dir = Some(lib_dir);
    for _ in 0..2 {
        let Some(dir) = candidate_dir else {
            break;
        };
        let install_path = dir.join("install.json");
        if install_path.is_file() {
            let bytes = std::fs::read(&install_path)
                .with_context(|| format!("failed to read {}", install_path.display()))?;
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
                && let Some(obj) = value.as_object()
                && let Some(found) = obj.get("build").and_then(|v| v.as_str())
                && (obj.contains_key("asset")
                    || obj.contains_key("backend")
                    || obj.contains_key("server"))
            {
                if found != PINNED_LLAMA_BUILD {
                    return Err(anyhow!(
                        "incompatible libllama install build {found:?} in {}; expected {PINNED_LLAMA_BUILD}",
                        install_path.display()
                    ));
                }
                break;
            }
        }
        candidate_dir = dir.parent();
    }
    Ok(())
}

fn is_compatible_llama_version(version: &str) -> bool {
    version == PINNED_LLAMA_VERSION || version.strip_suffix("-dev") == Some(PINNED_LLAMA_VERSION)
}

unsafe fn check_llama_version_ptr(raw: *const c_char, path: &Path) -> Result<String> {
    if raw.is_null() {
        return Err(anyhow!(
            "llama_version returned null in {}; expected {PINNED_LLAMA_VERSION}",
            path.display()
        ));
    }
    let version = unsafe { CStr::from_ptr(raw) }
        .to_str()
        .map_err(|_| {
            anyhow!(
                "llama_version returned non-UTF-8 string in {}; expected {PINNED_LLAMA_VERSION}",
                path.display()
            )
        })?
        .to_owned();
    if !is_compatible_llama_version(&version) {
        return Err(anyhow!(
            "incompatible libllama version {version:?} in {}; expected {PINNED_LLAMA_VERSION}",
            path.display()
        ));
    }
    Ok(version)
}

fn validate_default_params_abi(
    mparams: &LlamaModelParams,
    cparams: &LlamaContextParams,
    path: &Path,
) -> Result<()> {
    let model_ok = mparams.devices.is_null()
        && mparams.tensor_buft_overrides.is_null()
        && mparams.n_gpu_layers == -1
        && mparams.main_gpu == 0
        && mparams.tensor_split.is_null()
        && mparams.progress_callback.is_none()
        && mparams.progress_callback_user_data.is_null()
        && mparams.kv_overrides.is_null()
        && !mparams.vocab_only
        && !mparams.check_tensors
        && mparams.use_extra_bufts
        && !mparams.no_host
        && !mparams.no_alloc
        && !mparams.load_mtp;
    if !model_ok {
        return Err(anyhow!(
            "llama_model_default_params ABI mismatch in {}",
            path.display()
        ));
    }
    let ctx_ok = cparams.n_ctx == 512
        && cparams.n_batch == 2048
        && cparams.n_ubatch == 512
        && cparams.n_seq_max == 1
        && cparams.n_rs_seq == 0
        && cparams.n_outputs_max == 0
        && cparams.n_outputs_max_per_seq == 1
        && cparams.flash_attn_type == LLAMA_FLASH_ATTN_TYPE_AUTO
        && cparams.cb_eval.is_none()
        && cparams.cb_eval_user_data.is_null()
        && cparams.type_k == GGML_TYPE_F16
        && cparams.type_v == GGML_TYPE_F16
        && cparams.moe_cache_size == 0
        && cparams.kv_offload_dir.is_null()
        && cparams.abort_callback.is_none()
        && cparams.abort_callback_data.is_null()
        && !cparams.embeddings
        && cparams.offload_kqv
        && cparams.no_perf
        && cparams.op_offload
        && cparams.swa_full
        && !cparams.kv_unified
        && cparams.samplers.is_null()
        && cparams.n_samplers == 0
        && cparams.ctx_other.is_null();
    if !ctx_ok {
        return Err(anyhow!(
            "llama_context_default_params ABI mismatch in {}",
            path.display()
        ));
    }
    Ok(())
}

fn build_cpu_moe_overrides(cpu_buft: *mut c_void) -> [LlamaModelTensorBuftOverride; 2] {
    [
        LlamaModelTensorBuftOverride {
            pattern: CPU_MOE_TENSOR_PATTERN.as_ptr(),
            buft: cpu_buft,
        },
        LlamaModelTensorBuftOverride {
            pattern: ptr::null(),
            buft: ptr::null_mut(),
        },
    ]
}

fn resolve_model_offload(
    spec: &ModelLoadSpec,
    budget: &MemoryBudget,
    supports_gpu_offload: bool,
    resolve_cpu_buft: impl FnOnce() -> Option<*mut c_void>,
) -> (i32, Option<[LlamaModelTensorBuftOverride; 2]>) {
    if spec.cpu_only || budget.gpu_bytes == 0 || !supports_gpu_offload {
        return (0, None);
    }
    if spec.cpu_moe {
        match resolve_cpu_buft() {
            Some(buft) if !buft.is_null() => (99, Some(build_cpu_moe_overrides(buft))),
            _ => {
                eprintln!(
                    "lokalbot-infer-ggml: warning: ggml_backend_cpu_buffer_type unavailable; falling back to CPU-only load for {}",
                    spec.model_id
                );
                (0, None)
            }
        }
    } else {
        (99, None)
    }
}

fn configure_context_params(
    cparams: &mut LlamaContextParams,
    spec: &ModelLoadSpec,
    cpu_moe_active: bool,
    has_vulkan_backend: bool,
    gpu_offload_active: bool,
) {
    let is_embedder = matches!(spec.role, Role::Embedder | Role::MediaEmbedder);
    cparams.n_ctx = spec.context_tokens.max(512);
    cparams.n_batch = if is_embedder { cparams.n_ctx } else { 2_048 };
    cparams.n_ubatch = cparams.n_batch;
    cparams.n_outputs_max = if is_embedder {
        cparams.n_batch
    } else {
        MAX_DECODE_OUTPUT_ROWS
    };
    cparams.n_outputs_max_per_seq = if is_embedder {
        cparams.n_batch
    } else {
        MAX_DECODE_OUTPUT_ROWS.min(17)
    };
    cparams.n_seq_max = if is_embedder {
        if cparams.n_batch.is_multiple_of(4) {
            4
        } else {
            1
        }
    } else if spec.role == Role::Autocomplete {
        3 + AUTOCOMPLETE_HISTORY.len() as u32
    } else {
        3
    };
    cparams.kv_unified = matches!(
        spec.role,
        Role::Think | Role::Autocomplete | Role::Embedder | Role::MediaEmbedder
    );
    cparams.swa_full = spec.role == Role::Autocomplete;
    cparams.embeddings = is_embedder;
    let (type_k, type_v) = LibLlamaExecutor::kv_ggml_types(spec.kv_quant);
    cparams.type_k = type_k;
    cparams.type_v = type_v;
    cparams.flash_attn_type = if spec.kv_quant != KvQuant::Fp16 {
        LLAMA_FLASH_ATTN_TYPE_ENABLED
    } else if spec.role == Role::Autocomplete && has_vulkan_backend {
        LLAMA_FLASH_ATTN_TYPE_DISABLED
    } else {
        LLAMA_FLASH_ATTN_TYPE_AUTO
    };
    cparams.moe_cache_size = if spec.cpu_moe && cpu_moe_active {
        spec.moe_cache_bytes.map_or(0, |bytes| bytes as usize)
    } else {
        0
    };
    let avail = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
    let decode_cap = if gpu_offload_active { 8 } else { 16 };
    cparams.n_threads = avail.clamp(1, decode_cap) as i32;
    cparams.n_threads_batch =
        batch_threads(spec.role, avail, crate::hardware::performance_core_count());
}

fn truncate_embed_tokens(
    tokens: &[i32],
    max_tokens: usize,
    is_eog: impl Fn(i32) -> bool,
) -> Vec<i32> {
    if max_tokens == 0 {
        return Vec::new();
    }
    if tokens.len() <= max_tokens {
        return tokens.to_vec();
    }
    let last = tokens[tokens.len() - 1];
    if max_tokens >= 2 && is_eog(last) {
        let mut out = Vec::with_capacity(max_tokens);
        out.extend_from_slice(&tokens[..max_tokens - 1]);
        out.push(last);
        out
    } else {
        tokens[..max_tokens].to_vec()
    }
}

fn truncate_target_and_draft_kv(
    tgt_ok: bool,
    has_draft: bool,
    truncate_draft: impl FnOnce() -> bool,
    clear_draft: impl FnOnce(),
) -> bool {
    if !tgt_ok {
        return false;
    }
    if has_draft && !truncate_draft() {
        clear_draft();
    }
    true
}

fn seed_to_rng_state(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn apply_repeat_penalty(logit: f32, penalty: f32) -> f32 {
    if logit < 0.0 {
        logit * penalty
    } else {
        logit / penalty
    }
}

fn build_repeat_penalty_bits(
    vocab_len: usize,
    recent_tokens: &[i32],
    sampling: &SamplingParams,
) -> Vec<u64> {
    if sampling.repeat_penalty == 1.0
        || !sampling.repeat_penalty.is_finite()
        || sampling.repeat_penalty <= 0.0
        || sampling.repeat_last_n == 0
        || recent_tokens.is_empty()
    {
        return Vec::new();
    }
    let window = if sampling.repeat_last_n < 0 {
        recent_tokens
    } else {
        let keep = sampling.repeat_last_n as usize;
        &recent_tokens[recent_tokens.len().saturating_sub(keep)..]
    };
    let mut bits = vec![0u64; vocab_len.div_ceil(64)];
    for &tok in window {
        if tok >= 0 && (tok as usize) < vocab_len {
            let idx = tok as usize;
            bits[idx >> 6] |= 1u64 << (idx & 63);
        }
    }
    bits
}

fn batch_threads(role: Role, available: usize, performance_cores: Option<usize>) -> i32 {
    let limit = match (role, performance_cores) {
        (Role::Autocomplete, Some(cores)) if cores > 0 => available.min(cores),
        _ => available,
    };
    limit.clamp(1, 16) as i32
}

fn required_resize_capacity(n: i32, op: &str) -> Result<usize> {
    if n >= 0 {
        return Err(anyhow!("{op} returned non-negative resize code {n}"));
    }
    let positive = n
        .checked_neg()
        .ok_or_else(|| anyhow!("{op} length overflow ({n})"))?;
    usize::try_from(positive).map_err(|_| anyhow!("{op} returned invalid length {n}"))
}

fn replace_abort_flag<F>(
    slot: &mut Option<Arc<AtomicBool>>,
    flag: Option<Arc<AtomicBool>>,
    register: F,
) where
    F: FnOnce(Option<*mut c_void>),
{
    match flag {
        Some(arc) => {
            let ptr = Arc::as_ptr(&arc) as *mut c_void;
            let previous = slot.replace(arc);
            register(Some(ptr));
            drop(previous);
        }
        None => {
            register(None);
            *slot = None;
        }
    }
}

fn build_embed_seq_id_ptrs(seq_storage: &mut [i32], group: &[&[i32]]) -> Vec<*mut i32> {
    debug_assert!(seq_storage.len() >= group.len());
    let total_tokens: usize = group.iter().map(|tokens| tokens.len()).sum();
    let seq_base = seq_storage.as_mut_ptr();
    let mut seq_id_ptrs = Vec::with_capacity(total_tokens);
    for (seq_idx, tokens) in group.iter().enumerate() {
        let ptr_seq = unsafe { seq_base.add(seq_idx) };
        for _ in 0..tokens.len() {
            seq_id_ptrs.push(ptr_seq);
        }
    }
    seq_id_ptrs
}

struct RawModelGuard<'a> {
    library: &'a LibLlamaLibrary,
    model: *mut c_void,
    ctx: *mut c_void,
}

impl<'a> RawModelGuard<'a> {
    fn new(library: &'a LibLlamaLibrary, model: *mut c_void) -> Self {
        Self {
            library,
            model,
            ctx: ptr::null_mut(),
        }
    }

    fn set_ctx(&mut self, ctx: *mut c_void) {
        self.ctx = ctx;
    }

    fn disarm(mut self) -> (*mut c_void, *mut c_void) {
        let pair = (self.model, self.ctx);
        self.model = ptr::null_mut();
        self.ctx = ptr::null_mut();
        pair
    }
}

impl Drop for RawModelGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null()
                && let Ok(free_ctx) = self.library.library.get::<FnContextFree>(b"llama_free\0")
            {
                free_ctx(self.ctx);
            }
            if !self.model.is_null()
                && let Ok(free_model) = self
                    .library
                    .library
                    .get::<FnModelFree>(b"llama_model_free\0")
            {
                free_model(self.model);
            }
        }
    }
}

unsafe extern "C" fn abort_callback_trampoline(user_data: *mut c_void) -> bool {
    if user_data.is_null() {
        return false;
    }
    let flag = unsafe { &*(user_data as *const AtomicBool) };
    flag.load(Ordering::Acquire)
}

struct RawDraftGuard<'a> {
    library: &'a LibLlamaLibrary,
    fns: DFlash2Fns,
    model_dft: *mut c_void,
    ctx_dft: *mut c_void,
    batch_inject: *mut c_void,
    batch_draft: *mut c_void,
}

impl<'a> RawDraftGuard<'a> {
    fn new(library: &'a LibLlamaLibrary, fns: DFlash2Fns, model_dft: *mut c_void) -> Self {
        Self {
            library,
            fns,
            model_dft,
            ctx_dft: ptr::null_mut(),
            batch_inject: ptr::null_mut(),
            batch_draft: ptr::null_mut(),
        }
    }

    fn set_ctx(&mut self, ctx_dft: *mut c_void) {
        self.ctx_dft = ctx_dft;
    }

    fn set_batch_inject(&mut self, batch: *mut c_void) {
        self.batch_inject = batch;
    }

    fn set_batch_draft(&mut self, batch: *mut c_void) {
        self.batch_draft = batch;
    }

    fn disarm(mut self) -> (*mut c_void, *mut c_void, *mut c_void, *mut c_void) {
        let tuple = (
            self.model_dft,
            self.ctx_dft,
            self.batch_inject,
            self.batch_draft,
        );
        self.model_dft = ptr::null_mut();
        self.ctx_dft = ptr::null_mut();
        self.batch_inject = ptr::null_mut();
        self.batch_draft = ptr::null_mut();
        tuple
    }
}

impl Drop for RawDraftGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            if !self.batch_draft.is_null() {
                (self.fns.batch_ext_free)(self.batch_draft);
            }
            if !self.batch_inject.is_null() {
                (self.fns.batch_ext_free)(self.batch_inject);
            }
            if !self.ctx_dft.is_null()
                && let Ok(free_ctx) = self.library.library.get::<FnContextFree>(b"llama_free\0")
            {
                free_ctx(self.ctx_dft);
            }
            if !self.model_dft.is_null()
                && let Ok(free_model) = self
                    .library
                    .library
                    .get::<FnModelFree>(b"llama_model_free\0")
            {
                free_model(self.model_dft);
            }
        }
    }
}

struct DFlash2State {
    fns: DFlash2Fns,
    model_dft: *mut c_void,
    ctx_dft: *mut c_void,
    batch_inject: *mut c_void,
    batch_draft: *mut c_void,
    target_layer_ids: Vec<i32>,
    n_embd_tgt: usize,
    n_embd_dec: usize,
    n_embd_enc: usize,
    block_size: usize,
    selector_top_k: usize,
    mask_token_id: i32,
    use_dev_features: bool,
    swa_bound: i32,
    n_ubatch_dft: usize,
    n_ctx_seq_dft: u32,
    features_buf: Vec<f32>,
}

fn walk_dflash2_lattice(
    lattice: &[f32],
    n_block_tokens: usize,
    n_embd_dec: usize,
    selector_top_k: usize,
) -> Vec<i32> {
    if n_block_tokens <= 1
        || selector_top_k == 0
        || n_embd_dec < selector_top_k.saturating_add(selector_top_k.saturating_mul(selector_top_k))
    {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n_block_tokens - 1);
    let mut predecessor: usize = 0;
    for i in 1..n_block_tokens {
        let Some(row_start) = i.checked_mul(n_embd_dec) else {
            break;
        };
        let Some(row_end) = row_start.checked_add(n_embd_dec) else {
            break;
        };
        let Some(row) = lattice.get(row_start..row_end) else {
            break;
        };
        let scores_start = selector_top_k + predecessor * selector_top_k;
        let scores = &row[scores_start..scores_start + selector_top_k];
        let mut best_k = 0usize;
        let mut best_score = scores[0];
        for (k, &score) in scores.iter().enumerate().skip(1) {
            if score > best_score {
                best_score = score;
                best_k = k;
            }
        }
        predecessor = best_k;
        out.push(row[predecessor] as i32);
    }
    out
}

fn pack_dual_slot_state(target: &[u8], draft: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(DFLASH2_STATE_MAGIC.len() + 8 + target.len() + draft.len());
    out.extend_from_slice(DFLASH2_STATE_MAGIC);
    out.extend_from_slice(&(target.len() as u64).to_le_bytes());
    out.extend_from_slice(target);
    out.extend_from_slice(draft);
    out
}

fn unpack_dual_slot_state(packed: &[u8]) -> Result<(&[u8], &[u8])> {
    let header_len = DFLASH2_STATE_MAGIC.len() + 8;
    if packed.len() < header_len || &packed[..DFLASH2_STATE_MAGIC.len()] != DFLASH2_STATE_MAGIC {
        return Err(anyhow!("invalid packed DFlash-2 slot state header"));
    }
    let len_bytes: [u8; 8] = packed[DFLASH2_STATE_MAGIC.len()..header_len]
        .try_into()
        .map_err(|_| anyhow!("truncated packed DFlash-2 slot state length"))?;
    let target_len = usize::try_from(u64::from_le_bytes(len_bytes))
        .map_err(|_| anyhow!("packed DFlash-2 target state length overflow"))?;
    let split = header_len
        .checked_add(target_len)
        .filter(|&end| end <= packed.len())
        .ok_or_else(|| anyhow!("truncated packed DFlash-2 slot state payload"))?;
    Ok((&packed[header_len..split], &packed[split..]))
}

struct LiveLlamaModel {
    model: *mut c_void,
    ctx: *mut c_void,
    vocab: *const c_void,
    vocab_size: usize,
    n_embd: usize,
    n_batch: u32,
    n_seq_max: u32,
    embeddings_mode: bool,
    supports_partial_kv_rollback: bool,
    chat_template: Option<String>,
    thinking_dialect: ThinkingDialect,
    abort_flag: Option<Arc<AtomicBool>>,
    vocab_pieces_cache: Option<Arc<Vec<String>>>,
    vocab_bytes_cache: Option<Arc<Vec<Vec<u8>>>>,
    dflash2: Option<DFlash2State>,
    rng_state: u64,
    slot_rng_states: HashMap<SlotId, u64>,
}

struct SampledToken {
    token: i32,
    confidence: f32,
    logprob: f32,
    top_logprobs: Vec<(i32, f32)>,
}

unsafe impl Send for LiveLlamaModel {}

pub struct LibLlamaExecutor {
    library: Arc<LibLlamaLibrary>,
    backend_initialized: bool,
    models: HashMap<ModelHandle, LiveLlamaModel>,
}

impl LibLlamaExecutor {
    pub fn new(library: Arc<LibLlamaLibrary>) -> Self {
        Self {
            library,
            backend_initialized: false,
            models: HashMap::new(),
        }
    }

    pub fn capabilities(&self) -> &LibLlamaCapabilities {
        self.library.capabilities()
    }

    fn free_live_model(&self, mut live: LiveLlamaModel) {
        unsafe {
            if let Some(dflash) = live.dflash2.take() {
                (self.library.fn_set_abort_callback)(dflash.ctx_dft, None, ptr::null_mut());
                (dflash.fns.batch_ext_free)(dflash.batch_draft);
                (dflash.fns.batch_ext_free)(dflash.batch_inject);
                if let Ok(free_ctx) = self.library.library.get::<FnContextFree>(b"llama_free\0") {
                    free_ctx(dflash.ctx_dft);
                }
                if let Ok(free_model) = self
                    .library
                    .library
                    .get::<FnModelFree>(b"llama_model_free\0")
                {
                    free_model(dflash.model_dft);
                }
            }
            (self.library.fn_set_abort_callback)(live.ctx, None, ptr::null_mut());
            if let Ok(free_ctx) = self.library.library.get::<FnContextFree>(b"llama_free\0") {
                free_ctx(live.ctx);
            }
            if let Ok(free_model) = self
                .library
                .library
                .get::<FnModelFree>(b"llama_model_free\0")
            {
                free_model(live.model);
            }
        }
        live.abort_flag = None;
    }

    fn init_dflash2_state(
        &self,
        draft_path: &Path,
        model_tgt: *mut c_void,
        ctx_tgt: *mut c_void,
        target_cparams: &LlamaContextParams,
        budget: &MemoryBudget,
    ) -> Result<DFlash2State> {
        if !draft_path.is_file() {
            return Err(anyhow!(
                "draft model file does not exist: {}",
                draft_path.display()
            ));
        }
        let fns = self.library.dflash2.ok_or_else(|| {
            anyhow!(
                "DFlash-2 symbols are not available in {}",
                self.library.path.display()
            )
        })?;
        let c_path = CString::new(draft_path.to_string_lossy().as_bytes())?;
        let mut dft_mparams = unsafe {
            let f = *self
                .library
                .library
                .get::<FnModelDefaultParams>(b"llama_model_default_params\0")?;
            f()
        };
        dft_mparams.n_gpu_layers =
            if budget.gpu_bytes > 0 && self.library.capabilities().supports_gpu_offload {
                999
            } else {
                0
            };
        let model_dft = unsafe {
            let load = *self
                .library
                .library
                .get::<FnModelLoadFromFile>(b"llama_model_load_from_file\0")?;
            load(c_path.as_ptr(), dft_mparams)
        };
        if model_dft.is_null() {
            return Err(anyhow!(
                "llama_model_load_from_file returned null for draft model {}",
                draft_path.display()
            ));
        }
        let mut draft_guard = RawDraftGuard::new(&self.library, fns, model_dft);

        let variant = unsafe { (fns.model_dflash_variant)(model_dft) };
        if variant != LLAMA_DFLASH_VARIANT_DFLASH2 {
            return Err(anyhow!(
                "draft model {} is not a DFlash-2 model (variant={variant})",
                draft_path.display()
            ));
        }
        let selector_top_k_raw = unsafe { (fns.model_dflash_selector_top_k)(model_dft) };
        if selector_top_k_raw <= 0 {
            return Err(anyhow!(
                "DFlash-2 draft model {} has invalid selector_top_k={selector_top_k_raw}",
                draft_path.display()
            ));
        }
        let selector_top_k = selector_top_k_raw as usize;

        let target_layer_ids_n = unsafe { (fns.model_target_layer_ids_n)(model_dft) } as usize;
        let target_layer_ids_ptr = unsafe { (fns.model_target_layer_ids)(model_dft) };
        if target_layer_ids_n == 0 || target_layer_ids_ptr.is_null() {
            return Err(anyhow!(
                "DFlash-2 draft model {} has no target_layer_ids",
                draft_path.display()
            ));
        }
        let target_layer_ids =
            unsafe { std::slice::from_raw_parts(target_layer_ids_ptr, target_layer_ids_n) }
                .to_vec();
        if target_layer_ids.iter().any(|&lid| lid < 0) {
            return Err(anyhow!(
                "DFlash-2 draft model {} contains negative target layer id",
                draft_path.display()
            ));
        }

        let n_embd_tgt_raw = unsafe { (fns.model_n_embd)(model_tgt) };
        let n_embd_dec_raw = unsafe { (fns.model_n_embd)(model_dft) };
        if n_embd_tgt_raw <= 0 || n_embd_dec_raw <= 0 {
            return Err(anyhow!(
                "DFlash-2 invalid embedding dimensions tgt={n_embd_tgt_raw} dec={n_embd_dec_raw}"
            ));
        }
        let n_embd_tgt = n_embd_tgt_raw as usize;
        let n_embd_dec = n_embd_dec_raw as usize;
        let n_embd_enc = target_layer_ids
            .len()
            .checked_mul(n_embd_tgt)
            .ok_or_else(|| anyhow!("DFlash-2 feature width overflow"))?;
        let min_lattice_width = selector_top_k.saturating_add(selector_top_k * selector_top_k);
        if n_embd_dec < min_lattice_width {
            return Err(anyhow!(
                "DFlash-2 n_embd_dec={n_embd_dec} smaller than lattice width {min_lattice_width}"
            ));
        }

        let read_meta = |key: &CStr| -> Option<String> {
            let mut buf = [0u8; 64];
            let rc = unsafe {
                (fns.model_meta_val_str)(
                    model_dft,
                    key.as_ptr(),
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len(),
                )
            };
            if rc >= 0 {
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                Some(String::from_utf8_lossy(&buf[..end]).into_owned())
            } else {
                None
            }
        };
        let block_size = read_meta(c"dflash.block_size")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&v| v >= 2)
            .unwrap_or(DFLASH2_DEFAULT_BLOCK_SIZE);
        let causal_attn = read_meta(c"dflash.attention.causal")
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("true"));

        let vocab_dft = unsafe {
            let get_vocab = *self
                .library
                .library
                .get::<FnModelGetVocab>(b"llama_model_get_vocab\0")?;
            get_vocab(model_dft)
        };
        if vocab_dft.is_null() {
            return Err(anyhow!(
                "llama_model_get_vocab returned null for draft model"
            ));
        }
        let mask_token_id = unsafe { (fns.vocab_mask)(vocab_dft) };

        let n_swa_dft = unsafe { (fns.model_n_swa)(model_dft) };
        let has_hyper_conn = unsafe {
            (fns.model_meta_val_str)(
                model_dft,
                c"dflash.hyper_connection.count".as_ptr(),
                ptr::null_mut(),
                0,
            ) >= 0
        };
        let swa_bound = if n_swa_dft > 1 && has_hyper_conn {
            let n_layer = unsafe { (fns.model_n_layer)(model_dft) };
            let n_layer_swa = unsafe { (fns.model_n_layer_swa)(model_dft) };
            if n_layer == n_layer_swa {
                let n_rs_seq = unsafe { (fns.n_rs_seq)(ctx_tgt) } as i32;
                n_swa_dft - 1 + n_rs_seq
            } else {
                0
            }
        } else {
            0
        };

        let mut dft_cparams = unsafe {
            let f = *self
                .library
                .library
                .get::<FnContextDefaultParams>(b"llama_context_default_params\0")?;
            f()
        };
        dft_cparams.n_ctx = target_cparams.n_ctx;
        dft_cparams.n_batch = target_cparams.n_batch;
        dft_cparams.n_ubatch = target_cparams.n_ubatch;
        dft_cparams.n_seq_max = target_cparams.n_seq_max;
        dft_cparams.kv_unified = target_cparams.kv_unified;
        dft_cparams.flash_attn_type = target_cparams.flash_attn_type;
        dft_cparams.type_k = target_cparams.type_k;
        dft_cparams.type_v = target_cparams.type_v;
        dft_cparams.n_threads = target_cparams.n_threads;
        dft_cparams.n_threads_batch = target_cparams.n_threads_batch;
        dft_cparams.embeddings = false;
        dft_cparams.swa_full = false;
        dft_cparams.ctx_other = ctx_tgt;

        let ctx_dft = unsafe {
            let init = *self
                .library
                .library
                .get::<FnInitFromModel>(b"llama_init_from_model\0")?;
            init(model_dft, dft_cparams)
        };
        if ctx_dft.is_null() {
            return Err(anyhow!(
                "llama_init_from_model returned null for DFlash-2 draft model {}",
                draft_path.display()
            ));
        }
        draft_guard.set_ctx(ctx_dft);

        unsafe {
            for &lid in &target_layer_ids {
                (fns.set_embeddings_layer_inp)(ctx_tgt, lid as u32, true);
            }
        }
        let ascending = target_layer_ids.windows(2).all(|w| w[0] < w[1]);
        let env_allows_dev = std::env::var("LLAMA_DFLASH_DEV")
            .ok()
            .as_deref()
            .is_none_or(|v| v.trim() != "0");
        let mut use_dev_features = ascending && env_allows_dev;
        if use_dev_features {
            unsafe {
                (fns.set_embeddings_layer_inp_dev)(ctx_tgt, true);
                use_dev_features = (fns.supports_embd_row)(ctx_dft);
                if !use_dev_features {
                    (fns.set_embeddings_layer_inp_dev)(ctx_tgt, false);
                }
            }
        }
        unsafe {
            (fns.set_embeddings_nextn)(ctx_dft, true, false);
            (fns.set_causal_attn)(ctx_dft, causal_attn);
        }

        let batch_inject = unsafe { (fns.batch_ext_init)(ctx_dft) };
        if batch_inject.is_null() {
            return Err(anyhow!(
                "llama_batch_ext_init failed for DFlash-2 inject batch"
            ));
        }
        draft_guard.set_batch_inject(batch_inject);

        let batch_draft = unsafe { (fns.batch_ext_init)(ctx_dft) };
        if batch_draft.is_null() {
            return Err(anyhow!(
                "llama_batch_ext_init failed for DFlash-2 draft batch"
            ));
        }
        draft_guard.set_batch_draft(batch_draft);

        let n_ubatch_dft = unsafe { (fns.n_ubatch)(ctx_dft) }.max(1) as usize;
        let n_ctx_seq_dft = unsafe { (fns.n_ctx_seq)(ctx_dft) };
        let (model_dft, ctx_dft, batch_inject, batch_draft) = draft_guard.disarm();

        Ok(DFlash2State {
            fns,
            model_dft,
            ctx_dft,
            batch_inject,
            batch_draft,
            target_layer_ids,
            n_embd_tgt,
            n_embd_dec,
            n_embd_enc,
            block_size,
            selector_top_k,
            mask_token_id,
            use_dev_features,
            swa_bound,
            n_ubatch_dft,
            n_ctx_seq_dft,
            features_buf: Vec::new(),
        })
    }

    fn inject_dflash2_rows(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        row_start: usize,
        n_rows: usize,
        pos_start: u32,
    ) -> Result<()> {
        if n_rows == 0 {
            return Ok(());
        }
        let live = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let ctx_tgt = live.ctx;
        let Some(dflash) = live.dflash2.as_mut() else {
            return Ok(());
        };
        let fns = dflash.fns;
        let seq_id = i32::from(slot.0);
        let mut start_offset = 0usize;
        if dflash.swa_bound > 0 {
            let pos_max = i64::from(pos_start) + (n_rows as i64 - 1);
            start_offset = n_rows;
            while start_offset > 0
                && pos_max - (i64::from(pos_start) + (start_offset as i64 - 1))
                    < i64::from(dflash.swa_bound)
            {
                start_offset -= 1;
            }
            if start_offset > 0 {
                let p_first = pos_start.saturating_add(start_offset as u32) as i32;
                let mem_dft = unsafe { (self.library.fn_get_memory)(dflash.ctx_dft) };
                if !mem_dft.is_null() {
                    let p_last = unsafe { (fns.memory_seq_pos_max)(mem_dft, seq_id) };
                    if p_last >= 0 && p_first != p_last + 1 {
                        unsafe {
                            let _ = (self.library.fn_memory_seq_rm)(mem_dft, seq_id, -1, -1);
                        }
                    }
                }
            }
        }
        let n_ubatch = dflash.n_ubatch_dft.max(1);
        let mut offset = start_offset;
        while offset < n_rows {
            let n_chunk = (n_rows - offset).min(n_ubatch);
            if dflash.use_dev_features {
                unsafe { (fns.batch_ext_clear)(dflash.batch_inject) };
                for i in 0..n_chunk {
                    let row = i32::try_from(row_start + offset + i)
                        .context("DFlash-2 row index exceeds i32")?;
                    let p = pos_start.saturating_add((offset + i) as u32) as i32;
                    let idx =
                        unsafe { (fns.batch_ext_add_embd_row)(dflash.batch_inject, seq_id, row) };
                    if idx < 0 {
                        return Err(anyhow!(
                            "llama_batch_ext_add_embd_row returned {idx} for row {row}"
                        ));
                    }
                    let pos_arr = [p, p, p, 0];
                    unsafe {
                        let _ = (fns.batch_ext_set_pos)(dflash.batch_inject, idx, pos_arr.as_ptr());
                        let _ = (fns.batch_ext_set_output_logits)(dflash.batch_inject, idx, false);
                    }
                }
                let rc = unsafe {
                    (fns.process)(
                        dflash.ctx_dft,
                        LLAMA_PROCESS_TYPE_DECODE,
                        dflash.batch_inject,
                    )
                };
                if rc != 0 {
                    return Err(anyhow!(
                        "DFlash-2 device feature injection failed with rc={rc}"
                    ));
                }
            } else {
                dflash.features_buf.resize(n_chunk * dflash.n_embd_enc, 0.0);
                for (k, &lid) in dflash.target_layer_ids.iter().enumerate() {
                    let layer_ptr = unsafe { (fns.get_embeddings_layer_inp)(ctx_tgt, lid as u32) };
                    if layer_ptr.is_null() {
                        return Err(anyhow!(
                            "DFlash-2 target layer {lid} input embeddings were null"
                        ));
                    }
                    for i in 0..n_chunk {
                        let dst_offset = i * dflash.n_embd_enc + k * dflash.n_embd_tgt;
                        let src_offset = (row_start + offset + i) * dflash.n_embd_tgt;
                        unsafe {
                            ptr::copy_nonoverlapping(
                                layer_ptr.add(src_offset),
                                dflash.features_buf.as_mut_ptr().add(dst_offset),
                                dflash.n_embd_tgt,
                            );
                        }
                    }
                }
                unsafe { (fns.batch_ext_clear)(dflash.batch_inject) };
                for i in 0..n_chunk {
                    let p = pos_start.saturating_add((offset + i) as u32) as i32;
                    let embd = LlamaEmbd {
                        data: unsafe { dflash.features_buf.as_ptr().add(i * dflash.n_embd_enc) },
                        n_rows: 1,
                        n_embd: dflash.n_embd_enc,
                    };
                    let idx =
                        unsafe { (fns.batch_ext_add_embd)(dflash.batch_inject, seq_id, embd) };
                    if idx < 0 {
                        return Err(anyhow!("llama_batch_ext_add_embd returned {idx}"));
                    }
                    let pos_arr = [p, p, p, 0];
                    unsafe {
                        let _ = (fns.batch_ext_set_pos)(dflash.batch_inject, idx, pos_arr.as_ptr());
                        let _ = (fns.batch_ext_set_output_logits)(dflash.batch_inject, idx, false);
                    }
                }
                let rc = unsafe {
                    (fns.process)(
                        dflash.ctx_dft,
                        LLAMA_PROCESS_TYPE_DECODE,
                        dflash.batch_inject,
                    )
                };
                if rc != 0 {
                    return Err(anyhow!(
                        "DFlash-2 host feature injection failed with rc={rc}"
                    ));
                }
            }
            offset += n_chunk;
        }
        Ok(())
    }

    fn kv_ggml_types(quant: KvQuant) -> (c_int, c_int) {
        match quant {
            KvQuant::Fp16 => (GGML_TYPE_F16, GGML_TYPE_F16),
            KvQuant::Q8_0 => (GGML_TYPE_Q8_0, GGML_TYPE_Q8_0),
            KvQuant::K8V5 => (GGML_TYPE_Q8_0, GGML_TYPE_Q5_0),
        }
    }

    fn decode_tokens(
        &self,
        ctx: *mut c_void,
        slot: SlotId,
        tokens: &[i32],
        pos_start: u32,
        logits_last_only: bool,
        logits_all: bool,
    ) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        let n = tokens.len();
        let n_tokens = i32::try_from(n).context("decode batch exceeds i32 token count")?;
        let mut token_buf = tokens.to_vec();
        let mut pos_buf: Vec<i32> = (0..n)
            .map(|i| pos_start.saturating_add(i as u32) as i32)
            .collect();
        let mut n_seq_id_buf = vec![1i32; n];
        let mut seq_id_val = i32::from(slot.0);
        let mut seq_id_ptrs = vec![&raw mut seq_id_val; n];
        let mut logits_buf = vec![0i8; n];
        if logits_all {
            logits_buf.fill(1);
        } else if logits_last_only {
            logits_buf[n - 1] = 1;
        }
        let batch = LlamaBatch {
            n_tokens,
            token: token_buf.as_mut_ptr(),
            embd: ptr::null_mut(),
            pos: pos_buf.as_mut_ptr(),
            n_seq_id: n_seq_id_buf.as_mut_ptr(),
            seq_id: seq_id_ptrs.as_mut_ptr(),
            logits: logits_buf.as_mut_ptr(),
        };
        let status = unsafe { (self.library.fn_decode)(ctx, batch) };
        if status != 0 {
            return Err(anyhow!("llama_decode returned status {status}"));
        }
        Ok(())
    }

    fn visit_logits(
        logits: &[f32],
        grammar_mask: Option<&TokenBitmaskRef>,
        mut visit: impl FnMut(i32, f32),
    ) {
        if let Some(mask) = grammar_mask {
            for (index, &word) in mask.words.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let id = index * 32 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let Some(&value) = logits.get(id) else { return };
                    if value.is_finite() {
                        visit(id as i32, value);
                    }
                }
            }
        } else {
            for (id, &value) in logits.iter().enumerate() {
                if value.is_finite() {
                    visit(id as i32, value);
                }
            }
        }
    }

    fn collect_top_k(top: &mut Vec<(i32, f32)>, cap: usize, tok: i32, value: f32) {
        if cap == 0 {
            return;
        }
        if top.len() < cap {
            top.push((tok, value));
            if top.len() == cap {
                top.sort_by(|a, b| b.1.total_cmp(&a.1));
            }
            return;
        }
        if let Some(last) = top.last()
            && value <= last.1
        {
            return;
        }
        let pos = top.partition_point(|&(_, v)| v > value);
        if pos < cap {
            top.insert(pos, (tok, value));
            top.truncate(cap);
        }
    }

    fn rng_state_for_slot<'a>(
        live: &'a mut LiveLlamaModel,
        slot: SlotId,
        sampling: &SamplingParams,
        step_index: u32,
    ) -> &'a mut u64 {
        if let Some(seed) = sampling.seed {
            let entry = live
                .slot_rng_states
                .entry(slot)
                .or_insert_with(|| seed_to_rng_state(seed));
            if step_index == 0 {
                *entry = seed_to_rng_state(seed);
            }
            entry
        } else {
            &mut live.rng_state
        }
    }

    fn sample_logits(
        logits: &[f32],
        sampling: &SamplingParams,
        grammar_mask: Option<&TokenBitmaskRef>,
        recent_tokens: &[i32],
        n_probs: u16,
        compute_confidence: bool,
        rng_state: &mut u64,
    ) -> SampledToken {
        let top_cap = usize::from(n_probs);
        let greedy = sampling.temperature <= 0.0;
        let penalized_bits = build_repeat_penalty_bits(logits.len(), recent_tokens, sampling);
        let penalty = sampling.repeat_penalty;
        let adjust = |token: i32, value: f32| -> f32 {
            if !penalized_bits.is_empty() && token >= 0 {
                let idx = token as usize;
                if (penalized_bits[idx >> 6] & (1u64 << (idx & 63))) != 0 {
                    return apply_repeat_penalty(value, penalty);
                }
            }
            value
        };

        let mut best_token = 0;
        let mut sample_max_logit = f32::NEG_INFINITY;
        Self::visit_logits(logits, grammar_mask, |token, value| {
            let adjusted = adjust(token, value);
            if adjusted > sample_max_logit {
                best_token = token;
                sample_max_logit = adjusted;
            }
        });
        if !sample_max_logit.is_finite() {
            return SampledToken {
                token: 0,
                confidence: 0.0,
                logprob: f32::NEG_INFINITY,
                top_logprobs: Vec::new(),
            };
        }
        if greedy && !compute_confidence && top_cap == 0 {
            return SampledToken {
                token: best_token,
                confidence: 1.0,
                logprob: 0.0,
                top_logprobs: Vec::new(),
            };
        }

        let needs_unmasked_scores = top_cap > 0 || compute_confidence;
        let (score_max_logit, log_z, top_logprobs) = if needs_unmasked_scores {
            let mut score_max = f32::NEG_INFINITY;
            Self::visit_logits(logits, None, |_, value| {
                if value > score_max {
                    score_max = value;
                }
            });
            let score_cutoff = score_max - 20.0;
            let mut sum_exp = 0.0f64;
            let mut top_raw = Vec::with_capacity(top_cap);
            let mut top_floor = f32::NEG_INFINITY;
            Self::visit_logits(logits, None, |token, value| {
                if value >= score_cutoff {
                    sum_exp += f64::from(value - score_max).exp();
                }
                if top_cap > 0 && value > top_floor {
                    Self::collect_top_k(&mut top_raw, top_cap, token, value);
                    if top_raw.len() == top_cap {
                        top_floor = top_raw[top_cap - 1].1;
                    }
                }
            });
            let lz = sum_exp.max(1.0).ln();
            top_raw.sort_by(|a, b| b.1.total_cmp(&a.1));
            let top_lp = top_raw
                .into_iter()
                .map(|(tok, logit)| (tok, (f64::from(logit - score_max) - lz) as f32))
                .collect();
            (score_max, lz, top_lp)
        } else {
            (0.0, 0.0, Vec::new())
        };
        let unmasked_logprob = |tok: i32| -> f32 {
            let raw = logits
                .get(tok as usize)
                .copied()
                .unwrap_or(f32::NEG_INFINITY);
            (f64::from(raw - score_max_logit) - log_z) as f32
        };

        if greedy {
            let logprob = unmasked_logprob(best_token);
            return SampledToken {
                token: best_token,
                confidence: logprob.exp(),
                logprob,
                top_logprobs,
            };
        }

        let temperature = sampling.temperature.max(1e-5);
        let inv_temp = 1.0 / temperature;
        let sample_cutoff = sample_max_logit - 20.0 * temperature;
        let mut candidates = Vec::with_capacity(256);
        Self::visit_logits(logits, grammar_mask, |token, value| {
            let adjusted = adjust(token, value);
            if adjusted >= sample_cutoff {
                candidates.push((token, adjusted));
            }
        });
        candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
        if sampling.top_k > 0 && (sampling.top_k as usize) < candidates.len() {
            candidates.truncate(sampling.top_k as usize);
        }
        let top_scaled = candidates[0].1 * inv_temp;
        let mut probs: Vec<(i32, f32, f64)> = candidates
            .iter()
            .map(|&(tok, logit)| (tok, logit, f64::from(logit * inv_temp - top_scaled).exp()))
            .collect();
        let total: f64 = probs.iter().map(|(_, _, p)| *p).sum::<f64>().max(1e-12);
        for (_, _, p) in &mut probs {
            *p /= total;
        }
        if sampling.min_p > 0.0 {
            let threshold = probs[0].2 * f64::from(sampling.min_p);
            let keep = probs
                .iter()
                .take_while(|(_, _, p)| *p >= threshold)
                .count()
                .max(1);
            probs.truncate(keep);
        }
        if sampling.top_p > 0.0 && sampling.top_p < 1.0 {
            let mut cumulative = 0.0;
            let mut keep = 0usize;
            for (_, _, p) in &probs {
                cumulative += *p;
                keep += 1;
                if cumulative >= f64::from(sampling.top_p) {
                    break;
                }
            }
            probs.truncate(keep.max(1));
        }
        let norm: f64 = probs.iter().map(|(_, _, p)| *p).sum::<f64>().max(1e-12);
        *rng_state = rng_state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let draw = ((*rng_state >> 11) as f64) / ((1u64 << 53) as f64);
        let mut acc = 0.0;
        let &(token, _logit, p) = probs
            .iter()
            .find(|(_, _, p)| {
                acc += p / norm;
                draw <= acc
            })
            .unwrap_or(&probs[0]);
        if needs_unmasked_scores {
            let logprob = unmasked_logprob(token);
            SampledToken {
                token,
                confidence: logprob.exp(),
                logprob,
                top_logprobs,
            }
        } else {
            let prob = (p / norm) as f32;
            SampledToken {
                token,
                confidence: prob,
                logprob: prob.max(1e-12).ln(),
                top_logprobs,
            }
        }
    }

    fn step_decode_with_row_masks(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        row_masks: Option<&[TokenBitmaskRef]>,
    ) -> Result<VerifyOutcome> {
        let (ctx, vocab_size, can_speculate) = {
            let live = self
                .models
                .get(&handle)
                .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
            (live.ctx, live.vocab_size, live.supports_partial_kv_rollback)
        };
        let (pending_token, proposals): (i32, &[i32]) = match &step.rows {
            DecodeRows::Exact {
                pending_token,
                acceptable_proposals,
            } => (*pending_token, acceptable_proposals.as_slice()),
            DecodeRows::FrontPrefetch { pending_token, .. } => (*pending_token, &[]),
        };
        let capped_len = match row_masks {
            None => proposals.len().min(16),
            Some(masks) => proposals.len().min(16).min(masks.len().saturating_sub(1)),
        };
        let use_spec =
            can_speculate && step.n_probs == 0 && step.prompt_prefix.is_empty() && capped_len > 0;
        if !use_spec {
            let mut tail;
            let tokens = if step.prompt_prefix.is_empty() {
                std::slice::from_ref(&pending_token)
            } else {
                tail = step.prompt_prefix.clone();
                tail.push(pending_token);
                &tail[..]
            };
            self.decode_tokens(ctx, step.slot, tokens, step.position, true, false)?;
            let logits_ptr = unsafe { (self.library.fn_get_logits_ith)(ctx, -1) };
            if logits_ptr.is_null() {
                return Err(anyhow!("llama_get_logits_ith returned null"));
            }
            let logits = unsafe { std::slice::from_raw_parts(logits_ptr, vocab_size) };
            let mask0 = row_masks.and_then(|m| m.first());
            let sampled = {
                let live = self
                    .models
                    .get_mut(&handle)
                    .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
                let rng =
                    Self::rng_state_for_slot(live, step.slot, &step.sampling, step.step_index);
                Self::sample_logits(
                    logits,
                    &step.sampling,
                    mask0,
                    &step.recent_tokens,
                    step.n_probs,
                    step.compute_confidence,
                    rng,
                )
            };
            self.inject_dflash2_rows(handle, step.slot, 0, tokens.len(), step.position)?;
            return Ok(VerifyOutcome {
                slot: step.slot,
                committed_tokens: vec![pending_token],
                emitted_token: sampled.token,
                first_word_confidence: Some(sampled.confidence),
                emitted_logprob: Some(sampled.logprob),
                top_logprobs: sampled.top_logprobs,
                verdict: AheadVerdict {
                    proposed_tokens: Vec::new(),
                    accepted_prefix: 0,
                    front_lookahead_hits: 0,
                },
            });
        }

        let capped = &proposals[..capped_len];
        let mut batch_tokens = Vec::with_capacity(1 + capped.len());
        batch_tokens.push(pending_token);
        batch_tokens.extend_from_slice(capped);
        self.decode_tokens(ctx, step.slot, &batch_tokens, step.position, false, true)?;

        let get_logits = self.library.fn_get_logits_ith;
        let track_repeat_history =
            step.sampling.repeat_penalty != 1.0 && step.sampling.repeat_last_n != 0;
        let mut row_history = if track_repeat_history {
            let mut h = step.recent_tokens.clone();
            h.reserve(capped.len());
            h
        } else {
            Vec::new()
        };
        let mut accepted = 0usize;
        let mut first_confidence = None;
        let mut emitted = 0i32;
        for row in 0..batch_tokens.len() {
            let logits_ptr = unsafe { get_logits(ctx, row as i32) };
            if logits_ptr.is_null() {
                return Err(anyhow!("llama_get_logits_ith({row}) returned null"));
            }
            let logits = unsafe { std::slice::from_raw_parts(logits_ptr, vocab_size) };
            let row_mask = row_masks.and_then(|m| m.get(row));
            let recent: &[i32] = if track_repeat_history {
                &row_history
            } else {
                &step.recent_tokens
            };
            let sampled = {
                let live = self
                    .models
                    .get_mut(&handle)
                    .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
                let rng = Self::rng_state_for_slot(
                    live,
                    step.slot,
                    &step.sampling,
                    step.step_index.saturating_add(row as u32),
                );
                Self::sample_logits(
                    logits,
                    &step.sampling,
                    row_mask,
                    recent,
                    0,
                    step.compute_confidence && row == 0,
                    rng,
                )
            };
            if row == 0 {
                first_confidence = Some(sampled.confidence);
            }
            if row < capped.len()
                && sampled.token == capped[row]
                && !self.is_eog(handle, sampled.token)
            {
                accepted += 1;
                if track_repeat_history {
                    row_history.push(capped[row]);
                }
            } else {
                emitted = sampled.token;
                break;
            }
        }
        let kept = 1 + accepted;
        self.inject_dflash2_rows(handle, step.slot, 0, kept, step.position)?;
        if kept < batch_tokens.len() {
            let rollback_pos = step.position.saturating_add(kept as u32);
            let rolled_back = unsafe {
                let mem = (self.library.fn_get_memory)(ctx);
                !mem.is_null()
                    && (self.library.fn_memory_seq_rm)(
                        mem,
                        i32::from(step.slot.0),
                        rollback_pos as i32,
                        -1,
                    )
            };
            if !rolled_back && let Some(live) = self.models.get_mut(&handle) {
                live.supports_partial_kv_rollback = false;
            }
        }
        Ok(VerifyOutcome {
            slot: step.slot,
            committed_tokens: batch_tokens[..kept].to_vec(),
            emitted_token: emitted,
            first_word_confidence: first_confidence,
            emitted_logprob: None,
            top_logprobs: Vec::new(),
            verdict: AheadVerdict {
                proposed_tokens: capped.to_vec(),
                accepted_prefix: accepted as u32,
                front_lookahead_hits: 0,
            },
        })
    }
}

impl GgmlExecutor for LibLlamaExecutor {
    fn open_model(
        &mut self,
        handle: ModelHandle,
        spec: &ModelLoadSpec,
        budget: &MemoryBudget,
    ) -> Result<()> {
        if !spec.model_path.is_file() {
            return Err(anyhow!(
                "model file does not exist: {}",
                spec.model_path.display()
            ));
        }
        if !self.backend_initialized {
            self.library.init_backend()?;
            self.backend_initialized = true;
        }
        let c_path = CString::new(spec.model_path.to_string_lossy().as_bytes())?;
        let mut mparams = unsafe {
            let f = *self
                .library
                .library
                .get::<FnModelDefaultParams>(b"llama_model_default_params\0")?;
            f()
        };
        let (n_gpu_layers, cpu_moe_overrides) = resolve_model_offload(
            spec,
            budget,
            self.library.capabilities().supports_gpu_offload,
            || self.library.cpu_buffer_type(),
        );
        mparams.n_gpu_layers = n_gpu_layers;
        if let Some(overrides) = cpu_moe_overrides.as_ref() {
            mparams.tensor_buft_overrides = overrides.as_ptr();
        }
        let model = unsafe {
            let load = *self
                .library
                .library
                .get::<FnModelLoadFromFile>(b"llama_model_load_from_file\0")?;
            load(c_path.as_ptr(), mparams)
        };
        if model.is_null() {
            return Err(anyhow!(
                "llama_model_load_from_file returned null for {}",
                spec.model_path.display()
            ));
        }
        let mut raw_guard = RawModelGuard::new(&self.library, model);
        let mut cparams = unsafe {
            let f = *self
                .library
                .library
                .get::<FnContextDefaultParams>(b"llama_context_default_params\0")?;
            f()
        };
        let is_embedder = matches!(spec.role, Role::Embedder | Role::MediaEmbedder);
        configure_context_params(
            &mut cparams,
            spec,
            cpu_moe_overrides.is_some(),
            self.library.has_vulkan_backend(),
            mparams.n_gpu_layers > 0,
        );

        let ctx = unsafe {
            let init = *self
                .library
                .library
                .get::<FnInitFromModel>(b"llama_init_from_model\0")?;
            init(model, cparams)
        };
        if ctx.is_null() {
            return Err(anyhow!(
                "llama_init_from_model returned null for {}",
                spec.model_id
            ));
        }
        raw_guard.set_ctx(ctx);

        let (vocab, vocab_size, n_embd) = unsafe {
            let get_vocab = *self
                .library
                .library
                .get::<FnModelGetVocab>(b"llama_model_get_vocab\0")?;
            let vocab = get_vocab(model);
            if vocab.is_null() {
                return Err(anyhow!(
                    "llama_model_get_vocab returned null for {}",
                    spec.model_id
                ));
            }
            let n_tokens = *self
                .library
                .library
                .get::<FnVocabNTokens>(b"llama_vocab_n_tokens\0")?;
            let vocab_count = n_tokens(vocab);
            if vocab_count <= 0 {
                return Err(anyhow!(
                    "llama_vocab_n_tokens returned invalid count {vocab_count} for {}",
                    spec.model_id
                ));
            }
            let vocab_size = vocab_count as usize;
            let n_embd = self
                .library
                .library
                .get::<FnModelNEmbdOut>(b"llama_model_n_embd_out\0")
                .or_else(|_| {
                    self.library
                        .library
                        .get::<FnModelNEmbdOut>(b"llama_model_n_embd\0")
                })
                .map_or(0, |f| f(model).max(0) as usize);
            (vocab, vocab_size, n_embd)
        };

        let supports_partial_kv_rollback = unsafe {
            let is_rec = self
                .library
                .library
                .get::<FnModelIsRecurrent>(b"llama_model_is_recurrent\0")
                .is_ok_and(|f| f(model));
            let is_hyb = self
                .library
                .library
                .get::<FnModelIsHybrid>(b"llama_model_is_hybrid\0")
                .is_ok_and(|f| f(model));
            !is_rec && !is_hyb
        };

        let chat_template = unsafe {
            self.library
                .library
                .get::<FnModelChatTemplate>(b"llama_model_chat_template\0")
                .ok()
                .and_then(|get_tmpl| {
                    let raw = get_tmpl(model, ptr::null());
                    if raw.is_null() {
                        None
                    } else {
                        Some(CStr::from_ptr(raw).to_string_lossy().into_owned())
                    }
                })
        };
        let thinking_dialect = chat_template
            .as_deref()
            .map_or(ThinkingDialect::None, ThinkingDialect::from_chat_template);

        let dflash2 = if !is_embedder && let Some(draft_path) = spec.draft_model_path.as_deref() {
            Some(self.init_dflash2_state(draft_path, model, ctx, &cparams, budget)?)
        } else {
            None
        };

        let (model, ctx) = raw_guard.disarm();
        if let Some(previous) = self.models.insert(
            handle,
            LiveLlamaModel {
                model,
                ctx,
                vocab,
                vocab_size,
                n_embd,
                n_batch: cparams.n_batch,
                n_seq_max: cparams.n_seq_max,
                embeddings_mode: cparams.embeddings,
                supports_partial_kv_rollback,
                chat_template,
                thinking_dialect,
                abort_flag: None,
                vocab_pieces_cache: None,
                vocab_bytes_cache: None,
                dflash2,
                rng_state: 0x9E37_79B9_7F4A_7C15,
                slot_rng_states: HashMap::new(),
            },
        ) {
            self.free_live_model(previous);
        }
        Ok(())
    }

    fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
        let Some(live) = self.models.remove(&handle) else {
            return Ok(());
        };
        self.free_live_model(live);
        Ok(())
    }

    fn tokenize(
        &mut self,
        handle: ModelHandle,
        text: &str,
        add_special: bool,
        parse_special: bool,
    ) -> Result<Vec<i32>> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let text_len = i32::try_from(text.len()).context("prompt exceeds i32 length")?;
        let mut cap = text.len().saturating_add(16).max(32);
        let tokenize = self.library.fn_tokenize;
        for _ in 0..2 {
            let cap_i32 = i32::try_from(cap).context("llama_tokenize buffer exceeds i32")?;
            let mut out = vec![0i32; cap];
            let n = unsafe {
                tokenize(
                    live.vocab,
                    text.as_ptr() as *const c_char,
                    text_len,
                    out.as_mut_ptr(),
                    cap_i32,
                    add_special,
                    parse_special,
                )
            };
            if n >= 0 {
                let len = (n as usize).min(out.len());
                out.truncate(len);
                return Ok(out);
            }
            cap = required_resize_capacity(n, "llama_tokenize")?;
        }
        Err(anyhow!("llama_tokenize failed after resize"))
    }

    fn token_to_bytes(
        &mut self,
        handle: ModelHandle,
        token: i32,
        special: bool,
    ) -> Result<Vec<u8>> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let to_piece = self.library.fn_token_to_piece;
        let mut cap = 64usize;
        for _ in 0..2 {
            let cap_i32 = i32::try_from(cap).context("llama_token_to_piece buffer exceeds i32")?;
            let mut buf = vec![0u8; cap];
            let n = unsafe {
                to_piece(
                    live.vocab,
                    token,
                    buf.as_mut_ptr() as *mut c_char,
                    cap_i32,
                    0,
                    special,
                )
            };
            if n >= 0 {
                let len = (n as usize).min(buf.len());
                buf.truncate(len);
                return Ok(buf);
            }
            cap = required_resize_capacity(n, "llama_token_to_piece")?;
        }
        Err(anyhow!("llama_token_to_piece failed for token {token}"))
    }

    fn token_to_piece(&mut self, handle: ModelHandle, token: i32, special: bool) -> Result<String> {
        let bytes = self.token_to_bytes(handle, token, special)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
        let Some(live) = self.models.get(&handle) else {
            return false;
        };
        unsafe { (self.library.fn_vocab_is_eog)(live.vocab, token) }
    }

    fn apply_chat_template(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
    ) -> Result<String> {
        self.apply_chat_template_with_effort(handle, messages, add_generation_prompt, None)
    }

    fn apply_chat_template_with_effort(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
        reasoning_effort: Option<&str>,
    ) -> Result<String> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        if messages.is_empty() {
            return Ok(String::new());
        }
        if live.chat_template.as_deref().is_some_and(|t| {
            t.contains("<|start|>assistant to=self<|message|>")
                || t.contains("reasoning_effort_map")
        }) {
            return Ok(format_muse_glimmer_fallback(
                messages,
                add_generation_prompt,
                reasoning_effort,
            ));
        }
        let mut c_roles = Vec::with_capacity(messages.len());
        let mut c_contents = Vec::with_capacity(messages.len());
        for msg in messages {
            c_roles.push(CString::new(msg.role.as_str()).unwrap_or_default());
            c_contents.push(CString::new(msg.content.as_str()).unwrap_or_default());
        }
        let c_msgs: Vec<LlamaChatMessage> = c_roles
            .iter()
            .zip(c_contents.iter())
            .map(|(r, c)| LlamaChatMessage {
                role: r.as_ptr(),
                content: c.as_ptr(),
            })
            .collect();
        let c_tmpl = live
            .chat_template
            .as_deref()
            .and_then(|t| CString::new(t).ok());
        let rendered = unsafe {
            let apply_fn = self
                .library
                .library
                .get::<FnChatApplyTemplate>(b"llama_chat_apply_template\0")
                .ok();
            if let Some(apply) = apply_fn {
                let tmpl_ptr = c_tmpl.as_ref().map_or(ptr::null(), |s| s.as_ptr());
                let mut buf = vec![
                    0u8;
                    messages
                        .iter()
                        .map(|m| m.content.len() + 32)
                        .sum::<usize>()
                        .max(256)
                        * 2
                ];
                let mut written = apply(
                    tmpl_ptr,
                    c_msgs.as_ptr(),
                    c_msgs.len(),
                    add_generation_prompt,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len() as i32,
                );
                if written > buf.len() as i32 {
                    buf.resize(written as usize + 1, 0);
                    written = apply(
                        tmpl_ptr,
                        c_msgs.as_ptr(),
                        c_msgs.len(),
                        add_generation_prompt,
                        buf.as_mut_ptr() as *mut c_char,
                        buf.len() as i32,
                    );
                }
                if written > 0 {
                    buf.truncate(written as usize);
                    Some(String::from_utf8_lossy(&buf).into_owned())
                } else {
                    None
                }
            } else {
                None
            }
        };
        Ok(
            rendered.unwrap_or_else(|| match live.chat_template.as_deref() {
                Some(t) if t.contains("<|turn>") => {
                    format_gemma4_fallback(messages, add_generation_prompt)
                }
                Some(t) if t.contains("<start_of_turn>") => {
                    format_gemma_turn_fallback(messages, add_generation_prompt)
                }
                _ => format_chatml_fallback(messages, add_generation_prompt),
            }),
        )
    }

    fn vocab_token_bytes(&mut self, handle: ModelHandle) -> Result<Arc<Vec<Vec<u8>>>> {
        if let Some(existing) = self
            .models
            .get(&handle)
            .and_then(|live| live.vocab_bytes_cache.as_ref())
        {
            return Ok(Arc::clone(existing));
        }
        let (vocab, vocab_size) = {
            let live = self
                .models
                .get(&handle)
                .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
            (live.vocab, live.vocab_size)
        };
        let to_piece = self.library.fn_token_to_piece;
        let mut pieces = Vec::with_capacity(vocab_size);
        let mut buf = [0u8; 64];
        for tok in 0..vocab_size {
            let n = unsafe {
                to_piece(
                    vocab,
                    tok as i32,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len() as i32,
                    0,
                    false,
                )
            };
            if n > 0 && (n as usize) <= buf.len() {
                pieces.push(buf[..n as usize].to_vec());
            } else if n < 0 {
                let wide_len = required_resize_capacity(n, "llama_token_to_piece")?;
                let wide_len_i32 =
                    i32::try_from(wide_len).context("llama_token_to_piece buffer exceeds i32")?;
                let mut wide = vec![0u8; wide_len];
                let m = unsafe {
                    to_piece(
                        vocab,
                        tok as i32,
                        wide.as_mut_ptr() as *mut c_char,
                        wide_len_i32,
                        0,
                        false,
                    )
                };
                if m > 0 && (m as usize) <= wide.len() {
                    wide.truncate(m as usize);
                    pieces.push(wide);
                } else {
                    pieces.push(Vec::new());
                }
            } else {
                pieces.push(Vec::new());
            }
        }
        let shared = Arc::new(pieces);
        if let Some(live) = self.models.get_mut(&handle) {
            live.vocab_bytes_cache = Some(Arc::clone(&shared));
        }
        Ok(shared)
    }

    fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
        if let Some(existing) = self
            .models
            .get(&handle)
            .and_then(|live| live.vocab_pieces_cache.as_ref())
        {
            return Ok(Arc::clone(existing));
        }
        let raw = self.vocab_token_bytes(handle)?;
        let shared = Arc::new(
            raw.iter()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                .collect(),
        );
        if let Some(live) = self.models.get_mut(&handle) {
            live.vocab_pieces_cache = Some(Arc::clone(&shared));
        }
        Ok(shared)
    }

    fn thinking_dialect_override(&self, handle: ModelHandle) -> Option<ThinkingDialect> {
        self.models.get(&handle).map(|live| live.thinking_dialect)
    }

    fn supports_partial_kv_rollback(&self, handle: ModelHandle) -> bool {
        self.models
            .get(&handle)
            .is_some_and(|live| live.supports_partial_kv_rollback)
    }

    fn active_spec_mode(&self, handle: ModelHandle) -> Option<SpecMode> {
        self.models
            .get(&handle)
            .and_then(|live| live.dflash2.as_ref().map(|_| SpecMode::DFlash2))
    }

    fn draft_block_limit(&self, handle: ModelHandle) -> Option<usize> {
        self.models.get(&handle).and_then(|live| {
            live.dflash2
                .as_ref()
                .map(|d| d.block_size.saturating_sub(1))
        })
    }

    fn propose_draft_tokens(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        pos0: u32,
        last_token: i32,
        limit: usize,
    ) -> Result<Vec<i32>> {
        let live = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let Some(dflash) = live.dflash2.as_mut() else {
            return Ok(Vec::new());
        };
        let n_draft = limit.min(dflash.block_size.saturating_sub(1));
        if n_draft == 0 {
            return Ok(Vec::new());
        }
        let n_block_tokens = n_draft + 1;
        if n_block_tokens > dflash.n_ubatch_dft
            || u64::from(pos0) + (n_block_tokens as u64) > u64::from(dflash.n_ctx_seq_dft)
        {
            return Ok(Vec::new());
        }
        let fns = dflash.fns;
        let seq_id = i32::from(slot.0);
        if pos0 > 0 {
            let mem_dft = unsafe { (self.library.fn_get_memory)(dflash.ctx_dft) };
            if mem_dft.is_null() || unsafe { (fns.memory_seq_pos_max)(mem_dft, seq_id) } < 0 {
                return Ok(Vec::new());
            }
        }
        unsafe { (fns.batch_ext_clear)(dflash.batch_draft) };
        for i in 0..n_block_tokens {
            let tok = if i == 0 {
                last_token
            } else {
                dflash.mask_token_id
            };
            let idx = unsafe { (fns.batch_ext_add_token)(dflash.batch_draft, seq_id, tok) };
            if idx < 0 {
                return Ok(Vec::new());
            }
            let p = pos0.saturating_add(i as u32) as i32;
            let pos_arr = [p, p, p, 0];
            unsafe {
                let _ = (fns.batch_ext_set_pos)(dflash.batch_draft, idx, pos_arr.as_ptr());
                let _ = (fns.batch_ext_set_output_logits)(dflash.batch_draft, idx, false);
            }
        }
        let rc = unsafe {
            (fns.process)(
                dflash.ctx_dft,
                LLAMA_PROCESS_TYPE_DECODE,
                dflash.batch_draft,
            )
        };
        let result = if rc == 0 {
            let lattice_ptr = unsafe { (fns.get_embeddings_nextn)(dflash.ctx_dft) };
            if lattice_ptr.is_null() {
                Vec::new()
            } else {
                let lattice_len = n_block_tokens.saturating_mul(dflash.n_embd_dec);
                let lattice = unsafe { std::slice::from_raw_parts(lattice_ptr, lattice_len) };
                walk_dflash2_lattice(
                    lattice,
                    n_block_tokens,
                    dflash.n_embd_dec,
                    dflash.selector_top_k,
                )
            }
        } else {
            Vec::new()
        };
        let mem_dft = unsafe { (self.library.fn_get_memory)(dflash.ctx_dft) };
        if !mem_dft.is_null() {
            let p0 = if pos0 == 0 { -1 } else { pos0 as i32 };
            unsafe {
                let _ = (self.library.fn_memory_seq_rm)(mem_dft, seq_id, p0, -1);
            }
        }
        Ok(result)
    }

    fn copy_slot_kv(&mut self, handle: ModelHandle, from: SlotId, to: SlotId) -> Result<bool> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        if from == to || u32::from(from.0.max(to.0)) >= live.n_seq_max {
            return Ok(false);
        }
        unsafe {
            let mem = (self.library.fn_get_memory)(live.ctx);
            if mem.is_null() || !(self.library.fn_memory_seq_rm)(mem, i32::from(to.0), -1, -1) {
                return Ok(false);
            }
            (self.library.fn_memory_seq_cp)(mem, i32::from(from.0), i32::from(to.0), -1, -1);
            if let Some(dflash) = &live.dflash2 {
                let mem_dft = (self.library.fn_get_memory)(dflash.ctx_dft);
                if mem_dft.is_null()
                    || !(self.library.fn_memory_seq_rm)(mem_dft, i32::from(to.0), -1, -1)
                {
                    let _ = (self.library.fn_memory_seq_rm)(mem, i32::from(to.0), -1, -1);
                    return Ok(false);
                }
                (self.library.fn_memory_seq_cp)(
                    mem_dft,
                    i32::from(from.0),
                    i32::from(to.0),
                    -1,
                    -1,
                );
            }
        }
        Ok(true)
    }

    fn clear_slot_kv(&mut self, handle: ModelHandle, slot: SlotId, from_pos: u32) -> Result<()> {
        let live = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        if from_pos == 0 {
            live.slot_rng_states.remove(&slot);
        }
        let p0 = if from_pos == 0 { -1 } else { from_pos as i32 };
        unsafe {
            let mem = (self.library.fn_get_memory)(live.ctx);
            if !mem.is_null() {
                let _ = (self.library.fn_memory_seq_rm)(mem, i32::from(slot.0), p0, -1);
            }
            if let Some(dflash) = &live.dflash2 {
                let mem_dft = (self.library.fn_get_memory)(dflash.ctx_dft);
                if !mem_dft.is_null() {
                    let _ = (self.library.fn_memory_seq_rm)(mem_dft, i32::from(slot.0), p0, -1);
                }
            }
        }
        Ok(())
    }

    fn truncate_slot_kv(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        from_pos: u32,
    ) -> Result<bool> {
        let live = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        if from_pos == 0 {
            live.slot_rng_states.remove(&slot);
            unsafe {
                let mem = (self.library.fn_get_memory)(live.ctx);
                if !mem.is_null() {
                    let _ = (self.library.fn_memory_seq_rm)(mem, i32::from(slot.0), -1, -1);
                }
                if let Some(dflash) = &live.dflash2 {
                    let mem_dft = (self.library.fn_get_memory)(dflash.ctx_dft);
                    if !mem_dft.is_null() {
                        let _ = (self.library.fn_memory_seq_rm)(mem_dft, i32::from(slot.0), -1, -1);
                    }
                }
            }
            return Ok(true);
        }
        if !live.supports_partial_kv_rollback {
            return Ok(false);
        }
        let seq_id = i32::from(slot.0);
        let ok = unsafe {
            let mem = (self.library.fn_get_memory)(live.ctx);
            let tgt_ok =
                !mem.is_null() && (self.library.fn_memory_seq_rm)(mem, seq_id, from_pos as i32, -1);
            let mem_dft = live
                .dflash2
                .as_ref()
                .map(|dflash| (self.library.fn_get_memory)(dflash.ctx_dft))
                .unwrap_or(ptr::null_mut());
            truncate_target_and_draft_kv(
                tgt_ok,
                live.dflash2.is_some(),
                || {
                    !mem_dft.is_null()
                        && (self.library.fn_memory_seq_rm)(mem_dft, seq_id, from_pos as i32, -1)
                },
                || {
                    if !mem_dft.is_null() {
                        let _ = (self.library.fn_memory_seq_rm)(mem_dft, seq_id, -1, -1);
                    }
                },
            )
        };
        Ok(ok)
    }

    fn set_abort_flag(&mut self, handle: ModelHandle, flag: Option<Arc<AtomicBool>>) -> Result<()> {
        let live = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let set_cb = self.library.fn_set_abort_callback;
        let ctx = live.ctx;
        let ctx_dft = live.dflash2.as_ref().map(|d| d.ctx_dft);
        replace_abort_flag(&mut live.abort_flag, flag, |ptr| match ptr {
            Some(user_data) => unsafe {
                set_cb(ctx, Some(abort_callback_trampoline), user_data);
                if let Some(dft) = ctx_dft {
                    set_cb(dft, Some(abort_callback_trampoline), user_data);
                }
            },
            None => unsafe {
                set_cb(ctx, None, ptr::null_mut());
                if let Some(dft) = ctx_dft {
                    set_cb(dft, None, ptr::null_mut());
                }
            },
        });
        Ok(())
    }

    fn evaluate_prefill_chunk(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        chunk: &[i32],
        pos_start: u32,
        request_last_logits: bool,
    ) -> Result<()> {
        let ctx = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?
            .ctx;
        self.decode_tokens(ctx, slot, chunk, pos_start, request_last_logits, false)?;
        self.inject_dflash2_rows(handle, slot, 0, chunk.len(), pos_start)
    }

    fn step_decode(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        grammar_mask: Option<&TokenBitmaskRef>,
    ) -> Result<VerifyOutcome> {
        self.step_decode_with_row_masks(handle, step, grammar_mask.map(std::slice::from_ref))
    }

    fn step_decode_masked(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        row_masks: &[TokenBitmaskRef],
    ) -> Result<VerifyOutcome> {
        self.step_decode_with_row_masks(handle, step, Some(row_masks))
    }

    fn step_decode_batch(
        &mut self,
        handle: ModelHandle,
        steps: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>> {
        if steps.is_empty() {
            return Ok(Vec::new());
        }
        let (ctx, vocab_size, can_speculate) = {
            let live = self
                .models
                .get(&handle)
                .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
            (live.ctx, live.vocab_size, live.supports_partial_kv_rollback)
        };
        let needs_per_step = steps.len() == 1
            || steps.iter().enumerate().any(|(idx, step)| {
                let mask = grammar_masks.get(idx).and_then(Option::as_ref);
                let has_proposals = matches!(
                    &step.rows,
                    DecodeRows::Exact {
                        acceptable_proposals,
                        ..
                    } if !acceptable_proposals.is_empty()
                );
                !step.prompt_prefix.is_empty() || (can_speculate && mask.is_none() && has_proposals)
            });
        if needs_per_step {
            let mut outcomes = Vec::with_capacity(steps.len());
            for (idx, step) in steps.iter().enumerate() {
                let mask = grammar_masks.get(idx).and_then(Option::as_ref);
                outcomes.push(self.step_decode(handle, step, mask)?);
            }
            return Ok(outcomes);
        }

        let n = steps.len();
        let mut token_buf = Vec::with_capacity(n);
        let mut pos_buf = Vec::with_capacity(n);
        let mut n_seq_id_buf = vec![1i32; n];
        let mut seq_ids: Vec<i32> = steps.iter().map(|s| i32::from(s.slot.0)).collect();
        let mut seq_id_ptrs: Vec<*mut i32> = seq_ids.iter_mut().map(|s| s as *mut i32).collect();
        let mut logits_buf = vec![1i8; n];
        for step in steps {
            let pending = match &step.rows {
                DecodeRows::Exact { pending_token, .. }
                | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
            };
            token_buf.push(pending);
            pos_buf.push(step.position as i32);
        }
        let batch = LlamaBatch {
            n_tokens: n as i32,
            token: token_buf.as_mut_ptr(),
            embd: ptr::null_mut(),
            pos: pos_buf.as_mut_ptr(),
            n_seq_id: n_seq_id_buf.as_mut_ptr(),
            seq_id: seq_id_ptrs.as_mut_ptr(),
            logits: logits_buf.as_mut_ptr(),
        };
        let status = unsafe { (self.library.fn_decode)(ctx, batch) };
        if status != 0 {
            return Err(anyhow!(
                "llama_decode multi-slot batch returned status {status}"
            ));
        }
        let get_logits = self.library.fn_get_logits_ith;
        let mut outcomes = Vec::with_capacity(n);
        for (idx, step) in steps.iter().enumerate() {
            let logits_ptr = unsafe { get_logits(ctx, idx as i32) };
            if logits_ptr.is_null() {
                return Err(anyhow!("llama_get_logits_ith({idx}) returned null"));
            }
            let logits = unsafe { std::slice::from_raw_parts(logits_ptr, vocab_size) };
            let mask = grammar_masks.get(idx).and_then(Option::as_ref);
            let live = self
                .models
                .get_mut(&handle)
                .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
            let rng = Self::rng_state_for_slot(live, step.slot, &step.sampling, step.step_index);
            let sampled = Self::sample_logits(
                logits,
                &step.sampling,
                mask,
                &step.recent_tokens,
                step.n_probs,
                step.compute_confidence,
                rng,
            );
            outcomes.push(VerifyOutcome {
                slot: step.slot,
                committed_tokens: vec![token_buf[idx]],
                emitted_token: sampled.token,
                first_word_confidence: Some(sampled.confidence),
                emitted_logprob: Some(sampled.logprob),
                top_logprobs: sampled.top_logprobs,
                verdict: AheadVerdict {
                    proposed_tokens: Vec::new(),
                    accepted_prefix: 0,
                    front_lookahead_hits: 0,
                },
            });
        }
        for (idx, step) in steps.iter().enumerate() {
            self.inject_dflash2_rows(handle, step.slot, idx, 1, step.position)?;
        }
        Ok(outcomes)
    }

    fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let seq_id = i32::from(slot.0);
        unsafe {
            let size = (self.library.fn_state_seq_get_size)(live.ctx, seq_id);
            let mut buf = vec![0u8; size];
            let written =
                (self.library.fn_state_seq_get_data)(live.ctx, buf.as_mut_ptr(), buf.len(), seq_id);
            if written == 0 || written > size {
                return Err(anyhow!("llama_state_seq_get_data failed for slot {seq_id}"));
            }
            buf.truncate(written);
            if let Some(dflash) = &live.dflash2 {
                let dft_size = (self.library.fn_state_seq_get_size)(dflash.ctx_dft, seq_id);
                let mut dft_buf = vec![0u8; dft_size];
                if dft_size > 0 {
                    let dft_written = (self.library.fn_state_seq_get_data)(
                        dflash.ctx_dft,
                        dft_buf.as_mut_ptr(),
                        dft_buf.len(),
                        seq_id,
                    );
                    if dft_written > dft_size {
                        return Err(anyhow!(
                            "DFlash-2 llama_state_seq_get_data failed for slot {seq_id}"
                        ));
                    }
                    dft_buf.truncate(dft_written);
                }
                return Ok(pack_dual_slot_state(&buf, &dft_buf));
            }
            Ok(buf)
        }
    }

    fn restore_slot_state(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        state: &[u8],
    ) -> Result<()> {
        let live = self
            .models
            .get(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        let seq_id = i32::from(slot.0);
        if let Some(dflash) = &live.dflash2 {
            let (tgt_state, dft_state) = unpack_dual_slot_state(state)?;
            unsafe {
                let read = (self.library.fn_state_seq_set_data)(
                    live.ctx,
                    tgt_state.as_ptr(),
                    tgt_state.len(),
                    seq_id,
                );
                if read == 0 || read != tgt_state.len() {
                    return Err(anyhow!("llama_state_seq_set_data failed for slot {seq_id}"));
                }
                if dft_state.is_empty() {
                    let mem_dft = (self.library.fn_get_memory)(dflash.ctx_dft);
                    if !mem_dft.is_null() {
                        let _ = (self.library.fn_memory_seq_rm)(mem_dft, seq_id, -1, -1);
                    }
                } else {
                    let dft_read = (self.library.fn_state_seq_set_data)(
                        dflash.ctx_dft,
                        dft_state.as_ptr(),
                        dft_state.len(),
                        seq_id,
                    );
                    if dft_read == 0 || dft_read != dft_state.len() {
                        return Err(anyhow!(
                            "DFlash-2 llama_state_seq_set_data failed for slot {seq_id}"
                        ));
                    }
                }
            }
            return Ok(());
        }
        unsafe {
            let read =
                (self.library.fn_state_seq_set_data)(live.ctx, state.as_ptr(), state.len(), seq_id);
            if read == 0 || read != state.len() {
                return Err(anyhow!("llama_state_seq_set_data failed for slot {seq_id}"));
            }
        }
        Ok(())
    }

    fn compute_embeddings(
        &mut self,
        handle: ModelHandle,
        inputs: &[&[i32]],
    ) -> Result<Vec<Vec<f32>>> {
        let (ctx, vocab, n_embd, n_batch, n_seq_max, embeddings_mode) = {
            let live = self
                .models
                .get(&handle)
                .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
            (
                live.ctx,
                live.vocab,
                live.n_embd,
                live.n_batch as usize,
                live.n_seq_max as usize,
                live.embeddings_mode,
            )
        };
        if !embeddings_mode || n_embd == 0 {
            return Err(anyhow!(
                "model handle {} is not initialized for embeddings",
                handle.0
            ));
        }
        let by_seq_fn = unsafe {
            self.library
                .library
                .get::<FnGetEmbeddingsSeq>(b"llama_get_embeddings_seq\0")
                .ok()
                .map(|f| *f)
        };
        let by_ith_fn = unsafe {
            self.library
                .library
                .get::<FnGetEmbeddingsIth>(b"llama_get_embeddings_ith\0")
                .ok()
                .map(|f| *f)
        };
        let normalize = |slice: &[f32]| -> Vec<f32> {
            let mut vec = slice.to_vec();
            let norm = vec
                .iter()
                .map(|v| f64::from(*v) * f64::from(*v))
                .sum::<f64>()
                .sqrt();
            if norm > 0.0 {
                let inv = (1.0 / norm) as f32;
                for v in &mut vec {
                    *v *= inv;
                }
            }
            vec
        };

        let is_eog_fn = self.library.fn_vocab_is_eog;
        let mut results = vec![vec![0.0f32; n_embd]; inputs.len()];
        let mut non_empty: Vec<(usize, Vec<i32>)> = Vec::with_capacity(inputs.len());
        for (idx, &tokens) in inputs.iter().enumerate() {
            let truncated =
                truncate_embed_tokens(tokens, n_batch, |tok| unsafe { is_eog_fn(vocab, tok) });
            if !truncated.is_empty() {
                non_empty.push((idx, truncated));
            }
        }

        let mut cursor = 0usize;
        while cursor < non_empty.len() {
            let mut group_end = cursor;
            let mut total_tokens = 0usize;
            while group_end < non_empty.len() && (group_end - cursor) < n_seq_max.max(1) {
                let len = non_empty[group_end].1.len();
                if group_end > cursor && total_tokens + len > n_batch {
                    break;
                }
                total_tokens += len;
                group_end += 1;
                if total_tokens >= n_batch {
                    break;
                }
            }
            let group = &non_empty[cursor..group_end];
            if group.len() > 1
                && let Some(by_seq) = by_seq_fn
            {
                unsafe {
                    let mem = (self.library.fn_get_memory)(ctx);
                    if !mem.is_null() {
                        let _ = (self.library.fn_memory_seq_rm)(mem, -1, -1, -1);
                    }
                }
                let mut token_buf = Vec::with_capacity(total_tokens);
                let mut pos_buf = Vec::with_capacity(total_tokens);
                let mut n_seq_id_buf = vec![1i32; total_tokens];
                let mut seq_storage: Vec<i32> = (0..group.len() as i32).collect();
                let group_slices: Vec<&[i32]> =
                    group.iter().map(|(_, tokens)| tokens.as_slice()).collect();
                let mut seq_id_ptrs = build_embed_seq_id_ptrs(&mut seq_storage, &group_slices);
                let mut logits_buf = vec![1i8; total_tokens];
                for (_, tokens) in group {
                    for (pos, &tok) in tokens.iter().enumerate() {
                        token_buf.push(tok);
                        pos_buf.push(pos as i32);
                    }
                }
                let n_tokens = i32::try_from(token_buf.len())
                    .context("embedding batch exceeds i32 token count")?;
                let batch = LlamaBatch {
                    n_tokens,
                    token: token_buf.as_mut_ptr(),
                    embd: ptr::null_mut(),
                    pos: pos_buf.as_mut_ptr(),
                    n_seq_id: n_seq_id_buf.as_mut_ptr(),
                    seq_id: seq_id_ptrs.as_mut_ptr(),
                    logits: logits_buf.as_mut_ptr(),
                };
                let status = unsafe { (self.library.fn_decode)(ctx, batch) };
                if status != 0 {
                    return Err(anyhow!("llama_decode embed batch returned status {status}"));
                }
                for (seq_idx, (orig_idx, _)) in group.iter().enumerate() {
                    let ptr = unsafe { by_seq(ctx, seq_idx as i32) };
                    if ptr.is_null() {
                        return Err(anyhow!(
                            "llama embeddings pointer was null for seq {seq_idx}"
                        ));
                    }
                    let slice = unsafe { std::slice::from_raw_parts(ptr, n_embd) };
                    results[*orig_idx] = normalize(slice);
                }
            } else {
                for (orig_idx, tokens) in group {
                    self.clear_slot_kv(handle, SlotId(0), 0)?;
                    self.decode_tokens(ctx, SlotId(0), tokens, 0, false, true)?;
                    let ptr = unsafe {
                        let by_seq = by_seq_fn.map(|f| f(ctx, 0)).unwrap_or(ptr::null_mut());
                        if !by_seq.is_null() {
                            by_seq
                        } else if let Some(by_ith) = by_ith_fn {
                            by_ith(ctx, -1)
                        } else {
                            ptr::null_mut()
                        }
                    };
                    if ptr.is_null() {
                        return Err(anyhow!("llama embeddings pointer was null"));
                    }
                    let slice = unsafe { std::slice::from_raw_parts(ptr, n_embd) };
                    results[*orig_idx] = normalize(slice);
                }
            }
            cursor = group_end;
        }
        Ok(results)
    }

    fn encode_media(
        &mut self,
        handle: ModelHandle,
        _media: &MediaInput,
        _scratch_budget: u64,
    ) -> Result<MediaEmbeddings> {
        Err(anyhow!(
            "media encoding is not supported by libllama executor (model handle {})",
            handle.0
        ))
    }
}

impl Drop for LibLlamaExecutor {
    fn drop(&mut self) {
        let handles: Vec<ModelHandle> = self.models.keys().copied().collect();
        for handle in handles {
            let _ = self.close_model(handle);
        }
        if self.backend_initialized {
            let _ = self.library.free_backend();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    #[test]
    fn only_autocomplete_limits_prompt_threads_to_available_performance_cores() {
        assert_eq!(batch_threads(Role::Autocomplete, 16, Some(12)), 12);
        assert_eq!(batch_threads(Role::Autocomplete, 8, Some(4)), 4);
        assert_eq!(batch_threads(Role::Autocomplete, 4, Some(8)), 4);
        assert_eq!(batch_threads(Role::Autocomplete, 32, Some(24)), 16);
        assert_eq!(batch_threads(Role::Autocomplete, 16, None), 16);
        assert_eq!(batch_threads(Role::Autocomplete, 8, Some(0)), 8);
        assert_eq!(batch_threads(Role::Think, 16, Some(12)), 16);
        assert_eq!(batch_threads(Role::Embedder, 16, Some(12)), 16);
    }

    #[test]
    fn c_struct_layouts_match_llama_cpp_b13604_headers() {
        assert_eq!(size_of::<LlamaModelParams>(), 80);
        assert_eq!(offset_of!(LlamaModelParams, n_gpu_layers), 16);
        assert_eq!(offset_of!(LlamaModelParams, split_mode), 20);
        assert_eq!(offset_of!(LlamaModelParams, load_mode), 24);
        assert_eq!(offset_of!(LlamaModelParams, lazy_mode), 28);
        assert_eq!(offset_of!(LlamaModelParams, main_gpu), 32);
        assert_eq!(offset_of!(LlamaModelParams, vocab_only), 72);
        assert_eq!(offset_of!(LlamaModelParams, load_mtp), 77);

        assert_eq!(size_of::<LlamaContextParams>(), 184);
        assert_eq!(offset_of!(LlamaContextParams, n_ctx), 0);
        assert_eq!(offset_of!(LlamaContextParams, n_batch), 4);
        assert_eq!(offset_of!(LlamaContextParams, n_ubatch), 8);
        assert_eq!(offset_of!(LlamaContextParams, n_seq_max), 12);
        assert_eq!(offset_of!(LlamaContextParams, flash_attn_type), 52);
        assert_eq!(offset_of!(LlamaContextParams, type_k), 104);
        assert_eq!(offset_of!(LlamaContextParams, type_v), 108);
        assert_eq!(offset_of!(LlamaContextParams, moe_cache_size), 112);
        assert_eq!(offset_of!(LlamaContextParams, kv_offload_dir), 128);
        assert_eq!(offset_of!(LlamaContextParams, abort_callback), 136);
        assert_eq!(offset_of!(LlamaContextParams, embeddings), 152);
        assert_eq!(offset_of!(LlamaContextParams, kv_unified), 157);
        assert_eq!(offset_of!(LlamaContextParams, ctx_other), 176);

        assert_eq!(size_of::<LlamaBatch>(), 56);
    }

    #[test]
    fn greedy_and_masked_sampling_respect_bitmask() {
        let logits = [1.0f32, 9.0, 4.0, 2.0];
        let mut rng = 42u64;
        let greedy = SamplingParams {
            temperature: 0.0,
            ..Default::default()
        };
        let sampled =
            LibLlamaExecutor::sample_logits(&logits, &greedy, None, &[], 3, true, &mut rng);
        assert_eq!(sampled.token, 1);
        assert!(sampled.confidence > 0.98);
        assert_eq!(sampled.top_logprobs.len(), 3);
        assert_eq!(sampled.top_logprobs[0].0, 1);
        assert_eq!(sampled.top_logprobs[1].0, 2);
        assert_eq!(sampled.top_logprobs[2].0, 3);

        let fast = LibLlamaExecutor::sample_logits(&logits, &greedy, None, &[], 0, false, &mut rng);
        assert_eq!(fast.token, 1);
        assert!(fast.top_logprobs.is_empty());

        let mask = TokenBitmaskRef {
            vocab_size: 4,
            words: vec![0b1101],
        };
        let masked =
            LibLlamaExecutor::sample_logits(&logits, &greedy, Some(&mask), &[], 2, true, &mut rng);
        assert_eq!(masked.token, 2);
        assert_eq!(masked.top_logprobs.len(), 2);
        assert_eq!(masked.top_logprobs[0].0, 1);
        assert_eq!(masked.top_logprobs[1].0, 2);
        assert!(masked.confidence < 0.05);
    }

    #[test]
    fn autocomplete_scores_are_independent_of_sampling_temperature_and_filters() {
        let mut logits = [0.0; 128];
        logits[0] = 9.0;
        logits[1] = 2.25;
        let mask = TokenBitmaskRef {
            vocab_size: 128,
            words: vec![u32::MAX - 1, u32::MAX, u32::MAX, u32::MAX],
        };
        let mut rng = 42;
        let greedy = SamplingParams {
            temperature: 0.0,
            ..Default::default()
        };
        let reference =
            LibLlamaExecutor::sample_logits(&logits, &greedy, Some(&mask), &[], 20, true, &mut rng);
        assert!(reference.confidence < 0.1);
        let cold = SamplingParams {
            temperature: 0.1,
            top_k: 1,
            ..Default::default()
        };
        let mut control_rng = rng;
        let control = LibLlamaExecutor::sample_logits(
            &logits,
            &cold,
            Some(&mask),
            &[],
            0,
            false,
            &mut control_rng,
        );
        let scored =
            LibLlamaExecutor::sample_logits(&logits, &cold, Some(&mask), &[], 20, false, &mut rng);
        assert_eq!(scored.token, 1);
        assert_eq!(scored.token, control.token);
        assert_eq!(rng, control_rng);
        assert_eq!(scored.logprob, reference.logprob);
        assert_eq!(scored.top_logprobs, reference.top_logprobs);
        assert!((scored.confidence - reference.confidence).abs() < 1e-6);
    }

    #[test]
    fn greedy_confidence_uses_full_softmax_below_half_on_flat_distribution() {
        let mut logits = vec![0.0f32; 100];
        logits[7] = 0.05;
        let mut rng = 1u64;
        let greedy = SamplingParams {
            temperature: 0.0,
            ..Default::default()
        };
        let sampled =
            LibLlamaExecutor::sample_logits(&logits, &greedy, None, &[], 5, true, &mut rng);
        assert_eq!(sampled.token, 7);
        assert!(
            sampled.confidence < 0.02,
            "expected ~0.0105, got {}",
            sampled.confidence
        );
        assert!(sampled.confidence > 0.009);
        assert_eq!(sampled.top_logprobs.len(), 5);
        assert_eq!(sampled.top_logprobs[0].0, 7);
    }

    #[test]
    fn resolves_bundled_libllama_symbols_when_vendor_present() {
        let vendor = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../Vendor/llama-cpp")
            .join(LibLlamaLibrary::default_library_name());
        if !vendor.is_file() {
            return;
        }
        let lib = LibLlamaLibrary::load(&vendor).unwrap();
        let caps = lib.capabilities();
        assert!(is_compatible_llama_version(&caps.llama_version));
        assert_eq!(caps.core_symbols_resolved, REQUIRED_CORE_SYMBOLS.len());
        assert!(lib.supports_dflash2());
        assert!(caps.supports_mmap);
        assert!(caps.max_parallel_sequences > 0);
        assert!(lib.time_us().unwrap() >= 0);

        let mut exec = LibLlamaExecutor::new(Arc::new(lib));
        let media = MediaInput {
            kind: Role::Vision,
            bytes: vec![1, 2, 3, 4],
        };
        assert!(exec.encode_media(ModelHandle(1), &media, 1024).is_err());
    }

    #[test]
    fn rejects_missing_library_path_cleanly() {
        assert!(LibLlamaLibrary::load(Path::new("/nonexistent/libllama.so")).is_err());
    }

    #[test]
    fn runtime_build_metadata_check_rejects_mismatched_builds_before_dlopen() {
        let base = std::env::temp_dir().join(format!(
            "lokalbot-ggml-abi-meta-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mac_dir = base.join("mac");
        let nested_dir = base.join("linux").join("llama-b13604");
        std::fs::create_dir_all(&mac_dir).unwrap();
        std::fs::create_dir_all(&nested_dir).unwrap();

        let mac_lib = mac_dir.join("libllama.dylib");
        assert!(check_runtime_build_metadata(&mac_lib).is_ok());

        std::fs::write(
            mac_dir.join(".lokalbot-build"),
            format!("{PINNED_LLAMA_BUILD}-macos15.0-arm64-generic\ndigest\n"),
        )
        .unwrap();
        assert!(check_runtime_build_metadata(&mac_lib).is_ok());

        std::fs::write(
            mac_dir.join(".lokalbot-build"),
            "v1.2.0-macos15.0-arm64-generic\ndigest\n",
        )
        .unwrap();
        let err = LibLlamaLibrary::load(&mac_lib)
            .err()
            .expect("mismatched macOS build marker must fail before dlopen");
        assert!(
            err.to_string()
                .contains("incompatible libllama build marker"),
            "unexpected error: {err}"
        );

        let linux_root = base.join("linux");
        let linux_lib = nested_dir.join("libllama.so");
        std::fs::write(
            linux_root.join("install.json"),
            format!(r#"{{"build":"{PINNED_LLAMA_BUILD}","asset":"llama-{PINNED_LLAMA_BUILD}-bin-ubuntu-x64.tar.gz"}}"#),
        )
        .unwrap();
        assert!(check_runtime_build_metadata(&linux_lib).is_ok());

        std::fs::write(
            linux_root.join("install.json"),
            r#"{"build":"b13368","asset":"llama-b13368-bin-ubuntu-x64.tar.gz"}"#,
        )
        .unwrap();
        let err = LibLlamaLibrary::load(&linux_lib)
            .err()
            .expect("mismatched install.json build must fail before dlopen");
        assert!(
            err.to_string()
                .contains("incompatible libllama install build"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn runtime_version_check_accepts_only_pinned_llama_version() {
        assert!(is_compatible_llama_version("1.2.0"));
        assert!(is_compatible_llama_version("1.2.0-dev"));
        assert!(!is_compatible_llama_version("1.1.1"));
        assert!(!is_compatible_llama_version("1.2.1"));
        assert!(!is_compatible_llama_version("1.3.0"));
        assert!(!is_compatible_llama_version("1.2.0-beta"));
        assert!(!is_compatible_llama_version(""));

        let path = Path::new("libllama.so");
        assert!(unsafe { check_llama_version_ptr(ptr::null(), path) }.is_err());
        let ok = CString::new("1.2.0").unwrap();
        assert_eq!(
            unsafe { check_llama_version_ptr(ok.as_ptr(), path) }.unwrap(),
            "1.2.0"
        );
        let dev = CString::new("1.2.0-dev").unwrap();
        assert_eq!(
            unsafe { check_llama_version_ptr(dev.as_ptr(), path) }.unwrap(),
            "1.2.0-dev"
        );
        let mismatched = CString::new("1.1.1").unwrap();
        assert!(unsafe { check_llama_version_ptr(mismatched.as_ptr(), path) }.is_err());
    }

    #[test]
    fn default_params_abi_check_catches_field_drift() {
        let mparams = LlamaModelParams {
            devices: ptr::null_mut(),
            tensor_buft_overrides: ptr::null(),
            n_gpu_layers: -1,
            split_mode: 1,
            load_mode: 0,
            lazy_mode: 0,
            main_gpu: 0,
            tensor_split: ptr::null(),
            progress_callback: None,
            progress_callback_user_data: ptr::null_mut(),
            kv_overrides: ptr::null(),
            vocab_only: false,
            check_tensors: false,
            use_extra_bufts: true,
            no_host: false,
            no_alloc: false,
            load_mtp: false,
        };
        let cparams = LlamaContextParams {
            n_ctx: 512,
            n_batch: 2048,
            n_ubatch: 512,
            n_seq_max: 1,
            n_rs_seq: 0,
            n_outputs_max: 0,
            n_outputs_max_per_seq: 1,
            n_threads: 4,
            n_threads_batch: 4,
            ctx_type: 0,
            rope_scaling_type: -1,
            pooling_type: -1,
            attention_type: -1,
            flash_attn_type: LLAMA_FLASH_ATTN_TYPE_AUTO,
            rope_freq_base: 0.0,
            rope_freq_scale: 0.0,
            yarn_ext_factor: -1.0,
            yarn_attn_factor: -1.0,
            yarn_beta_fast: -1.0,
            yarn_beta_slow: -1.0,
            yarn_orig_ctx: 0,
            cb_eval: None,
            cb_eval_user_data: ptr::null_mut(),
            type_k: GGML_TYPE_F16,
            type_v: GGML_TYPE_F16,
            moe_cache_size: 0,
            moe_cache_cpu_share: 0.0,
            kv_offload_dir: ptr::null(),
            abort_callback: None,
            abort_callback_data: ptr::null_mut(),
            embeddings: false,
            offload_kqv: true,
            no_perf: true,
            op_offload: true,
            swa_full: true,
            kv_unified: false,
            samplers: ptr::null_mut(),
            n_samplers: 0,
            ctx_other: ptr::null_mut(),
        };
        let path = Path::new("libllama.so");
        assert!(validate_default_params_abi(&mparams, &cparams, path).is_ok());

        let mut bad_model = mparams;
        bad_model.use_extra_bufts = false;
        assert!(validate_default_params_abi(&bad_model, &cparams, path).is_err());

        let mut bad_ctx = cparams;
        bad_ctx.n_outputs_max_per_seq = 0;
        assert!(validate_default_params_abi(&mparams, &bad_ctx, path).is_err());
    }

    #[test]
    fn required_resize_capacity_rejects_i32_min_overflow() {
        assert!(required_resize_capacity(i32::MIN, "llama_token_to_piece").is_err());
        assert!(required_resize_capacity(0, "llama_token_to_piece").is_err());
        assert!(required_resize_capacity(12, "llama_token_to_piece").is_err());
        assert_eq!(
            required_resize_capacity(-1, "llama_token_to_piece").unwrap(),
            1
        );
        assert_eq!(
            required_resize_capacity(-96, "llama_token_to_piece").unwrap(),
            96
        );
        assert_eq!(
            required_resize_capacity(i32::MIN + 1, "llama_token_to_piece").unwrap(),
            i32::MAX as usize
        );
    }

    #[test]
    fn replace_abort_flag_keeps_old_arc_alive_until_after_registration() {
        let first = Arc::new(AtomicBool::new(false));
        let first_weak = Arc::downgrade(&first);
        let second = Arc::new(AtomicBool::new(true));
        let second_weak = Arc::downgrade(&second);
        let mut slot = Some(first);

        let mut saw_both_alive = false;
        let mut registered_ptr = ptr::null_mut();
        replace_abort_flag(&mut slot, Some(second), |ptr| {
            saw_both_alive = first_weak.upgrade().is_some() && second_weak.upgrade().is_some();
            registered_ptr = ptr.unwrap();
        });
        assert!(saw_both_alive);
        assert!(first_weak.upgrade().is_none());
        assert!(second_weak.upgrade().is_some());
        assert_eq!(
            registered_ptr as *const AtomicBool,
            Arc::as_ptr(slot.as_ref().unwrap())
        );

        let mut saw_second_alive_during_clear = false;
        let mut clear_arg = Some(ptr::dangling_mut::<c_void>());
        replace_abort_flag(&mut slot, None, |ptr| {
            saw_second_alive_during_clear = second_weak.upgrade().is_some();
            clear_arg = ptr;
        });
        assert!(saw_second_alive_during_clear);
        assert!(clear_arg.is_none());
        assert!(second_weak.upgrade().is_none());
        assert!(slot.is_none());
    }

    #[test]
    fn build_embed_seq_id_ptrs_keeps_all_sequence_pointers_valid() {
        let mut seq_storage = vec![0i32, 1, 2];
        let a = [10i32, 11];
        let b = [20i32];
        let c = [30i32, 31, 32];
        let group: [&[i32]; 3] = [&a, &b, &c];
        let ptrs = build_embed_seq_id_ptrs(&mut seq_storage, &group);
        let values: Vec<i32> = ptrs.iter().map(|&p| unsafe { *p }).collect();
        assert_eq!(values, vec![0, 0, 1, 2, 2, 2]);
    }

    #[test]
    fn executor_is_send_without_sync_on_live_model() {
        fn assert_send<T: Send>() {}
        assert_send::<LiveLlamaModel>();
        assert_send::<LibLlamaExecutor>();
    }

    #[test]
    fn walk_dflash2_lattice_follows_greedy_selector_chain() {
        let top_k = 3usize;
        let n_embd_dec = top_k + top_k * top_k;
        let mut lattice = vec![0.0f32; 4 * n_embd_dec];

        let row1 = &mut lattice[n_embd_dec..2 * n_embd_dec];
        row1[0..3].copy_from_slice(&[101.0, 102.0, 103.0]);
        row1[3..6].copy_from_slice(&[0.2, 2.5, 0.9]);

        let row2 = &mut lattice[2 * n_embd_dec..3 * n_embd_dec];
        row2[0..3].copy_from_slice(&[201.0, 202.0, 203.0]);
        row2[3..6].copy_from_slice(&[9.0, 0.0, 0.0]);
        row2[6..9].copy_from_slice(&[0.1, 0.4, 3.7]);

        let row3 = &mut lattice[3 * n_embd_dec..4 * n_embd_dec];
        row3[0..3].copy_from_slice(&[301.0, 302.0, 303.0]);
        row3[9..12].copy_from_slice(&[4.2, 1.0, -0.5]);

        assert_eq!(
            walk_dflash2_lattice(&lattice, 4, n_embd_dec, top_k),
            vec![102, 203, 301]
        );
        assert!(walk_dflash2_lattice(&lattice, 1, n_embd_dec, top_k).is_empty());
        assert!(walk_dflash2_lattice(&lattice, 4, top_k, top_k).is_empty());
    }

    #[test]
    fn pack_and_unpack_dual_slot_state_round_trip() {
        let tgt = b"target-kv-bytes";
        let dft = b"draft-kv-bytes";
        let packed = pack_dual_slot_state(tgt, dft);
        let (u_tgt, u_dft) = unpack_dual_slot_state(&packed).unwrap();
        assert_eq!(u_tgt, tgt);
        assert_eq!(u_dft, dft);

        let empty_dft = pack_dual_slot_state(tgt, b"");
        let (u_tgt2, u_dft2) = unpack_dual_slot_state(&empty_dft).unwrap();
        assert_eq!(u_tgt2, tgt);
        assert!(u_dft2.is_empty());

        assert!(unpack_dual_slot_state(b"BAD!").is_err());
        assert!(unpack_dual_slot_state(&packed[..10]).is_err());
    }

    fn default_cparams_for_test() -> LlamaContextParams {
        LlamaContextParams {
            n_ctx: 512,
            n_batch: 2048,
            n_ubatch: 512,
            n_seq_max: 1,
            n_rs_seq: 0,
            n_outputs_max: 0,
            n_outputs_max_per_seq: 1,
            n_threads: 4,
            n_threads_batch: 4,
            ctx_type: 0,
            rope_scaling_type: -1,
            pooling_type: -1,
            attention_type: -1,
            flash_attn_type: LLAMA_FLASH_ATTN_TYPE_AUTO,
            rope_freq_base: 0.0,
            rope_freq_scale: 0.0,
            yarn_ext_factor: -1.0,
            yarn_attn_factor: -1.0,
            yarn_beta_fast: -1.0,
            yarn_beta_slow: -1.0,
            yarn_orig_ctx: 0,
            cb_eval: None,
            cb_eval_user_data: ptr::null_mut(),
            type_k: GGML_TYPE_F16,
            type_v: GGML_TYPE_F16,
            moe_cache_size: 0,
            moe_cache_cpu_share: 0.0,
            kv_offload_dir: ptr::null(),
            abort_callback: None,
            abort_callback_data: ptr::null_mut(),
            embeddings: false,
            offload_kqv: true,
            no_perf: true,
            op_offload: true,
            swa_full: true,
            kv_unified: false,
            samplers: ptr::null_mut(),
            n_samplers: 0,
            ctx_other: ptr::null_mut(),
        }
    }

    #[test]
    fn configure_context_params_sets_embedder_kv_unified_spec_outputs_and_moe_cache_gating() {
        for role in [Role::Embedder, Role::MediaEmbedder] {
            let mut cp = default_cparams_for_test();
            let spec = ModelLoadSpec {
                model_id: "embeddinggemma-2-q8".into(),
                model_path: PathBuf::from("/models/emb.gguf"),
                projector_path: None,
                draft_model_path: None,
                role,
                context_tokens: 2_048,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: Some(2 * 1_073_741_824),
            };
            configure_context_params(&mut cp, &spec, false, false, true);
            assert!(cp.kv_unified);
            assert!(cp.embeddings);
            assert_eq!(cp.n_ctx, 2_048);
            assert_eq!(cp.n_batch, 2_048);
            assert_eq!(cp.n_seq_max, 4);
            assert_eq!(cp.moe_cache_size, 0);
        }

        let mut cp_disabled_spec = default_cparams_for_test();
        let think_spec = ModelLoadSpec {
            model_id: "qwen4-35b-a3b".into(),
            model_path: PathBuf::from("/models/qwen4.gguf"),
            projector_path: None,
            draft_model_path: None,
            role: Role::Think,
            context_tokens: 32_768,
            kv_quant: KvQuant::Q8_0,
            spec_mode: SpecMode::Disabled,
            cpu_moe: false,
            cpu_only: false,
            moe_cache_bytes: Some(4 * 1_073_741_824),
        };
        configure_context_params(&mut cp_disabled_spec, &think_spec, true, false, true);
        assert_eq!(
            cp_disabled_spec.n_outputs_max_per_seq,
            MAX_DECODE_OUTPUT_ROWS.min(17)
        );
        assert_eq!(cp_disabled_spec.moe_cache_size, 0);

        let mut cp_moe_inactive = default_cparams_for_test();
        let mut moe_spec = think_spec.clone();
        moe_spec.cpu_moe = true;
        configure_context_params(&mut cp_moe_inactive, &moe_spec, false, false, true);
        assert_eq!(cp_moe_inactive.moe_cache_size, 0);

        let mut cp_moe_active = default_cparams_for_test();
        configure_context_params(&mut cp_moe_active, &moe_spec, true, false, true);
        assert_eq!(cp_moe_active.moe_cache_size, 4 * 1_073_741_824);

        let fake_buft = 0x1234usize as *mut c_void;
        let overrides = build_cpu_moe_overrides(fake_buft);
        assert_eq!(size_of::<LlamaModelTensorBuftOverride>(), 16);
        assert_eq!(offset_of!(LlamaModelTensorBuftOverride, pattern), 0);
        assert_eq!(offset_of!(LlamaModelTensorBuftOverride, buft), 8);
        assert_eq!(
            unsafe { CStr::from_ptr(overrides[0].pattern) },
            c"\\.ffn_(up|down|gate|gate_up)_(ch|)exps"
        );
        assert_eq!(overrides[0].buft, fake_buft);
        assert!(overrides[1].pattern.is_null());
        assert!(overrides[1].buft.is_null());

        let pattern_str = CPU_MOE_TENSOR_PATTERN.to_str().unwrap();
        let (prefix, rest) = pattern_str.split_once('(').unwrap();
        let (kinds_raw, rest) = rest.split_once(")_(").unwrap();
        let (ch_raw, suffix) = rest.split_once(')').unwrap();
        let literal_prefix = prefix.replace("\\.", ".");
        let matches_pattern = |tensor_name: &str| {
            kinds_raw.split('|').any(|kind| {
                ch_raw.split('|').any(|ch| {
                    let needle = format!("{literal_prefix}{kind}_{ch}{suffix}");
                    tensor_name.contains(&needle)
                })
            })
        };
        for expected_match in [
            "blk.0.ffn_up_exps.weight",
            "blk.0.ffn_down_exps.weight",
            "blk.0.ffn_gate_exps.weight",
            "blk.0.ffn_gate_up_exps.weight",
            "blk.0.ffn_up_chexps.weight",
            "blk.0.ffn_gate_up_chexps.weight",
        ] {
            assert!(
                matches_pattern(expected_match),
                "pattern {pattern_str} must match {expected_match}"
            );
        }
        for expected_miss in [
            "blk.0.ffn_up.weight",
            "blk.0.attn_q.weight",
            "ffn_up_exps.weight",
        ] {
            assert!(
                !matches_pattern(expected_miss),
                "pattern {pattern_str} must not match {expected_miss}"
            );
        }

        let gpu_budget = MemoryBudget {
            gpu_bytes: 8 * 1_073_741_824,
            host_ram_bytes: 16 * 1_073_741_824,
            allow_direct_ssd_stream: true,
        };
        let (ngl_ok, ov_ok) =
            resolve_model_offload(&moe_spec, &gpu_budget, true, || Some(fake_buft));
        assert_eq!(ngl_ok, 99);
        assert!(ov_ok.is_some());

        let (ngl_missing, ov_missing) =
            resolve_model_offload(&moe_spec, &gpu_budget, true, || None);
        assert_eq!(ngl_missing, 0);
        assert!(ov_missing.is_none());

        let mut cpu_only_spec = moe_spec.clone();
        cpu_only_spec.cpu_only = true;
        cpu_only_spec.moe_cache_bytes = None;
        let (ngl_cpu_only, ov_cpu_only) =
            resolve_model_offload(&cpu_only_spec, &gpu_budget, true, || Some(fake_buft));
        assert_eq!(ngl_cpu_only, 0);
        assert!(ov_cpu_only.is_none());

        let mut no_cache_moe = moe_spec;
        no_cache_moe.moe_cache_bytes = None;
        let (ngl_no_cache, ov_no_cache) =
            resolve_model_offload(&no_cache_moe, &gpu_budget, true, || Some(fake_buft));
        assert_eq!(ngl_no_cache, 99);
        assert!(ov_no_cache.is_some());
        let mut cp_no_cache = default_cparams_for_test();
        configure_context_params(&mut cp_no_cache, &no_cache_moe, true, false, true);
        assert_eq!(cp_no_cache.moe_cache_size, 0);
    }

    #[test]
    fn truncate_embed_tokens_preserves_trailing_eog_and_handles_empty_slices() {
        let is_eog = |t: i32| t == 2;
        assert_eq!(truncate_embed_tokens(&[], 4, is_eog), Vec::<i32>::new());
        assert_eq!(
            truncate_embed_tokens(&[1, 10, 2], 4, is_eog),
            vec![1, 10, 2]
        );
        assert_eq!(
            truncate_embed_tokens(&[1, 10, 11, 12, 13, 2], 4, is_eog),
            vec![1, 10, 11, 2]
        );
        assert_eq!(
            truncate_embed_tokens(&[1, 10, 11, 12, 13, 14], 4, is_eog),
            vec![1, 10, 11, 12]
        );
        assert_eq!(truncate_embed_tokens(&[1, 2], 1, is_eog), vec![1]);
    }

    #[test]
    fn repeat_penalty_penalizes_recent_window_without_skewing_unmasked_confidence() {
        let logits = [6.0f32, 5.0, -2.0, -2.5];
        let base_sampling = SamplingParams {
            temperature: 0.0,
            repeat_penalty: 1.0,
            repeat_last_n: 2,
            ..Default::default()
        };
        let penalized_sampling = SamplingParams {
            temperature: 0.0,
            repeat_penalty: 2.0,
            repeat_last_n: 2,
            ..Default::default()
        };
        let mut rng_a = 1u64;
        let baseline = LibLlamaExecutor::sample_logits(
            &logits,
            &base_sampling,
            None,
            &[0],
            4,
            true,
            &mut rng_a,
        );
        let mut rng_b = 1u64;
        let penalized = LibLlamaExecutor::sample_logits(
            &logits,
            &penalized_sampling,
            None,
            &[3, 99, 0],
            4,
            true,
            &mut rng_b,
        );
        assert_eq!(baseline.token, 0);
        assert_eq!(penalized.token, 1);
        assert_eq!(penalized.top_logprobs, baseline.top_logprobs);
        assert_eq!(penalized.top_logprobs[0].0, 0);

        let mut rng_c = 1u64;
        let outside_window = LibLlamaExecutor::sample_logits(
            &logits,
            &penalized_sampling,
            None,
            &[0, 3, 2],
            4,
            true,
            &mut rng_c,
        );
        assert_eq!(outside_window.token, 0);

        let neg_logits = [-2.0f32, -2.5];
        let mut rng_d = 1u64;
        let neg_penalized = LibLlamaExecutor::sample_logits(
            &neg_logits,
            &penalized_sampling,
            None,
            &[0],
            0,
            false,
            &mut rng_d,
        );
        assert_eq!(neg_penalized.token, 1);

        let mut rng_e = 1u64;
        let disabled = LibLlamaExecutor::sample_logits(
            &logits,
            &SamplingParams {
                temperature: 0.0,
                repeat_penalty: 2.0,
                repeat_last_n: 0,
                ..Default::default()
            },
            None,
            &[0],
            0,
            false,
            &mut rng_e,
        );
        assert_eq!(disabled.token, 0);
    }

    #[test]
    fn per_slot_seed_produces_reproducible_samples() {
        let logits = [1.0f32, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let sampling = SamplingParams {
            temperature: 1.0,
            top_p: 1.0,
            top_k: 0,
            min_p: 0.0,
            repeat_penalty: 1.0,
            repeat_last_n: 64,
            seed: Some(12_345),
        };
        let draw_seq = |seed: u64| -> Vec<i32> {
            let mut rng = seed_to_rng_state(seed);
            (0..16)
                .map(|_| {
                    LibLlamaExecutor::sample_logits(
                        &logits,
                        &sampling,
                        None,
                        &[],
                        0,
                        false,
                        &mut rng,
                    )
                    .token
                })
                .collect()
        };
        let first = draw_seq(12_345);
        let second = draw_seq(12_345);
        let other = draw_seq(99_999);
        assert_eq!(first, second);
        assert_ne!(first, other);
    }

    #[test]
    fn truncate_target_and_draft_kv_preserves_target_when_draft_swa_fails() {
        let mut cleared = false;
        assert!(truncate_target_and_draft_kv(
            true,
            true,
            || false,
            || {
                cleared = true;
            }
        ));
        assert!(cleared);

        let mut cleared_on_ok = false;
        assert!(truncate_target_and_draft_kv(
            true,
            true,
            || true,
            || {
                cleared_on_ok = true;
            }
        ));
        assert!(!cleared_on_ok);

        let mut cleared_on_tgt_fail = false;
        assert!(!truncate_target_and_draft_kv(
            false,
            true,
            || false,
            || {
                cleared_on_tgt_fail = true;
            }
        ));
        assert!(!cleared_on_tgt_fail);
    }
}
