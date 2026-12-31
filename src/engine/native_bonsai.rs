//! Pure-Rust in-process Tier 3 **Ternary-Bonsai-2.5-27B** (`qwen35` + Prism
//! Hadamard + `PTQ1_0`) neural inference engine (`EngineKind::InProcessRust`).
//!
//! Implements the exact `PrismML-Eng/llama.cpp` `llama_model_qwen35` forward
//! pass directly over a zero-copy memory-mapped GGUF v2/v3 file with zero
//! external ML binaries and zero new Cargo dependencies:
//! - Token embedding lookup (`PTQ1_0` or any supported GGUF quant) with Prism
//!   inverse Walsh-Hadamard transform (`FWHT` followed by per-channel signs)
//! - Hybrid 3:1 **Gated DeltaNet** (48 recurrent linear-attention layers) +
//!   **Full Causal GQA Attention** (16 layers at `(l + 1) % 4 == 0`)
//! - Exact PrismML Gated DeltaNet recurrence:
//!   causal depthwise `conv1d` (`kernel = 4`) + `SiLU`, L2-normalized `Q`/`K`,
//!   modulo head broadcast (`k_head = v_head % group_count`),
//!   `g = exp(ssm_a * softplus(alpha + dt_bias))`, `beta = sigmoid(beta_raw)`,
//!   state update `S = g * S + k * (beta * (v - S^T k))^T`,
//!   `y = (S^T q) / sqrt(head_k_dim)`, gated RMSNorm (`rms_norm(y, ssm_norm) * silu(z)`),
//!   and optional `prism.hadamard.gdn_v_grouped` tiled-to-grouped head permutation
//! - Exact Qwen3.5 Full Attention: interleaved `[Q, q_gate]` projection,
//!   per-head `Q`/`K` RMSNorm, partial `IMROPE` / NeoX RoPE (`rope_dim = 64` of `256`),
//!   lazy paged quantized [`KvCache`] (`Q8_0` / `RotatedQ4_0` / `F16` / `F32`),
//!   and sigmoid query output gating (`attn_out *= sigmoid(q_gate)`)
//! - SwiGLU FFN (`silu(gate) * up`) with forward Prism Hadamard activation
//!   rotation (`signs` followed by blockwise normalized Sylvester `FWHT`)
//!   reused across sibling projections (`attn_qkv`/`attn_gate`, `attn_q`/`k`/`v`,
//!   `ffn_gate`/`ffn_up`)
//! - Multi-threaded SIMD quantized matvec via
//!   [`crate::engine::k_quants::matvec_parallel`] (dispatching NEON/AVX2
//!   [`crate::engine::k_quants::vec_dot_ptq1_0_f32_fast`])
//! - Direct [`NativeCausalModel`] implementation for zero-binary OpenAI HTTP/SSE
//!   serving while staying strictly under `<8 GiB` RAM on 27B ternary weights.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::compute_backend::{
    metal_single_cb_state_budget_bytes, ComputeBackendKind, ComputeDevicePreference,
    GpuComputeExecutor, GpuMatvecJob,
};
use super::gguf_loader::{
    is_non_finite_logits_halt, non_finite_logits_fault, sample_logits_with_scratch, GgufArray,
    GgufModelFile, GgufTokenizer, GgufValue, IncrementalTokenState, RopeTableCache,
    SamplingScratch, SplitMix64, DEFAULT_ROPE_CACHE_MAX_POS,
};
use super::gguf_preflight::GgmlType;
#[cfg(test)]
use super::gpu_metal::kv_q4_rot_head_bytes;
use super::gpu_metal::{MetalBatchEncoder, MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::hardware_probe::probe_hardware;
use super::k_quants::{dequantize_row, matvec_batch_q8_0, matvec_parallel, row_byte_size};
use super::kv_cache::{
    measured_available_ram_mb_for_auto_kv, resolve_auto_kv_plan_with_provenance,
    resolve_explicit_kv_context_with_provenance, KvCache, KvCacheStats, KvLayerSpec, KvPrecision,
    KvPrefixCheckpoint, DEFAULT_KV_PAGE_TOKENS,
};
use super::native_gemma3::{NativeGenOptions, NativeGenResult};
use super::native_server::{
    format_chat_prompt_for_arch, NativeCausalModel, NativeChatMessage, NativeStreamResult,
};
use super::quant_kernels::{
    apply_prism_hadamard_activation, detect_cpu_isa, dot_f32_slice, fwht_normalized_inplace, CpuIsa,
};
use super::EngineKind;

/// Architectural hyperparameters parsed from a `qwen35` / Ternary-Bonsai GGUF
/// header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BonsaiConfig {
    pub architecture: String,
    pub model_name: Option<String>,
    pub n_layers: usize,
    pub n_embd: usize,
    pub n_ff: usize,
    pub n_head: usize,
    pub n_head_kv: usize,
    pub head_dim_k: usize,
    pub head_dim_v: usize,
    pub rope_dim: usize,
    pub rope_freq_base: f32,
    pub rope_sections: [i32; 4],
    pub rms_eps: f32,
    pub full_attention_interval: usize,
    /// Per-layer recurrence flag (`true` = Gated DeltaNet, `false` = Full Attention).
    pub recurrent_layers: Vec<bool>,
    pub ssm_conv_kernel: usize,
    pub ssm_state_size: usize,
    pub ssm_group_count: usize,
    pub ssm_time_step_rank: usize,
    pub ssm_inner_size: usize,
    pub context_length_train: Option<usize>,
    pub max_context: usize,
    pub vocab_size: usize,
    pub has_prism_hadamard: bool,
    pub prism_block_size: usize,
    pub prism_gdn_v_grouped: bool,
}

impl BonsaiConfig {
    /// Whether layer `layer_idx` (`0..n_layers`) is a recurrent Gated DeltaNet
    /// layer (`true`) or a Full Attention layer (`false`).
    #[inline]
    pub fn is_recurrent_layer(&self, layer_idx: usize) -> bool {
        self.recurrent_layers
            .get(layer_idx)
            .copied()
            .unwrap_or(false)
    }

    /// Number of Gated DeltaNet recurrent layers in the model.
    pub fn num_recurrent_layers(&self) -> usize {
        self.recurrent_layers.iter().filter(|&&r| r).count()
    }

    /// Number of full causal attention layers in the model.
    pub fn num_full_attention_layers(&self) -> usize {
        self.recurrent_layers.iter().filter(|&&r| !r).count()
    }

    /// Total causal conv1d channel width (`2 * num_k_heads * state_size + inner_size`).
    #[inline]
    pub fn conv_channels(&self) -> usize {
        2 * self.ssm_group_count * self.ssm_state_size + self.ssm_inner_size
    }

    fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?
            .to_string();
        ensure!(
            arch.eq_ignore_ascii_case("qwen35"),
            "NativeBonsaiEngine only supports `qwen35` architecture, got `{arch}`"
        );

        let n_layers = gguf
            .kv_u32("qwen35.block_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `qwen35.block_count`"))?
            as usize;
        let n_embd = gguf
            .kv_u32("qwen35.embedding_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `qwen35.embedding_length`"))?
            as usize;
        let n_ff = gguf
            .kv_u32("qwen35.feed_forward_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `qwen35.feed_forward_length`"))?
            as usize;
        let n_head = gguf
            .kv_u32("qwen35.attention.head_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `qwen35.attention.head_count`"))?
            as usize;
        let n_head_kv = gguf
            .kv_u32("qwen35.attention.head_count_kv")
            .unwrap_or(n_head as u32) as usize;

        ensure!(n_layers > 0, "qwen35.block_count must be > 0");
        ensure!(n_embd > 0, "qwen35.embedding_length must be > 0");
        ensure!(n_ff > 0, "qwen35.feed_forward_length must be > 0");
        ensure!(n_head > 0, "qwen35.attention.head_count must be > 0");
        ensure!(
            n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
            "qwen35 head_count ({n_head}) must be a positive multiple of head_count_kv ({n_head_kv})"
        );

        let head_dim_k = gguf
            .kv_u32("qwen35.attention.key_length")
            .map(|v| v as usize)
            .unwrap_or(n_embd / n_head);
        let head_dim_v = gguf
            .kv_u32("qwen35.attention.value_length")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k.is_multiple_of(2),
            "qwen35 key_length ({head_dim_k}) must be a positive even integer"
        );
        ensure!(
            head_dim_k == head_dim_v,
            "qwen35 key_length ({head_dim_k}) must equal value_length ({head_dim_v})"
        );

        let rope_dim = gguf
            .kv_u32("qwen35.rope.dimension_count")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            rope_dim > 0 && rope_dim.is_multiple_of(2) && rope_dim <= head_dim_k,
            "qwen35 rope_dim ({rope_dim}) must be positive, even, and <= head_dim_k ({head_dim_k})"
        );

        let rope_freq_base = gguf.kv_f32("qwen35.rope.freq_base").unwrap_or(10_000_000.0);
        ensure!(
            rope_freq_base.is_finite() && rope_freq_base > 0.0,
            "qwen35.rope.freq_base must be positive and finite"
        );

        let mut rope_sections = [0i32; 4];
        if let Some(secs) = kv_int_array(gguf, "qwen35.rope.dimension_sections") {
            for (dst, &src) in rope_sections.iter_mut().zip(secs.iter()) {
                *dst = src;
            }
        }

        let rms_eps = gguf
            .kv_f32("qwen35.attention.layer_norm_rms_epsilon")
            .unwrap_or(1e-6);
        ensure!(
            rms_eps.is_finite() && rms_eps > 0.0,
            "qwen35.attention.layer_norm_rms_epsilon must be positive and finite"
        );

        let full_attention_interval = gguf
            .kv_u32("qwen35.full_attention_interval")
            .map(|v| v as usize)
            .unwrap_or(4);
        ensure!(
            full_attention_interval > 0,
            "qwen35.full_attention_interval must be > 0"
        );

        let recurrent_layers = match gguf.metadata().get("qwen35.attention.recurrent_layers") {
            Some(GgufValue::Array(GgufArray::Bool(flags))) if flags.len() >= n_layers => {
                flags[..n_layers].to_vec()
            }
            Some(GgufValue::Bool(flag)) => vec![*flag; n_layers],
            _ => (0..n_layers)
                .map(|i| !(i + 1).is_multiple_of(full_attention_interval))
                .collect(),
        };

        let ssm_conv_kernel = gguf
            .kv_u32("qwen35.ssm.conv_kernel")
            .map(|v| v as usize)
            .unwrap_or(4);
        let ssm_state_size = gguf
            .kv_u32("qwen35.ssm.state_size")
            .map(|v| v as usize)
            .unwrap_or(128);
        let ssm_group_count = gguf
            .kv_u32("qwen35.ssm.group_count")
            .map(|v| v as usize)
            .unwrap_or(16);
        let ssm_time_step_rank = gguf
            .kv_u32("qwen35.ssm.time_step_rank")
            .map(|v| v as usize)
            .unwrap_or(48);
        let ssm_inner_size = gguf
            .kv_u32("qwen35.ssm.inner_size")
            .map(|v| v as usize)
            .unwrap_or(ssm_time_step_rank * ssm_state_size);

        if recurrent_layers.iter().any(|&r| r) {
            ensure!(ssm_conv_kernel > 0, "qwen35.ssm.conv_kernel must be > 0");
            ensure!(ssm_state_size > 0, "qwen35.ssm.state_size must be > 0");
            ensure!(ssm_group_count > 0, "qwen35.ssm.group_count must be > 0");
            ensure!(
                ssm_time_step_rank > 0 && ssm_time_step_rank.is_multiple_of(ssm_group_count),
                "qwen35.ssm.time_step_rank ({ssm_time_step_rank}) must be a positive multiple of group_count ({ssm_group_count})"
            );
            ensure!(
                ssm_inner_size == ssm_time_step_rank * ssm_state_size,
                "qwen35.ssm.inner_size ({ssm_inner_size}) must equal time_step_rank ({ssm_time_step_rank}) * state_size ({ssm_state_size})"
            );
        }

        if requested_max_context == 0 {
            bail!("qwen35 requested_max_context must be > 0 (got 0)");
        }
        let context_length_train = gguf
            .kv_u32("qwen35.context_length")
            .map(|v| v as usize)
            .filter(|&v| v > 0);
        let max_context = match context_length_train {
            Some(train) => requested_max_context.min(train),
            None => requested_max_context,
        };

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

        let has_prism_hadamard = gguf.kv_u32("prism.hadamard.version").is_some();
        let prism_block_size = gguf
            .kv_u32("prism.hadamard.block_size")
            .map(|v| v as usize)
            .unwrap_or(0);
        let prism_gdn_v_grouped = gguf
            .kv_bool("prism.hadamard.gdn_v_grouped")
            .unwrap_or(false);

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
            rope_dim,
            rope_freq_base,
            rope_sections,
            rms_eps,
            full_attention_interval,
            recurrent_layers,
            ssm_conv_kernel,
            ssm_state_size,
            ssm_group_count,
            ssm_time_step_rank,
            ssm_inner_size,
            context_length_train,
            max_context,
            vocab_size,
            has_prism_hadamard,
            prism_block_size,
            prism_gdn_v_grouped,
        })
    }
}

fn kv_int_array(gguf: &GgufModelFile, key: &str) -> Option<Vec<i32>> {
    match gguf.metadata().get(key)? {
        GgufValue::Array(GgufArray::I32(v)) => Some(v.clone()),
        GgufValue::Array(GgufArray::U32(v)) => v.iter().map(|&x| i32::try_from(x).ok()).collect(),
        GgufValue::Array(GgufArray::I64(v)) => v.iter().map(|&x| i32::try_from(x).ok()).collect(),
        GgufValue::Array(GgufArray::U64(v)) => v.iter().map(|&x| i32::try_from(x).ok()).collect(),
        _ => None,
    }
}

// ============================================================================
// PrismML Walsh-Hadamard Runtime Contract (`prism.hadamard.*`)
// ============================================================================

#[derive(Debug, Clone)]
struct PrismHadamardRuntime {
    enabled: bool,
    block_size: usize,
    explicit_signs: bool,
    signs_by_width: HashMap<usize, Vec<i32>>,
    weight_names: HashSet<String>,
    inverse_weight_names: HashSet<String>,
    gdn_v_grouped: bool,
    tied_output: bool,
}

impl PrismHadamardRuntime {
    fn from_gguf(gguf: &GgufModelFile) -> Result<Self> {
        let tied_output = gguf.kv_bool("prism.hadamard.tied_output").unwrap_or(false);
        let Some(version) = gguf.kv_u32("prism.hadamard.version") else {
            ensure!(
                !tied_output,
                "prism.hadamard.tied_output requires prism.hadamard.version == 2"
            );
            return Ok(Self {
                enabled: false,
                block_size: 0,
                explicit_signs: false,
                signs_by_width: HashMap::new(),
                weight_names: HashSet::new(),
                inverse_weight_names: HashSet::new(),
                gdn_v_grouped: false,
                tied_output: false,
            });
        };

        ensure!(
            version == 1 || version == 2,
            "unsupported prism.hadamard.version {version} (expected 1 or 2)"
        );
        ensure!(
            (version == 2) == tied_output,
            "prism.hadamard version 2 requires tied_output=true; version 1 forbids it"
        );
        if tied_output {
            ensure!(
                !gguf.has_tensor("output.weight"),
                "prism.hadamard.tied_output requires output.weight to be absent"
            );
        }

        let block_size = gguf
            .kv_u32("prism.hadamard.block_size")
            .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.block_size"))?
            as usize;
        ensure!(
            block_size >= 2 && block_size.is_power_of_two(),
            "invalid prism.hadamard.block_size {block_size} (must be power of two >= 2)"
        );

        let transform = gguf
            .kv_str("prism.hadamard.transform")
            .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.transform"))?;
        ensure!(
            transform == "normalized-sylvester-walsh-hadamard",
            "unsupported prism.hadamard.transform `{transform}`"
        );

        let axis = gguf
            .kv_str("prism.hadamard.axis")
            .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.axis"))?;
        ensure!(
            axis == "input-last-dimension",
            "unsupported prism.hadamard.axis `{axis}`"
        );

        let sign_mode = gguf
            .kv_str("prism.hadamard.sign_mode")
            .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.sign_mode"))?;
        ensure!(
            sign_mode == "identity" || sign_mode == "explicit",
            "unsupported prism.hadamard.sign_mode `{sign_mode}`"
        );
        let explicit_signs = sign_mode == "explicit";

        let mut signs_by_width = HashMap::new();
        if explicit_signs {
            let widths = kv_int_array(gguf, "prism.hadamard.sign_widths")
                .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.sign_widths"))?;
            let values = kv_int_array(gguf, "prism.hadamard.sign_values")
                .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.sign_values"))?;
            ensure!(
                !widths.is_empty(),
                "prism.hadamard.sign_mode is explicit but sign_widths is empty"
            );

            let mut off = 0usize;
            for w in widths {
                ensure!(
                    w > 0 && (w as usize).is_multiple_of(block_size),
                    "invalid prism.hadamard sign width {w} for block_size {block_size}"
                );
                let width = w as usize;
                ensure!(
                    off + width <= values.len(),
                    "prism.hadamard.sign_values truncated at width {width}"
                );
                ensure!(
                    !signs_by_width.contains_key(&width),
                    "duplicate prism.hadamard sign width {width}"
                );
                let slice = &values[off..off + width];
                for &s in slice {
                    ensure!(
                        s == 1 || s == -1,
                        "prism.hadamard sign values must be +/-1, found {s}"
                    );
                }
                signs_by_width.insert(width, slice.to_vec());
                off += width;
            }
            ensure!(
                off == values.len(),
                "prism.hadamard.sign_values length mismatch: consumed {off}, total {}",
                values.len()
            );
        }

        let weight_names_slice = gguf
            .kv_str_array("prism.hadamard.weight_names")
            .ok_or_else(|| anyhow::anyhow!("missing prism.hadamard.weight_names"))?;
        ensure!(
            !weight_names_slice.is_empty(),
            "prism.hadamard.weight_names must not be empty"
        );
        let mut weight_names = HashSet::with_capacity(weight_names_slice.len());
        for name in weight_names_slice {
            ensure!(
                weight_names.insert(name.clone()),
                "duplicate prism.hadamard weight name `{name}`"
            );
        }

        let mut inverse_weight_names = HashSet::new();
        if let Some(inv_slice) = gguf.kv_str_array("prism.hadamard.inverse_weight_names") {
            for name in inv_slice {
                ensure!(
                    name == "token_embd.weight",
                    "unsupported prism.hadamard inverse weight `{name}`"
                );
                ensure!(
                    !weight_names.contains(name) && inverse_weight_names.insert(name.clone()),
                    "duplicate prism.hadamard inverse weight `{name}`"
                );
            }
        }

        if tied_output {
            ensure!(
                inverse_weight_names.contains("token_embd.weight"),
                "prism.hadamard.tied_output requires token_embd.weight in inverse_weight_names"
            );
        } else if inverse_weight_names.contains("token_embd.weight")
            && !gguf.has_tensor("output.weight")
        {
            bail!("a tied Hadamard output requires version 2 and tied_output=true");
        }

        let gdn_v_grouped = gguf
            .kv_bool("prism.hadamard.gdn_v_grouped")
            .unwrap_or(false);

        Ok(Self {
            enabled: true,
            block_size,
            explicit_signs,
            signs_by_width,
            weight_names,
            inverse_weight_names,
            gdn_v_grouped,
            tied_output,
        })
    }

    #[inline]
    fn is_weight_folded(&self, name: &str) -> bool {
        self.enabled && self.weight_names.contains(name)
    }

    #[inline]
    fn is_output_folded(&self, has_explicit_output: bool) -> bool {
        if !self.enabled {
            return false;
        }
        if has_explicit_output {
            self.weight_names.contains("output.weight")
        } else {
            self.tied_output
        }
    }

    #[inline]
    fn is_token_embd_inverse(&self) -> bool {
        self.enabled && self.inverse_weight_names.contains("token_embd.weight")
    }

    fn validate_width(&self, width: usize, name: &str) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        ensure!(
            width.is_multiple_of(self.block_size),
            "prism.hadamard block_size {} does not divide width {width} for `{name}`",
            self.block_size
        );
        if self.explicit_signs {
            ensure!(
                self.signs_by_width.contains_key(&width),
                "prism.hadamard has no explicit sign vector for width {width} (`{name}`)"
            );
        }
        Ok(())
    }

    /// Forward Prism Hadamard activation transform (`H * (D * x)`):
    /// multiplies by explicit `+/-1` signs `D` first, then applies blockwise
    /// normalized Sylvester FWHT `H`.
    fn transform_activation_into(&self, src: &[f32], dst: &mut [f32]) -> Result<()> {
        ensure!(
            src.len() == dst.len(),
            "Prism Hadamard transform buffer length mismatch: {} != {}",
            src.len(),
            dst.len()
        );
        dst.copy_from_slice(src);
        self.transform_activation_inplace(dst)
    }

    /// In-place forward Prism Hadamard activation transform (`H * (D * x)`).
    fn transform_activation_inplace(&self, data: &mut [f32]) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.explicit_signs {
            let signs = self.signs_by_width.get(&data.len()).ok_or_else(|| {
                anyhow::anyhow!(
                    "missing Prism Hadamard sign vector for activation width {}",
                    data.len()
                )
            })?;
            apply_prism_hadamard_activation(data, self.block_size, signs)
        } else {
            fwht_normalized_inplace(data, self.block_size)
        }
    }

    /// Inverse Prism Hadamard transform (`D * (H * e)`) applied after looking up
    /// a Hadamard-latent token embedding row: applies normalized Sylvester FWHT
    /// `H` **first**, then multiplies by the `+/-1` sign vector `D`.
    fn inverse_embedding_inplace(&self, data: &mut [f32]) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        fwht_normalized_inplace(data, self.block_size)?;
        if self.explicit_signs {
            let signs = self.signs_by_width.get(&data.len()).ok_or_else(|| {
                anyhow::anyhow!(
                    "missing Prism Hadamard sign vector for embedding width {}",
                    data.len()
                )
            })?;
            for (v, &s) in data.iter_mut().zip(signs.iter()) {
                if s < 0 {
                    *v = -*v;
                }
            }
        }
        Ok(())
    }
}

/// Permute GDN value activations from Qwen3.5's tiled layout
/// `[head_dim, num_k_heads, ratio]` (`src_head = rep * num_k_heads + k_head`)
/// to PrismML's grouped layout `[head_dim, ratio, num_k_heads]`
/// (`dst_head = k_head * ratio + rep`) when `prism.hadamard.gdn_v_grouped` is
/// enabled on `ssm_out.weight` (exact match to `PrismML-Eng/llama.cpp`
/// `llama-graph.cpp::build_hadamard_input`).
pub fn permute_gdn_v_tiled_to_grouped_into(
    src: &[f32],
    dst: &mut [f32],
    num_k_heads: usize,
    num_v_heads: usize,
    head_dim: usize,
) -> Result<()> {
    ensure!(
        num_k_heads > 0 && num_v_heads.is_multiple_of(num_k_heads),
        "num_v_heads ({num_v_heads}) must be a positive multiple of num_k_heads ({num_k_heads})"
    );
    let expected = num_v_heads
        .checked_mul(head_dim)
        .ok_or_else(|| anyhow::anyhow!("GDN value activation width overflow"))?;
    ensure!(
        src.len() == expected && dst.len() == expected,
        "GDN permutation slice lengths ({}, {}) != expected {expected}",
        src.len(),
        dst.len()
    );
    let ratio = num_v_heads / num_k_heads;
    for k in 0..num_k_heads {
        for r in 0..ratio {
            let src_head = r * num_k_heads + k;
            let dst_head = k * ratio + r;
            let src_off = src_head * head_dim;
            let dst_off = dst_head * head_dim;
            dst[dst_off..dst_off + head_dim].copy_from_slice(&src[src_off..src_off + head_dim]);
        }
    }
    Ok(())
}

// ============================================================================
// Zero-copy matrix descriptors & layer weights
// ============================================================================

/// CPU prompt-prefill micro-batch width for `k_quants::matvec_batch_q8_0`.
const CPU_PREFILL_BATCH_SIZE: usize = 16;

/// Metal prompt-prefill micro-batch width for `encode_matvec_multi_token`
/// (matches `matmul_mt_ptq1_0`'s 16-token cooperative SRAM tile).
const METAL_PREFILL_BATCH_SIZE: usize = 16;

#[derive(Debug, Clone)]
struct MatrixRef {
    range: Range<usize>,
    qtype: GgmlType,
    in_cols: usize,
    out_rows: usize,
    row_bytes: usize,
    hadamard: bool,
    gpu_eligible: bool,
}

