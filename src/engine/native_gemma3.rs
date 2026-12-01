//! Pure-Rust in-process Gemma 3 neural inference engine
//! (`EngineKind::InProcessRust`).
//!
//! Implements the exact `llama.cpp` `llm_build_gemma3` forward pass directly
//! over a zero-copy memory-mapped GGUF v2/v3 file with zero external ML
//! libraries and zero new Cargo dependencies:
//! - Embedding lookup scaled by `sqrt(n_embd)`
//! - RMSNorm (`attn_norm`, `attn_q_norm`, `attn_k_norm`, `post_attention_norm`,
//!   `ffn_norm`, `post_ffw_norm`, `output_norm`) with GGUF's baked-in `+1.0` weights
//! - NeoX half-split RoPE (`GGML_ROPE_TYPE_NEOX`) with dual theta bases
//!   (`1_000_000.0` global layers, `10_000.0` local SWA layers)
//! - 5:1 local sliding-window attention + periodic global full causal attention
//!   with Grouped-Query Attention (GQA) backed by lazily paged, quantized
//!   [`KvCache`] (`F32`, `F16`, `Q8_0`, `RotatedQ4_0`)
//! - GEGLU FFN (`gelu_tanh(gate) * up`) and tied output projection
//! - Persistent `std::thread` matvec worker pool + pre-quantized
//!   [`Q8_0Activation`] runtime-dispatched SIMD integer dot-product kernels
//!   (ARM64 NEON `sdot`, x86_64 AVX2 `_mm256_maddubs_epi16`, and exact scalar
//!   fallback) across `Q8_0`, `Q6_K`, `Q5_K`, `Q4_K`, `Q4_0`, `Q3_K`, `Q2_K`,
//!   `Q2_0`, `IQ4_XS`, `IQ4_NL`, `IQ3_S`, `PTQ1_0`, `F32`, `F16`, and `BF16`.

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::gguf_loader::{GgufModelFile, GgufTokenizer};
use super::gguf_preflight::GgmlType;
use super::hardware_probe::probe_hardware;
use super::k_quants::{dequantize_row, uses_q8_0_activation, vec_dot_row_q8_0, Q8_0Activation};
use super::kv_cache::{recommend_kv_precision, KvCache, KvCacheStats, KvLayerSpec, KvPrecision};
use super::native_server::{
    format_chat_prompt_for_arch, NativeCausalModel, NativeChatMessage, NativeStreamResult,
};
use super::quant_kernels::{detect_cpu_isa, CpuIsa};
use super::EngineKind;

/// Architectural hyperparameters parsed from a Gemma 3 GGUF header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gemma3Config {
    pub architecture: String,
    pub model_name: Option<String>,
    pub n_layers: usize,
    pub n_embd: usize,
    pub n_ff: usize,
    pub n_head: usize,
    pub n_head_kv: usize,
    pub head_dim_k: usize,
    pub head_dim_v: usize,
    pub sliding_window: usize,
    pub sliding_window_pattern: usize,
    pub rope_dim: usize,
    pub rope_freq_base_global: f32,
    pub rope_freq_base_local: f32,
    pub rope_scaling_factor: f32,
    pub rms_eps: f32,
    pub query_pre_attn_scalar: f32,
    pub attn_logit_softcapping: f32,
    pub final_logit_softcapping: f32,
    pub context_length_train: usize,
    pub max_context: usize,
    pub vocab_size: usize,
}

impl Gemma3Config {
    /// Whether layer `layer_idx` (`0..n_layers`) uses global full causal
    /// attention (`true`) or local sliding-window attention (`false`).
    #[inline]
    pub fn is_global_layer(&self, layer_idx: usize) -> bool {
        (layer_idx + 1).is_multiple_of(self.sliding_window_pattern)
    }

    fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?
            .to_string();
        ensure!(
            arch.eq_ignore_ascii_case("gemma3"),
            "NativeGemma3Engine only supports `gemma3` architecture, got `{arch}`"
        );

