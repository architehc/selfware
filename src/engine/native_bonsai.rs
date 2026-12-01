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
use std::thread;
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::gguf_loader::{GgufArray, GgufModelFile, GgufTokenizer, GgufValue};
use super::gguf_preflight::GgmlType;
use super::hardware_probe::probe_hardware;
use super::k_quants::{dequantize_row, matvec_parallel, row_byte_size};
use super::kv_cache::{recommend_kv_precision, KvCache, KvCacheStats, KvLayerSpec, KvPrecision};
use super::native_gemma3::{NativeGenOptions, NativeGenResult};
use super::native_server::{NativeCausalModel, NativeStreamResult};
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
    pub context_length_train: usize,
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

        let context_length_train = gguf
            .kv_u32("qwen35.context_length")
            .map(|v| v as usize)
            .unwrap_or(262_144)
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

#[derive(Debug, Clone)]
struct MatrixRef {
    range: Range<usize>,
    qtype: GgmlType,
    in_cols: usize,
    out_rows: usize,
    row_bytes: usize,
    hadamard: bool,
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
        })
    }
}

fn load_f32_vector(gguf: &GgufModelFile, name: &str, expected_len: usize) -> Result<Vec<f32>> {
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

fn load_conv1d_weights(
    gguf: &GgufModelFile,
    name: &str,
    conv_kernel: usize,
    conv_channels: usize,
) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 2
            && info.dims[0] == conv_kernel as u64
            && info.dims[1] == conv_channels as u64,
        "conv1d tensor `{name}` has dims {:?}, expected [{conv_kernel}, {conv_channels}]",
        info.dims
    );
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
    Ok(out)
}

struct GdnLayerWeights {
    attn_norm: Vec<f32>,
    attn_qkv: MatrixRef,
    attn_gate: MatrixRef,
    ssm_conv1d: Vec<f32>,
    ssm_dt_bias: Vec<f32>,
    ssm_a: Vec<f32>,
    ssm_beta: MatrixRef,
    ssm_alpha: MatrixRef,
    ssm_norm: Vec<f32>,
    ssm_out: MatrixRef,
    ssm_out_gdn_v_grouped: bool,
    post_attention_norm: Vec<f32>,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
}

struct FullAttnLayerWeights {
    attn_norm: Vec<f32>,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_k_norm: Vec<f32>,
    attn_output: MatrixRef,
    post_attention_norm: Vec<f32>,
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
    attn_scores: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    // Shared projection & FFN scratch
    proj: Vec<f32>,
    ffn_gate: Vec<f32>,
    ffn_up: Vec<f32>,
    logits: Vec<f32>,
}

impl ScratchBuffers {
    fn new(cfg: &BonsaiConfig, kv_scratch_len: usize) -> Self {
        let conv_channels = cfg.conv_channels();
        let half_rope = cfg.rope_dim / 2;
        let q_total = cfg.n_head * cfg.head_dim_k;
        let kv_total = cfg.n_head_kv * cfg.head_dim_k;
        let head_scratch = kv_scratch_len.max(cfg.head_dim_k).max(cfg.head_dim_v);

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
            attn_scores: vec![0.0f32; cfg.max_context],
            kv_head_scratch: vec![0.0f32; head_scratch],
            rope_cos: vec![0.0f32; half_rope],
            rope_sin: vec![0.0f32; half_rope],
            proj: vec![0.0f32; cfg.n_embd],
            ffn_gate: vec![0.0f32; cfg.n_ff],
            ffn_up: vec![0.0f32; cfg.n_ff],
            logits: vec![0.0f32; cfg.vocab_size],
        }
    }
}