impl MatrixRef {
    fn resolve(
        gguf: &GgufModelFile,
        name: &str,
        expected_in_cols: usize,
        expected_out_rows: usize,
        hadamard: bool,
        prism: &PrismHadamardRuntime,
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
            .with_context(|| format!("validating quantization row geometry for `{name}`"))?;
        let expected_total = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` total byte length overflow"))?;
        ensure!(
            range.len() == expected_total,
            "tensor `{name}` slice length {} != expected {expected_total}",
            range.len()
        );
        if hadamard {
            prism.validate_width(expected_in_cols, name)?;
        }
        Ok(Self {
            range,
            qtype: info.qtype,
            in_cols: expected_in_cols,
            out_rows: expected_out_rows,
            row_bytes,
            hadamard,
            gpu_eligible: false,
        })
    }
}

/// Zero-copy descriptor for a dense 1D/2D tensor (`F32`, `F16`, or `BF16`) read
/// directly from a registered [`MetalWeightRegion`] without duplicating weights.
#[derive(Debug, Clone, Copy)]
struct DenseTensorRef {
    byte_offset: usize,
    byte_len: usize,
    qtype: GgmlType,
}

impl DenseTensorRef {
    #[inline]
    fn is_metal_dense_eligible(&self) -> bool {
        matches!(self.qtype, GgmlType::F32 | GgmlType::F16 | GgmlType::Bf16)
    }
}

fn load_f32_vector_with_ref(
    gguf: &GgufModelFile,
    name: &str,
    expected_len: usize,
) -> Result<(Vec<f32>, DenseTensorRef)> {
    let (info, range) = gguf.tensor_range(name)?;
    ensure!(
        info.dims.len() == 1 && info.dims[0] == expected_len as u64,
        "1D tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let raw = &gguf.raw_bytes()[range.clone()];
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing 1D tensor `{name}`"))?;
    let tensor_ref = DenseTensorRef {
        byte_offset: range.start,
        byte_len: range.len(),
        qtype: info.qtype,
    };
    Ok((out, tensor_ref))
}

fn load_conv1d_weights_with_ref(
    gguf: &GgufModelFile,
    name: &str,
    conv_kernel: usize,
    conv_channels: usize,
) -> Result<(Vec<f32>, DenseTensorRef)> {
    let (info, range) = gguf.tensor_range(name)?;
    ensure!(
        info.dims.len() == 2
            && info.dims[0] == conv_kernel as u64
            && info.dims[1] == conv_channels as u64,
        "conv1d tensor `{name}` has dims {:?}, expected [{conv_kernel}, {conv_channels}]",
        info.dims
    );
    let raw = &gguf.raw_bytes()[range.clone()];
    let total = conv_kernel
        .checked_mul(conv_channels)
        .ok_or_else(|| anyhow::anyhow!("conv1d tensor `{name}` size overflow"))?;
    let mut out = vec![0.0f32; total];
    let row_bytes = row_byte_size(info.qtype, conv_kernel)?;
    ensure!(
        raw.len() == row_bytes * conv_channels,
        "conv1d tensor `{name}` byte length {} != {}",
        raw.len(),
        row_bytes * conv_channels
    );
    for c in 0..conv_channels {
        let row_raw = &raw[c * row_bytes..(c + 1) * row_bytes];
        let row_dst = &mut out[c * conv_kernel..(c + 1) * conv_kernel];
        dequantize_row(info.qtype, row_raw, row_dst)
            .with_context(|| format!("dequantizing conv1d row {c} of `{name}`"))?;
    }
    let tensor_ref = DenseTensorRef {
        byte_offset: range.start,
        byte_len: range.len(),
        qtype: info.qtype,
    };
    Ok((out, tensor_ref))
}

struct GdnLayerWeights {
    attn_norm: Vec<f32>,
    attn_norm_ref: DenseTensorRef,
    attn_qkv: MatrixRef,
    attn_gate: MatrixRef,
    ssm_conv1d: Vec<f32>,
    ssm_conv1d_ref: DenseTensorRef,
    ssm_dt_bias: Vec<f32>,
    ssm_dt_bias_ref: DenseTensorRef,
    ssm_a: Vec<f32>,
    ssm_a_ref: DenseTensorRef,
    ssm_beta: MatrixRef,
    ssm_alpha: MatrixRef,
    ssm_norm: Vec<f32>,
    ssm_norm_ref: DenseTensorRef,
    ssm_out: MatrixRef,
    ssm_out_gdn_v_grouped: bool,
    post_attention_norm: Vec<f32>,
    post_attention_norm_ref: DenseTensorRef,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
}

struct FullAttnLayerWeights {
    attn_norm: Vec<f32>,
    attn_norm_ref: DenseTensorRef,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_q_norm_ref: DenseTensorRef,
    attn_k_norm: Vec<f32>,
    attn_k_norm_ref: DenseTensorRef,
    attn_output: MatrixRef,
    post_attention_norm: Vec<f32>,
    post_attention_norm_ref: DenseTensorRef,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
}

enum BonsaiLayerWeights {
    GatedDeltaNet(GdnLayerWeights),
    FullAttention(FullAttnLayerWeights),
}

// ============================================================================
// Reusable forward-pass scratch buffers (zero per-token heap allocations)
// ============================================================================

struct ScratchBuffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    normed_rot: Vec<f32>,
    // GDN scratch
    qkv_mixed: Vec<f32>,
    conv_out: Vec<f32>,
    z_gate: Vec<f32>,
    beta_raw: Vec<f32>,
    alpha_raw: Vec<f32>,
    gdn_out: Vec<f32>,
    gdn_out_rot: Vec<f32>,
    // Full Attention scratch
    q_full: Vec<f32>,
    q: Vec<f32>,
    q_gate: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    attn_ctx_rot: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    // Shared projection & FFN scratch
    proj: Vec<f32>,
    ffn_gate: Vec<f32>,
    ffn_up: Vec<f32>,
    logits: Vec<f32>,
    sampling: SamplingScratch,
    new_cursors: Vec<(usize, u32)>,
}

impl ScratchBuffers {
    fn new(cfg: &BonsaiConfig, kv_scratch_len: usize) -> Self {
        let conv_channels = cfg.conv_channels();
        let half_rope = cfg.rope_dim / 2;
        let q_total = cfg.n_head * cfg.head_dim_k;
        let kv_total = cfg.n_head_kv * cfg.head_dim_k;
        let head_scratch = (kv_scratch_len.saturating_mul(2))
            .max(cfg.head_dim_k)
            .max(cfg.head_dim_v);

        Self {
            x: vec![0.0f32; cfg.n_embd],
            normed: vec![0.0f32; cfg.n_embd],
            normed_rot: vec![0.0f32; cfg.n_embd],
            qkv_mixed: vec![0.0f32; conv_channels],
            conv_out: vec![0.0f32; conv_channels],
            z_gate: vec![0.0f32; cfg.ssm_inner_size],
            beta_raw: vec![0.0f32; cfg.ssm_time_step_rank],
            alpha_raw: vec![0.0f32; cfg.ssm_time_step_rank],
            gdn_out: vec![0.0f32; cfg.ssm_inner_size],
            gdn_out_rot: vec![0.0f32; cfg.ssm_inner_size],
            q_full: vec![0.0f32; q_total * 2],
            q: vec![0.0f32; q_total],
            q_gate: vec![0.0f32; q_total],
            k: vec![0.0f32; kv_total],
            v: vec![0.0f32; kv_total],
            attn_ctx: vec![0.0f32; q_total],
            attn_ctx_rot: vec![0.0f32; q_total],
            kv_head_scratch: vec![0.0f32; head_scratch],
            rope_cos: vec![0.0f32; half_rope],
            rope_sin: vec![0.0f32; half_rope],
            proj: vec![0.0f32; cfg.n_embd],
            ffn_gate: vec![0.0f32; cfg.n_ff],
            ffn_up: vec![0.0f32; cfg.n_ff],
            logits: vec![0.0f32; cfg.vocab_size],
            sampling: SamplingScratch::new(),
            new_cursors: Vec::with_capacity(cfg.n_layers),
        }
    }
}

// ============================================================================
// Pure-Rust Multi-GPU Eligibility & Single-CB Metal Decode State
// ============================================================================

/// Returns `true` when `SELFWARE_BONSAI_METAL_SINGLE_CB` is not explicitly
/// disabled (`"0"`, `"false"`, `"off"`, `"no"`). Defaults to `true`.
fn bonsai_metal_single_cb_enabled() -> bool {
    match std::env::var("SELFWARE_BONSAI_METAL_SINGLE_CB") {
        Ok(raw) => !matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => true,
    }
}

/// Pure arithmetic check matching `MetalWeightRegion::resolve_slice` chunk
/// partitioning: returns `true` iff `[byte_offset .. byte_offset + byte_len)`
/// fits entirely inside a single `MTLBuffer` chunk without straddling a
/// `maxBufferLength` boundary.
fn range_within_single_chunk(
    byte_offset: usize,
    byte_len: usize,
    region_len: usize,
    chunk_count: usize,
    page_size: usize,
    max_buffer_length: u64,
) -> bool {
    let Some(end) = byte_offset.checked_add(byte_len) else {
        return false;
    };
    if end > region_len {
        return false;
    }
    if byte_len == 0 || chunk_count <= 1 {
        return true;
    }
    let page = page_size.max(1);
    let max_buf = (max_buffer_length as usize).max(page);
    let chunk_cap = ((max_buf / page) * page).max(page);
    let start_chunk = byte_offset / chunk_cap;
    let end_chunk = (end - 1) / chunk_cap;
    start_chunk == end_chunk
}

fn metal_range_within_single_chunk(
    metal: &MetalComputeBackend,
    region: &MetalWeightRegion,
    byte_offset: usize,
    byte_len: usize,
) -> bool {
    range_within_single_chunk(
        byte_offset,
        byte_len,
        region.byte_len(),
        region.chunk_count(),
        region.page_size(),
        metal.device_info().max_buffer_length,
    )
}

fn is_matrix_gpu_eligible(gpu: &GpuComputeExecutor, mat: &MatrixRef) -> bool {
    if !gpu.supports_qtype(mat.qtype) {
        return false;
    }
    if let Some((metal, region)) = gpu.as_metal() {
        return metal_range_within_single_chunk(metal, region, mat.range.start, mat.range.len());
    }
    gpu.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
}

/// Tag every loaded matrix with its exact GPU dispatch eligibility and return
/// `true` iff at least one projection is eligible for GPU execution.
fn mark_gpu_eligible_projections(
    gpu: Option<&GpuComputeExecutor>,
    output_weight: &mut MatrixRef,
    layers: &mut [BonsaiLayerWeights],
) -> bool {
    let Some(gpu) = gpu else {
        return false;
    };
    let mut any = false;
    let mut check = |mat: &mut MatrixRef| {
        mat.gpu_eligible = is_matrix_gpu_eligible(gpu, mat);
        any |= mat.gpu_eligible;
    };

    check(output_weight);
    for layer in layers.iter_mut() {
        match layer {
            BonsaiLayerWeights::GatedDeltaNet(gdn) => {
                check(&mut gdn.attn_qkv);
                check(&mut gdn.attn_gate);
                check(&mut gdn.ssm_beta);
                check(&mut gdn.ssm_alpha);
                check(&mut gdn.ssm_out);
                check(&mut gdn.ffn_gate);
                check(&mut gdn.ffn_up);
                check(&mut gdn.ffn_down);
            }
            BonsaiLayerWeights::FullAttention(fa) => {
                check(&mut fa.attn_q);
                check(&mut fa.attn_k);
                check(&mut fa.attn_v);
                check(&mut fa.attn_output);
                check(&mut fa.ffn_gate);
                check(&mut fa.ffn_up);
                check(&mut fa.ffn_down);
            }
        }
    }
    any
}

/// Returns `true` iff every rotated pair `i in 0..half_rope` under Qwen3.5
/// IMROPE selects the 1D text position `pos` (matching the GPU partial NeoX
/// RoPE kernel `bonsai_qkv_prep_kv_write_f32` exactly).
fn imrope_uses_uniform_text_pos(half_rope: usize, sections: [i32; 4]) -> bool {
    let sect_dims = sections[0] + sections[1] + sections[2] + sections[3];
    if sect_dims <= 0 {
        return true;
    }
    for i in 0..half_rope {
        let sector = (i as i32) % sect_dims;
        let uses_text_pos = (sector % 3 == 1 && sector < 3 * sections[1])
            || (sector % 3 == 2 && sector < 3 * sections[2])
            || (sector % 3 == 0 && sector < 3 * sections[0]);
        if !uses_text_pos {
            return false;
        }
    }
    true
}

struct BonsaiMetalGdnLayerState {
    conv_state: MetalBuffer,
    ssm_state: MetalBuffer,
    conv_cursor: u32,
}

struct BonsaiMetalFullAttnLayerState {
    k_cache: Option<MetalBuffer>,
    v_cache: Option<MetalBuffer>,
}

enum BonsaiMetalLayerState {
    GatedDeltaNet(BonsaiMetalGdnLayerState),
    FullAttention(BonsaiMetalFullAttnLayerState),
}

struct BonsaiMetalPrefillScratch {
    capacity_tokens: usize,
    x: MetalBuffer,
    norm: MetalBuffer,
    norm_rot: MetalBuffer,
    qkv: Option<MetalBuffer>,
    z: Option<MetalBuffer>,
    alpha: Option<MetalBuffer>,
    beta: Option<MetalBuffer>,
    gdn_out: Option<MetalBuffer>,
    q_full: Option<MetalBuffer>,
    k: Option<MetalBuffer>,
    v: Option<MetalBuffer>,
    attn_out: Option<MetalBuffer>,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
}

impl BonsaiMetalPrefillScratch {
    fn allocate(
        metal: &MetalComputeBackend,
        cfg: &BonsaiConfig,
        capacity_tokens: usize,
    ) -> Result<Self> {
        let has_gdn = cfg.num_recurrent_layers() > 0;
        let has_fa = cfg.num_full_attention_layers() > 0;
        let q_total = cfg.n_head * cfg.head_dim_k;
        let kv_total = cfg.n_head_kv * cfg.head_dim_k;
        let conv_channels = cfg.conv_channels();

        Ok(Self {
            capacity_tokens,
            x: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            norm: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            norm_rot: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            qkv: if has_gdn {
                Some(metal.alloc_shared_f32(capacity_tokens * conv_channels)?)
            } else {
                None
            },
            z: if has_gdn {
                Some(metal.alloc_shared_f32(capacity_tokens * cfg.ssm_inner_size)?)
            } else {
                None
            },
            alpha: if has_gdn {
                Some(metal.alloc_shared_f32(capacity_tokens * cfg.ssm_time_step_rank)?)
            } else {
                None
            },
            beta: if has_gdn {
                Some(metal.alloc_shared_f32(capacity_tokens * cfg.ssm_time_step_rank)?)
            } else {
                None
            },
            gdn_out: if has_gdn {
                Some(metal.alloc_shared_f32(capacity_tokens * cfg.ssm_inner_size)?)
            } else {
                None
            },
            q_full: if has_fa {
                Some(metal.alloc_shared_f32(capacity_tokens * q_total * 2)?)
            } else {
                None
            },
            k: if has_fa {
                Some(metal.alloc_shared_f32(capacity_tokens * kv_total)?)
            } else {
                None
            },
            v: if has_fa {
                Some(metal.alloc_shared_f32(capacity_tokens * kv_total)?)
            } else {
                None
            },
            attn_out: if has_fa {
                Some(metal.alloc_shared_f32(capacity_tokens * q_total)?)
            } else {
                None
            },
            proj: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_up: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
        })
    }
}

/// GPU KV-cache storage format for Bonsai single-command-buffer Apple Metal
/// full-attention layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BonsaiMetalKvPrecision {
    /// IEEE 754 `half` (`F16`, 2 bytes / element) with FlashAttention-2 decode.
    F16,
    /// Group-Salient Quantization (`GsqQ4_0`, `42 B / 64`, ~3.05x smaller than
    /// `F16`) preserving top-2 FP16 outlier channels per 64 dims + FWHT `Q4_0`.
    GsqQ4_0,
    /// True 4-bit Sylvester-FWHT `RotatedQ4_0` (`18 B / 32`, ~3.56x smaller
    /// than `F16`) with direct 4-bit GPU FlashAttention-2 decode.
    RotatedQ4_0,
    /// TurboQuant asymmetric 4-bit Key / 2-bit Lloyd-Max Value (`RotatedQ4K2V`,
    /// ~4.74x smaller than `F16`).
    RotatedQ4K2V,
    /// TurboQuant extreme 2-bit Sylvester-FWHT Lloyd-Max (`RotatedQ2_0`,
    /// ~7.11x smaller than `F16`).
    RotatedQ2_0,
}

impl BonsaiMetalKvPrecision {
    fn from_kv_precision(precision: KvPrecision) -> Self {
        match precision {
            KvPrecision::GsqQ4_0 => Self::GsqQ4_0,
            KvPrecision::RotatedQ4_0 => Self::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V | KvPrecision::TurboQuantK3V2 => Self::RotatedQ4K2V,
            KvPrecision::RotatedQ2_0 => Self::RotatedQ2_0,
            KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 => Self::F16,
        }
    }

    fn as_kv_precision(self) -> KvPrecision {
        match self {
            Self::F16 => KvPrecision::F16,
            Self::GsqQ4_0 => KvPrecision::GsqQ4_0,
            Self::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
            Self::RotatedQ4K2V => KvPrecision::RotatedQ4K2V,
            Self::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
        }
    }
}

/// Persistent single-command-buffer Apple Metal GPU decode & batched prefill
/// state (48-layer GDN conv/SSM states, lazy 16-layer GPU `F16` or 4-bit
/// `RotatedQ4_0` KV buffers with FlashAttention-2, and reusable UMA scratch
/// buffers).
///
/// **CRITICAL DROP ORDER**: `metal_decode: Option<BonsaiMetalDecodeState>`
/// MUST be declared BEFORE `gpu: Option<GpuComputeExecutor>` AND BEFORE
/// `gguf: GgufModelFile` on [`NativeBonsaiEngine`] so all owned `MTLBuffer`s
/// release before the Metal device/command queue and before `mmap` unmaps.
struct BonsaiMetalDecodeState {
    layers: Vec<BonsaiMetalLayerState>,
    hadamard_signs: HashMap<usize, MetalBuffer>,
    x: MetalBuffer,
    norm: MetalBuffer,
    norm_rot: MetalBuffer,
    qkv: Option<MetalBuffer>,
    conv_out: Option<MetalBuffer>,
    z: Option<MetalBuffer>,
    alpha: Option<MetalBuffer>,
    beta: Option<MetalBuffer>,
    gdn_out: Option<MetalBuffer>,
    q_full: Option<MetalBuffer>,
    k_cur: Option<MetalBuffer>,
    v_cur: Option<MetalBuffer>,
    attn_out: Option<MetalBuffer>,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
    logits: MetalBuffer,
    prefill: Option<BonsaiMetalPrefillScratch>,
    gpu_seq_len: usize,
    gdn_state_bytes: usize,
    kv_precision: BonsaiMetalKvPrecision,
    kv_buf_elems_per_layer: usize,
    k_buf_bytes_per_layer: usize,
    v_buf_bytes_per_layer: usize,
    k_bytes_per_token_per_layer: usize,
    v_bytes_per_token_per_layer: usize,
    num_full_attn_layers: usize,
}

impl BonsaiMetalDecodeState {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        metal: &MetalComputeBackend,
        weight_region: &MetalWeightRegion,
        config: &BonsaiConfig,
        prism: &PrismHadamardRuntime,
        output_weight: &MatrixRef,
        output_norm_ref: DenseTensorRef,
        layers: &[BonsaiLayerWeights],
        chosen_precision: KvPrecision,
    ) -> Result<Option<Self>> {
        // 1. Validate architectural kernel constraints.
        if config.head_dim_k == 0 || config.head_dim_k > 512 || !config.head_dim_k.is_multiple_of(2)
        {
            tracing::debug!(
                head_dim = config.head_dim_k,
                "Bonsai Metal single-CB disabled: head_dim outside GPU kernel bounds"
            );
            return Ok(None);
        }
        if config.rope_dim > config.head_dim_k || !config.rope_dim.is_multiple_of(2) {
            tracing::debug!(
                rope_dim = config.rope_dim,
                head_dim = config.head_dim_k,
                "Bonsai Metal single-CB disabled: invalid rope_dim"
            );
            return Ok(None);
        }
        if !imrope_uses_uniform_text_pos(config.rope_dim / 2, config.rope_sections) {
            tracing::debug!(
                rope_sections = ?config.rope_sections,
                "Bonsai Metal single-CB disabled: non-uniform IMROPE text sections"
            );
            return Ok(None);
        }

        let has_gdn = config.num_recurrent_layers() > 0;
        let has_fa = config.num_full_attention_layers() > 0;
        if has_gdn {
            let tg_bytes = config
                .ssm_state_size
                .saturating_mul(3)
                .saturating_add(16)
                .saturating_mul(std::mem::size_of::<f32>());
            if tg_bytes > 32_768 {
                tracing::debug!(
                    tg_bytes,
                    "Bonsai Metal single-CB disabled: GDN threadgroup memory exceeds 32 KiB"
                );
                return Ok(None);
            }
        }
        if prism.enabled
            && (prism.block_size < 2
                || !prism.block_size.is_power_of_two()
                || prism.block_size > 8192)
        {
            tracing::debug!(
                block_size = prism.block_size,
                "Bonsai Metal single-CB disabled: Prism Hadamard block_size exceeds GPU limit"
            );
            return Ok(None);
        }

        // 2. Verify EVERY matrix & dense weight resolves cleanly within a single
        //    MetalWeightRegion chunk and uses a supported GPU format.
        let check_mat = |mat: &MatrixRef| -> bool {
            mat.gpu_eligible
                && MetalComputeBackend::supports_qtype(mat.qtype)
                && metal_range_within_single_chunk(
                    metal,
                    weight_region,
                    mat.range.start,
                    mat.range.len(),
                )
                && (!mat.hadamard
                    || !prism.enabled
                    || !prism.explicit_signs
                    || prism.signs_by_width.contains_key(&mat.in_cols))
        };
        let check_dense = |dref: DenseTensorRef| -> bool {
            dref.is_metal_dense_eligible()
                && metal_range_within_single_chunk(
                    metal,
                    weight_region,
                    dref.byte_offset,
                    dref.byte_len,
                )
        };

        if !check_mat(output_weight) || !check_dense(output_norm_ref) {
            tracing::debug!(
                "Bonsai Metal single-CB disabled: output_weight or output_norm not single-chunk GPU eligible"
            );
            return Ok(None);
        }
        for (l, layer) in layers.iter().enumerate() {
            let ok = match layer {
                BonsaiLayerWeights::GatedDeltaNet(gdn) => {
                    check_dense(gdn.attn_norm_ref)
                        && check_dense(gdn.ssm_conv1d_ref)
                        && check_dense(gdn.ssm_dt_bias_ref)
                        && check_dense(gdn.ssm_a_ref)
                        && check_dense(gdn.ssm_norm_ref)
                        && check_dense(gdn.post_attention_norm_ref)
                        && check_mat(&gdn.attn_qkv)
                        && check_mat(&gdn.attn_gate)
                        && check_mat(&gdn.ssm_beta)
                        && check_mat(&gdn.ssm_alpha)
                        && check_mat(&gdn.ssm_out)
                        && check_mat(&gdn.ffn_gate)
                        && check_mat(&gdn.ffn_up)
                        && check_mat(&gdn.ffn_down)
                }
                BonsaiLayerWeights::FullAttention(fa) => {
                    check_dense(fa.attn_norm_ref)
                        && check_dense(fa.attn_q_norm_ref)
                        && check_dense(fa.attn_k_norm_ref)
                        && check_dense(fa.post_attention_norm_ref)
                        && check_mat(&fa.attn_q)
                        && check_mat(&fa.attn_k)
                        && check_mat(&fa.attn_v)
                        && check_mat(&fa.attn_output)
                        && check_mat(&fa.ffn_gate)
                        && check_mat(&fa.ffn_up)
                        && check_mat(&fa.ffn_down)
                }
            };
            if !ok {
                tracing::debug!(
                    layer = l,
                    "Bonsai Metal single-CB disabled: layer tensor not single-chunk GPU eligible"
                );
                return Ok(None);
            }
        }

        // 3. Measured GPU working-set budget check (AGENTS.md Rule 4).
        let kv_precision = BonsaiMetalKvPrecision::from_kv_precision(chosen_precision);
        let num_full_attn_layers = config.num_full_attention_layers();
        let kv_buf_elems_per_layer = config
            .max_context
            .checked_mul(config.n_head_kv)
            .and_then(|n| n.checked_mul(config.head_dim_k))
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU KV buffer element count overflow"))?;
        let (k_head_bytes, v_head_bytes) = kv_precision
            .as_kv_precision()
            .kv_head_byte_sizes(config.head_dim_k);
        let k_bytes_per_token_per_layer = config
            .n_head_kv
            .checked_mul(k_head_bytes)
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU K per-token byte size overflow"))?;
        let v_bytes_per_token_per_layer = config
            .n_head_kv
            .checked_mul(v_head_bytes)
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU V per-token byte size overflow"))?;
        let k_buf_bytes_per_layer = config
            .max_context
            .checked_mul(k_bytes_per_token_per_layer)
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU K buffer byte size overflow"))?;
        let v_buf_bytes_per_layer = config
            .max_context
            .checked_mul(v_bytes_per_token_per_layer)
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU V buffer byte size overflow"))?;
        let max_kv_buf_bytes = k_buf_bytes_per_layer.max(v_buf_bytes_per_layer);

        let info = metal.device_info();
        if num_full_attn_layers > 0
            && info.max_buffer_length > 0
            && (max_kv_buf_bytes as u64) > info.max_buffer_length
        {
            tracing::debug!(
                kv_precision = %kv_precision.as_kv_precision(),
                k_buf_bytes_per_layer,
                v_buf_bytes_per_layer,
                max_buffer_length = info.max_buffer_length,
                "Bonsai Metal single-CB disabled: per-layer GPU KV cache exceeds maxBufferLength"
            );
            return Ok(None);
        }

        let history_len = config.ssm_conv_kernel.saturating_sub(1);
        let conv_channels = config.conv_channels();
        let conv_state_elems = history_len
            .checked_mul(conv_channels)
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU conv_state length overflow"))?;
        let ssm_state_elems = config
            .ssm_time_step_rank
            .checked_mul(config.ssm_state_size)
            .and_then(|n| n.checked_mul(config.ssm_state_size))
            .ok_or_else(|| anyhow::anyhow!("Bonsai GPU ssm_state length overflow"))?;

        let gdn_bytes_per_layer = (conv_state_elems as u64 + ssm_state_elems as u64)
            .saturating_mul(std::mem::size_of::<f32>() as u64);
        let total_gdn_bytes =
            (config.num_recurrent_layers() as u64).saturating_mul(gdn_bytes_per_layer);
        let total_kv_bytes = (num_full_attn_layers as u64).saturating_mul(
            (k_buf_bytes_per_layer as u64).saturating_add(v_buf_bytes_per_layer as u64),
        );
        let total_decode_state_bytes = total_gdn_bytes.saturating_add(total_kv_bytes);

        let Some(max_state_budget) = metal_single_cb_state_budget_bytes(
            info.recommended_max_working_set_bytes,
            weight_region.byte_len() as u64,
        ) else {
            tracing::debug!(
                recommended_max_working_set_bytes = info.recommended_max_working_set_bytes,
                weight_bytes = weight_region.byte_len(),
                max_context = config.max_context,
                kv_precision = %kv_precision.as_kv_precision(),
                "Bonsai Metal single-CB disabled: working-set size unmeasured or exhausted by weights"
            );
            return Ok(None);
        };
        if total_decode_state_bytes > max_state_budget {
            tracing::debug!(
                kv_precision = %kv_precision.as_kv_precision(),
                total_decode_state_bytes,
                max_state_budget,
                max_context = config.max_context,
                "Bonsai Metal single-CB disabled: GPU KV + GDN state exceeds working-set budget"
            );
            return Ok(None);
        }

        // 4. Allocate persistent GDN buffers (explicitly zeroed) and lazy FullAttn slots.
        let mut gpu_layers = Vec::with_capacity(config.n_layers);
        let mut gdn_state_bytes = 0usize;
        for layer in layers {
            match layer {
                BonsaiLayerWeights::GatedDeltaNet(_) => {
                    let mut conv_state = metal.alloc_shared_f32(conv_state_elems)?;
                    conv_state.as_mut_slice::<f32>()?.fill(0.0);
                    let mut ssm_state = metal.alloc_shared_f32(ssm_state_elems)?;
                    ssm_state.as_mut_slice::<f32>()?.fill(0.0);
                    gdn_state_bytes = gdn_state_bytes
                        .saturating_add(conv_state.byte_len())
                        .saturating_add(ssm_state.byte_len());
                    gpu_layers.push(BonsaiMetalLayerState::GatedDeltaNet(
                        BonsaiMetalGdnLayerState {
                            conv_state,
                            ssm_state,
                            conv_cursor: 0,
                        },
                    ));
                }
                BonsaiLayerWeights::FullAttention(_) => {
                    gpu_layers.push(BonsaiMetalLayerState::FullAttention(
                        BonsaiMetalFullAttnLayerState {
                            k_cache: None,
                            v_cache: None,
                        },
                    ));
                }
            }
        }

        let mut hadamard_signs = HashMap::with_capacity(prism.signs_by_width.len());
        for (&width, signs) in &prism.signs_by_width {
            hadamard_signs.insert(width, metal.upload_i32(signs)?);
        }

        let q_total = config.n_head * config.head_dim_k;
        let kv_total = config.n_head_kv * config.head_dim_k;

        tracing::info!(
            gpu = %info.name,
            zero_copy = weight_region.is_zero_copy(),
            n_layers = config.n_layers,
            kv_precision = %kv_precision.as_kv_precision(),
            gdn_state_mib = gdn_state_bytes as f64 / (1024.0 * 1024.0),
            max_kv_mib = total_kv_bytes as f64 / (1024.0 * 1024.0),
            "NativeBonsaiEngine activated single-command-buffer Metal GPU decode"
        );

        Ok(Some(Self {
            layers: gpu_layers,
            hadamard_signs,
            x: metal.alloc_shared_f32(config.n_embd)?,
            norm: metal.alloc_shared_f32(config.n_embd)?,
            norm_rot: metal.alloc_shared_f32(config.n_embd)?,
            qkv: if has_gdn {
                Some(metal.alloc_shared_f32(conv_channels)?)
            } else {
                None
            },
            conv_out: if has_gdn {
                Some(metal.alloc_shared_f32(conv_channels)?)
            } else {
                None
            },
            z: if has_gdn {
                Some(metal.alloc_shared_f32(config.ssm_inner_size)?)
            } else {
                None
            },
            alpha: if has_gdn {
                Some(metal.alloc_shared_f32(config.ssm_time_step_rank)?)
            } else {
                None
            },
            beta: if has_gdn {
                Some(metal.alloc_shared_f32(config.ssm_time_step_rank)?)
            } else {
                None
            },
            gdn_out: if has_gdn {
                Some(metal.alloc_shared_f32(config.ssm_inner_size)?)
            } else {
                None
            },
            q_full: if has_fa {
                Some(metal.alloc_shared_f32(q_total * 2)?)
            } else {
                None
            },
            k_cur: if has_fa {
                Some(metal.alloc_shared_f32(kv_total)?)
            } else {
                None
            },
            v_cur: if has_fa {
                Some(metal.alloc_shared_f32(kv_total)?)
            } else {
                None
            },
            attn_out: if has_fa {
                Some(metal.alloc_shared_f32(q_total)?)
            } else {
                None
            },
            proj: metal.alloc_shared_f32(config.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(config.n_ff)?,
            ffn_up: metal.alloc_shared_f32(config.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(config.n_ff)?,
            logits: metal.alloc_shared_f32(config.vocab_size)?,
            prefill: None,
            gpu_seq_len: 0,
            gdn_state_bytes,
            kv_precision,
            kv_buf_elems_per_layer,
            k_buf_bytes_per_layer,
            v_buf_bytes_per_layer,
            k_bytes_per_token_per_layer,
            v_bytes_per_token_per_layer,
            num_full_attn_layers,
        }))
    }

    fn ensure_kv_allocated(&mut self, metal: &MetalComputeBackend) -> Result<()> {
        for layer in &mut self.layers {
            if let BonsaiMetalLayerState::FullAttention(fa) = layer {
                if fa.k_cache.is_none() {
                    fa.k_cache = Some(match self.kv_precision {
                        BonsaiMetalKvPrecision::F16 => {
                            metal.alloc_shared_f16(self.kv_buf_elems_per_layer)?
                        }
                        BonsaiMetalKvPrecision::GsqQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4K2V
                        | BonsaiMetalKvPrecision::RotatedQ2_0 => {
                            metal.alloc_shared_bytes(self.k_buf_bytes_per_layer)?
                        }
                    });
                }
                if fa.v_cache.is_none() {
                    fa.v_cache = Some(match self.kv_precision {
                        BonsaiMetalKvPrecision::F16 => {
                            metal.alloc_shared_f16(self.kv_buf_elems_per_layer)?
                        }
                        BonsaiMetalKvPrecision::GsqQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4K2V
                        | BonsaiMetalKvPrecision::RotatedQ2_0 => {
                            metal.alloc_shared_bytes(self.v_buf_bytes_per_layer)?
                        }
                    });
                }
            }
        }
        Ok(())
    }

    fn ensure_prefill_scratch(
        &mut self,
        metal: &MetalComputeBackend,
        cfg: &BonsaiConfig,
        min_tokens: usize,
    ) -> Result<()> {
        let need_alloc = match &self.prefill {
            Some(pf) => pf.capacity_tokens < min_tokens,
            None => true,
        };
        if need_alloc {
            let cap = min_tokens.max(METAL_PREFILL_BATCH_SIZE);
            self.prefill = Some(BonsaiMetalPrefillScratch::allocate(metal, cfg, cap)?);
        }
        Ok(())
    }

    fn reset_state(&mut self) {
        for layer in &mut self.layers {
            match layer {
                BonsaiMetalLayerState::GatedDeltaNet(gdn) => {
                    if let Ok(s) = gdn.conv_state.as_mut_slice::<f32>() {
                        s.fill(0.0);
                    }
                    if let Ok(s) = gdn.ssm_state.as_mut_slice::<f32>() {
                        s.fill(0.0);
                    }
                    gdn.conv_cursor = 0;
                }
                BonsaiMetalLayerState::FullAttention(fa) => {
                    fa.k_cache = None;
                    fa.v_cache = None;
                }
            }
        }
        self.gpu_seq_len = 0;
    }

    fn capture_gdn_checkpoint(&self, token_hash: u64) -> Result<BonsaiMetalGdnCheckpoint> {
        let mut gdn_layers = Vec::new();
        for layer in &self.layers {
            if let BonsaiMetalLayerState::GatedDeltaNet(gdn) = layer {
                gdn_layers.push((
                    gdn.conv_cursor,
                    gdn.conv_state.as_slice::<f32>()?.to_vec(),
                    gdn.ssm_state.as_slice::<f32>()?.to_vec(),
                ));
            }
        }
        Ok(BonsaiMetalGdnCheckpoint {
            seq_len: self.gpu_seq_len,
            token_hash,
            kv_precision: self.kv_precision,
            gdn_layers,
        })
    }

    fn restore_gdn_checkpoint(&mut self, ckpt: &BonsaiMetalGdnCheckpoint) -> Result<()> {
        ensure!(
            ckpt.kv_precision == self.kv_precision,
            "cannot restore Metal prefix checkpoint: precision mismatch ({} != {})",
            ckpt.kv_precision.as_kv_precision(),
            self.kv_precision.as_kv_precision()
        );
        ensure!(
            ckpt.seq_len <= self.gpu_seq_len,
            "cannot restore Metal GDN checkpoint at seq_len={} past current gpu_seq_len={}",
            ckpt.seq_len,
            self.gpu_seq_len
        );
        let min_k_bytes = ckpt
            .seq_len
            .checked_mul(self.k_bytes_per_token_per_layer)
            .ok_or_else(|| anyhow::anyhow!("Metal checkpoint K byte length overflow"))?;
        let min_v_bytes = ckpt
            .seq_len
            .checked_mul(self.v_bytes_per_token_per_layer)
            .ok_or_else(|| anyhow::anyhow!("Metal checkpoint V byte length overflow"))?;
        let mut gdn_idx = 0usize;
        for layer in &self.layers {
            match layer {
                BonsaiMetalLayerState::GatedDeltaNet(gdn) => {
                    let (_, conv_snap, ssm_snap) =
                        ckpt.gdn_layers.get(gdn_idx).ok_or_else(|| {
                            anyhow::anyhow!("Metal GDN checkpoint missing layer {gdn_idx}")
                        })?;
                    ensure!(
                        gdn.conv_state.as_slice::<f32>()?.len() == conv_snap.len()
                            && gdn.ssm_state.as_slice::<f32>()?.len() == ssm_snap.len(),
                        "Metal GDN checkpoint buffer length mismatch at GDN layer {gdn_idx}"
                    );
                    gdn_idx += 1;
                }
                BonsaiMetalLayerState::FullAttention(fa) => {
                    if ckpt.seq_len > 0 {
                        let k_buf = fa.k_cache.as_ref().ok_or_else(|| {
                            anyhow::anyhow!(
                                "cannot restore Metal prefix checkpoint: GPU {} KV K buffer was cleared",
                                self.kv_precision.as_kv_precision()
                            )
                        })?;
                        let v_buf = fa.v_cache.as_ref().ok_or_else(|| {
                            anyhow::anyhow!(
                                "cannot restore Metal prefix checkpoint: GPU {} KV V buffer was cleared",
                                self.kv_precision.as_kv_precision()
                            )
                        })?;
                        ensure!(
                            k_buf.byte_len() >= min_k_bytes && v_buf.byte_len() >= min_v_bytes,
                            "cannot restore Metal prefix checkpoint: GPU {} KV buffers ({} / {} B) smaller than required ({} / {} B)",
                            self.kv_precision.as_kv_precision(),
                            k_buf.byte_len(),
                            v_buf.byte_len(),
                            min_k_bytes,
                            min_v_bytes
                        );
                    }
                }
            }
        }
        ensure!(
            gdn_idx == ckpt.gdn_layers.len(),
            "Metal GDN checkpoint layer count mismatch: {} != {}",
            gdn_idx,
            ckpt.gdn_layers.len()
        );

        let mut gdn_idx = 0usize;
        for layer in &mut self.layers {
            if let BonsaiMetalLayerState::GatedDeltaNet(gdn) = layer {
                let (cursor, conv_snap, ssm_snap) = &ckpt.gdn_layers[gdn_idx];
                gdn.conv_cursor = *cursor;
                gdn.conv_state
                    .as_mut_slice::<f32>()?
                    .copy_from_slice(conv_snap);
                gdn.ssm_state
                    .as_mut_slice::<f32>()?
                    .copy_from_slice(ssm_snap);
                gdn_idx += 1;
            }
        }
        self.gpu_seq_len = ckpt.seq_len;
        Ok(())
    }

    fn kv_stats(&self, config: &BonsaiConfig) -> KvCacheStats {
        let mut kv_allocated_bytes = 0usize;
        for layer in &self.layers {
            if let BonsaiMetalLayerState::FullAttention(fa) = layer {
                if let Some(k) = &fa.k_cache {
                    kv_allocated_bytes = kv_allocated_bytes.saturating_add(k.byte_len());
                }
                if let Some(v) = &fa.v_cache {
                    kv_allocated_bytes = kv_allocated_bytes.saturating_add(v.byte_len());
                }
            }
        }
        let pages_allocated = if self.gpu_seq_len == 0 || kv_allocated_bytes == 0 {
            0
        } else {
            self.num_full_attn_layers
                .saturating_mul(self.gpu_seq_len.div_ceil(DEFAULT_KV_PAGE_TOKENS))
        };
        let allocated_bytes = kv_allocated_bytes.saturating_add(self.gdn_state_bytes);
        let logical_kv_f32_bytes = self
            .num_full_attn_layers
            .saturating_mul(self.gpu_seq_len)
            .saturating_mul(2)
            .saturating_mul(config.n_head_kv)
            .saturating_mul(config.head_dim_k)
            .saturating_mul(std::mem::size_of::<f32>());
        let logical_f32_bytes = logical_kv_f32_bytes.saturating_add(self.gdn_state_bytes);
        let compression_ratio = if allocated_bytes == 0 {
            1.0
        } else {
            (logical_f32_bytes as f64) / (allocated_bytes as f64)
        };
        KvCacheStats {
            precision: self.kv_precision.as_kv_precision(),
            seq_len: self.gpu_seq_len,
            max_context: config.max_context,
            allocated_bytes,
            logical_f32_bytes,
            swa_saved_bytes: 0,
            compression_ratio,
            pages_allocated,
            recurrent_state_bytes: self.gdn_state_bytes,
        }
    }
}

// ============================================================================
// Bounded Multi-Turn KV / GDN Prefix Cache State
// ============================================================================

struct BonsaiMetalGdnCheckpoint {
    seq_len: usize,
    token_hash: u64,
    kv_precision: BonsaiMetalKvPrecision,
    /// Per-GDN-layer `(conv_cursor, conv_state_f32, ssm_state_f32)` snapshot.
    /// FullAttention GPU KV slabs (`F16` or 4-bit `RotatedQ4_0`) are strictly
    /// linearly indexed (`0..max_context`) and append-only (0 bytes copied).
    gdn_layers: Vec<(u32, Vec<f32>, Vec<f32>)>,
}

enum BonsaiPrefixCheckpoint {
    Cpu(KvPrefixCheckpoint),
    Metal(BonsaiMetalGdnCheckpoint),
}

struct SavedPrefixCheckpoint {
    tokens: Vec<u32>,
    logits: Vec<f32>,
    state: BonsaiPrefixCheckpoint,
}

#[derive(Default)]
struct PrefixCacheState {
    /// Exact token IDs materialized in the live KV/GDN state (`0..seq_len`).
    cached_tokens: Vec<u32>,
    /// True when `scratch.logits` holds the exact logits for `cached_tokens.last()`.
    last_logits_valid: bool,
    /// Bounded at **1** prompt-end checkpoint (~151 MiB on 27B, freed on `reset_kv()`).
    checkpoint: Option<SavedPrefixCheckpoint>,
    /// Verified special-token boundaries for incremental multi-turn tokenization.
    token_cache: IncrementalTokenState,
}

impl PrefixCacheState {
    fn clear(&mut self) {
        self.cached_tokens.clear();
        self.last_logits_valid = false;
        self.checkpoint = None;
        self.token_cache.clear();
    }
}

// ============================================================================
// Pure-Rust Tier 3 Ternary-Bonsai-2.5-27B (`qwen35`) Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process `qwen35` / **Ternary-Bonsai-2.5-27B** neural inference
/// engine (`EngineKind::InProcessRust`).
///
/// Runs 48 fixed-memory Gated DeltaNet recurrent layers interleaved with 16
/// lazy paged quantized Full Attention layers (or a single-command-buffer
/// Apple Metal GPU pipeline with `F16` or true 4-bit `RotatedQ4_0` GPU KV
/// cache and FlashAttention-2 decode) directly over memory-mapped `PTQ1_0` /
/// GGUF weights with zero external processes.
pub struct NativeBonsaiEngine {
    /// Optional persistent single-command-buffer Apple Metal decode/prefill GPU
    /// state. MUST be declared BEFORE `gpu` and `gguf` so all owned `MTLBuffer`s
    /// release before the Metal device/queue and before `mmap` unmaps.
    metal_decode: Option<BonsaiMetalDecodeState>,
    /// Optional unified multi-GPU compute executor (Apple Metal zero-copy UMA,
    /// NVIDIA CUDA, or AMD MLIR/HIP). MUST be declared BEFORE `gguf` so all
    /// zero-copy weight mappings drop before `GgufModelFile` unmaps `mmap`.
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    has_gpu_eligible_projection: bool,
    gpu_runtime_fallback: AtomicBool,
    model_id: String,
    config: BonsaiConfig,
    prism: PrismHadamardRuntime,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    num_threads: usize,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    output_norm_ref: DenseTensorRef,
    layers: Vec<BonsaiLayerWeights>,
    kv_cache: KvCache,
    inv_freq: Vec<f64>,
    rope_cache: RopeTableCache,
    scratch: ScratchBuffers,
    prefix_cache: PrefixCacheState,
    max_reasoning_tokens_override: Option<usize>,
    last_reasoning_telemetry: Option<super::native_server::NativeReasoningTelemetry>,
    last_prefill_batches_executed: usize,
    #[cfg(test)]
    on_prefill_batch_complete: Option<Box<dyn FnMut(usize) + Send>>,
}

impl NativeBonsaiEngine {
    /// Load and memory-map a `qwen35` / Ternary-Bonsai GGUF model from `path`
    /// with a lazily paged `Q8_0` quantized KV cache (plus fixed Gated DeltaNet
    /// recurrent state) sized up to `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(KvPrecision::Q8_0))
    }

    /// Load and memory-map a `qwen35` / Ternary-Bonsai GGUF model from `path`
    /// with an explicit or hardware-adaptive (`None`) KV-cache precision and
    /// safe context budget.
    pub fn load_with_kv(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::load_with_kv_opts(path, max_context, kv_precision, true)
    }

    pub fn load_with_kv_opts(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        context_explicit: bool,
    ) -> Result<Self> {
        let gguf = GgufModelFile::open(path)?;
        let mut engine =
            Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, context_explicit)?;
        if engine.model_id == "qwen35" {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    engine.model_id = stem.to_string();
                }
            }
        }
        Ok(engine)
    }

    /// Build a [`NativeBonsaiEngine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `Q8_0` quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        Self::from_gguf_with_kv(gguf, max_context, Some(KvPrecision::Q8_0))
    }

    /// Build a [`NativeBonsaiEngine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`].
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`resolve_auto_kv_plan_with_provenance`] to pick [`KvPrecision::Q8_0`]
    /// when host RAM permits, step down to [`KvPrecision::RotatedQ4_0`] on
    /// tight low-end RAM, and cap `max_context` rather than allowing an OOM
    /// (unless `context_explicit` is `true`).
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, true)
    }

    pub fn from_gguf_with_kv_opts(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        context_explicit: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            None,
            bonsai_metal_single_cb_enabled(),
            context_explicit,
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_override: Option<ComputeDevicePreference>,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_inner(
            gguf,
            max_context,
            kv_precision,
            device_override,
            bonsai_metal_single_cb_enabled(),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device_inner(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_override: Option<ComputeDevicePreference>,
        enable_metal_single_cb: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            device_override,
            enable_metal_single_cb,
            false,
        )
    }

    fn from_gguf_with_kv_and_device_with_provenance(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_override: Option<ComputeDevicePreference>,
        enable_metal_single_cb: bool,
        context_explicit: bool,
    ) -> Result<Self> {
        if max_context == 0 {
            bail!("qwen35 requested max_context must be > 0 (got 0)");
        }
        let mut config = BonsaiConfig::from_gguf(&gguf, max_context)?;
        if let Some(train) = config.context_length_train {
            if max_context > train {
                if context_explicit {
                    bail!(
                        "Explicitly configured context_length ({max_context}) exceeds model GGUF training context ({train}) — pass `--ctx-size <= {train}` or remove the explicit override",
                    );
                }
                tracing::warn!(
                    requested_context = max_context,
                    effective_context = train,
                    "Clamping unpinned context window to model GGUF training context"
                );
            }
        }
        let prism = PrismHadamardRuntime::from_gguf(&gguf)?;
        let tokenizer = gguf.load_tokenizer()?;
        let cpu_isa = detect_cpu_isa();

        let token_embd = MatrixRef::resolve(
            &gguf,
            "token_embd.weight",
            config.n_embd,
            config.vocab_size,
            false,
            &prism,
        )?;
        if prism.is_token_embd_inverse() {
            prism.validate_width(config.n_embd, "token_embd.weight")?;
        }

        let has_explicit_output = gguf.has_tensor("output.weight");
        let output_hadamard = prism.is_output_folded(has_explicit_output);
        let mut output_weight = if has_explicit_output {
            MatrixRef::resolve(
                &gguf,
                "output.weight",
                config.n_embd,
                config.vocab_size,
                output_hadamard,
                &prism,
            )?
        } else {
            if output_hadamard {
                prism.validate_width(config.n_embd, "token_embd.weight")?;
            }
            let mut tied = token_embd.clone();
            tied.hadamard = output_hadamard;
            tied
        };
        let (output_norm, output_norm_ref) =
            load_f32_vector_with_ref(&gguf, "output_norm.weight", config.n_embd)?;

        let conv_channels = config.conv_channels();
        let q_full_out = config.n_head * config.head_dim_k * 2;
        let kv_out = config.n_head_kv * config.head_dim_k;
        let attn_o_in = config.n_head * config.head_dim_v;

        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let (attn_norm, attn_norm_ref) = load_f32_vector_with_ref(
                &gguf,
                &format!("blk.{l}.attn_norm.weight"),
                config.n_embd,
            )?;
            let (post_attention_norm, post_attention_norm_ref) = load_f32_vector_with_ref(
                &gguf,
                &format!("blk.{l}.post_attention_norm.weight"),
                config.n_embd,
            )?;

            let ffn_gate_name = format!("blk.{l}.ffn_gate.weight");
            let ffn_up_name = format!("blk.{l}.ffn_up.weight");
            let ffn_down_name = format!("blk.{l}.ffn_down.weight");
            let ffn_gate = MatrixRef::resolve(
                &gguf,
                &ffn_gate_name,
                config.n_embd,
                config.n_ff,
                prism.is_weight_folded(&ffn_gate_name),
                &prism,
            )?;
            let ffn_up = MatrixRef::resolve(
                &gguf,
                &ffn_up_name,
                config.n_embd,
                config.n_ff,
                prism.is_weight_folded(&ffn_up_name),
                &prism,
            )?;
            let ffn_down = MatrixRef::resolve(
                &gguf,
                &ffn_down_name,
                config.n_ff,
                config.n_embd,
                prism.is_weight_folded(&ffn_down_name),
                &prism,
            )?;

            if config.is_recurrent_layer(l) {
                let qkv_name = format!("blk.{l}.attn_qkv.weight");
                let gate_name = format!("blk.{l}.attn_gate.weight");
                let beta_name = format!("blk.{l}.ssm_beta.weight");
                let alpha_name = format!("blk.{l}.ssm_alpha.weight");
                let out_name = format!("blk.{l}.ssm_out.weight");

                let attn_qkv = MatrixRef::resolve(
                    &gguf,
                    &qkv_name,
                    config.n_embd,
                    conv_channels,
                    prism.is_weight_folded(&qkv_name),
                    &prism,
                )?;
                let attn_gate = MatrixRef::resolve(
                    &gguf,
                    &gate_name,
                    config.n_embd,
                    config.ssm_inner_size,
                    prism.is_weight_folded(&gate_name),
                    &prism,
                )?;
                let (ssm_conv1d, ssm_conv1d_ref) = load_conv1d_weights_with_ref(
                    &gguf,
                    &format!("blk.{l}.ssm_conv1d.weight"),
                    config.ssm_conv_kernel,
                    conv_channels,
                )?;
                let (ssm_dt_bias, ssm_dt_bias_ref) = load_f32_vector_with_ref(
                    &gguf,
                    &format!("blk.{l}.ssm_dt.bias"),
                    config.ssm_time_step_rank,
                )?;
                let (ssm_a, ssm_a_ref) = load_f32_vector_with_ref(
                    &gguf,
                    &format!("blk.{l}.ssm_a"),
                    config.ssm_time_step_rank,
                )?;
                let ssm_beta = MatrixRef::resolve(
                    &gguf,
                    &beta_name,
                    config.n_embd,
                    config.ssm_time_step_rank,
                    prism.is_weight_folded(&beta_name),
                    &prism,
                )?;
                let ssm_alpha = MatrixRef::resolve(
                    &gguf,
                    &alpha_name,
                    config.n_embd,
                    config.ssm_time_step_rank,
                    prism.is_weight_folded(&alpha_name),
                    &prism,
                )?;
                let (ssm_norm, ssm_norm_ref) = load_f32_vector_with_ref(
                    &gguf,
                    &format!("blk.{l}.ssm_norm.weight"),
                    config.ssm_state_size,
                )?;
                let ssm_out_folded = prism.is_weight_folded(&out_name);
                let ssm_out = MatrixRef::resolve(
                    &gguf,
                    &out_name,
                    config.ssm_inner_size,
                    config.n_embd,
                    ssm_out_folded,
                    &prism,
                )?;
                let ssm_out_gdn_v_grouped = ssm_out_folded
                    && prism.gdn_v_grouped
                    && config.ssm_time_step_rank > config.ssm_group_count;

                layers.push(BonsaiLayerWeights::GatedDeltaNet(GdnLayerWeights {
                    attn_norm,
                    attn_norm_ref,
                    attn_qkv,
                    attn_gate,
                    ssm_conv1d,
                    ssm_conv1d_ref,
                    ssm_dt_bias,
                    ssm_dt_bias_ref,
                    ssm_a,
                    ssm_a_ref,
                    ssm_beta,
                    ssm_alpha,
                    ssm_norm,
                    ssm_norm_ref,
                    ssm_out,
                    ssm_out_gdn_v_grouped,
                    post_attention_norm,
                    post_attention_norm_ref,
                    ffn_gate,
                    ffn_up,
                    ffn_down,
                }));

                layer_specs.push(KvLayerSpec::gated_delta_net(
                    l,
                    conv_channels,
                    config.ssm_conv_kernel,
                    config.ssm_time_step_rank,
                    config.ssm_state_size,
                    config.ssm_state_size,
                ));
            } else {
                let q_name = format!("blk.{l}.attn_q.weight");
                let k_name = format!("blk.{l}.attn_k.weight");
                let v_name = format!("blk.{l}.attn_v.weight");
                let o_name = format!("blk.{l}.attn_output.weight");

                let attn_q = MatrixRef::resolve(
                    &gguf,
                    &q_name,
                    config.n_embd,
                    q_full_out,
                    prism.is_weight_folded(&q_name),
                    &prism,
                )?;
                let attn_k = MatrixRef::resolve(
                    &gguf,
                    &k_name,
                    config.n_embd,
                    kv_out,
                    prism.is_weight_folded(&k_name),
                    &prism,
                )?;
                let attn_v = MatrixRef::resolve(
                    &gguf,
                    &v_name,
                    config.n_embd,
                    kv_out,
                    prism.is_weight_folded(&v_name),
                    &prism,
                )?;
                let (attn_q_norm, attn_q_norm_ref) = load_f32_vector_with_ref(
                    &gguf,
                    &format!("blk.{l}.attn_q_norm.weight"),
                    config.head_dim_k,
                )?;
                let (attn_k_norm, attn_k_norm_ref) = load_f32_vector_with_ref(
                    &gguf,
                    &format!("blk.{l}.attn_k_norm.weight"),
                    config.head_dim_k,
                )?;
                let attn_output = MatrixRef::resolve(
                    &gguf,
                    &o_name,
                    attn_o_in,
                    config.n_embd,
                    prism.is_weight_folded(&o_name),
                    &prism,
                )?;

                layers.push(BonsaiLayerWeights::FullAttention(FullAttnLayerWeights {
                    attn_norm,
                    attn_norm_ref,
                    attn_q,
                    attn_k,
                    attn_v,
                    attn_q_norm,
                    attn_q_norm_ref,
                    attn_k_norm,
                    attn_k_norm_ref,
                    attn_output,
                    post_attention_norm,
                    post_attention_norm_ref,
                    ffn_gate,
                    ffn_up,
                    ffn_down,
                }));

                layer_specs.push(KvLayerSpec::full_attention(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                ));
            }
        }

        let hw = probe_hardware();
        let weight_bytes = gguf.file_len() as u64;
        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => {
                let (capped_ctx, warn_reason) = resolve_explicit_kv_context_with_provenance(
                    &hw,
                    explicit,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                    context_explicit,
                )?;
                if let Some(reason) = warn_reason {
                    tracing::warn!("Bonsai native explicit KV sizing: {reason}");
                }
                (explicit, capped_ctx)
            }
            None => {
                let avail_mb = measured_available_ram_mb_for_auto_kv(&hw)?;
                let auto = resolve_auto_kv_plan_with_provenance(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                    context_explicit,
                )?;
                if auto.mmap_streaming_fallback || auto.effective_context < config.max_context {
                    tracing::warn!("Bonsai native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base = f64::from(config.rope_freq_base);
        let inv_freq: Vec<f64> = (0..half_rope)
            .map(|i| base.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();
        let rope_cache = RopeTableCache::new(
            half_rope,
            config.max_context.min(DEFAULT_ROPE_CACHE_MAX_POS),
        );

        let num_threads = resolve_bonsai_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len());
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("qwen35")
            .to_string();

        let device_pref = ComputeDevicePreference::resolve(device_override);
        // SAFETY: `metal_decode` and `gpu` are declared strictly BEFORE `gguf` in
        // `NativeBonsaiEngine`. Rust drops struct fields in declaration order,
        // guaranteeing all GPU buffers and zero-copy weight mappings are released
        // before `GgufModelFile` unmaps its backing `mmap`. `UnixMmap`'s base
        // address is stable across moves of `GgufModelFile`.
        let gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights_with_props(
                device_pref,
                gguf.raw_bytes(),
                gguf.weight_memory_properties(),
            )
        }
        .with_context(|| {
            format!("failed to initialize compute device `{device_pref}` for NativeBonsaiEngine")
        })?;

        let has_gpu_eligible_projection =
            mark_gpu_eligible_projections(gpu.as_ref(), &mut output_weight, &mut layers);

        let metal_decode = if enable_metal_single_cb && has_gpu_eligible_projection {
            if let Some((metal, weight_region)) =
                gpu.as_ref().and_then(GpuComputeExecutor::as_metal)
            {
                match BonsaiMetalDecodeState::try_new(
                    metal,
                    weight_region,
                    &config,
                    &prism,
                    &output_weight,
                    output_norm_ref,
                    &layers,
                    chosen_precision,
                ) {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "NativeBonsaiEngine single-CB Metal decode init failed; falling back to per-op GPU/CPU path"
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

        Ok(Self {
            metal_decode,
            gpu,
            gguf,
            has_gpu_eligible_projection,
            gpu_runtime_fallback: AtomicBool::new(false),
            model_id,
            config,
            prism,
            tokenizer,
            cpu_isa,
            num_threads,
            token_embd,
            output_weight,
            output_norm,
            output_norm_ref,
            layers,
            kv_cache,
            inv_freq,
            rope_cache,
            scratch,
            prefix_cache: PrefixCacheState::default(),
            max_reasoning_tokens_override: None,
            last_reasoning_telemetry: None,
            last_prefill_batches_executed: 0,
            #[cfg(test)]
            on_prefill_batch_complete: None,
        })
    }

    /// Parsed model architectural configuration.
    pub fn config(&self) -> &BonsaiConfig {
        &self.config
    }

    /// Embedded GGUF GPT-2 `qwen35` tokenizer.
    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    /// Active runtime-detected CPU SIMD ISA.
    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Active pure-Rust compute backend (`AppleMetal`, `NvidiaCuda`, or
    /// `AmdMlirHip` ONLY when at least one loaded projection passes GPU
    /// dispatch eligibility; otherwise `CpuSimd`).
    pub fn compute_backend(&self) -> ComputeBackendKind {
        if self.gpu_runtime_fallback.load(Ordering::Acquire) {
            return ComputeBackendKind::CpuSimd;
        }
        if self.metal_decode.is_some() || self.has_gpu_eligible_projection {
            if let Some(gpu) = &self.gpu {
                if !gpu.has_runtime_fallback() {
                    return gpu.kind();
                }
            }
        }
        ComputeBackendKind::CpuSimd
    }

    /// Returns `true` when the single-command-buffer full-GPU Metal decode and
    /// batched prefill pipeline is active.
    pub fn uses_metal_single_cb(&self) -> bool {
        !self.gpu_runtime_fallback.load(Ordering::Acquire)
            && self.metal_decode.is_some()
            && self
                .gpu
                .as_ref()
                .is_some_and(|gpu| !gpu.has_runtime_fallback())
    }

    /// Model display/catalog identifier parsed from `general.name` (or file stem).
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Measured runtime telemetry for the hybrid Gated DeltaNet + KV cache.
    pub fn kv_stats(&self) -> KvCacheStats {
        if let Some(md) = &self.metal_decode {
            md.kv_stats(&self.config)
        } else {
            self.kv_cache.stats()
        }
    }

    /// Total heap/UMA bytes currently allocated across KV buffers and GDN recurrent states.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_stats().allocated_bytes
    }

    /// Reset all Gated DeltaNet recurrent states, causal conv1d ring buffers,
    /// prefix checkpoints, and reclaim all attention KV allocations.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        if let Some(md) = &mut self.metal_decode {
            md.reset_state();
        }
        self.prefix_cache.clear();
    }

    /// Alias for [`Self::reset_kv`].
    pub fn reset_kv_cache(&mut self) {
        self.reset_kv();
    }

    /// Advise the OS kernel that clean mmap-backed weight pages are not needed
    /// right now (`madvise(MADV_DONTNEED)` on Unix), returning resident memory
    /// to iOS Jetsam / Android LMKD during background transitions.
    ///
    /// Safe no-op returning `false` when weights are in-memory (`!is_mmap()`)
    /// or on Windows.
    pub fn advise_release_weight_pages(&self) -> bool {
        if !self.gguf.is_mmap() {
            return false;
        }
        let raw = self.gguf.raw_bytes();
        super::k_quants::advise_weight_region_dontneed(raw.as_ptr(), raw.len())
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.prefix_cache.clear();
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

        if self.uses_metal_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some()
        {
            match self.forward_step_metal_single_cb(token_id, pos, compute_logits) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        gpu.latch_runtime_fallback();
                    }
                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                    super::compute_backend::notify_runtime_cpu_fallback_observer();
                    self.has_gpu_eligible_projection = false;
                    self.metal_decode = None;
                    tracing::warn!(
                        pos,
                        error = %err,
                        "NativeBonsaiEngine single-CB Metal decode failed; latching CPU SIMD fallback"
                    );
                    if pos > 0 {
                        return Err(err);
                    }
                }
            }
        }
        self.forward_step_cpu_or_legacy(token_id, pos, compute_logits)
    }

    /// Full 64-layer single-command-buffer Apple Metal GPU decode step:
    /// writes the token embedding into shared UMA memory, encodes ALL layers
    /// (`rmsnorm`, optional Prism Hadamard, GDN `conv1d_silu` + `gdn_recurrent_step`,
    /// FullAttn Q/K norm + partial RoPE + `F16` / 4-bit `RotatedQ4_0` KV write +
    /// FlashAttention-2, SwiGLU FFN, and optional final RMSNorm + LM head) into
    /// ONE concurrent `MTLCommandBuffer`, and synchronizes ONCE via `commit_and_wait()`.
    fn forward_step_metal_single_cb(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
    ) -> Result<()> {
        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for single-CB decode"))?;
        let md = self
            .metal_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("BonsaiMetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let max_context = self.config.max_context;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let rope_dim = self.config.rope_dim;
        let rope_freq_base = self.config.rope_freq_base;
        let rms_eps = self.config.rms_eps;
        let conv_kernel = self.config.ssm_conv_kernel;
        let conv_channels = self.config.conv_channels();
        let history_len = conv_kernel.saturating_sub(1);
        let head_k_dim = self.config.ssm_state_size;
        let head_v_dim = self.config.ssm_state_size;
        let num_k_heads = self.config.ssm_group_count;
        let num_v_heads = self.config.ssm_time_step_rank;

        // 1. Dequantize token embedding directly into shared UMA `md.x` buffer.
        let tok_idx = token_id as usize;
        let raw_file = self.gguf.raw_bytes();
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        {
            let x_host = &mut md.x.as_mut_slice::<f32>()?[..n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, x_host)?;
            if self.prism.is_token_embd_inverse() {
                self.prism.inverse_embedding_inplace(x_host)?;
            }
        }

        // 2. Encode ALL 64 layers + optional LM head in ONE concurrent Metal command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        for (l, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate() {
            match (layer, gpu_layer) {
                (
                    BonsaiLayerWeights::GatedDeltaNet(lw),
                    BonsaiMetalLayerState::GatedDeltaNet(gdn_gpu),
                ) => {
                    let qkv_buf = md.qkv.as_ref().expect("GDN qkv buffer");
                    let conv_out_buf = md.conv_out.as_ref().expect("GDN conv_out buffer");
                    let z_buf = md.z.as_ref().expect("GDN z buffer");
                    let alpha_buf = md.alpha.as_ref().expect("GDN alpha buffer");
                    let beta_buf = md.beta.as_ref().expect("GDN beta buffer");
                    let gdn_out_buf = md.gdn_out.as_ref().expect("GDN out buffer");

                    // 2a. Pre-attention RMSNorm + optional Prism Hadamard.
                    batch.encode_rmsnorm_region(
                        &md.x,
                        0,
                        weight_region,
                        lw.attn_norm_ref.byte_offset,
                        lw.attn_norm_ref.qtype,
                        &md.norm,
                        0,
                        n_embd,
                        rms_eps,
                    )?;
                    batch.memory_barrier()?;

                    let any_rot = lw.attn_qkv.hadamard
                        || lw.attn_gate.hadamard
                        || lw.ssm_alpha.hadamard
                        || lw.ssm_beta.hadamard;
                    let all_rot = lw.attn_qkv.hadamard
                        && lw.attn_gate.hadamard
                        && lw.ssm_alpha.hadamard
                        && lw.ssm_beta.hadamard;
                    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
                        &mut batch,
                        &self.prism,
                        &md.hadamard_signs,
                        &md.norm,
                        &md.norm_rot,
                        n_embd,
                        1,
                        any_rot,
                        all_rot,
                    )?;

                    // 2b. Concurrent GDN input projections (`qkv`, `z`, `alpha`, `beta`).
                    let qkv_in = if lw.attn_qkv.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let gate_in = if lw.attn_gate.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let alpha_in = if lw.ssm_alpha.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let beta_in = if lw.ssm_beta.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };

                    batch.encode_matvec_quant(
                        lw.attn_qkv.qtype,
                        weight_region,
                        lw.attn_qkv.range.start,
                        lw.attn_qkv.out_rows,
                        lw.attn_qkv.in_cols,
                        qkv_in,
                        0,
                        qkv_buf,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        lw.attn_gate.qtype,
                        weight_region,
                        lw.attn_gate.range.start,
                        lw.attn_gate.out_rows,
                        lw.attn_gate.in_cols,
                        gate_in,
                        0,
                        z_buf,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        lw.ssm_alpha.qtype,
                        weight_region,
                        lw.ssm_alpha.range.start,
                        lw.ssm_alpha.out_rows,
                        lw.ssm_alpha.in_cols,
                        alpha_in,
                        0,
                        alpha_buf,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        lw.ssm_beta.qtype,
                        weight_region,
                        lw.ssm_beta.range.start,
                        lw.ssm_beta.out_rows,
                        lw.ssm_beta.in_cols,
                        beta_in,
                        0,
                        beta_buf,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // 2c. Causal depthwise conv1d + SiLU + ring-buffer write.
                    batch.encode_gdn_conv1d_silu(
                        qkv_buf,
                        0,
                        conv_out_buf,
                        0,
                        &gdn_gpu.conv_state,
                        0,
                        weight_region,
                        lw.ssm_conv1d_ref.byte_offset,
                        lw.ssm_conv1d_ref.qtype,
                        gdn_gpu.conv_cursor,
                        conv_channels,
                        conv_kernel,
                    )?;
                    batch.memory_barrier()?;

                    // 2d. Fused L2-norm + GDN recurrence + gated RMSNorm + optional gdn_v_grouped.
                    batch.encode_gdn_recurrent_step(
                        conv_out_buf,
                        0,
                        z_buf,
                        0,
                        alpha_buf,
                        0,
                        beta_buf,
                        0,
                        weight_region,
                        lw.ssm_a_ref.byte_offset,
                        lw.ssm_a_ref.qtype,
                        lw.ssm_dt_bias_ref.byte_offset,
                        lw.ssm_dt_bias_ref.qtype,
                        lw.ssm_norm_ref.byte_offset,
                        lw.ssm_norm_ref.qtype,
                        &gdn_gpu.ssm_state,
                        0,
                        gdn_out_buf,
                        0,
                        num_k_heads,
                        num_v_heads,
                        head_k_dim,
                        head_v_dim,
                        rms_eps,
                        lw.ssm_out_gdn_v_grouped,
                    )?;
                    batch.memory_barrier()?;

                    // 2e. Optional Prism Hadamard + `ssm_out` + residual add.
                    if lw.ssm_out.hadamard && self.prism.enabled {
                        encode_metal_hadamard_batch_inplace(
                            &mut batch,
                            &self.prism,
                            &md.hadamard_signs,
                            gdn_out_buf,
                            lw.ssm_out.in_cols,
                            1,
                        )?;
                    }
                    batch.encode_matvec_quant(
                        lw.ssm_out.qtype,
                        weight_region,
                        lw.ssm_out.range.start,
                        lw.ssm_out.out_rows,
                        lw.ssm_out.in_cols,
                        gdn_out_buf,
                        0,
                        &md.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                    batch.encode_vec_add(&md.x, 0, &md.proj, 0, n_embd)?;
                    batch.memory_barrier()?;

                    // 2f. Post-attention RMSNorm + SwiGLU FFN + residual add.
                    encode_metal_ffn_single_token(
                        &mut batch,
                        weight_region,
                        &self.prism,
                        &md.hadamard_signs,
                        lw.post_attention_norm_ref,
                        &lw.ffn_gate,
                        &lw.ffn_up,
                        &lw.ffn_down,
                        &md.x,
                        &md.norm,
                        &md.norm_rot,
                        &md.ffn_gate,
                        &md.ffn_up,
                        &md.ffn_hidden,
                        &md.proj,
                        n_embd,
                        n_ff,
                        rms_eps,
                    )?;
                }
                (
                    BonsaiLayerWeights::FullAttention(lw),
                    BonsaiMetalLayerState::FullAttention(fa_gpu),
                ) => {
                    let q_full_buf = md.q_full.as_ref().expect("FullAttn q_full buffer");
                    let k_buf = md.k_cur.as_ref().expect("FullAttn k_cur buffer");
                    let v_buf = md.v_cur.as_ref().expect("FullAttn v_cur buffer");
                    let attn_out_buf = md.attn_out.as_ref().expect("FullAttn attn_out buffer");
                    let k_cache = fa_gpu.k_cache.as_ref().expect("FullAttn k_cache allocated");
                    let v_cache = fa_gpu.v_cache.as_ref().expect("FullAttn v_cache allocated");

                    // 2a. Pre-attention RMSNorm + optional Prism Hadamard.
                    batch.encode_rmsnorm_region(
                        &md.x,
                        0,
                        weight_region,
                        lw.attn_norm_ref.byte_offset,
                        lw.attn_norm_ref.qtype,
                        &md.norm,
                        0,
                        n_embd,
                        rms_eps,
                    )?;
                    batch.memory_barrier()?;

                    let any_rot = lw.attn_q.hadamard || lw.attn_k.hadamard || lw.attn_v.hadamard;
                    let all_rot = lw.attn_q.hadamard && lw.attn_k.hadamard && lw.attn_v.hadamard;
                    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
                        &mut batch,
                        &self.prism,
                        &md.hadamard_signs,
                        &md.norm,
                        &md.norm_rot,
                        n_embd,
                        1,
                        any_rot,
                        all_rot,
                    )?;

                    // 2b. Concurrent Q/K/V projections.
                    let q_in = if lw.attn_q.hadamard { rot_in } else { unrot_in };
                    let k_in = if lw.attn_k.hadamard { rot_in } else { unrot_in };
                    let v_in = if lw.attn_v.hadamard { rot_in } else { unrot_in };

                    batch.encode_matvec_quant(
                        lw.attn_q.qtype,
                        weight_region,
                        lw.attn_q.range.start,
                        lw.attn_q.out_rows,
                        lw.attn_q.in_cols,
                        q_in,
                        0,
                        q_full_buf,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        lw.attn_k.qtype,
                        weight_region,
                        lw.attn_k.range.start,
                        lw.attn_k.out_rows,
                        lw.attn_k.in_cols,
                        k_in,
                        0,
                        k_buf,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        lw.attn_v.qtype,
                        weight_region,
                        lw.attn_v.range.start,
                        lw.attn_v.out_rows,
                        lw.attn_v.in_cols,
                        v_in,
                        0,
                        v_buf,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // 2c. Full Attention step: Q/K RMSNorm + partial NeoX RoPE + GPU KV write
                    //     (`F16` or true 4-bit `RotatedQ4_0`) + barrier + FlashAttention-2
                    //     online-softmax decode + `sigmoid(q_gate)` output gating.
                    match md.kv_precision {
                        BonsaiMetalKvPrecision::F16 => {
                            batch.encode_bonsai_qkv_prep_and_kv_write(
                                q_full_buf,
                                0,
                                k_buf,
                                0,
                                v_buf,
                                0,
                                weight_region,
                                lw.attn_q_norm_ref.byte_offset,
                                lw.attn_q_norm_ref.qtype,
                                lw.attn_k_norm_ref.byte_offset,
                                lw.attn_k_norm_ref.qtype,
                                k_cache,
                                0,
                                v_cache,
                                0,
                                n_head,
                                n_head_kv,
                                head_dim_k,
                                rope_dim,
                                rope_freq_base,
                                pos,
                                rms_eps,
                            )?;
                            batch.memory_barrier()?;
                            batch.encode_flash_attn_decode_f16(
                                q_full_buf,
                                0,
                                k_cache,
                                0,
                                v_cache,
                                0,
                                attn_out_buf,
                                0,
                                n_head,
                                n_head_kv,
                                head_dim_k,
                                0,
                                pos + 1,
                                max_context,
                                attn_scale,
                                0.0,
                                true,
                            )?;
                        }
                        BonsaiMetalKvPrecision::GsqQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4K2V
                        | BonsaiMetalKvPrecision::RotatedQ2_0 => {
                            batch.encode_bonsai_full_attn_step_compressed(
                                md.kv_precision.as_kv_precision(),
                                q_full_buf,
                                0,
                                k_buf,
                                0,
                                v_buf,
                                0,
                                weight_region,
                                lw.attn_q_norm_ref.byte_offset,
                                lw.attn_q_norm_ref.qtype,
                                lw.attn_k_norm_ref.byte_offset,
                                lw.attn_k_norm_ref.qtype,
                                k_cache,
                                0,
                                v_cache,
                                0,
                                attn_out_buf,
                                0,
                                n_head,
                                n_head_kv,
                                head_dim_k,
                                rope_dim,
                                rope_freq_base,
                                pos,
                                max_context,
                                rms_eps,
                            )?;
                        }
                    }
                    batch.memory_barrier()?;

                    // 2d. Optional Prism Hadamard + `attn_output` + residual add.
                    if lw.attn_output.hadamard && self.prism.enabled {
                        encode_metal_hadamard_batch_inplace(
                            &mut batch,
                            &self.prism,
                            &md.hadamard_signs,
                            attn_out_buf,
                            lw.attn_output.in_cols,
                            1,
                        )?;
                    }
                    batch.encode_matvec_quant(
                        lw.attn_output.qtype,
                        weight_region,
                        lw.attn_output.range.start,
                        lw.attn_output.out_rows,
                        lw.attn_output.in_cols,
                        attn_out_buf,
                        0,
                        &md.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                    batch.encode_vec_add(&md.x, 0, &md.proj, 0, n_embd)?;
                    batch.memory_barrier()?;

                    // 2e. Post-attention RMSNorm + SwiGLU FFN + residual add.
                    encode_metal_ffn_single_token(
                        &mut batch,
                        weight_region,
                        &self.prism,
                        &md.hadamard_signs,
                        lw.post_attention_norm_ref,
                        &lw.ffn_gate,
                        &lw.ffn_up,
                        &lw.ffn_down,
                        &md.x,
                        &md.norm,
                        &md.norm_rot,
                        &md.ffn_gate,
                        &md.ffn_up,
                        &md.ffn_hidden,
                        &md.proj,
                        n_embd,
                        n_ff,
                        rms_eps,
                    )?;
                }
                _ => bail!("Metal GPU layer topology mismatch at layer {l}"),
            }
        }

        // 3. Final RMSNorm + LM head projection (skipped on non-final prompt tokens).
        if compute_logits {
            batch.encode_rmsnorm_region(
                &md.x,
                0,
                weight_region,
                self.output_norm_ref.byte_offset,
                self.output_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            if self.output_weight.hadamard && self.prism.enabled {
                encode_metal_hadamard_batch_inplace(
                    &mut batch,
                    &self.prism,
                    &md.hadamard_signs,
                    &md.norm,
                    n_embd,
                    1,
                )?;
            }
            batch.encode_matvec_quant(
                self.output_weight.qtype,
                weight_region,
                self.output_weight.range.start,
                self.output_weight.out_rows,
                self.output_weight.in_cols,
                &md.norm,
                0,
                &md.logits,
                0,
            )?;
        }

        // 4. Commit and wait ONCE for the entire 64-layer token forward pass!
        batch.commit_and_wait()?;

        // Atomically advance GDN conv ring cursors and sequence length after GPU completion.
        if history_len > 0 {
            let hist_u32 = history_len as u32;
            for gpu_layer in &mut md.layers {
                if let BonsaiMetalLayerState::GatedDeltaNet(gdn_gpu) = gpu_layer {
                    gdn_gpu.conv_cursor = (gdn_gpu.conv_cursor + 1) % hist_u32;
                }
            }
        }
        md.gpu_seq_len = md.gpu_seq_len.max(pos + 1);

        if compute_logits {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    /// Batched multi-token (`B = 2..=16`) single-command-buffer Apple Metal
    /// prompt prefill chunk: batches all heavy quantized linear projections via
    /// `encode_matvec_multi_token` (reading each quantized weight block ONCE per
    /// tile across all `B` tokens) and encodes sequential GDN recurrence +
    /// parallel causal FullAttn inside ONE single `MTLCommandBuffer` per chunk.
    fn forward_prefill_chunk_metal_single_cb(
        &mut self,
        tokens: &[u32],
        pos0: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        let batch_len = tokens.len();
        ensure!(batch_len > 0, "empty prefill chunk");
        if batch_len == 1 {
            return self.forward_step_metal_single_cb(tokens[0], pos0, compute_last_logits);
        }

        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for batched prefill"))?;
        let md = self
            .metal_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("BonsaiMetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;
        md.ensure_prefill_scratch(metal, &self.config, batch_len)?;

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let max_context = self.config.max_context;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let rope_dim = self.config.rope_dim;
        let rope_freq_base = self.config.rope_freq_base;
        let rms_eps = self.config.rms_eps;
        let conv_kernel = self.config.ssm_conv_kernel;
        let conv_channels = self.config.conv_channels();
        let history_len = conv_kernel.saturating_sub(1);
        let head_k_dim = self.config.ssm_state_size;
        let head_v_dim = self.config.ssm_state_size;
        let num_k_heads = self.config.ssm_group_count;
        let num_v_heads = self.config.ssm_time_step_rank;
        let ssm_inner = self.config.ssm_inner_size;
        let q_total = n_head * head_dim_k;
        let q_full_out = q_total * 2;
        let kv_out = n_head_kv * head_dim_k;
        let f32_bytes = std::mem::size_of::<f32>();

        // 1. Dequantize all `B` token embeddings directly into UMA `pf.x`.
        let raw_file = self.gguf.raw_bytes();
        {
            let pf = md.prefill.as_mut().expect("prefill scratch allocated");
            let x_host = pf.x.as_mut_slice::<f32>()?;
            for (t, &tok) in tokens.iter().enumerate() {
                let tok_idx = tok as usize;
                let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
                let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
                let dst = &mut x_host[t * n_embd..(t + 1) * n_embd];
                dequantize_row(self.token_embd.qtype, emb_row, dst)?;
                if self.prism.is_token_embd_inverse() {
                    self.prism.inverse_embedding_inplace(dst)?;
                }
            }
        }

        let pf = md.prefill.as_ref().expect("prefill scratch allocated");
        let mut new_cursors = std::mem::take(&mut self.scratch.new_cursors);
        new_cursors.clear();

        // 2. Encode ALL 64 layers for the entire B-token chunk in ONE Metal command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        for (l, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate() {
            match (layer, gpu_layer) {
                (
                    BonsaiLayerWeights::GatedDeltaNet(lw),
                    BonsaiMetalLayerState::GatedDeltaNet(gdn_gpu),
                ) => {
                    let qkv_buf = pf.qkv.as_ref().expect("prefill GDN qkv");
                    let conv_out_single = md.conv_out.as_ref().expect("single GDN conv_out");
                    let z_buf = pf.z.as_ref().expect("prefill GDN z");
                    let alpha_buf = pf.alpha.as_ref().expect("prefill GDN alpha");
                    let beta_buf = pf.beta.as_ref().expect("prefill GDN beta");
                    let gdn_out_buf = pf.gdn_out.as_ref().expect("prefill GDN out");

                    // 2a. Concurrent pre-attention RMSNorm across all B tokens.
                    for t in 0..batch_len {
                        let off = t * n_embd * f32_bytes;
                        batch.encode_rmsnorm_region(
                            &pf.x,
                            off,
                            weight_region,
                            lw.attn_norm_ref.byte_offset,
                            lw.attn_norm_ref.qtype,
                            &pf.norm,
                            off,
                            n_embd,
                            rms_eps,
                        )?;
                    }
                    batch.memory_barrier()?;

                    let any_rot = lw.attn_qkv.hadamard
                        || lw.attn_gate.hadamard
                        || lw.ssm_alpha.hadamard
                        || lw.ssm_beta.hadamard;
                    let all_rot = lw.attn_qkv.hadamard
                        && lw.attn_gate.hadamard
                        && lw.ssm_alpha.hadamard
                        && lw.ssm_beta.hadamard;
                    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
                        &mut batch,
                        &self.prism,
                        &md.hadamard_signs,
                        &pf.norm,
                        &pf.norm_rot,
                        n_embd,
                        batch_len,
                        any_rot,
                        all_rot,
                    )?;

                    // 2b. Batched multi-token GEMM for all 4 GDN input projections (CONCURRENT!).
                    let qkv_in = if lw.attn_qkv.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let gate_in = if lw.attn_gate.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let alpha_in = if lw.ssm_alpha.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };
                    let beta_in = if lw.ssm_beta.hadamard {
                        rot_in
                    } else {
                        unrot_in
                    };

                    batch.encode_matvec_multi_token(
                        lw.attn_qkv.qtype,
                        weight_region,
                        lw.attn_qkv.range.start,
                        lw.attn_qkv.out_rows,
                        lw.attn_qkv.in_cols,
                        batch_len,
                        qkv_in,
                        0,
                        qkv_buf,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        lw.attn_gate.qtype,
                        weight_region,
                        lw.attn_gate.range.start,
                        lw.attn_gate.out_rows,
                        lw.attn_gate.in_cols,
                        batch_len,
                        gate_in,
                        0,
                        z_buf,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        lw.ssm_alpha.qtype,
                        weight_region,
                        lw.ssm_alpha.range.start,
                        lw.ssm_alpha.out_rows,
                        lw.ssm_alpha.in_cols,
                        batch_len,
                        alpha_in,
                        0,
                        alpha_buf,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        lw.ssm_beta.qtype,
                        weight_region,
                        lw.ssm_beta.range.start,
                        lw.ssm_beta.out_rows,
                        lw.ssm_beta.in_cols,
                        batch_len,
                        beta_in,
                        0,
                        beta_buf,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // 2c. Sequential causal conv1d + GDN recurrence across t = 0..B on GPU.
                    let mut cursor = gdn_gpu.conv_cursor;
                    for t in 0..batch_len {
                        batch.encode_gdn_conv1d_silu(
                            qkv_buf,
                            t * conv_channels * f32_bytes,
                            conv_out_single,
                            0,
                            &gdn_gpu.conv_state,
                            0,
                            weight_region,
                            lw.ssm_conv1d_ref.byte_offset,
                            lw.ssm_conv1d_ref.qtype,
                            cursor,
                            conv_channels,
                            conv_kernel,
                        )?;
                        if history_len > 0 {
                            cursor = (cursor + 1) % (history_len as u32);
                        }
                        batch.memory_barrier()?;

                        batch.encode_gdn_recurrent_step(
                            conv_out_single,
                            0,
                            z_buf,
                            t * ssm_inner * f32_bytes,
                            alpha_buf,
                            t * num_v_heads * f32_bytes,
                            beta_buf,
                            t * num_v_heads * f32_bytes,
                            weight_region,
                            lw.ssm_a_ref.byte_offset,
                            lw.ssm_a_ref.qtype,
                            lw.ssm_dt_bias_ref.byte_offset,
                            lw.ssm_dt_bias_ref.qtype,
                            lw.ssm_norm_ref.byte_offset,
                            lw.ssm_norm_ref.qtype,
                            &gdn_gpu.ssm_state,
                            0,
                            gdn_out_buf,
                            t * ssm_inner * f32_bytes,
                            num_k_heads,
                            num_v_heads,
                            head_k_dim,
                            head_v_dim,
                            rms_eps,
                            lw.ssm_out_gdn_v_grouped,
                        )?;
                        batch.memory_barrier()?;
                    }
                    new_cursors.push((l, cursor));

                    // 2d. Optional Prism Hadamard across B tokens + batched `ssm_out` + residual.
                    if lw.ssm_out.hadamard && self.prism.enabled {
                        encode_metal_hadamard_batch_inplace(
                            &mut batch,
                            &self.prism,
                            &md.hadamard_signs,
                            gdn_out_buf,
                            lw.ssm_out.in_cols,
                            batch_len,
                        )?;
                    }
                    batch.encode_matvec_multi_token(
                        lw.ssm_out.qtype,
                        weight_region,
                        lw.ssm_out.range.start,
                        lw.ssm_out.out_rows,
                        lw.ssm_out.in_cols,
                        batch_len,
                        gdn_out_buf,
                        0,
                        &pf.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                    batch.encode_vec_add(&pf.x, 0, &pf.proj, 0, batch_len * n_embd)?;
                    batch.memory_barrier()?;

                    // 2e. Batched post-attention RMSNorm + SwiGLU FFN + residual add.
                    encode_metal_ffn_multi_token(
                        &mut batch,
                        weight_region,
                        &self.prism,
                        &md.hadamard_signs,
                        lw.post_attention_norm_ref,
                        &lw.ffn_gate,
                        &lw.ffn_up,
                        &lw.ffn_down,
                        &pf.x,
                        &pf.norm,
                        &pf.norm_rot,
                        &pf.ffn_gate,
                        &pf.ffn_up,
                        &pf.ffn_hidden,
                        &pf.proj,
                        n_embd,
                        n_ff,
                        batch_len,
                        rms_eps,
                    )?;
                }
                (
                    BonsaiLayerWeights::FullAttention(lw),
                    BonsaiMetalLayerState::FullAttention(fa_gpu),
                ) => {
                    let q_full_buf = pf.q_full.as_ref().expect("prefill FullAttn q_full");
                    let k_buf = pf.k.as_ref().expect("prefill FullAttn k");
                    let v_buf = pf.v.as_ref().expect("prefill FullAttn v");
                    let attn_out_buf = pf.attn_out.as_ref().expect("prefill FullAttn out");
                    let k_cache = fa_gpu.k_cache.as_ref().expect("FullAttn k_cache allocated");
                    let v_cache = fa_gpu.v_cache.as_ref().expect("FullAttn v_cache allocated");

                    // 2a. Concurrent pre-attention RMSNorm across all B tokens.
                    for t in 0..batch_len {
                        let off = t * n_embd * f32_bytes;
                        batch.encode_rmsnorm_region(
                            &pf.x,
                            off,
                            weight_region,
                            lw.attn_norm_ref.byte_offset,
                            lw.attn_norm_ref.qtype,
                            &pf.norm,
                            off,
                            n_embd,
                            rms_eps,
                        )?;
                    }
                    batch.memory_barrier()?;

                    let any_rot = lw.attn_q.hadamard || lw.attn_k.hadamard || lw.attn_v.hadamard;
                    let all_rot = lw.attn_q.hadamard && lw.attn_k.hadamard && lw.attn_v.hadamard;
                    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
                        &mut batch,
                        &self.prism,
                        &md.hadamard_signs,
                        &pf.norm,
                        &pf.norm_rot,
                        n_embd,
                        batch_len,
                        any_rot,
                        all_rot,
                    )?;

                    // 2b. Batched multi-token Q/K/V GEMM (CONCURRENT!).
                    let q_in = if lw.attn_q.hadamard { rot_in } else { unrot_in };
                    let k_in = if lw.attn_k.hadamard { rot_in } else { unrot_in };
                    let v_in = if lw.attn_v.hadamard { rot_in } else { unrot_in };

                    batch.encode_matvec_multi_token(
                        lw.attn_q.qtype,
                        weight_region,
                        lw.attn_q.range.start,
                        lw.attn_q.out_rows,
                        lw.attn_q.in_cols,
                        batch_len,
                        q_in,
                        0,
                        q_full_buf,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        lw.attn_k.qtype,
                        weight_region,
                        lw.attn_k.range.start,
                        lw.attn_k.out_rows,
                        lw.attn_k.in_cols,
                        batch_len,
                        k_in,
                        0,
                        k_buf,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        lw.attn_v.qtype,
                        weight_region,
                        lw.attn_v.range.start,
                        lw.attn_v.out_rows,
                        lw.attn_v.in_cols,
                        batch_len,
                        v_in,
                        0,
                        v_buf,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // 2c. Stage 1: Q/K norm + partial RoPE + GPU KV write (`F16` or 4-bit
                    //     `RotatedQ4_0`) for all B tokens CONCURRENTLY (disjoint `pos0 + t`
                    //     KV slots and disjoint Q/K/V slices).
                    match md.kv_precision {
                        BonsaiMetalKvPrecision::F16 => {
                            for t in 0..batch_len {
                                batch.encode_bonsai_qkv_prep_and_kv_write(
                                    q_full_buf,
                                    t * q_full_out * f32_bytes,
                                    k_buf,
                                    t * kv_out * f32_bytes,
                                    v_buf,
                                    t * kv_out * f32_bytes,
                                    weight_region,
                                    lw.attn_q_norm_ref.byte_offset,
                                    lw.attn_q_norm_ref.qtype,
                                    lw.attn_k_norm_ref.byte_offset,
                                    lw.attn_k_norm_ref.qtype,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    rope_freq_base,
                                    pos0 + t,
                                    rms_eps,
                                )?;
                            }
                            batch.memory_barrier()?;

                            // 2d. Stage 2: Causal FlashAttention-2 + sigmoid(q_gate) for all B
                            //     tokens CONCURRENTLY (each attends strictly over `0..(pos0 + t + 1)`).
                            for t in 0..batch_len {
                                batch.encode_flash_attn_decode_f16(
                                    q_full_buf,
                                    t * q_full_out * f32_bytes,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    attn_out_buf,
                                    t * q_total * f32_bytes,
                                    n_head,
                                    n_head_kv,
                                    head_dim_k,
                                    0,
                                    pos0 + t + 1,
                                    max_context,
                                    attn_scale,
                                    0.0,
                                    true,
                                )?;
                            }
                        }
                        BonsaiMetalKvPrecision::GsqQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4_0
                        | BonsaiMetalKvPrecision::RotatedQ4K2V
                        | BonsaiMetalKvPrecision::RotatedQ2_0 => {
                            let prec = md.kv_precision.as_kv_precision();
                            for t in 0..batch_len {
                                batch.encode_bonsai_qkv_prep_and_kv_write_compressed(
                                    prec,
                                    q_full_buf,
                                    t * q_full_out * f32_bytes,
                                    k_buf,
                                    t * kv_out * f32_bytes,
                                    v_buf,
                                    t * kv_out * f32_bytes,
                                    weight_region,
                                    lw.attn_q_norm_ref.byte_offset,
                                    lw.attn_q_norm_ref.qtype,
                                    lw.attn_k_norm_ref.byte_offset,
                                    lw.attn_k_norm_ref.qtype,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    rope_freq_base,
                                    pos0 + t,
                                    max_context,
                                    rms_eps,
                                )?;
                            }
                            batch.memory_barrier()?;

                            // 2d. Stage 2: Compressed GPU FlashAttention-2 + sigmoid(q_gate) for
                            //     all B tokens CONCURRENTLY over `0..(pos0 + t + 1)`.
                            for t in 0..batch_len {
                                batch.encode_flash_attn_decode_compressed(
                                    prec,
                                    q_full_buf,
                                    t * q_full_out * f32_bytes,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    attn_out_buf,
                                    t * q_total * f32_bytes,
                                    n_head,
                                    n_head_kv,
                                    head_dim_k,
                                    0,
                                    pos0 + t + 1,
                                    max_context,
                                    attn_scale,
                                    0.0,
                                    true,
                                )?;
                            }
                        }
                    }
                    batch.memory_barrier()?;

                    // 2e. Optional Prism Hadamard across B tokens + batched `attn_output` + residual.
                    if lw.attn_output.hadamard && self.prism.enabled {
                        encode_metal_hadamard_batch_inplace(
                            &mut batch,
                            &self.prism,
                            &md.hadamard_signs,
                            attn_out_buf,
                            lw.attn_output.in_cols,
                            batch_len,
                        )?;
                    }
                    batch.encode_matvec_multi_token(
                        lw.attn_output.qtype,
                        weight_region,
                        lw.attn_output.range.start,
                        lw.attn_output.out_rows,
                        lw.attn_output.in_cols,
                        batch_len,
                        attn_out_buf,
                        0,
                        &pf.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                    batch.encode_vec_add(&pf.x, 0, &pf.proj, 0, batch_len * n_embd)?;
                    batch.memory_barrier()?;

                    // 2f. Batched post-attention RMSNorm + SwiGLU FFN + residual add.
                    encode_metal_ffn_multi_token(
                        &mut batch,
                        weight_region,
                        &self.prism,
                        &md.hadamard_signs,
                        lw.post_attention_norm_ref,
                        &lw.ffn_gate,
                        &lw.ffn_up,
                        &lw.ffn_down,
                        &pf.x,
                        &pf.norm,
                        &pf.norm_rot,
                        &pf.ffn_gate,
                        &pf.ffn_up,
                        &pf.ffn_hidden,
                        &pf.proj,
                        n_embd,
                        n_ff,
                        batch_len,
                        rms_eps,
                    )?;
                }
                _ => bail!("Metal GPU layer topology mismatch at layer {l}"),
            }
        }

        // 3. Final RMSNorm + LM head ONLY for the final token `t = batch_len - 1`.
        if compute_last_logits {
            let last_x_off = (batch_len - 1) * n_embd * f32_bytes;
            batch.encode_rmsnorm_region(
                &pf.x,
                last_x_off,
                weight_region,
                self.output_norm_ref.byte_offset,
                self.output_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            if self.output_weight.hadamard && self.prism.enabled {
                encode_metal_hadamard_batch_inplace(
                    &mut batch,
                    &self.prism,
                    &md.hadamard_signs,
                    &md.norm,
                    n_embd,
                    1,
                )?;
            }
            batch.encode_matvec_quant(
                self.output_weight.qtype,
                weight_region,
                self.output_weight.range.start,
                self.output_weight.out_rows,
                self.output_weight.in_cols,
                &md.norm,
                0,
                &md.logits,
                0,
            )?;
        }

        // 4. Commit and wait ONCE for the entire B-token chunk!
        batch.commit_and_wait()?;

        for &(l, cursor) in &new_cursors {
            if let BonsaiMetalLayerState::GatedDeltaNet(gdn_gpu) = &mut md.layers[l] {
                gdn_gpu.conv_cursor = cursor;
            }
        }
        self.scratch.new_cursors = new_cursors;
        md.gpu_seq_len = md.gpu_seq_len.max(pos0 + batch_len);

        if compute_last_logits {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    fn forward_step_cpu_or_legacy(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
    ) -> Result<()> {
        let tok_idx = token_id as usize;
        let raw_file = self.gguf.raw_bytes();
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let gqa_group = n_head / n_head_kv;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let conv_kernel = self.config.ssm_conv_kernel;
        let head_k_dim = self.config.ssm_state_size;
        let head_v_dim = self.config.ssm_state_size;
        let num_k_heads = self.config.ssm_group_count;
        let num_v_heads = self.config.ssm_time_step_rank;
        let key_dim_total = num_k_heads * head_k_dim;
        let gdn_q_scale = 1.0f32 / (head_k_dim as f32).sqrt();
        let isa = self.cpu_isa;
        let num_threads = self.num_threads;

        // 1. Token embedding lookup (+ Prism inverse Hadamard if token_embd is latent).
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        if self.prism.is_token_embd_inverse() {
            self.prism.inverse_embedding_inplace(&mut self.scratch.x)?;
        }

        // Precompute/cache partial IMROPE / NeoX RoPE cos/sin once per position.
        {
            let inv_freq = &self.inv_freq;
            let rope_sections = self.config.rope_sections;
            if !self.rope_cache.ensure_pos_with(pos, |p, cos_out, sin_out| {
                fill_imrope_cos_sin(p, inv_freq, rope_sections, cos_out, sin_out);
            }) {
                fill_imrope_cos_sin(
                    pos,
                    inv_freq,
                    rope_sections,
                    &mut self.scratch.rope_cos,
                    &mut self.scratch.rope_sin,
                );
            }
        }

        // 2. Transformer blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            match &self.layers[l] {
                BonsaiLayerWeights::GatedDeltaNet(layer) => {
                    // 2a. Pre-attention RMSNorm.
                    rms_norm_into(
                        &self.scratch.x,
                        &layer.attn_norm,
                        rms_eps,
                        &mut self.scratch.normed,
                    );

                    // Transform `normed` once if any GDN projection is Hadamard-folded.
                    let need_attn_rot = layer.attn_qkv.hadamard
                        || layer.attn_gate.hadamard
                        || layer.ssm_beta.hadamard
                        || layer.ssm_alpha.hadamard;
                    if need_attn_rot {
                        self.prism.transform_activation_into(
                            &self.scratch.normed,
                            &mut self.scratch.normed_rot,
                        )?;
                    }

                    let qkv_in = if layer.attn_qkv.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    let gate_in = if layer.attn_gate.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    let alpha_in = if layer.ssm_alpha.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    let beta_in = if layer.ssm_beta.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    run_matvec_batch(
                        self.gpu.as_ref(),
                        raw_file,
                        &mut [
                            (&layer.attn_qkv, qkv_in, &mut self.scratch.qkv_mixed[..]),
                            (&layer.attn_gate, gate_in, &mut self.scratch.z_gate[..]),
                            (&layer.ssm_alpha, alpha_in, &mut self.scratch.alpha_raw[..]),
                            (&layer.ssm_beta, beta_in, &mut self.scratch.beta_raw[..]),
                        ],
                        isa,
                        num_threads,
                    )?;

                    // 2b. Causal depthwise conv1d + SiLU + update conv ring buffer.
                    let gdn_state = self.kv_cache.gdn_state_mut(l)?;
                    let conv = gdn_state.conv_mut();
                    let history_len = conv.history_len();

                    // Compute causal conv1d over `[x_{t-(K-1)}, ..., x_{t-1}, x_t]`.
                    let cur_tap = conv_kernel - 1;
                    for ((dst, &cur_val), w_row) in self
                        .scratch
                        .conv_out
                        .iter_mut()
                        .zip(self.scratch.qkv_mixed.iter())
                        .zip(layer.ssm_conv1d.chunks_exact(conv_kernel))
                    {
                        *dst = cur_val * w_row[cur_tap];
                    }
                    for tap in 0..history_len {
                        let lag = history_len - tap; // tap=0 => oldest (lag=K-1), tap=K-2 => lag=1
                        let hist = conv.history_lag(lag)?;
                        for ((dst, &h_val), w_row) in self
                            .scratch
                            .conv_out
                            .iter_mut()
                            .zip(hist.iter())
                            .zip(layer.ssm_conv1d.chunks_exact(conv_kernel))
                        {
                            *dst += h_val * w_row[tap];
                        }
                    }
                    conv.push(&self.scratch.qkv_mixed)?;

                    for v in &mut self.scratch.conv_out {
                        *v = silu(*v);
                    }

                    // 2c. L2-normalize convolved Q and K heads (`1 / max(sqrt(sum_sq), eps)`).
                    {
                        let qk = &mut self.scratch.conv_out[..2 * key_dim_total];
                        for head in qk.chunks_exact_mut(head_k_dim) {
                            l2_norm_inplace(head, rms_eps);
                        }
                    }

                    // 2d. Fused Gated DeltaNet recurrent step across all `num_v_heads`.
                    // Qwen3.5 uses modulo key-head broadcast: `k_head = v_head % num_k_heads`.
                    let q_conv = &self.scratch.conv_out[..key_dim_total];
                    let k_conv = &self.scratch.conv_out[key_dim_total..2 * key_dim_total];
                    let v_conv = &self.scratch.conv_out[2 * key_dim_total..];
                    let state_all = gdn_state.state_slice_mut();
                    let head_mat_len = head_k_dim * head_v_dim;

                    gdn_recurrent_step(
                        state_all,
                        q_conv,
                        k_conv,
                        v_conv,
                        &self.scratch.alpha_raw,
                        &self.scratch.beta_raw,
                        &layer.ssm_dt_bias,
                        &layer.ssm_a,
                        &mut self.scratch.gdn_out,
                        num_k_heads,
                        num_v_heads,
                        head_k_dim,
                        head_v_dim,
                        head_mat_len,
                        gdn_q_scale,
                        isa,
                        num_threads,
                    );

                    // 2e. Per-head gated RMSNorm: `rms_norm(y, ssm_norm) * silu(z)`.
                    for vh in 0..num_v_heads {
                        let off = vh * head_v_dim;
                        let y_head = &mut self.scratch.gdn_out[off..off + head_v_dim];
                        let z_head = &self.scratch.z_gate[off..off + head_v_dim];
                        rms_norm_inplace(y_head, &layer.ssm_norm, rms_eps);
                        for (y, &z) in y_head.iter_mut().zip(z_head.iter()) {
                            *y *= silu(z);
                        }
                    }

                    // 2f. `ssm_out` projection (+ gdn_v_grouped permute + Prism Hadamard).
                    let ssm_out_in = if layer.ssm_out.hadamard {
                        if layer.ssm_out_gdn_v_grouped {
                            permute_gdn_v_tiled_to_grouped_into(
                                &self.scratch.gdn_out,
                                &mut self.scratch.gdn_out_rot,
                                num_k_heads,
                                num_v_heads,
                                head_v_dim,
                            )?;
                            self.prism
                                .transform_activation_inplace(&mut self.scratch.gdn_out_rot)?;
                        } else {
                            self.prism.transform_activation_into(
                                &self.scratch.gdn_out,
                                &mut self.scratch.gdn_out_rot,
                            )?;
                        }
                        &self.scratch.gdn_out_rot[..]
                    } else {
                        &self.scratch.gdn_out[..]
                    };
                    run_matvec(
                        self.gpu.as_ref(),
                        raw_file,
                        &layer.ssm_out,
                        ssm_out_in,
                        &mut self.scratch.proj,
                        isa,
                        num_threads,
                    )?;

                    // 2g. Residual add + post-attention RMSNorm + SwiGLU FFN + residual add.
                    add_inplace(&mut self.scratch.x, &self.scratch.proj);
                    run_ffn_block(
                        self.gpu.as_ref(),
                        raw_file,
                        &self.prism,
                        &layer.post_attention_norm,
                        &layer.ffn_gate,
                        &layer.ffn_up,
                        &layer.ffn_down,
                        rms_eps,
                        isa,
                        num_threads,
                        &mut self.scratch,
                    )?;
                }
                BonsaiLayerWeights::FullAttention(layer) => {
                    // 2a. Pre-attention RMSNorm + shared Hadamard rotation for Q/K/V.
                    rms_norm_into(
                        &self.scratch.x,
                        &layer.attn_norm,
                        rms_eps,
                        &mut self.scratch.normed,
                    );
                    if layer.attn_q.hadamard || layer.attn_k.hadamard || layer.attn_v.hadamard {
                        self.prism.transform_activation_into(
                            &self.scratch.normed,
                            &mut self.scratch.normed_rot,
                        )?;
                    }

                    let q_in = if layer.attn_q.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    let k_in = if layer.attn_k.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    let v_in = if layer.attn_v.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };

                    run_matvec_batch(
                        self.gpu.as_ref(),
                        raw_file,
                        &mut [
                            (&layer.attn_q, q_in, &mut self.scratch.q_full[..]),
                            (&layer.attn_k, k_in, &mut self.scratch.k[..]),
                            (&layer.attn_v, v_in, &mut self.scratch.v[..]),
                        ],
                        isa,
                        num_threads,
                    )?;

                    // 2b. Split interleaved `[Q_h, gate_h]` (stride `2 * head_dim_k`),
                    // apply per-head Q/K RMSNorm and partial IMROPE / NeoX RoPE.
                    let (rope_cos, rope_sin) = self
                        .rope_cache
                        .get(pos)
                        .unwrap_or((&self.scratch.rope_cos[..], &self.scratch.rope_sin[..]));
                    for h in 0..n_head {
                        let full_off = h * head_dim_k * 2;
                        let dst_off = h * head_dim_k;
                        self.scratch.q[dst_off..dst_off + head_dim_k]
                            .copy_from_slice(&self.scratch.q_full[full_off..full_off + head_dim_k]);
                        self.scratch.q_gate[dst_off..dst_off + head_dim_k].copy_from_slice(
                            &self.scratch.q_full[full_off + head_dim_k..full_off + head_dim_k * 2],
                        );

                        let qh = &mut self.scratch.q[dst_off..dst_off + head_dim_k];
                        rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                        apply_rope_partial_neox_inplace(qh, rope_cos, rope_sin);
                    }
                    for kh in 0..n_head_kv {
                        let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                        rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                        apply_rope_partial_neox_inplace(k_slice, rope_cos, rope_sin);
                    }

                    // 2c. Append (K, V) into lazy paged quantized KV cache and run
                    //     FlashAttention-2 streaming online-softmax causal GQA.
                    self.kv_cache
                        .append_kv(l, pos, &self.scratch.k, &self.scratch.v)?;

                    let valid_range = self.kv_cache.valid_range(l, pos + 1);
                    let kv_layer = self.kv_cache.attention_layer(l)?;

                    for h in 0..n_head {
                        let kv_h = h / gqa_group;
                        let q_head = &self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                        let out_head =
                            &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                        kv_layer.flash_attention_head(
                            valid_range.clone(),
                            kv_h,
                            q_head,
                            attn_scale,
                            None,
                            out_head,
                            &mut self.scratch.kv_head_scratch,
                            self.cpu_isa,
                        )?;
                    }

                    // 2d. Apply sigmoid query output gate (`attn_ctx *= sigmoid(q_gate)`).
                    for (dst, &g) in self
                        .scratch
                        .attn_ctx
                        .iter_mut()
                        .zip(self.scratch.q_gate.iter())
                    {
                        *dst *= sigmoid(g);
                    }

                    // 2e. Output projection (+ Prism Hadamard, NO gdn_v_grouped permutation).
                    let o_in = if layer.attn_output.hadamard {
                        self.prism.transform_activation_into(
                            &self.scratch.attn_ctx,
                            &mut self.scratch.attn_ctx_rot,
                        )?;
                        &self.scratch.attn_ctx_rot[..]
                    } else {
                        &self.scratch.attn_ctx[..]
                    };
                    run_matvec(
                        self.gpu.as_ref(),
                        raw_file,
                        &layer.attn_output,
                        o_in,
                        &mut self.scratch.proj,
                        isa,
                        num_threads,
                    )?;

                    // 2f. Residual add + post-attention RMSNorm + SwiGLU FFN + residual add.
                    add_inplace(&mut self.scratch.x, &self.scratch.proj);
                    run_ffn_block(
                        self.gpu.as_ref(),
                        raw_file,
                        &self.prism,
                        &layer.post_attention_norm,
                        &layer.ffn_gate,
                        &layer.ffn_up,
                        &layer.ffn_down,
                        rms_eps,
                        isa,
                        num_threads,
                        &mut self.scratch,
                    )?;
                }
            }
        }

        // 3. Final RMSNorm + LM head projection (skipped on non-final prefill tokens).
        if compute_logits {
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            if !self.scratch.normed.iter().all(|v| v.is_finite()) {
                self.scratch.logits.fill(f32::NAN);
                return Ok(());
            }
            let lm_in = if self.output_weight.hadamard {
                self.prism.transform_activation_into(
                    &self.scratch.normed,
                    &mut self.scratch.normed_rot,
                )?;
                &self.scratch.normed_rot[..]
            } else {
                &self.scratch.normed[..]
            };
            run_matvec(
                self.gpu.as_ref(),
                raw_file,
                &self.output_weight,
                lm_in,
                &mut self.scratch.logits,
                isa,
                num_threads,
            )?;
        }

        Ok(())
    }

    /// CPU / non-single-CB micro-batched multi-token prompt prefill chunk
    /// (`B = 2..=8`), reading each quantized weight matrix ONCE per chunk via
    /// `k_quants::matvec_batch_q8_0` (or `metal.matvec_quant_multi_token` when
    /// running Metal with single-CB disabled).
    fn forward_prefill_chunk_cpu(
        &mut self,
        tokens: &[u32],
        pos0: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        let batch_len = tokens.len();
        ensure!(batch_len > 0, "empty prefill chunk");
        if batch_len == 1 {
            return self.forward_step_cpu_or_legacy(tokens[0], pos0, compute_last_logits);
        }

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let gqa_group = n_head / n_head_kv;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let conv_kernel = self.config.ssm_conv_kernel;
        let conv_channels = self.config.conv_channels();
        let head_k_dim = self.config.ssm_state_size;
        let head_v_dim = self.config.ssm_state_size;
        let num_k_heads = self.config.ssm_group_count;
        let num_v_heads = self.config.ssm_time_step_rank;
        let ssm_inner = self.config.ssm_inner_size;
        let key_dim_total = num_k_heads * head_k_dim;
        let gdn_q_scale = 1.0f32 / (head_k_dim as f32).sqrt();
        let q_total = n_head * head_dim_k;
        let kv_total = n_head_kv * head_dim_k;
        let has_gdn = self.config.num_recurrent_layers() > 0;
        let has_fa = self.config.num_full_attention_layers() > 0;
        let isa = self.cpu_isa;
        let num_threads = self.num_threads;

        let mut x_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_embd]; batch_len];
        let mut normed_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_embd]; batch_len];
        let mut normed_rot_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_embd]; batch_len];
        let mut proj_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_embd]; batch_len];
        let mut ffn_gate_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_ff]; batch_len];
        let mut ffn_up_batch: Vec<Vec<f32>> = vec![vec![0.0f32; n_ff]; batch_len];

        let mut qkv_batch: Vec<Vec<f32>> = if has_gdn {
            vec![vec![0.0f32; conv_channels]; batch_len]
        } else {
            Vec::new()
        };
        let mut z_batch: Vec<Vec<f32>> = if has_gdn {
            vec![vec![0.0f32; ssm_inner]; batch_len]
        } else {
            Vec::new()
        };
        let mut alpha_batch: Vec<Vec<f32>> = if has_gdn {
            vec![vec![0.0f32; num_v_heads]; batch_len]
        } else {
            Vec::new()
        };
        let mut beta_batch: Vec<Vec<f32>> = if has_gdn {
            vec![vec![0.0f32; num_v_heads]; batch_len]
        } else {
            Vec::new()
        };
        let mut gdn_out_batch: Vec<Vec<f32>> = if has_gdn {
            vec![vec![0.0f32; ssm_inner]; batch_len]
        } else {
            Vec::new()
        };

        let mut q_full_batch: Vec<Vec<f32>> = if has_fa {
            vec![vec![0.0f32; q_total * 2]; batch_len]
        } else {
            Vec::new()
        };
        let mut k_batch: Vec<Vec<f32>> = if has_fa {
            vec![vec![0.0f32; kv_total]; batch_len]
        } else {
            Vec::new()
        };
        let mut v_batch: Vec<Vec<f32>> = if has_fa {
            vec![vec![0.0f32; kv_total]; batch_len]
        } else {
            Vec::new()
        };
        let mut attn_ctx_batch: Vec<Vec<f32>> = if has_fa {
            vec![vec![0.0f32; q_total]; batch_len]
        } else {
            Vec::new()
        };

        // 1. Dequantize token embeddings for all B tokens.
        for (t, &tok) in tokens.iter().enumerate() {
            let tok_idx = tok as usize;
            let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            dequantize_row(self.token_embd.qtype, emb_row, &mut x_batch[t])?;
            if self.prism.is_token_embd_inverse() {
                self.prism.inverse_embedding_inplace(&mut x_batch[t])?;
            }
        }

        // Precompute/cache IMROPE cos/sin once per batch position (hoisted out of layer loop).
        if has_fa {
            let inv_freq = &self.inv_freq;
            let rope_sections = self.config.rope_sections;
            for t in 0..batch_len {
                self.rope_cache
                    .ensure_pos_with(pos0 + t, |p, cos_out, sin_out| {
                        fill_imrope_cos_sin(p, inv_freq, rope_sections, cos_out, sin_out);
                    });
            }
        }

        // 2. Run all layers with batched linear projections + sequential state updates.
        for l in 0..self.config.n_layers {
            match &self.layers[l] {
                BonsaiLayerWeights::GatedDeltaNet(layer) => {
                    let need_attn_rot = layer.attn_qkv.hadamard
                        || layer.attn_gate.hadamard
                        || layer.ssm_beta.hadamard
                        || layer.ssm_alpha.hadamard;
                    for t in 0..batch_len {
                        rms_norm_into(&x_batch[t], &layer.attn_norm, rms_eps, &mut normed_batch[t]);
                        if need_attn_rot {
                            self.prism.transform_activation_into(
                                &normed_batch[t],
                                &mut normed_rot_batch[t],
                            )?;
                        }
                    }

                    {
                        let norm_refs: Vec<&[f32]> =
                            normed_batch.iter().map(Vec::as_slice).collect();
                        let rot_refs: Vec<&[f32]> =
                            normed_rot_batch.iter().map(Vec::as_slice).collect();

                        let qkv_xs = if layer.attn_qkv.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };
                        let gate_xs = if layer.attn_gate.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };
                        let alpha_xs = if layer.ssm_alpha.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };
                        let beta_xs = if layer.ssm_beta.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };

                        let mut qkv_outs: Vec<&mut [f32]> =
                            qkv_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_qkv,
                            qkv_xs,
                            &mut qkv_outs,
                            isa,
                            num_threads,
                        )?;

                        let mut z_outs: Vec<&mut [f32]> =
                            z_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_gate,
                            gate_xs,
                            &mut z_outs,
                            isa,
                            num_threads,
                        )?;

                        let mut alpha_outs: Vec<&mut [f32]> =
                            alpha_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.ssm_alpha,
                            alpha_xs,
                            &mut alpha_outs,
                            isa,
                            num_threads,
                        )?;

                        let mut beta_outs: Vec<&mut [f32]> =
                            beta_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.ssm_beta,
                            beta_xs,
                            &mut beta_outs,
                            isa,
                            num_threads,
                        )?;
                    }

                    // Sequential causal conv1d + GDN recurrence + gated RMSNorm + Hadamard.
                    let gdn_state = self.kv_cache.gdn_state_mut(l)?;
                    let head_mat_len = head_k_dim * head_v_dim;
                    let cur_tap = conv_kernel - 1;
                    for t in 0..batch_len {
                        let conv = gdn_state.conv_mut();
                        let history_len = conv.history_len();
                        for ((dst, &cur_val), w_row) in self
                            .scratch
                            .conv_out
                            .iter_mut()
                            .zip(qkv_batch[t].iter())
                            .zip(layer.ssm_conv1d.chunks_exact(conv_kernel))
                        {
                            *dst = cur_val * w_row[cur_tap];
                        }
                        for tap in 0..history_len {
                            let lag = history_len - tap;
                            let hist = conv.history_lag(lag)?;
                            for ((dst, &h_val), w_row) in self
                                .scratch
                                .conv_out
                                .iter_mut()
                                .zip(hist.iter())
                                .zip(layer.ssm_conv1d.chunks_exact(conv_kernel))
                            {
                                *dst += h_val * w_row[tap];
                            }
                        }
                        conv.push(&qkv_batch[t])?;

                        for v in &mut self.scratch.conv_out {
                            *v = silu(*v);
                        }
                        {
                            let qk = &mut self.scratch.conv_out[..2 * key_dim_total];
                            for head in qk.chunks_exact_mut(head_k_dim) {
                                l2_norm_inplace(head, rms_eps);
                            }
                        }

                        let q_conv = &self.scratch.conv_out[..key_dim_total];
                        let k_conv = &self.scratch.conv_out[key_dim_total..2 * key_dim_total];
                        let v_conv = &self.scratch.conv_out[2 * key_dim_total..];
                        let state_all = gdn_state.state_slice_mut();
                        gdn_recurrent_step(
                            state_all,
                            q_conv,
                            k_conv,
                            v_conv,
                            &alpha_batch[t],
                            &beta_batch[t],
                            &layer.ssm_dt_bias,
                            &layer.ssm_a,
                            &mut self.scratch.gdn_out,
                            num_k_heads,
                            num_v_heads,
                            head_k_dim,
                            head_v_dim,
                            head_mat_len,
                            gdn_q_scale,
                            isa,
                            num_threads,
                        );

                        for vh in 0..num_v_heads {
                            let off = vh * head_v_dim;
                            let y_head = &mut self.scratch.gdn_out[off..off + head_v_dim];
                            let z_head = &z_batch[t][off..off + head_v_dim];
                            rms_norm_inplace(y_head, &layer.ssm_norm, rms_eps);
                            for (y, &z) in y_head.iter_mut().zip(z_head.iter()) {
                                *y *= silu(z);
                            }
                        }

                        if layer.ssm_out.hadamard {
                            if layer.ssm_out_gdn_v_grouped {
                                permute_gdn_v_tiled_to_grouped_into(
                                    &self.scratch.gdn_out,
                                    &mut gdn_out_batch[t],
                                    num_k_heads,
                                    num_v_heads,
                                    head_v_dim,
                                )?;
                                self.prism
                                    .transform_activation_inplace(&mut gdn_out_batch[t])?;
                            } else {
                                self.prism.transform_activation_into(
                                    &self.scratch.gdn_out,
                                    &mut gdn_out_batch[t],
                                )?;
                            }
                        } else {
                            gdn_out_batch[t].copy_from_slice(&self.scratch.gdn_out);
                        }
                    }

                    // Batched `ssm_out` projection + residual add.
                    {
                        let gdn_xs: Vec<&[f32]> = gdn_out_batch.iter().map(Vec::as_slice).collect();
                        let mut proj_outs: Vec<&mut [f32]> =
                            proj_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.ssm_out,
                            &gdn_xs,
                            &mut proj_outs,
                            isa,
                            num_threads,
                        )?;
                    }
                    for (x, p) in x_batch.iter_mut().zip(proj_batch.iter()) {
                        add_inplace(x, p);
                    }

                    // Batched FFN block.
                    run_ffn_block_batch(
                        self.gpu.as_ref(),
                        raw_file,
                        &self.prism,
                        &layer.post_attention_norm,
                        &layer.ffn_gate,
                        &layer.ffn_up,
                        &layer.ffn_down,
                        rms_eps,
                        isa,
                        num_threads,
                        &mut x_batch,
                        &mut normed_batch,
                        &mut normed_rot_batch,
                        &mut ffn_gate_batch,
                        &mut ffn_up_batch,
                        &mut proj_batch,
                    )?;
                }
                BonsaiLayerWeights::FullAttention(layer) => {
                    let need_attn_rot =
                        layer.attn_q.hadamard || layer.attn_k.hadamard || layer.attn_v.hadamard;
                    for t in 0..batch_len {
                        rms_norm_into(&x_batch[t], &layer.attn_norm, rms_eps, &mut normed_batch[t]);
                        if need_attn_rot {
                            self.prism.transform_activation_into(
                                &normed_batch[t],
                                &mut normed_rot_batch[t],
                            )?;
                        }
                    }

                    {
                        let norm_refs: Vec<&[f32]> =
                            normed_batch.iter().map(Vec::as_slice).collect();
                        let rot_refs: Vec<&[f32]> =
                            normed_rot_batch.iter().map(Vec::as_slice).collect();
                        let q_xs = if layer.attn_q.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };
                        let k_xs = if layer.attn_k.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };
                        let v_xs = if layer.attn_v.hadamard {
                            &rot_refs
                        } else {
                            &norm_refs
                        };

                        let mut q_outs: Vec<&mut [f32]> =
                            q_full_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_q,
                            q_xs,
                            &mut q_outs,
                            isa,
                            num_threads,
                        )?;

                        let mut k_outs: Vec<&mut [f32]> =
                            k_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_k,
                            k_xs,
                            &mut k_outs,
                            isa,
                            num_threads,
                        )?;

                        let mut v_outs: Vec<&mut [f32]> =
                            v_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_v,
                            v_xs,
                            &mut v_outs,
                            isa,
                            num_threads,
                        )?;
                    }

                    // Per-token Q/K norm, partial RoPE, KV append, causal GQA, sigmoid gate, Hadamard.
                    for t in 0..batch_len {
                        let pos = pos0 + t;
                        let (rope_cos, rope_sin) = if let Some(cached) = self.rope_cache.get(pos) {
                            cached
                        } else {
                            fill_imrope_cos_sin(
                                pos,
                                &self.inv_freq,
                                self.config.rope_sections,
                                &mut self.scratch.rope_cos,
                                &mut self.scratch.rope_sin,
                            );
                            (&self.scratch.rope_cos[..], &self.scratch.rope_sin[..])
                        };
                        for h in 0..n_head {
                            let full_off = h * head_dim_k * 2;
                            let dst_off = h * head_dim_k;
                            self.scratch.q[dst_off..dst_off + head_dim_k]
                                .copy_from_slice(&q_full_batch[t][full_off..full_off + head_dim_k]);
                            self.scratch.q_gate[dst_off..dst_off + head_dim_k].copy_from_slice(
                                &q_full_batch[t][full_off + head_dim_k..full_off + head_dim_k * 2],
                            );
                            let qh = &mut self.scratch.q[dst_off..dst_off + head_dim_k];
                            rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                            apply_rope_partial_neox_inplace(qh, rope_cos, rope_sin);
                        }
                        for kh in 0..n_head_kv {
                            let k_slice = &mut k_batch[t][kh * head_dim_k..(kh + 1) * head_dim_k];
                            rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                            apply_rope_partial_neox_inplace(k_slice, rope_cos, rope_sin);
                        }

                        self.kv_cache.append_kv(l, pos, &k_batch[t], &v_batch[t])?;
                        let valid_range = self.kv_cache.valid_range(l, pos + 1);
                        let kv_layer = self.kv_cache.attention_layer(l)?;

                        for h in 0..n_head {
                            let kv_h = h / gqa_group;
                            let q_head = &self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                            let out_head =
                                &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                            kv_layer.flash_attention_head(
                                valid_range.clone(),
                                kv_h,
                                q_head,
                                attn_scale,
                                None,
                                out_head,
                                &mut self.scratch.kv_head_scratch,
                                self.cpu_isa,
                            )?;
                        }

                        for (dst, &g) in self
                            .scratch
                            .attn_ctx
                            .iter_mut()
                            .zip(self.scratch.q_gate.iter())
                        {
                            *dst *= sigmoid(g);
                        }

                        if layer.attn_output.hadamard {
                            self.prism.transform_activation_into(
                                &self.scratch.attn_ctx,
                                &mut attn_ctx_batch[t],
                            )?;
                        } else {
                            attn_ctx_batch[t].copy_from_slice(&self.scratch.attn_ctx);
                        }
                    }

                    // Batched `attn_output` projection + residual add.
                    {
                        let o_xs: Vec<&[f32]> = attn_ctx_batch.iter().map(Vec::as_slice).collect();
                        let mut proj_outs: Vec<&mut [f32]> =
                            proj_batch.iter_mut().map(Vec::as_mut_slice).collect();
                        run_matvec_multi_token(
                            self.gpu.as_ref(),
                            raw_file,
                            &layer.attn_output,
                            &o_xs,
                            &mut proj_outs,
                            isa,
                            num_threads,
                        )?;
                    }
                    for (x, p) in x_batch.iter_mut().zip(proj_batch.iter()) {
                        add_inplace(x, p);
                    }

                    // Batched FFN block.
                    run_ffn_block_batch(
                        self.gpu.as_ref(),
                        raw_file,
                        &self.prism,
                        &layer.post_attention_norm,
                        &layer.ffn_gate,
                        &layer.ffn_up,
                        &layer.ffn_down,
                        rms_eps,
                        isa,
                        num_threads,
                        &mut x_batch,
                        &mut normed_batch,
                        &mut normed_rot_batch,
                        &mut ffn_gate_batch,
                        &mut ffn_up_batch,
                        &mut proj_batch,
                    )?;
                }
            }
        }

        // 3. Final RMSNorm + LM head ONLY for the last token in the chunk.
        if compute_last_logits {
            self.scratch.x.copy_from_slice(&x_batch[batch_len - 1]);
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            if !self.scratch.normed.iter().all(|v| v.is_finite()) {
                self.scratch.logits.fill(f32::NAN);
                return Ok(());
            }
            let lm_in = if self.output_weight.hadamard {
                self.prism.transform_activation_into(
                    &self.scratch.normed,
                    &mut self.scratch.normed_rot,
                )?;
                &self.scratch.normed_rot[..]
            } else {
                &self.scratch.normed[..]
            };
            run_matvec(
                self.gpu.as_ref(),
                raw_file,
                &self.output_weight,
                lm_in,
                &mut self.scratch.logits,
                isa,
                num_threads,
            )?;
        }

        Ok(())
    }

    /// Prefill a slice of prompt tokens starting at `start_pos`, automatically
    /// micro-batching chunks of up to `16` tokens on Metal single-CB or up to
    /// `8` tokens on CPU / legacy paths.
    #[cfg(test)]
    fn forward_prefill_tokens(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        self.forward_prefill_tokens_cancellable(tokens, start_pos, compute_last_logits, None)
    }

    fn forward_prefill_tokens_cancellable(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        let end_pos = start_pos
            .checked_add(tokens.len())
            .ok_or_else(|| anyhow::anyhow!("prefill position overflow"))?;
        ensure!(
            end_pos <= self.config.max_context,
            "prefill end position {end_pos} exceeds engine max_context {}",
            self.config.max_context
        );
        for &tok in tokens {
            ensure!(
                (tok as usize) < self.config.vocab_size,
                "token_id {tok} out of range for vocab_size {}",
                self.config.vocab_size
            );
        }

        let mut use_metal_single_cb = self.uses_metal_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some();
        let chunk_size = if use_metal_single_cb {
            METAL_PREFILL_BATCH_SIZE
        } else {
            CPU_PREFILL_BATCH_SIZE
        };

        let mut offset = 0usize;
        while offset < tokens.len() {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                self.reset_kv();
                return Err(super::native_server::NativeInferenceError::Cancelled(
                    "request cancelled during prompt prefill".to_string(),
                )
                .into());
            }
            let end = (offset + chunk_size).min(tokens.len());
            let chunk = &tokens[offset..end];
            let is_last_chunk = end == tokens.len();
            let want_logits = compute_last_logits && is_last_chunk;
            if use_metal_single_cb {
                match self.forward_prefill_chunk_metal_single_cb(
                    chunk,
                    start_pos + offset,
                    want_logits,
                ) {
                    Ok(()) => {}
                    Err(err) => {
                        if let Some(gpu) = &self.gpu {
                            gpu.latch_runtime_fallback();
                        }
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                        self.has_gpu_eligible_projection = false;
                        self.metal_decode = None;
                        use_metal_single_cb = false;
                        tracing::warn!(
                            start_pos = start_pos + offset,
                            error = %err,
                            "NativeBonsaiEngine single-CB Metal prefill failed; latching CPU SIMD fallback"
                        );
                        if start_pos + offset > 0 {
                            return Err(err);
                        }
                        self.forward_prefill_chunk_cpu(chunk, start_pos + offset, want_logits)?;
                    }
                }
            } else {
                self.forward_prefill_chunk_cpu(chunk, start_pos + offset, want_logits)?;
            }
            self.last_prefill_batches_executed += 1;
            #[cfg(test)]
            if let Some(ref mut hook) = self.on_prefill_batch_complete {
                hook(self.last_prefill_batches_executed);
            }
            offset = end;
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            self.reset_kv();
            return Err(super::native_server::NativeInferenceError::Cancelled(
                "request cancelled during prompt prefill".to_string(),
            )
            .into());
        }
        Ok(())
    }

    fn capture_prefix_checkpoint_state(
        &self,
        prompt_ids: &[u32],
    ) -> Result<BonsaiPrefixCheckpoint> {
        let token_hash = KvPrefixCheckpoint::hash_token_ids(prompt_ids);
        if let Some(md) = &self.metal_decode {
            Ok(BonsaiPrefixCheckpoint::Metal(
                md.capture_gdn_checkpoint(token_hash)?,
            ))
        } else {
            Ok(BonsaiPrefixCheckpoint::Cpu(
                self.kv_cache
                    .capture_prefix_checkpoint_with_hash(token_hash),
            ))
        }
    }

    fn restore_prefix_checkpoint_state(
        &mut self,
        state: &BonsaiPrefixCheckpoint,
        tokens: &[u32],
    ) -> Result<()> {
        let expected_hash = KvPrefixCheckpoint::hash_token_ids(tokens);
        match (state, &mut self.metal_decode) {
            (BonsaiPrefixCheckpoint::Metal(mckpt), Some(md)) => {
                ensure!(
                    mckpt.token_hash == expected_hash && mckpt.seq_len == tokens.len(),
                    "Metal prefix checkpoint fingerprint or length mismatch"
                );
                md.restore_gdn_checkpoint(mckpt)
            }
            (BonsaiPrefixCheckpoint::Cpu(cckpt), None) => {
                ensure!(
                    cckpt.token_hash() == expected_hash,
                    "CPU prefix checkpoint fingerprint mismatch"
                );
                if self.config.num_full_attention_layers() > 0 {
                    ensure!(
                        cckpt.seq_len() == tokens.len(),
                        "CPU prefix checkpoint seq_len {} != token count {}",
                        cckpt.seq_len(),
                        tokens.len()
                    );
                }
                self.kv_cache.restore_prefix_checkpoint(cckpt)
            }
            _ => bail!("prefix checkpoint backend mismatch"),
        }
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
        mut on_token: F,
    ) -> Result<NativeGenResult>
    where
        F: FnMut(&str) -> bool,
    {
        let (stream_res, _, _) =
            self.generate_streaming_internal(prompt, opts, &mut on_token, false)?;
        Ok(NativeGenResult {
            text: stream_res.text,
            token_ids: stream_res.token_ids,
            prompt_tokens: stream_res.prompt_tokens,
            prefill_ms: stream_res.prefill_ms,
            decode_ms: stream_res.decode_ms,
            prompt_tps: stream_res.prompt_tps,
            decode_tps: stream_res.decode_tps,
            engine_kind: EngineKind::InProcessRust,
            cpu_isa: self.cpu_isa,
            kv_stats: stream_res.kv_stats,
        })
    }

    fn generate_streaming_internal(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: &mut dyn FnMut(&str) -> bool,
        enable_prefix_reuse: bool,
    ) -> Result<(NativeStreamResult, bool, usize)> {
        self.generate_streaming_internal_cancellable(
            prompt,
            opts,
            on_token,
            enable_prefix_reuse,
            None,
            None,
        )
    }

    #[allow(clippy::type_complexity)]
    fn generate_streaming_internal_cancellable(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: &mut dyn FnMut(&str) -> bool,
        enable_prefix_reuse: bool,
        mut logit_mask: Option<&mut dyn FnMut(&mut [f32], Option<u32>)>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<(NativeStreamResult, bool, usize)> {
        let (prompt_ids, new_token_cache) = if enable_prefix_reuse {
            let prev = if !self.prefix_cache.cached_tokens.is_empty()
                && !self.prefix_cache.token_cache.prompt_text.is_empty()
            {
                Some((
                    &self.prefix_cache.token_cache,
                    self.prefix_cache.cached_tokens.as_slice(),
                ))
            } else {
                None
            };
            let (ids, state, _) = self.tokenizer.encode_incremental(prompt, prev);
            (ids, Some(state))
        } else {
            (self.tokenizer.encode(prompt), None)
        };
        ensure!(!prompt_ids.is_empty(), "prompt encoded to zero tokens");
        ensure!(
            prompt_ids.len() <= self.config.max_context,
            "prompt length {} exceeds engine max_context {}",
            prompt_ids.len(),
            self.config.max_context
        );

        let prompt_tokens = prompt_ids.len();
        let mut rng = SplitMix64::new(opts.seed);

        let prefill_start = Instant::now();
        let reuse_len = if !enable_prefix_reuse {
            self.reset_kv();
            0
        } else {
            let live_len = self.prefix_cache.cached_tokens.len();
            if live_len > 0
                && live_len <= prompt_tokens
                && prompt_ids[..live_len] == self.prefix_cache.cached_tokens[..]
                && (live_len < prompt_tokens || self.prefix_cache.last_logits_valid)
            {
                // Exact-length continuation (0 extra RAM, 0 state copy!).
                live_len
            } else if let Some(ckpt) = self.prefix_cache.checkpoint.take() {
                let ckpt_len = ckpt.tokens.len();
                let restored = ckpt_len > 0
                    && ckpt_len <= prompt_tokens
                    && prompt_ids[..ckpt_len] == ckpt.tokens[..]
                    && self
                        .restore_prefix_checkpoint_state(&ckpt.state, &ckpt.tokens)
                        .is_ok();
                if restored {
                    self.prefix_cache.cached_tokens = ckpt.tokens.clone();
                    if ckpt_len == prompt_tokens {
                        self.scratch.logits.copy_from_slice(&ckpt.logits);
                        self.prefix_cache.last_logits_valid = true;
                    } else {
                        self.prefix_cache.last_logits_valid = false;
                    }
                    self.prefix_cache.checkpoint = Some(ckpt);
                    ckpt_len
                } else {
                    self.reset_kv();
                    0
                }
            } else {
                self.reset_kv();
                0
            }
        };

        let assistant_boundary_len = if enable_prefix_reuse {
            [
                BONSAI_CLOSED_EMPTY_THINK_SUFFIX,
                "<think></think>",
                "<think>\n",
                "<think>",
            ]
            .iter()
            .find_map(|sfx| {
                let base = prompt.strip_suffix(sfx)?;
                if !base.ends_with("<|im_start|>assistant\n") {
                    return None;
                }
                let base_ids = self.tokenizer.encode(base);
                if !base_ids.is_empty()
                    && base_ids.len() < prompt_ids.len()
                    && prompt_ids.starts_with(&base_ids)
                {
                    Some(base_ids.len())
                } else {
                    None
                }
            })
            .unwrap_or(prompt_tokens)
        } else {
            prompt_tokens
        };

        self.last_prefill_batches_executed = 0;
        if enable_prefix_reuse
            && assistant_boundary_len < prompt_tokens
            && reuse_len <= assistant_boundary_len
        {
            // Capture the single GDN+KV prefix checkpoint right at `<|im_start|>assistant\n`
            // BEFORE prefilling `<think>...` so subsequent multi-turn chats and tool turns
            // (whose rendered history appends the assistant reply immediately after
            // `<|im_start|>assistant\n`) achieve warm prefix reuse instead of `kv_rollback_reset`.
            let head_suffix = &prompt_ids[reuse_len..assistant_boundary_len];
            if !head_suffix.is_empty() {
                if let Err(err) =
                    self.forward_prefill_tokens_cancellable(head_suffix, reuse_len, true, cancel)
                {
                    self.reset_kv();
                    return Err(err);
                }
                self.prefix_cache
                    .cached_tokens
                    .extend_from_slice(head_suffix);
                self.prefix_cache.last_logits_valid = true;
            }
            let base_slice = &prompt_ids[..assistant_boundary_len];
            let already_checkpointed = self
                .prefix_cache
                .checkpoint
                .as_ref()
                .is_some_and(|c| c.tokens.as_slice() == base_slice);
            if !already_checkpointed {
                if let Ok(state) = self.capture_prefix_checkpoint_state(base_slice) {
                    self.prefix_cache.checkpoint = Some(SavedPrefixCheckpoint {
                        tokens: base_slice.to_vec(),
                        logits: self.scratch.logits.clone(),
                        state,
                    });
                }
            }
            let think_tail = &prompt_ids[assistant_boundary_len..];
            if let Err(err) = self.forward_prefill_tokens_cancellable(
                think_tail,
                assistant_boundary_len,
                true,
                cancel,
            ) {
                self.reset_kv();
                return Err(err);
            }
            self.prefix_cache
                .cached_tokens
                .extend_from_slice(think_tail);
            self.prefix_cache.last_logits_valid = true;
            if let Some(state) = new_token_cache {
                self.prefix_cache.token_cache = state;
            }
        } else {
            let suffix = &prompt_ids[reuse_len..];
            if suffix.is_empty() {
                if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                    self.reset_kv();
                    return Err(super::native_server::NativeInferenceError::Cancelled(
                        "request cancelled during prompt prefill".to_string(),
                    )
                    .into());
                }
            } else {
                if let Err(err) =
                    self.forward_prefill_tokens_cancellable(suffix, reuse_len, true, cancel)
                {
                    self.reset_kv();
                    return Err(err);
                }
                if enable_prefix_reuse {
                    self.prefix_cache.cached_tokens.extend_from_slice(suffix);
                    self.prefix_cache.last_logits_valid = true;
                }
            }
            if let Some(state) = new_token_cache {
                self.prefix_cache.token_cache = state;
            }

            if enable_prefix_reuse && assistant_boundary_len == prompt_tokens {
                // Capture at most 1 bounded prompt-end checkpoint (~151 MiB on 27B),
                // skipping redundant recapture if the existing checkpoint already
                // matches `prompt_ids`.
                let already_checkpointed = self
                    .prefix_cache
                    .checkpoint
                    .as_ref()
                    .is_some_and(|c| c.tokens == prompt_ids);
                if !already_checkpointed {
                    if let Ok(state) = self.capture_prefix_checkpoint_state(&prompt_ids) {
                        self.prefix_cache.checkpoint = Some(SavedPrefixCheckpoint {
                            tokens: prompt_ids.clone(),
                            logits: self.scratch.logits.clone(),
                            state,
                        });
                    }
                }
            }
        }

        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prefilled_tokens = prompt_tokens.saturating_sub(reuse_len);
        let prompt_tps = if prefilled_tokens > 0 && prefill_ms > 0.0 {
            (prefilled_tokens as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(opts.max_tokens);
        if opts.max_tokens == 0 {
            let kv_stats = self.kv_stats();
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
                reuse_len,
            ));
        }

        let is_stop_token = |id: u32, tok: &GgufTokenizer, extra: &[u32]| -> bool {
            tok.is_eog(id) || extra.contains(&id)
        };

        if let Some(mask) = logit_mask.as_deref_mut() {
            mask(&mut self.scratch.logits, None);
            self.prefix_cache.last_logits_valid = false;
        }
        let mut next_tok = sample_logits_with_scratch(
            &self.scratch.logits,
            opts.temperature,
            opts.top_k,
            opts.top_p,
            &mut rng,
            &mut self.scratch.sampling,
        );
        if is_non_finite_logits_halt(next_tok) {
            let vocab_size = self.scratch.logits.len();
            self.reset_kv();
            return Err(non_finite_logits_fault(0, vocab_size));
        }
        if logit_mask.is_none() && is_stop_token(next_tok, &self.tokenizer, &opts.stop_token_ids) {
            let eog_logit = self
                .scratch
                .logits
                .get(next_tok as usize)
                .copied()
                .unwrap_or(f32::INFINITY);
            if eog_logit.is_finite()
                && should_recover_step0_immediate_eog(&self.scratch.logits, next_tok, |id| {
                    is_stop_token(id, &self.tokenizer, &opts.stop_token_ids)
                })
            {
                for (idx, slot) in self.scratch.logits.iter_mut().enumerate() {
                    if is_stop_token(idx as u32, &self.tokenizer, &opts.stop_token_ids) {
                        *slot = f32::NEG_INFINITY;
                    }
                }
                self.prefix_cache.last_logits_valid = false;
                next_tok = sample_logits_with_scratch(
                    &self.scratch.logits,
                    opts.temperature,
                    opts.top_k,
                    opts.top_p,
                    &mut rng,
                    &mut self.scratch.sampling,
                );
                if is_non_finite_logits_halt(next_tok) {
                    let vocab_size = self.scratch.logits.len();
                    self.reset_kv();
                    return Err(non_finite_logits_fault(0, vocab_size));
                }
            }
        }
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(opts.max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut callback_stopped = false;
        let mut hit_eog = false;

        const BONSAI_DEFAULT_REASONING_BUDGET_TOKENS: usize = 320;
        let allow_reasoning_budget = !opts.include_special_tokens && opts.max_tokens > 0;
        let early_gate_active =
            allow_reasoning_budget && logit_mask.is_none() && opts.temperature <= 0.2;
        let reasoning_hard_budget = self
            .max_reasoning_tokens_override
            .unwrap_or(BONSAI_DEFAULT_REASONING_BUDGET_TOKENS);
        let reasoning_soft_budget =
            reasoning_hard_budget.saturating_sub((reasoning_hard_budget / 8).min(32));
        let prompt_preopened_think = allow_reasoning_budget
            && prompt.trim_end().ends_with("<think>")
            && !prompt.trim_end().ends_with("</think>");
        let mut in_thinking = prompt_preopened_think;
        let mut reasoning_tokens_used = 0usize;
        let mut visible_tokens_used = 0usize;
        let mut reasoning_budget_forced_close = false;
        let mut early_answer_terminated = false;
        let mut length_stop_budget: Option<&'static str> = Some("visible_max_tokens");

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        'decode_loop: while visible_tokens_used < opts.max_tokens {
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                callback_stopped = true;
                length_stop_budget = None;
                break;
            }
            if is_stop_token(next_tok, &self.tokenizer, &opts.stop_token_ids) {
                if early_gate_active && !in_thinking {
                    if let super::native_server::VisibleEarlyAnswerAction::Terminate {
                        truncate_to_bytes,
                    } = super::native_server::inspect_visible_early_answer_gate(
                        &decoded_bytes,
                        prompt_preopened_think,
                        true,
                    ) {
                        decoded_bytes.truncate(truncate_to_bytes);
                        emitted_bytes = emitted_bytes.min(decoded_bytes.len());
                        early_answer_terminated = true;
                    }
                }
                hit_eog = true;
                length_stop_budget = None;
                break;
            }
            generated_ids.push(next_tok);
            let tok_str = self
                .tokenizer
                .tokens
                .get(next_tok as usize)
                .map(String::as_str)
                .unwrap_or("");
            if allow_reasoning_budget {
                if tok_str == "<think>" {
                    in_thinking = true;
                    reasoning_tokens_used += 1;
                } else if tok_str == "</think>" {
                    in_thinking = false;
                    reasoning_tokens_used += 1;
                } else if in_thinking {
                    reasoning_tokens_used += 1;
                } else {
                    visible_tokens_used += 1;
                }
            } else {
                visible_tokens_used += 1;
            }
            let include_special = opts.include_special_tokens
                || is_bonsai_wire_special_token(&self.tokenizer, next_tok);
            self.tokenizer
                .decode_token_bytes(next_tok, include_special, &mut decoded_bytes);
            let mut safe_emit_end = decoded_bytes.len();
            if early_gate_active && !in_thinking {
                match super::native_server::inspect_visible_early_answer_gate(
                    &decoded_bytes,
                    prompt_preopened_think,
                    false,
                ) {
                    super::native_server::VisibleEarlyAnswerAction::Terminate {
                        truncate_to_bytes,
                    } => {
                        decoded_bytes.truncate(truncate_to_bytes);
                        emitted_bytes = emitted_bytes.min(decoded_bytes.len());
                        early_answer_terminated = true;
                        hit_eog = true;
                        length_stop_budget = None;
                        break;
                    }
                    super::native_server::VisibleEarlyAnswerAction::Continue {
                        safe_emit_bytes,
                    } => {
                        safe_emit_end = safe_emit_bytes;
                    }
                }
            }
            if !emit_utf8_chunks(
                &decoded_bytes[..safe_emit_end],
                &mut emitted_bytes,
                false,
                on_token,
            ) {
                callback_stopped = true;
                length_stop_budget = None;
                break;
            }
            if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                callback_stopped = true;
                length_stop_budget = None;
                break;
            }
            if !in_thinking && visible_tokens_used >= opts.max_tokens {
                length_stop_budget = Some("visible_max_tokens");
                break;
            }
            if pos >= self.config.max_context {
                length_stop_budget = Some("context_window");
                break;
            }
            let clean_thought_boundary = decoded_bytes
                .last()
                .is_some_and(|&b| matches!(b, b'\n' | b'.' | b'!' | b'?'));
            let rumination_close = early_gate_active
                && in_thinking
                && super::native_server::should_early_close_reasoning_rumination(
                    &decoded_bytes,
                    prompt_preopened_think,
                    reasoning_tokens_used,
                );
            let should_force_close = allow_reasoning_budget
                && in_thinking
                && (reasoning_tokens_used >= reasoning_hard_budget
                    || rumination_close
                    || (reasoning_hard_budget > 0
                        && reasoning_tokens_used >= reasoning_soft_budget
                        && clean_thought_boundary));
            if should_force_close && logit_mask.is_some() {
                length_stop_budget = Some("max_total_tokens");
                break;
            }
            if let Err(err) = self.forward_step(next_tok, pos, true) {
                if enable_prefix_reuse {
                    self.reset_kv();
                }
                return Err(err);
            }
            if enable_prefix_reuse {
                self.prefix_cache.cached_tokens.push(next_tok);
                self.prefix_cache.last_logits_valid = true;
            }
            decode_steps += 1;
            pos += 1;

            if should_force_close {
                let close_segs: &[&str] = if decoded_bytes.last() == Some(&b'\n') {
                    &["</think>", "\n"]
                } else {
                    &["\n", "</think>", "\n"]
                };
                let close_ids = super::native_server::encode_exact_reasoning_close_sequence(
                    &self.tokenizer,
                    close_segs,
                );
                if close_ids.is_empty() {
                    length_stop_budget = Some("max_total_tokens");
                    break;
                }
                if pos.saturating_add(close_ids.len()) > self.config.max_context {
                    length_stop_budget = Some("context_window");
                    break;
                }
                for ctok in close_ids {
                    generated_ids.push(ctok);
                    reasoning_tokens_used += 1;
                    let c_special = opts.include_special_tokens
                        || is_bonsai_wire_special_token(&self.tokenizer, ctok);
                    self.tokenizer
                        .decode_token_bytes(ctok, c_special, &mut decoded_bytes);
                    if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, on_token) {
                        callback_stopped = true;
                        length_stop_budget = None;
                        break 'decode_loop;
                    }
                    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                        callback_stopped = true;
                        length_stop_budget = None;
                        break 'decode_loop;
                    }
                    if let Err(err) = self.forward_step(ctok, pos, true) {
                        if enable_prefix_reuse {
                            self.reset_kv();
                        }
                        return Err(err);
                    }
                    if enable_prefix_reuse {
                        self.prefix_cache.cached_tokens.push(ctok);
                        self.prefix_cache.last_logits_valid = true;
                    }
                    decode_steps += 1;
                    pos += 1;
                }
                in_thinking = false;
                reasoning_budget_forced_close = true;
                if pos >= self.config.max_context {
                    length_stop_budget = Some("context_window");
                    break;
                }
            }

            if let Some(mask) = logit_mask.as_deref_mut() {
                mask(&mut self.scratch.logits, Some(next_tok));
                self.prefix_cache.last_logits_valid = false;
            }
            next_tok = sample_logits_with_scratch(
                &self.scratch.logits,
                opts.temperature,
                opts.top_k,
                opts.top_p,
                &mut rng,
                &mut self.scratch.sampling,
            );
            if is_non_finite_logits_halt(next_tok) {
                let vocab_size = self.scratch.logits.len();
                self.reset_kv();
                return Err(non_finite_logits_fault(decode_steps, vocab_size));
            }
        }

        let is_len_stop = !callback_stopped && !hit_eog;
        self.last_reasoning_telemetry = Some(super::native_server::NativeReasoningTelemetry {
            reasoning_tokens: reasoning_tokens_used,
            visible_completion_tokens: visible_tokens_used,
            reasoning_budget_forced_close,
            length_stop_budget: is_len_stop.then_some(length_stop_budget).flatten(),
            reasoning_token_budget: allow_reasoning_budget.then_some(reasoning_hard_budget),
            visible_token_budget: opts.max_tokens,
            early_answer_terminated,
        });

        if !callback_stopped && emitted_bytes < decoded_bytes.len() {
            let _ = emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, on_token);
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
        let kv_stats = self.kv_stats();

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
            reuse_len,
        ))
    }
}