        let n_layers = gguf
            .kv_u32("gemma3.block_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.block_count`"))?
            as usize;
        let n_embd = gguf
            .kv_u32("gemma3.embedding_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.embedding_length`"))?
            as usize;
        let n_ff = gguf
            .kv_u32("gemma3.feed_forward_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.feed_forward_length`"))?
            as usize;
        let n_head = gguf
            .kv_u32("gemma3.attention.head_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.attention.head_count`"))?
            as usize;
        let n_head_kv = gguf
            .kv_u32("gemma3.attention.head_count_kv")
            .unwrap_or(n_head as u32) as usize;

        ensure!(n_layers > 0, "gemma3.block_count must be > 0");
        ensure!(n_embd > 0, "gemma3.embedding_length must be > 0");
        ensure!(n_ff > 0, "gemma3.feed_forward_length must be > 0");
        ensure!(n_head > 0, "gemma3.attention.head_count must be > 0");
        ensure!(
            n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
            "gemma3 head_count ({n_head}) must be a positive multiple of head_count_kv ({n_head_kv})"
        );

        let head_dim_k = gguf
            .kv_u32("gemma3.attention.key_length")
            .map(|v| v as usize)
            .unwrap_or(n_embd / n_head);
        let head_dim_v = gguf
            .kv_u32("gemma3.attention.value_length")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k.is_multiple_of(2),
            "gemma3 key_length ({head_dim_k}) must be a positive even integer"
        );
        ensure!(head_dim_v > 0, "gemma3 value_length must be > 0");

        let rope_dim = gguf
            .kv_u32("gemma3.rope.dimension_count")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            rope_dim > 0 && rope_dim.is_multiple_of(2) && rope_dim <= head_dim_k,
            "gemma3 rope_dim ({rope_dim}) must be positive, even, and <= head_dim_k ({head_dim_k})"
        );

        let sliding_window = gguf
            .kv_u32("gemma3.attention.sliding_window")
            .map(|v| v as usize)
            .unwrap_or(512);
        ensure!(sliding_window > 0, "gemma3 sliding_window must be > 0");

        let sliding_window_pattern = gguf
            .kv_u32("gemma3.attention.sliding_window_pattern")
            .map(|v| v as usize)
            .unwrap_or(6);
        ensure!(
            sliding_window_pattern > 0,
            "gemma3 sliding_window_pattern must be > 0"
        );

        let rope_freq_base_global = gguf.kv_f32("gemma3.rope.freq_base").unwrap_or(1_000_000.0);
        let rope_freq_base_local = gguf.kv_f32("gemma3.rope.freq_base_swa").unwrap_or(10_000.0);
        let rope_scaling_factor = if gguf.kv_str("gemma3.rope.scaling.type") == Some("linear") {
            gguf.kv_f32("gemma3.rope.scaling.factor")
                .filter(|&f| f.is_finite() && f > 0.0)
                .unwrap_or(1.0)
        } else {
            1.0
        };

        let rms_eps = gguf
            .kv_f32("gemma3.attention.layer_norm_rms_epsilon")
            .unwrap_or(1e-6);
        let query_pre_attn_scalar = gguf
            .kv_f32("gemma3.attention.query_pre_attn_scalar")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(head_dim_k as f32);
        let attn_logit_softcapping = gguf
            .kv_f32("gemma3.attn_logit_softcapping")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(0.0);
        let final_logit_softcapping = gguf
            .kv_f32("gemma3.final_logit_softcapping")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(0.0);

        let context_length_train = gguf
            .kv_u32("gemma3.context_length")
            .map(|v| v as usize)
            .unwrap_or(32_768)
            .max(1);
        let max_context = requested_max_context.max(1).min(context_length_train);

        let embd_info = gguf
            .tensor_info("token_embd.weight")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `token_embd.weight`"))?;
        ensure!(
            embd_info.dims.len() == 2 && embd_info.dims[0] == n_embd as u64,
            "token_embd.weight shape {:?} does not match embedding_length {n_embd}",
            embd_info.dims
        );
        let vocab_size = usize::try_from(embd_info.dims[1]).context("vocab_size overflow")?;
        ensure!(vocab_size > 0, "token_embd.weight vocab_size must be > 0");

        Ok(Self {
            architecture: arch,
            model_name: gguf.kv_str("general.name").map(str::to_string),
            n_layers,
            n_embd,
            n_ff,
            n_head,
            n_head_kv,
            head_dim_k,
            head_dim_v,
            sliding_window,
            sliding_window_pattern,
            rope_dim,
            rope_freq_base_global,
            rope_freq_base_local,
            rope_scaling_factor,
            rms_eps,
            query_pre_attn_scalar,
            attn_logit_softcapping,
            final_logit_softcapping,
            context_length_train,
            max_context,
            vocab_size,
        })
    }
}

/// Generation options for [`NativeGemma3Engine::generate`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeGenOptions {
    /// Maximum number of new tokens to generate.
    pub max_tokens: usize,
    /// Sampling temperature (`<= 0.0` selects deterministic greedy argmax).
    pub temperature: f32,
    /// Top-K truncation (`0` disables top-k filtering).
    pub top_k: usize,
    /// Nucleus Top-P cumulative probability cutoff (`1.0` disables top-p filtering).
    pub top_p: f32,
    /// Deterministic PRNG seed used when `temperature > 0.0`.
    pub seed: u64,
    /// Whether control tokens (`token_type == 3`) are included in decoded text.
    pub include_special_tokens: bool,
    /// Optional additional stop token IDs beyond `eos_id` / `<eos>` / `<end_of_turn>`.
    pub stop_token_ids: Vec<u32>,
}

impl Default for NativeGenOptions {
    fn default() -> Self {
        Self {
            max_tokens: 64,
            temperature: 0.0,
            top_k: 40,
            top_p: 0.95,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        }
    }
}

/// Honest structured output and measured performance telemetry returned by
/// [`NativeGemma3Engine::generate`] and [`NativeGemma3Engine::generate_streaming`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeGenResult {
    pub text: String,
    pub token_ids: Vec<u32>,
    pub prompt_tokens: usize,
    pub prefill_ms: f64,
    pub decode_ms: f64,
    pub prompt_tps: f64,
    pub decode_tps: f64,
    pub engine_kind: EngineKind,
    pub cpu_isa: CpuIsa,
    pub kv_stats: KvCacheStats,
}

// ============================================================================
// Pre-validated zero-copy matrix descriptors & layer weights
// ============================================================================

#[derive(Debug, Clone)]
struct MatrixRef {
    range: Range<usize>,
    qtype: GgmlType,
    in_cols: usize,
    out_rows: usize,
    row_bytes: usize,
}

