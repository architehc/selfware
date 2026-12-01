//! Pure-Rust in-process Tier 4 **Inkling-2-Mini** (`inkling2_loop`) neural
//! inference engine (`EngineKind::InProcessRust`).
//!
//! Implements the exact upstream `llama.cpp` (`b12859`) `llama_model_inkling2`
//! and `llama_model_inkling2_loop` forward graph directly over a zero-copy
//! memory-mapped GGUF v2/v3 file with zero external ML binaries and zero new
//! Cargo dependencies:
//! - Token embedding lookup (`token_embd.weight`, `BF16` or any supported quant)
//!   followed by `token_embd_norm.weight` RMSNorm
//! - **Looped transformer core**: `n_phys` physical layers (`24` in
//!   `Inkling-2-Mini`) expanded into `n_slot = n_phys + (n_passes - 1) *
//!   (core_end - core_start)` logical cache slots (`48`) where looped passes
//!   share read-only `mmap` physical weights while EVERY logical slot owns its
//!   own paged KV cache and 4-stream causal `ShortConv` recurrent ring buffer
//! - **Attention Residuals**: depthwise softmax mixing (`mix(blocks, cur, query)`)
//!   over RMS-normalized block boundaries (`attn_res.block_size = 6`) for
//!   attention (`1` query on SWA layers, `3` separate Q/K/V queries on full
//!   attention layers), MoE (`ffn_res_query`), and final output
//!   (`output_res_query`)
//! - **Cross-pass Loop Control Modulation** (`pass > 0`): 4-query attention over
//!   the previous pass's block bank (`loop_msg_query`) feeding low-rank
//!   `tanh`-gated forget/gain residual controllers (`loop_{q,k,v,ffn}_ctrl_*`)
//! - **Positionless Hybrid Attention with Learned Relative-Position Bias &
//!   Per-Query Attention Sinks**: zero RoPE (`rope.dimension_count = 0`), L2
//!   norm-clipped Q/K/R projections (`attn_q_clip`, `attn_rel_clip`),
//!   unweighted per-head V RMSNorm, log-scaled position temperature `tau` on
//!   full-attention layers, causal static + input-dependent dynamic short
//!   convolutions (`attn_{k,v}_conv`, `attn_{k,v}_conv_proj`, `attn_post_conv`,
//!   `ffn_post_conv`), per-element sigmoid output gating (`attn_gate`), and
//!   lazy paged quantized [`KvCache`] (`F32`, `F16`, `Q8_0`, `RotatedQ4_0`)
//! - **Zero-Copy Sparse MoE with SiTU Activation**: `F32` router + sigmoid
//!   gating + unbiased top-K selection with `exp_probs_b.bias`, `1e-20`
//!   renormalization, `expert_weights_scale`, exact SiTU-GLU activation
//!   (`beta * tanh(gate/beta) * sigmoid(gate) * lb * tanh(up/lb)`), optional
//!   shared expert (`shexp`), zero-copy per-expert byte slicing into the
//!   `mmap`'d 3D tensors (`IQ1_S`, `IQ1_M`, `IQ2_XXS`, `IQ2_XS`, `IQ2_S`,
//!   `IQ3_XXS`, `Q2_0`, `IQ4_NL`) so cold experts are never paged into RAM,
//!   and [`MoeResidencyPlanner`] activation heat telemetry
//! - **Final Logit Softcapping & Unpadded Vocabulary Projection**: computes
//!   only the `vocab_size_unpadded` live rows of `output.weight` and applies
//!   `cap * tanh(logit / cap)`
//! - Persistent `std::thread` dynamic-tiled matvec worker pool reusing a single
//!   pre-allocated [`Q8_0Activation`] buffer across all 48 logical passes.

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::gguf_loader::{GgufArray, GgufModelFile, GgufTokenizer, GgufValue};
use super::gguf_preflight::GgmlType;
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, row_byte_size, uses_q8_0_activation, vec_dot_row_q8_0, Q8_0Activation,
};
use super::kv_cache::{
    resolve_auto_kv_plan, KvCache, KvCacheStats, KvLayerSpec, KvPrecision, ShortConvState,
};
use super::moe_residency::{ExpertKey, MoeResidencyPlanner, ResidencyTelemetry};
use super::native_gemma3::{NativeGenOptions, NativeGenResult};
use super::native_server::{NativeCausalModel, NativeChatMessage, NativeStreamResult};
use super::quant_kernels::{detect_cpu_isa, dot_f32_slice, CpuIsa};
use super::EngineKind;

/// Hardcoded RMSNorm epsilon used inside Inkling-2's `mix_stack` and loop
/// `control` gates (matching `ref_inkling2.cpp` lines 182 and 266).
const MIX_AND_CTRL_RMS_EPS: f32 = 1e-6;

/// Expert routing renormalization epsilon (`hparams.expert_weights_norm_eps`
/// in `ref_inkling2.cpp` line 57).
const EXPERT_WEIGHTS_NORM_EPS: f32 = 1e-20;

/// Maximum expanded logical cache slots permitted (matching `LLAMA_MAX_LAYERS`).
const MAX_LOGICAL_SLOTS: usize = 512;

/// Number of per-layer loop controllers (`Q`, `K`, `V`, `FFN`).
const LOOP_CTRL_COUNT: usize = 4;
const LOOP_CTRL_Q: usize = 0;
const LOOP_CTRL_K: usize = 1;
const LOOP_CTRL_V: usize = 2;
const LOOP_CTRL_FFN: usize = 3;

// ============================================================================
// Inkling-2 Looped Architecture Configuration
// ============================================================================

/// Architectural hyperparameters parsed from an `inkling2_loop` GGUF header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inkling2Config {
    /// Canonical GGUF architecture string (`"inkling2_loop"`).
    pub architecture: String,
    /// Optional human-readable model name from `general.name`.
    pub model_name: Option<String>,
    /// Number of physical transformer blocks stored in the GGUF (`block_count`, e.g. `24`).
    pub n_phys: usize,
    /// Number of expanded logical cache slots (`n_phys + (n_passes - 1) * (core_end - core_start)`, e.g. `48`).
    pub n_slot: usize,
    /// Model hidden dimension (`embedding_length`, e.g. `2304`).
    pub n_embd: usize,
    /// Per-physical-layer query head count (`attention.head_count`).
    pub n_head: Vec<usize>,
    /// Per-physical-layer KV head count (`attention.head_count_kv`).
    pub n_head_kv: Vec<usize>,
    /// Attention key head dimension (`attention.key_length`).
    pub head_dim_k: usize,
    /// Attention value head dimension (`attention.value_length`; equal to `head_dim_k`).
    pub head_dim_v: usize,
    /// Per-physical-layer sliding-window flag (`true` = SWA, `false` = full attention).
    pub sliding_window_pattern: Vec<bool>,
    /// Sliding-window capacity in tokens (`attention.sliding_window`, e.g. `1024`).
    pub sliding_window: usize,
    /// RMSNorm epsilon (`attention.layer_norm_rms_epsilon`, e.g. `1e-6`).
    pub rms_eps: f32,
    /// Q and K per-head L2 norm clip threshold (`attention.qk_clip`).
    pub qk_clip: f32,
    /// Relative-position feature dimension (`attention.relative_length`, e.g. `16`).
    pub n_relative: usize,
    /// Relative-position bias table extent for full-attention layers (`attention.relative_extent`, e.g. `1024`).
    pub n_relative_extent: usize,
    /// Relative-position query per-head L2 norm clip threshold (`attention.relative_clip`, e.g. `8.0`).
    pub relative_clip: f32,
    /// Position floor for full-attention log-scaling (`attention.log_scale_floor`, e.g. `8192`).
    pub log_scale_floor: usize,
    /// Log-scale slope alpha for full-attention Q and R (`attention.log_scale_alpha`, e.g. `0.1`).
    pub log_scale_alpha: f32,
    /// Attention-residual block boundary stride (`attn_res.block_size`, e.g. `6`).
    pub attn_res_block_size: usize,
    /// Causal short-convolution kernel length (`shortconv.l_cache`, e.g. `4`).
    pub shortconv_l_cache: usize,
    /// Total routed experts per MoE layer (`expert_count`, e.g. `128`).
    pub n_expert: usize,
    /// Per-physical-layer active experts routed per token (`expert_used_count`, e.g. `8`).
    pub n_expert_used: Vec<usize>,
    /// Per-physical-layer expert FFN intermediate dimension (`expert_feed_forward_length`, e.g. `1152`).
    pub n_ff_exp: Vec<usize>,
    /// SiTU gate tanh soft-cap beta (`activation.situ_beta`, e.g. `4.0`).
    pub situ_beta: f32,
    /// SiTU linear/up tanh soft-cap beta (`activation.situ_linear_beta`, e.g. `25.0`).
    pub situ_linear_beta: f32,
    /// Optional routed expert weight scaling multiplier (`expert_weights_scale`, e.g. `8.0`).
    pub expert_weights_scale: f32,
    /// Optional final logit softcapping threshold (`final_logit_softcapping`, e.g. `30.0`, `0.0` = disabled).
    pub final_logit_softcapping: f32,
    /// First physical layer index of the looped core (`loop.start`, e.g. `6`).
    pub core_start: usize,
    /// Exclusive end physical layer index of the looped core (`loop.end`, e.g. `18`).
    pub core_end: usize,
    /// Number of loop passes over `[core_start, core_end)` (`loop.count`, e.g. `3`).
    pub n_passes: usize,
    /// Low-rank bottleneck width of the cross-pass loop controllers (`loop.gate_rank`, e.g. `64`).
    pub gate_rank: usize,
    /// Whether variable pass count is enabled (`loop.varying`, default `false`).
    pub varying: bool,
    /// Padded vocabulary size of `token_embd.weight` and `output.weight` (`vocab_size`, e.g. `201024`).
    pub vocab_size_padded: usize,
    /// True unpadded tokenizer vocabulary size (`vocab_size_unpadded`, e.g. `200058`).
    pub vocab_size_unpadded: usize,
    /// Training context window declared in GGUF metadata (`context_length`).
    pub context_length_train: usize,
    /// Effective active context limit enforced by this engine instance.
    pub max_context: usize,
}

impl Inkling2Config {
    /// Map a logical cache slot `il in 0..n_slot` to its physical weight layer
    /// index `0..n_phys` (exact match to `llama_model_inkling2_loop::layer_phys`).
    #[inline]
    pub fn layer_phys(&self, il: usize) -> usize {
        if il < self.n_phys {
            il
        } else {
            self.core_start + (il - self.n_phys) % (self.core_end - self.core_start)
        }
    }

    /// Returns `true` if logical or physical layer `il` uses sliding-window
    /// attention (`false` for full-context attention).
    #[inline]
    pub fn is_swa_slot(&self, il: usize) -> bool {
        let p = self.layer_phys(il);
        self.sliding_window_pattern.get(p).copied().unwrap_or(false)
    }

    /// Count of physical sliding-window attention layers.
    pub fn num_phys_swa_layers(&self) -> usize {
        self.sliding_window_pattern.iter().filter(|&&b| b).count()
    }

    /// Count of physical full-context attention layers.
    pub fn num_phys_full_layers(&self) -> usize {
        self.sliding_window_pattern.iter().filter(|&&b| !b).count()
    }

    /// Count of expanded logical sliding-window cache slots (`0..n_slot`).
    pub fn num_slot_swa_layers(&self) -> usize {
        (0..self.n_slot).filter(|&il| self.is_swa_slot(il)).count()
    }

    /// Count of expanded logical full-context cache slots (`0..n_slot`).
    pub fn num_slot_full_layers(&self) -> usize {
        (0..self.n_slot).filter(|&il| !self.is_swa_slot(il)).count()
    }

    /// Combined causal short-convolution channel width (`2 * n_embd_k_gqa + 2 * n_embd`)
    /// for physical layer `p`.
    #[inline]
    pub fn conv_channels_phys(&self, p: usize) -> usize {
        2 * self.n_head_kv[p] * self.head_dim_k + 2 * self.n_embd
    }

    fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?
            .to_string();
        ensure!(
            arch.eq_ignore_ascii_case("inkling2_loop"),
            "NativeInkling2Engine only supports `inkling2_loop` architecture, got `{arch}`"
        );
        let pfx = arch.as_str();