/// Maximum completion token budget (`max_tokens <= 128`) below or at which
/// Qwen3 / Qwen3.5 / Ternary-Bonsai closes the assistant `<think>` block
/// immediately (`<think>\n\n</think>\n\n`) when `enable_thinking` is unspecified,
/// so short-budget requests emit direct answers rather than exhausting all tokens
/// inside an unclosed `<think>` block.
pub const BONSAI_SHORT_BUDGET_MAX_TOKENS: usize = 128;

/// Canonical closed-empty-thinking suffix appended after `<|im_start|>assistant\n`
/// for Qwen3 / Qwen3.5 / Ternary-Bonsai when thinking is suppressed.
pub const BONSAI_CLOSED_EMPTY_THINK_SUFFIX: &str = "<think>\n\n</think>\n\n";

/// Returns `true` when Qwen3 / Qwen3.5 / Ternary-Bonsai thinking should be suppressed
/// via [`BONSAI_CLOSED_EMPTY_THINK_SUFFIX`] (`enable_thinking == Some(false)` or
/// `enable_thinking.is_none() && max_tokens <= 128`).
#[inline]
pub fn should_suppress_bonsai_thinking(enable_thinking: Option<bool>, max_tokens: usize) -> bool {
    enable_thinking == Some(false)
        || (enable_thinking.is_none() && max_tokens <= BONSAI_SHORT_BUDGET_MAX_TOKENS)
}