impl MatrixRef {
    fn resolve(
        gguf: &GgufModelFile,
        name: &str,
        expected_in_cols: usize,
        expected_out_rows: usize,
    ) -> Result<Self> {
        let (info, range) = gguf.tensor_range(name)?;
        ensure!(
            info.dims.len() == 2
                && info.dims[0] == expected_in_cols as u64
                && info.dims[1] == expected_out_rows as u64,
            "tensor `{name}` has dims {:?}, expected [{expected_in_cols}, {expected_out_rows}]",
            info.dims
        );
        let (block_elems, _) = info.qtype.block_geometry().ok_or_else(|| {
            anyhow::anyhow!(
                "tensor `{name}` has unsupported quant type {:?}",
                info.qtype
            )
        })?;
        ensure!(
            (expected_in_cols as u64).is_multiple_of(block_elems),
            "tensor `{name}` row width {expected_in_cols} is not divisible by {} block size {block_elems}",
            info.qtype.name()
        );
        let row_bytes = usize::try_from(
            info.qtype
                .tensor_bytes(expected_in_cols as u64)
                .ok_or_else(|| anyhow::anyhow!("tensor `{name}` row_bytes computation failed"))?,
        )
        .context("row_bytes overflow")?;
        let expected_total = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` total byte length overflow"))?;
        ensure!(
            range.len() == expected_total,
            "tensor `{name}` slice length {} != expected {expected_total}",
            range.len()
        );
        // Verify the kernel supports this quantization format upfront (fail closed at load time).
        ensure!(
            matches!(
                info.qtype,
                GgmlType::F32
                    | GgmlType::F16
                    | GgmlType::Bf16
                    | GgmlType::Q8_0
                    | GgmlType::Q4_0
                    | GgmlType::Q2_0
                    | GgmlType::Ptq1_0
                    | GgmlType::Q2K
                    | GgmlType::Q3K
                    | GgmlType::Q4K
                    | GgmlType::Q5K
                    | GgmlType::Q6K
                    | GgmlType::Iq4Nl
                    | GgmlType::Iq4Xs
                    | GgmlType::Iq3S
            ),
            "tensor `{name}` uses quantization type {} which is not supported by pure-Rust kernels",
            info.qtype.name()
        );
        Ok(Self {
            range,
            qtype: info.qtype,
            in_cols: expected_in_cols,
            out_rows: expected_out_rows,
            row_bytes,
        })
    }
}

fn load_norm_vector(gguf: &GgufModelFile, name: &str, expected_len: usize) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 1 && info.dims[0] == expected_len as u64,
        "norm tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing norm vector `{name}`"))?;
    Ok(out)
}

struct Gemma3LayerWeights {
    attn_norm: Vec<f32>,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_k_norm: Vec<f32>,
    attn_output: MatrixRef,
    post_attention_norm: Vec<f32>,
    ffn_norm: Vec<f32>,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
    post_ffw_norm: Vec<f32>,
}

// ============================================================================
// Persistent zero-dependency std::thread Matvec Worker Pool
// ============================================================================

#[derive(Clone, Copy)]
struct MatvecJob {
    w_ptr: usize,
    w_len: usize,
    x_ptr: usize,
    x_len: usize,
    act_q8_ptr: usize,
    out_ptr: usize,
    row_bytes: usize,
    qtype: GgmlType,
    isa: CpuIsa,
    total_rows: usize,
    num_chunks: usize,
}

struct PoolState {
    generation: u64,
    shutdown: bool,
    active_workers: usize,
    job: Option<MatvecJob>,
}

struct PoolShared {
    state: Mutex<PoolState>,
    work_cv: Condvar,
    done_cv: Condvar,
    had_error: AtomicBool,
}

struct WorkerFinishGuard<'a> {
    shared: &'a PoolShared,
}

impl Drop for WorkerFinishGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.active_workers = guard.active_workers.saturating_sub(1);
        if guard.active_workers == 0 {
            self.shared.done_cv.notify_one();
        }
    }
}

/// Compute row range `[start, end)` assigned to chunk `chunk_idx` out of `num_chunks`.
#[inline]
fn chunk_row_range(total_rows: usize, num_chunks: usize, chunk_idx: usize) -> (usize, usize) {
    let base = total_rows / num_chunks;
    let rem = total_rows % num_chunks;
    let start = chunk_idx * base + chunk_idx.min(rem);
    let len = base + usize::from(chunk_idx < rem);
    (start, start + len)
}

/// Execute one disjoint row chunk of a `MatvecJob`.
///
/// # Safety
/// Caller guarantees `w`, `x`, `act_q8`, and `out` remain live for the entire
/// job, `chunk_idx < job.num_chunks`, and each active thread runs a distinct
/// `chunk_idx` so output sub-slices never alias.
unsafe fn execute_matvec_chunk(job: MatvecJob, chunk_idx: usize) -> bool {
    let (start_row, end_row) = chunk_row_range(job.total_rows, job.num_chunks, chunk_idx);
    if start_row >= end_row {
        return true;
    }
    let w = std::slice::from_raw_parts(job.w_ptr as *const u8, job.w_len);
    let x = std::slice::from_raw_parts(job.x_ptr as *const f32, job.x_len);
    let act_q8 = &*(job.act_q8_ptr as *const Q8_0Activation);
    let out_chunk = std::slice::from_raw_parts_mut(
        (job.out_ptr as *mut f32).add(start_row),
        end_row - start_row,
    );

    for (local_i, slot) in out_chunk.iter_mut().enumerate() {
        let row = start_row + local_i;
        let row_off = row * job.row_bytes;
        let row_slice = &w[row_off..row_off + job.row_bytes];
        match vec_dot_row_q8_0(job.qtype, row_slice, x, act_q8, job.isa) {
            Ok(val) => *slot = val,
            Err(_) => return false,
        }
    }
    true
}

struct MatvecPool {
    num_threads: usize,
    shared: Arc<PoolShared>,
    workers: Vec<JoinHandle<()>>,
}

impl MatvecPool {
    fn new(num_threads: usize) -> Self {
        let num_threads = num_threads.max(1);
        let shared = Arc::new(PoolShared {
            state: Mutex::new(PoolState {
                generation: 0,
                shutdown: false,
                active_workers: 0,
                job: None,
            }),
            work_cv: Condvar::new(),
            done_cv: Condvar::new(),
            had_error: AtomicBool::new(false),
        });

        let mut workers = Vec::with_capacity(num_threads.saturating_sub(1));
        for worker_idx in 1..num_threads {
            let s = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("selfware-gemma3-w{worker_idx}"))
                .spawn(move || {
                    let mut seen_gen = 0u64;
                    loop {
                        let job = {
                            let mut guard =
                                s.state.lock().unwrap_or_else(|poison| poison.into_inner());
                            while guard.generation == seen_gen && !guard.shutdown {
                                guard = s
                                    .work_cv
                                    .wait(guard)
                                    .unwrap_or_else(|poison| poison.into_inner());
                            }
                            if guard.shutdown {
                                return;
                            }
                            seen_gen = guard.generation;
                            guard.job
                        };

                        let _finish = WorkerFinishGuard { shared: &s };
                        if let Some(j) = job {
                            // SAFETY: Caller waits on `done_cv` until all `WorkerFinishGuard`s drop.
                            let ok = unsafe { execute_matvec_chunk(j, worker_idx) };
                            if !ok {
                                s.had_error.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                })
                .expect("failed to spawn Gemma 3 matvec worker thread");
            workers.push(handle);
        }

        Self {
            num_threads,
            shared,
            workers,
        }
    }

    fn matvec(
        &self,
        raw_file: &[u8],
        mat: &MatrixRef,
        x: &[f32],
        act_q8: &mut Q8_0Activation,
        out: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        if uses_q8_0_activation(mat.qtype) {
            act_q8.quantize_into(x)?;
        }
        self.matvec_prequant(raw_file, mat, x, act_q8, out, isa)
    }

    fn matvec_prequant(
        &self,
        raw_file: &[u8],
        mat: &MatrixRef,
        x: &[f32],
        act_q8: &Q8_0Activation,
        out: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        ensure!(
            x.len() == mat.in_cols && out.len() == mat.out_rows,
            "matvec dimension mismatch: mat=[{}, {}], x={}, out={}",
            mat.in_cols,
            mat.out_rows,
            x.len(),
            out.len()
        );
        let w = &raw_file[mat.range.clone()];

        // Small projections run inline without thread wake overhead.
        let work_ops = mat.out_rows.saturating_mul(mat.in_cols);
        if self.num_threads <= 1 || mat.out_rows < 64 || work_ops < 262_144 {
            for (row, slot) in out.iter_mut().enumerate() {
                let row_off = row * mat.row_bytes;
                *slot = vec_dot_row_q8_0(
                    mat.qtype,
                    &w[row_off..row_off + mat.row_bytes],
                    x,
                    act_q8,
                    isa,
                )?;
            }
            return Ok(());
        }

        let n_workers = self.workers.len();
        self.shared.had_error.store(false, Ordering::Relaxed);
        let job = MatvecJob {
            w_ptr: w.as_ptr() as usize,
            w_len: w.len(),
            x_ptr: x.as_ptr() as usize,
            x_len: x.len(),
            act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
            out_ptr: out.as_mut_ptr() as usize,
            row_bytes: mat.row_bytes,
            qtype: mat.qtype,
            isa,
            total_rows: mat.out_rows,
            num_chunks: self.num_threads,
        };

        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.job = Some(job);
            guard.active_workers = n_workers;
            guard.generation = guard.generation.wrapping_add(1);
            self.shared.work_cv.notify_all();
        }

        // Calling thread computes chunk 0 concurrently with worker chunks 1..num_threads.
        // SAFETY: `w`, `x`, `act_q8`, and `out` remain live until all workers finish below.
        let main_ok = unsafe { execute_matvec_chunk(job, 0) };

        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            while guard.active_workers > 0 {
                guard = self
                    .shared
                    .done_cv
                    .wait(guard)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
            guard.job = None;
        }

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("matvec kernel error on {:?} matrix", mat.qtype);
        }
        Ok(())
    }
}

impl Drop for MatvecPool {
    fn drop(&mut self) {
        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.shutdown = true;
            self.shared.work_cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

// ============================================================================
// Reusable forward-pass scratch buffers
// ============================================================================

struct ScratchBuffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    act_q8: Q8_0Activation,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    attn_scores: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    proj: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    rope_cos_local: Vec<f32>,
    rope_sin_local: Vec<f32>,
    rope_cos_global: Vec<f32>,
    rope_sin_global: Vec<f32>,
    logits: Vec<f32>,
}

impl ScratchBuffers {
    fn new(cfg: &Gemma3Config, kv_scratch_len: usize) -> Self {
        let half_rope = cfg.rope_dim / 2;
        let head_scratch = kv_scratch_len.max(cfg.head_dim_k).max(cfg.head_dim_v);
        Self {
            x: vec![0.0f32; cfg.n_embd],
            normed: vec![0.0f32; cfg.n_embd],
            act_q8: Q8_0Activation::new(),
            q: vec![0.0f32; cfg.n_head * cfg.head_dim_k],
            k: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_k],
            v: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_v],
            attn_ctx: vec![0.0f32; cfg.n_head * cfg.head_dim_v],
            attn_scores: vec![0.0f32; cfg.max_context],
            kv_head_scratch: vec![0.0f32; head_scratch],
            proj: vec![0.0f32; cfg.n_embd],
            gate: vec![0.0f32; cfg.n_ff],
            up: vec![0.0f32; cfg.n_ff],
            rope_cos_local: vec![0.0f32; half_rope],
            rope_sin_local: vec![0.0f32; half_rope],
            rope_cos_global: vec![0.0f32; half_rope],
            rope_sin_global: vec![0.0f32; half_rope],
            logits: vec![0.0f32; cfg.vocab_size],
        }
    }
}

// ============================================================================
// Pure-Rust Gemma 3 Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process Gemma 3 neural inference engine (`EngineKind::InProcessRust`).
pub struct NativeGemma3Engine {
    gguf: GgufModelFile,
    model_id: String,
    config: Gemma3Config,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    layers: Vec<Gemma3LayerWeights>,
    kv_cache: KvCache,
    inv_freq_global: Vec<f64>,
    inv_freq_local: Vec<f64>,
    scratch: ScratchBuffers,
    pool: MatvecPool,
}

impl NativeGemma3Engine {
    /// Load and memory-map a Gemma 3 GGUF model from `path` with a lazily paged
    /// `Q8_0` quantized KV cache sized up to `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(KvPrecision::Q8_0))
    }

    /// Load and memory-map a Gemma 3 GGUF model from `path` with an explicit or
    /// hardware-adaptive (`None`) KV-cache precision and safe context budget.
    pub fn load_with_kv(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        let gguf = GgufModelFile::open(path)?;
        let mut engine = Self::from_gguf_with_kv(gguf, max_context, kv_precision)?;
        if engine.model_id == "gemma3" {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    engine.model_id = stem.to_string();
                }
            }
        }
        Ok(engine)
    }

    /// Build a [`NativeGemma3Engine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `Q8_0` quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        Self::from_gguf_with_kv(gguf, max_context, Some(KvPrecision::Q8_0))
    }

    /// Build a [`NativeGemma3Engine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`].
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`recommend_kv_precision`] to pick [`KvPrecision::Q8_0`] when plenty of
    /// RAM is available, step down to [`KvPrecision::RotatedQ4_0`] on tight
    /// low-end RAM, and cap `max_context` rather than allowing an OOM.
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        let mut config = Gemma3Config::from_gguf(&gguf, max_context)?;
        ensure!(
            config.head_dim_k == config.head_dim_v,
            "NativeGemma3Engine paged KvCache requires head_dim_k ({}) == head_dim_v ({})",
            config.head_dim_k,
            config.head_dim_v
        );
        let tokenizer = gguf.load_tokenizer()?;
        let cpu_isa = detect_cpu_isa();

        let token_embd =
            MatrixRef::resolve(&gguf, "token_embd.weight", config.n_embd, config.vocab_size)?;
        let output_weight = if gguf.has_tensor("output.weight") {
            MatrixRef::resolve(&gguf, "output.weight", config.n_embd, config.vocab_size)?
        } else {
            token_embd.clone()
        };
        let output_norm = load_norm_vector(&gguf, "output_norm.weight", config.n_embd)?;

        let q_out = config.n_head * config.head_dim_k;
        let k_out = config.n_head_kv * config.head_dim_k;
        let v_out = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;

        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let attn_norm =
                load_norm_vector(&gguf, &format!("blk.{l}.attn_norm.weight"), config.n_embd)?;
            let attn_q = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_q.weight"),
                config.n_embd,
                q_out,
            )?;
            let attn_k = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_k.weight"),
                config.n_embd,
                k_out,
            )?;
            let attn_v = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_v.weight"),
                config.n_embd,
                v_out,
            )?;
            let attn_q_norm = load_norm_vector(
                &gguf,
                &format!("blk.{l}.attn_q_norm.weight"),
                config.head_dim_k,
            )?;
            let attn_k_norm = load_norm_vector(
                &gguf,
                &format!("blk.{l}.attn_k_norm.weight"),
                config.head_dim_k,
            )?;
            let attn_output = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_output.weight"),
                o_in,
                config.n_embd,
            )?;
            let post_attention_norm = load_norm_vector(
                &gguf,
                &format!("blk.{l}.post_attention_norm.weight"),
                config.n_embd,
            )?;
            let ffn_norm =
                load_norm_vector(&gguf, &format!("blk.{l}.ffn_norm.weight"), config.n_embd)?;
            let ffn_gate = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_gate.weight"),
                config.n_embd,
                config.n_ff,
            )?;
            let ffn_up = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_up.weight"),
                config.n_embd,
                config.n_ff,
            )?;
            let ffn_down = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_down.weight"),
                config.n_ff,
                config.n_embd,
            )?;
            let post_ffw_norm = load_norm_vector(
                &gguf,
                &format!("blk.{l}.post_ffw_norm.weight"),
                config.n_embd,
            )?;

            layers.push(Gemma3LayerWeights {
                attn_norm,
                attn_q,
                attn_k,
                attn_v,
                attn_q_norm,
                attn_k_norm,
                attn_output,
                post_attention_norm,
                ffn_norm,
                ffn_gate,
                ffn_up,
                ffn_down,
                post_ffw_norm,
            });

            if config.is_global_layer(l) {
                layer_specs.push(KvLayerSpec::full_attention(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                ));
            } else {
                layer_specs.push(KvLayerSpec::sliding_window(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                    config.sliding_window,
                ));
            }
        }

        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => (explicit, config.max_context),
            None => {
                let hw = probe_hardware();
                let avail_mb = if hw.ram_available_measured && hw.ram_available_mb > 0 {
                    hw.ram_available_mb
                } else if hw.ram_total_mb > 0 {
                    hw.ram_total_mb / 2
                } else {
                    4096
                };
                let weight_bytes = gguf.file_len() as u64;
                let plan = recommend_kv_precision(
                    avail_mb,
                    weight_bytes,
                    &layer_specs,
                    config.max_context,
                );
                ensure!(
                    plan.fits_in_ram && plan.effective_context > 0,
                    "insufficient RAM to safely initialize KV cache: {}",
                    plan.reason
                );
                let precision = match plan.recommended_precision {
                    // Default to Q8_0 when plenty of RAM is available; step down to
                    // RotatedQ4_0 when host RAM is constrained.
                    KvPrecision::F16 | KvPrecision::Q8_0 | KvPrecision::F32 => KvPrecision::Q8_0,
                    KvPrecision::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
                };
                (precision, plan.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base_g = f64::from(config.rope_freq_base_global);
        let base_l = f64::from(config.rope_freq_base_local);
        let scale_g = 1.0 / f64::from(config.rope_scaling_factor);

        let inv_freq_global: Vec<f64> = (0..half_rope)
            .map(|i| scale_g * base_g.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();
        let inv_freq_local: Vec<f64> = (0..half_rope)
            .map(|i| base_l.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();

        let num_threads = resolve_native_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len());
        let pool = MatvecPool::new(num_threads);
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("gemma3")
            .to_string();

        Ok(Self {
            gguf,
            model_id,
            config,
            tokenizer,
            cpu_isa,
            token_embd,
            output_weight,
            output_norm,
            layers,
            kv_cache,
            inv_freq_global,
            inv_freq_local,
            scratch,
            pool,
        })
    }

    pub fn config(&self) -> &Gemma3Config {
        &self.config
    }

    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Model display/catalog identifier parsed from `general.name` (or file stem).
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Active maximum context window in tokens for this engine instance.
    pub fn max_context(&self) -> usize {
        self.config.max_context
    }

    /// Measured runtime telemetry for the paged, quantized KV cache.
    pub fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    /// Total heap bytes currently allocated for KV-cache pages across all layers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_cache.stats().allocated_bytes
    }

    /// Clear all KV-cache state and reclaim allocated pages back to the allocator.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
    }

    /// Clear all KV caches before starting a fresh sequence (alias for [`Self::reset_kv`]).
    pub fn reset_kv_cache(&mut self) {
        self.reset_kv();
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    fn forward_step(&mut self, token_id: u32, pos: usize, compute_logits: bool) -> Result<()> {
        let tok_idx = token_id as usize;
        ensure!(
            tok_idx < self.config.vocab_size,
            "token_id {token_id} out of range for vocab_size {}",
            self.config.vocab_size
        );
        ensure!(
            pos < self.config.max_context,
            "sequence position {pos} reached max_context {}",
            self.config.max_context
        );

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let gqa_group = n_head / n_head_kv;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let isa = self.cpu_isa;

        // 1. Token embedding lookup + Gemma 3 sqrt(n_embd) scaling.
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        let emb_scale = (n_embd as f32).sqrt();
        for v in &mut self.scratch.x {
            *v *= emb_scale;
        }

        // Precompute RoPE cos/sin once per token for both local SWA and global layers.
        let pos_f = pos as f64;
        for (i, &inv_f) in self.inv_freq_local.iter().enumerate() {
            let (s, c) = (pos_f * inv_f).sin_cos();
            self.scratch.rope_sin_local[i] = s as f32;
            self.scratch.rope_cos_local[i] = c as f32;
        }
        for (i, &inv_f) in self.inv_freq_global.iter().enumerate() {
            let (s, c) = (pos_f * inv_f).sin_cos();
            self.scratch.rope_sin_global[i] = s as f32;
            self.scratch.rope_cos_global[i] = c as f32;
        }

        // 2. Transformer blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];
            let is_global = self.config.is_global_layer(l);

            // 2a. Pre-attention RMSNorm + Q/K/V projections (quantize `normed` once for Q/K/V).
            rms_norm_into(
                &self.scratch.x,
                &layer.attn_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            if uses_q8_0_activation(layer.attn_q.qtype)
                || uses_q8_0_activation(layer.attn_k.qtype)
                || uses_q8_0_activation(layer.attn_v.qtype)
            {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            self.pool.matvec_prequant(
                raw_file,
                &layer.attn_q,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.q,
                isa,
            )?;
            self.pool.matvec_prequant(
                raw_file,
                &layer.attn_k,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.k,
                isa,
            )?;
            self.pool.matvec_prequant(
                raw_file,
                &layer.attn_v,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.v,
                isa,
            )?;

            // 2b. Per-head Q/K RMSNorm + NeoX half-split RoPE.
            let (rope_cos, rope_sin) = if is_global {
                (
                    &self.scratch.rope_cos_global[..],
                    &self.scratch.rope_sin_global[..],
                )
            } else {
                (
                    &self.scratch.rope_cos_local[..],
                    &self.scratch.rope_sin_local[..],
                )
            };

            for h in 0..n_head {
                let qh = &mut self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                apply_rope_neox_inplace(qh, rope_cos, rope_sin);
            }
            for kh in 0..n_head_kv {
                let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
            }

            // 2c. Append (K, V) into paged quantized KV cache and compute causal
            // (full or SWA) GQA attention with zero per-token heap allocations.
            self.kv_cache
                .append_kv(l, pos, &self.scratch.k, &self.scratch.v)?;

            let valid_range = self.kv_cache.valid_range(l, pos + 1);
            let kv_len = valid_range.len();
            let kv_layer = self.kv_cache.attention_layer(l)?;

            for h in 0..n_head {
                let kv_h = h / gqa_group;
                let q_head = &self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                let scores = &mut self.scratch.attn_scores[..kv_len];

                let mut max_score = f32::NEG_INFINITY;
                for (idx, t) in valid_range.clone().enumerate() {
                    let dot = kv_layer.dot_q_k_head(
                        t,
                        kv_h,
                        q_head,
                        &mut self.scratch.kv_head_scratch,
                        isa,
                    )?;
                    let mut s = dot * attn_scale;
                    if attn_cap > 0.0 {
                        s = attn_cap * (s / attn_cap).tanh();
                    }
                    scores[idx] = s;
                    if s > max_score {
                        max_score = s;
                    }
                }

                let mut exp_sum = 0.0f32;
                for s in scores.iter_mut() {
                    let e = (*s - max_score).exp();
                    *s = e;
                    exp_sum += e;
                }
                let inv_sum = 1.0 / exp_sum;
                for s in scores.iter_mut() {
                    *s *= inv_sum;
                }

                let out_head = &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                out_head.fill(0.0);
                for (idx, t) in valid_range.clone().enumerate() {
                    let weight = scores[idx];
                    kv_layer.axpy_v_head(
                        t,
                        kv_h,
                        weight,
                        out_head,
                        &mut self.scratch.kv_head_scratch,
                    )?;
                }
            }

            // 2d. Output projection + post-attention RMSNorm + residual add.
            self.pool.matvec(
                raw_file,
                &layer.attn_output,
                &self.scratch.attn_ctx,
                &mut self.scratch.act_q8,
                &mut self.scratch.proj,
                isa,
            )?;
            rms_norm_into(
                &self.scratch.proj,
                &layer.post_attention_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.normed.iter()) {
                *dst += delta;
            }

            // 2e. Pre-FFN RMSNorm + GEGLU FFN (quantize `normed` once for gate/up) + post-FFN RMSNorm + residual add.
            rms_norm_into(
                &self.scratch.x,
                &layer.ffn_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            if uses_q8_0_activation(layer.ffn_gate.qtype)
                || uses_q8_0_activation(layer.ffn_up.qtype)
            {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            self.pool.matvec_prequant(
                raw_file,
                &layer.ffn_gate,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.gate,
                isa,
            )?;
            self.pool.matvec_prequant(
                raw_file,
                &layer.ffn_up,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.up,
                isa,
            )?;
            for (g, &u) in self.scratch.gate.iter_mut().zip(self.scratch.up.iter()) {
                *g = gelu_tanh(*g) * u;
            }
            self.pool.matvec(
                raw_file,
                &layer.ffn_down,
                &self.scratch.gate,
                &mut self.scratch.act_q8,
                &mut self.scratch.proj,
                isa,
            )?;
            rms_norm_into(
                &self.scratch.proj,
                &layer.post_ffw_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.normed.iter()) {
                *dst += delta;
            }
        }

        // 3. Final RMSNorm + tied vocabulary projection (skipped on non-final prefill tokens).
        if compute_logits {
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            self.pool.matvec(
                raw_file,
                &self.output_weight,
                &self.scratch.normed,
                &mut self.scratch.act_q8,
                &mut self.scratch.logits,
                isa,
            )?;
            if self.config.final_logit_softcapping > 0.0 {
                let cap = self.config.final_logit_softcapping;
                for l in &mut self.scratch.logits {
                    *l = cap * (*l / cap).tanh();
                }
            }
        }

        Ok(())
    }

    /// Encode `prompt`, run prefill + autoregressive decoding up to
    /// `opts.max_tokens`, and return decoded text + exact measured telemetry.
    pub fn generate(&mut self, prompt: &str, opts: &NativeGenOptions) -> Result<NativeGenResult> {
        self.generate_streaming(prompt, opts, |_| true)
    }

    /// Encode `prompt`, run prefill + autoregressive decoding up to
    /// `opts.max_tokens`, streaming each newly decoded UTF-8 piece to
    /// `on_token`.
    ///
    /// Stops generation cleanly without error if `on_token` returns `false`.
    pub fn generate_streaming<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
    ) -> Result<NativeGenResult>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner(prompt, opts, on_token)
            .map(|(res, _)| res)
    }

    fn generate_streaming_inner<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        mut on_token: F,
    ) -> Result<(NativeGenResult, &'static str)>
    where
        F: FnMut(&str) -> bool,
    {
        self.reset_kv();
        let prompt_ids = self.tokenizer.encode(prompt);
        ensure!(!prompt_ids.is_empty(), "prompt encoded to zero tokens");
        ensure!(
            prompt_ids.len() <= self.config.max_context,
            "prompt length {} exceeds engine max_context {}",
            prompt_ids.len(),
            self.config.max_context
        );

        let prompt_tokens = prompt_ids.len();
        let mut rng = SplitMix64::new(opts.seed);

        // Prefill phase: skip expensive vocabulary logits until the final prompt token.
        let prefill_start = Instant::now();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            let is_last = pos + 1 == prompt_tokens;
            self.forward_step(tok, pos, is_last)?;
        }
        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prompt_tps = if prefill_ms > 0.0 {
            (prompt_tokens as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(opts.max_tokens);
        if opts.max_tokens == 0 {
            let kv_stats = self.kv_cache.stats();
            return Ok((
                NativeGenResult {
                    text: String::new(),
                    token_ids: generated_ids,
                    prompt_tokens,
                    prefill_ms,
                    decode_ms: 0.0,
                    prompt_tps,
                    decode_tps: 0.0,
                    engine_kind: EngineKind::InProcessRust,
                    cpu_isa: self.cpu_isa,
                    kv_stats,
                },
                "length",
            ));
        }

        let is_stop_token = |id: u32, tok: &GgufTokenizer, extra: &[u32]| -> bool {
            tok.is_eog(id) || extra.contains(&id)
        };

        let mut next_tok = sample_logits(&self.scratch.logits, opts, &mut rng);
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(opts.max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut callback_stopped = false;
        let mut hit_stop_token = false;

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        while generated_ids.len() < opts.max_tokens {
            if is_stop_token(next_tok, &self.tokenizer, &opts.stop_token_ids) {
                hit_stop_token = true;
                break;
            }
            generated_ids.push(next_tok);
            self.tokenizer.decode_token_bytes(
                next_tok,
                opts.include_special_tokens,
                &mut decoded_bytes,
            );
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, &mut on_token) {
                callback_stopped = true;
                break;
            }
            if generated_ids.len() >= opts.max_tokens || pos >= self.config.max_context {
                break;
            }
            self.forward_step(next_tok, pos, true)?;
            decode_steps += 1;
            pos += 1;
            next_tok = sample_logits(&self.scratch.logits, opts, &mut rng);
        }

        if !callback_stopped
            && emitted_bytes < decoded_bytes.len()
            && !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, &mut on_token)
        {
            callback_stopped = true;
        }

        let finish_reason = if callback_stopped {
            "cancelled"
        } else if hit_stop_token {
            "stop"
        } else {
            "length"
        };

        let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
        let decode_tps = if decode_steps > 0 && decode_ms > 0.0 {
            (decode_steps as f64) / (decode_ms / 1000.0)
        } else {
            0.0
        };

        let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
        let kv_stats = self.kv_cache.stats();

        Ok((
            NativeGenResult {
                text,
                token_ids: generated_ids,
                prompt_tokens,
                prefill_ms,
                decode_ms,
                prompt_tps,
                decode_tps,
                engine_kind: EngineKind::InProcessRust,
                cpu_isa: self.cpu_isa,
                kv_stats,
            },
            finish_reason,
        ))
    }
}

impl NativeCausalModel for NativeGemma3Engine {
    fn model_id(&self) -> &str {
        self.model_id()
    }

    fn architecture(&self) -> &str {
        "gemma3"
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa()
    }

    fn max_context(&self) -> usize {
        self.max_context()
    }

    fn kv_stats(&self) -> KvCacheStats {
        self.kv_stats()
    }

    fn format_chat_prompt(&self, messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
        format_chat_prompt_for_arch("gemma3", messages, tools)
    }

    fn generate_streaming(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<NativeStreamResult> {
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let (res, finish_reason) = self.generate_streaming_inner(prompt, &opts, on_piece)?;
        Ok(NativeStreamResult {
            text: res.text,
            token_ids: res.token_ids,
            prompt_tokens: res.prompt_tokens,
            prefill_ms: res.prefill_ms,
            decode_ms: res.decode_ms,
            prompt_tps: res.prompt_tps,
            decode_tps: res.decode_tps,
            finish_reason: finish_reason.to_string(),
            kv_stats: res.kv_stats,
        })
    }

    fn reset_kv(&mut self) {
        self.reset_kv();
    }
}

fn emit_utf8_chunks<F>(
    raw_bytes: &[u8],
    emitted: &mut usize,
    flush_incomplete: bool,
    on_token: &mut F,
) -> bool
where
    F: FnMut(&str) -> bool,
{
    while *emitted < raw_bytes.len() {
        let pending = &raw_bytes[*emitted..];
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                *emitted = raw_bytes.len();
                if !valid.is_empty() && !on_token(valid) {
                    return false;
                }
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    let valid = std::str::from_utf8(&pending[..valid_len])
                        .expect("valid UTF-8 prefix from Utf8Error::valid_up_to");
                    *emitted += valid_len;
                    if !on_token(valid) {
                        return false;
                    }
                }
                match err.error_len() {
                    Some(bad_len) => {
                        *emitted += bad_len;
                        if !on_token("\u{FFFD}") {
                            return false;
                        }
                    }
                    None => {
                        if flush_incomplete {
                            *emitted = raw_bytes.len();
                            if !on_token("\u{FFFD}") {
                                return false;
                            }
                        }
                        break;
                    }
                }
            }
        }
    }
    true
}