// ============================================================================
// Pure-Rust Tier 3 Ternary-Bonsai-2.5-27B (`qwen35`) Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process `qwen35` / **Ternary-Bonsai-2.5-27B** neural inference
/// engine (`EngineKind::InProcessRust`).
///
/// Runs 48 fixed-memory Gated DeltaNet recurrent layers interleaved with 16
/// lazy paged quantized Full Attention layers directly over memory-mapped
/// `PTQ1_0` / GGUF weights with zero external processes.
pub struct NativeBonsaiEngine {
    gguf: GgufModelFile,
    model_id: String,
    config: BonsaiConfig,
    prism: PrismHadamardRuntime,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    num_threads: usize,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    layers: Vec<BonsaiLayerWeights>,
    kv_cache: KvCache,
    inv_freq: Vec<f64>,
    scratch: ScratchBuffers,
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
        let gguf = GgufModelFile::open(path)?;
        let mut engine = Self::from_gguf_with_kv(gguf, max_context, kv_precision)?;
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
    /// [`recommend_kv_precision`] to pick [`KvPrecision::Q8_0`] when host RAM
    /// permits, step down to [`KvPrecision::RotatedQ4_0`] on tight low-end RAM,
    /// and cap `max_context` rather than allowing an OOM.
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        let mut config = BonsaiConfig::from_gguf(&gguf, max_context)?;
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
        let output_weight = if has_explicit_output {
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
        let output_norm = load_f32_vector(&gguf, "output_norm.weight", config.n_embd)?;

        let conv_channels = config.conv_channels();
        let q_full_out = config.n_head * config.head_dim_k * 2;
        let kv_out = config.n_head_kv * config.head_dim_k;
        let attn_o_in = config.n_head * config.head_dim_v;

        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let attn_norm =
                load_f32_vector(&gguf, &format!("blk.{l}.attn_norm.weight"), config.n_embd)?;
            let post_attention_norm = load_f32_vector(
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
                let ssm_conv1d = load_conv1d_weights(
                    &gguf,
                    &format!("blk.{l}.ssm_conv1d.weight"),
                    config.ssm_conv_kernel,
                    conv_channels,
                )?;
                let ssm_dt_bias = load_f32_vector(
                    &gguf,
                    &format!("blk.{l}.ssm_dt.bias"),
                    config.ssm_time_step_rank,
                )?;
                let ssm_a =
                    load_f32_vector(&gguf, &format!("blk.{l}.ssm_a"), config.ssm_time_step_rank)?;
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
                let ssm_norm = load_f32_vector(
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
                    attn_qkv,
                    attn_gate,
                    ssm_conv1d,
                    ssm_dt_bias,
                    ssm_a,
                    ssm_beta,
                    ssm_alpha,
                    ssm_norm,
                    ssm_out,
                    ssm_out_gdn_v_grouped,
                    post_attention_norm,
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
                let attn_q_norm = load_f32_vector(
                    &gguf,
                    &format!("blk.{l}.attn_q_norm.weight"),
                    config.head_dim_k,
                )?;
                let attn_k_norm = load_f32_vector(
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
                    attn_q,
                    attn_k,
                    attn_v,
                    attn_q_norm,
                    attn_k_norm,
                    attn_output,
                    post_attention_norm,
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

        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => (explicit, config.max_context),
            None => {
                let hw = probe_hardware();
                let avail_mb = if hw.ram_available_measured && hw.ram_available_mb > 0 {
                    hw.ram_available_mb
                } else if hw.ram_total_mb > 0 {
                    hw.ram_total_mb / 2
                } else {
                    8192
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
                    "insufficient RAM to safely initialize Bonsai KV cache: {}",
                    plan.reason
                );
                let precision = match plan.recommended_precision {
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
        let base = f64::from(config.rope_freq_base);
        let inv_freq: Vec<f64> = (0..half_rope)
            .map(|i| base.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();

        let num_threads = resolve_bonsai_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len());
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("qwen35")
            .to_string();

        Ok(Self {
            gguf,
            model_id,
            config,
            prism,
            tokenizer,
            cpu_isa,
            num_threads,
            token_embd,
            output_weight,
            output_norm,
            layers,
            kv_cache,
            inv_freq,
            scratch,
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

    /// Model display/catalog identifier parsed from `general.name` (or file stem).
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Measured runtime telemetry for the hybrid Gated DeltaNet + paged KV cache.
    pub fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    /// Total heap bytes currently allocated across KV pages and GDN recurrent states.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_cache.stats().allocated_bytes
    }

    /// Reset all Gated DeltaNet recurrent states, causal conv1d ring buffers,
    /// and reclaim all paged attention KV blocks back to the allocator.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
    }

    /// Alias for [`Self::reset_kv`].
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

        // Precompute partial IMROPE / NeoX RoPE cos/sin once per token.
        fill_imrope_cos_sin(
            pos,
            &self.inv_freq,
            self.config.rope_sections,
            &mut self.scratch.rope_cos,
            &mut self.scratch.rope_sin,
        );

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

                    // Transform `normed` once if either attn_qkv or attn_gate is Hadamard-folded.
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
                    run_matvec(
                        raw_file,
                        &layer.attn_qkv,
                        qkv_in,
                        &mut self.scratch.qkv_mixed,
                        isa,
                        num_threads,
                    )?;

                    let gate_in = if layer.attn_gate.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    run_matvec(
                        raw_file,
                        &layer.attn_gate,
                        gate_in,
                        &mut self.scratch.z_gate,
                        isa,
                        num_threads,
                    )?;

                    let beta_in = if layer.ssm_beta.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    run_matvec(
                        raw_file,
                        &layer.ssm_beta,
                        beta_in,
                        &mut self.scratch.beta_raw,
                        isa,
                        num_threads,
                    )?;

                    let alpha_in = if layer.ssm_alpha.hadamard {
                        &self.scratch.normed_rot[..]
                    } else {
                        &self.scratch.normed[..]
                    };
                    run_matvec(
                        raw_file,
                        &layer.ssm_alpha,
                        alpha_in,
                        &mut self.scratch.alpha_raw,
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

                    run_matvec(
                        raw_file,
                        &layer.attn_q,
                        q_in,
                        &mut self.scratch.q_full,
                        isa,
                        num_threads,
                    )?;
                    run_matvec(
                        raw_file,
                        &layer.attn_k,
                        k_in,
                        &mut self.scratch.k,
                        isa,
                        num_threads,
                    )?;
                    run_matvec(
                        raw_file,
                        &layer.attn_v,
                        v_in,
                        &mut self.scratch.v,
                        isa,
                        num_threads,
                    )?;

                    // 2b. Split interleaved `[Q_h, gate_h]` (stride `2 * head_dim_k`),
                    // apply per-head Q/K RMSNorm and partial IMROPE / NeoX RoPE.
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
                        apply_rope_partial_neox_inplace(
                            qh,
                            &self.scratch.rope_cos,
                            &self.scratch.rope_sin,
                        );
                    }
                    for kh in 0..n_head_kv {
                        let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                        rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                        apply_rope_partial_neox_inplace(
                            k_slice,
                            &self.scratch.rope_cos,
                            &self.scratch.rope_sin,
                        );
                    }

                    // 2c. Append (K, V) into lazy paged quantized KV cache and run causal GQA.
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
                            let s = dot * attn_scale;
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

                        let out_head =
                            &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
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
        let (stream_res, _) = self.generate_streaming_internal(prompt, opts, &mut on_token)?;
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

        let mut next_tok = sample_logits(&self.scratch.logits, opts, &mut rng);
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
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, on_token) {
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
}

impl NativeCausalModel for NativeBonsaiEngine {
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
        let (res, _) = self.generate_streaming_internal(prompt, &opts, on_piece)?;
        Ok(res)
    }

    fn reset_kv(&mut self) {
        NativeBonsaiEngine::reset_kv(self);
    }
}

// ============================================================================
// Core Math Primitives, Fused GDN Recurrence & Deterministic Sampling
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn run_matvec(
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
fn run_ffn_block(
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

    run_matvec(
        raw_file,
        ffn_gate,
        gate_in,
        &mut scratch.ffn_gate,
        isa,
        num_threads,
    )?;
    run_matvec(
        raw_file,
        ffn_up,
        up_in,
        &mut scratch.ffn_up,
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
            for elem in row.iter_mut() {
                *elem *= g_val;
            }
            let sk = dot_f32_slice(row, k_d, isa);
            let delta_j = (v_d[j] - sk) * beta_val;
            for (elem, &ki) in row.iter_mut().zip(k_d.iter()) {
                *elem += delta_j * ki;
            }
            *y_slot = dot_f32_slice(row, q_d, isa) * q_scale;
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
    std::thread::scope(|scope| {
        let mut s_rem = state_all;
        let mut y_rem = gdn_out;
        let mut start_vh = 0usize;
        while start_vh < num_v_heads {
            let chunk_heads = (num_v_heads - start_vh).min(heads_per_chunk);
            let (s_chunk, s_rest) = s_rem.split_at_mut(chunk_heads * head_mat_len);
            let (y_chunk, y_rest) = y_rem.split_at_mut(chunk_heads * head_v_dim);
            s_rem = s_rest;
            y_rem = y_rest;
            let base_vh = start_vh;
            start_vh += chunk_heads;
            scope.spawn(move || {
                for local in 0..chunk_heads {
                    let vh = base_vh + local;
                    let s_head = &mut s_chunk[local * head_mat_len..(local + 1) * head_mat_len];
                    let y_head = &mut y_chunk[local * head_v_dim..(local + 1) * head_v_dim];
                    run_head(vh, s_head, y_head);
                }
            });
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
    thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 12)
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

/// Deterministic 64-bit SplitMix64 PRNG (zero external dependencies).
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
        b.kv_u32("qwen35.context_length", 1024);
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

        let mut e_f32 = NativeBonsaiEngine::from_gguf_with_kv(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::F32),
        )
        .expect("f32 kv");
        let mut e_q8 = NativeBonsaiEngine::from_gguf_with_kv(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::Q8_0),
        )
        .expect("q8_0 kv");
        let mut e_q4 = NativeBonsaiEngine::from_gguf_with_kv(
            build_micro_bonsai_gguf(),
            64,
            Some(KvPrecision::RotatedQ4_0),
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
}