/// Format a `qwen35` / Ternary-Bonsai ChatML prompt, prefilling the assistant turn
/// with closed empty thinking (`<think>\n\n</think>\n\n`) whenever
/// [`should_suppress_bonsai_thinking`] holds.
pub fn format_bonsai_chat_prompt(
    messages: &[NativeChatMessage],
    tools: Option<&serde_json::Value>,
    enable_thinking: Option<bool>,
    max_tokens: usize,
) -> String {
    let mut prompt = format_chat_prompt_for_arch("qwen35", messages, tools);
    if should_suppress_bonsai_thinking(enable_thinking, max_tokens)
        && prompt.ends_with("<|im_start|>assistant\n")
    {
        prompt.push_str(BONSAI_CLOSED_EMPTY_THINK_SUFFIX);
    }
    prompt
}

/// Maximum step-0 EOG logit advantage (`eog_logit - max_non_eog`) eligible for
/// single-step immediate-EOG suppression in [`NativeBonsaiEngine`].
pub(crate) const STEP0_EOG_RECOVERY_MAX_MARGIN: f32 = 2.5;

/// Fail-closed step-0 immediate-EOG recovery predicate: returns `true` iff
/// 1. `finite_non_eog >= 2` finite non-stop tokens exist,
/// 2. `(max_non_eog - min_non_eog) > 1e-4` (non-flat, non-zeroed, non-corrupted distribution), AND
/// 3. `eog_logit.is_finite() && (eog_logit - max_non_eog) <= STEP0_EOG_RECOVERY_MAX_MARGIN`.
pub(crate) fn should_recover_step0_immediate_eog(
    logits: &[f32],
    sampled_eog: u32,
    is_stop: impl Fn(u32) -> bool,
) -> bool {
    let eog_logit = logits
        .get(sampled_eog as usize)
        .copied()
        .unwrap_or(f32::INFINITY);
    if !eog_logit.is_finite() {
        return false;
    }
    let mut min_non_eog = f32::INFINITY;
    let mut max_non_eog = f32::NEG_INFINITY;
    let mut finite_non_eog = 0usize;
    for (idx, &val) in logits.iter().enumerate() {
        let tid = idx as u32;
        if !val.is_finite() || is_stop(tid) {
            continue;
        }
        finite_non_eog += 1;
        if val < min_non_eog {
            min_non_eog = val;
        }
        if val > max_non_eog {
            max_non_eog = val;
        }
    }
    finite_non_eog >= 2
        && (max_non_eog - min_non_eog) > 1e-4
        && (eog_logit - max_non_eog) <= STEP0_EOG_RECOVERY_MAX_MARGIN
}