// ============================================================================
// Pure-Rust Gemma 3 math primitives & deterministic sampling
// ============================================================================

fn resolve_native_thread_count(cfg: &Gemma3Config) -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_NATIVE_THREADS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n.clamp(1, 32);
        }
    }
    // Tiny synthetic models run fastest single-threaded without spawning workers.
    if cfg.vocab_size < 1024 && cfg.n_embd < 128 {
        return 1;
    }
    thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 12)
}

#[inline]
fn rms_norm_into(x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) {
    let mut sum_sq = 0.0f64;
    for &v in x {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for ((dst, &val), &w) in out.iter_mut().zip(x.iter()).zip(weight.iter()) {
        *dst = val * inv_rms * w;
    }
}

#[inline]
fn rms_norm_inplace(x: &mut [f32], weight: &[f32], eps: f32) {
    let mut sum_sq = 0.0f64;
    for &v in x.iter() {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for (val, &w) in x.iter_mut().zip(weight.iter()) {
        *val = *val * inv_rms * w;
    }
}

/// Apply NeoX / half-split RoPE (`GGML_ROPE_TYPE_NEOX`) in-place to a single
/// head vector, rotating pairs `(i, i + half)` for `i in 0..cos.len()`.
#[inline]
fn apply_rope_neox_inplace(head: &mut [f32], cos: &[f32], sin: &[f32]) {
    let half = cos.len();
    let (lo, hi) = head.split_at_mut(half);
    for (((x0, x1), &c), &s) in lo
        .iter_mut()
        .zip(hi[..half].iter_mut())
        .zip(cos.iter())
        .zip(sin.iter())
    {
        let a = *x0;
        let b = *x1;
        *x0 = a * c - b * s;
        *x1 = a * s + b * c;
    }
}

/// Exact tanh-approximation GELU matching `ggml_gelu` / Gemma 3 GEGLU.
#[inline]
fn gelu_tanh(x: f32) -> f32 {
    const SQRT_2_OVER_PI: f32 = 0.797_884_6;
    const GELU_COEF_A: f32 = 0.044_715;
    0.5 * x * (1.0 + (SQRT_2_OVER_PI * x * (1.0 + GELU_COEF_A * x * x)).tanh())
}

/// Deterministic 64-bit SplitMix64 PRNG (zero external dependencies, bit-identical
/// across platforms).
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform float in `[0.0, 1.0)`.
    #[inline]
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
    }
}

