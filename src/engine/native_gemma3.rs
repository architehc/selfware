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

use super::compute_backend::{
    AmdWeightBacking, ComputeBackendKind, ComputeDevicePreference, GpuComputeExecutor, GpuMatvecJob,
};
use super::gguf_loader::{GgufModelFile, GgufTokenizer};
use super::gguf_preflight::GgmlType;
use super::gpu_metal::{MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, matvec_batch_q8_0, uses_q8_0_activation, vec_dot_row_q8_0, Q8_0Activation,
};
use super::kv_cache::{
    resolve_auto_kv_plan, KvCache, KvCacheStats, KvLayerSpec, KvPrecision, KvPrefixCheckpoint,
};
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

    #[inline]
    fn ops(&self) -> usize {
        self.in_cols.saturating_mul(self.out_rows)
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
// Lazy Reusable Multi-Token Prefill Scratch Buffers
// ============================================================================

/// Default CPU micro-batch size for multi-token prompt prefill via
/// [`matvec_batch_q8_0`].
const CPU_PREFILL_BATCH_SIZE: usize = 8;

/// Default Apple Metal micro-batch size for multi-token prompt prefill via
/// [`MetalComputeBackend::matvec_quant_multi_token`] /
/// `MetalBatchEncoder::encode_matvec_multi_token`.
const METAL_PREFILL_BATCH_SIZE: usize = 16;

struct PrefillBatchScratch {
    batch_cap: usize,
    xs: Vec<f32>,
    normed: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    proj: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    rope_cos_local: Vec<f32>,
    rope_sin_local: Vec<f32>,
    rope_cos_global: Vec<f32>,
    rope_sin_global: Vec<f32>,
}

impl PrefillBatchScratch {
    fn new() -> Self {
        Self {
            batch_cap: 0,
            xs: Vec::new(),
            normed: Vec::new(),
            q: Vec::new(),
            k: Vec::new(),
            v: Vec::new(),
            attn_ctx: Vec::new(),
            proj: Vec::new(),
            gate: Vec::new(),
            up: Vec::new(),
            rope_cos_local: Vec::new(),
            rope_sin_local: Vec::new(),
            rope_cos_global: Vec::new(),
            rope_sin_global: Vec::new(),
        }
    }

    fn ensure_capacity(&mut self, cfg: &Gemma3Config, batch: usize) {
        if batch <= self.batch_cap {
            return;
        }
        let half_rope = cfg.rope_dim / 2;
        self.xs.resize(batch * cfg.n_embd, 0.0);
        self.normed.resize(batch * cfg.n_embd, 0.0);
        self.q.resize(batch * cfg.n_head * cfg.head_dim_k, 0.0);
        self.k.resize(batch * cfg.n_head_kv * cfg.head_dim_k, 0.0);
        self.v.resize(batch * cfg.n_head_kv * cfg.head_dim_v, 0.0);
        self.attn_ctx
            .resize(batch * cfg.n_head * cfg.head_dim_v, 0.0);
        self.proj.resize(batch * cfg.n_embd, 0.0);
        self.gate.resize(batch * cfg.n_ff, 0.0);
        self.up.resize(batch * cfg.n_ff, 0.0);
        self.rope_cos_local.resize(batch * half_rope, 0.0);
        self.rope_sin_local.resize(batch * half_rope, 0.0);
        self.rope_cos_global.resize(batch * half_rope, 0.0);
        self.rope_sin_global.resize(batch * half_rope, 0.0);
        self.batch_cap = batch;
    }
}

// ============================================================================
// Unified Multi-GPU Dispatch & Apple Metal Shared Scratch Buffers
// ============================================================================

/// Default minimum matvec operation count (`sum(in_cols * out_rows)`) before
/// dispatching a single or fused batch onto GPU instead of CPU SIMD.
///
/// Empirically tuned on Apple M2 Max (`FunctionGemma 270M Q6_K_XL` and larger
/// Gemma 3 models): keeps tiny per-layer projections (`<2M` ops, e.g. 270M
/// Q/K/V and `attn_output`) on low-latency CPU SIMD while offloading the fused
/// GEGLU FFN (`3.93M` ops) and 170 MiB `output_weight` LM head (`167.8M` ops)
/// — plus all projections on 1B–27B Gemma 3 — onto GPU compute.
const DEFAULT_METAL_MIN_BATCH_OPS: usize = 2_000_000;

/// Reusable shared-memory activation staging buffers for Apple Metal GPU
/// execution (single-token decode and multi-token batched prompt prefill).
///
/// # Drop Order Soundness
/// Declared **before** `gpu: Option<GpuComputeExecutor>` in
/// [`NativeGemma3Engine`] so every `MTLBuffer` is released before
/// `MetalComputeBackend` tears down `MTLCommandQueue` and `MTLDevice`.
struct MetalScratchBuffers {
    x_buf: MetalBuffer,
    q_buf: MetalBuffer,
    k_buf: MetalBuffer,
    v_buf: MetalBuffer,
    gate_buf: MetalBuffer,
    up_buf: MetalBuffer,
    ffn_act_buf: MetalBuffer,
    out_buf: MetalBuffer,
    logits_buf: MetalBuffer,
    batch_cap: usize,
    max_x: usize,
    q_len: usize,
    k_len: usize,
    v_len: usize,
    n_ff: usize,
    n_embd: usize,
}

impl MetalScratchBuffers {
    fn new(backend: &MetalComputeBackend, config: &Gemma3Config) -> Result<Self> {
        let q_len = config.n_head * config.head_dim_k;
        let k_len = config.n_head_kv * config.head_dim_k;
        let v_len = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;
        let max_x = config.n_embd.max(o_in);
        let x_buf = backend.alloc_shared_f32(max_x)?;
        let q_buf = backend.alloc_shared_f32(q_len)?;
        let k_buf = backend.alloc_shared_f32(k_len)?;
        let v_buf = backend.alloc_shared_f32(v_len)?;
        let gate_buf = backend.alloc_shared_f32(config.n_ff)?;
        let up_buf = backend.alloc_shared_f32(config.n_ff)?;
        let ffn_act_buf = backend.alloc_shared_f32(config.n_ff)?;
        let out_buf = backend.alloc_shared_f32(config.n_embd)?;
        let logits_buf = backend.alloc_shared_f32(config.vocab_size)?;
        Ok(Self {
            x_buf,
            q_buf,
            k_buf,
            v_buf,
            gate_buf,
            up_buf,
            ffn_act_buf,
            out_buf,
            logits_buf,
            batch_cap: 1,
            max_x,
            q_len,
            k_len,
            v_len,
            n_ff: config.n_ff,
            n_embd: config.n_embd,
        })
    }

    /// Atomically grow shared staging buffers to hold up to `required_batch`
    /// tokens concurrently for multi-token prefill GEMM.
    fn ensure_batch_cap(
        &mut self,
        backend: &MetalComputeBackend,
        required_batch: usize,
    ) -> Result<()> {
        if required_batch <= self.batch_cap {
            return Ok(());
        }
        let x_buf = backend.alloc_shared_f32(required_batch * self.max_x)?;
        let q_buf = backend.alloc_shared_f32(required_batch * self.q_len)?;
        let k_buf = backend.alloc_shared_f32(required_batch * self.k_len)?;
        let v_buf = backend.alloc_shared_f32(required_batch * self.v_len)?;
        let gate_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let up_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let ffn_act_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let out_buf = backend.alloc_shared_f32(required_batch * self.n_embd)?;
        self.x_buf = x_buf;
        self.q_buf = q_buf;
        self.k_buf = k_buf;
        self.v_buf = v_buf;
        self.gate_buf = gate_buf;
        self.up_buf = up_buf;
        self.ffn_act_buf = ffn_act_buf;
        self.out_buf = out_buf;
        self.batch_cap = required_batch;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_qkv(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        q_out: &mut [f32],
        k_out: &mut [f32],
        v_out: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            &layer.attn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_quant(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            &self.x_buf,
            0,
            &self.q_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            &self.x_buf,
            0,
            &self.k_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            &self.x_buf,
            0,
            &self.v_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        q_out.copy_from_slice(&self.q_buf.as_slice::<f32>()?[..q_out.len()]);
        k_out.copy_from_slice(&self.k_buf.as_slice::<f32>()?[..k_out.len()]);
        v_out.copy_from_slice(&self.v_buf.as_slice::<f32>()?[..v_out.len()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_qkv_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed_b: &[f32],
        layer: &Gemma3LayerWeights,
        q_b: &mut [f32],
        k_b: &mut [f32],
        v_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.attn_q.in_cols;
        self.x_buf.as_mut_slice::<f32>()?[..x_elems].copy_from_slice(&normed_b[..x_elems]);
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.q_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.k_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.v_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        let q_elems = batch_size * layer.attn_q.out_rows;
        let k_elems = batch_size * layer.attn_k.out_rows;
        let v_elems = batch_size * layer.attn_v.out_rows;
        q_b[..q_elems].copy_from_slice(&self.q_buf.as_slice::<f32>()?[..q_elems]);
        k_b[..k_elems].copy_from_slice(&self.k_buf.as_slice::<f32>()?[..k_elems]);
        v_b[..v_elems].copy_from_slice(&self.v_buf.as_slice::<f32>()?[..v_elems]);
        Ok(())
    }

    fn matvec_attn_output(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        attn_ctx: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        out_normed: &mut [f32],
    ) -> Result<()> {
        let o_in = attn_ctx.len();
        self.x_buf.as_mut_slice::<f32>()?[..o_in].copy_from_slice(attn_ctx);
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            layer.attn_output.qtype,
            weights,
            layer.attn_output.range.start,
            layer.attn_output.out_rows,
            layer.attn_output.in_cols,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        rms_norm_into(
            &self.out_buf.as_slice::<f32>()?[..layer.attn_output.out_rows],
            &layer.post_attention_norm,
            rms_eps,
            out_normed,
        );
        Ok(())
    }

    fn matvec_attn_output_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        attn_ctx_b: &[f32],
        layer: &Gemma3LayerWeights,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let o_elems = batch_size * layer.attn_output.in_cols;
        let out_elems = batch_size * layer.attn_output.out_rows;
        self.x_buf.as_mut_slice::<f32>()?[..o_elems].copy_from_slice(&attn_ctx_b[..o_elems]);
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_multi_token(
            layer.attn_output.qtype,
            weights,
            layer.attn_output.range.start,
            layer.attn_output.out_rows,
            layer.attn_output.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&self.out_buf.as_slice::<f32>()?[..out_elems]);
        Ok(())
    }

    /// Execute the entire single-token GEGLU FFN (`[ffn_gate, ffn_up]`
    /// concurrently -> `geglu_mul` -> `ffn_down`) inside ONE Metal command
    /// buffer with zero intermediate CPU-GPU copies.
    fn fused_geglu_ffn(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        out_normed: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        let n_ff = layer.ffn_gate.out_rows;
        rms_norm_into(
            x,
            &layer.ffn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_quant(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            layer.ffn_gate.out_rows,
            layer.ffn_gate.in_cols,
            &self.x_buf,
            0,
            &self.gate_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            layer.ffn_up.out_rows,
            layer.ffn_up.in_cols,
            &self.x_buf,
            0,
            &self.up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_geglu_mul(
            &self.gate_buf,
            0,
            &self.up_buf,
            0,
            &self.ffn_act_buf,
            0,
            n_ff,
        )?;
        enc.memory_barrier()?;
        enc.encode_matvec_quant(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            layer.ffn_down.out_rows,
            layer.ffn_down.in_cols,
            &self.ffn_act_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        rms_norm_into(
            &self.out_buf.as_slice::<f32>()?[..layer.ffn_down.out_rows],
            &layer.post_ffw_norm,
            rms_eps,
            out_normed,
        );
        Ok(())
    }

    /// Execute the entire multi-token batched GEGLU FFN across `batch_size`
    /// prompt tokens inside ONE Metal command buffer.
    fn fused_geglu_ffn_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed_b: &[f32],
        layer: &Gemma3LayerWeights,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.ffn_gate.in_cols;
        let ffn_elems = batch_size * layer.ffn_gate.out_rows;
        let out_elems = batch_size * layer.ffn_down.out_rows;
        self.x_buf.as_mut_slice::<f32>()?[..x_elems].copy_from_slice(&normed_b[..x_elems]);
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            layer.ffn_gate.out_rows,
            layer.ffn_gate.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.gate_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            layer.ffn_up.out_rows,
            layer.ffn_up.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_geglu_mul(
            &self.gate_buf,
            0,
            &self.up_buf,
            0,
            &self.ffn_act_buf,
            0,
            ffn_elems,
        )?;
        enc.memory_barrier()?;
        enc.encode_matvec_multi_token(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            layer.ffn_down.out_rows,
            layer.ffn_down.in_cols,
            batch_size,
            &self.ffn_act_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&self.out_buf.as_slice::<f32>()?[..out_elems]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_logits(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        output_norm: &[f32],
        rms_eps: f32,
        output_weight: &MatrixRef,
        logits: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            output_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            output_weight.qtype,
            weights,
            output_weight.range.start,
            output_weight.out_rows,
            output_weight.in_cols,
            &self.x_buf,
            0,
            &self.logits_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        logits.copy_from_slice(&self.logits_buf.as_slice::<f32>()?[..output_weight.out_rows]);
        Ok(())
    }
}

/// Pure chunk-boundary check matching `MetalWeightRegion`'s page-aligned chunk
/// geometry (`[k * chunk_cap .. min((k + 1) * chunk_cap, total_len))`).
#[inline]
fn matrix_slice_fits_single_chunk(
    start: usize,
    end: usize,
    total_len: usize,
    chunk_count: usize,
    chunk_cap: usize,
) -> bool {
    if start >= end || end > total_len {
        return false;
    }
    if chunk_count <= 1 {
        return true;
    }
    if chunk_cap == 0 {
        return false;
    }
    (start / chunk_cap) == ((end - 1) / chunk_cap)
}

/// Minimum weight byte-offset alignment required by CUDA/AMD sub-buffer
/// quantized matvec kernels (`matvec_quant_at_offset` /
/// `matvec_quant_uma_at_offset`).
#[inline]
fn gpu_qtype_offset_alignment(qtype: GgmlType) -> usize {
    match qtype {
        GgmlType::F32 => 4,
        GgmlType::F16 | GgmlType::Bf16 | GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Ptq1_0 => 2,
        _ => 1,
    }
}

/// Check at load / dispatch time whether `mat` is supported by `gpu`, fits
/// inside the registered weight backing, satisfies backend pointer/offset
/// alignment, and (on Metal) lies within a single `maxBufferLength` chunk so
/// chunk-straddling or misaligned tensors stay on CPU rather than erroring
/// mid-token.
fn matrix_resolvable_on_gpu(gpu: &GpuComputeExecutor, mat: &MatrixRef) -> bool {
    if !gpu.supports_qtype(mat.qtype)
        || mat.range.is_empty()
        || mat.range.end > gpu.weight_bytes()
        || u32::try_from(mat.in_cols).is_err()
        || u32::try_from(mat.out_rows).is_err()
    {
        return false;
    }
    match gpu {
        GpuComputeExecutor::Metal { weights, backend } => {
            let page_size = weights.page_size().max(1);
            let max_buf = (backend.device_info().max_buffer_length as usize).max(page_size);
            let chunk_cap = (max_buf / page_size) * page_size;
            matrix_slice_fits_single_chunk(
                mat.range.start,
                mat.range.end,
                weights.byte_len(),
                weights.chunk_count(),
                chunk_cap,
            )
        }
        GpuComputeExecutor::Cuda { weights, backend } => {
            let align = backend.required_weight_alignment(mat.qtype);
            mat.range.end <= weights.byte_len()
                && mat.range.start.is_multiple_of(align)
                && u64::try_from(mat.range.start)
                    .ok()
                    .and_then(|off| weights.device_ptr().checked_add(off))
                    .is_some_and(|ptr| ptr.is_multiple_of(align as u64))
        }
        GpuComputeExecutor::AmdMlir { weights, .. } => {
            let align = gpu_qtype_offset_alignment(mat.qtype);
            let base_addr = match weights {
                AmdWeightBacking::Uma(uma) => uma.device_ptr() as usize,
                AmdWeightBacking::Device(buf) => buf.device_ptr() as usize,
            };
            mat.range.end <= weights.byte_len()
                && base_addr
                    .checked_add(mat.range.start)
                    .is_some_and(|addr| addr.is_multiple_of(align))
        }
    }
}

/// Gate determining whether a projection group (`QKV`, `O`, `FFN`, or `LM head`)
/// executes on `gpu` for `batch_size` tokens.
#[inline]
fn can_dispatch_gpu_group(
    gpu: &GpuComputeExecutor,
    min_batch_ops: usize,
    batch_size: usize,
    mats: &[&MatrixRef],
) -> bool {
    let total_ops = mats
        .iter()
        .fold(0usize, |acc, m| acc.saturating_add(m.ops()))
        .saturating_mul(batch_size);
    total_ops >= min_batch_ops
        && mats
            .iter()
            .all(|m| gpu.supports_qtype(m.qtype) && matrix_resolvable_on_gpu(gpu, m))
}

fn record_gpu_fallback(
    warned: &mut bool,
    backend: ComputeBackendKind,
    op: &str,
    err: &anyhow::Error,
) {
    if !*warned {
        tracing::warn!(
            backend = %backend,
            op,
            error = %err,
            "Gemma 3 GPU matvec dispatch failed; falling back cleanly to CPU SIMD"
        );
        *warned = true;
    } else {
        tracing::debug!(
            backend = %backend,
            op,
            error = %err,
            "Gemma 3 GPU matvec fallback to CPU SIMD"
        );
    }
}

fn cpu_matvec_batch(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_flat: &[f32],
    out_flat: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let w = &raw_file[mat.range.clone()];
    let x_used = &x_flat[..batch_size * mat.in_cols];
    let out_used = &mut out_flat[..batch_size * mat.out_rows];
    let xs: Vec<&[f32]> = x_used.chunks_exact(mat.in_cols).collect();
    let mut outs: Vec<&mut [f32]> = out_used.chunks_exact_mut(mat.out_rows).collect();
    matvec_batch_q8_0(
        mat.qtype,
        w,
        mat.out_rows,
        mat.in_cols,
        &xs,
        &mut outs,
        isa,
        num_threads,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_qkv_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
    q_out: &mut [f32],
    k_out: &mut [f32],
    v_out: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_qkv(backend, weights, x, layer, rms_eps, q_out, k_out, v_out);
    }
    rms_norm_into(x, &layer.attn_norm, rms_eps, normed_scratch);
    let mut jobs = [
        GpuMatvecJob {
            qtype: layer.attn_q.qtype,
            byte_offset: layer.attn_q.range.start,
            out_rows: layer.attn_q.out_rows,
            in_cols: layer.attn_q.in_cols,
            x: normed_scratch,
            out: q_out,
        },
        GpuMatvecJob {
            qtype: layer.attn_k.qtype,
            byte_offset: layer.attn_k.range.start,
            out_rows: layer.attn_k.out_rows,
            in_cols: layer.attn_k.in_cols,
            x: normed_scratch,
            out: k_out,
        },
        GpuMatvecJob {
            qtype: layer.attn_v.qtype,
            byte_offset: layer.attn_v.range.start,
            out_rows: layer.attn_v.out_rows,
            in_cols: layer.attn_v.in_cols,
            x: normed_scratch,
            out: v_out,
        },
    ];
    gpu.matvec_quant_batch(&mut jobs)
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_output_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    attn_ctx: &[f32],
    proj_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
    out_normed: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_output(backend, weights, attn_ctx, layer, rms_eps, out_normed);
    }
    gpu.matvec_quant(
        layer.attn_output.qtype,
        layer.attn_output.range.start,
        layer.attn_output.out_rows,
        layer.attn_output.in_cols,
        attn_ctx,
        proj_scratch,
    )?;
    rms_norm_into(
        proj_scratch,
        &layer.post_attention_norm,
        rms_eps,
        out_normed,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_geglu_ffn_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    gate_scratch: &mut [f32],
    up_scratch: &mut [f32],
    proj_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_geglu_ffn(backend, weights, x, layer, rms_eps, normed_scratch);
    }
    rms_norm_into(x, &layer.ffn_norm, rms_eps, normed_scratch);
    let mut jobs = [
        GpuMatvecJob {
            qtype: layer.ffn_gate.qtype,
            byte_offset: layer.ffn_gate.range.start,
            out_rows: layer.ffn_gate.out_rows,
            in_cols: layer.ffn_gate.in_cols,
            x: normed_scratch,
            out: gate_scratch,
        },
        GpuMatvecJob {
            qtype: layer.ffn_up.qtype,
            byte_offset: layer.ffn_up.range.start,
            out_rows: layer.ffn_up.out_rows,
            in_cols: layer.ffn_up.in_cols,
            x: normed_scratch,
            out: up_scratch,
        },
    ];
    gpu.matvec_quant_batch(&mut jobs)?;
    for (g, &u) in gate_scratch.iter_mut().zip(up_scratch.iter()) {
        *g = gelu_tanh(*g) * u;
    }
    gpu.matvec_quant(
        layer.ffn_down.qtype,
        layer.ffn_down.range.start,
        layer.ffn_down.out_rows,
        layer.ffn_down.in_cols,
        gate_scratch,
        proj_scratch,
    )?;
    rms_norm_into(proj_scratch, &layer.post_ffw_norm, rms_eps, normed_scratch);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_logits_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    output_norm: &[f32],
    rms_eps: f32,
    output_weight: &MatrixRef,
    logits: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_logits(
            backend,
            weights,
            x,
            output_norm,
            rms_eps,
            output_weight,
            logits,
        );
    }
    rms_norm_into(x, output_norm, rms_eps, normed_scratch);
    gpu.matvec_quant(
        output_weight.qtype,
        output_weight.range.start,
        output_weight.out_rows,
        output_weight.in_cols,
        normed_scratch,
        logits,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_qkv_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed_b: &[f32],
    layer: &Gemma3LayerWeights,
    q_b: &mut [f32],
    k_b: &mut [f32],
    v_b: &mut [f32],
) -> Result<()> {
    if let Some((backend, weights)) = gpu.as_metal() {
        if let Some(ms) = metal_scratch {
            return ms
                .matvec_qkv_batch(backend, weights, batch_size, normed_b, layer, q_b, k_b, v_b);
        }
        let x_used = &normed_b[..batch_size * layer.attn_q.in_cols];
        backend.matvec_quant_multi_token(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            batch_size,
            x_used,
            &mut q_b[..batch_size * layer.attn_q.out_rows],
        )?;
        backend.matvec_quant_multi_token(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            batch_size,
            x_used,
            &mut k_b[..batch_size * layer.attn_k.out_rows],
        )?;
        backend.matvec_quant_multi_token(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            batch_size,
            x_used,
            &mut v_b[..batch_size * layer.attn_v.out_rows],
        )?;
        return Ok(());
    }
    let n_embd = layer.attn_q.in_cols;
    let q_dim = layer.attn_q.out_rows;
    let k_dim = layer.attn_k.out_rows;
    let v_dim = layer.attn_v.out_rows;
    for t in 0..batch_size {
        let x_t = &normed_b[t * n_embd..(t + 1) * n_embd];
        let mut jobs = [
            GpuMatvecJob {
                qtype: layer.attn_q.qtype,
                byte_offset: layer.attn_q.range.start,
                out_rows: q_dim,
                in_cols: n_embd,
                x: x_t,
                out: &mut q_b[t * q_dim..(t + 1) * q_dim],
            },
            GpuMatvecJob {
                qtype: layer.attn_k.qtype,
                byte_offset: layer.attn_k.range.start,
                out_rows: k_dim,
                in_cols: n_embd,
                x: x_t,
                out: &mut k_b[t * k_dim..(t + 1) * k_dim],
            },
            GpuMatvecJob {
                qtype: layer.attn_v.qtype,
                byte_offset: layer.attn_v.range.start,
                out_rows: v_dim,
                in_cols: n_embd,
                x: x_t,
                out: &mut v_b[t * v_dim..(t + 1) * v_dim],
            },
        ];
        gpu.matvec_quant_batch(&mut jobs)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_output_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    attn_ctx_b: &[f32],
    layer: &Gemma3LayerWeights,
    proj_b: &mut [f32],
) -> Result<()> {
    if let Some((backend, weights)) = gpu.as_metal() {
        if let Some(ms) = metal_scratch {
            return ms
                .matvec_attn_output_batch(backend, weights, batch_size, attn_ctx_b, layer, proj_b);
        }
        return backend.matvec_quant_multi_token(
            layer.attn_output.qtype,
            weights,
            layer.attn_output.range.start,
            layer.attn_output.out_rows,
            layer.attn_output.in_cols,
            batch_size,
            &attn_ctx_b[..batch_size * layer.attn_output.in_cols],
            &mut proj_b[..batch_size * layer.attn_output.out_rows],
        );
    }
    let o_in = layer.attn_output.in_cols;
    let n_embd = layer.attn_output.out_rows;
    for t in 0..batch_size {
        gpu.matvec_quant(
            layer.attn_output.qtype,
            layer.attn_output.range.start,
            n_embd,
            o_in,
            &attn_ctx_b[t * o_in..(t + 1) * o_in],
            &mut proj_b[t * n_embd..(t + 1) * n_embd],
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_geglu_ffn_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed_b: &[f32],
    layer: &Gemma3LayerWeights,
    gate_b: &mut [f32],
    up_b: &mut [f32],
    proj_b: &mut [f32],
) -> Result<()> {
    let n_embd = layer.ffn_gate.in_cols;
    let n_ff = layer.ffn_gate.out_rows;
    if let Some((backend, weights)) = gpu.as_metal() {
        if let Some(ms) = metal_scratch {
            return ms.fused_geglu_ffn_batch(backend, weights, batch_size, normed_b, layer, proj_b);
        }
        let x_used = &normed_b[..batch_size * n_embd];
        let ffn_elems = batch_size * n_ff;
        backend.matvec_quant_multi_token(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            n_ff,
            n_embd,
            batch_size,
            x_used,
            &mut gate_b[..ffn_elems],
        )?;
        backend.matvec_quant_multi_token(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            n_ff,
            n_embd,
            batch_size,
            x_used,
            &mut up_b[..ffn_elems],
        )?;
        for (g, &u) in gate_b[..ffn_elems].iter_mut().zip(up_b[..ffn_elems].iter()) {
            *g = gelu_tanh(*g) * u;
        }
        return backend.matvec_quant_multi_token(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            n_embd,
            n_ff,
            batch_size,
            &gate_b[..ffn_elems],
            &mut proj_b[..batch_size * n_embd],
        );
    }
    for t in 0..batch_size {
        let x_t = &normed_b[t * n_embd..(t + 1) * n_embd];
        let g_t = &mut gate_b[t * n_ff..(t + 1) * n_ff];
        let u_t = &mut up_b[t * n_ff..(t + 1) * n_ff];
        let mut jobs = [
            GpuMatvecJob {
                qtype: layer.ffn_gate.qtype,
                byte_offset: layer.ffn_gate.range.start,
                out_rows: n_ff,
                in_cols: n_embd,
                x: x_t,
                out: g_t,
            },
            GpuMatvecJob {
                qtype: layer.ffn_up.qtype,
                byte_offset: layer.ffn_up.range.start,
                out_rows: n_ff,
                in_cols: n_embd,
                x: x_t,
                out: u_t,
            },
        ];
        gpu.matvec_quant_batch(&mut jobs)?;
        for (g, &u) in g_t.iter_mut().zip(u_t.iter()) {
            *g = gelu_tanh(*g) * u;
        }
        gpu.matvec_quant(
            layer.ffn_down.qtype,
            layer.ffn_down.range.start,
            n_embd,
            n_ff,
            g_t,
            &mut proj_b[t * n_embd..(t + 1) * n_embd],
        )?;
    }
    Ok(())
}

/// Exact causal (full or SWA) GQA attention for one token at `pos`, shared
/// identically between single-token `forward_step` and batched prefill.
#[allow(clippy::too_many_arguments)]
fn compute_causal_attention_token(
    kv_cache: &mut KvCache,
    layer_idx: usize,
    pos: usize,
    n_head: usize,
    n_head_kv: usize,
    head_dim_k: usize,
    head_dim_v: usize,
    attn_scale: f32,
    attn_cap: f32,
    isa: CpuIsa,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    attn_scores: &mut [f32],
    kv_head_scratch: &mut [f32],
    attn_ctx: &mut [f32],
) -> Result<()> {
    let gqa_group = n_head / n_head_kv;
    kv_cache.append_kv(layer_idx, pos, k, v)?;

    let valid_range = kv_cache.valid_range(layer_idx, pos + 1);
    let kv_len = valid_range.len();
    let kv_layer = kv_cache.attention_layer(layer_idx)?;

    for h in 0..n_head {
        let kv_h = h / gqa_group;
        let q_head = &q[h * head_dim_k..(h + 1) * head_dim_k];
        let scores = &mut attn_scores[..kv_len];

        let mut max_score = f32::NEG_INFINITY;
        for (idx, t) in valid_range.clone().enumerate() {
            let dot = kv_layer.dot_q_k_head(t, kv_h, q_head, kv_head_scratch, isa)?;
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

        let out_head = &mut attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
        out_head.fill(0.0);
        for (idx, t) in valid_range.clone().enumerate() {
            let weight = scores[idx];
            kv_layer.axpy_v_head(t, kv_h, weight, out_head, kv_head_scratch)?;
        }
    }
    Ok(())
}

fn resolve_metal_min_batch_ops() -> usize {
    for var in ["SELFWARE_METAL_MIN_OPS", "SELFWARE_GPU_MIN_OPS"] {
        if let Ok(raw) = std::env::var(var) {
            if let Ok(n) = raw.trim().parse::<usize>() {
                return n;
            }
        }
    }
    DEFAULT_METAL_MIN_BATCH_OPS
}

// ============================================================================
// Pure-Rust Gemma 3 Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process Gemma 3 neural inference engine (`EngineKind::InProcessRust`).
pub struct NativeGemma3Engine {
    // SAFETY: Rust drops struct fields strictly top-to-bottom:
    // 1. `metal_scratch` drops its shared `MTLBuffer` handles BEFORE `gpu`
    //    releases `MetalComputeBackend`'s `MTLCommandQueue` / `MTLDevice`.
    // 2. `gpu` MUST be declared BEFORE `gguf` so `GpuComputeExecutor`'s
    //    zero-copy weight mapping (`MetalWeightRegion` / `AmdWeightBacking::Uma`)
    //    is released BEFORE `GgufModelFile` unmaps the backing `mmap`.
    metal_scratch: Option<MetalScratchBuffers>,
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    model_id: String,
    config: Gemma3Config,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    gpu_min_batch_ops: usize,
    gpu_dispatches_any: bool,
    gpu_fallback_warned: bool,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    layers: Vec<Gemma3LayerWeights>,
    kv_cache: KvCache,
    cached_prompt_tokens: Vec<u32>,
    cached_prefix_checkpoint: Option<KvPrefixCheckpoint>,
    inv_freq_global: Vec<f64>,
    inv_freq_local: Vec<f64>,
    scratch: ScratchBuffers,
    prefill_scratch: PrefillBatchScratch,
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
    /// [`resolve_auto_kv_plan`] to pick [`KvPrecision::Q8_0`] when plenty of
    /// RAM is available, step down to [`KvPrecision::RotatedQ4_0`] on tight
    /// low-end RAM, and cap `max_context` rather than allowing an OOM.
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device(
            gguf,
            max_context,
            kv_precision,
            ComputeDevicePreference::resolve(None),
            resolve_metal_min_batch_ops(),
        )
    }

    fn from_gguf_with_kv_and_device(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_pref: ComputeDevicePreference,
        gpu_min_batch_ops: usize,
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
                let auto = resolve_auto_kv_plan(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                )?;
                if auto.mmap_streaming_fallback {
                    tracing::warn!("Gemma3 native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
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
        let prefill_scratch = PrefillBatchScratch::new();
        let pool = MatvecPool::new(num_threads);
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("gemma3")
            .to_string();

        // Initialize unified GPU executor last so earlier validation failures
        // avoid device/shader setup and drop order (`metal_scratch` -> `gpu` ->
        // `gguf`) is guaranteed.
        //
        // Explicit Metal / CUDA / AmdMlir propagate errors fail-closed (`?`);
        // Auto tries Metal -> CUDA -> AMD -> CPU; Cpu returns Ok(None).
        //
        // SAFETY: `gpu` is stored strictly BEFORE `gguf` in `NativeGemma3Engine`,
        // so any zero-copy UMA mapping over `gguf.raw_bytes()` drops before
        // `gguf` unmaps the backing `mmap`. Any early `?` error below drops
        // `gpu` while `gguf` is still live.
        let gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights(device_pref, gguf.raw_bytes(), gguf.is_mmap())?
        };

        // Pre-compute whether at least ONE loaded projection actually passes
        // the GPU dispatch gate (qtype + op threshold + single-chunk slice).
        let gpu_dispatches_any = gpu.as_ref().is_some_and(|exec| {
            let any_layer = layers.iter().any(|layer| {
                can_dispatch_gpu_group(
                    exec,
                    gpu_min_batch_ops,
                    1,
                    &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                ) || can_dispatch_gpu_group(exec, gpu_min_batch_ops, 1, &[&layer.attn_output])
                    || can_dispatch_gpu_group(
                        exec,
                        gpu_min_batch_ops,
                        1,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
            });
            any_layer || can_dispatch_gpu_group(exec, gpu_min_batch_ops, 1, &[&output_weight])
        });

        let metal_scratch = if gpu_dispatches_any {
            if let Some((backend, _)) = gpu.as_ref().and_then(GpuComputeExecutor::as_metal) {
                match MetalScratchBuffers::new(backend, &config) {
                    Ok(ms) => Some(ms),
                    Err(err) => {
                        if device_pref == ComputeDevicePreference::Metal {
                            return Err(err).context(
                                "failed to allocate Metal shared scratch buffers for Gemma 3",
                            );
                        }
                        tracing::warn!(
                            error = %err,
                            "Metal scratch buffer allocation failed for Gemma 3; using per-call staging"
                        );
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some(exec) = &gpu {
            tracing::info!(
                backend = %exec.kind(),
                gpu = %exec.device_name(),
                zero_copy = exec.is_zero_copy(),
                min_batch_ops = gpu_min_batch_ops,
                dispatches_any = gpu_dispatches_any,
                "initialized GPU compute executor for NativeGemma3Engine"
            );
        }

        Ok(Self {
            metal_scratch,
            gpu,
            gguf,
            model_id,
            config,
            tokenizer,
            cpu_isa,
            gpu_min_batch_ops,
            gpu_dispatches_any,
            gpu_fallback_warned: false,
            token_embd,
            output_weight,
            output_norm,
            layers,
            kv_cache,
            cached_prompt_tokens: Vec::new(),
            cached_prefix_checkpoint: None,
            inv_freq_global,
            inv_freq_local,
            scratch,
            prefill_scratch,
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

    /// Active pure-Rust compute execution backend.
    ///
    /// Returns the live GPU backend kind **only** when a GPU executor is active
    /// and at least one loaded projection passes the GPU dispatch gate;
    /// otherwise honestly reports [`ComputeBackendKind::CpuSimd`]
    /// (`AGENTS.md` Rule 3).
    pub fn compute_backend(&self) -> ComputeBackendKind {
        if self.gpu_dispatches_any {
            if let Some(gpu) = &self.gpu {
                return gpu.kind();
            }
        }
        ComputeBackendKind::CpuSimd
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

    /// Whether this engine supports multi-turn KV prefix reuse across requests.
    pub fn supports_prefix_cache(&self) -> bool {
        true
    }

    /// Number of tokens currently retained in the live KV prefix cache
    /// (always matching `kv_stats().seq_len` when synchronized).
    pub fn cached_prefix_len(&self) -> usize {
        if self.cached_prompt_tokens.len() == self.kv_cache.seq_len() {
            self.cached_prompt_tokens.len()
        } else {
            0
        }
    }

    /// Clear all KV-cache state, invalidate any prefix checkpoint, and reclaim
    /// allocated pages back to the allocator.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        self.cached_prompt_tokens.clear();
        self.cached_prefix_checkpoint = None;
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

    fn compute_final_logits(&mut self) -> Result<()> {
        let raw_file = self.gguf.raw_bytes();
        let rms_eps = self.config.rms_eps;
        let isa = self.cpu_isa;

        let logits_on_gpu = self.gpu_dispatches_any
            && self.gpu.as_ref().is_some_and(|exec| {
                can_dispatch_gpu_group(exec, self.gpu_min_batch_ops, 1, &[&self.output_weight])
            });

        let mut done_on_gpu = false;
        if logits_on_gpu {
            if let Some(gpu) = self.gpu.as_ref() {
                match gpu_matvec_logits_single(
                    gpu,
                    self.metal_scratch.as_mut(),
                    &self.scratch.x,
                    &mut self.scratch.normed,
                    &self.output_norm,
                    rms_eps,
                    &self.output_weight,
                    &mut self.scratch.logits,
                ) {
                    Ok(()) => done_on_gpu = true,
                    Err(err) => {
                        record_gpu_fallback(
                            &mut self.gpu_fallback_warned,
                            gpu.kind(),
                            "output_weight",
                            &err,
                        );
                    }
                }
            }
        }
        if !done_on_gpu {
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
        }
        if self.config.final_logit_softcapping > 0.0 {
            let cap = self.config.final_logit_softcapping;
            for l in &mut self.scratch.logits {
                *l = cap * (*l / cap).tanh();
            }
        }
        Ok(())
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

            // 2a. Pre-attention RMSNorm + Q/K/V projections (GPU with clean CPU fallback).
            let qkv_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        1,
                        &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                    )
                });
            let mut qkv_done = false;
            if qkv_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_qkv_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.x,
                        &mut self.scratch.normed,
                        layer,
                        rms_eps,
                        &mut self.scratch.q,
                        &mut self.scratch.k,
                        &mut self.scratch.v,
                    ) {
                        Ok(()) => qkv_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "attn_qkv",
                                &err,
                            );
                        }
                    }
                }
            }
            if !qkv_done {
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
            }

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
            compute_causal_attention_token(
                &mut self.kv_cache,
                l,
                pos,
                n_head,
                n_head_kv,
                head_dim_k,
                head_dim_v,
                attn_scale,
                attn_cap,
                isa,
                &self.scratch.q,
                &self.scratch.k,
                &self.scratch.v,
                &mut self.scratch.attn_scores,
                &mut self.scratch.kv_head_scratch,
                &mut self.scratch.attn_ctx,
            )?;

            // 2d. Output projection + post-attention RMSNorm + residual add.
            let attn_out_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(exec, self.gpu_min_batch_ops, 1, &[&layer.attn_output])
                });
            let mut attn_out_done = false;
            if attn_out_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_attn_output_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.attn_ctx,
                        &mut self.scratch.proj,
                        layer,
                        rms_eps,
                        &mut self.scratch.normed,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "attn_output",
                                &err,
                            );
                        }
                    }
                }
            }
            if !attn_out_done {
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
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.normed.iter()) {
                *dst += delta;
            }

            // 2e. Pre-FFN RMSNorm + GEGLU FFN + post-FFN RMSNorm + residual add.
            let ffn_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        1,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
                });
            let mut ffn_done = false;
            if ffn_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_geglu_ffn_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.x,
                        &mut self.scratch.normed,
                        &mut self.scratch.gate,
                        &mut self.scratch.up,
                        &mut self.scratch.proj,
                        layer,
                        rms_eps,
                    ) {
                        Ok(()) => ffn_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "geglu_ffn",
                                &err,
                            );
                        }
                    }
                }
            }
            if !ffn_done {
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
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.normed.iter()) {
                *dst += delta;
            }
        }

        // 3. Final RMSNorm + tied vocabulary projection (skipped on non-final prefill tokens).
        if compute_logits {
            self.compute_final_logits()?;
        }

        Ok(())
    }

    /// Micro-batched multi-token prompt prefill (`B >= 2`) over consecutive
    /// positions `start_pos .. start_pos + token_ids.len()`.
    ///
    /// Batches Q/K/V, output projection, and GEGLU FFN across all `B` tokens
    /// simultaneously (using [`matvec_batch_q8_0`] on CPU and
    /// `encode_matvec_multi_token` / `matvec_quant_multi_token` on Metal),
    /// while running RoPE + KV append + causal SWA/Full attention strictly
    /// per-token in causal order so outputs match token-by-token prefill.
    fn forward_prefill_batch(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        let batch_size = token_ids.len();
        if batch_size == 0 {
            return Ok(());
        }
        if batch_size == 1 {
            return self.forward_step(token_ids[0], start_pos, compute_last_logits);
        }

        let end_pos = start_pos
            .checked_add(batch_size)
            .ok_or_else(|| anyhow::anyhow!("prefill sequence position overflow"))?;
        ensure!(
            end_pos <= self.config.max_context,
            "prefill range [{start_pos}..{end_pos}) exceeds max_context {}",
            self.config.max_context
        );
        for &tok in token_ids {
            ensure!(
                (tok as usize) < self.config.vocab_size,
                "token_id {tok} out of range for vocab_size {}",
                self.config.vocab_size
            );
        }

        self.prefill_scratch
            .ensure_capacity(&self.config, batch_size);

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let q_dim = n_head * head_dim_k;
        let k_dim = n_head_kv * head_dim_k;
        let v_dim = n_head_kv * head_dim_v;
        let o_in = n_head * head_dim_v;
        let half_rope = self.config.rope_dim / 2;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let isa = self.cpu_isa;
        let num_threads = self.pool.num_threads;

        // 1. Token embeddings + Gemma 3 sqrt(n_embd) scaling for all B tokens.
        let emb_scale = (n_embd as f32).sqrt();
        for (t, &tok) in token_ids.iter().enumerate() {
            let tok_idx = tok as usize;
            let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            let dst = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, dst)?;
            for v in dst {
                *v *= emb_scale;
            }
        }

        // Precompute RoPE cos/sin for all B positions once.
        for t in 0..batch_size {
            let pos_f = (start_pos + t) as f64;
            let base = t * half_rope;
            for (i, &inv_f) in self.inv_freq_local.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.prefill_scratch.rope_sin_local[base + i] = s as f32;
                self.prefill_scratch.rope_cos_local[base + i] = c as f32;
            }
            for (i, &inv_f) in self.inv_freq_global.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.prefill_scratch.rope_sin_global[base + i] = s as f32;
                self.prefill_scratch.rope_cos_global[base + i] = c as f32;
            }
        }

        // 2. Transformer blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];
            let is_global = self.config.is_global_layer(l);

            // 2a. Pre-attention RMSNorm + batched Q/K/V projections.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.attn_norm, rms_eps, norm_t);
            }

            let qkv_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                    )
                });
            let mut qkv_done = false;
            if qkv_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_qkv_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.normed,
                        layer,
                        &mut self.prefill_scratch.q,
                        &mut self.prefill_scratch.k,
                        &mut self.prefill_scratch.v,
                    ) {
                        Ok(()) => qkv_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "attn_qkv_batch",
                                &err,
                            );
                        }
                    }
                }
            }
            if !qkv_done {
                cpu_matvec_batch(
                    raw_file,
                    &layer.attn_q,
                    batch_size,
                    &self.prefill_scratch.normed,
                    &mut self.prefill_scratch.q,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch(
                    raw_file,
                    &layer.attn_k,
                    batch_size,
                    &self.prefill_scratch.normed,
                    &mut self.prefill_scratch.k,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch(
                    raw_file,
                    &layer.attn_v,
                    batch_size,
                    &self.prefill_scratch.normed,
                    &mut self.prefill_scratch.v,
                    isa,
                    num_threads,
                )?;
            }

            // 2b & 2c. Strictly causal per-token Q/K norm + RoPE + KV append + GQA attention.
            for t in 0..batch_size {
                let pos = start_pos + t;
                let rope_base = t * half_rope;
                let (rope_cos, rope_sin) = if is_global {
                    (
                        &self.prefill_scratch.rope_cos_global[rope_base..rope_base + half_rope],
                        &self.prefill_scratch.rope_sin_global[rope_base..rope_base + half_rope],
                    )
                } else {
                    (
                        &self.prefill_scratch.rope_cos_local[rope_base..rope_base + half_rope],
                        &self.prefill_scratch.rope_sin_local[rope_base..rope_base + half_rope],
                    )
                };

                let q_t = &mut self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                let k_t = &mut self.prefill_scratch.k[t * k_dim..(t + 1) * k_dim];
                let v_t = &self.prefill_scratch.v[t * v_dim..(t + 1) * v_dim];

                for h in 0..n_head {
                    let qh = &mut q_t[h * head_dim_k..(h + 1) * head_dim_k];
                    rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                    apply_rope_neox_inplace(qh, rope_cos, rope_sin);
                }
                for kh in 0..n_head_kv {
                    let k_slice = &mut k_t[kh * head_dim_k..(kh + 1) * head_dim_k];
                    rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                    apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
                }

                let ctx_t = &mut self.prefill_scratch.attn_ctx[t * o_in..(t + 1) * o_in];
                compute_causal_attention_token(
                    &mut self.kv_cache,
                    l,
                    pos,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    head_dim_v,
                    attn_scale,
                    attn_cap,
                    isa,
                    q_t,
                    k_t,
                    v_t,
                    &mut self.scratch.attn_scores,
                    &mut self.scratch.kv_head_scratch,
                    ctx_t,
                )?;
            }

            // 2d. Batched output projection + post-attention RMSNorm + residual add.
            let attn_out_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.attn_output],
                    )
                });
            let mut attn_out_done = false;
            if attn_out_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_attn_output_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.attn_ctx,
                        layer,
                        &mut self.prefill_scratch.proj,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "attn_output_batch",
                                &err,
                            );
                        }
                    }
                }
            }
            if !attn_out_done {
                cpu_matvec_batch(
                    raw_file,
                    &layer.attn_output,
                    batch_size,
                    &self.prefill_scratch.attn_ctx,
                    &mut self.prefill_scratch.proj,
                    isa,
                    num_threads,
                )?;
            }
            for t in 0..batch_size {
                let proj_t = &self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(proj_t, &layer.post_attention_norm, rms_eps, norm_t);
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                for (dst, &delta) in x_t.iter_mut().zip(norm_t.iter()) {
                    *dst += delta;
                }
            }

            // 2e. Pre-FFN RMSNorm + batched GEGLU FFN + post-FFN RMSNorm + residual add.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.ffn_norm, rms_eps, norm_t);
            }

            let ffn_on_gpu = self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
                });
            let mut ffn_done = false;
            if ffn_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_geglu_ffn_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.normed,
                        layer,
                        &mut self.prefill_scratch.gate,
                        &mut self.prefill_scratch.up,
                        &mut self.prefill_scratch.proj,
                    ) {
                        Ok(()) => ffn_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                &mut self.gpu_fallback_warned,
                                gpu.kind(),
                                "geglu_ffn_batch",
                                &err,
                            );
                        }
                    }
                }
            }
            if !ffn_done {
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_gate,
                    batch_size,
                    &self.prefill_scratch.normed,
                    &mut self.prefill_scratch.gate,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_up,
                    batch_size,
                    &self.prefill_scratch.normed,
                    &mut self.prefill_scratch.up,
                    isa,
                    num_threads,
                )?;
                let ffn_elems = batch_size * n_ff;
                for (g, &u) in self.prefill_scratch.gate[..ffn_elems]
                    .iter_mut()
                    .zip(self.prefill_scratch.up[..ffn_elems].iter())
                {
                    *g = gelu_tanh(*g) * u;
                }
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_down,
                    batch_size,
                    &self.prefill_scratch.gate,
                    &mut self.prefill_scratch.proj,
                    isa,
                    num_threads,
                )?;
            }
            for t in 0..batch_size {
                let proj_t = &self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(proj_t, &layer.post_ffw_norm, rms_eps, norm_t);
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                for (dst, &delta) in x_t.iter_mut().zip(norm_t.iter()) {
                    *dst += delta;
                }
            }
        }

        // 3. Final RMSNorm + vocabulary logits for ONLY the last token in the batch.
        if compute_last_logits {
            let last_start = (batch_size - 1) * n_embd;
            self.scratch
                .x
                .copy_from_slice(&self.prefill_scratch.xs[last_start..last_start + n_embd]);
            self.compute_final_logits()?;
        }

        Ok(())
    }

    /// Prefill `token_ids` starting at `start_pos` in micro-batches (`B <= 8` on
    /// CPU, `B <= 16` on Apple Metal), computing logits only on the final token
    /// when `compute_last_logits` is `true`.
    fn prefill_tokens(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        if token_ids.is_empty() {
            return Ok(());
        }
        let max_batch = if self.gpu_dispatches_any
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| exec.as_metal().is_some())
        {
            METAL_PREFILL_BATCH_SIZE
        } else {
            CPU_PREFILL_BATCH_SIZE
        };

        let mut offset = 0usize;
        while offset < token_ids.len() {
            let chunk_len = (token_ids.len() - offset).min(max_batch);
            let chunk = &token_ids[offset..offset + chunk_len];
            let chunk_pos = start_pos + offset;
            let is_last_chunk = offset + chunk_len == token_ids.len();
            if chunk_len == 1 {
                self.forward_step(chunk[0], chunk_pos, compute_last_logits && is_last_chunk)?;
            } else {
                self.forward_prefill_batch(chunk, chunk_pos, compute_last_logits && is_last_chunk)?;
            }
            offset += chunk_len;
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
        self.generate_streaming_inner(prompt, opts, on_token, false)
            .map(|(res, _, _)| res)
    }

    /// Encode `prompt` and generate up to `opts.max_tokens` while attempting to
    /// reuse any matching leading token prefix already resident in the KV cache
    /// (including bit-exact SWA ring restoration via [`KvPrefixCheckpoint`]).
    ///
    /// Returns `(result, reused_prompt_tokens)`.
    pub fn generate_streaming_with_prefix_reuse<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
    ) -> Result<(NativeGenResult, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner(prompt, opts, on_token, true)
            .map(|(res, _, reused)| (res, reused))
    }

    fn generate_streaming_inner<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        mut on_token: F,
        reuse_prefix: bool,
    ) -> Result<(NativeGenResult, &'static str, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        let prompt_ids = self.tokenizer.encode(prompt);
        ensure!(!prompt_ids.is_empty(), "prompt encoded to zero tokens");
        ensure!(
            prompt_ids.len() <= self.config.max_context,
            "prompt length {} exceeds engine max_context {}",
            prompt_ids.len(),
            self.config.max_context
        );

        let prompt_tokens = prompt_ids.len();
        let reuse_len = if reuse_prefix
            && self.cached_prompt_tokens.len() == self.kv_cache.seq_len()
        {
            let lcp = self
                .cached_prompt_tokens
                .iter()
                .zip(prompt_ids.iter())
                .take_while(|(a, b)| a == b)
                .count();
            // Always forward at least the final prompt token to compute fresh logits.
            let max_reuse = lcp.min(prompt_tokens.saturating_sub(1));
            if max_reuse > 0 && self.kv_cache.can_truncate_prefix_losslessly(max_reuse) {
                self.kv_cache.truncate(max_reuse);
                self.cached_prompt_tokens.truncate(max_reuse);
                if self
                    .cached_prefix_checkpoint
                    .as_ref()
                    .is_some_and(|c| c.seq_len() > max_reuse)
                {
                    self.cached_prefix_checkpoint = None;
                }
                max_reuse
            } else if max_reuse > 0 {
                let matching_ckpt = self.cached_prefix_checkpoint.as_ref().and_then(|ckpt| {
                    let c_len = ckpt.seq_len();
                    if c_len > 0
                        && c_len <= max_reuse
                        && ckpt.token_hash()
                            == KvPrefixCheckpoint::hash_token_ids(&prompt_ids[..c_len])
                    {
                        Some(ckpt.clone())
                    } else {
                        None
                    }
                });
                if let Some(ckpt) = matching_ckpt {
                    match self.kv_cache.restore_prefix_checkpoint(&ckpt) {
                        Ok(()) => {
                            let restored = ckpt.seq_len();
                            self.cached_prompt_tokens.truncate(restored);
                            restored
                        }
                        Err(err) => {
                            tracing::warn!(
                                error = %err,
                                "Gemma 3 KV prefix checkpoint restore failed; falling back to cold prefill"
                            );
                            self.reset_kv();
                            0
                        }
                    }
                } else {
                    self.reset_kv();
                    0
                }
            } else {
                self.reset_kv();
                0
            }
        } else {
            self.reset_kv();
            0
        };

        let mut rng = SplitMix64::new(opts.seed);

        // Prefill phase: only process tokens beyond `reuse_len` in micro-batches,
        // skipping vocabulary logits until the final prompt token.
        let prefill_tokens_run = prompt_tokens - reuse_len;
        let prefill_start = Instant::now();
        if let Err(err) = self.prefill_tokens(&prompt_ids[reuse_len..], reuse_len, true) {
            self.cached_prompt_tokens.clear();
            self.cached_prefix_checkpoint = None;
            return Err(err);
        }
        self.cached_prompt_tokens
            .extend_from_slice(&prompt_ids[reuse_len..]);
        debug_assert_eq!(self.cached_prompt_tokens.len(), prompt_tokens);
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());

        // Capture a compact SWA-ring checkpoint right after prompt prefill so
        // subsequent turns branching from this prompt can restore SWA rings
        // bit-exact even after autoregressive decode wraps past `sliding_window`.
        if reuse_prefix && self.kv_cache.min_swa_window().is_some() {
            let hash = KvPrefixCheckpoint::hash_token_ids(&self.cached_prompt_tokens);
            self.cached_prefix_checkpoint =
                Some(self.kv_cache.capture_prefix_checkpoint_with_hash(hash));
        }

        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prompt_tps = if prefill_ms > 0.0 {
            (prefill_tokens_run as f64) / (prefill_ms / 1000.0)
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
                reuse_len,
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
            if let Err(err) = self.forward_step(next_tok, pos, true) {
                self.cached_prompt_tokens.clear();
                self.cached_prefix_checkpoint = None;
                return Err(err);
            }
            // Only record tokens actually forwarded into `kv_cache`, keeping
            // `cached_prompt_tokens.len() == kv_cache.seq_len()` exact.
            self.cached_prompt_tokens.push(next_tok);
            decode_steps += 1;
            pos += 1;
            next_tok = sample_logits(&self.scratch.logits, opts, &mut rng);
        }
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());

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
            reuse_len,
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

    fn compute_backend(&self) -> ComputeBackendKind {
        self.compute_backend()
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
        let (res, finish_reason, _) =
            self.generate_streaming_inner(prompt, &opts, on_piece, false)?;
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

    fn supports_prefix_cache(&self) -> bool {
        self.supports_prefix_cache()
    }

    fn cached_prefix_len(&self) -> usize {
        self.cached_prefix_len()
    }

    fn generate_streaming_with_prefix_reuse(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let (res, finish_reason, reused) =
            self.generate_streaming_inner(prompt, &opts, on_piece, true)?;
        Ok((
            NativeStreamResult {
                text: res.text,
                token_ids: res.token_ids,
                prompt_tokens: res.prompt_tokens,
                prefill_ms: res.prefill_ms,
                decode_ms: res.decode_ms,
                prompt_tps: res.prompt_tps,
                decode_tps: res.decode_tps,
                finish_reason: finish_reason.to_string(),
                kv_stats: res.kv_stats,
            },
            reused,
        ))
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

#[cfg(test)]
mod tests {
    use super::super::gguf_loader::{TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use super::super::gguf_preflight::GGUF_MAGIC;
    use super::super::gpu_amd_mlir::AmdMlirComputeBackend;
    use super::super::gpu_cuda::CudaComputeBackend;
    use super::super::quant_kernels::quantize_q8_0_block;
    use super::*;

    fn write_gguf_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn push_kv_u32(out: &mut Vec<u8>, key: &str, v: u32) {
        write_gguf_str(out, key);
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn push_kv_f32(out: &mut Vec<u8>, key: &str, v: f32) {
        write_gguf_str(out, key);
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn push_kv_bool(out: &mut Vec<u8>, key: &str, v: bool) {
        write_gguf_str(out, key);
        out.extend_from_slice(&7u32.to_le_bytes());
        out.push(u8::from(v));
    }

    fn push_kv_str(out: &mut Vec<u8>, key: &str, v: &str) {
        write_gguf_str(out, key);
        out.extend_from_slice(&8u32.to_le_bytes());
        write_gguf_str(out, v);
    }

    fn push_kv_str_arr(out: &mut Vec<u8>, key: &str, vals: &[String]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for s in vals {
            write_gguf_str(out, s);
        }
    }

    fn push_kv_i32_arr(out: &mut Vec<u8>, key: &str, vals: &[i32]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn push_kv_f32_arr(out: &mut Vec<u8>, key: &str, vals: &[f32]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn det_weights(len: usize, seed: usize, scale: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let x = ((i
                    .wrapping_mul(67)
                    .wrapping_add(seed.wrapping_mul(131))
                    .wrapping_add(17))
                    % 251) as f32;
                ((x / 125.0) - 1.0) * scale
            })
            .collect()
    }

    fn encode_f32(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn encode_q8_0_matrix(rows: usize, cols: usize, seed: usize, scale: f32) -> Vec<u8> {
        assert_eq!(cols % 32, 0);
        let vals = det_weights(rows * cols, seed, scale);
        let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
        for blk in vals.as_chunks::<32>().0 {
            out.extend_from_slice(&quantize_q8_0_block(blk));
        }
        out
    }

    fn build_micro_gemma3_bytes() -> Vec<u8> {
        const ALIGN: usize = 32;
        let n_layers = 2usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
        ];
        let mut token_types = vec![
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
        ];
        for idx in 4..vocab_size {
            let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
            tokens.push(if idx == 4 {
                format!("\u{2581}{ch}")
            } else {
                ch.to_string()
            });
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        push_kv_str(&mut kv_buf, "general.architecture", "gemma3");
        kv_count += 1;
        push_kv_str(&mut kv_buf, "general.name", "micro-gemma3-metal-test");
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.context_length", 64);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 8);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        push_kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        push_kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        push_kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        push_kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        push_kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
        tensors.push((
            "token_embd.weight".to_string(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            encode_q8_0_matrix(vocab_size, n_embd, 1, 0.25),
        ));
        tensors.push((
            "output_norm.weight".to_string(),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32(&vec![1.0f32; n_embd]),
        ));

        for l in 0..n_layers {
            let s = (l + 1) * 19;
            tensors.push((
                format!("blk.{l}.attn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.attn_q.weight"),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head * head_dim, n_embd, s + 1, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_k.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 2, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_v.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 3, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_q_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_k_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_output.weight"),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_head * head_dim, s + 4, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.post_attention_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 5, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 6, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_ff, s + 7, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.post_ffw_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_gguf_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.iter().zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(data);
        }
        out
    }

    #[test]
    fn micro_gemma3_device_selection_and_metal_cpu_parity() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        // 1. Explicit CPU device skips Metal and reports CpuSimd honestly.
        let mut cpu_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU micro-Gemma3");
        assert_eq!(cpu_engine.compute_backend(), ComputeBackendKind::CpuSimd);
        assert_eq!(
            NativeCausalModel::compute_backend(&cpu_engine),
            ComputeBackendKind::CpuSimd
        );

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        let cpu_gen = cpu_engine.generate("abc", &opts).expect("CPU generate");
        let cpu_logits = cpu_engine
            .forward_logits(4, 0)
            .expect("CPU logits")
            .to_vec();

        // 2. Explicit Metal on macOS (or honest error on non-macOS) with threshold=0
        // so Q/K/V batch, attn_output, fused GEGLU FFN, and LM head ALL execute on Metal.
        let metal_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open metal gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Metal,
            0,
        );

        if MetalComputeBackend::is_available() {
            let mut metal_engine = metal_res.expect("Metal must initialize when available");
            assert_eq!(
                metal_engine.compute_backend(),
                ComputeBackendKind::AppleMetal
            );
            assert_eq!(
                NativeCausalModel::compute_backend(&metal_engine),
                ComputeBackendKind::AppleMetal
            );
            #[cfg(target_os = "macos")]
            assert!(
                metal_engine
                    .gpu
                    .as_ref()
                    .expect("gpu executor")
                    .is_zero_copy(),
                "mmap GGUF should register zero-copy UMA weight region on macOS"
            );

            let metal_gen = metal_engine.generate("abc", &opts).expect("Metal generate");
            assert_eq!(
                metal_gen.token_ids, cpu_gen.token_ids,
                "Metal greedy tokens must match CPU SIMD exactly"
            );
            assert_eq!(metal_gen.text, cpu_gen.text);

            let metal_logits = metal_engine
                .forward_logits(4, 0)
                .expect("Metal logits")
                .to_vec();
            let max_diff = cpu_logits
                .iter()
                .zip(metal_logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 5e-2,
                "Metal vs CPU micro-Gemma3 logit max_abs_diff={max_diff:.6e}"
            );
            // Explicitly drop `metal_engine` to exercise `metal_scratch` -> `gpu` -> `gguf` drop order.
            drop(metal_engine);
        } else {
            assert!(
                metal_res.is_err(),
                "Explicit Metal request must return Err when Metal is unavailable"
            );
        }

        // 3. Explicit CUDA / AMD requests MUST fail closed when unavailable (Slice 2 Bug 1).
        if !CudaComputeBackend::probe().is_available() {
            let cuda_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Cuda,
                0,
            );
            assert!(
                cuda_res.is_err(),
                "Explicit CUDA request must fail closed when CUDA is unavailable"
            );
            let cuda_ord_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda:1 gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::CudaOrdinal(1),
                0,
            );
            assert!(
                cuda_ord_res.is_err(),
                "Explicit CUDA ordinal request must fail closed when CUDA is unavailable"
            );
        }
        if !AmdMlirComputeBackend::probe().is_gpu_available() {
            let amd_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open amd gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::AmdMlir,
                0,
            );
            assert!(
                amd_res.is_err(),
                "Explicit AMD MLIR request must fail closed when AMD ROCm/HIP is unavailable"
            );
        }

        // 4. Honest `compute_backend()` gating (Slice 2 Suggestion 2):
        // Micro-Gemma3's largest projection group is FFN (3 * 64 * 128 = 24,576 ops),
        // strictly below `DEFAULT_METAL_MIN_BATCH_OPS` (2,000,000), so Auto MUST
        // report `CpuSimd` when below threshold and report the live GPU only when
        // at least one projection passes the dispatch threshold (threshold = 0).
        let auto_below = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto below-threshold gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Auto,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("Auto below-threshold load");
        assert_eq!(
            auto_below.compute_backend(),
            ComputeBackendKind::CpuSimd,
            "Auto must honestly report CpuSimd when no projection crosses min_batch_ops"
        );

        let auto_eligible = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto eligible gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Auto,
            0,
        )
        .expect("Auto eligible-threshold load");
        let expected_eligible = if MetalComputeBackend::is_available() {
            ComputeBackendKind::AppleMetal
        } else if CudaComputeBackend::probe().is_available() {
            ComputeBackendKind::NvidiaCuda
        } else if AmdMlirComputeBackend::probe().is_gpu_available() {
            ComputeBackendKind::AmdMlirHip
        } else {
            ComputeBackendKind::CpuSimd
        };
        assert_eq!(auto_eligible.compute_backend(), expected_eligible);
    }

    #[test]
    fn micro_gemma3_batched_prefill_matches_single_token_prefill_cpu_and_metal() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // Prompts spanning > CPU_PREFILL_BATCH_SIZE (8), > sliding_window (8),
        // and > METAL_PREFILL_BATCH_SIZE (16) to exercise multi-chunk batching
        // and in-batch SWA wrap-around.
        let prompts = ["abcdefghijklm", "abcdefghijklmnopqr"];

        let mut cpu_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            64,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU engine");

        for &prompt in &prompts {
            let prompt_ids = cpu_engine.tokenizer().encode(prompt);
            assert!(
                prompt_ids.len() > CPU_PREFILL_BATCH_SIZE,
                "prompt `{prompt}` should exceed CPU batch size"
            );

            // Reference: strict single-token prefill + greedy decode.
            cpu_engine.reset_kv();
            for (pos, &tok) in prompt_ids.iter().enumerate() {
                cpu_engine
                    .forward_step(tok, pos, pos + 1 == prompt_ids.len())
                    .expect("single-token CPU prefill");
            }
            let single_logits = cpu_engine.scratch.logits.clone();
            let mut single_tokens = Vec::with_capacity(opts.max_tokens);
            let mut rng = SplitMix64::new(opts.seed);
            let mut next = sample_logits(&cpu_engine.scratch.logits, &opts, &mut rng);
            let mut pos = prompt_ids.len();
            while single_tokens.len() < opts.max_tokens && !cpu_engine.tokenizer().is_eog(next) {
                single_tokens.push(next);
                if single_tokens.len() >= opts.max_tokens {
                    break;
                }
                cpu_engine
                    .forward_step(next, pos, true)
                    .expect("single-token CPU decode");
                pos += 1;
                next = sample_logits(&cpu_engine.scratch.logits, &opts, &mut rng);
            }

            // Batched prefill via `prefill_tokens` + `generate`.
            cpu_engine.reset_kv();
            cpu_engine
                .prefill_tokens(&prompt_ids, 0, true)
                .expect("batched CPU prefill");
            let batch_logits = cpu_engine.scratch.logits.clone();
            let max_diff = single_logits
                .iter()
                .zip(batch_logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-4,
                "CPU batched vs single-token prefill logit max_diff={max_diff:.6e} for `{prompt}`"
            );

            let batch_gen = cpu_engine.generate(prompt, &opts).expect("CPU generate");
            assert_eq!(
                batch_gen.token_ids, single_tokens,
                "CPU batched prefill greedy tokens must match single-token prefill 100%"
            );
        }

        // Also verify Metal multi-token prefill parity when Metal is available.
        if MetalComputeBackend::is_available() {
            let mut metal_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open metal gguf"),
                64,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Metal,
                0,
            )
            .expect("init Metal engine");
            assert_eq!(
                metal_engine.compute_backend(),
                ComputeBackendKind::AppleMetal
            );

            for &prompt in &prompts {
                let prompt_ids = metal_engine.tokenizer().encode(prompt);

                metal_engine.reset_kv();
                for (pos, &tok) in prompt_ids.iter().enumerate() {
                    metal_engine
                        .forward_step(tok, pos, pos + 1 == prompt_ids.len())
                        .expect("single-token Metal prefill");
                }
                let single_logits = metal_engine.scratch.logits.clone();
                let mut single_tokens = Vec::with_capacity(opts.max_tokens);
                let mut rng = SplitMix64::new(opts.seed);
                let mut next = sample_logits(&metal_engine.scratch.logits, &opts, &mut rng);
                let mut pos = prompt_ids.len();
                while single_tokens.len() < opts.max_tokens
                    && !metal_engine.tokenizer().is_eog(next)
                {
                    single_tokens.push(next);
                    if single_tokens.len() >= opts.max_tokens {
                        break;
                    }
                    metal_engine
                        .forward_step(next, pos, true)
                        .expect("single-token Metal decode");
                    pos += 1;
                    next = sample_logits(&metal_engine.scratch.logits, &opts, &mut rng);
                }

                metal_engine.reset_kv();
                metal_engine
                    .prefill_tokens(&prompt_ids, 0, true)
                    .expect("batched Metal prefill");
                let batch_logits = metal_engine.scratch.logits.clone();
                let max_diff = single_logits
                    .iter()
                    .zip(batch_logits.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    max_diff < 1e-3,
                    "Metal batched vs single-token prefill logit max_diff={max_diff:.6e} for `{prompt}`"
                );

                let batch_gen = metal_engine
                    .generate(prompt, &opts)
                    .expect("Metal generate");
                assert_eq!(
                    batch_gen.token_ids, single_tokens,
                    "Metal batched prefill greedy tokens must match single-token prefill 100%"
                );
            }
        }
    }

    #[test]
    fn micro_gemma3_multi_turn_prefix_reuse_bit_exact_including_swa_wrap() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            64,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU engine");

        assert!(NativeCausalModel::supports_prefix_cache(&engine));
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);

        // Scenario A: Within SWA window (window=8), lossless truncation reuses prefix.
        let mut nop = |_: &str| true;
        let (t1_small, reuse_1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcd",
            2,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn 1 within SWA window");
        assert_eq!(reuse_1, 0);
        assert_eq!(t1_small.prompt_tokens, 5);
        assert_eq!(
            NativeCausalModel::cached_prefix_len(&engine),
            engine.kv_stats().seq_len
        );

        let (warm_a, reuse_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcdef",
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Turn 2 within SWA window");
        assert!(
            reuse_a >= 5,
            "expected Turn 2 within SWA window to reuse >= 5 prefix tokens, got {reuse_a}"
        );

        engine.reset_kv();
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        let (cold_a, cold_reuse_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcdef",
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Turn 2 within SWA window");
        assert_eq!(cold_reuse_a, 0);
        assert_eq!(
            warm_a.token_ids, cold_a.token_ids,
            "Warm Turn 2 within SWA window must be bit-exact with cold run"
        );
        assert_eq!(warm_a.text, cold_a.text);

        // Scenario B: Across SWA window wrap-around (window=8) via KvPrefixCheckpoint!
        // Turn 1 has 13 prompt tokens (> 8) and generates 5 tokens (4 fed into KV => seq_len=17 > 8).
        engine.reset_kv();
        let turn1_prompt = "abcdefghijkl";
        let (t1_wrap, reuse_wrap_1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn1_prompt,
            5,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn 1 across SWA wrap");
        assert_eq!(reuse_wrap_1, 0);
        assert_eq!(t1_wrap.prompt_tokens, 13);
        assert!(
            engine.kv_stats().seq_len > engine.config().sliding_window,
            "Turn 1 must wrap SWA window (seq_len={}, window={})",
            engine.kv_stats().seq_len,
            engine.config().sliding_window
        );
        assert_eq!(
            NativeCausalModel::cached_prefix_len(&engine),
            engine.kv_stats().seq_len
        );
        assert!(
            !engine.kv_cache.can_truncate_prefix_losslessly(13),
            "SWA wrap-around must require KvPrefixCheckpoint restoration to rewind to 13"
        );
        assert!(
            engine.cached_prefix_checkpoint.is_some(),
            "SWA model must retain a KvPrefixCheckpoint after Turn 1 prefill"
        );

        // Turn 2 appends follow-up tokens to Turn 1's prompt -> must restore SWA checkpoint!
        let turn2_branch = "abcdefghijklmno";
        let (warm_b, reuse_b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn2_branch,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Turn 2 across SWA wrap");
        assert_eq!(
            reuse_b, 13,
            "Warm Turn 2 must restore all 13 prompt prefix tokens across SWA wrap-around"
        );

        // Cold Turn 2 reference.
        engine.reset_kv();
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        assert!(engine.cached_prefix_checkpoint.is_none());
        let (cold_b, cold_reuse_b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn2_branch,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Turn 2 across SWA wrap");
        assert_eq!(cold_reuse_b, 0);
        assert_eq!(
            warm_b.token_ids, cold_b.token_ids,
            "Warm Turn 2 across SWA wrap-around must produce 100% bit-exact tokens vs cold run"
        );
        assert_eq!(warm_b.text, cold_b.text);

        // Scenario C: Multi-turn conversation appending Turn 1's response + user follow-up
        // across SWA wrap-around (exact tip continuation or checkpoint fallback).
        engine.reset_kv();
        let (t1_chat, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn1_prompt,
            4,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Chat Turn 1");
        let turn2_chat = format!("{turn1_prompt}{}xyz", t1_chat.text);
        let (warm_c, reuse_c) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            &turn2_chat,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Chat Turn 2");
        assert!(
            reuse_c >= 13,
            "Chat Turn 2 must reuse >= 13 prefix tokens across SWA wrap, got {reuse_c}"
        );

        engine.reset_kv();
        let (cold_c, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            &turn2_chat,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Chat Turn 2");
        assert_eq!(
            warm_c.token_ids, cold_c.token_ids,
            "Warm Chat Turn 2 must produce 100% bit-exact tokens vs cold run"
        );
        assert_eq!(warm_c.text, cold_c.text);

        // Verify `reset_kv()` fully invalidates cached prefix metadata.
        engine.reset_kv();
        assert_eq!(engine.cached_prefix_len(), 0);
        assert!(engine.cached_prompt_tokens.is_empty());
        assert!(engine.cached_prefix_checkpoint.is_none());
    }

    #[test]
    fn matrix_slice_single_chunk_check_catches_chunk_straddling() {
        // Single-chunk weight slab: any valid sub-slice fits.
        assert!(matrix_slice_fits_single_chunk(0, 1024, 65536, 1, 65536));
        assert!(matrix_slice_fits_single_chunk(
            32768, 65536, 65536, 1, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(
            32768, 65537, 65536, 1, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(1024, 1024, 65536, 1, 65536));

        // Multi-chunk weight slab (chunk_cap = 65536, total = 131072):
        // slices inside chunk 0 or chunk 1 pass; slices straddling 65536 are rejected.
        assert!(matrix_slice_fits_single_chunk(0, 65536, 131072, 2, 65536));
        assert!(matrix_slice_fits_single_chunk(
            65536, 131072, 131072, 2, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(
            65500, 65600, 131072, 2, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(0, 131072, 131072, 2, 65536));

        // Verify CUDA/AMD sub-buffer offset alignment table.
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::F32), 4);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::F16), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Bf16), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q8_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q4_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Ptq1_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q4K), 1);
    }
}