#[inline]
fn is_bonsai_wire_special_token(tok: &GgufTokenizer, id: u32) -> bool {
    tok.tokens.get(id as usize).is_some_and(|s| {
        matches!(
            s.as_str(),
            "<think>" | "</think>" | "<tool_call>" | "</tool_call>"
        )
    })
}

impl NativeCausalModel for NativeBonsaiEngine {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn model_sha256(&self) -> Option<String> {
        Some(self.gguf.sha256_hex())
    }

    fn architecture(&self) -> &str {
        &self.config.architecture
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    fn compute_backend(&self) -> ComputeBackendKind {
        NativeBonsaiEngine::compute_backend(self)
    }

    fn cuda_device_ordinal(&self) -> Option<u32> {
        if NativeBonsaiEngine::compute_backend(self) == ComputeBackendKind::NvidiaCuda {
            self.gpu
                .as_ref()
                .and_then(GpuComputeExecutor::cuda_device_ordinal)
        } else {
            None
        }
    }

    fn cuda_device_name(&self) -> Option<String> {
        if NativeBonsaiEngine::compute_backend(self) == ComputeBackendKind::NvidiaCuda {
            self.gpu
                .as_ref()
                .and_then(|g| g.cuda_device_name().map(str::to_string))
        } else {
            None
        }
    }

    fn max_context(&self) -> usize {
        self.config.max_context
    }

    fn tokenizer(&self) -> Option<&GgufTokenizer> {
        Some(&self.tokenizer)
    }

    fn set_max_reasoning_tokens(&mut self, max_reasoning_tokens: Option<usize>) {
        self.max_reasoning_tokens_override = max_reasoning_tokens;
    }

    fn take_last_reasoning_telemetry(
        &mut self,
    ) -> Option<super::native_server::NativeReasoningTelemetry> {
        self.last_reasoning_telemetry.take()
    }

    fn geometry_fit_by_kv_mode(&self) -> Option<super::native_server::KvModeGeometryFit> {
        let native_ctx = self.config.context_length_train.filter(|&c| c > 0)?;
        Some(
            super::native_server::compute_layer_specs_geometry_fit_by_kv_mode(
                self.kv_cache.layer_specs(),
                self.gguf.file_len() as u64,
                native_ctx,
                &super::hardware_probe::probe_hardware(),
            ),
        )
    }

    fn measured_max_context(&self) -> Option<usize> {
        self.config
            .context_length_train
            .map(|_| self.config.max_context)
    }

    fn kv_stats(&self) -> KvCacheStats {
        NativeBonsaiEngine::kv_stats(self)
    }

    #[allow(clippy::too_many_arguments)]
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
        let (res, _, _) = self.generate_streaming_internal(prompt, &opts, on_piece, false)?;
        Ok(res)
    }