fn sample_logits(logits: &[f32], opts: &NativeGenOptions, rng: &mut SplitMix64) -> u32 {
    if opts.temperature <= 0.0 || !opts.temperature.is_finite() {
        let mut best_id = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for (idx, &val) in logits.iter().enumerate() {
            if val > best_val {
                best_val = val;
                best_id = idx;
            }
        }
        return best_id as u32;
    }

    let inv_temp = 1.0 / opts.temperature;
    let mut candidates: Vec<(usize, f32)> = logits
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| {
            if v.is_finite() {
                Some((i, v * inv_temp))
            } else {
                None
            }
        })
        .collect();
    if candidates.is_empty() {
        return 0;
    }

    let k = if opts.top_k > 0 && opts.top_k < candidates.len() {
        opts.top_k
    } else {
        candidates.len()
    };
    if k < candidates.len() {
        candidates.select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
        candidates.truncate(k);
    }
    candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));

    let max_l = candidates[0].1;
    let mut prob_sum = 0.0f32;
    for (_, score) in &mut candidates {
        let p = (*score - max_l).exp();
        *score = p;
        prob_sum += p;
    }
    if prob_sum <= 0.0 || !prob_sum.is_finite() {
        return candidates[0].0 as u32;
    }

    let inv_sum = 1.0 / prob_sum;
    for (_, p) in &mut candidates {
        *p *= inv_sum;
    }

    let top_p = opts.top_p.clamp(1e-6, 1.0);
    if top_p < 1.0 {
        let mut cum = 0.0f32;
        let mut keep = 1usize;
        for (idx, &(_, p)) in candidates.iter().enumerate() {
            cum += p;
            keep = idx + 1;
            if cum >= top_p {
                break;
            }
        }
        candidates.truncate(keep);
        let renorm: f32 = candidates.iter().map(|&(_, p)| p).sum();
        if renorm > 0.0 {
            let inv_r = 1.0 / renorm;
            for (_, p) in &mut candidates {
                *p *= inv_r;
            }
        }
    }

    let r = rng.next_f32();
    let mut acc = 0.0f32;
    for &(id, p) in &candidates {
        acc += p;
        if r < acc {
            return id as u32;
        }
    }
    candidates.last().map_or(0, |&(id, _)| id as u32)
}