        let n_phys = gguf
            .kv_u32(&format!("{pfx}.block_count"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.block_count`"))?
            as usize;
        let n_embd = gguf
            .kv_u32(&format!("{pfx}.embedding_length"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.embedding_length`"))?
            as usize;
        ensure!(n_phys > 0, "{pfx}.block_count must be > 0");
        ensure!(n_embd > 0, "{pfx}.embedding_length must be > 0");

        let n_head = parse_usize_layer_array(gguf, &format!("{pfx}.attention.head_count"), n_phys)
            .with_context(|| format!("parsing `{pfx}.attention.head_count`"))?;
        let n_head_kv =
            parse_usize_layer_array(gguf, &format!("{pfx}.attention.head_count_kv"), n_phys)
                .with_context(|| format!("parsing `{pfx}.attention.head_count_kv`"))?;

        let head_dim_k = gguf
            .kv_u32(&format!("{pfx}.attention.key_length"))
            .map(|v| v as usize)
            .unwrap_or_else(|| n_embd / n_head[0].max(1));
        let head_dim_v = gguf
            .kv_u32(&format!("{pfx}.attention.value_length"))
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k == head_dim_v,
            "inkling2_loop requires positive equal key ({head_dim_k}) and value ({head_dim_v}) head dims"
        );

        let rms_eps = gguf
            .kv_f32(&format!("{pfx}.attention.layer_norm_rms_epsilon"))
            .ok_or_else(|| {
                anyhow::anyhow!("GGUF missing `{pfx}.attention.layer_norm_rms_epsilon`")
            })?;
        let qk_clip = gguf
            .kv_f32(&format!("{pfx}.attention.qk_clip"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.qk_clip`"))?;
        let attn_res_block_size = gguf
            .kv_u32(&format!("{pfx}.attn_res.block_size"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attn_res.block_size`"))?
            as usize;
        let shortconv_l_cache = gguf
            .kv_u32(&format!("{pfx}.shortconv.l_cache"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.shortconv.l_cache`"))?
            as usize;

        let n_relative = gguf
            .kv_u32(&format!("{pfx}.attention.relative_length"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.relative_length`"))?
            as usize;
        let n_relative_extent = gguf
            .kv_u32(&format!("{pfx}.attention.relative_extent"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.relative_extent`"))?
            as usize;
        let relative_clip = gguf
            .kv_f32(&format!("{pfx}.attention.relative_clip"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.relative_clip`"))?;
        let log_scale_floor = gguf
            .kv_u32(&format!("{pfx}.attention.log_scale_floor"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.log_scale_floor`"))?
            as usize;
        let log_scale_alpha = gguf
            .kv_f32(&format!("{pfx}.attention.log_scale_alpha"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.log_scale_alpha`"))?;

        let vocab_size_padded = gguf
            .kv_u32(&format!("{pfx}.vocab_size"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.vocab_size`"))?
            as usize;
        let vocab_size_unpadded = gguf
            .kv_u32(&format!("{pfx}.vocab_size_unpadded"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.vocab_size_unpadded`"))?
            as usize;

        let n_expert = gguf
            .kv_u32(&format!("{pfx}.expert_count"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.expert_count`"))?
            as usize;
        let n_expert_used =
            parse_usize_layer_array(gguf, &format!("{pfx}.expert_used_count"), n_phys)
                .with_context(|| format!("parsing `{pfx}.expert_used_count`"))?;
        let n_ff_exp = if gguf
            .metadata()
            .contains_key(&format!("{pfx}.expert_feed_forward_length"))
        {
            parse_usize_layer_array(gguf, &format!("{pfx}.expert_feed_forward_length"), n_phys)
                .with_context(|| format!("parsing `{pfx}.expert_feed_forward_length`"))?
        } else {
            parse_usize_layer_array(gguf, &format!("{pfx}.feed_forward_length"), n_phys)
                .with_context(|| format!("parsing `{pfx}.feed_forward_length`"))?
        };

        let situ_beta = gguf
            .kv_f32(&format!("{pfx}.activation.situ_beta"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.activation.situ_beta`"))?;
        let situ_linear_beta = gguf
            .kv_f32(&format!("{pfx}.activation.situ_linear_beta"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.activation.situ_linear_beta`"))?;
        let expert_weights_scale = gguf
            .kv_f32(&format!("{pfx}.expert_weights_scale"))
            .unwrap_or(0.0);
        let final_logit_softcapping = gguf
            .kv_f32(&format!("{pfx}.final_logit_softcapping"))
            .unwrap_or(0.0);

        let sliding_window = gguf
            .kv_u32(&format!("{pfx}.attention.sliding_window"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.attention.sliding_window`"))?
            as usize;
        let sliding_window_pattern = parse_bool_layer_array(
            gguf,
            &format!("{pfx}.attention.sliding_window_pattern"),
            n_phys,
        )
        .with_context(|| format!("parsing `{pfx}.attention.sliding_window_pattern`"))?;

        ensure!(
            n_relative > 0
                && n_relative_extent > 0
                && sliding_window > 0
                && attn_res_block_size > 0
                && log_scale_floor > 0
                && (2..=64).contains(&shortconv_l_cache)
                && n_relative_extent <= i32::MAX as usize
                && sliding_window <= i32::MAX as usize
                && vocab_size_unpadded > 0
                && vocab_size_unpadded <= vocab_size_padded,
            "inkling2_loop: invalid dimensions, vocabulary, or layer pattern"
        );

        for (label, value) in [
            ("rms_eps", rms_eps),
            ("qk_clip", qk_clip),
            ("relative_clip", relative_clip),
            ("situ_beta", situ_beta),
            ("situ_linear_beta", situ_linear_beta),
        ] {
            ensure!(
                value.is_finite() && value > 0.0,
                "inkling2_loop: `{label}` must be finite and positive, got {value}"
            );
        }
        ensure!(
            log_scale_alpha.is_finite() && log_scale_alpha >= 0.0,
            "inkling2_loop: invalid log_scale_alpha {log_scale_alpha}"
        );
        ensure!(
            expert_weights_scale.is_finite(),
            "inkling2_loop: expert_weights_scale must be finite"
        );
        ensure!(
            final_logit_softcapping.is_finite() && final_logit_softcapping >= 0.0,
            "inkling2_loop: final_logit_softcapping must be finite and >= 0"
        );

        let mut max_conv_channels = 0u64;
        for l in 0..n_phys {
            ensure!(
                n_head_kv[l] > 0
                    && n_head[l] > 0
                    && n_head[l].is_multiple_of(n_head_kv[l])
                    && n_expert_used[l] > 0
                    && n_expert_used[l] <= n_expert
                    && n_ff_exp[l] > 0,
                "inkling2_loop: invalid attention or expert dimensions on physical layer {l}"
            );
            let ch = 2u64 * (n_head_kv[l] as u64) * (head_dim_k as u64) + 2u64 * (n_embd as u64);
            max_conv_channels = max_conv_channels.max(ch);
        }
        ensure!(
            max_conv_channels.saturating_mul((shortconv_l_cache - 1) as u64) <= u32::MAX as u64,
            "inkling2_loop: convolution state is too large"
        );

        // Loop hyperparameters (`ref_inkling2_loop.cpp` lines 10-27).
        let core_start = gguf
            .kv_u32(&format!("{pfx}.loop.start"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.loop.start`"))?
            as usize;
        let core_end = gguf
            .kv_u32(&format!("{pfx}.loop.end"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.loop.end`"))?
            as usize;
        let n_passes = gguf
            .kv_u32(&format!("{pfx}.loop.count"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.loop.count`"))?
            as usize;
        let gate_rank = gguf
            .kv_u32(&format!("{pfx}.loop.gate_rank"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{pfx}.loop.gate_rank`"))?
            as usize;
        let varying = gguf
            .kv_bool(&format!("{pfx}.loop.varying"))
            .unwrap_or(false);

        let min_passes = if varying { 1 } else { 2 };
        ensure!(
            n_passes >= min_passes
                && gate_rank > 0
                && core_start > 0
                && core_start < core_end
                && core_end <= n_phys
                && core_start.is_multiple_of(attn_res_block_size)
                && core_end.is_multiple_of(attn_res_block_size),
            "inkling2_loop: invalid loop core [{core_start}, {core_end}) with block_size \
             {attn_res_block_size}, {n_passes} passes, gate_rank {gate_rank} for {n_phys} layers"
        );

        let n_slot = n_phys
            .checked_add(
                (n_passes - 1)
                    .checked_mul(core_end - core_start)
                    .ok_or_else(|| anyhow::anyhow!("inkling2_loop: n_slot overflow"))?,
            )
            .ok_or_else(|| anyhow::anyhow!("inkling2_loop: n_slot overflow"))?;
        ensure!(
            n_slot <= MAX_LOGICAL_SLOTS,
            "inkling2_loop: {n_slot} cache slots exceed maximum {MAX_LOGICAL_SLOTS}"
        );

        let context_length_train = gguf
            .kv_u32(&format!("{pfx}.context_length"))
            .map(|v| v as usize)
            .unwrap_or(1_048_576)
            .max(1);
        let max_context = requested_max_context.max(1).min(context_length_train);

        Ok(Self {
            architecture: arch,
            model_name: gguf.kv_str("general.name").map(str::to_string),
            n_phys,
            n_slot,
            n_embd,
            n_head,
            n_head_kv,
            head_dim_k,
            head_dim_v,
            sliding_window_pattern,
            sliding_window,
            rms_eps,
            qk_clip,
            n_relative,
            n_relative_extent,
            relative_clip,
            log_scale_floor,
            log_scale_alpha,
            attn_res_block_size,
            shortconv_l_cache,
            n_expert,
            n_expert_used,
            n_ff_exp,
            situ_beta,
            situ_linear_beta,
            expert_weights_scale,
            final_logit_softcapping,
            core_start,
            core_end,
            n_passes,
            gate_rank,
            varying,
            vocab_size_padded,
            vocab_size_unpadded,
            context_length_train,
            max_context,
        })
    }
}

fn parse_usize_layer_array(gguf: &GgufModelFile, key: &str, n_layers: usize) -> Result<Vec<usize>> {
    let val = gguf
        .metadata()
        .get(key)
        .ok_or_else(|| anyhow::anyhow!("GGUF missing `{key}`"))?;
    let out: Vec<usize> = match val {
        GgufValue::Array(arr) => match arr {
            GgufArray::U32(v) => v.iter().map(|&x| x as usize).collect(),
            GgufArray::I32(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("negative value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::U64(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("overflow value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::I64(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("invalid value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::U16(v) => v.iter().map(|&x| usize::from(x)).collect(),
            GgufArray::U8(v) => v.iter().map(|&x| usize::from(x)).collect(),
            other => bail!("GGUF `{key}` has unsupported array element type {other:?}"),
        },
        other => {
            let scalar = other.as_u64().ok_or_else(|| {
                anyhow::anyhow!("GGUF `{key}` is neither an array nor an integer")
            })?;
            let v = usize::try_from(scalar)
                .map_err(|_| anyhow::anyhow!("GGUF `{key}` value {scalar} overflows usize"))?;
            vec![v; n_layers]
        }
    };
    ensure!(
        out.len() == n_layers,
        "GGUF `{key}` length {} != block_count {n_layers}",
        out.len()
    );
    Ok(out)
}

fn parse_bool_layer_array(gguf: &GgufModelFile, key: &str, n_layers: usize) -> Result<Vec<bool>> {
    let val = gguf
        .metadata()
        .get(key)
        .ok_or_else(|| anyhow::anyhow!("GGUF missing `{key}`"))?;
    let out: Vec<bool> = match val {
        GgufValue::Array(arr) => match arr {
            GgufArray::Bool(v) => v.clone(),
            GgufArray::U8(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::I8(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::U32(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::I32(v) => v.iter().map(|&x| x != 0).collect(),
            other => bail!("GGUF `{key}` has unsupported boolean array type {other:?}"),
        },
        other => bail!("GGUF `{key}` must be a boolean array, got {other:?}"),
    };
    ensure!(
        out.len() == n_layers,
        "GGUF `{key}` length {} != block_count {n_layers}",
        out.len()
    );
    Ok(out)
}

// ============================================================================
// Zero-Copy Validated 2D & 3D Tensor Descriptors + Layer Weights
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
        let row_bytes = row_byte_size(info.qtype, expected_in_cols)
            .with_context(|| format!("validating matrix `{name}` quantization layout"))?;
        let expected_total = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` total byte length overflow"))?;
        ensure!(
            range.len() == expected_total,
            "tensor `{name}` slice length {} != expected {expected_total}",
            range.len()
        );
        Ok(Self {
            range,
            qtype: info.qtype,
            in_cols: expected_in_cols,
            out_rows: expected_out_rows,
            row_bytes,
        })
    }

    /// Return a zero-copy row prefix view `[0..keep_rows]` (used to drop
    /// padded rows of `output.weight` past `vocab_size_unpadded`).
    fn slice_rows(&self, keep_rows: usize) -> Result<Self> {
        ensure!(
            keep_rows <= self.out_rows,
            "slice_rows {keep_rows} exceeds out_rows {}",
            self.out_rows
        );
        let kept_bytes = keep_rows
            .checked_mul(self.row_bytes)
            .ok_or_else(|| anyhow::anyhow!("slice_rows byte length overflow"))?;
        Ok(Self {
            range: self.range.start..self.range.start + kept_bytes,
            qtype: self.qtype,
            in_cols: self.in_cols,
            out_rows: keep_rows,
            row_bytes: self.row_bytes,
        })
    }
}

/// Zero-copy 3D MoE expert weight tensor `[in_cols, out_rows, n_experts]`
/// backed directly by the `mmap`'d GGUF file. Slicing expert `e` touches ZERO
/// bytes of any unselected expert.
#[derive(Debug, Clone)]
struct ExpertTensor3DRef {
    range: Range<usize>,
    qtype: GgmlType,
    in_cols: usize,
    out_rows: usize,
    n_experts: usize,
    row_bytes: usize,
    expert_stride_bytes: usize,
}

impl ExpertTensor3DRef {
    fn resolve(
        gguf: &GgufModelFile,
        name: &str,
        expected_in_cols: usize,
        expected_out_rows: usize,
        expected_experts: usize,
    ) -> Result<Self> {
        let (info, range) = gguf.tensor_range(name)?;
        ensure!(
            info.dims.len() == 3
                && info.dims[0] == expected_in_cols as u64
                && info.dims[1] == expected_out_rows as u64
                && info.dims[2] == expected_experts as u64,
            "3D expert tensor `{name}` has dims {:?}, expected [{expected_in_cols}, {expected_out_rows}, {expected_experts}]",
            info.dims
        );
        let row_bytes = row_byte_size(info.qtype, expected_in_cols)
            .with_context(|| format!("validating 3D expert tensor `{name}` quant layout"))?;
        let expert_stride_bytes = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("3D expert tensor `{name}` stride overflow"))?;
        let expected_total = expert_stride_bytes
            .checked_mul(expected_experts)
            .ok_or_else(|| anyhow::anyhow!("3D expert tensor `{name}` total byte overflow"))?;
        ensure!(
            range.len() == expected_total,
            "3D expert tensor `{name}` byte length {} != expected {expected_total}",
            range.len()
        );
        Ok(Self {
            range,
            qtype: info.qtype,
            in_cols: expected_in_cols,
            out_rows: expected_out_rows,
            n_experts: expected_experts,
            row_bytes,
            expert_stride_bytes,
        })
    }

    #[inline]
    fn expert_matrix(&self, expert_idx: usize) -> MatrixRef {
        debug_assert!(expert_idx < self.n_experts);
        let start = self.range.start + expert_idx * self.expert_stride_bytes;
        MatrixRef {
            range: start..start + self.expert_stride_bytes,
            qtype: self.qtype,
            in_cols: self.in_cols,
            out_rows: self.out_rows,
            row_bytes: self.row_bytes,
        }
    }
}

fn load_1d_f32(gguf: &GgufModelFile, name: &str, expected_len: usize) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 1 && info.dims[0] == expected_len as u64,
        "1D tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing 1D tensor `{name}`"))?;
    Ok(out)
}

/// Load a 2D tensor `[ne0, ne1]` (or 1D `[ne0]` when `expected_ne1 == 1`) into
/// contiguous row-major `Vec<f32>` of length `ne1 * ne0` (row `r` at
/// `[r * ne0 .. (r + 1) * ne0]`).
fn load_2d_rows_f32(
    gguf: &GgufModelFile,
    name: &str,
    expected_ne0: usize,
    expected_ne1: usize,
) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    let valid_dims = if expected_ne1 == 1 {
        (info.dims.len() == 1 && info.dims[0] == expected_ne0 as u64)
            || (info.dims.len() == 2 && info.dims[0] == expected_ne0 as u64 && info.dims[1] == 1)
    } else {
        info.dims.len() == 2
            && info.dims[0] == expected_ne0 as u64
            && info.dims[1] == expected_ne1 as u64
    };
    ensure!(
        valid_dims,
        "2D tensor `{name}` has dims {:?}, expected [{expected_ne0}, {expected_ne1}]",
        info.dims
    );
    let row_bytes = row_byte_size(info.qtype, expected_ne0)
        .with_context(|| format!("validating 2D F32 tensor `{name}`"))?;
    let expected_total = row_bytes
        .checked_mul(expected_ne1)
        .ok_or_else(|| anyhow::anyhow!("2D tensor `{name}` size overflow"))?;
    ensure!(
        raw.len() == expected_total,
        "2D tensor `{name}` byte length {} != expected {expected_total}",
        raw.len()
    );
    let mut out = vec![0.0f32; expected_ne1 * expected_ne0];
    for r in 0..expected_ne1 {
        let src = &raw[r * row_bytes..(r + 1) * row_bytes];
        let dst = &mut out[r * expected_ne0..(r + 1) * expected_ne0];
        dequantize_row(info.qtype, src, dst)
            .with_context(|| format!("dequantizing `{name}` row {r}"))?;
    }
    Ok(out)
}

/// Load a short-convolution kernel `[l_cache, n_channels]` and transpose into
/// tap-major `[l_cache][n_channels]` so hot channel loops vectorize cleanly.
fn load_shortconv_kernel_tap_major(
    gguf: &GgufModelFile,
    name: &str,
    l_cache: usize,
    n_channels: usize,
) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 2 && info.dims[0] == l_cache as u64 && info.dims[1] == n_channels as u64,
        "ShortConv kernel `{name}` has dims {:?}, expected [{l_cache}, {n_channels}]",
        info.dims
    );
    let row_bytes = row_byte_size(info.qtype, l_cache)
        .with_context(|| format!("validating ShortConv kernel `{name}`"))?;
    let expected_total = row_bytes
        .checked_mul(n_channels)
        .ok_or_else(|| anyhow::anyhow!("ShortConv kernel `{name}` size overflow"))?;
    ensure!(
        raw.len() == expected_total,
        "ShortConv kernel `{name}` byte length {} != expected {expected_total}",
        raw.len()
    );

    let mut tap_major = vec![0.0f32; l_cache * n_channels];
    let mut row_buf = vec![0.0f32; l_cache];
    for ch in 0..n_channels {
        let off = ch * row_bytes;
        dequantize_row(info.qtype, &raw[off..off + row_bytes], &mut row_buf)
            .with_context(|| format!("dequantizing `{name}` channel {ch}"))?;
        for tap in 0..l_cache {
            tap_major[tap * n_channels + ch] = row_buf[tap];
        }
    }
    Ok(tap_major)
}

enum AttnNormVariant {
    /// Sliding-window layer: shared `attn_norm.weight`.
    Swa { attn_norm: Vec<f32> },
    /// Full-attention layer: separate Q/K/V input norms + dynamic K/V conv projections.
    Full {
        q_inp_norm: Vec<f32>,
        k_inp_norm: Vec<f32>,
        v_inp_norm: Vec<f32>,
        k_conv_proj: MatrixRef,
        v_conv_proj: MatrixRef,
    },
}

struct OptionalSharedExpert {
    gate: MatrixRef,
    up: MatrixRef,
    down: MatrixRef,
}

struct Inkling2LayerWeights {
    n_head: usize,
    n_head_kv: usize,
    n_expert_used: usize,
    n_ff_exp: usize,
    is_swa: bool,
    n_extent: usize,
    // Attention projections
    wq: MatrixRef,
    wk: MatrixRef,
    wv: MatrixRef,
    wo: MatrixRef,
    wqkv_gate: MatrixRef,
    attn_q_clip: Vec<f32>,
    attn_sink_proj: MatrixRef,
    // Relative-position bias
    attn_rel: MatrixRef,
    attn_rel_bias: Vec<f32>,
    attn_rel_clip: Vec<f32>,
    // 4 short convolutions (tap-major `[l_cache][n_channels]`)
    attn_k_conv: Vec<f32>,
    attn_v_conv: Vec<f32>,
    attn_post_conv: Vec<f32>,
    ffn_post_conv: Vec<f32>,
    // SWA vs Full-attention input norms (+ dynamic conv projections)
    attn_norms: AttnNormVariant,
    // Attention residual queries (`None` for layer 0; 1 query for SWA, 3 for Full)
    attn_res_query: Option<Vec<f32>>,
    ffn_res_query: Vec<f32>,
    // Sparse MoE
    ffn_norm: Vec<f32>,
    ffn_gate_inp: MatrixRef,
    ffn_exp_probs_b: Option<Vec<f32>>,
    ffn_gate_up_exps: ExpertTensor3DRef,
    ffn_down_exps: ExpertTensor3DRef,
    shared_expert: Option<OptionalSharedExpert>,
}

struct LoopLayerWeights {
    /// `[4][n_embd]` queries for `[Q, K, V, FFN]` cross-pass messages.
    msg_query: Vec<f32>,
    ctrl_down: [MatrixRef; LOOP_CTRL_COUNT],
    ctrl_gain: [MatrixRef; LOOP_CTRL_COUNT],
    ctrl_forget: [MatrixRef; LOOP_CTRL_COUNT],
}

// ============================================================================
// Persistent Dynamic-Tiled std::thread Matvec Worker Pool (Zero Allocations)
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
    tile_rows: usize,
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
    next_row: AtomicUsize,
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

/// Dynamically claim disjoint row tiles via `next_row` and run fast quantized
/// dot products (`vec_dot_row_q8_0`) so heterogeneous P+E CPU cores stay load-
/// balanced with zero per-call heap allocations.
///
/// # Safety
/// Caller guarantees `w`, `x`, `act_q8`, and `out` remain live for the entire
/// duration of the job (`done_cv` barrier), and `next_row` hands out strictly
/// disjoint row intervals `[start, end)` so output sub-slices never alias.
unsafe fn execute_matvec_dynamic(job: MatvecJob, next_row: &AtomicUsize) -> bool {
    let w = std::slice::from_raw_parts(job.w_ptr as *const u8, job.w_len);
    let x = std::slice::from_raw_parts(job.x_ptr as *const f32, job.x_len);
    let act_q8 = &*(job.act_q8_ptr as *const Q8_0Activation);

    loop {
        let start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
        if start >= job.total_rows {
            return true;
        }
        let end = (start + job.tile_rows).min(job.total_rows);
        let out_chunk =
            std::slice::from_raw_parts_mut((job.out_ptr as *mut f32).add(start), end - start);

        for (local_i, slot) in out_chunk.iter_mut().enumerate() {
            let row = start + local_i;
            let row_off = row * job.row_bytes;
            let row_slice = &w[row_off..row_off + job.row_bytes];
            match vec_dot_row_q8_0(job.qtype, row_slice, x, act_q8, job.isa) {
                Ok(val) => *slot = val,
                Err(_) => return false,
            }
        }
    }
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
            next_row: AtomicUsize::new(0),
            had_error: AtomicBool::new(false),
        });

        let mut workers = Vec::with_capacity(num_threads.saturating_sub(1));
        for worker_idx in 1..num_threads {
            let s = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("selfware-inkling2-w{worker_idx}"))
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
                            let ok = unsafe { execute_matvec_dynamic(j, &s.next_row) };
                            if !ok {
                                s.had_error.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                })
                .expect("failed to spawn Inkling-2 matvec worker thread");
            workers.push(handle);
        }

        Self {
            num_threads,
            shared,
            workers,
        }
    }

    fn matvec_with_act(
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
        let tile_rows = (mat.out_rows / (self.num_threads * 4)).clamp(16, 256);
        self.shared.had_error.store(false, Ordering::Relaxed);
        self.shared.next_row.store(0, Ordering::Relaxed);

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
            tile_rows,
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

        // Calling thread participates in dynamic work-stealing alongside workers.
        // SAFETY: `w`, `x`, `act_q8`, and `out` remain live until all workers finish below.
        let main_ok = unsafe { execute_matvec_dynamic(job, &self.shared.next_row) };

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
// Pre-Allocated Zero-Allocation Forward-Pass Scratch Buffers
// ============================================================================

struct ScratchBuffers {
    x: Vec<f32>,
    inp_sa: Vec<f32>,
    ffn_inp: Vec<f32>,
    prelude_x: Vec<f32>,
    /// Pre-normalized block states `[norm(b_0), norm(b_1), ...]` pushed on each
    /// `ip % attn_res_block_size == 0` boundary.
    norm_blocks: Vec<Vec<f32>>,
    prelude_norm_blocks: Vec<Vec<f32>>,
    /// Normalized bank states for the current loop pass (`pass > 0`):
    /// `[norm(bank[last]), ..., norm(bank[0]), norm(bank_out)]`.
    bank_norm_states: Vec<Vec<f32>>,
    norm_cur: Vec<f32>,
    mix_scores: Vec<f32>,
    inputs_q: Vec<f32>,
    inputs_k: Vec<f32>,
    inputs_v: Vec<f32>,
    messages: [Vec<f32>; LOOP_CTRL_COUNT],
    ctrl_cat: Vec<f32>,
    ctrl_gate: Vec<f32>,
    ctrl_gain: Vec<f32>,
    ctrl_forget: Vec<f32>,
    // Attention buffers
    q: Vec<f32>,
    k_raw: Vec<f32>,
    k: Vec<f32>,
    v_raw: Vec<f32>,
    v: Vec<f32>,
    k_dyn_taps: Vec<f32>,
    v_dyn_taps: Vec<f32>,
    r: Vec<f32>,
    sinks: Vec<f32>,
    attn_gate: Vec<f32>,
    attn_ctx: Vec<f32>,
    attn_scores: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    proj_raw: Vec<f32>,
    proj: Vec<f32>,
    // Staged `[k_raw | v_raw | attn_out_raw | moe_out]` pushed once per logical slot
    conv_next: Vec<f32>,
    // MoE buffers
    normed: Vec<f32>,
    router_logits: Vec<f32>,
    router_probs: Vec<f32>,
    router_sel: Vec<(usize, f32)>,
    exp_gate_up: Vec<f32>,
    exp_hidden: Vec<f32>,
    exp_out: Vec<f32>,
    moe_out: Vec<f32>,
    shexp_gate: Vec<f32>,
    shexp_up: Vec<f32>,
    active_experts: Vec<ExpertKey>,
    // Pre-allocated quantized activation buffer reused across every matvec
    act_q8: Q8_0Activation,
    // Final unpadded vocabulary logits
    logits: Vec<f32>,
}

impl ScratchBuffers {
    fn new(cfg: &Inkling2Config, kv_scratch_len: usize, max_shexp_ff: usize) -> Result<Self> {
        let max_head = cfg.n_head.iter().copied().max().unwrap_or(1);
        let max_head_kv = cfg.n_head_kv.iter().copied().max().unwrap_or(1);
        let max_ff_exp = cfg.n_ff_exp.iter().copied().max().unwrap_or(1);
        let max_expert_used = cfg.n_expert_used.iter().copied().max().unwrap_or(1);
        let max_q_dim = max_head * cfg.head_dim_k;
        let max_kv_dim = max_head_kv * cfg.head_dim_k;
        let max_conv_channels = 2 * max_kv_dim + 2 * cfg.n_embd;
        let head_scratch = kv_scratch_len.max(cfg.head_dim_k).max(cfg.head_dim_v);
        let max_blocks = cfg.n_phys.div_ceil(cfg.attn_res_block_size) + 4;

        let max_in_cols = (2 * cfg.n_embd)
            .max(max_q_dim)
            .max(max_ff_exp)
            .max(max_shexp_ff)
            .max(cfg.gate_rank);
        let padded_in_cols = max_in_cols.div_ceil(32) * 32;
        let mut act_q8 = Q8_0Activation::new();
        let zero_warmup = vec![0.0f32; padded_in_cols];
        act_q8.quantize_into(&zero_warmup)?;

        Ok(Self {
            x: vec![0.0f32; cfg.n_embd],
            inp_sa: vec![0.0f32; cfg.n_embd],
            ffn_inp: vec![0.0f32; cfg.n_embd],
            prelude_x: vec![0.0f32; cfg.n_embd],
            norm_blocks: Vec::with_capacity(max_blocks),
            prelude_norm_blocks: Vec::with_capacity(max_blocks),
            bank_norm_states: Vec::with_capacity(max_blocks),
            norm_cur: vec![0.0f32; cfg.n_embd],
            mix_scores: vec![0.0f32; max_blocks],
            inputs_q: vec![0.0f32; cfg.n_embd],
            inputs_k: vec![0.0f32; cfg.n_embd],
            inputs_v: vec![0.0f32; cfg.n_embd],
            messages: core::array::from_fn(|_| vec![0.0f32; cfg.n_embd]),
            ctrl_cat: vec![0.0f32; 2 * cfg.n_embd],
            ctrl_gate: vec![0.0f32; cfg.gate_rank],
            ctrl_gain: vec![0.0f32; cfg.n_embd],
            ctrl_forget: vec![0.0f32; cfg.n_embd],
            q: vec![0.0f32; max_q_dim],
            k_raw: vec![0.0f32; max_kv_dim],
            k: vec![0.0f32; max_kv_dim],
            v_raw: vec![0.0f32; max_kv_dim],
            v: vec![0.0f32; max_kv_dim],
            k_dyn_taps: vec![0.0f32; cfg.shortconv_l_cache * max_head_kv],
            v_dyn_taps: vec![0.0f32; cfg.shortconv_l_cache * max_head_kv],
            r: vec![0.0f32; cfg.n_relative * max_head],
            sinks: vec![0.0f32; max_head],
            attn_gate: vec![0.0f32; max_q_dim],
            attn_ctx: vec![0.0f32; max_q_dim],
            attn_scores: vec![0.0f32; cfg.max_context],
            kv_head_scratch: vec![0.0f32; head_scratch],
            proj_raw: vec![0.0f32; cfg.n_embd],
            proj: vec![0.0f32; cfg.n_embd],
            conv_next: vec![0.0f32; max_conv_channels],
            normed: vec![0.0f32; cfg.n_embd],
            router_logits: vec![0.0f32; cfg.n_expert],
            router_probs: vec![0.0f32; cfg.n_expert],
            router_sel: Vec::with_capacity(cfg.n_expert),
            exp_gate_up: vec![0.0f32; 2 * max_ff_exp],
            exp_hidden: vec![0.0f32; max_ff_exp],
            exp_out: vec![0.0f32; cfg.n_embd],
            moe_out: vec![0.0f32; cfg.n_embd],
            shexp_gate: vec![0.0f32; max_shexp_ff],
            shexp_up: vec![0.0f32; max_shexp_ff],
            active_experts: Vec::with_capacity(cfg.n_slot * max_expert_used),
            act_q8,
            logits: vec![0.0f32; cfg.vocab_size_unpadded],
        })
    }
}

// ============================================================================
// Inkling-2 Native Chat Prompt Formatter
// ============================================================================

/// Format a conversation and optional OpenAI `tools` specification using the
/// exact `Inkling-2` control-token template from `tokenizer.chat_template`
/// (defaulting to `reasoning_effort = 0.9`).
pub fn format_inkling2_chat_prompt(
    messages: &[NativeChatMessage],
    tools: Option<&Value>,
) -> String {
    format_inkling2_chat_prompt_with_effort(messages, tools, 0.9)
}

/// Format a conversation and optional OpenAI `tools` specification for
/// `Inkling-2` with an explicit numeric `reasoning_effort` in `[0.0, 0.99]`
/// (where `0.0` emits `"Thinking effort level: 0"`).
pub fn format_inkling2_chat_prompt_with_effort(
    messages: &[NativeChatMessage],
    tools: Option<&Value>,
    reasoning_effort: f32,
) -> String {
    let effort = if reasoning_effort.is_finite() {
        reasoning_effort.clamp(0.0, 0.99)
    } else {
        0.9
    };
    let mut out = String::new();

    // Optional tool declarations (`<|message_system|>tool_declare<|content_xml|>[...]<|end_message|>`).
    let tool_items: Vec<&Value> = match tools {
        Some(Value::Array(items)) => items.iter().filter(|v| v.is_object()).collect(),
        Some(obj @ Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    };
    if !tool_items.is_empty() {
        let mut specs = Vec::with_capacity(tool_items.len());
        for tool in tool_items {
            let func = tool.get("function").unwrap_or(tool);
            let name = func
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = func
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let parameters = func
                .get("parameters")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            let tool_type = tool
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("function")
                .to_string();
            // Sorted keys matching `tojson(sort_keys=true, separators=(",", ":"))`.
            let mut spec = Map::new();
            spec.insert("description".to_string(), Value::String(description));
            spec.insert("name".to_string(), Value::String(name));
            spec.insert("parameters".to_string(), parameters);
            spec.insert("type".to_string(), Value::String(tool_type));
            specs.push(Value::Object(spec));
        }
        let serialized = serde_json::to_string(&specs).unwrap_or_else(|_| "[]".to_string());
        out.push_str("<|message_system|>tool_declare<|content_xml|>");
        out.push_str(&serialized);
        out.push_str("<|end_message|>");
    }

    let emit_effort = |dst: &mut String| {
        dst.push_str("<|message_system|><|content_text|>Thinking effort level: ");
        if effort == 0.0 {
            dst.push('0');
        } else {
            // Format cleanly like Jinja's float rendering (`0.9`, `0.2`, `0.99`).
            let s = format!("{effort:.2}");
            let trimmed = s.trim_end_matches('0');
            if trimmed.ends_with('.') {
                dst.push_str(trimmed);
                dst.push('0');
            } else {
                dst.push_str(trimmed);
            }
        }
        dst.push_str("<|end_message|>");
    };

    let mut effort_emitted = false;
    for msg in messages {
        let role = msg.role.trim().to_ascii_lowercase();
        let is_system = matches!(role.as_str(), "system" | "developer");
        if !effort_emitted && !is_system {
            emit_effort(&mut out);
            effort_emitted = true;
        }
        let role_tok = match role.as_str() {
            "system" | "developer" => "<|message_system|>",
            "assistant" | "model" => "<|message_model|>",
            "tool" => "<|message_tool|>",
            _ => "<|message_user|>",
        };
        out.push_str(role_tok);
        out.push_str("<|content_text|>");
        out.push_str(&msg.content);
        out.push_str("<|end_message|>");
        if matches!(role.as_str(), "assistant" | "model") {
            out.push_str("<|content_model_end_sampling|>");
        }
    }

    if !effort_emitted {
        emit_effort(&mut out);
    }

    out
}

// ============================================================================
// Pure-Rust Inkling-2-Mini Looped MoE Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process Tier 4 `inkling2_loop` neural inference engine
/// (`EngineKind::InProcessRust`).
pub struct NativeInkling2Engine {
    gguf: GgufModelFile,
    model_id: String,
    config: Inkling2Config,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    token_embd: MatrixRef,
    token_embd_norm: Vec<f32>,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    output_res_query: Vec<f32>,
    layers: Vec<Inkling2LayerWeights>,
    loop_layers: Vec<LoopLayerWeights>,
    /// Unified paged KV cache + recurrent ShortConv state container:
    /// - indices `0..n_slot`: Attention KV (SWA ring or Full paged)
    /// - indices `n_slot..2*n_slot`: 4-stream causal ShortConv state per logical slot
    kv_cache: KvCache,
    residency: MoeResidencyPlanner,
    scratch: ScratchBuffers,
    pool: MatvecPool,
}

impl NativeInkling2Engine {
    /// Load and memory-map an `inkling2_loop` GGUF model from `path` with a
    /// lazily paged `Q8_0` quantized KV cache sized up to `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(KvPrecision::Q8_0))
    }

    /// Load and memory-map an `inkling2_loop` GGUF model from `path` with an
    /// explicit or hardware-adaptive (`None`) KV-cache precision and safe
    /// context budget.
    pub fn load_with_kv(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        let gguf = GgufModelFile::open(path)?;
        let model_id = gguf
            .kv_str("general.name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "inkling2_loop".to_string());
        Self::from_gguf_with_kv(gguf, max_context, kv_precision, model_id)
    }

    /// Build a [`NativeInkling2Engine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `Q8_0` quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        let model_id = gguf
            .kv_str("general.name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("inkling2_loop")
            .to_string();
        Self::from_gguf_with_kv(gguf, max_context, Some(KvPrecision::Q8_0), model_id)
    }

    /// Build a [`NativeInkling2Engine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`] and
    /// explicit `model_id`.
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`resolve_auto_kv_plan`] so ample-RAM hosts pick [`KvPrecision::Q8_0`]
    /// while tight low-RAM hosts gracefully stream cold MoE experts over
    /// demand-paged `mmap` and compress KV pages with
    /// [`KvPrecision::RotatedQ4_0`].
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
    ) -> Result<Self> {
        let mut config = Inkling2Config::from_gguf(&gguf, max_context)?;
        let tokenizer = gguf.load_tokenizer()?;
        ensure!(
            tokenizer.vocab_size() == config.vocab_size_unpadded,
            "inkling2_loop: tokenizer size ({}) must equal vocab_size_unpadded ({})",
            tokenizer.vocab_size(),
            config.vocab_size_unpadded
        );
        let cpu_isa = detect_cpu_isa();

        let token_embd = MatrixRef::resolve(
            &gguf,
            "token_embd.weight",
            config.n_embd,
            config.vocab_size_padded,
        )?;
        let token_embd_norm = load_1d_f32(&gguf, "token_embd_norm.weight", config.n_embd)?;

        let output_weight_full = MatrixRef::resolve(
            &gguf,
            "output.weight",
            config.n_embd,
            config.vocab_size_padded,
        )?;
        let output_weight = output_weight_full.slice_rows(config.vocab_size_unpadded)?;
        let output_norm = load_1d_f32(&gguf, "output_norm.weight", config.n_embd)?;
        let output_res_query =
            load_2d_rows_f32(&gguf, "output_res_query.weight", config.n_embd, 1)?;

        let mut layers = Vec::with_capacity(config.n_phys);
        let mut total_moe_expert_bytes = 0u64;
        let mut max_shexp_ff = 0usize;

        for i in 0..config.n_phys {
            let n_head = config.n_head[i];
            let n_head_kv = config.n_head_kv[i];
            let head_dim = config.head_dim_k;
            let n_embd_q = n_head * head_dim;
            let n_embd_kv = n_head_kv * head_dim;
            let n_ff_exp = config.n_ff_exp[i];
            let is_swa = config.sliding_window_pattern[i];
            let n_extent = if is_swa {
                config.sliding_window
            } else {
                config.n_relative_extent
            };
            let n_conv = config.shortconv_l_cache;

            let wq = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_q.weight"),
                config.n_embd,
                n_embd_q,
            )?;
            let wk = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_k.weight"),
                config.n_embd,
                n_embd_kv,
            )?;
            let wv = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_v.weight"),
                config.n_embd,
                n_embd_kv,
            )?;
            let wo = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_output.weight"),
                n_embd_q,
                config.n_embd,
            )?;
            let wqkv_gate = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_gate.weight"),
                config.n_embd,
                n_embd_q,
            )?;

            let attn_q_clip = load_2d_rows_f32(
                &gguf,
                &format!("blk.{i}.attn_q_clip.weight"),
                head_dim,
                n_head,
            )?;
            let attn_sink_proj = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_sink_proj.weight"),
                config.n_embd,
                n_head,
            )?;

            let attn_rel = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.attn_rel.weight"),
                config.n_embd,
                config.n_relative * n_head,
            )?;
            let attn_rel_bias = load_2d_rows_f32(
                &gguf,
                &format!("blk.{i}.attn_rel_bias.weight"),
                config.n_relative,
                n_extent,
            )?;
            let attn_rel_clip = load_2d_rows_f32(
                &gguf,
                &format!("blk.{i}.attn_rel_clip.weight"),
                config.n_relative,
                n_head,
            )?;

            let attn_k_conv = load_shortconv_kernel_tap_major(
                &gguf,
                &format!("blk.{i}.attn_k_conv.weight"),
                n_conv,
                n_embd_kv,
            )?;
            let attn_v_conv = load_shortconv_kernel_tap_major(
                &gguf,
                &format!("blk.{i}.attn_v_conv.weight"),
                n_conv,
                n_embd_kv,
            )?;
            let attn_post_conv = load_shortconv_kernel_tap_major(
                &gguf,
                &format!("blk.{i}.attn_post_conv.weight"),
                n_conv,
                config.n_embd,
            )?;
            let ffn_post_conv = load_shortconv_kernel_tap_major(
                &gguf,
                &format!("blk.{i}.ffn_post_conv.weight"),
                n_conv,
                config.n_embd,
            )?;

            let attn_norms = if is_swa {
                AttnNormVariant::Swa {
                    attn_norm: load_1d_f32(
                        &gguf,
                        &format!("blk.{i}.attn_norm.weight"),
                        config.n_embd,
                    )?,
                }
            } else {
                AttnNormVariant::Full {
                    q_inp_norm: load_1d_f32(
                        &gguf,
                        &format!("blk.{i}.attn_q_inp_norm.weight"),
                        config.n_embd,
                    )?,
                    k_inp_norm: load_1d_f32(
                        &gguf,
                        &format!("blk.{i}.attn_k_inp_norm.weight"),
                        config.n_embd,
                    )?,
                    v_inp_norm: load_1d_f32(
                        &gguf,
                        &format!("blk.{i}.attn_v_inp_norm.weight"),
                        config.n_embd,
                    )?,
                    k_conv_proj: MatrixRef::resolve(
                        &gguf,
                        &format!("blk.{i}.attn_k_conv_proj.weight"),
                        config.n_embd,
                        n_conv * n_head_kv,
                    )?,
                    v_conv_proj: MatrixRef::resolve(
                        &gguf,
                        &format!("blk.{i}.attn_v_conv_proj.weight"),
                        config.n_embd,
                        n_conv * n_head_kv,
                    )?,
                }
            };

            let attn_res_query = if i > 0 {
                let n_q = if is_swa { 1 } else { 3 };
                Some(load_2d_rows_f32(
                    &gguf,
                    &format!("blk.{i}.attn_res_query.weight"),
                    config.n_embd,
                    n_q,
                )?)
            } else {
                None
            };
            let ffn_res_query = load_2d_rows_f32(
                &gguf,
                &format!("blk.{i}.ffn_res_query.weight"),
                config.n_embd,
                1,
            )?;

            let ffn_norm = load_1d_f32(&gguf, &format!("blk.{i}.ffn_norm.weight"), config.n_embd)?;
            let ffn_gate_inp = MatrixRef::resolve(
                &gguf,
                &format!("blk.{i}.ffn_gate_inp.weight"),
                config.n_embd,
                config.n_expert,
            )?;
            let exp_bias_name = format!("blk.{i}.exp_probs_b.bias");
            let ffn_exp_probs_b = if gguf.has_tensor(&exp_bias_name) {
                Some(load_1d_f32(&gguf, &exp_bias_name, config.n_expert)?)
            } else {
                None
            };
            let ffn_gate_up_exps = ExpertTensor3DRef::resolve(
                &gguf,
                &format!("blk.{i}.ffn_gate_up_exps.weight"),
                config.n_embd,
                2 * n_ff_exp,
                config.n_expert,
            )?;
            let ffn_down_exps = ExpertTensor3DRef::resolve(
                &gguf,
                &format!("blk.{i}.ffn_down_exps.weight"),
                n_ff_exp,
                config.n_embd,
                config.n_expert,
            )?;
            total_moe_expert_bytes = total_moe_expert_bytes
                .saturating_add(ffn_gate_up_exps.range.len() as u64)
                .saturating_add(ffn_down_exps.range.len() as u64);

            // Optional shared expert (`shexp`, absent in stock Inkling-2-Mini).
            let sh_gate_name = format!("blk.{i}.ffn_gate_shexp.weight");
            let shared_expert = if gguf.has_tensor(&sh_gate_name) {
                let info = gguf
                    .tensor_info(&sh_gate_name)
                    .ok_or_else(|| anyhow::anyhow!("missing `{sh_gate_name}`"))?;
                ensure!(
                    info.dims.len() == 2 && info.dims[0] == config.n_embd as u64,
                    "shared expert `{sh_gate_name}` invalid dims {:?}",
                    info.dims
                );
                let sh_ff = usize::try_from(info.dims[1]).context("shexp ff overflow")?;
                max_shexp_ff = max_shexp_ff.max(sh_ff);
                Some(OptionalSharedExpert {
                    gate: MatrixRef::resolve(&gguf, &sh_gate_name, config.n_embd, sh_ff)?,
                    up: MatrixRef::resolve(
                        &gguf,
                        &format!("blk.{i}.ffn_up_shexp.weight"),
                        config.n_embd,
                        sh_ff,
                    )?,
                    down: MatrixRef::resolve(
                        &gguf,
                        &format!("blk.{i}.ffn_down_shexp.weight"),
                        sh_ff,
                        config.n_embd,
                    )?,
                })
            } else {
                None
            };

            layers.push(Inkling2LayerWeights {
                n_head,
                n_head_kv,
                n_expert_used: config.n_expert_used[i],
                n_ff_exp,
                is_swa,
                n_extent,
                wq,
                wk,
                wv,
                wo,
                wqkv_gate,
                attn_q_clip,
                attn_sink_proj,
                attn_rel,
                attn_rel_bias,
                attn_rel_clip,
                attn_k_conv,
                attn_v_conv,
                attn_post_conv,
                ffn_post_conv,
                attn_norms,
                attn_res_query,
                ffn_res_query,
                ffn_norm,
                ffn_gate_inp,
                ffn_exp_probs_b,
                ffn_gate_up_exps,
                ffn_down_exps,
                shared_expert,
            });
        }

        // Loop core controllers for physical layers `[core_start, core_end)`.
        let core_len = config.core_end - config.core_start;
        let mut loop_layers = Vec::with_capacity(core_len);
        const CTRL_NAMES: [&str; LOOP_CTRL_COUNT] = ["q", "k", "v", "ffn"];
        for il in config.core_start..config.core_end {
            let msg_query = load_2d_rows_f32(
                &gguf,
                &format!("blk.{il}.loop_msg_query.weight"),
                config.n_embd,
                LOOP_CTRL_COUNT,
            )?;
            let mut down_vec = Vec::with_capacity(LOOP_CTRL_COUNT);
            let mut gain_vec = Vec::with_capacity(LOOP_CTRL_COUNT);
            let mut forget_vec = Vec::with_capacity(LOOP_CTRL_COUNT);
            for &cname in &CTRL_NAMES {
                down_vec.push(MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{il}.loop_{cname}_ctrl_down.weight"),
                    2 * config.n_embd,
                    config.gate_rank,
                )?);
                gain_vec.push(MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{il}.loop_{cname}_ctrl_gain.weight"),
                    config.gate_rank,
                    config.n_embd,
                )?);
                forget_vec.push(MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{il}.loop_{cname}_ctrl_forget.weight"),
                    config.gate_rank,
                    config.n_embd,
                )?);
            }
            let ctrl_down: [MatrixRef; LOOP_CTRL_COUNT] =
                down_vec.try_into().expect("exact 4 ctrl_down");
            let ctrl_gain: [MatrixRef; LOOP_CTRL_COUNT] =
                gain_vec.try_into().expect("exact 4 ctrl_gain");
            let ctrl_forget: [MatrixRef; LOOP_CTRL_COUNT] =
                forget_vec.try_into().expect("exact 4 ctrl_forget");
            loop_layers.push(LoopLayerWeights {
                msg_query,
                ctrl_down,
                ctrl_gain,
                ctrl_forget,
            });
        }

        // Build unified KvCache specs for ALL `n_slot` logical slots:
        // - `0..n_slot`: Attention KV (SWA ring or Full paged)
        // - `n_slot..2*n_slot`: 4-stream causal ShortConv state per logical slot
        let mut layer_specs = Vec::with_capacity(config.n_slot * 2);
        for il in 0..config.n_slot {
            let p = config.layer_phys(il);
            if config.sliding_window_pattern[p] {
                layer_specs.push(KvLayerSpec::sliding_window(
                    il,
                    config.n_head_kv[p],
                    config.head_dim_k,
                    config.sliding_window,
                ));
            } else {
                layer_specs.push(KvLayerSpec::full_attention(
                    il,
                    config.n_head_kv[p],
                    config.head_dim_k,
                ));
            }
        }
        for il in 0..config.n_slot {
            let p = config.layer_phys(il);
            layer_specs.push(KvLayerSpec::short_conv(
                config.n_slot + il,
                config.conv_channels_phys(p),
                config.shortconv_l_cache,
            ));
        }

        let hw = probe_hardware();
        let avail_mb = if hw.ram_available_measured && hw.ram_available_mb > 0 {
            hw.ram_available_mb
        } else if hw.ram_total_mb > 0 {
            hw.ram_total_mb / 2
        } else {
            4096
        };

        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => (explicit, config.max_context),
            None => {
                let weight_bytes = gguf.file_len() as u64;
                let auto = resolve_auto_kv_plan(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                )?;
                if auto.mmap_streaming_fallback {
                    tracing::warn!("Inkling-2 native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        // Initialize honest CPU-only MoE residency tracker (vram_budget = 0).
        let total_expert_units = (config.n_phys * config.n_expert).max(1) as u64;
        let avg_expert_bytes = (total_moe_expert_bytes / total_expert_units).max(1);
        let non_moe_bytes = (gguf.file_len() as u64).saturating_sub(total_moe_expert_bytes);
        let avail_bytes = avail_mb.saturating_mul(1024 * 1024);
        let ram_budget_bytes = avail_bytes
            .saturating_sub(non_moe_bytes)
            .saturating_sub(512 * 1024 * 1024);
        let residency = MoeResidencyPlanner::new(
            u16::try_from(config.n_phys).unwrap_or(u16::MAX),
            u16::try_from(config.n_expert).unwrap_or(u16::MAX),
            avg_expert_bytes,
            0,
            ram_budget_bytes,
        );

        let num_threads = resolve_native_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len(), max_shexp_ff)?;
        let pool = MatvecPool::new(num_threads);

        let resolved_model_id = {
            let trimmed = model_id.trim();
            if !trimmed.is_empty() {
                trimmed.to_string()
            } else {
                config
                    .model_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("inkling2_loop")
                    .to_string()
            }
        };

        Ok(Self {
            gguf,
            model_id: resolved_model_id,
            config,
            tokenizer,
            cpu_isa,
            token_embd,
            token_embd_norm,
            output_weight,
            output_norm,
            output_res_query,
            layers,
            loop_layers,
            kv_cache,
            residency,
            scratch,
            pool,
        })
    }

    /// Borrow parsed [`Inkling2Config`] hyperparameters.
    pub fn config(&self) -> &Inkling2Config {
        &self.config
    }

    /// Borrow embedded [`GgufTokenizer`].
    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    /// Runtime-detected CPU SIMD tier.
    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Engine execution kind ([`EngineKind::InProcessRust`]).
    pub fn engine_kind(&self) -> EngineKind {
        EngineKind::InProcessRust
    }

    /// Model display/catalog identifier.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Measured runtime telemetry for the expanded 48-slot paged KV cache and
    /// causal `ShortConv` recurrent states.
    pub fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    /// Total heap bytes currently allocated across all KV pages and `ShortConv`
    /// ring buffers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_cache.stats().allocated_bytes
    }

    /// Snapshot current MoE expert residency and access telemetry.
    pub fn residency_telemetry(&self) -> ResidencyTelemetry {
        self.residency.telemetry()
    }

    /// Clear all attention KV pages (releasing unused pages back to the
    /// allocator) and zero all `ShortConv` recurrent ring buffers.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the unpadded final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    /// Generate completion tokens with explicit [`NativeGenOptions`].
    pub fn generate(&mut self, prompt: &str, opts: &NativeGenOptions) -> Result<NativeGenResult> {
        let mut sink = |_piece: &str| true;
        let (res, _finish) = self.generate_streaming_internal(prompt, opts, &mut sink)?;
        Ok(NativeGenResult {
            text: res.text,
            token_ids: res.token_ids,
            prompt_tokens: res.prompt_tokens,
            prefill_ms: res.prefill_ms,
            decode_ms: res.decode_ms,
            prompt_tps: res.prompt_tps,
            decode_tps: res.decode_tps,
            engine_kind: EngineKind::InProcessRust,
            cpu_isa: self.cpu_isa,
            kv_stats: res.kv_stats,
        })
    }

    /// Stream tokens directly via `on_piece` (matching [`NativeCausalModel::generate_streaming`]).
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming(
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
        let (res, _cancelled) = self.generate_streaming_internal(prompt, &opts, on_piece)?;
        Ok(res)
    }

    fn generate_streaming_internal(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, bool)> {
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

        // Prefill: skip expensive 200k-row lm_head until the final prompt token.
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
                NativeStreamResult {
                    text: String::new(),
                    token_ids: generated_ids,
                    prompt_tokens,
                    prefill_ms,
                    decode_ms: 0.0,
                    prompt_tps,
                    decode_tps: 0.0,
                    finish_reason: "length".to_string(),
                    kv_stats,
                },
                false,
            ));
        }

        let is_stop_token = |id: u32, tok: &GgufTokenizer, extra: &[u32]| -> bool {
            tok.is_eog(id) || extra.contains(&id)
        };

        let mut next_tok = sample_logits(
            &self.scratch.logits,
            opts.temperature,
            opts.top_k,
            opts.top_p,
            &mut rng,
        );
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(opts.max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut callback_stopped = false;
        let mut hit_eog = false;

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        while generated_ids.len() < opts.max_tokens {
            if is_stop_token(next_tok, &self.tokenizer, &opts.stop_token_ids) {
                hit_eog = true;
                break;
            }
            generated_ids.push(next_tok);
            self.tokenizer.decode_token_bytes(
                next_tok,
                opts.include_special_tokens,
                &mut decoded_bytes,
            );
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, on_piece) {
                callback_stopped = true;
                break;
            }
            if generated_ids.len() >= opts.max_tokens || pos >= self.config.max_context {
                break;
            }
            self.forward_step(next_tok, pos, true)?;
            decode_steps += 1;
            pos += 1;
            next_tok = sample_logits(
                &self.scratch.logits,
                opts.temperature,
                opts.top_k,
                opts.top_p,
                &mut rng,
            );
        }

        if !callback_stopped
            && emitted_bytes < decoded_bytes.len()
            && !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, on_piece)
        {
            callback_stopped = true;
        }

        let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
        let decode_tps = if decode_steps > 0 && decode_ms > 0.0 {
            (decode_steps as f64) / (decode_ms / 1000.0)
        } else {
            0.0
        };

        let finish_reason = if callback_stopped {
            "cancelled"
        } else if hit_eog {
            "stop"
        } else {
            "length"
        };

        let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
        let kv_stats = self.kv_cache.stats();

        Ok((
            NativeStreamResult {
                text,
                token_ids: generated_ids,
                prompt_tokens,
                prefill_ms,
                decode_ms,
                prompt_tps,
                decode_tps,
                finish_reason: finish_reason.to_string(),
                kv_stats,
            },
            callback_stopped,
        ))
    }

    fn forward_step(&mut self, token_id: u32, pos: usize, compute_logits: bool) -> Result<()> {
        let tok_idx = token_id as usize;
        ensure!(
            tok_idx < self.config.vocab_size_unpadded,
            "token_id {token_id} out of range for vocab_size_unpadded {}",
            self.config.vocab_size_unpadded
        );
        ensure!(
            pos < self.config.max_context,
            "sequence position {pos} reached max_context {}",
            self.config.max_context
        );

        let n_embd = self.config.n_embd;
        let rms_eps = self.config.rms_eps;
        let core_start = self.config.core_start;
        let core_end = self.config.core_end;
        let n_phys = self.config.n_phys;
        let n_passes = self.config.n_passes;

        // 1. Token embedding lookup + `token_embd_norm.weight` RMSNorm.
        {
            let raw_file = self.gguf.raw_bytes();
            let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        }
        rms_norm_inplace(&mut self.scratch.x, &self.token_embd_norm, rms_eps);

        // Log-scaled full-attention temperature `tau = 1 + alpha * ln(max(1, (pos + 1) / floor))`.
        let ratio = ((pos as f32) + 1.0) / (self.config.log_scale_floor as f32);
        let tau = 1.0f32 + self.config.log_scale_alpha * ratio.max(1.0).ln();

        self.scratch.norm_blocks.clear();
        self.scratch.active_experts.clear();

        // 2. Prelude layers: `0..core_start` (`il == ip`).
        for il in 0..core_start {
            self.run_layer(il, il, pos, tau, None)?;
        }

        // Save prelude state before executing `n_passes` over `[core_start, core_end)`.
        self.scratch.prelude_x.copy_from_slice(&self.scratch.x);
        self.scratch.prelude_norm_blocks.clear();
        for blk in &self.scratch.norm_blocks {
            self.scratch.prelude_norm_blocks.push(blk.clone());
        }
        let prelude_block_count = self.scratch.prelude_norm_blocks.len();

        // 3. Looped core passes (`pass = 0..n_passes`).
        for pass in 0..n_passes {
            if pass > 0 {
                // Build normalized bank from previous pass:
                // `bank = blocks[prelude_blocks.len() + 1 ..]` (reversed to match `mix_stack`)
                // followed by `norm(bank_out)` (`cur` at end of previous pass).
                self.scratch.bank_norm_states.clear();
                let bank_start = prelude_block_count + 1;
                for blk in self.scratch.norm_blocks[bank_start..].iter().rev() {
                    self.scratch.bank_norm_states.push(blk.clone());
                }
                let mut norm_bank_out = vec![0.0f32; n_embd];
                rms_norm_unweighted_into(&self.scratch.x, MIX_AND_CTRL_RMS_EPS, &mut norm_bank_out);
                self.scratch.bank_norm_states.push(norm_bank_out);

                // Reset stream and block stack to prelude output.
                self.scratch.x.copy_from_slice(&self.scratch.prelude_x);
                self.scratch.norm_blocks.clear();
                for blk in &self.scratch.prelude_norm_blocks {
                    self.scratch.norm_blocks.push(blk.clone());
                }
            }

            for ip in core_start..core_end {
                let il = if pass == 0 {
                    ip
                } else {
                    n_phys + (pass - 1) * (core_end - core_start) + (ip - core_start)
                };
                let loop_idx = if pass > 0 {
                    Some(ip - core_start)
                } else {
                    None
                };
                self.run_layer(il, ip, pos, tau, loop_idx)?;
            }
        }

        // 4. Epilogue layers: `core_end..n_phys` (`il == ip`).
        for il in core_end..n_phys {
            self.run_layer(il, il, pos, tau, None)?;
        }

        // Record this token's routed expert touches once in the residency planner.
        let _ = self
            .residency
            .record_activations(&self.scratch.active_experts, 0);

        // 5. Final depth mix + output RMSNorm + unpadded lm_head + softcap.
        if compute_logits {
            rms_norm_unweighted_into(
                &self.scratch.x,
                MIX_AND_CTRL_RMS_EPS,
                &mut self.scratch.norm_cur,
            );
            mix_normalized_into(
                &self.scratch.norm_blocks,
                &self.scratch.norm_cur,
                &self.output_res_query,
                &mut self.scratch.mix_scores,
                &mut self.scratch.proj,
                self.cpu_isa,
            );
            rms_norm_into(
                &self.scratch.proj,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );

            if uses_q8_0_activation(self.output_weight.qtype) {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            let raw_file = self.gguf.raw_bytes();
            self.pool.matvec_with_act(
                raw_file,
                &self.output_weight,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.logits,
                self.cpu_isa,
            )?;

            if self.config.final_logit_softcapping > 0.0 {
                let cap = self.config.final_logit_softcapping;
                let inv_cap = 1.0 / cap;
                for logit in self.scratch.logits.iter_mut() {
                    *logit = cap * (*logit * inv_cap).tanh();
                }
            }
        }

        Ok(())
    }

    fn run_layer(
        &mut self,
        il: usize,
        ip: usize,
        pos: usize,
        tau: f32,
        loop_idx: Option<usize>,
    ) -> Result<()> {
        let raw_file = self.gguf.raw_bytes();
        let isa = self.cpu_isa;
        let n_embd = self.config.n_embd;
        let head_dim = self.config.head_dim_k;
        let n_rel = self.config.n_relative;
        let n_conv = self.config.shortconv_l_cache;
        let rms_eps = self.config.rms_eps;
        let qk_clip = self.config.qk_clip;
        let rel_clip = self.config.relative_clip;
        let block_size = self.config.attn_res_block_size;
        let n_slot = self.config.n_slot;
        let attn_scale = 1.0f32 / (head_dim as f32).sqrt();

        let layer = &self.layers[ip];
        let is_swa = layer.is_swa;
        let n_head = layer.n_head;
        let n_head_kv = layer.n_head_kv;
        let gqa_group = n_head / n_head_kv;
        let q_len = n_head * head_dim;
        let kv_len_ch = n_head_kv * head_dim;
        let r_len = n_head * n_rel;
        let n_extent = layer.n_extent;
        let sc_slot = n_slot + il;

        // Save incoming residual stream `inpSA`.
        self.scratch.inp_sa.copy_from_slice(&self.scratch.x);

        // If `pass > 0`, compute 4 cross-pass messages from previous pass's bank.
        if let Some(l_idx) = loop_idx {
            let loop_w = &self.loop_layers[l_idx];
            for ctrl in 0..LOOP_CTRL_COUNT {
                let query = &loop_w.msg_query[ctrl * n_embd..(ctrl + 1) * n_embd];
                mix_prestacked_into(
                    &self.scratch.bank_norm_states,
                    query,
                    &mut self.scratch.mix_scores,
                    &mut self.scratch.messages[ctrl],
                    isa,
                );
            }
        }

        // Attention inputs via Attention Residuals (`attn_res_query`, present for `ip > 0`).
        if let Some(res_q) = &layer.attn_res_query {
            rms_norm_unweighted_into(
                &self.scratch.x,
                MIX_AND_CTRL_RMS_EPS,
                &mut self.scratch.norm_cur,
            );
            if is_swa {
                mix_normalized_into(
                    &self.scratch.norm_blocks,
                    &self.scratch.norm_cur,
                    res_q,
                    &mut self.scratch.mix_scores,
                    &mut self.scratch.inputs_q,
                    isa,
                );
                if loop_idx.is_some() {
                    self.scratch
                        .inputs_k
                        .copy_from_slice(&self.scratch.inputs_q);
                    self.scratch
                        .inputs_v
                        .copy_from_slice(&self.scratch.inputs_q);
                }
            } else {
                mix_normalized_into(
                    &self.scratch.norm_blocks,
                    &self.scratch.norm_cur,
                    &res_q[0..n_embd],
                    &mut self.scratch.mix_scores,
                    &mut self.scratch.inputs_q,
                    isa,
                );
                mix_normalized_into(
                    &self.scratch.norm_blocks,
                    &self.scratch.norm_cur,
                    &res_q[n_embd..2 * n_embd],
                    &mut self.scratch.mix_scores,
                    &mut self.scratch.inputs_k,
                    isa,
                );
                mix_normalized_into(
                    &self.scratch.norm_blocks,
                    &self.scratch.norm_cur,
                    &res_q[2 * n_embd..3 * n_embd],
                    &mut self.scratch.mix_scores,
                    &mut self.scratch.inputs_v,
                    isa,
                );
            }
        } else {
            self.scratch.inputs_q.copy_from_slice(&self.scratch.x);
            if !is_swa || loop_idx.is_some() {
                self.scratch.inputs_k.copy_from_slice(&self.scratch.x);
                self.scratch.inputs_v.copy_from_slice(&self.scratch.x);
            }
        }

        // Cross-pass loop control modulation on Q, K, V inputs when `pass > 0`.
        if let Some(l_idx) = loop_idx {
            let loop_w = &self.loop_layers[l_idx];
            apply_loop_control(
                raw_file,
                &self.pool,
                &mut self.scratch.inputs_q,
                &self.scratch.messages[LOOP_CTRL_Q],
                loop_w,
                LOOP_CTRL_Q,
                &mut self.scratch.ctrl_cat,
                &mut self.scratch.ctrl_gate,
                &mut self.scratch.ctrl_gain,
                &mut self.scratch.ctrl_forget,
                &mut self.scratch.act_q8,
                isa,
            )?;
            apply_loop_control(
                raw_file,
                &self.pool,
                &mut self.scratch.inputs_k,
                &self.scratch.messages[LOOP_CTRL_K],
                loop_w,
                LOOP_CTRL_K,
                &mut self.scratch.ctrl_cat,
                &mut self.scratch.ctrl_gate,
                &mut self.scratch.ctrl_gain,
                &mut self.scratch.ctrl_forget,
                &mut self.scratch.act_q8,
                isa,
            )?;
            apply_loop_control(
                raw_file,
                &self.pool,
                &mut self.scratch.inputs_v,
                &self.scratch.messages[LOOP_CTRL_V],
                loop_w,
                LOOP_CTRL_V,
                &mut self.scratch.ctrl_cat,
                &mut self.scratch.ctrl_gate,
                &mut self.scratch.ctrl_gain,
                &mut self.scratch.ctrl_forget,
                &mut self.scratch.act_q8,
                isa,
            )?;
        }

        // Pre-attention RMSNorms (`ref_inkling2.cpp` lines 337-348).
        let shared_qkv_input = match &layer.attn_norms {
            AttnNormVariant::Swa { attn_norm } => {
                rms_norm_inplace(&mut self.scratch.inputs_q, attn_norm, rms_eps);
                if loop_idx.is_some() {
                    rms_norm_inplace(&mut self.scratch.inputs_k, attn_norm, rms_eps);
                    rms_norm_inplace(&mut self.scratch.inputs_v, attn_norm, rms_eps);
                    false
                } else {
                    true
                }
            }
            AttnNormVariant::Full {
                q_inp_norm,
                k_inp_norm,
                v_inp_norm,
                ..
            } => {
                rms_norm_inplace(&mut self.scratch.inputs_q, q_inp_norm, rms_eps);
                rms_norm_inplace(&mut self.scratch.inputs_k, k_inp_norm, rms_eps);
                rms_norm_inplace(&mut self.scratch.inputs_v, v_inp_norm, rms_eps);
                false
            }
        };

        // Q, R, sink_proj, and wqkv_gate all share `inputs_q`.
        let need_q8_q = uses_q8_0_activation(layer.wq.qtype)
            || uses_q8_0_activation(layer.attn_rel.qtype)
            || uses_q8_0_activation(layer.attn_sink_proj.qtype)
            || uses_q8_0_activation(layer.wqkv_gate.qtype)
            || (shared_qkv_input
                && (uses_q8_0_activation(layer.wk.qtype) || uses_q8_0_activation(layer.wv.qtype)));
        if need_q8_q {
            self.scratch.act_q8.quantize_into(&self.scratch.inputs_q)?;
        }

        self.pool.matvec_with_act(
            raw_file,
            &layer.wq,
            &self.scratch.inputs_q,
            &self.scratch.act_q8,
            &mut self.scratch.q[..q_len],
            isa,
        )?;
        self.pool.matvec_with_act(
            raw_file,
            &layer.attn_rel,
            &self.scratch.inputs_q,
            &self.scratch.act_q8,
            &mut self.scratch.r[..r_len],
            isa,
        )?;
        self.pool.matvec_with_act(
            raw_file,
            &layer.attn_sink_proj,
            &self.scratch.inputs_q,
            &self.scratch.act_q8,
            &mut self.scratch.sinks[..n_head],
            isa,
        )?;
        self.pool.matvec_with_act(
            raw_file,
            &layer.wqkv_gate,
            &self.scratch.inputs_q,
            &self.scratch.act_q8,
            &mut self.scratch.attn_gate[..q_len],
            isa,
        )?;

        // K and V projections (+ optional dynamic conv taps on full-attention layers).
        let dyn_taps_len = n_conv * n_head_kv;
        if shared_qkv_input {
            self.pool.matvec_with_act(
                raw_file,
                &layer.wk,
                &self.scratch.inputs_q,
                &self.scratch.act_q8,
                &mut self.scratch.k_raw[..kv_len_ch],
                isa,
            )?;
            self.pool.matvec_with_act(
                raw_file,
                &layer.wv,
                &self.scratch.inputs_q,
                &self.scratch.act_q8,
                &mut self.scratch.v_raw[..kv_len_ch],
                isa,
            )?;
        } else {
            let need_q8_k = uses_q8_0_activation(layer.wk.qtype)
                || matches!(
                    &layer.attn_norms,
                    AttnNormVariant::Full { k_conv_proj, .. }
                        if uses_q8_0_activation(k_conv_proj.qtype)
                );
            if need_q8_k {
                self.scratch.act_q8.quantize_into(&self.scratch.inputs_k)?;
            }
            self.pool.matvec_with_act(
                raw_file,
                &layer.wk,
                &self.scratch.inputs_k,
                &self.scratch.act_q8,
                &mut self.scratch.k_raw[..kv_len_ch],
                isa,
            )?;
            if let AttnNormVariant::Full { k_conv_proj, .. } = &layer.attn_norms {
                self.pool.matvec_with_act(
                    raw_file,
                    k_conv_proj,
                    &self.scratch.inputs_k,
                    &self.scratch.act_q8,
                    &mut self.scratch.k_dyn_taps[..dyn_taps_len],
                    isa,
                )?;
            }

            let need_q8_v = uses_q8_0_activation(layer.wv.qtype)
                || matches!(
                    &layer.attn_norms,
                    AttnNormVariant::Full { v_conv_proj, .. }
                        if uses_q8_0_activation(v_conv_proj.qtype)
                );
            if need_q8_v {
                self.scratch.act_q8.quantize_into(&self.scratch.inputs_v)?;
            }
            self.pool.matvec_with_act(
                raw_file,
                &layer.wv,
                &self.scratch.inputs_v,
                &self.scratch.act_q8,
                &mut self.scratch.v_raw[..kv_len_ch],
                isa,
            )?;
            if let AttnNormVariant::Full { v_conv_proj, .. } = &layer.attn_norms {
                self.pool.matvec_with_act(
                    raw_file,
                    v_conv_proj,
                    &self.scratch.inputs_v,
                    &self.scratch.act_q8,
                    &mut self.scratch.v_dyn_taps[..dyn_taps_len],
                    isa,
                )?;
            }
        }

        // Causal short convolutions on K and V (staging raw inputs for ring push).
        {
            let sc_state = self.kv_cache.shortconv_state(sc_slot)?;
            let k_dyn = if is_swa {
                None
            } else {
                Some(&self.scratch.k_dyn_taps[..dyn_taps_len])
            };
            let v_dyn = if is_swa {
                None
            } else {
                Some(&self.scratch.v_dyn_taps[..dyn_taps_len])
            };
            run_short_conv(
                &self.scratch.k_raw[..kv_len_ch],
                &layer.attn_k_conv,
                k_dyn,
                sc_state,
                0,
                n_conv,
                &mut self.scratch.k[..kv_len_ch],
            )?;
            run_short_conv(
                &self.scratch.v_raw[..kv_len_ch],
                &layer.attn_v_conv,
                v_dyn,
                sc_state,
                kv_len_ch,
                n_conv,
                &mut self.scratch.v[..kv_len_ch],
            )?;
        }
        self.scratch.conv_next[0..kv_len_ch].copy_from_slice(&self.scratch.k_raw[..kv_len_ch]);
        self.scratch.conv_next[kv_len_ch..2 * kv_len_ch]
            .copy_from_slice(&self.scratch.v_raw[..kv_len_ch]);

        // Per-head Q/K/R clipping and unweighted V RMSNorm (`ref_inkling2.cpp` lines 359-367).
        for h in 0..n_head {
            let q_slice = &mut self.scratch.q[h * head_dim..(h + 1) * head_dim];
            let q_scale = &layer.attn_q_clip[h * head_dim..(h + 1) * head_dim];
            clip_inplace(q_slice, Some(q_scale), qk_clip);

            let r_slice = &mut self.scratch.r[h * n_rel..(h + 1) * n_rel];
            let r_scale = &layer.attn_rel_clip[h * n_rel..(h + 1) * n_rel];
            clip_inplace(r_slice, Some(r_scale), rel_clip);

            if !is_swa && tau != 1.0 {
                for v in q_slice.iter_mut() {
                    *v *= tau;
                }
                for v in r_slice.iter_mut() {
                    *v *= tau;
                }
            }
        }
        for kh in 0..n_head_kv {
            let k_slice = &mut self.scratch.k[kh * head_dim..(kh + 1) * head_dim];
            clip_inplace(k_slice, None, qk_clip);

            let v_slice = &mut self.scratch.v[kh * head_dim..(kh + 1) * head_dim];
            rms_norm_unweighted_inplace(v_slice, rms_eps);
        }

        // Append (K, V) to logical slot `il` in paged quantized KvCache.
        self.kv_cache.append_kv(
            il,
            pos,
            &self.scratch.k[..kv_len_ch],
            &self.scratch.v[..kv_len_ch],
        )?;

        // Causal GQA with learned relative-position bias + per-query attention sinks.
        let valid_range = self.kv_cache.valid_range(il, pos + 1);
        let kv_len = valid_range.len();
        let kv_layer = self.kv_cache.attention_layer(il)?;

        for h in 0..n_head {
            let kv_h = h / gqa_group;
            let q_head = &self.scratch.q[h * head_dim..(h + 1) * head_dim];
            let r_head = &self.scratch.r[h * n_rel..(h + 1) * n_rel];
            let sink_logit = self.scratch.sinks[h];
            let scores = &mut self.scratch.attn_scores[..kv_len];

            let mut max_score = sink_logit;
            for (idx, t) in valid_range.clone().enumerate() {
                let dot = kv_layer.dot_q_k_head(
                    t,
                    kv_h,
                    q_head,
                    &mut self.scratch.kv_head_scratch,
                    isa,
                )?;
                let dist = pos - t;
                let rel_bias = if dist < n_extent {
                    let row = &layer.attn_rel_bias[dist * n_rel..(dist + 1) * n_rel];
                    dot_f32_slice(row, r_head, isa)
                } else {
                    0.0
                };
                let s = dot * attn_scale + rel_bias;
                scores[idx] = s;
                if s > max_score {
                    max_score = s;
                }
            }

            // Sink logit absorbs `(sink_logit - max_score).exp()` probability mass with zero V.
            let mut exp_sum = (sink_logit - max_score).exp();
            for s in scores.iter_mut() {
                let e = (*s - max_score).exp();
                *s = e;
                exp_sum += e;
            }
            let inv_sum = 1.0 / exp_sum;
            for s in scores.iter_mut() {
                *s *= inv_sum;
            }

            let out_head = &mut self.scratch.attn_ctx[h * head_dim..(h + 1) * head_dim];
            out_head.fill(0.0);
            for (idx, t) in valid_range.clone().enumerate() {
                kv_layer.axpy_v_head(
                    t,
                    kv_h,
                    scores[idx],
                    out_head,
                    &mut self.scratch.kv_head_scratch,
                )?;
            }
        }

        // Per-element sigmoid attention gate: `attn_ctx *= sigmoid(attn_gate)`.
        for (dst, &g) in self.scratch.attn_ctx[..q_len]
            .iter_mut()
            .zip(self.scratch.attn_gate[..q_len].iter())
        {
            *dst *= sigmoid(g);
        }

        // Output projection `wo @ attn_ctx` + `attn_post_conv`.
        if uses_q8_0_activation(layer.wo.qtype) {
            self.scratch
                .act_q8
                .quantize_into(&self.scratch.attn_ctx[..q_len])?;
        }
        self.pool.matvec_with_act(
            raw_file,
            &layer.wo,
            &self.scratch.attn_ctx[..q_len],
            &self.scratch.act_q8,
            &mut self.scratch.proj_raw,
            isa,
        )?;
        {
            let sc_state = self.kv_cache.shortconv_state(sc_slot)?;
            run_short_conv(
                &self.scratch.proj_raw,
                &layer.attn_post_conv,
                None,
                sc_state,
                2 * kv_len_ch,
                n_conv,
                &mut self.scratch.proj,
            )?;
        }
        self.scratch.conv_next[2 * kv_len_ch..2 * kv_len_ch + n_embd]
            .copy_from_slice(&self.scratch.proj_raw);

        // Attention-residual block boundary vs residual add (`ref_inkling2.cpp` lines 398-405).
        if ip.is_multiple_of(block_size) {
            let mut norm_inp_sa = vec![0.0f32; n_embd];
            rms_norm_unweighted_into(&self.scratch.inp_sa, MIX_AND_CTRL_RMS_EPS, &mut norm_inp_sa);
            self.scratch.norm_blocks.push(norm_inp_sa);
            self.scratch.x.copy_from_slice(&self.scratch.proj);
        } else {
            for (dst, (&prev, &delta)) in self
                .scratch
                .x
                .iter_mut()
                .zip(self.scratch.inp_sa.iter().zip(self.scratch.proj.iter()))
            {
                *dst = prev + delta;
            }
        }
        self.scratch.ffn_inp.copy_from_slice(&self.scratch.x);

        // MoE input mix + optional loop FFN control + pre-FFN RMSNorm.
        rms_norm_unweighted_into(
            &self.scratch.x,
            MIX_AND_CTRL_RMS_EPS,
            &mut self.scratch.norm_cur,
        );
        mix_normalized_into(
            &self.scratch.norm_blocks,
            &self.scratch.norm_cur,
            &layer.ffn_res_query,
            &mut self.scratch.mix_scores,
            &mut self.scratch.proj,
            isa,
        );
        if let Some(l_idx) = loop_idx {
            let loop_w = &self.loop_layers[l_idx];
            apply_loop_control(
                raw_file,
                &self.pool,
                &mut self.scratch.proj,
                &self.scratch.messages[LOOP_CTRL_FFN],
                loop_w,
                LOOP_CTRL_FFN,
                &mut self.scratch.ctrl_cat,
                &mut self.scratch.ctrl_gate,
                &mut self.scratch.ctrl_gain,
                &mut self.scratch.ctrl_forget,
                &mut self.scratch.act_q8,
                isa,
            )?;
        }
        rms_norm_into(
            &self.scratch.proj,
            &layer.ffn_norm,
            rms_eps,
            &mut self.scratch.normed,
        );

        // Sparse MoE router (`F32` matvec + sigmoid + unbiased selection bias).
        if uses_q8_0_activation(layer.ffn_gate_inp.qtype) {
            self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
        }
        self.pool.matvec_with_act(
            raw_file,
            &layer.ffn_gate_inp,
            &self.scratch.normed,
            &self.scratch.act_q8,
            &mut self.scratch.router_logits,
            isa,
        )?;

        self.scratch.router_sel.clear();
        for e in 0..self.config.n_expert {
            let p = sigmoid(self.scratch.router_logits[e]);
            self.scratch.router_probs[e] = p;
            let sel = match &layer.ffn_exp_probs_b {
                Some(bias) => p + bias[e],
                None => p,
            };
            self.scratch.router_sel.push((e, sel));
        }

        let k_used = layer.n_expert_used;
        if k_used < self.scratch.router_sel.len() {
            self.scratch
                .router_sel
                .select_nth_unstable_by(k_used - 1, |a, b| {
                    b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0))
                });
            self.scratch.router_sel.truncate(k_used);
        }
        self.scratch
            .router_sel
            .sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        // Gather unbiased sigmoid probabilities, normalize (`+ 1e-20`), and scale.
        let mut w_sum = 0.0f32;
        for slot in &mut self.scratch.router_sel {
            let p = self.scratch.router_probs[slot.0];
            slot.1 = p;
            w_sum += p;
        }
        let inv_w_sum = 1.0f32 / (w_sum + EXPERT_WEIGHTS_NORM_EPS);
        let w_scale =
            if self.config.expert_weights_scale != 0.0 && self.config.expert_weights_scale != 1.0 {
                self.config.expert_weights_scale
            } else {
                1.0
            };
        for slot in &mut self.scratch.router_sel {
            slot.1 = (slot.1 * inv_w_sum) * w_scale;
        }

        // Zero-copy sparse execution over ONLY the `k_used` active experts!
        let n_ff_exp = layer.n_ff_exp;
        let gate_up_len = 2 * n_ff_exp;
        let gate_up_uses_q8 = uses_q8_0_activation(layer.ffn_gate_up_exps.qtype);
        let down_uses_q8 = uses_q8_0_activation(layer.ffn_down_exps.qtype);
        if gate_up_uses_q8 && !down_uses_q8 {
            self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
        }

        let situ_beta = self.config.situ_beta;
        let inv_situ_beta = 1.0 / situ_beta;
        let situ_lb = self.config.situ_linear_beta;
        let inv_situ_lb = if situ_lb > 0.0 { 1.0 / situ_lb } else { 0.0 };

        self.scratch.moe_out.fill(0.0);
        for sel_i in 0..k_used {
            let (exp_idx, exp_weight) = self.scratch.router_sel[sel_i];
            self.scratch.active_experts.push(ExpertKey {
                layer: ip as u16,
                expert: exp_idx as u16,
            });

            if gate_up_uses_q8 && down_uses_q8 {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            let gate_up_mat = layer.ffn_gate_up_exps.expert_matrix(exp_idx);
            self.pool.matvec_with_act(
                raw_file,
                &gate_up_mat,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.exp_gate_up[..gate_up_len],
                isa,
            )?;

            // SiTU-GLU: `beta * tanh(gate/beta) * sigmoid(gate) * lb * tanh(up/lb)`
            let (gate_slice, up_slice) = self.scratch.exp_gate_up[..gate_up_len].split_at(n_ff_exp);
            for ((dst, &g), &u) in self.scratch.exp_hidden[..n_ff_exp]
                .iter_mut()
                .zip(gate_slice.iter())
                .zip(up_slice.iter())
            {
                let act = situ_beta * (g * inv_situ_beta).tanh() * sigmoid(g);
                let lin = if situ_lb > 0.0 {
                    situ_lb * (u * inv_situ_lb).tanh()
                } else {
                    u
                };
                *dst = act * lin;
            }

            if down_uses_q8 {
                self.scratch
                    .act_q8
                    .quantize_into(&self.scratch.exp_hidden[..n_ff_exp])?;
            }
            let down_mat = layer.ffn_down_exps.expert_matrix(exp_idx);
            self.pool.matvec_with_act(
                raw_file,
                &down_mat,
                &self.scratch.exp_hidden[..n_ff_exp],
                &self.scratch.act_q8,
                &mut self.scratch.exp_out,
                isa,
            )?;

            for (acc, &val) in self
                .scratch
                .moe_out
                .iter_mut()
                .zip(self.scratch.exp_out.iter())
            {
                *acc += exp_weight * val;
            }
        }

        // Optional shared expert (absent in stock Inkling-2-Mini).
        if let Some(shexp) = &layer.shared_expert {
            let sh_ff = shexp.gate.out_rows;
            if uses_q8_0_activation(shexp.gate.qtype) || uses_q8_0_activation(shexp.up.qtype) {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            self.pool.matvec_with_act(
                raw_file,
                &shexp.gate,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.shexp_gate[..sh_ff],
                isa,
            )?;
            self.pool.matvec_with_act(
                raw_file,
                &shexp.up,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.shexp_up[..sh_ff],
                isa,
            )?;
            for (g, &u) in self.scratch.shexp_gate[..sh_ff]
                .iter_mut()
                .zip(self.scratch.shexp_up[..sh_ff].iter())
            {
                let act = situ_beta * (*g * inv_situ_beta).tanh() * sigmoid(*g);
                let lin = if situ_lb > 0.0 {
                    situ_lb * (u * inv_situ_lb).tanh()
                } else {
                    u
                };
                *g = act * lin;
            }
            if uses_q8_0_activation(shexp.down.qtype) {
                self.scratch
                    .act_q8
                    .quantize_into(&self.scratch.shexp_gate[..sh_ff])?;
            }
            self.pool.matvec_with_act(
                raw_file,
                &shexp.down,
                &self.scratch.shexp_gate[..sh_ff],
                &self.scratch.act_q8,
                &mut self.scratch.exp_out,
                isa,
            )?;
            for (acc, &val) in self
                .scratch
                .moe_out
                .iter_mut()
                .zip(self.scratch.exp_out.iter())
            {
                *acc += val;
            }
        }

        // FFN post-convolution + push all 4 staged conv channels into logical slot `sc_slot`.
        let conv_total = 2 * kv_len_ch + 2 * n_embd;
        {
            let sc_state = self.kv_cache.shortconv_state_mut(sc_slot)?;
            run_short_conv(
                &self.scratch.moe_out,
                &layer.ffn_post_conv,
                None,
                sc_state,
                2 * kv_len_ch + n_embd,
                n_conv,
                &mut self.scratch.proj,
            )?;
            self.scratch.conv_next[2 * kv_len_ch + n_embd..conv_total]
                .copy_from_slice(&self.scratch.moe_out);
            sc_state.push(&self.scratch.conv_next[..conv_total])?;
        }

        // Final layer residual: `cur = ffn_inp + ffn_out`.
        for (dst, (&prev, &delta)) in self
            .scratch
            .x
            .iter_mut()
            .zip(self.scratch.ffn_inp.iter().zip(self.scratch.proj.iter()))
        {
            *dst = prev + delta;
        }

        Ok(())
    }
}

impl NativeCausalModel for NativeInkling2Engine {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn architecture(&self) -> &str {
        &self.config.architecture
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    fn max_context(&self) -> usize {
        self.config.max_context
    }

    fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    fn format_chat_prompt(&self, messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
        format_inkling2_chat_prompt(messages, tools)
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
        NativeInkling2Engine::generate_streaming(
            self,
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            on_piece,
        )
    }

    fn reset_kv(&mut self) {
        NativeInkling2Engine::reset_kv(self);
    }
}

// ============================================================================
// Pure-Rust Inkling-2 Math Primitives, Streaming UTF-8 & Deterministic Sampling
// ============================================================================

fn resolve_native_thread_count(cfg: &Inkling2Config) -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_NATIVE_THREADS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n.clamp(1, 32);
        }
    }
    if cfg.vocab_size_unpadded < 1024 && cfg.n_embd < 128 {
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

#[inline]
fn rms_norm_unweighted_into(x: &[f32], eps: f32, out: &mut [f32]) {
    let mut sum_sq = 0.0f64;
    for &v in x {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for (dst, &val) in out.iter_mut().zip(x.iter()) {
        *dst = val * inv_rms;
    }
}

#[inline]
fn rms_norm_unweighted_inplace(x: &mut [f32], eps: f32) {
    let mut sum_sq = 0.0f64;
    for &v in x.iter() {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for val in x.iter_mut() {
        *val *= inv_rms;
    }
}

/// Optional per-channel scale followed by L2 norm clipping to at most `threshold`
/// (`t * x / max(|x|, t)`, matching `llama_model_inkling2::graph::clip`).
#[inline]
fn clip_inplace(vec: &mut [f32], scale: Option<&[f32]>, threshold: f32) {
    if let Some(s) = scale {
        for (v, &sv) in vec.iter_mut().zip(s.iter()) {
            *v *= sv;
        }
    }
    let mut sum_sq = 0.0f64;
    for &v in vec.iter() {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let norm = sum_sq.sqrt() as f32;
    if norm > threshold {
        let factor = threshold / norm;
        for v in vec.iter_mut() {
            *v *= factor;
        }
    }
}

/// Depthwise softmax attention over `[norm(blocks[n-1]), ..., norm(blocks[0]), norm(cur)]`
/// with query `query` (`len == n_embd`), matching `llama_model_inkling2::graph::mix`.
fn mix_normalized_into(
    norm_blocks: &[Vec<f32>],
    norm_cur: &[f32],
    query: &[f32],
    scores_buf: &mut [f32],
    out: &mut [f32],
    isa: CpuIsa,
) {
    let m = norm_blocks.len() + 1;
    let inv_sqrt_d = 1.0f32 / (query.len() as f32).sqrt();
    let scores = &mut scores_buf[..m];

    // Match `mix_stack` ordering: `[norm(b_{n-1}), ..., norm(b_0), norm(cur)]`.
    let mut max_s = f32::NEG_INFINITY;
    for (idx, blk) in norm_blocks.iter().rev().enumerate() {
        let s = dot_f32_slice(blk, query, isa) * inv_sqrt_d;
        scores[idx] = s;
        if s > max_s {
            max_s = s;
        }
    }
    let s_cur = dot_f32_slice(norm_cur, query, isa) * inv_sqrt_d;
    scores[m - 1] = s_cur;
    if s_cur > max_s {
        max_s = s_cur;
    }

    let mut exp_sum = 0.0f32;
    for s in scores.iter_mut() {
        let e = (*s - max_s).exp();
        *s = e;
        exp_sum += e;
    }
    let inv_sum = 1.0 / exp_sum;
    for s in scores.iter_mut() {
        *s *= inv_sum;
    }

    out.fill(0.0);
    for (idx, blk) in norm_blocks.iter().rev().enumerate() {
        let w = scores[idx];
        for (dst, &val) in out.iter_mut().zip(blk.iter()) {
            *dst += w * val;
        }
    }
    let w_cur = scores[m - 1];
    for (dst, &val) in out.iter_mut().zip(norm_cur.iter()) {
        *dst += w_cur * val;
    }
}

/// Depthwise softmax attention over an already-ordered stack of normalized states
/// (used for `mix(bank, bank_out, loop.msg_query)` on `pass > 0`).
fn mix_prestacked_into(
    states: &[Vec<f32>],
    query: &[f32],
    scores_buf: &mut [f32],
    out: &mut [f32],
    isa: CpuIsa,
) {
    let m = states.len();
    debug_assert!(m >= 1);
    let inv_sqrt_d = 1.0f32 / (query.len() as f32).sqrt();
    let scores = &mut scores_buf[..m];

    let mut max_s = f32::NEG_INFINITY;
    for (idx, st) in states.iter().enumerate() {
        let s = dot_f32_slice(st, query, isa) * inv_sqrt_d;
        scores[idx] = s;
        if s > max_s {
            max_s = s;
        }
    }

    let mut exp_sum = 0.0f32;
    for s in scores.iter_mut() {
        let e = (*s - max_s).exp();
        *s = e;
        exp_sum += e;
    }
    let inv_sum = 1.0 / exp_sum;
    for s in scores.iter_mut() {
        *s *= inv_sum;
    }

    out.fill(0.0);
    for (idx, st) in states.iter().enumerate() {
        let w = scores[idx];
        for (dst, &val) in out.iter_mut().zip(st.iter()) {
            *dst += w * val;
        }
    }
}

/// Cross-pass loop controller modulation (`ref_inkling2.cpp` lines 263-273):
/// `cur = (cur - tanh(ctrl_forget @ gate) * cur) + tanh(ctrl_gain @ gate) * message`
/// where `gate = ctrl_down @ [rms_norm(cur, 1e-6); rms_norm(message, 1e-6)]`.
#[allow(clippy::too_many_arguments)]
fn apply_loop_control(
    raw_file: &[u8],
    pool: &MatvecPool,
    cur: &mut [f32],
    message: &[f32],
    loop_w: &LoopLayerWeights,
    ctrl: usize,
    ctrl_cat: &mut [f32],
    ctrl_gate: &mut [f32],
    ctrl_gain: &mut [f32],
    ctrl_forget: &mut [f32],
    act_q8: &mut Q8_0Activation,
    isa: CpuIsa,
) -> Result<()> {
    let n_embd = cur.len();
    let (cat_cur, cat_msg) = ctrl_cat.split_at_mut(n_embd);
    rms_norm_unweighted_into(cur, MIX_AND_CTRL_RMS_EPS, cat_cur);
    rms_norm_unweighted_into(message, MIX_AND_CTRL_RMS_EPS, cat_msg);

    let down_mat = &loop_w.ctrl_down[ctrl];
    if uses_q8_0_activation(down_mat.qtype) {
        act_q8.quantize_into(ctrl_cat)?;
    }
    pool.matvec_with_act(raw_file, down_mat, ctrl_cat, act_q8, ctrl_gate, isa)?;

    let gain_mat = &loop_w.ctrl_gain[ctrl];
    let forget_mat = &loop_w.ctrl_forget[ctrl];
    if uses_q8_0_activation(gain_mat.qtype) || uses_q8_0_activation(forget_mat.qtype) {
        act_q8.quantize_into(ctrl_gate)?;
    }
    pool.matvec_with_act(raw_file, gain_mat, ctrl_gate, act_q8, ctrl_gain, isa)?;
    pool.matvec_with_act(raw_file, forget_mat, ctrl_gate, act_q8, ctrl_forget, isa)?;

    for (((c, &m), &g_raw), &f_raw) in cur
        .iter_mut()
        .zip(message.iter())
        .zip(ctrl_gain.iter())
        .zip(ctrl_forget.iter())
    {
        let gain = g_raw.tanh();
        let forget = f_raw.tanh();
        *c = (*c - forget * *c) + gain * m;
    }
    Ok(())
}

/// Causal short convolution with residual and optional per-head input-dependent
/// dynamic taps (exact match to `llama_model_inkling2::graph::convolve`).
#[allow(clippy::too_many_arguments)]
fn run_short_conv(
    cur: &[f32],
    static_taps: &[f32],
    dyn_taps: Option<&[f32]>,
    sc_state: &ShortConvState,
    channel_offset: usize,
    n_conv: usize,
    out: &mut [f32],
) -> Result<()> {
    let n_channels = cur.len();
    let d_conv = n_conv - 1;

    // Residual `+ cur` plus current static tap (`n_conv - 1`).
    let w_cur = &static_taps[d_conv * n_channels..(d_conv + 1) * n_channels];
    for ((dst, &x_val), &w_val) in out.iter_mut().zip(cur.iter()).zip(w_cur.iter()) {
        *dst = x_val + x_val * w_val;
    }

    // Past static taps: tap `j` multiplies `lag = d_conv - j` (`0 = oldest`).
    for j in 0..d_conv {
        let lag = d_conv - j;
        let hist = &sc_state.history_lag(lag)?[channel_offset..channel_offset + n_channels];
        let w_tap = &static_taps[j * n_channels..(j + 1) * n_channels];
        for ((dst, &h_val), &w_val) in out.iter_mut().zip(hist.iter()).zip(w_tap.iter()) {
            *dst += h_val * w_val;
        }
    }

    // Optional dynamic taps (`[n_heads][n_conv]`, where `lag = 0` is current).
    let denom_terms = if let Some(dyn_t) = dyn_taps {
        let n_heads = dyn_t.len() / n_conv;
        let head_dim = n_channels / n_heads;
        for h in 0..n_heads {
            let tap = dyn_t[h * n_conv];
            let start = h * head_dim;
            let end = start + head_dim;
            for (dst, &x_val) in out[start..end].iter_mut().zip(cur[start..end].iter()) {
                *dst += x_val * tap;
            }
        }
        for lag in 1..n_conv {
            let hist = &sc_state.history_lag(lag)?[channel_offset..channel_offset + n_channels];
            for h in 0..n_heads {
                let tap = dyn_t[h * n_conv + lag];
                let start = h * head_dim;
                let end = start + head_dim;
                for (dst, &h_val) in out[start..end].iter_mut().zip(hist[start..end].iter()) {
                    *dst += h_val * tap;
                }
            }
        }
        2 * n_conv + 1
    } else {
        n_conv + 1
    };

    let inv_scale = 1.0f32 / (denom_terms as f32).sqrt();
    for dst in out.iter_mut() {
        *dst *= inv_scale;
    }
    Ok(())
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn emit_utf8_chunks(
    raw_bytes: &[u8],
    emitted: &mut usize,
    flush_incomplete: bool,
    on_piece: &mut dyn FnMut(&str) -> bool,
) -> bool {
    while *emitted < raw_bytes.len() {
        let pending = &raw_bytes[*emitted..];
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                *emitted = raw_bytes.len();
                if !valid.is_empty() && !on_piece(valid) {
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
                    if !on_piece(valid) {
                        return false;
                    }
                }
                match err.error_len() {
                    Some(bad_len) => {
                        *emitted += bad_len;
                        if !on_piece("\u{FFFD}") {
                            return false;
                        }
                    }
                    None => {
                        if flush_incomplete {
                            *emitted = raw_bytes.len();
                            if !on_piece("\u{FFFD}") {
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

    #[inline]
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
    }
}

fn sample_logits(
    logits: &[f32],
    temperature: f32,
    top_k: usize,
    top_p: f32,
    rng: &mut SplitMix64,
) -> u32 {
    if temperature <= 0.0 || !temperature.is_finite() {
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

    let inv_temp = 1.0 / temperature;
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

    let k = if top_k > 0 && top_k < candidates.len() {
        top_k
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

    let clamped_p = top_p.clamp(1e-6, 1.0);
    if clamped_p < 1.0 {
        let mut cum = 0.0f32;
        let mut keep = 1usize;
        for (idx, &(_, p)) in candidates.iter().enumerate() {
            cum += p;
            keep = idx + 1;
            if cum >= clamped_p {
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

    let u = rng.next_f32();
    let mut cdf = 0.0f32;
    for &(id, p) in &candidates {
        cdf += p;
        if u < cdf {
            return id as u32;
        }
    }
    candidates[candidates.len() - 1].0 as u32
}

// ============================================================================
// Hermetic Unit Tests (Synthetic Micro `inkling2_loop` GGUF)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::gguf_loader::{gpt2_bytes_to_unicode, TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use super::super::gguf_preflight::GGUF_MAGIC;
    use super::super::quant_kernels::f32_to_bf16;
    use super::*;

    enum TestKvVal {
        U32(u32),
        F32(f32),
        Bool(bool),
        Str(String),
        U32Arr(Vec<u32>),
        I32Arr(Vec<i32>),
        BoolArr(Vec<bool>),
        StrArr(Vec<String>),
    }

    struct TestTensor {
        name: String,
        dims: Vec<u64>,
        qtype: GgmlType,
        bytes: Vec<u8>,
    }

    fn write_gguf_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn encode_f32_slice(vals: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes
    }

    fn encode_bf16_slice(vals: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vals.len() * 2);
        for &v in vals {
            bytes.extend_from_slice(&f32_to_bf16(v).to_le_bytes());
        }
        bytes
    }

    fn det_weights(len: usize, seed: usize, scale: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let x = ((i
                    .wrapping_mul(73)
                    .wrapping_add(seed.wrapping_mul(137))
                    .wrapping_add(19))
                    % 257) as f32;
                ((x / 128.0) - 1.0) * scale
            })
            .collect()
    }

    fn build_gguf_bytes(kvs: &[(&str, TestKvVal)], tensors: &[TestTensor]) -> Vec<u8> {
        const ALIGN: usize = 32;
        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&(kvs.len() as u64).to_le_bytes());

        for (key, val) in kvs {
            write_gguf_str(&mut out, key);
            match val {
                TestKvVal::U32(v) => {
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                TestKvVal::F32(v) => {
                    out.extend_from_slice(&6u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                TestKvVal::Bool(v) => {
                    out.extend_from_slice(&7u32.to_le_bytes());
                    out.push(u8::from(*v));
                }
                TestKvVal::Str(s) => {
                    out.extend_from_slice(&8u32.to_le_bytes());
                    write_gguf_str(&mut out, s);
                }
                TestKvVal::U32Arr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                TestKvVal::I32Arr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&5u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                TestKvVal::BoolArr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&7u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.push(u8::from(v));
                    }
                }
                TestKvVal::StrArr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&8u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for s in arr {
                        write_gguf_str(&mut out, s);
                    }
                }
            }
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for t in tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + t.bytes.len();
        }

        for (t, &off) in tensors.iter().zip(offsets.iter()) {
            write_gguf_str(&mut out, &t.name);
            out.extend_from_slice(&(t.dims.len() as u32).to_le_bytes());
            for &d in &t.dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&t.qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }

        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for (t, &off) in tensors.iter().zip(offsets.iter()) {
            let abs = data_start + off;
            if out.len() < abs {
                out.resize(abs, 0);
            }
            out.extend_from_slice(&t.bytes);
        }
        out
    }

    struct MicroSpec {
        n_phys: usize,
        core_start: usize,
        core_end: usize,
        n_passes: usize,
        block_size: usize,
        include_shared_expert: bool,
        nonzero_loop_ctrl: bool,
    }

    /// Build a synthetic micro `inkling2_loop` GGUF exercising EVERY feature:
    /// - 8 physical layers (`block_size = 2`), prelude `[0, 2)`, looped core
    ///   `[2, 6)` with `n_passes = 2` (`n_slot = 12` logical KV + ShortConv slots),
    ///   epilogue `[6, 8)`
    /// - SWA layers (`0, 2, 4, 6`) + Full-attention layers (`1, 3, 5, 7`) with
    ///   separate Q/K/V norms and dynamic K/V conv projections
    /// - Attention Residuals + non-zero `loop_*` controllers (with non-empty
    ///   previous-pass bank so `mix(bank, bank_out, msg_query)` attends over 2
    ///   states!)
    /// - 4E / 2A Sparse MoE with `exp_probs_b.bias`, SiTU activation, and
    ///   optional shared expert (`shexp`)
    /// - Padded vocabulary (`vocab_unpadded = 264`, `vocab_padded = 272`) +
    ///   final logit softcap `30.0`.
    fn build_micro_inkling2_gguf(spec: &MicroSpec) -> Vec<u8> {
        let n_phys = spec.n_phys;
        let n_embd = 32usize;
        let n_head = 4usize;
        let n_head_kv = 2usize;
        let head_dim = 8usize;
        let n_embd_q = n_head * head_dim; // 32
        let n_embd_kv = n_head_kv * head_dim; // 16
        let n_rel = 4usize;
        let n_swa = 4usize;
        let n_rel_extent = 6usize;
        let l_cache = 4usize;
        let n_expert = 4usize;
        let n_expert_used = 2usize;
        let n_ff_exp = 16usize;
        let gate_rank = 8usize;

        // Build 256 GPT-2 byte tokens + 8 control tokens = 264 unpadded (padded to 272).
        let b2u = gpt2_bytes_to_unicode();
        let mut vocab: Vec<String> = (0..256).map(|b| b2u[b].to_string()).collect();
        let mut token_types = vec![TOKEN_TYPE_NORMAL; 256];
        let specials = [
            "<|endoftext|>",                  // 256
            "<|message_user|>",               // 257
            "<|message_model|>",              // 258
            "<|message_system|>",             // 259
            "<|message_tool|>",               // 260
            "<|content_text|>",               // 261
            "<|end_message|>",                // 262
            "<|content_model_end_sampling|>", // 263 (EOS/EOT)
        ];
        for sp in specials {
            vocab.push(sp.to_string());
            token_types.push(TOKEN_TYPE_CONTROL);
        }
        let vocab_unpadded = vocab.len(); // 264
        let vocab_padded = vocab_unpadded + 8; // 272

        let swa_pattern: Vec<bool> = (0..n_phys).map(|i| i % 2 == 0).collect();

        let kvs = vec![
            (
                "general.architecture",
                TestKvVal::Str("inkling2_loop".into()),
            ),
            ("general.name", TestKvVal::Str("Micro-Inkling2-Loop".into())),
            ("inkling2_loop.block_count", TestKvVal::U32(n_phys as u32)),
            ("inkling2_loop.context_length", TestKvVal::U32(64)),
            (
                "inkling2_loop.embedding_length",
                TestKvVal::U32(n_embd as u32),
            ),
            (
                "inkling2_loop.feed_forward_length",
                TestKvVal::U32(n_ff_exp as u32),
            ),
            (
                "inkling2_loop.expert_feed_forward_length",
                TestKvVal::U32(n_ff_exp as u32),
            ),
            (
                "inkling2_loop.attention.head_count",
                TestKvVal::U32Arr(vec![n_head as u32; n_phys]),
            ),
            (
                "inkling2_loop.attention.head_count_kv",
                TestKvVal::U32Arr(vec![n_head_kv as u32; n_phys]),
            ),
            (
                "inkling2_loop.attention.key_length",
                TestKvVal::U32(head_dim as u32),
            ),
            (
                "inkling2_loop.attention.value_length",
                TestKvVal::U32(head_dim as u32),
            ),
            (
                "inkling2_loop.attention.layer_norm_rms_epsilon",
                TestKvVal::F32(1e-6),
            ),
            ("inkling2_loop.attention.qk_clip", TestKvVal::F32(8.0)),
            (
                "inkling2_loop.attention.relative_length",
                TestKvVal::U32(n_rel as u32),
            ),
            (
                "inkling2_loop.attention.relative_extent",
                TestKvVal::U32(n_rel_extent as u32),
            ),
            ("inkling2_loop.attention.relative_clip", TestKvVal::F32(4.0)),
            ("inkling2_loop.attention.log_scale_floor", TestKvVal::U32(4)),
            (
                "inkling2_loop.attention.log_scale_alpha",
                TestKvVal::F32(0.1),
            ),
            (
                "inkling2_loop.attention.sliding_window",
                TestKvVal::U32(n_swa as u32),
            ),
            (
                "inkling2_loop.attention.sliding_window_pattern",
                TestKvVal::BoolArr(swa_pattern.clone()),
            ),
            (
                "inkling2_loop.attn_res.block_size",
                TestKvVal::U32(spec.block_size as u32),
            ),
            (
                "inkling2_loop.shortconv.l_cache",
                TestKvVal::U32(l_cache as u32),
            ),
            (
                "inkling2_loop.expert_count",
                TestKvVal::U32(n_expert as u32),
            ),
            (
                "inkling2_loop.expert_used_count",
                TestKvVal::U32(n_expert_used as u32),
            ),
            ("inkling2_loop.activation.situ_beta", TestKvVal::F32(4.0)),
            (
                "inkling2_loop.activation.situ_linear_beta",
                TestKvVal::F32(25.0),
            ),
            ("inkling2_loop.expert_weights_scale", TestKvVal::F32(4.0)),
            (
                "inkling2_loop.final_logit_softcapping",
                TestKvVal::F32(30.0),
            ),
            (
                "inkling2_loop.vocab_size",
                TestKvVal::U32(vocab_padded as u32),
            ),
            (
                "inkling2_loop.vocab_size_unpadded",
                TestKvVal::U32(vocab_unpadded as u32),
            ),
            (
                "inkling2_loop.loop.start",
                TestKvVal::U32(spec.core_start as u32),
            ),
            (
                "inkling2_loop.loop.end",
                TestKvVal::U32(spec.core_end as u32),
            ),
            (
                "inkling2_loop.loop.count",
                TestKvVal::U32(spec.n_passes as u32),
            ),
            (
                "inkling2_loop.loop.gate_rank",
                TestKvVal::U32(gate_rank as u32),
            ),
            ("inkling2_loop.loop.varying", TestKvVal::Bool(false)),
            ("tokenizer.ggml.model", TestKvVal::Str("gpt2".into())),
            ("tokenizer.ggml.pre", TestKvVal::Str("inkling2".into())),
            ("tokenizer.ggml.tokens", TestKvVal::StrArr(vocab)),
            ("tokenizer.ggml.token_type", TestKvVal::I32Arr(token_types)),
            ("tokenizer.ggml.eos_token_id", TestKvVal::U32(263)),
            ("tokenizer.ggml.eot_token_id", TestKvVal::U32(263)),
            ("tokenizer.ggml.add_bos_token", TestKvVal::Bool(false)),
        ];

        let mut tensors = vec![
            TestTensor {
                name: "token_embd.weight".into(),
                dims: vec![n_embd as u64, vocab_padded as u64],
                qtype: GgmlType::Bf16,
                bytes: encode_bf16_slice(&det_weights(n_embd * vocab_padded, 1, 0.25)),
            },
            TestTensor {
                name: "token_embd_norm.weight".into(),
                dims: vec![n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&vec![1.0; n_embd]),
            },
            TestTensor {
                name: "output.weight".into(),
                dims: vec![n_embd as u64, vocab_padded as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * vocab_padded, 2, 0.2)),
            },
            TestTensor {
                name: "output_norm.weight".into(),
                dims: vec![n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&vec![1.0; n_embd]),
            },
            TestTensor {
                name: "output_res_query.weight".into(),
                dims: vec![n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd, 3, 0.15)),
            },
        ];

        for (i, &is_swa) in swa_pattern.iter().enumerate() {
            let n_extent = if is_swa { n_swa } else { n_rel_extent };
            let seed_base = (i + 1) * 100;

            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_q.weight"),
                dims: vec![n_embd as u64, n_embd_q as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * n_embd_q, seed_base + 1, 0.18)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_k.weight"),
                dims: vec![n_embd as u64, n_embd_kv as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * n_embd_kv, seed_base + 2, 0.18)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_v.weight"),
                dims: vec![n_embd as u64, n_embd_kv as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * n_embd_kv, seed_base + 3, 0.18)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_output.weight"),
                dims: vec![n_embd_q as u64, n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd_q * n_embd, seed_base + 4, 0.18)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_gate.weight"),
                dims: vec![n_embd as u64, n_embd_q as u64],
                qtype: GgmlType::Bf16,
                bytes: encode_bf16_slice(&det_weights(n_embd * n_embd_q, seed_base + 5, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_q_clip.weight"),
                dims: vec![head_dim as u64, n_head as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&vec![1.0; head_dim * n_head]),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_sink_proj.weight"),
                dims: vec![n_embd as u64, n_head as u64],
                qtype: GgmlType::Bf16,
                bytes: encode_bf16_slice(&det_weights(n_embd * n_head, seed_base + 6, 0.15)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_rel.weight"),
                dims: vec![n_embd as u64, (n_rel * n_head) as u64],
                qtype: GgmlType::Bf16,
                bytes: encode_bf16_slice(&det_weights(n_embd * n_rel * n_head, seed_base + 7, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_rel_bias.weight"),
                dims: vec![n_rel as u64, n_extent as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_rel * n_extent, seed_base + 8, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_rel_clip.weight"),
                dims: vec![n_rel as u64, n_head as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&vec![1.0; n_rel * n_head]),
            });

            // Short convolutions
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_k_conv.weight"),
                dims: vec![l_cache as u64, n_embd_kv as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(l_cache * n_embd_kv, seed_base + 9, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_v_conv.weight"),
                dims: vec![l_cache as u64, n_embd_kv as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(l_cache * n_embd_kv, seed_base + 10, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.attn_post_conv.weight"),
                dims: vec![l_cache as u64, n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(l_cache * n_embd, seed_base + 11, 0.2)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_post_conv.weight"),
                dims: vec![l_cache as u64, n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(l_cache * n_embd, seed_base + 12, 0.2)),
            });

            if is_swa {
                tensors.push(TestTensor {
                    name: format!("blk.{i}.attn_norm.weight"),
                    dims: vec![n_embd as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&vec![1.0; n_embd]),
                });
            } else {
                for nm in ["attn_q_inp_norm", "attn_k_inp_norm", "attn_v_inp_norm"] {
                    tensors.push(TestTensor {
                        name: format!("blk.{i}.{nm}.weight"),
                        dims: vec![n_embd as u64],
                        qtype: GgmlType::F32,
                        bytes: encode_f32_slice(&vec![1.0; n_embd]),
                    });
                }
                tensors.push(TestTensor {
                    name: format!("blk.{i}.attn_k_conv_proj.weight"),
                    dims: vec![n_embd as u64, (l_cache * n_head_kv) as u64],
                    qtype: GgmlType::Bf16,
                    bytes: encode_bf16_slice(&det_weights(
                        n_embd * l_cache * n_head_kv,
                        seed_base + 13,
                        0.15,
                    )),
                });
                tensors.push(TestTensor {
                    name: format!("blk.{i}.attn_v_conv_proj.weight"),
                    dims: vec![n_embd as u64, (l_cache * n_head_kv) as u64],
                    qtype: GgmlType::Bf16,
                    bytes: encode_bf16_slice(&det_weights(
                        n_embd * l_cache * n_head_kv,
                        seed_base + 14,
                        0.15,
                    )),
                });
            }

            if i > 0 {
                if is_swa {
                    tensors.push(TestTensor {
                        name: format!("blk.{i}.attn_res_query.weight"),
                        dims: vec![n_embd as u64],
                        qtype: GgmlType::F32,
                        bytes: encode_f32_slice(&det_weights(n_embd, seed_base + 15, 0.2)),
                    });
                } else {
                    tensors.push(TestTensor {
                        name: format!("blk.{i}.attn_res_query.weight"),
                        dims: vec![n_embd as u64, 3],
                        qtype: GgmlType::F32,
                        bytes: encode_f32_slice(&det_weights(n_embd * 3, seed_base + 15, 0.2)),
                    });
                }
            }
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_res_query.weight"),
                dims: vec![n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd, seed_base + 16, 0.2)),
            });

            // Sparse MoE
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_norm.weight"),
                dims: vec![n_embd as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&vec![1.0; n_embd]),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_gate_inp.weight"),
                dims: vec![n_embd as u64, n_expert as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * n_expert, seed_base + 17, 0.25)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.exp_probs_b.bias"),
                dims: vec![n_expert as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_expert, seed_base + 18, 0.1)),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_gate_up_exps.weight"),
                dims: vec![n_embd as u64, (2 * n_ff_exp) as u64, n_expert as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(
                    n_embd * 2 * n_ff_exp * n_expert,
                    seed_base + 19,
                    0.15,
                )),
            });
            tensors.push(TestTensor {
                name: format!("blk.{i}.ffn_down_exps.weight"),
                dims: vec![n_ff_exp as u64, n_embd as u64, n_expert as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(
                    n_ff_exp * n_embd * n_expert,
                    seed_base + 20,
                    0.15,
                )),
            });

            if spec.include_shared_expert {
                let sh_ff = 8usize;
                tensors.push(TestTensor {
                    name: format!("blk.{i}.ffn_gate_shexp.weight"),
                    dims: vec![n_embd as u64, sh_ff as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(n_embd * sh_ff, seed_base + 21, 0.12)),
                });
                tensors.push(TestTensor {
                    name: format!("blk.{i}.ffn_up_shexp.weight"),
                    dims: vec![n_embd as u64, sh_ff as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(n_embd * sh_ff, seed_base + 22, 0.12)),
                });
                tensors.push(TestTensor {
                    name: format!("blk.{i}.ffn_down_shexp.weight"),
                    dims: vec![sh_ff as u64, n_embd as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(sh_ff * n_embd, seed_base + 23, 0.12)),
                });
            }
        }

        // Loop core controller tensors for `core_start..core_end`.
        let ctrl_scale = if spec.nonzero_loop_ctrl { 0.35 } else { 0.0 };
        for il in spec.core_start..spec.core_end {
            let lseed = 5000 + il * 50;
            tensors.push(TestTensor {
                name: format!("blk.{il}.loop_msg_query.weight"),
                dims: vec![n_embd as u64, LOOP_CTRL_COUNT as u64],
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(&det_weights(n_embd * LOOP_CTRL_COUNT, lseed, 0.25)),
            });
            for (c_idx, cname) in ["q", "k", "v", "ffn"].iter().enumerate() {
                tensors.push(TestTensor {
                    name: format!("blk.{il}.loop_{cname}_ctrl_down.weight"),
                    dims: vec![(2 * n_embd) as u64, gate_rank as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(
                        2 * n_embd * gate_rank,
                        lseed + 1 + c_idx * 3,
                        ctrl_scale,
                    )),
                });
                tensors.push(TestTensor {
                    name: format!("blk.{il}.loop_{cname}_ctrl_gain.weight"),
                    dims: vec![gate_rank as u64, n_embd as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(
                        gate_rank * n_embd,
                        lseed + 2 + c_idx * 3,
                        ctrl_scale,
                    )),
                });
                tensors.push(TestTensor {
                    name: format!("blk.{il}.loop_{cname}_ctrl_forget.weight"),
                    dims: vec![gate_rank as u64, n_embd as u64],
                    qtype: GgmlType::F32,
                    bytes: encode_f32_slice(&det_weights(
                        gate_rank * n_embd,
                        lseed + 3 + c_idx * 3,
                        ctrl_scale,
                    )),
                });
            }
        }

        build_gguf_bytes(&kvs, &tensors)
    }

    fn default_micro_spec() -> MicroSpec {
        MicroSpec {
            n_phys: 8,
            core_start: 2,
            core_end: 6,
            n_passes: 2,
            block_size: 2,
            include_shared_expert: true,
            nonzero_loop_ctrl: true,
        }
    }

    #[test]
    fn micro_inkling2_loop_config_and_slot_expansion() {
        let bytes = build_micro_inkling2_gguf(&default_micro_spec());
        let gguf = GgufModelFile::from_bytes(bytes).unwrap();
        let engine = NativeInkling2Engine::from_gguf_with_kv(
            gguf,
            32,
            Some(KvPrecision::F32),
            "micro-inkling2".into(),
        )
        .unwrap();

        let cfg = engine.config();
        assert_eq!(cfg.architecture, "inkling2_loop");
        assert_eq!(cfg.n_phys, 8);
        assert_eq!(cfg.n_slot, 12); // 8 + (2 - 1) * (6 - 2)
        assert_eq!(cfg.layer_phys(0), 0);
        assert_eq!(cfg.layer_phys(7), 7);
        assert_eq!(cfg.layer_phys(8), 2);
        assert_eq!(cfg.layer_phys(9), 3);
        assert_eq!(cfg.layer_phys(10), 4);
        assert_eq!(cfg.layer_phys(11), 5);
        assert_eq!(cfg.num_phys_swa_layers(), 4);
        assert_eq!(cfg.num_phys_full_layers(), 4);
        assert_eq!(cfg.num_slot_swa_layers(), 6);
        assert_eq!(cfg.num_slot_full_layers(), 6);
        assert_eq!(cfg.vocab_size_unpadded, 264);
        assert_eq!(cfg.vocab_size_padded, 272);
        assert_eq!(engine.engine_kind(), EngineKind::InProcessRust);
    }

    #[test]
    fn micro_inkling2_loop_control_weights_affect_logits_and_are_finite() {
        let mut spec_zero = default_micro_spec();
        spec_zero.nonzero_loop_ctrl = false;
        let bytes_zero = build_micro_inkling2_gguf(&spec_zero);
        let bytes_nonzero = build_micro_inkling2_gguf(&default_micro_spec());

        let mut eng_zero = NativeInkling2Engine::from_gguf_with_kv(
            GgufModelFile::from_bytes(bytes_zero).unwrap(),
            32,
            Some(KvPrecision::F32),
            "zero-ctrl".into(),
        )
        .unwrap();
        let mut eng_nz = NativeInkling2Engine::from_gguf_with_kv(
            GgufModelFile::from_bytes(bytes_nonzero).unwrap(),
            32,
            Some(KvPrecision::F32),
            "nonzero-ctrl".into(),
        )
        .unwrap();

        // Feed 6 tokens past SWA window (4) and log_scale_floor (4) to test SWA eviction,
        // relative-bias distance clamping, log-scaled `tau > 1.0`, and ShortConv state.
        let prompt_toks = [65u32, 66, 67, 68, 69, 70];
        let mut logits_zero = Vec::new();
        let mut logits_nz = Vec::new();
        for (pos, &tok) in prompt_toks.iter().enumerate() {
            logits_zero = eng_zero.forward_logits(tok, pos).unwrap().to_vec();
            logits_nz = eng_nz.forward_logits(tok, pos).unwrap().to_vec();
        }

        assert_eq!(logits_zero.len(), 264);
        assert_eq!(logits_nz.len(), 264);
        assert!(logits_zero.iter().all(|v| v.is_finite() && v.abs() <= 30.0));
        assert!(logits_nz.iter().all(|v| v.is_finite() && v.abs() <= 30.0));

        // Non-zero loop controllers on pass 1 must measurably change final logits.
        let max_diff = logits_zero
            .iter()
            .zip(logits_nz.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff > 1e-3,
            "expected non-zero loop controllers to affect logits, got max_diff={max_diff}"
        );

        // Verify MoE residency tracker recorded all 12 logical slots * 2 experts * 6 tokens = 144 touches.
        let telem = eng_nz.residency_telemetry();
        assert_eq!(telem.total_experts, 8 * 4);
        assert_eq!(telem.ram_hits + telem.nvme_misses, 12 * 2 * 6);
        assert_eq!(telem.vram_hits, 0);
    }

    #[test]
    fn micro_inkling2_kv_precisions_and_reset_reclamation() {
        let bytes = build_micro_inkling2_gguf(&default_micro_spec());

        let mut ref_logits = Vec::new();
        for precision in [
            KvPrecision::F32,
            KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0,
        ] {
            let gguf = GgufModelFile::from_bytes(bytes.clone()).unwrap();
            let mut engine = NativeInkling2Engine::from_gguf_with_kv(
                gguf,
                32,
                Some(precision),
                format!("micro-{precision}"),
            )
            .unwrap();

            let before = engine.kv_stats();
            assert_eq!(before.pages_allocated, 0);
            assert!(before.recurrent_state_bytes > 0);
            let baseline_bytes = before.allocated_bytes;

            for pos in 0..8usize {
                let logits = engine.forward_logits(65 + (pos as u32), pos).unwrap();
                assert!(logits.iter().all(|v| v.is_finite()));
                if pos == 7 {
                    if precision == KvPrecision::F32 {
                        ref_logits = logits.to_vec();
                    } else {
                        let max_err = logits
                            .iter()
                            .zip(ref_logits.iter())
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0f32, f32::max);
                        let tol = if precision == KvPrecision::Q8_0 {
                            0.15
                        } else {
                            1.0
                        };
                        assert!(
                            max_err < tol,
                            "KV precision {precision} diverged from F32: max_err={max_err}"
                        );
                    }
                }
            }

            let during = engine.kv_stats();
            assert_eq!(during.pages_allocated, 12); // 1 page per logical slot
            assert!(during.allocated_bytes > baseline_bytes);

            // Reset must drop all KV pages back to baseline recurrent-only footprint.
            engine.reset_kv();
            let after = engine.kv_stats();
            assert_eq!(after.pages_allocated, 0);
            assert_eq!(after.allocated_bytes, baseline_bytes);

            // Re-running token 0 after reset must produce bit-identical logits.
            let first = engine.forward_logits(65, 0).unwrap().to_vec();
            engine.reset_kv();
            let second = engine.forward_logits(65, 0).unwrap().to_vec();
            assert_eq!(first, second, "reset_kv left stale KV or ShortConv state");
        }
    }

    #[test]
    fn micro_inkling2_native_causal_model_streaming_and_chat_template() {
        let bytes = build_micro_inkling2_gguf(&default_micro_spec());
        let gguf = GgufModelFile::from_bytes(bytes).unwrap();
        let mut engine = NativeInkling2Engine::from_gguf_with_kv(
            gguf,
            32,
            None, // exercise hardware-adaptive resolve_auto_kv_plan
            "micro-inkling2-auto".into(),
        )
        .unwrap();

        let messages = vec![
            NativeChatMessage::new("system", "Be concise."),
            NativeChatMessage::new("user", "Hi"),
        ];
        let prompt = engine.format_chat_prompt(&messages, None);
        assert_eq!(
            prompt,
            "<|message_system|><|content_text|>Be concise.<|end_message|>\
             <|message_system|><|content_text|>Thinking effort level: 0.9<|end_message|>\
             <|message_user|><|content_text|>Hi<|end_message|>"
        );

        let prompt_zero = format_inkling2_chat_prompt_with_effort(
            &[NativeChatMessage::new("user", "6*7")],
            None,
            0.0,
        );
        assert_eq!(
            prompt_zero,
            "<|message_system|><|content_text|>Thinking effort level: 0<|end_message|>\
             <|message_user|><|content_text|>6*7<|end_message|>"
        );

        let mut chunks = String::new();
        let res = NativeCausalModel::generate_streaming(
            &mut engine,
            "Hi",
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |piece| {
                chunks.push_str(piece);
                true
            },
        )
        .unwrap();
        assert_eq!(engine.architecture(), "inkling2_loop");
        assert_eq!(res.text, chunks);
        assert!(res.prompt_tokens >= 2);
        assert!(!res.token_ids.is_empty());
        assert!(res.kv_stats.allocated_bytes > 0);
    }

    #[test]
    fn clip_and_mix_math_exact_identities() {
        let mut v = vec![3.0f32, 4.0]; // norm = 5.0
        clip_inplace(&mut v, None, 10.0);
        assert_eq!(v, vec![3.0, 4.0]);

        clip_inplace(&mut v, Some(&[2.0, 2.0]), 5.0); // scaled [6, 8], norm = 10 -> clipped to [3, 4]
        assert!((v[0] - 3.0).abs() < 1e-6);
        assert!((v[1] - 4.0).abs() < 1e-6);

        // Single-state mix returns norm(cur) identically.
        let cur = vec![2.0f32, 0.0, 0.0, 0.0];
        let mut norm_cur = vec![0.0f32; 4];
        rms_norm_unweighted_into(&cur, MIX_AND_CTRL_RMS_EPS, &mut norm_cur);
        let mut scores = vec![0.0f32; 4];
        let mut out = vec![0.0f32; 4];
        mix_normalized_into(
            &[],
            &norm_cur,
            &[0.5, -0.5, 0.25, 0.75],
            &mut scores,
            &mut out,
            CpuIsa::Scalar,
        );
        for (a, b) in out.iter().zip(norm_cur.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }
}