    fn supports_prefix_cache(&self) -> bool {
        true
    }

    fn cached_prefix_len(&self) -> usize {
        self.prefix_cache.cached_tokens.len()
    }

    #[allow(clippy::too_many_arguments)]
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
        let (res, _, reused) = self.generate_streaming_internal(prompt, &opts, on_piece, true)?;
        Ok((res, reused))
    }

    fn reset_kv(&mut self) {
        NativeBonsaiEngine::reset_kv(self);
    }

    fn supports_native_prefill_cancellation(&self) -> bool {
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_cancellable(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        reuse_prefix: bool,
        cancel: &std::sync::atomic::AtomicBool,
        grammar_mask: Option<&mut super::native_server::FunctionGemmaCallGrammarMask>,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        if grammar_mask.is_some() {
            return Err(
                super::native_server::NativeInferenceError::GrammarMaskFailed(
                    super::native_server::GrammarMaskError::UnsupportedModel {
                        model_id: self.model_id().to_string(),
                        architecture: self.architecture().to_string(),
                    },
                )
                .into(),
            );
        }
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let mut wrapped_on_piece = |piece: &str| {
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            on_piece(piece)
        };
        let outcome = self.generate_streaming_internal_cancellable(
            prompt,
            &opts,
            &mut wrapped_on_piece,
            reuse_prefix,
            None,
            Some(cancel),
        );
        let (res, _, reused) = outcome?;
        Ok((res, reused))
    }
}

// ============================================================================
// Single-CB Metal Encoding Helpers (Prism Hadamard + SwiGLU FFN)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn encode_metal_optional_hadamard_inputs<'a>(
    batch: &mut MetalBatchEncoder<'_>,
    prism: &PrismHadamardRuntime,
    hadamard_signs: &HashMap<usize, MetalBuffer>,
    norm_buf: &'a MetalBuffer,
    norm_rot_buf: &'a MetalBuffer,
    dim: usize,
    batch_size: usize,
    any_rot: bool,
    all_rot: bool,
) -> Result<(&'a MetalBuffer, &'a MetalBuffer)> {
    if !prism.enabled || !any_rot {
        return Ok((norm_buf, norm_buf));
    }
    let signs = if prism.explicit_signs {
        let sb = hadamard_signs.get(&dim).ok_or_else(|| {
            anyhow::anyhow!("missing Metal Prism Hadamard sign buffer for width {dim}")
        })?;
        Some((sb, 0usize))
    } else {
        None
    };
    let stride_bytes = dim * std::mem::size_of::<f32>();
    if all_rot {
        for t in 0..batch_size {
            batch.encode_prism_hadamard_inplace(
                norm_buf,
                t * stride_bytes,
                signs,
                dim,
                prism.block_size,
            )?;
        }
        batch.memory_barrier()?;
        Ok((norm_buf, norm_buf))
    } else {
        batch.encode_vec_copy(norm_rot_buf, 0, norm_buf, 0, batch_size * dim)?;
        batch.memory_barrier()?;
        for t in 0..batch_size {
            batch.encode_prism_hadamard_inplace(
                norm_rot_buf,
                t * stride_bytes,
                signs,
                dim,
                prism.block_size,
            )?;
        }
        batch.memory_barrier()?;
        Ok((norm_buf, norm_rot_buf))
    }
}

fn encode_metal_hadamard_batch_inplace(
    batch: &mut MetalBatchEncoder<'_>,
    prism: &PrismHadamardRuntime,
    hadamard_signs: &HashMap<usize, MetalBuffer>,
    buf: &MetalBuffer,
    dim: usize,
    batch_size: usize,
) -> Result<()> {
    if !prism.enabled {
        return Ok(());
    }
    let signs = if prism.explicit_signs {
        let sb = hadamard_signs.get(&dim).ok_or_else(|| {
            anyhow::anyhow!("missing Metal Prism Hadamard sign buffer for width {dim}")
        })?;
        Some((sb, 0usize))
    } else {
        None
    };
    let stride_bytes = dim * std::mem::size_of::<f32>();
    for t in 0..batch_size {
        batch.encode_prism_hadamard_inplace(buf, t * stride_bytes, signs, dim, prism.block_size)?;
    }
    batch.memory_barrier()
}

#[allow(clippy::too_many_arguments)]
fn encode_metal_ffn_single_token(
    batch: &mut MetalBatchEncoder<'_>,
    weight_region: &MetalWeightRegion,
    prism: &PrismHadamardRuntime,
    hadamard_signs: &HashMap<usize, MetalBuffer>,
    post_attn_norm_ref: DenseTensorRef,
    ffn_gate: &MatrixRef,
    ffn_up: &MatrixRef,
    ffn_down: &MatrixRef,
    x: &MetalBuffer,
    norm: &MetalBuffer,
    norm_rot: &MetalBuffer,
    gate_buf: &MetalBuffer,
    up_buf: &MetalBuffer,
    hidden_buf: &MetalBuffer,
    proj_buf: &MetalBuffer,
    n_embd: usize,
    n_ff: usize,
    rms_eps: f32,
) -> Result<()> {
    batch.encode_rmsnorm_region(
        x,
        0,
        weight_region,
        post_attn_norm_ref.byte_offset,
        post_attn_norm_ref.qtype,
        norm,
        0,
        n_embd,
        rms_eps,
    )?;
    batch.memory_barrier()?;

    let any_rot = ffn_gate.hadamard || ffn_up.hadamard;
    let all_rot = ffn_gate.hadamard && ffn_up.hadamard;
    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
        batch,
        prism,
        hadamard_signs,
        norm,
        norm_rot,
        n_embd,
        1,
        any_rot,
        all_rot,
    )?;

    let gate_in = if ffn_gate.hadamard { rot_in } else { unrot_in };
    let up_in = if ffn_up.hadamard { rot_in } else { unrot_in };

    batch.encode_matvec_quant(
        ffn_gate.qtype,
        weight_region,
        ffn_gate.range.start,
        ffn_gate.out_rows,
        ffn_gate.in_cols,
        gate_in,
        0,
        gate_buf,
        0,
    )?;
    batch.encode_matvec_quant(
        ffn_up.qtype,
        weight_region,
        ffn_up.range.start,
        ffn_up.out_rows,
        ffn_up.in_cols,
        up_in,
        0,
        up_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_silu_mul(gate_buf, 0, up_buf, 0, hidden_buf, 0, n_ff)?;
    batch.memory_barrier()?;
    if ffn_down.hadamard && prism.enabled {
        encode_metal_hadamard_batch_inplace(
            batch,
            prism,
            hadamard_signs,
            hidden_buf,
            ffn_down.in_cols,
            1,
        )?;
    }
    batch.encode_matvec_quant(
        ffn_down.qtype,
        weight_region,
        ffn_down.range.start,
        ffn_down.out_rows,
        ffn_down.in_cols,
        hidden_buf,
        0,
        proj_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_vec_add(x, 0, proj_buf, 0, n_embd)?;
    batch.memory_barrier()
}

#[allow(clippy::too_many_arguments)]
fn encode_metal_ffn_multi_token(
    batch: &mut MetalBatchEncoder<'_>,
    weight_region: &MetalWeightRegion,
    prism: &PrismHadamardRuntime,
    hadamard_signs: &HashMap<usize, MetalBuffer>,
    post_attn_norm_ref: DenseTensorRef,
    ffn_gate: &MatrixRef,
    ffn_up: &MatrixRef,
    ffn_down: &MatrixRef,
    x: &MetalBuffer,
    norm: &MetalBuffer,
    norm_rot: &MetalBuffer,
    gate_buf: &MetalBuffer,
    up_buf: &MetalBuffer,
    hidden_buf: &MetalBuffer,
    proj_buf: &MetalBuffer,
    n_embd: usize,
    n_ff: usize,
    batch_len: usize,
    rms_eps: f32,
) -> Result<()> {
    let f32_bytes = std::mem::size_of::<f32>();
    for t in 0..batch_len {
        let off = t * n_embd * f32_bytes;
        batch.encode_rmsnorm_region(
            x,
            off,
            weight_region,
            post_attn_norm_ref.byte_offset,
            post_attn_norm_ref.qtype,
            norm,
            off,
            n_embd,
            rms_eps,
        )?;
    }
    batch.memory_barrier()?;

    let any_rot = ffn_gate.hadamard || ffn_up.hadamard;
    let all_rot = ffn_gate.hadamard && ffn_up.hadamard;
    let (unrot_in, rot_in) = encode_metal_optional_hadamard_inputs(
        batch,
        prism,
        hadamard_signs,
        norm,
        norm_rot,
        n_embd,
        batch_len,
        any_rot,
        all_rot,
    )?;

    let gate_in = if ffn_gate.hadamard { rot_in } else { unrot_in };
    let up_in = if ffn_up.hadamard { rot_in } else { unrot_in };

    batch.encode_matvec_multi_token(
        ffn_gate.qtype,
        weight_region,
        ffn_gate.range.start,
        ffn_gate.out_rows,
        ffn_gate.in_cols,
        batch_len,
        gate_in,
        0,
        gate_buf,
        0,
    )?;
    batch.encode_matvec_multi_token(
        ffn_up.qtype,
        weight_region,
        ffn_up.range.start,
        ffn_up.out_rows,
        ffn_up.in_cols,
        batch_len,
        up_in,
        0,
        up_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_silu_mul(gate_buf, 0, up_buf, 0, hidden_buf, 0, batch_len * n_ff)?;
    batch.memory_barrier()?;
    if ffn_down.hadamard && prism.enabled {
        encode_metal_hadamard_batch_inplace(
            batch,
            prism,
            hadamard_signs,
            hidden_buf,
            ffn_down.in_cols,
            batch_len,
        )?;
    }
    batch.encode_matvec_multi_token(
        ffn_down.qtype,
        weight_region,
        ffn_down.range.start,
        ffn_down.out_rows,
        ffn_down.in_cols,
        batch_len,
        hidden_buf,
        0,
        proj_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_vec_add(x, 0, proj_buf, 0, batch_len * n_embd)?;
    batch.memory_barrier()
}

// ============================================================================
// Core Math Primitives, Fused GDN Recurrence & Deterministic Sampling
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn run_matvec_cpu(
    raw_file: &[u8],
    mat: &MatrixRef,
    x: &[f32],
    out: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let w = &raw_file[mat.range.clone()];
    let work_ops = mat.out_rows.saturating_mul(mat.in_cols);
    let effective_threads = if num_threads <= 1 || mat.out_rows < 64 || work_ops < 262_144 {
        1
    } else {
        num_threads
    };
    matvec_parallel(
        mat.qtype,
        w,
        mat.out_rows,
        mat.in_cols,
        x,
        out,
        isa,
        effective_threads,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_matvec(
    gpu: Option<&GpuComputeExecutor>,
    raw_file: &[u8],
    mat: &MatrixRef,
    x: &[f32],
    out: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    if let Some(exec) = gpu.filter(|exec| !exec.has_runtime_fallback()) {
        if mat.gpu_eligible {
            match exec.matvec_quant(
                mat.qtype,
                mat.range.start,
                mat.out_rows,
                mat.in_cols,
                x,
                out,
            ) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    exec.latch_runtime_fallback();
                    tracing::warn!(
                        error = %err,
                        qtype = mat.qtype.name(),
                        byte_offset = mat.range.start,
                        "NativeBonsaiEngine GPU matvec dispatch failed; falling back cleanly to CPU SIMD"
                    );
                }
            }
        }
    }
    run_matvec_cpu(raw_file, mat, x, out, isa, num_threads)
}

fn run_matvec_batch<'a>(
    gpu: Option<&GpuComputeExecutor>,
    raw_file: &[u8],
    items: &mut [(&MatrixRef, &'a [f32], &'a mut [f32])],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    if let Some(exec) = gpu.filter(|exec| !exec.has_runtime_fallback()) {
        let mut gpu_indices: Vec<usize> = Vec::with_capacity(items.len());
        let batch_res = {
            let mut jobs: Vec<GpuMatvecJob<'_>> = Vec::with_capacity(items.len());
            for (idx, (mat, x, out)) in items.iter_mut().enumerate() {
                if mat.gpu_eligible {
                    gpu_indices.push(idx);
                    jobs.push(GpuMatvecJob {
                        qtype: mat.qtype,
                        byte_offset: mat.range.start,
                        out_rows: mat.out_rows,
                        in_cols: mat.in_cols,
                        x,
                        out,
                    });
                } else {
                    run_matvec_cpu(raw_file, mat, x, out, isa, num_threads)?;
                }
            }
            if jobs.is_empty() {
                Ok(())
            } else {
                exec.matvec_quant_batch(&mut jobs)
            }
        };
        if let Err(err) = batch_res {
            exec.latch_runtime_fallback();
            tracing::warn!(
                error = %err,
                jobs = gpu_indices.len(),
                "NativeBonsaiEngine GPU batched matvec dispatch failed; falling back cleanly to CPU SIMD"
            );
            for idx in gpu_indices {
                let (mat, x, out) = &mut items[idx];
                run_matvec_cpu(raw_file, mat, x, out, isa, num_threads)?;
            }
        }
        return Ok(());
    }

    for (mat, x, out) in items.iter_mut() {
        run_matvec_cpu(raw_file, mat, x, out, isa, num_threads)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_matvec_multi_token(
    gpu: Option<&GpuComputeExecutor>,
    raw_file: &[u8],
    mat: &MatrixRef,
    xs: &[&[f32]],
    outs: &mut [&mut [f32]],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let batch_len = xs.len();
    if batch_len == 0 {
        return Ok(());
    }
    if batch_len == 1 {
        return run_matvec(gpu, raw_file, mat, xs[0], outs[0], isa, num_threads);
    }

    if mat.gpu_eligible {
        if let Some(exec) = gpu.filter(|exec| !exec.has_runtime_fallback()) {
            let mut flat_x = Vec::with_capacity(batch_len * mat.in_cols);
            for &x in xs {
                flat_x.extend_from_slice(x);
            }
            let mut flat_out = vec![0.0f32; batch_len * mat.out_rows];
            match exec.matvec_quant_multi_token(
                mat.qtype,
                mat.range.start,
                mat.out_rows,
                mat.in_cols,
                batch_len,
                &flat_x,
                &mut flat_out,
            ) {
                Ok(()) => {
                    for (t, out) in outs.iter_mut().enumerate() {
                        let start = t * mat.out_rows;
                        out.copy_from_slice(&flat_out[start..start + mat.out_rows]);
                    }
                    return Ok(());
                }
                Err(err) => {
                    tracing::warn!(
                        backend = %exec.kind(),
                        error = %err,
                        qtype = mat.qtype.name(),
                        batch_len,
                        "NativeBonsaiEngine GPU multi-token matvec failed; falling back cleanly to CPU matvec_batch_q8_0"
                    );
                }
            }
        }
    }

    let w = &raw_file[mat.range.clone()];
    let work_ops = mat
        .out_rows
        .saturating_mul(mat.in_cols)
        .saturating_mul(batch_len);
    let effective_threads = if num_threads <= 1 || mat.out_rows < 64 || work_ops < 262_144 {
        1
    } else {
        num_threads
    };
    matvec_batch_q8_0(
        mat.qtype,
        w,
        mat.out_rows,
        mat.in_cols,
        xs,
        outs,
        isa,
        effective_threads,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_ffn_block(
    gpu: Option<&GpuComputeExecutor>,
    raw_file: &[u8],
    prism: &PrismHadamardRuntime,
    post_attention_norm: &[f32],
    ffn_gate: &MatrixRef,
    ffn_up: &MatrixRef,
    ffn_down: &MatrixRef,
    rms_eps: f32,
    isa: CpuIsa,
    num_threads: usize,
    scratch: &mut ScratchBuffers,
) -> Result<()> {
    rms_norm_into(
        &scratch.x,
        post_attention_norm,
        rms_eps,
        &mut scratch.normed,
    );
    if ffn_gate.hadamard || ffn_up.hadamard {
        prism.transform_activation_into(&scratch.normed, &mut scratch.normed_rot)?;
    }

    let gate_in = if ffn_gate.hadamard {
        &scratch.normed_rot[..]
    } else {
        &scratch.normed[..]
    };
    let up_in = if ffn_up.hadamard {
        &scratch.normed_rot[..]
    } else {
        &scratch.normed[..]
    };

    run_matvec_batch(
        gpu,
        raw_file,
        &mut [
            (ffn_gate, gate_in, &mut scratch.ffn_gate[..]),
            (ffn_up, up_in, &mut scratch.ffn_up[..]),
        ],
        isa,
        num_threads,
    )?;

    for (g, &u) in scratch.ffn_gate.iter_mut().zip(scratch.ffn_up.iter()) {
        *g = silu(*g) * u;
    }

    if ffn_down.hadamard {
        prism.transform_activation_inplace(&mut scratch.ffn_gate)?;
    }
    run_matvec(
        gpu,
        raw_file,
        ffn_down,
        &scratch.ffn_gate,
        &mut scratch.proj,
        isa,
        num_threads,
    )?;

    add_inplace(&mut scratch.x, &scratch.proj);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_ffn_block_batch(
    gpu: Option<&GpuComputeExecutor>,
    raw_file: &[u8],
    prism: &PrismHadamardRuntime,
    post_attention_norm: &[f32],
    ffn_gate: &MatrixRef,
    ffn_up: &MatrixRef,
    ffn_down: &MatrixRef,
    rms_eps: f32,
    isa: CpuIsa,
    num_threads: usize,
    x_batch: &mut [Vec<f32>],
    normed_batch: &mut [Vec<f32>],
    normed_rot_batch: &mut [Vec<f32>],
    ffn_gate_batch: &mut [Vec<f32>],
    ffn_up_batch: &mut [Vec<f32>],
    proj_batch: &mut [Vec<f32>],
) -> Result<()> {
    let batch_len = x_batch.len();
    let need_rot = ffn_gate.hadamard || ffn_up.hadamard;
    for t in 0..batch_len {
        rms_norm_into(
            &x_batch[t],
            post_attention_norm,
            rms_eps,
            &mut normed_batch[t],
        );
        if need_rot {
            prism.transform_activation_into(&normed_batch[t], &mut normed_rot_batch[t])?;
        }
    }

    {
        let norm_refs: Vec<&[f32]> = normed_batch.iter().map(Vec::as_slice).collect();
        let rot_refs: Vec<&[f32]> = normed_rot_batch.iter().map(Vec::as_slice).collect();
        let gate_xs = if ffn_gate.hadamard {
            &rot_refs
        } else {
            &norm_refs
        };
        let up_xs = if ffn_up.hadamard {
            &rot_refs
        } else {
            &norm_refs
        };

        let mut gate_outs: Vec<&mut [f32]> =
            ffn_gate_batch.iter_mut().map(Vec::as_mut_slice).collect();
        run_matvec_multi_token(
            gpu,
            raw_file,
            ffn_gate,
            gate_xs,
            &mut gate_outs,
            isa,
            num_threads,
        )?;

        let mut up_outs: Vec<&mut [f32]> = ffn_up_batch.iter_mut().map(Vec::as_mut_slice).collect();
        run_matvec_multi_token(gpu, raw_file, ffn_up, up_xs, &mut up_outs, isa, num_threads)?;
    }

    for (gate_tok, up_tok) in ffn_gate_batch.iter_mut().zip(ffn_up_batch.iter()) {
        for (g, &u) in gate_tok.iter_mut().zip(up_tok.iter()) {
            *g = silu(*g) * u;
        }
        if ffn_down.hadamard {
            prism.transform_activation_inplace(gate_tok)?;
        }
    }

    {
        let down_xs: Vec<&[f32]> = ffn_gate_batch.iter().map(Vec::as_slice).collect();
        let mut proj_outs: Vec<&mut [f32]> = proj_batch.iter_mut().map(Vec::as_mut_slice).collect();
        run_matvec_multi_token(
            gpu,
            raw_file,
            ffn_down,
            &down_xs,
            &mut proj_outs,
            isa,
            num_threads,
        )?;
    }

    for (x, p) in x_batch.iter_mut().zip(proj_batch.iter()) {
        add_inplace(x, p);
    }
    Ok(())
}

/// Fused single-token Gated DeltaNet recurrent update across all `num_v_heads`.
///
/// State matrix `S` for each `v_head` is stored row-major by value index `j`
/// (`state[j * head_k_dim + i] = S[i][j]`), enabling a single L1-resident pass
/// per row `j` for decay scaling, key projection `S^T k`, rank-1 delta update
/// `S += k * (beta * (v - S^T k))^T`, and query readout `y = (S^T q) * scale`.
#[allow(clippy::too_many_arguments)]
fn gdn_recurrent_step(
    state_all: &mut [f32],
    q_conv: &[f32],
    k_conv: &[f32],
    v_conv: &[f32],
    alpha_raw: &[f32],
    beta_raw: &[f32],
    ssm_dt_bias: &[f32],
    ssm_a: &[f32],
    gdn_out: &mut [f32],
    num_k_heads: usize,
    num_v_heads: usize,
    head_k_dim: usize,
    head_v_dim: usize,
    head_mat_len: usize,
    q_scale: f32,
    isa: CpuIsa,
    num_threads: usize,
) {
    let run_head = |vh: usize, s_head: &mut [f32], y_head: &mut [f32]| {
        // Qwen3.5 broadcasts K/Q across V heads via modulo (`iv1 % num_k_heads`).
        let kh = vh % num_k_heads;
        let q_d = &q_conv[kh * head_k_dim..(kh + 1) * head_k_dim];
        let k_d = &k_conv[kh * head_k_dim..(kh + 1) * head_k_dim];
        let v_d = &v_conv[vh * head_v_dim..(vh + 1) * head_v_dim];

        let beta_val = sigmoid(beta_raw[vh]);
        let a_in = alpha_raw[vh] + ssm_dt_bias[vh];
        let sp = softplus(a_in);
        let g_val = (ssm_a[vh] * sp).exp();

        for (j, y_slot) in y_head.iter_mut().enumerate().take(head_v_dim) {
            let row = &mut s_head[j * head_k_dim..(j + 1) * head_k_dim];
            // Pass 1 (read-only): `dot(g * row, k) == g * dot(row, k)`.
            let sk = dot_f32_slice(row, k_d, isa) * g_val;
            let delta_j = (v_d[j] - sk) * beta_val;
            // Pass 2 (fused FMA state update + query readout).
            let mut y0 = 0.0f32;
            let mut y1 = 0.0f32;
            let mut y2 = 0.0f32;
            let mut y3 = 0.0f32;
            let mut idx = 0usize;
            while idx + 4 <= head_k_dim {
                let u0 = row[idx].mul_add(g_val, delta_j * k_d[idx]);
                let u1 = row[idx + 1].mul_add(g_val, delta_j * k_d[idx + 1]);
                let u2 = row[idx + 2].mul_add(g_val, delta_j * k_d[idx + 2]);
                let u3 = row[idx + 3].mul_add(g_val, delta_j * k_d[idx + 3]);
                row[idx] = u0;
                row[idx + 1] = u1;
                row[idx + 2] = u2;
                row[idx + 3] = u3;
                y0 = u0.mul_add(q_d[idx], y0);
                y1 = u1.mul_add(q_d[idx + 1], y1);
                y2 = u2.mul_add(q_d[idx + 2], y2);
                y3 = u3.mul_add(q_d[idx + 3], y3);
                idx += 4;
            }
            let mut y_acc = (y0 + y1) + (y2 + y3);
            while idx < head_k_dim {
                let u = row[idx].mul_add(g_val, delta_j * k_d[idx]);
                row[idx] = u;
                y_acc = u.mul_add(q_d[idx], y_acc);
                idx += 1;
            }
            *y_slot = y_acc * q_scale;
        }
    };

    let threads = if num_threads <= 1 || num_v_heads < 16 || head_mat_len < 4096 {
        1
    } else {
        num_threads.min(num_v_heads)
    };

    if threads == 1 {
        for vh in 0..num_v_heads {
            let s_head = &mut state_all[vh * head_mat_len..(vh + 1) * head_mat_len];
            let y_head = &mut gdn_out[vh * head_v_dim..(vh + 1) * head_v_dim];
            run_head(vh, s_head, y_head);
        }
        return;
    }

    let heads_per_chunk = num_v_heads.div_ceil(threads);
    let mut chunks = Vec::with_capacity(threads);
    let mut s_rem = state_all;
    let mut y_rem = gdn_out;
    let mut start_vh = 0usize;
    while start_vh < num_v_heads {
        let chunk_heads = (num_v_heads - start_vh).min(heads_per_chunk);
        let (s_chunk, s_rest) = s_rem.split_at_mut(chunk_heads * head_mat_len);
        let (y_chunk, y_rest) = y_rem.split_at_mut(chunk_heads * head_v_dim);
        s_rem = s_rest;
        y_rem = y_rest;
        chunks.push(std::sync::Mutex::new(Some((
            start_vh,
            chunk_heads,
            s_chunk,
            y_chunk,
        ))));
        start_vh += chunk_heads;
    }
    std::thread::scope(|scope| {
        for slot in &chunks {
            let run_slot = || {
                if let Some((base_vh, chunk_heads, s_chunk, y_chunk)) = slot
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .take()
                {
                    for local in 0..chunk_heads {
                        let vh = base_vh + local;
                        let s_head = &mut s_chunk[local * head_mat_len..(local + 1) * head_mat_len];
                        let y_head = &mut y_chunk[local * head_v_dim..(local + 1) * head_v_dim];
                        run_head(vh, s_head, y_head);
                    }
                }
            };
            if std::thread::Builder::new()
                .name("selfware-bonsai-gdn".to_string())
                .spawn_scoped(scope, run_slot)
                .is_err()
            {
                run_slot();
            }
        }
    });
}

fn resolve_bonsai_thread_count(cfg: &BonsaiConfig) -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_NATIVE_THREADS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n.clamp(1, 32);
        }
    }
    // Small synthetic models run fastest single-threaded without thread-scope overhead.
    if cfg.vocab_size < 1024 && cfg.n_embd <= 256 {
        return 1;
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
    {
        super::k_quants::detect_mobile_pcore_threads(
            super::quant_kernels::current_mobile_thermal_level(),
        )
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        super::k_quants::detect_physical_pcore_threads().clamp(1, 12)
    }
}

#[inline]
fn add_inplace(dst: &mut [f32], delta: &[f32]) {
    for (d, &s) in dst.iter_mut().zip(delta.iter()) {
        *d += s;
    }
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
}

/// Numerically stable softplus matching `ggml_compute_forward_gated_delta_net`:
/// `x > 20.0 ? x : ln(1 + exp(x))`.
#[inline]
fn softplus(x: f32) -> f32 {
    if x > 20.0 {
        x
    } else {
        (1.0 + x.exp()).ln()
    }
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

/// Exact `ggml_compute_forward_l2_norm_f32`: `x / max(sqrt(sum(x^2)), eps)`.
#[inline]
fn l2_norm_inplace(x: &mut [f32], eps: f32) {
    let mut sum_sq = 0.0f64;
    for &v in x.iter() {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let scale = 1.0f32 / (sum_sq.sqrt() as f32).max(eps);
    for val in x.iter_mut() {
        *val *= scale;
    }
}

/// Compute `cos` and `sin` caches for Qwen3.5 interleaved M-RoPE (`IMROPE`)
/// on 1D text positions (`p_t = p_h = p_w = pos`, `p_e = 0`).
///
/// For Qwen3.5's `[11, 11, 10, 0]` sections (`11 + 11 + 10 = 32 = rope_dim / 2`),
/// every rotated pair in `0..32` selects `pos`, matching partial NeoX RoPE over
/// dims `0..rope_dim` while leaving dims `rope_dim..head_dim` untouched.
#[inline]
fn fill_imrope_cos_sin(
    pos: usize,
    inv_freq: &[f64],
    sections: [i32; 4],
    cos_out: &mut [f32],
    sin_out: &mut [f32],
) {
    let sect_dims = sections[0] + sections[1] + sections[2] + sections[3];
    let pos_f = pos as f64;
    for (i, &inv_f) in inv_freq.iter().enumerate() {
        let active_pos = if sect_dims > 0 {
            let sector = (i as i32) % sect_dims;
            let uses_text_pos = (sector % 3 == 1 && sector < 3 * sections[1])
                || (sector % 3 == 2 && sector < 3 * sections[2])
                || (sector % 3 == 0 && sector < 3 * sections[0]);
            if uses_text_pos {
                pos_f
            } else {
                0.0
            }
        } else {
            pos_f
        };
        let (s, c) = (active_pos * inv_f).sin_cos();
        sin_out[i] = s as f32;
        cos_out[i] = c as f32;
    }
}

/// Apply partial NeoX / IMROPE rotation in-place to the first `2 * cos.len()`
/// dimensions of a head vector, rotating pairs `(i, i + half)` for
/// `i in 0..half` and leaving trailing channels `2 * half..head_dim` untouched.
#[inline]
fn apply_rope_partial_neox_inplace(head: &mut [f32], cos: &[f32], sin: &[f32]) {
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

fn emit_utf8_chunks(
    raw_bytes: &[u8],
    emitted: &mut usize,
    flush_incomplete: bool,
    on_token: &mut dyn FnMut(&str) -> bool,
) -> bool {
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

#[cfg(test)]
fn sample_logits(logits: &[f32], opts: &NativeGenOptions, rng: &mut SplitMix64) -> u32 {
    let mut scratch = SamplingScratch::new();
    sample_logits_with_scratch(
        logits,
        opts.temperature,
        opts.top_k,
        opts.top_p,
        rng,
        &mut scratch,
    )
}

// ============================================================================
// Hermetic Unit Tests (Synthetic 4-layer Micro-Qwen3.5/Bonsai PTQ1_0 GGUF)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::gguf_loader::{align_up, TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use super::super::gguf_preflight::GGUF_MAGIC;
    use super::super::native_server::NativeChatMessage;
    use super::super::quant_kernels::{pack_ptq1_0_block, QK_PTQ1_0};
    use super::*;

    const GGUF_TYPE_UINT32: u32 = 4;
    const GGUF_TYPE_INT32: u32 = 5;
    const GGUF_TYPE_FLOAT32: u32 = 6;
    const GGUF_TYPE_BOOL: u32 = 7;
    const GGUF_TYPE_STRING: u32 = 8;
    const GGUF_TYPE_ARRAY: u32 = 9;

    struct SyntheticGgufBuilder {
        kvs: Vec<(String, Vec<u8>)>,
        tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)>,
    }

    impl SyntheticGgufBuilder {
        fn new() -> Self {
            Self {
                kvs: Vec::new(),
                tensors: Vec::new(),
            }
        }

        fn push_str(buf: &mut Vec<u8>, s: &str) {
            buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        }

        fn kv_u32(&mut self, key: &str, val: u32) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_UINT32.to_le_bytes());
            v.extend_from_slice(&val.to_le_bytes());
            self.kvs.push((key.to_string(), v));
        }

        fn kv_f32(&mut self, key: &str, val: f32) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_FLOAT32.to_le_bytes());
            v.extend_from_slice(&val.to_le_bytes());
            self.kvs.push((key.to_string(), v));
        }

        fn kv_bool(&mut self, key: &str, val: bool) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_BOOL.to_le_bytes());
            v.push(u8::from(val));
            self.kvs.push((key.to_string(), v));
        }

        fn kv_str(&mut self, key: &str, val: &str) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_STRING.to_le_bytes());
            Self::push_str(&mut v, val);
            self.kvs.push((key.to_string(), v));
        }

        fn kv_i32_array(&mut self, key: &str, vals: &[i32]) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_ARRAY.to_le_bytes());
            v.extend_from_slice(&GGUF_TYPE_INT32.to_le_bytes());
            v.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for &x in vals {
                v.extend_from_slice(&x.to_le_bytes());
            }
            self.kvs.push((key.to_string(), v));
        }

        fn kv_str_array(&mut self, key: &str, vals: &[String]) {
            let mut v = Vec::new();
            v.extend_from_slice(&GGUF_TYPE_ARRAY.to_le_bytes());
            v.extend_from_slice(&GGUF_TYPE_STRING.to_le_bytes());
            v.extend_from_slice(&(vals.len() as u64).to_le_bytes());
            for s in vals {
                Self::push_str(&mut v, s);
            }
            self.kvs.push((key.to_string(), v));
        }

        fn add_f32_tensor(&mut self, name: &str, dims: &[u64], values: &[f32]) {
            let expected: u64 = dims.iter().product();
            assert_eq!(values.len() as u64, expected, "f32 tensor {name} size");
            let mut bytes = Vec::with_capacity(values.len() * 4);
            for &v in values {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            self.tensors
                .push((name.to_string(), dims.to_vec(), GgmlType::F32, bytes));
        }

        fn add_ptq1_0_matrix(&mut self, name: &str, in_cols: usize, out_rows: usize, seed: u64) {
            assert_eq!(in_cols % QK_PTQ1_0, 0);
            let blocks_per_row = in_cols / QK_PTQ1_0;
            let mut rng = SplitMix64::new(seed);
            let mut bytes = Vec::with_capacity(out_rows * blocks_per_row * 28);
            for r in 0..out_rows {
                for b in 0..blocks_per_row {
                    let mut trits = [0i8; QK_PTQ1_0];
                    for (i, t) in trits.iter_mut().enumerate() {
                        let pick = (rng.next_u64().wrapping_add((r + b + i) as u64)) % 3;
                        *t = (pick as i8) - 1;
                    }
                    let scale = 0.04 + 0.02 * ((r % 5) as f32);
                    bytes.extend_from_slice(&pack_ptq1_0_block(&trits, scale));
                }
            }
            self.tensors.push((
                name.to_string(),
                vec![in_cols as u64, out_rows as u64],
                GgmlType::Ptq1_0,
                bytes,
            ));
        }

        fn finish(self) -> Vec<u8> {
            const ALIGN: u64 = 32;
            let mut out = Vec::new();
            out.extend_from_slice(&GGUF_MAGIC);
            out.extend_from_slice(&3u32.to_le_bytes());
            out.extend_from_slice(&(self.tensors.len() as u64).to_le_bytes());
            out.extend_from_slice(&(self.kvs.len() as u64).to_le_bytes());

            for (k, v) in &self.kvs {
                Self::push_str(&mut out, k);
                out.extend_from_slice(v);
            }

            let mut rel_off = 0u64;
            let mut offsets = Vec::with_capacity(self.tensors.len());
            for (name, dims, qtype, payload) in &self.tensors {
                rel_off = align_up(rel_off, ALIGN).expect("align rel_off");
                offsets.push(rel_off);
                Self::push_str(&mut out, name);
                out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
                for &d in dims {
                    out.extend_from_slice(&d.to_le_bytes());
                }
                out.extend_from_slice(&qtype.id().to_le_bytes());
                out.extend_from_slice(&rel_off.to_le_bytes());
                rel_off += payload.len() as u64;
            }

            let data_start = align_up(out.len() as u64, ALIGN).expect("align data_start") as usize;
            out.resize(data_start, 0);

            for ((_, _, _, payload), off) in self.tensors.iter().zip(offsets.iter()) {
                let target = data_start + (*off as usize);
                if out.len() < target {
                    out.resize(target, 0);
                }
                out.extend_from_slice(payload);
            }
            out
        }
    }

    fn build_micro_bonsai_gguf() -> GgufModelFile {
        build_micro_bonsai_gguf_with_ctx(Some(1024))
    }

    fn build_micro_bonsai_gguf_with_ctx(context_length: Option<u32>) -> GgufModelFile {
        // 4 layers: 3 Gated DeltaNet (blk.0, blk.1, blk.2) + 1 Full Attention (blk.3).
        // All PTQ1_0 matrix input widths (128, 256) are multiples of QK_PTQ1_0 (128)
        // and prism.hadamard.block_size (64).
        let n_layers = 4usize;
        let n_embd = 128usize;
        let n_ff = 256usize;
        let n_head = 4usize;
        let n_head_kv = 2usize;
        let head_dim = 32usize;
        let rope_dim = 16usize;
        let ssm_conv_kernel = 4usize;
        let ssm_state_size = 16usize;
        let ssm_group_count = 4usize;
        let ssm_time_step_rank = 8usize;
        let ssm_inner_size = ssm_time_step_rank * ssm_state_size; // 128
        let conv_channels = 2 * ssm_group_count * ssm_state_size + ssm_inner_size; // 256
        let block_size = 64usize;

        // Minimal GPT-2 byte-level vocabulary covering printable ASCII + ChatML controls.
        let mut tokens: Vec<String> = Vec::new();
        let mut token_types: Vec<i32> = Vec::new();
        for b in 33u8..=126u8 {
            tokens.push((b as char).to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        // Space ('Ġ', U+0120) and newline ('Ċ', U+010A) in GPT-2 byte encoding.
        tokens.push("\u{0120}".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        tokens.push("\u{010A}".to_string());
        token_types.push(TOKEN_TYPE_NORMAL);
        let im_start_id = tokens.len() as u32;
        tokens.push("<|im_start|>".to_string());
        token_types.push(TOKEN_TYPE_CONTROL);
        let im_end_id = tokens.len() as u32;
        tokens.push("<|im_end|>".to_string());
        token_types.push(TOKEN_TYPE_CONTROL);
        let eos_id = im_end_id;
        let vocab_size = tokens.len();

        let mut b = SyntheticGgufBuilder::new();
        b.kv_str("general.architecture", "qwen35");
        b.kv_str("general.name", "micro-bonsai-test");
        b.kv_u32("qwen35.block_count", n_layers as u32);
        if let Some(ctx) = context_length {
            b.kv_u32("qwen35.context_length", ctx);
        }
        b.kv_u32("qwen35.embedding_length", n_embd as u32);
        b.kv_u32("qwen35.feed_forward_length", n_ff as u32);
        b.kv_u32("qwen35.attention.head_count", n_head as u32);
        b.kv_u32("qwen35.attention.head_count_kv", n_head_kv as u32);
        b.kv_u32("qwen35.attention.key_length", head_dim as u32);
        b.kv_u32("qwen35.attention.value_length", head_dim as u32);
        b.kv_u32("qwen35.rope.dimension_count", rope_dim as u32);
        b.kv_f32("qwen35.rope.freq_base", 10_000_000.0);
        b.kv_i32_array("qwen35.rope.dimension_sections", &[3, 3, 2, 0]);
        b.kv_f32("qwen35.attention.layer_norm_rms_epsilon", 1e-6);
        b.kv_u32("qwen35.full_attention_interval", 4);
        b.kv_u32("qwen35.ssm.conv_kernel", ssm_conv_kernel as u32);
        b.kv_u32("qwen35.ssm.state_size", ssm_state_size as u32);
        b.kv_u32("qwen35.ssm.group_count", ssm_group_count as u32);
        b.kv_u32("qwen35.ssm.time_step_rank", ssm_time_step_rank as u32);
        b.kv_u32("qwen35.ssm.inner_size", ssm_inner_size as u32);

        // Prism Hadamard v1 metadata with explicit signs for widths [128, 256] + gdn_v_grouped.
        let mut weight_names = vec!["output.weight".to_string()];
        for l in 0..n_layers {
            if (l + 1) % 4 != 0 {
                weight_names.push(format!("blk.{l}.attn_qkv.weight"));
                weight_names.push(format!("blk.{l}.attn_gate.weight"));
                weight_names.push(format!("blk.{l}.ssm_out.weight"));
            } else {
                weight_names.push(format!("blk.{l}.attn_q.weight"));
                weight_names.push(format!("blk.{l}.attn_k.weight"));
                weight_names.push(format!("blk.{l}.attn_v.weight"));
                weight_names.push(format!("blk.{l}.attn_output.weight"));
            }
            weight_names.push(format!("blk.{l}.ffn_gate.weight"));
            weight_names.push(format!("blk.{l}.ffn_up.weight"));
            weight_names.push(format!("blk.{l}.ffn_down.weight"));
        }
        let mut sign_vals = Vec::with_capacity(n_embd + n_ff);
        for i in 0..(n_embd + n_ff) {
            sign_vals.push(if (i * 7 + 3) % 2 == 0 { 1 } else { -1 });
        }

        b.kv_u32("prism.hadamard.version", 1);
        b.kv_u32("prism.hadamard.block_size", block_size as u32);
        b.kv_str(
            "prism.hadamard.transform",
            "normalized-sylvester-walsh-hadamard",
        );
        b.kv_str("prism.hadamard.axis", "input-last-dimension");
        b.kv_str("prism.hadamard.sign_mode", "explicit");
        b.kv_i32_array("prism.hadamard.sign_widths", &[n_embd as i32, n_ff as i32]);
        b.kv_i32_array("prism.hadamard.sign_values", &sign_vals);
        b.kv_str_array("prism.hadamard.weight_names", &weight_names);
        b.kv_str_array(
            "prism.hadamard.inverse_weight_names",
            &["token_embd.weight".to_string()],
        );
        b.kv_bool("prism.hadamard.gdn_v_grouped", true);

        // Tokenizer metadata
        b.kv_str("tokenizer.ggml.model", "gpt2");
        b.kv_str("tokenizer.ggml.pre", "qwen35");
        b.kv_str_array("tokenizer.ggml.tokens", &tokens);
        b.kv_i32_array("tokenizer.ggml.token_type", &token_types);
        b.kv_str_array("tokenizer.ggml.merges", &[]);
        b.kv_u32("tokenizer.ggml.bos_token_id", im_start_id);
        b.kv_u32("tokenizer.ggml.eos_token_id", eos_id);
        b.kv_bool("tokenizer.ggml.add_bos_token", false);

        // Tensors
        b.add_ptq1_0_matrix("token_embd.weight", n_embd, vocab_size, 101);
        b.add_ptq1_0_matrix("output.weight", n_embd, vocab_size, 202);
        b.add_f32_tensor(
            "output_norm.weight",
            &[n_embd as u64],
            &vec![1.0f32; n_embd],
        );

        for l in 0..n_layers {
            let s = (l as u64 + 1) * 1000;
            b.add_f32_tensor(
                &format!("blk.{l}.attn_norm.weight"),
                &[n_embd as u64],
                &vec![1.0f32; n_embd],
            );
            b.add_f32_tensor(
                &format!("blk.{l}.post_attention_norm.weight"),
                &[n_embd as u64],
                &vec![1.0f32; n_embd],
            );

            if (l + 1) % 4 != 0 {
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_qkv.weight"),
                    n_embd,
                    conv_channels,
                    s + 1,
                );
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_gate.weight"),
                    n_embd,
                    ssm_inner_size,
                    s + 2,
                );
                let conv_w: Vec<f32> = (0..(ssm_conv_kernel * conv_channels))
                    .map(|i| 0.25 * (((i % 5) as f32) - 2.0) * 0.1 + 0.25)
                    .collect();
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_conv1d.weight"),
                    &[ssm_conv_kernel as u64, conv_channels as u64],
                    &conv_w,
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_dt.bias"),
                    &[ssm_time_step_rank as u64],
                    &vec![-0.5f32; ssm_time_step_rank],
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_a"),
                    &[ssm_time_step_rank as u64],
                    &vec![-0.05f32; ssm_time_step_rank],
                );
                let small_proj = vec![0.01f32; n_embd * ssm_time_step_rank];
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_beta.weight"),
                    &[n_embd as u64, ssm_time_step_rank as u64],
                    &small_proj,
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_alpha.weight"),
                    &[n_embd as u64, ssm_time_step_rank as u64],
                    &small_proj,
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.ssm_norm.weight"),
                    &[ssm_state_size as u64],
                    &vec![1.0f32; ssm_state_size],
                );
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.ssm_out.weight"),
                    ssm_inner_size,
                    n_embd,
                    s + 3,
                );
            } else {
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_q.weight"),
                    n_embd,
                    n_head * head_dim * 2,
                    s + 11,
                );
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_k.weight"),
                    n_embd,
                    n_head_kv * head_dim,
                    s + 12,
                );
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_v.weight"),
                    n_embd,
                    n_head_kv * head_dim,
                    s + 13,
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.attn_q_norm.weight"),
                    &[head_dim as u64],
                    &vec![1.0f32; head_dim],
                );
                b.add_f32_tensor(
                    &format!("blk.{l}.attn_k_norm.weight"),
                    &[head_dim as u64],
                    &vec![1.0f32; head_dim],
                );
                b.add_ptq1_0_matrix(
                    &format!("blk.{l}.attn_output.weight"),
                    n_head * head_dim,
                    n_embd,
                    s + 14,
                );
            }

            b.add_ptq1_0_matrix(&format!("blk.{l}.ffn_gate.weight"), n_embd, n_ff, s + 21);
            b.add_ptq1_0_matrix(&format!("blk.{l}.ffn_up.weight"), n_embd, n_ff, s + 22);
            b.add_ptq1_0_matrix(&format!("blk.{l}.ffn_down.weight"), n_ff, n_embd, s + 23);
        }

        let bytes = b.finish();
        GgufModelFile::from_bytes(bytes).expect("parse synthetic micro-Bonsai GGUF")
    }

    #[test]
    fn micro_bonsai_load_generate_streaming_and_reset_kv() {
        let gguf = build_micro_bonsai_gguf();
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 256, Some(KvPrecision::Q8_0))
            .expect("load micro-Bonsai engine");

        assert_eq!(engine.config().architecture, "qwen35");
        assert_eq!(engine.config().num_recurrent_layers(), 3);
        assert_eq!(engine.config().num_full_attention_layers(), 1);
        assert!(engine.config().has_prism_hadamard);
        assert!(engine.config().prism_gdn_v_grouped);

        // Before generation: 0 KV pages lazily allocated, fixed GDN recurrent state allocated.
        let initial_stats = engine.kv_stats();
        assert_eq!(initial_stats.pages_allocated, 0);
        assert!(initial_stats.recurrent_state_bytes > 0);

        let prompt = "<|im_start|>user\n6*7?<|im_end|>\n<|im_start|>assistant\n";
        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        let mut streamed = String::new();
        let res1 = engine
            .generate_streaming(prompt, &opts, |piece| {
                streamed.push_str(piece);
                true
            })
            .expect("first greedy generation");

        assert_eq!(res1.engine_kind, EngineKind::InProcessRust);
        assert!(res1.prompt_tokens >= 5);
        assert!(!res1.token_ids.is_empty());
        assert_eq!(res1.text, streamed);
        assert!(res1.kv_stats.pages_allocated >= 1);
        assert_eq!(
            res1.kv_stats.recurrent_state_bytes,
            initial_stats.recurrent_state_bytes
        );

        // Second greedy run must produce bit-identical token IDs (proving reset_kv zeroes GDN state).
        let res2 = engine
            .generate(prompt, &opts)
            .expect("second greedy generation");
        assert_eq!(res1.token_ids, res2.token_ids);

        // Early cancellation via callback stops cleanly.
        let mut seen = 0usize;
        let cancelled = engine
            .generate_streaming(prompt, &opts, |_| {
                seen += 1;
                false
            })
            .expect("cancelled streaming");
        assert_eq!(seen, 1);
        assert_eq!(cancelled.token_ids.len(), 1);

        // Explicit reset_kv reclaims all attention KV pages while keeping fixed GDN buffers.
        engine.reset_kv();
        let after_reset = engine.kv_stats();
        assert_eq!(after_reset.seq_len, 0);
        assert_eq!(after_reset.pages_allocated, 0);
        assert_eq!(
            after_reset.recurrent_state_bytes,
            initial_stats.recurrent_state_bytes
        );
    }

    #[test]
    fn micro_bonsai_implements_native_causal_model_and_auto_kv() {
        let gguf = build_micro_bonsai_gguf();
        let engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, None)
            .expect("auto-sized KV precision load");
        let mut boxed: Box<dyn NativeCausalModel> = Box::new(engine);

        assert_eq!(boxed.model_id(), "micro-bonsai-test");
        assert_eq!(boxed.architecture(), "qwen35");
        assert_eq!(boxed.max_context(), 128);

        let prompt = boxed.format_chat_prompt(&[NativeChatMessage::new("user", "hello")], None);
        assert!(prompt.contains("<|im_start|>user\nhello<|im_end|>\n<|im_start|>assistant\n"));

        let mut chunks = Vec::new();
        let res = boxed
            .generate_streaming(&prompt, 4, 0.0, 20, 0.95, 42, &mut |piece| {
                chunks.push(piece.to_string());
                true
            })
            .expect("trait generate_streaming");
        assert!(res.prompt_tokens > 0);
        assert!(matches!(res.finish_reason.as_str(), "stop" | "length"));
        assert_eq!(res.text, chunks.concat());

        boxed.reset_kv();
        assert_eq!(boxed.kv_stats().pages_allocated, 0);
    }

    #[test]
    fn gdn_v_grouped_permutation_matches_prism_layout() {
        // 2 key heads, 6 value heads (ratio=3), head_dim=2:
        // Tiled input order [hd=2, nk=2, rep=3]:
        //   head 0 = (k=0, r=0), head 1 = (k=1, r=0),
        //   head 2 = (k=0, r=1), head 3 = (k=1, r=1),
        //   head 4 = (k=0, r=2), head 5 = (k=1, r=2).
        // Grouped output order [hd=2, rep=3, nk=2]:
        //   head 0 = (k=0, r=0) -> [0, 1]
        //   head 1 = (k=0, r=1) -> [4, 5]
        //   head 2 = (k=0, r=2) -> [8, 9]
        //   head 3 = (k=1, r=0) -> [2, 3]
        //   head 4 = (k=1, r=1) -> [6, 7]
        //   head 5 = (k=1, r=2) -> [10, 11]
        let src: Vec<f32> = (0..12).map(|i| i as f32).collect();
        let mut dst = vec![0.0f32; 12];
        permute_gdn_v_tiled_to_grouped_into(&src, &mut dst, 2, 6, 2)
            .expect("tiled-to-grouped permutation");
        assert_eq!(
            dst,
            vec![0.0, 1.0, 4.0, 5.0, 8.0, 9.0, 2.0, 3.0, 6.0, 7.0, 10.0, 11.0]
        );
    }

    #[test]
    fn prism_hadamard_forward_and_inverse_cancel_exactly() {
        let width = 128usize;
        let block_size = 64usize;
        let signs: Vec<i32> = (0..width)
            .map(|i| if i % 3 == 0 { -1 } else { 1 })
            .collect();
        let mut signs_by_width = HashMap::new();
        signs_by_width.insert(width, signs);
        let prism = PrismHadamardRuntime {
            enabled: true,
            block_size,
            explicit_signs: true,
            signs_by_width,
            weight_names: HashSet::new(),
            inverse_weight_names: HashSet::new(),
            gdn_v_grouped: false,
            tied_output: false,
        };

        let w: Vec<f32> = (0..width).map(|i| ((i as f32) * 0.13).sin()).collect();
        let x: Vec<f32> = (0..width).map(|i| ((i as f32) * 0.27).cos()).collect();
        let primal_dot: f32 = w.iter().zip(x.iter()).map(|(a, b)| a * b).sum();

        // Folded weight row W_f = H * (D * w), rotated activation x_f = H * (D * x).
        let mut w_f = vec![0.0f32; width];
        let mut x_f = vec![0.0f32; width];
        prism.transform_activation_into(&w, &mut w_f).unwrap();
        prism.transform_activation_into(&x, &mut x_f).unwrap();
        let folded_dot: f32 = w_f.iter().zip(x_f.iter()).map(|(a, b)| a * b).sum();
        assert!((primal_dot - folded_dot).abs() < 1e-4);

        // Inverse embedding transform D * (H * (H * (D * e))) == e.
        let mut recovered = w_f.clone();
        prism.inverse_embedding_inplace(&mut recovered).unwrap();
        for (&orig, &rec) in w.iter().zip(recovered.iter()) {
            assert!((orig - rec).abs() < 1e-5, "orig={orig} rec={rec}");
        }
    }

    #[test]
    fn micro_bonsai_supports_f32_q8_0_and_rotated_q4_0_kv_caches() {
        let prompt = "<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n";
        let opts = NativeGenOptions {
            max_tokens: 4,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // Explicitly select CPU so this test exercises the paged quantized CPU
        // KV precisions (F32 / Q8_0 / RotatedQ4_0) rather than Metal's single-CB
        // GPU F16 KV path.
        let mut e_f32 = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("f32 kv");
        let mut e_q8 = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::Q8_0),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("q8_0 kv");
        let mut e_q4 = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("rotated_q4_0 kv");

        let r_f32 = e_f32.generate(prompt, &opts).expect("f32 gen");
        let r_q8 = e_q8.generate(prompt, &opts).expect("q8 gen");
        let r_q4 = e_q4.generate(prompt, &opts).expect("q4 gen");

        assert_eq!(r_f32.kv_stats.precision, KvPrecision::F32);
        assert_eq!(r_q8.kv_stats.precision, KvPrecision::Q8_0);
        assert_eq!(r_q4.kv_stats.precision, KvPrecision::RotatedQ4_0);
        assert!(!r_f32.token_ids.is_empty());
        assert!(!r_q8.token_ids.is_empty());
        assert!(!r_q4.token_ids.is_empty());
        assert!(r_q4.kv_stats.allocated_bytes <= r_q8.kv_stats.allocated_bytes);
        assert!(r_q8.kv_stats.allocated_bytes <= r_f32.kv_stats.allocated_bytes);
    }

    #[test]
    fn micro_bonsai_cpu_vs_metal_parity_and_backend_reporting() {
        let mut cpu_engine = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            128,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("CPU Bonsai load");
        assert_eq!(cpu_engine.compute_backend(), ComputeBackendKind::CpuSimd);
        assert_eq!(
            NativeCausalModel::compute_backend(&cpu_engine),
            ComputeBackendKind::CpuSimd
        );
        assert!(!cpu_engine.uses_metal_single_cb());

        if !MetalComputeBackend::is_available() {
            // Honest error when Metal is explicitly requested on a non-Metal host.
            let err = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                128,
                Some(KvPrecision::F32),
                Some(ComputeDevicePreference::Metal),
            );
            assert!(err.is_err());
            return;
        }

        let mut metal_single_cb = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            128,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal single-CB Bonsai load");
        assert_eq!(
            metal_single_cb.compute_backend(),
            ComputeBackendKind::AppleMetal
        );
        assert_eq!(
            NativeCausalModel::compute_backend(&metal_single_cb),
            ComputeBackendKind::AppleMetal
        );
        assert!(
            metal_single_cb.uses_metal_single_cb(),
            "expected single-CB Metal decode to be active on micro-Bonsai"
        );

        let mut metal_legacy = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            128,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Metal),
            false,
        )
        .expect("Metal legacy Bonsai load");
        assert_eq!(
            metal_legacy.compute_backend(),
            ComputeBackendKind::AppleMetal
        );
        assert!(!metal_legacy.uses_metal_single_cb());

        let prompt = "<|im_start|>user\n6*7?<|im_end|>\n<|im_start|>assistant\n";
        let prompt_ids = cpu_engine.tokenizer().encode(prompt);
        let mut cpu_logits = Vec::new();
        let mut metal_scb_logits = Vec::new();
        let mut metal_leg_logits = Vec::new();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            cpu_logits = cpu_engine.forward_logits(tok, pos).unwrap().to_vec();
            metal_scb_logits = metal_single_cb.forward_logits(tok, pos).unwrap().to_vec();
            metal_leg_logits = metal_legacy.forward_logits(tok, pos).unwrap().to_vec();
        }
        let max_diff_scb = cpu_logits
            .iter()
            .zip(metal_scb_logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff_scb < 1e-3,
            "CPU vs Metal single-CB logits diverged on micro-Bonsai: max_diff={max_diff_scb:.6e}"
        );
        let max_diff_leg = cpu_logits
            .iter()
            .zip(metal_leg_logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff_leg < 1e-3,
            "CPU vs Metal legacy logits diverged on micro-Bonsai: max_diff={max_diff_leg:.6e}"
        );

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        let cpu_res = cpu_engine.generate(prompt, &opts).expect("CPU gen");
        let scb_res = metal_single_cb
            .generate(prompt, &opts)
            .expect("Metal single-CB gen");
        let leg_res = metal_legacy
            .generate(prompt, &opts)
            .expect("Metal legacy gen");
        assert_eq!(
            cpu_res.token_ids, scb_res.token_ids,
            "CPU vs Metal single-CB greedy token mismatch on micro-Bonsai"
        );
        assert_eq!(
            cpu_res.token_ids, leg_res.token_ids,
            "CPU vs Metal legacy greedy token mismatch on micro-Bonsai"
        );
        assert_eq!(scb_res.kv_stats.precision, KvPrecision::F16);
        assert!(scb_res.kv_stats.pages_allocated >= 1);
        metal_single_cb.reset_kv();
        assert_eq!(metal_single_cb.kv_stats().seq_len, 0);
        assert_eq!(metal_single_cb.kv_stats().pages_allocated, 0);
    }

    #[test]
    fn micro_bonsai_device_preference_fail_closed_auto_and_chunk_bounds() {
        use super::super::gpu_amd_mlir::AmdMlirComputeBackend;
        use super::super::gpu_cuda::CudaComputeBackend;

        // Explicit unavailable GPU preferences MUST fail closed (Slice 2 Bug 1).
        if !CudaComputeBackend::probe().is_available() {
            let err = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                64,
                Some(KvPrecision::Q8_0),
                Some(ComputeDevicePreference::Cuda),
            );
            assert!(
                err.is_err(),
                "explicit Cuda preference must fail closed when CUDA is unavailable"
            );
            let err_ord = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                64,
                Some(KvPrecision::Q8_0),
                Some(ComputeDevicePreference::CudaOrdinal(1)),
            );
            assert!(
                err_ord.is_err(),
                "explicit CudaOrdinal preference must fail closed when CUDA is unavailable"
            );
        }
        if !AmdMlirComputeBackend::probe().is_gpu_available() {
            let err = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                64,
                Some(KvPrecision::Q8_0),
                Some(ComputeDevicePreference::AmdMlir),
            );
            assert!(
                err.is_err(),
                "explicit AmdMlir preference must fail closed when AMD GPU is unavailable"
            );
        }

        // Auto resolves Metal -> CUDA -> AMD -> CPU when GPU-eligible projections exist.
        let auto_engine = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::Q8_0),
            Some(ComputeDevicePreference::Auto),
        )
        .expect("Auto Bonsai load");
        let expected_auto = if MetalComputeBackend::is_available() {
            ComputeBackendKind::AppleMetal
        } else if CudaComputeBackend::probe().is_available() {
            ComputeBackendKind::NvidiaCuda
        } else if AmdMlirComputeBackend::probe().is_gpu_available() {
            ComputeBackendKind::AmdMlirHip
        } else {
            ComputeBackendKind::CpuSimd
        };
        assert_eq!(auto_engine.compute_backend(), expected_auto);

        // Verify chunk-straddling detection math (Slice 2 Suggestion 3).
        let page = 16_384usize;
        let max_buf = 65_536u64; // 4 pages per chunk
        let region_len = 131_072usize; // 2 chunks: [0..65536) and [65536..131072)
        assert!(range_within_single_chunk(
            0, 65_536, region_len, 2, page, max_buf
        ));
        assert!(range_within_single_chunk(
            65_536, 65_536, region_len, 2, page, max_buf
        ));
        assert!(
            !range_within_single_chunk(65_000, 1024, region_len, 2, page, max_buf),
            "slice crossing chunk boundary at 65536 must be rejected"
        );
        assert!(
            !range_within_single_chunk(130_000, 2048, region_len, 2, page, max_buf),
            "slice overflowing region_len must be rejected"
        );
    }

    #[test]
    fn micro_bonsai_batched_prefill_matches_single_token_prefill() {
        // Prompt with >= 22 tokens so CPU (B=8 -> 8+8+tail) and Metal (B=16 -> 16+tail)
        // both exercise multiple chunks and tail handling.
        let prompt =
            "<|im_start|>user\nCompute 6*7+13-5 step by step!<|im_end|>\n<|im_start|>assistant\n";
        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        let check_engine = |mut single_eng: NativeBonsaiEngine,
                            mut batch_eng: NativeBonsaiEngine,
                            label: &str| {
            let prompt_ids = single_eng.tokenizer().encode(prompt);
            assert!(
                prompt_ids.len() >= 20,
                "{label}: prompt should have >= 20 tokens to cover multi-chunk batching, got {}",
                prompt_ids.len()
            );

            // Reference: strict token-by-token forward_logits.
            let mut single_logits = Vec::new();
            for (pos, &tok) in prompt_ids.iter().enumerate() {
                single_logits = single_eng.forward_logits(tok, pos).unwrap().to_vec();
            }

            // Batched prefill over the full prompt.
            batch_eng
                .forward_prefill_tokens(&prompt_ids, 0, true)
                .unwrap();
            let batch_logits = batch_eng.scratch.logits.clone();

            let max_diff = single_logits
                .iter()
                .zip(batch_logits.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-3,
                "{label}: batched prefill vs single-token prefill logits diverged: max_diff={max_diff:.6e}"
            );

            // Decode greedy continuation from both states and verify 100% identical tokens!
            let mut rng_s = SplitMix64::new(opts.seed);
            let mut rng_b = SplitMix64::new(opts.seed);
            let mut tok_s = sample_logits(&single_logits, &opts, &mut rng_s);
            let mut tok_b = sample_logits(&batch_logits, &opts, &mut rng_b);
            let mut ids_s = vec![tok_s];
            let mut ids_b = vec![tok_b];
            for step in 0..5 {
                let pos = prompt_ids.len() + step;
                let ls = single_eng.forward_logits(tok_s, pos).unwrap().to_vec();
                let lb = batch_eng.forward_logits(tok_b, pos).unwrap().to_vec();
                tok_s = sample_logits(&ls, &opts, &mut rng_s);
                tok_b = sample_logits(&lb, &opts, &mut rng_b);
                ids_s.push(tok_s);
                ids_b.push(tok_b);
            }
            assert_eq!(
                ids_s, ids_b,
                "{label}: batched prefill greedy tokens != single-token prefill greedy tokens"
            );
        };

        // 1. CPU B=8 batched prefill vs single-token prefill.
        let cpu_single = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            128,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("CPU single engine");
        let cpu_batch = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            128,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("CPU batch engine");
        check_engine(cpu_single, cpu_batch, "CPU B=8");

        // 2. Metal single-CB B=16 batched prefill vs single-token prefill (on macOS Metal).
        if MetalComputeBackend::is_available() {
            let metal_single = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
                build_micro_bonsai_gguf(),
                128,
                Some(KvPrecision::F32),
                Some(ComputeDevicePreference::Metal),
                true,
            )
            .expect("Metal single engine");
            let metal_batch = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
                build_micro_bonsai_gguf(),
                128,
                Some(KvPrecision::F32),
                Some(ComputeDevicePreference::Metal),
                true,
            )
            .expect("Metal batch engine");
            assert!(metal_batch.uses_metal_single_cb());
            check_engine(metal_single, metal_batch, "Metal single-CB B=16");
        }
    }

    #[test]
    fn micro_bonsai_prefix_reuse_continuation_and_checkpoint_restore_bit_exact() {
        let run_prefix_suite = |pref: ComputeDevicePreference, label: &str| {
            let mut cached = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                256,
                Some(KvPrecision::F32),
                Some(pref),
            )
            .expect("load cached engine");
            let mut cold = NativeBonsaiEngine::from_gguf_with_kv_and_device(
                build_micro_bonsai_gguf(),
                256,
                Some(KvPrecision::F32),
                Some(pref),
            )
            .expect("load cold engine");

            assert!(cached.supports_prefix_cache());
            assert_eq!(cached.cached_prefix_len(), 0);

            // Turn 1: cold prompt prefill + generate 4 greedy tokens.
            let prompt1 = "<|im_start|>user\n6*7?<|im_end|>\n<|im_start|>assistant\n";
            let prompt1_ids = cached.tokenizer().encode(prompt1);
            let (t1_cached, reuse1) = cached
                .generate_streaming_with_prefix_reuse(prompt1, 4, 0.0, 20, 0.95, 42, &mut |_| true)
                .expect("turn 1 cached");
            let t1_cold = cold
                .generate_streaming(
                    prompt1,
                    &NativeGenOptions {
                        max_tokens: 4,
                        temperature: 0.0,
                        top_k: 20,
                        top_p: 0.95,
                        seed: 42,
                        ..NativeGenOptions::default()
                    },
                    |_| true,
                )
                .expect("turn 1 cold");
            assert_eq!(reuse1, 0, "{label}: turn 1 must be a cold miss");
            assert_eq!(t1_cached.token_ids, t1_cold.token_ids);
            let cached_after_t1 = cached.cached_prefix_len();
            assert!(
                cached_after_t1 >= prompt1_ids.len(),
                "{label}: cached_prefix_len should retain Turn 1 prompt (+ fed decode tokens)"
            );

            // Turn 2: EXACT-LENGTH CONTINUATION!
            // Build a follow-up prompt whose exact prefix matches every token resident in
            // `cached` (all of prompt1 + the decode tokens already fed into KV/GDN).
            let fed_gen_tokens = cached.prefix_cache.cached_tokens[prompt1_ids.len()..].to_vec();
            let mut fed_bytes = Vec::new();
            for &id in &fed_gen_tokens {
                cached
                    .tokenizer()
                    .decode_token_bytes(id, false, &mut fed_bytes);
            }
            let fed_str = String::from_utf8(fed_bytes).expect("ASCII test vocab");
            let prompt2 = format!(
                "{prompt1}{fed_str}<|im_end|>\n<|im_start|>user\nnext?<|im_end|>\n<|im_start|>assistant\n"
            );
            let prompt2_ids = cached.tokenizer().encode(&prompt2);
            assert!(
                prompt2_ids.starts_with(&cached.prefix_cache.cached_tokens),
                "{label}: Turn 2 prompt must start with exact live cached tokens"
            );

            let (t2_cached, reuse2) = cached
                .generate_streaming_with_prefix_reuse(&prompt2, 5, 0.0, 20, 0.95, 42, &mut |_| true)
                .expect("turn 2 cached");
            let t2_cold = cold
                .generate_streaming(
                    &prompt2,
                    &NativeGenOptions {
                        max_tokens: 5,
                        temperature: 0.0,
                        top_k: 20,
                        top_p: 0.95,
                        seed: 42,
                        ..NativeGenOptions::default()
                    },
                    |_| true,
                )
                .expect("turn 2 cold");
            assert_eq!(
                reuse2, cached_after_t1,
                "{label}: Turn 2 must reuse ALL {cached_after_t1} live tokens via exact continuation"
            );
            assert_eq!(
                t2_cached.token_ids, t2_cold.token_ids,
                "{label}: exact-length continuation output must be 100% bit-exact identical to cold prefill"
            );

            // Turn 3: CHECKPOINT RESTORE (branch right after Turn 2's prompt end!).
            // Diverges from Turn 2's generated tokens, so live continuation misses,
            // and the engine MUST restore Turn 2's prompt-end checkpoint (`prompt2_ids.len()`).
            let prompt3 = format!("{prompt2}alt!");
            let (t3_cached, reuse3) = cached
                .generate_streaming_with_prefix_reuse(&prompt3, 5, 0.0, 20, 0.95, 42, &mut |_| true)
                .expect("turn 3 cached");
            let t3_cold = cold
                .generate_streaming(
                    &prompt3,
                    &NativeGenOptions {
                        max_tokens: 5,
                        temperature: 0.0,
                        top_k: 20,
                        top_p: 0.95,
                        seed: 42,
                        ..NativeGenOptions::default()
                    },
                    |_| true,
                )
                .expect("turn 3 cold");
            assert_eq!(
                reuse3,
                prompt2_ids.len(),
                "{label}: Turn 3 must restore Turn 2's prompt-end checkpoint ({} tokens)",
                prompt2_ids.len()
            );
            assert_eq!(
                t3_cached.token_ids, t3_cold.token_ids,
                "{label}: checkpoint-restored branch must be 100% bit-exact identical to cold prefill"
            );

            // Turn 4: Exact identical prompt retry via checkpoint restore (100% prompt hit!).
            let prompt3_len = cached.tokenizer().encode(&prompt3).len();
            let (t4_cached, reuse4) = cached
                .generate_streaming_with_prefix_reuse(&prompt3, 5, 0.0, 20, 0.95, 42, &mut |_| true)
                .expect("turn 4 exact prompt retry");
            assert_eq!(
                reuse4, prompt3_len,
                "{label}: exact prompt retry must reuse all {prompt3_len} prompt tokens"
            );
            assert_eq!(
                t4_cached.token_ids, t3_cold.token_ids,
                "{label}: exact prompt retry must be 100% bit-exact identical to cold prefill"
            );

            // Turn 5: Completely unrelated prompt (cache miss -> clean reset + cold prefill).
            let prompt5 = "<|im_start|>user\nunrelated<|im_end|>\n<|im_start|>assistant\n";
            let (t5_cached, reuse5) = cached
                .generate_streaming_with_prefix_reuse(prompt5, 4, 0.0, 20, 0.95, 42, &mut |_| true)
                .expect("turn 5 miss");
            let t5_cold = cold
                .generate_streaming(
                    prompt5,
                    &NativeGenOptions {
                        max_tokens: 4,
                        temperature: 0.0,
                        top_k: 20,
                        top_p: 0.95,
                        seed: 42,
                        ..NativeGenOptions::default()
                    },
                    |_| true,
                )
                .expect("turn 5 cold");
            assert_eq!(
                reuse5, 0,
                "{label}: unrelated prompt must report 0 reused tokens"
            );
            assert_eq!(t5_cached.token_ids, t5_cold.token_ids);

            // Explicit reset_kv() frees retained prefix tokens and bounded checkpoint.
            cached.reset_kv();
            assert_eq!(cached.cached_prefix_len(), 0);
            assert!(cached.prefix_cache.checkpoint.is_none());
        };

        run_prefix_suite(ComputeDevicePreference::Cpu, "CPU");
        if MetalComputeBackend::is_available() {
            run_prefix_suite(ComputeDevicePreference::Metal, "Metal single-CB");
        }
    }

    #[test]
    fn micro_bonsai_metal_single_cb_rotated_q4_gpu_kv_matches_cpu_and_saves_memory() {
        let max_ctx = 128usize;
        let prompt =
            "<|im_start|>user\nCompute 6*7+13-5 step by step!<|im_end|>\n<|im_start|>assistant\n";
        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        let mut cpu_q4 = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            max_ctx,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Cpu),
        )
        .expect("CPU RotatedQ4_0 Bonsai load");
        assert_eq!(cpu_q4.kv_stats().precision, KvPrecision::RotatedQ4_0);
        assert!(!cpu_q4.uses_metal_single_cb());

        let prompt_ids = cpu_q4.tokenizer().encode(prompt);
        assert!(
            prompt_ids.len() >= 20,
            "prompt should exercise multi-chunk prefill, got {} tokens",
            prompt_ids.len()
        );

        let mut cpu_logits = Vec::new();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            cpu_logits = cpu_q4.forward_logits(tok, pos).unwrap().to_vec();
        }
        let cpu_gen = cpu_q4.generate(prompt, &opts).expect("CPU RotatedQ4_0 gen");
        assert_eq!(cpu_gen.kv_stats.precision, KvPrecision::RotatedQ4_0);

        if !MetalComputeBackend::is_available() {
            return;
        }

        let mut metal_q4 = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            max_ctx,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal single-CB RotatedQ4_0 Bonsai load");
        assert!(
            metal_q4.uses_metal_single_cb(),
            "expected single-CB Metal decode with RotatedQ4_0 GPU KV"
        );
        assert_eq!(metal_q4.kv_stats().precision, KvPrecision::RotatedQ4_0);

        let mut metal_f16 = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            max_ctx,
            Some(KvPrecision::F16),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal single-CB F16 Bonsai load");
        assert!(metal_f16.uses_metal_single_cb());
        assert_eq!(metal_f16.kv_stats().precision, KvPrecision::F16);

        // 1. Single-token prefill parity: Metal RotatedQ4_0 vs CPU RotatedQ4_0.
        let mut metal_q4_single_logits = Vec::new();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            metal_q4_single_logits = metal_q4.forward_logits(tok, pos).unwrap().to_vec();
        }
        let _ = metal_f16.forward_logits(prompt_ids[0], 0).unwrap();

        let q4_stats = metal_q4.kv_stats();
        let f16_stats = metal_f16.kv_stats();
        assert_eq!(q4_stats.precision, KvPrecision::RotatedQ4_0);
        assert_eq!(f16_stats.precision, KvPrecision::F16);

        // 2. Exact GPU KV buffer memory savings (~3.56x smaller than F16).
        let q4_gpu_kv_bytes = q4_stats
            .allocated_bytes
            .saturating_sub(q4_stats.recurrent_state_bytes);
        let f16_gpu_kv_bytes = f16_stats
            .allocated_bytes
            .saturating_sub(f16_stats.recurrent_state_bytes);
        let cfg = metal_q4.config();
        let expected_q4_kv_bytes = cfg.num_full_attention_layers()
            * 2
            * max_ctx
            * cfg.n_head_kv
            * kv_q4_rot_head_bytes(cfg.head_dim_k);
        let expected_f16_kv_bytes = cfg.num_full_attention_layers()
            * 2
            * max_ctx
            * cfg.n_head_kv
            * cfg.head_dim_k
            * std::mem::size_of::<u16>();
        assert_eq!(q4_gpu_kv_bytes, expected_q4_kv_bytes);
        assert_eq!(f16_gpu_kv_bytes, expected_f16_kv_bytes);
        assert!(
            q4_gpu_kv_bytes < f16_gpu_kv_bytes,
            "RotatedQ4_0 GPU KV ({q4_gpu_kv_bytes} B) must be strictly smaller than F16 ({f16_gpu_kv_bytes} B)"
        );
        let savings_ratio = (f16_gpu_kv_bytes as f64) / (q4_gpu_kv_bytes as f64);
        assert!(
            savings_ratio > 3.5,
            "expected ~3.56x GPU KV compression over F16, got {savings_ratio:.3}x"
        );
        assert!(
            q4_stats.allocated_bytes < f16_stats.allocated_bytes,
            "total allocated_bytes must reflect 4-bit GPU KV savings"
        );

        let cpu_vs_metal_diff = cpu_logits
            .iter()
            .zip(metal_q4_single_logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            cpu_vs_metal_diff < 5e-2,
            "CPU vs Metal single-CB RotatedQ4_0 logits diverged: max_diff={cpu_vs_metal_diff:.6e}"
        );

        // 3. Batched prefill (B=16 + tail) vs single-token prefill parity on Metal RotatedQ4_0.
        let mut metal_q4_batch = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            max_ctx,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal single-CB RotatedQ4_0 batch engine");
        metal_q4_batch
            .forward_prefill_tokens(&prompt_ids, 0, true)
            .unwrap();
        let batch_vs_single_diff = metal_q4_single_logits
            .iter()
            .zip(metal_q4_batch.scratch.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            batch_vs_single_diff < 1e-3,
            "Metal RotatedQ4_0 batched vs single-token prefill diverged: max_diff={batch_vs_single_diff:.6e}"
        );

        // 4. End-to-end greedy decode parity: Metal RotatedQ4_0 matches CPU RotatedQ4_0.
        let metal_gen = metal_q4
            .generate(prompt, &opts)
            .expect("Metal RotatedQ4_0 gen");
        assert_eq!(metal_gen.kv_stats.precision, KvPrecision::RotatedQ4_0);
        assert_eq!(
            cpu_gen.token_ids, metal_gen.token_ids,
            "CPU vs Metal single-CB RotatedQ4_0 greedy token mismatch"
        );

        // 5. Multi-turn prefix reuse + checkpoint restore on Metal RotatedQ4_0 (bit-exact vs cold).
        let mut cached = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            256,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal RotatedQ4_0 cached engine");
        let mut cold = NativeBonsaiEngine::from_gguf_with_kv_and_device_inner(
            build_micro_bonsai_gguf(),
            256,
            Some(KvPrecision::RotatedQ4_0),
            Some(ComputeDevicePreference::Metal),
            true,
        )
        .expect("Metal RotatedQ4_0 cold engine");

        let p1 = "<|im_start|>user\n6*7?<|im_end|>\n<|im_start|>assistant\n";
        let p1_ids = cached.tokenizer().encode(p1);
        let (t1_cached, reuse1) = cached
            .generate_streaming_with_prefix_reuse(p1, 4, 0.0, 20, 0.95, 42, &mut |_| true)
            .expect("q4 turn 1");
        let t1_cold = cold
            .generate_streaming(
                p1,
                &NativeGenOptions {
                    max_tokens: 4,
                    temperature: 0.0,
                    top_k: 20,
                    top_p: 0.95,
                    seed: 42,
                    ..NativeGenOptions::default()
                },
                |_| true,
            )
            .expect("q4 turn 1 cold");
        assert_eq!(reuse1, 0);
        assert_eq!(t1_cached.token_ids, t1_cold.token_ids);
        assert_eq!(t1_cached.kv_stats.precision, KvPrecision::RotatedQ4_0);

        // Exact-length continuation.
        let cached_after_t1 = cached.cached_prefix_len();
        let fed_tokens = cached.prefix_cache.cached_tokens[p1_ids.len()..].to_vec();
        let mut fed_bytes = Vec::new();
        for &id in &fed_tokens {
            cached
                .tokenizer()
                .decode_token_bytes(id, false, &mut fed_bytes);
        }
        let fed_str = String::from_utf8(fed_bytes).expect("ASCII test vocab");
        let p2 = format!(
            "{p1}{fed_str}<|im_end|>\n<|im_start|>user\nnext?<|im_end|>\n<|im_start|>assistant\n"
        );
        let p2_ids = cached.tokenizer().encode(&p2);
        let (t2_cached, reuse2) = cached
            .generate_streaming_with_prefix_reuse(&p2, 5, 0.0, 20, 0.95, 42, &mut |_| true)
            .expect("q4 turn 2");
        let t2_cold = cold
            .generate_streaming(
                &p2,
                &NativeGenOptions {
                    max_tokens: 5,
                    temperature: 0.0,
                    top_k: 20,
                    top_p: 0.95,
                    seed: 42,
                    ..NativeGenOptions::default()
                },
                |_| true,
            )
            .expect("q4 turn 2 cold");
        assert_eq!(reuse2, cached_after_t1);
        assert_eq!(t2_cached.token_ids, t2_cold.token_ids);
        assert_eq!(t2_cached.kv_stats.precision, KvPrecision::RotatedQ4_0);

        // Checkpoint restore branch from Turn 2 prompt end.
        let p3 = format!("{p2}alt!");
        let (t3_cached, reuse3) = cached
            .generate_streaming_with_prefix_reuse(&p3, 5, 0.0, 20, 0.95, 42, &mut |_| true)
            .expect("q4 turn 3 checkpoint restore");
        let t3_cold = cold
            .generate_streaming(
                &p3,
                &NativeGenOptions {
                    max_tokens: 5,
                    temperature: 0.0,
                    top_k: 20,
                    top_p: 0.95,
                    seed: 42,
                    ..NativeGenOptions::default()
                },
                |_| true,
            )
            .expect("q4 turn 3 cold");
        assert_eq!(reuse3, p2_ids.len());
        assert_eq!(t3_cached.token_ids, t3_cold.token_ids);
        assert_eq!(t3_cached.kv_stats.precision, KvPrecision::RotatedQ4_0);

        // Reset reclaims 4-bit GPU KV buffers cleanly.
        cached.reset_kv();
        assert_eq!(cached.kv_stats().seq_len, 0);
        assert_eq!(cached.kv_stats().pages_allocated, 0);
        assert_eq!(cached.kv_stats().precision, KvPrecision::RotatedQ4_0);
        assert_eq!(
            cached.kv_stats().allocated_bytes,
            cached.kv_stats().recurrent_state_bytes
        );
    }

    #[test]
    fn bonsai_imrope_cache_bits_and_stochastic_sampling_parity() {
        let mut warm = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .unwrap();
        let mut cold = NativeBonsaiEngine::from_gguf_with_kv_and_device(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::F32),
            Some(ComputeDevicePreference::Cpu),
        )
        .unwrap();

        let opts = NativeGenOptions {
            max_tokens: 5,
            temperature: 0.7,
            top_k: 8,
            top_p: 0.9,
            seed: 55,
            ..NativeGenOptions::default()
        };
        let p1 = "<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n";
        let p2 = "<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\nok";
        let _ = warm
            .generate_streaming_with_prefix_reuse(p1, 5, 0.7, 8, 0.9, 55, &mut |_| true)
            .unwrap();
        let cap = warm.scratch.sampling.candidates.capacity();
        assert!(cap >= warm.config().vocab_size);
        let (warm_r, reused) = warm
            .generate_streaming_with_prefix_reuse(p2, 5, 0.7, 8, 0.9, 55, &mut |_| true)
            .unwrap();
        assert!(reused > 0);
        assert_eq!(warm.scratch.sampling.candidates.capacity(), cap);
        let cold_r = cold.generate_streaming(p2, &opts, |_| true).unwrap();
        assert_eq!(warm_r.token_ids, cold_r.token_ids);

        // Verify cached IMROPE cos/sin matches direct fill_imrope_cos_sin bit-for-bit.
        let half = warm.config().rope_dim / 2;
        let mut ref_cos = vec![0.0f32; half];
        let mut ref_sin = vec![0.0f32; half];
        for pos in 0..8usize {
            if let Some((cos, sin)) = warm.rope_cache.get(pos) {
                fill_imrope_cos_sin(
                    pos,
                    &warm.inv_freq,
                    warm.config().rope_sections,
                    &mut ref_cos,
                    &mut ref_sin,
                );
                for i in 0..half {
                    assert_eq!(cos[i].to_bits(), ref_cos[i].to_bits());
                    assert_eq!(sin[i].to_bits(), ref_sin[i].to_bits());
                }
            }
        }
    }

    #[test]
    fn bonsai_constructors_reject_zero_requested_max_context() {
        let gguf = build_micro_bonsai_gguf();
        assert!(
            BonsaiConfig::from_gguf(&gguf, 0).is_err(),
            "BonsaiConfig::from_gguf must reject requested_max_context == 0"
        );
        for kv in [Some(KvPrecision::Q8_0), None] {
            let g = build_micro_bonsai_gguf();
            assert!(
                NativeBonsaiEngine::from_gguf_with_kv(g, 0, kv).is_err(),
                "NativeBonsaiEngine::from_gguf_with_kv must reject max_context == 0 (kv={kv:?})"
            );
        }
    }

    #[test]
    fn bonsai_missing_or_zero_context_length_stays_unmeasured() {
        for ctx in [None, Some(0)] {
            let gguf = build_micro_bonsai_gguf_with_ctx(ctx);
            let cfg = BonsaiConfig::from_gguf(&gguf, 64).expect("parse BonsaiConfig");
            assert_eq!(cfg.context_length_train, None);
            assert_eq!(cfg.max_context, 64);

            let engine =
                NativeBonsaiEngine::from_gguf_with_kv_opts(gguf, 64, Some(KvPrecision::Q8_0), true)
                    .expect("explicit ctx allowed when GGUF context_length unmeasured");
            assert_eq!(engine.config().context_length_train, None);
            assert_eq!(engine.max_context(), 64);
            assert_eq!(NativeCausalModel::measured_max_context(&engine), None);
        }

        let measured_gguf = build_micro_bonsai_gguf_with_ctx(Some(1024));
        let measured_engine =
            NativeBonsaiEngine::from_gguf_with_kv(measured_gguf, 64, Some(KvPrecision::Q8_0))
                .expect("load measured micro bonsai");
        assert_eq!(measured_engine.config().context_length_train, Some(1024));
        assert_eq!(
            NativeCausalModel::measured_max_context(&measured_engine),
            Some(64)
        );
    }

    #[test]
    fn bonsai_supports_native_prefill_cancellation_and_resets_kv_on_mid_prefill_cancel() {
        let gguf = build_micro_bonsai_gguf_with_ctx(Some(128));
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro bonsai");

        assert!(NativeCausalModel::supports_native_prefill_cancellation(
            &engine
        ));

        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            1,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("seed prefix cache");
        assert!(NativeCausalModel::cached_prefix_len(&engine) > 0);

        let cancel = std::sync::atomic::AtomicBool::new(true);
        let long_prompt = "hello world ".repeat(8);
        let err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            &long_prompt,
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &cancel,
            None,
            &mut noop,
        )
        .expect_err("cancelled prefill must abort");
        assert!(
            matches!(
                err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
                Some(super::super::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected error: {err:?}"
        );
        assert_eq!(
            NativeCausalModel::cached_prefix_len(&engine),
            0,
            "prefill cancellation must reset KV cache cleanly"
        );
    }

    #[test]
    fn bonsai_cancels_after_first_prefill_batch_and_leaves_kv_consistent() {
        let gguf = build_micro_bonsai_gguf_with_ctx(Some(128));
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro bonsai");

        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            1,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("seed prefix cache");
        assert!(NativeCausalModel::cached_prefix_len(&engine) > 0);

        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_for_hook = std::sync::Arc::clone(&cancel);
        let observed_batches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed_for_hook = std::sync::Arc::clone(&observed_batches);
        engine.on_prefill_batch_complete = Some(Box::new(move |batch_idx| {
            observed_for_hook.fetch_add(1, Ordering::SeqCst);
            if batch_idx == 1 {
                cancel_for_hook.store(true, Ordering::SeqCst);
            }
        }));

        let long_prompt = format!("hello world{}", "abcdefghij".repeat(4));
        let uncached = engine
            .tokenizer()
            .encode(&long_prompt)
            .len()
            .saturating_sub(NativeCausalModel::cached_prefix_len(&engine));
        assert!(
            uncached > 2 * CPU_PREFILL_BATCH_SIZE,
            "expected > 2 prefill batches, got {uncached} uncached tokens"
        );

        let err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            &long_prompt,
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &cancel,
            None,
            &mut noop,
        )
        .expect_err("mid-prefill cancellation after batch 1 must abort");
        assert!(
            matches!(
                err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
                Some(super::super::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected error: {err:?}"
        );
        assert!(cancel.load(Ordering::SeqCst));
        assert_eq!(observed_batches.load(Ordering::SeqCst), 1);
        assert_eq!(engine.last_prefill_batches_executed, 1);
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);

        engine.on_prefill_batch_complete = None;
        let (recovered, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            2,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("subsequent generation after mid-prefill cancellation must succeed");
        assert!(!recovered.token_ids.is_empty());

        // Single-batch (<= 16 tokens) / final-batch cancellation must also abort and reset KV.
        let single_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let single_cancel_hook = std::sync::Arc::clone(&single_cancel);
        engine.on_prefill_batch_complete = Some(Box::new(move |_batch_idx| {
            single_cancel_hook.store(true, Ordering::SeqCst);
        }));
        let single_err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            "hello world abc",
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &single_cancel,
            None,
            &mut noop,
        )
        .expect_err("single/final-batch prefill cancellation must return Err(Cancelled)");
        assert!(matches!(
            single_err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
            Some(super::super::native_server::NativeInferenceError::Cancelled(_))
        ));
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);
        engine.on_prefill_batch_complete = None;
    }

    #[test]
    fn non_finite_logits_step0_and_midstream_return_typed_fault_in_bonsai() {
        let gguf = build_micro_bonsai_gguf_with_ctx(Some(128));
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro bonsai");
        engine.gpu = None;

        let opts = NativeGenOptions {
            max_tokens: 4,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: true,
            stop_token_ids: Vec::new(),
        };
        let mut inject_step1_inf = |logits: &mut [f32], prev: Option<u32>| {
            if prev.is_some() {
                logits.fill(f32::NEG_INFINITY);
            }
        };
        let mut noop = |_s: &str| true;
        let mid_err = engine
            .generate_streaming_internal_cancellable(
                "hello",
                &opts,
                &mut noop,
                true,
                Some(&mut inject_step1_inf),
                None,
            )
            .expect_err("mid-stream non-finite logits must error in Bonsai");
        assert!(mid_err.to_string().contains("decode step 1"), "{mid_err}");
        assert!(mid_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);

        engine.output_norm.fill(f32::NAN);
        let step0_err = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello",
            4,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect_err("step-0 non-finite logits must error in Bonsai");
        assert!(
            step0_err.to_string().contains("decode step 0"),
            "{step0_err}"
        );
        assert!(step0_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
    }

    #[test]
    fn bonsai_short_budget_closes_empty_think_and_preserves_wire_control_tokens() {
        assert!(should_suppress_bonsai_thinking(None, 32));
        assert!(should_suppress_bonsai_thinking(None, 64));
        assert!(should_suppress_bonsai_thinking(None, 128));
        assert!(!should_suppress_bonsai_thinking(None, 129));
        assert!(!should_suppress_bonsai_thinking(None, 512));
        assert!(should_suppress_bonsai_thinking(Some(false), 512));
        assert!(!should_suppress_bonsai_thinking(Some(true), 64));

        let msgs = vec![NativeChatMessage::new(
            "user",
            "Calculate 17 * 23. Return only the number.",
        )];
        let p_short = format_bonsai_chat_prompt(&msgs, None, None, 64);
        assert!(
            p_short.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"),
            "short-budget Bonsai prompt must close empty <think>: {p_short}"
        );
        let p_disabled = format_bonsai_chat_prompt(&msgs, None, Some(false), 512);
        assert!(
            p_disabled.ends_with("<|im_start|>assistant\n<think>\n\n</think>\n\n"),
            "enable_thinking=false Bonsai prompt must close empty <think>: {p_disabled}"
        );
        let p_normal = format_bonsai_chat_prompt(&msgs, None, None, 512);
        assert!(
            p_normal.ends_with("<|im_start|>assistant\n"),
            "normal-budget Bonsai prompt must leave thinking open to model: {p_normal}"
        );
        let p_forced_on = format_bonsai_chat_prompt(&msgs, None, Some(true), 64);
        assert!(
            p_forced_on.ends_with("<|im_start|>assistant\n"),
            "explicit enable_thinking=true must not suppress thinking: {p_forced_on}"
        );

        let gguf = build_micro_bonsai_gguf_with_ctx(Some(128));
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro bonsai");
        for wire_tok in ["<think>", "</think>", "<tool_call>", "</tool_call>"] {
            let tid = engine.tokenizer.tokens.len() as u32;
            engine.tokenizer.tokens.push(wire_tok.to_string());
            engine.tokenizer.token_types.push(TOKEN_TYPE_CONTROL);
            assert!(
                is_bonsai_wire_special_token(&engine.tokenizer, tid),
                "expected `{wire_tok}` to be recognized as Bonsai wire special token"
            );
            let mut decoded = Vec::new();
            engine.tokenizer.decode_token_bytes(
                tid,
                is_bonsai_wire_special_token(&engine.tokenizer, tid),
                &mut decoded,
            );
            assert_eq!(std::str::from_utf8(&decoded).unwrap(), wire_tok);
        }
    }

    #[test]
    fn bonsai_step0_immediate_eog_recovery_enforces_margin_and_non_flat_distribution_fail_closed() {
        // 1. Direct pure predicate checks across narrow margin, wide margin, and flat/degenerate distributions.
        let mut narrow_logits = vec![1.0f32; 8];
        narrow_logits[2] = 8.1; // best non-EOG
        narrow_logits[7] = 8.4; // EOG (margin = 0.3 <= 2.5)
        assert!(should_recover_step0_immediate_eog(
            &narrow_logits,
            7,
            |id| id == 7
        ));

        // Exact boundary `margin == 2.5` recovers; `margin > 2.5` fails closed.
        let mut exact_boundary = narrow_logits.clone();
        exact_boundary[7] = 8.1 + STEP0_EOG_RECOVERY_MAX_MARGIN;
        assert!(should_recover_step0_immediate_eog(
            &exact_boundary,
            7,
            |id| id == 7
        ));

        let mut wide_logits = vec![1.0f32; 8];
        wide_logits[2] = 8.1;
        wide_logits[7] = 14.0; // margin = 5.9 > 2.5 -> legitimate immediate stop!
        assert!(!should_recover_step0_immediate_eog(
            &wide_logits,
            7,
            |id| id == 7
        ));

        let flat_zeros = vec![0.0f32; 8];
        assert!(!should_recover_step0_immediate_eog(&flat_zeros, 7, |id| id == 7));

        let mut near_flat = vec![3.0f32; 8];
        near_flat[2] = 3.0 + 5e-5; // spread <= 1e-4
        near_flat[7] = 3.1;
        assert!(!should_recover_step0_immediate_eog(&near_flat, 7, |id| {
            id == 7
        }));

        // Fewer than 2 finite non-stop tokens -> fail closed.
        let single_non_eog = vec![f32::NEG_INFINITY, 8.1, 8.3];
        assert!(!should_recover_step0_immediate_eog(
            &single_non_eog,
            2,
            |id| id == 2
        ));

        // 2. End-to-end `NativeBonsaiEngine` step-0 generation verification on micro Bonsai GGUF:
        let gguf = build_micro_bonsai_gguf_with_ctx(Some(128));
        let mut engine = NativeBonsaiEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro bonsai");
        engine.gpu = None;

        let eog_id = *engine.tokenizer.eog_ids().first().expect("bonsai eog id");
        let target_tok: u32 = (0..engine.tokenizer.tokens.len() as u32)
            .find(|&id| {
                !engine.tokenizer.is_eog(id) && engine.tokenizer.tokens[id as usize].as_str() == "3"
            })
            .unwrap_or(0);
        assert!(!engine.tokenizer.is_eog(target_tok));

        // Prime prefix cache for `"hi"` with `max_tokens = 0` so we can inject exact step-0 logits
        // cleanly via the retained prompt state.
        let prime_opts = NativeGenOptions {
            max_tokens: 0,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let gen_opts = NativeGenOptions {
            max_tokens: 1,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let mut noop = |_s: &str| true;

        // Case A: Narrow margin (`eog_logit = 8.4`, `max_non_eog = 8.1`, spread `> 1e-4`)
        // -> recovers `target_tok` at step 0!
        engine.reset_kv();
        engine
            .generate_streaming_internal_cancellable("hi", &prime_opts, &mut noop, true, None, None)
            .expect("prime prefill narrow");
        engine.scratch.logits.fill(1.0);
        engine.scratch.logits[target_tok as usize] = 8.1;
        engine.scratch.logits[eog_id as usize] = 8.4;
        engine.prefix_cache.last_logits_valid = true;
        let (res_narrow, _, _) = engine
            .generate_streaming_internal_cancellable("hi", &gen_opts, &mut noop, true, None, None)
            .expect("narrow margin step-0 recovery");
        assert_eq!(res_narrow.token_ids, vec![target_tok]);
        assert_eq!(res_narrow.text, "3");

        // Case B: Wide margin (`eog_logit = 14.0`, `max_non_eog = 8.1`, `margin = 5.9 > 2.5`)
        // -> does NOT mask EOG (legitimate immediate stop with 0 tokens)!
        engine.reset_kv();
        engine
            .generate_streaming_internal_cancellable("hi", &prime_opts, &mut noop, true, None, None)
            .expect("prime prefill wide");
        engine.scratch.logits.fill(1.0);
        engine.scratch.logits[target_tok as usize] = 8.1;
        engine.scratch.logits[eog_id as usize] = 14.0;
        engine.prefix_cache.last_logits_valid = true;
        let (res_wide, _, _) = engine
            .generate_streaming_internal_cancellable("hi", &gen_opts, &mut noop, true, None, None)
            .expect("wide margin immediate stop");
        assert!(
            res_wide.token_ids.is_empty(),
            "wide EOG margin must not mask EOG, got {:?}",
            res_wide.token_ids
        );
        assert_eq!(res_wide.finish_reason, "stop");

        // Case C: Flat/degenerate distribution (`all 0.0`) -> does NOT mask EOG (fails closed with 0 tokens)!
        engine.reset_kv();
        engine
            .generate_streaming_internal_cancellable("hi", &prime_opts, &mut noop, true, None, None)
            .expect("prime prefill flat");
        engine.scratch.logits.fill(0.0);
        engine.prefix_cache.last_logits_valid = true;
        let flat_opts = NativeGenOptions {
            stop_token_ids: vec![0],
            ..gen_opts
        };
        let (res_flat, _, _) = engine
            .generate_streaming_internal_cancellable("hi", &flat_opts, &mut noop, true, None, None)
            .expect("flat distribution immediate stop");
        assert!(
            res_flat.token_ids.is_empty(),
            "flat zeroed logits must never mask stop token, got {:?}",
            res_flat.token_ids
        );
        assert_eq!(res_flat.finish_reason, "stop");
    }
}
