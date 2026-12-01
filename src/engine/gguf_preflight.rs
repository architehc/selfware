//! Zero-dependency constant-memory GGUF v3 preflight inspector and measured
//! RAM/VRAM budget calculator.
//!
//! Modeled after Strata's `strata-gguf-preflight` crate and calibrated against
//! live GGUF v3 binary headers for Selfware's 4-tier local model cohort:
//! - Tier 1 (< 2 GiB): `gemma3` (`functiongemma-270m-it-UD-Q6_K_XL.gguf`)
//! - Tier 2 (< 2 GiB): `lfm3` (`LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`)
//! - Tier 3 (< 8 GiB): `qwen35` + `prism.hadamard` + `PTQ1_0` (`Ternary-Bonsai-2.5-27B-PTQ1_0.gguf`)
//! - Tier 4 (12+ GiB): `inkling2_loop` (`Inkling-2-Mini-GSQ-RCO-Q2_K_XL.gguf`)

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// GGUF binary magic (`"GGUF"` in little-endian: `0x46554747`).
pub const GGUF_MAGIC: [u8; 4] = *b"GGUF";

/// Upper bounds accepted while parsing untrusted GGUF headers.
const MAX_HEADER_STRING_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_HEADER_STRING_BYTES: usize = 64 * 1024 * 1024;
const MAX_HEADER_ARRAY_LEN: usize = 1_048_576;
const MAX_ARRAY_NESTING_DEPTH: usize = 4;
const MAX_HEADER_KV_COUNT: u64 = 65_536;
const MAX_HEADER_TENSOR_COUNT: u64 = 65_536;

/// Known GGUF tensor quantization types (`ggml_type`), including PrismML's
/// custom ternary `PTQ1_0` (`143`) and `PQ2_0` (`142`), upstream `Q2_0` (`42`),
/// and all IQ1–IQ4 / K-quant / FP4 / FP8 formats used by the cohort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GgmlType {
    F32,
    F16,
    Q4_0,
    Q4_1,
    Q5_0,
    Q5_1,
    Q8_0,
    Q8_1,
    Q2K,
    Q3K,
    Q4K,
    Q5K,
    Q6K,
    Q8K,
    Iq2Xxs,
    Iq2Xs,
    Iq3Xxs,
    Iq1S,
    Iq4Nl,
    Iq3S,
    Iq2S,
    Iq4Xs,
    I8,
    I16,
    I32,
    I64,
    F64,
    Iq1M,
    Bf16,
    Tq1_0,
    Tq2_0,
    Mxfp4,
    Nvfp4,
    Q1_0,
    Q2_0,
    F8E4M3,
    Pq2_0,
    Ptq1_0,
    Tq2T,
    Tqk6,
    Tqk7,
    Unknown(u32),
}

impl GgmlType {
    /// Decode a raw `ggml_type` integer ID from a GGUF v3 tensor header.
    pub fn from_id(id: u32) -> Self {
        match id {
            0 => Self::F32,
            1 => Self::F16,
            2 => Self::Q4_0,
            3 => Self::Q4_1,
            6 => Self::Q5_0,
            7 => Self::Q5_1,
            8 => Self::Q8_0,
            9 => Self::Q8_1,
            10 => Self::Q2K,
            11 => Self::Q3K,
            12 => Self::Q4K,
            13 => Self::Q5K,
            14 => Self::Q6K,
            15 => Self::Q8K,
            16 => Self::Iq2Xxs,
            17 => Self::Iq2Xs,
            18 => Self::Iq3Xxs,
            19 => Self::Iq1S,
            20 => Self::Iq4Nl,
            21 => Self::Iq3S,
            22 => Self::Iq2S,
            23 => Self::Iq4Xs,
            24 => Self::I8,
            25 => Self::I16,
            26 => Self::I32,
            27 => Self::I64,
            28 => Self::F64,
            29 => Self::Iq1M,
            30 => Self::Bf16,
            34 => Self::Tq1_0,
            35 => Self::Tq2_0,
            39 => Self::Mxfp4,
            40 => Self::Nvfp4,
            41 => Self::Q1_0,
            42 => Self::Q2_0,
            43 => Self::F8E4M3,
            142 => Self::Pq2_0,
            143 => Self::Ptq1_0,
            144 => Self::Tq2T,
            145 => Self::Tqk6,
            146 => Self::Tqk7,
            other => Self::Unknown(other),
        }
    }

    /// Alias for [`Self::from_id`].
    pub fn from_u32(id: u32) -> Self {
        Self::from_id(id)
    }

    /// Raw GGUF `ggml_type` integer ID.
    pub fn id(self) -> u32 {
        match self {
            Self::F32 => 0,
            Self::F16 => 1,
            Self::Q4_0 => 2,
            Self::Q4_1 => 3,
            Self::Q5_0 => 6,
            Self::Q5_1 => 7,
            Self::Q8_0 => 8,
            Self::Q8_1 => 9,
            Self::Q2K => 10,
            Self::Q3K => 11,
            Self::Q4K => 12,
            Self::Q5K => 13,
            Self::Q6K => 14,
            Self::Q8K => 15,
            Self::Iq2Xxs => 16,
            Self::Iq2Xs => 17,
            Self::Iq3Xxs => 18,
            Self::Iq1S => 19,
            Self::Iq4Nl => 20,
            Self::Iq3S => 21,
            Self::Iq2S => 22,
            Self::Iq4Xs => 23,
            Self::I8 => 24,
            Self::I16 => 25,
            Self::I32 => 26,
            Self::I64 => 27,
            Self::F64 => 28,
            Self::Iq1M => 29,
            Self::Bf16 => 30,
            Self::Tq1_0 => 34,
            Self::Tq2_0 => 35,
            Self::Mxfp4 => 39,
            Self::Nvfp4 => 40,
            Self::Q1_0 => 41,
            Self::Q2_0 => 42,
            Self::F8E4M3 => 43,
            Self::Pq2_0 => 142,
            Self::Ptq1_0 => 143,
            Self::Tq2T => 144,
            Self::Tqk6 => 145,
            Self::Tqk7 => 146,
            Self::Unknown(id) => id,
        }
    }

    /// Canonical short name matching `ggml` / `llama.cpp`.
    pub fn name(self) -> &'static str {
        match self {
            Self::F32 => "F32",
            Self::F16 => "F16",
            Self::Q4_0 => "Q4_0",
            Self::Q4_1 => "Q4_1",
            Self::Q5_0 => "Q5_0",
            Self::Q5_1 => "Q5_1",
            Self::Q8_0 => "Q8_0",
            Self::Q8_1 => "Q8_1",
            Self::Q2K => "Q2_K",
            Self::Q3K => "Q3_K",
            Self::Q4K => "Q4_K",
            Self::Q5K => "Q5_K",
            Self::Q6K => "Q6_K",
            Self::Q8K => "Q8_K",
            Self::Iq2Xxs => "IQ2_XXS",
            Self::Iq2Xs => "IQ2_XS",
            Self::Iq3Xxs => "IQ3_XXS",
            Self::Iq1S => "IQ1_S",
            Self::Iq4Nl => "IQ4_NL",
            Self::Iq3S => "IQ3_S",
            Self::Iq2S => "IQ2_S",
            Self::Iq4Xs => "IQ4_XS",
            Self::I8 => "I8",
            Self::I16 => "I16",
            Self::I32 => "I32",
            Self::I64 => "I64",
            Self::F64 => "F64",
            Self::Iq1M => "IQ1_M",
            Self::Bf16 => "BF16",
            Self::Tq1_0 => "TQ1_0",
            Self::Tq2_0 => "TQ2_0",
            Self::Mxfp4 => "MXFP4",
            Self::Nvfp4 => "NVFP4",
            Self::Q1_0 => "Q1_0",
            Self::Q2_0 => "Q2_0",
            Self::F8E4M3 => "F8_E4M3",
            Self::Pq2_0 => "PQ2_0",
            Self::Ptq1_0 => "PTQ1_0",
            Self::Tq2T => "TQ2_T",
            Self::Tqk6 => "TQK6",
            Self::Tqk7 => "TQK7",
            Self::Unknown(_) => "UNKNOWN",
        }
    }

    /// Exact `(elements_per_block, bytes_per_block)` geometry for byte-size
    /// accounting against `ggml.c` and PrismML's `ggml.h`.
    pub fn block_geometry(self) -> Option<(u64, u64)> {
        Some(match self {
            Self::F32 | Self::I32 => (1, 4),
            Self::F16 | Self::Bf16 | Self::I16 => (1, 2),
            Self::I8 | Self::F8E4M3 => (1, 1),
            Self::I64 | Self::F64 => (1, 8),
            Self::Q4_0 => (32, 18),
            Self::Q4_1 => (32, 20),
            Self::Q5_0 => (32, 22),
            Self::Q5_1 => (32, 24),
            Self::Q8_0 => (32, 34),
            Self::Q8_1 => (32, 36),
            Self::Q2K => (256, 84),
            Self::Q3K => (256, 110),
            Self::Q4K => (256, 144),
            Self::Q5K => (256, 176),
            Self::Q6K => (256, 210),
            Self::Q8K => (256, 292),
            Self::Iq2Xxs => (256, 66),
            Self::Iq2Xs => (256, 74),
            Self::Iq3Xxs => (256, 98),
            Self::Iq1S => (256, 50),
            Self::Iq4Nl => (32, 18),
            Self::Iq3S => (256, 110),
            Self::Iq2S => (256, 82),
            Self::Iq4Xs => (256, 136),
            Self::Iq1M => (256, 56),
            Self::Tq1_0 => (256, 54),
            Self::Tq2_0 => (256, 66),
            Self::Mxfp4 => (32, 17),
            Self::Nvfp4 => (64, 36),
            Self::Q1_0 => (128, 18),
            Self::Q2_0 => (64, 18),
            Self::Pq2_0 => (128, 34),
            Self::Ptq1_0 => (128, 28),
            Self::Tq2T => (256, 66),
            Self::Tqk6 => (256, 66),
            Self::Tqk7 => (256, 74),
            Self::Unknown(_) => return None,
        })
    }

    /// Exact tensor byte size for `elements` weights stored in this format.
    pub fn tensor_bytes(self, elements: u64) -> Option<u64> {
        if elements == 0 {
            self.block_geometry()?;
            return Some(0);
        }
        let (block_elems, block_bytes) = self.block_geometry()?;
        Some(elements.div_ceil(block_elems).saturating_mul(block_bytes))
    }

    /// Effective bits per weight (`8 * block_bytes / block_elems`).
    pub fn bits_per_weight(self) -> Option<f64> {
        let (block_elems, block_bytes) = self.block_geometry()?;
        Some((block_bytes as f64 * 8.0) / block_elems as f64)
    }

    /// Whether this type ID is PrismML-private (`PQ2_0 = 142`, `PTQ1_0 = 143`)
    /// and therefore rejected by stock upstream `ggml-org/llama.cpp` until merged.
    pub fn is_prism_private(self) -> bool {
        matches!(self, Self::Pq2_0 | Self::Ptq1_0)
    }
}

/// PrismML Hadamard activation-rotation metadata embedded in GGUF KVs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrismHadamardSpec {
    pub version: u32,
    pub block_size: u32,
    pub sign_widths: Vec<u32>,
    pub inverse_weight_names: Vec<String>,
    pub gdn_v_grouped: bool,
}

/// Per-quantization-type summary entry in a GGUF preflight report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantHistogramEntry {
    pub ggml_type_id: u32,
    pub name: String,
    pub tensor_count: usize,
    pub params: u64,
    pub bytes: u64,
}

/// KV-cache precision mode for measured memory planning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KvCacheDtype {
    F16,
    Q8_0,
    Q4_0,
}

impl KvCacheDtype {
    /// Bytes per scalar element (`F16 = 2.0`, `Q8_0 = 34/32`, `Q4_0 = 18/32`).
    pub fn bytes_for_elements(self, elems: u64) -> u64 {
        match self {
            Self::F16 => elems.saturating_mul(2),
            Self::Q8_0 => elems.div_ceil(32).saturating_mul(34),
            Self::Q4_0 => elems.div_ceil(32).saturating_mul(18),
        }
    }

    /// `llama-server` `-ctk`/`-ctv` flag value.
    pub fn as_llama_flag(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::Q4_0 => "q4_0",
        }
    }
}

/// Formula-measured memory footprint for loading and running a GGUF model
/// (`AGENTS.md` Rule 4: measured geometry from header metadata; sets
/// `defaults_used = true` whenever any missing header scalar or scratch
/// fallback heuristic had to be used).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeasuredMemoryBudget {
    pub context_length: usize,
    pub kv_dtype: KvCacheDtype,
    pub n_parallel: u32,
    pub swa_full: bool,
    pub weights_bytes: u64,
    pub gpu_weights_bytes: u64,
    pub cpu_embd_bytes: u64,
    pub recurrent_state_bytes: u64,
    pub kv_cache_bytes: u64,
    pub compute_scratch_bytes: u64,
    pub total_bytes: u64,
    pub gpu_vram_bytes: u64,
    #[serde(default)]
    pub defaults_used: bool,
}

impl MeasuredMemoryBudget {
    /// Total process memory (weights + state + KV + compute scratchpad) in MiB.
    pub fn total_mib(&self) -> u64 {
        self.total_bytes.div_ceil(1024 * 1024)
    }

    /// Discrete-GPU VRAM requirement for full GPU offload (all weights including
    /// `token_embd` + recurrent state + KV + compute scratchpad) in MiB.
    pub fn gpu_vram_mib(&self) -> u64 {
        self.gpu_vram_bytes.div_ceil(1024 * 1024)
    }

    /// Whether total process memory fits within (`<=`) `ceiling_mib`.
    pub fn fits_total_mib(&self, ceiling_mib: u64) -> bool {
        self.total_mib() <= ceiling_mib
    }

    /// Whether discrete-GPU VRAM requirement fits within (`<=`) `ceiling_mib`.
    pub fn fits_vram_mib(&self, ceiling_mib: u64) -> bool {
        self.gpu_vram_mib() <= ceiling_mib
    }
}

/// Compute the default LiquidAI LFM3 hybrid layer split
/// `(full_layers, swa_layers, shortconv_layers)` for `total_layers` blocks
/// (e.g. `24 -> (6, 5, 13)`), satisfying `full + swa + shortconv == total_layers`.
pub fn lfm3_hybrid_layer_split(total_layers: u32) -> (u32, u32, u32) {
    if total_layers == 0 {
        return (0, 0, 0);
    }
    let full = (total_layers / 4).max(1).min(total_layers);
    let swa = total_layers
        .div_ceil(5)
        .min(total_layers.saturating_sub(full));
    let shortconv = total_layers.saturating_sub(full + swa);
    (full, swa, shortconv)
}

/// Complete constant-memory inspection result for a GGUF v3 model file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GgufPreflight {
    pub version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
    pub architecture: String,
    pub name: Option<String>,
    pub block_count: u32,
    pub embedding_length: u32,
    pub feed_forward_length: u32,
    pub head_count: u32,
    pub head_count_kv: u32,
    #[serde(default)]
    pub attn_layer_count: Option<u32>,
    #[serde(default)]
    pub shortconv_layer_count: Option<u32>,
    pub key_length: u32,
    pub value_length: u32,
    pub context_length: u32,
    pub sliding_window: Option<u32>,
    pub full_attention_interval: Option<u32>,
    pub ssm_conv_kernel: Option<u32>,
    pub ssm_state_size: Option<u32>,
    pub ssm_group_count: Option<u32>,
    pub ssm_time_step_rank: Option<u32>,
    pub ssm_inner_size: Option<u32>,
    pub shortconv_l_cache: Option<u32>,
    pub loop_start: Option<u32>,
    pub loop_end: Option<u32>,
    pub loop_count: Option<u32>,
    pub expert_count: Option<u32>,
    pub expert_used_count: Option<u32>,
    pub hadamard: Option<PrismHadamardSpec>,
    pub has_chat_template: bool,
    pub total_params: u64,
    pub total_tensor_bytes: u64,
    pub token_embd_bytes: u64,
    pub non_embd_bytes: u64,
    pub quant_histogram: BTreeMap<u32, QuantHistogramEntry>,
}

impl GgufPreflight {
    /// Whether the file contains Prism-private tensor types (`PTQ1_0 = 143` or
    /// `PQ2_0 = 142`) that require `PrismML-Eng/llama.cpp` or a native PTQ1_0 engine.
    pub fn requires_prism_runtime(&self) -> bool {
        self.quant_histogram
            .keys()
            .any(|&id| GgmlType::from_id(id).is_prism_private())
    }

    /// Whether the file uses `prism.hadamard.*` activation rotations.
    pub fn uses_prism_hadamard(&self) -> bool {
        self.hadamard.is_some()
    }

    /// Whether the file is a looped Thinking Machines Inkling-2 architecture.
    pub fn is_inkling2_loop(&self) -> bool {
        self.architecture.eq_ignore_ascii_case("inkling2_loop")
            || self.architecture.eq_ignore_ascii_case("inkling2")
    }

    /// Whether the file is a LiquidAI LFM3 hybrid model.
    pub fn is_lfm3(&self) -> bool {
        self.architecture.eq_ignore_ascii_case("lfm3")
    }

    /// Logical cache layer count (expands looped core layers for `inkling2_loop`:
    /// `24 physical + (3 - 1) * 12 = 48 logical`).
    pub fn logical_layer_count(&self) -> u32 {
        match (self.loop_start, self.loop_end, self.loop_count) {
            (Some(start), Some(end), Some(count)) if end > start && count > 1 => {
                let extra = (count - 1).saturating_mul(end - start);
                self.block_count.saturating_add(extra)
            }
            _ => self.block_count,
        }
    }

    /// Compute the formula-measured memory budget for `(ctx_len, kv_dtype,
    /// n_parallel, swa_full, ubatch)`.
    pub fn estimate_memory_budget(
        &self,
        ctx_len: usize,
        kv_dtype: KvCacheDtype,
        n_parallel: u32,
        swa_full: bool,
        ubatch: usize,
    ) -> MeasuredMemoryBudget {
        let mut defaults_used = false;
        let slots = u64::from(n_parallel.max(1));
        let ctx = ctx_len.max(1) as u64;
        let head_dim_k = if self.key_length > 0 {
            u64::from(self.key_length)
        } else if let Some(hd) = self
            .embedding_length
            .checked_div(self.head_count)
            .filter(|&d| d > 0)
        {
            u64::from(hd)
        } else {
            defaults_used = true;
            128
        };
        let head_dim_v = if self.value_length > 0 {
            u64::from(self.value_length)
        } else {
            head_dim_k
        };
        if self.head_count_kv == 0 && self.block_count > 0 {
            defaults_used = true;
        }
        let n_kv = u64::from(self.head_count_kv.max(1));
        let kv_elems_per_layer_tok = n_kv.saturating_mul(head_dim_k.saturating_add(head_dim_v));

        let arch = self.architecture.to_ascii_lowercase();
        let (full_layers, swa_layers, recurrent_per_slot_bytes) = match arch.as_str() {
            "qwen35" | "qwen35moe" => {
                // Hybrid GDN (linear attention) + periodic full attention (e.g. 48 GDN + 16 Full).
                if self.full_attention_interval.is_none()
                    || self.ssm_conv_kernel.is_none()
                    || self.ssm_state_size.is_none()
                    || self.ssm_group_count.is_none()
                    || self.ssm_inner_size.is_none()
                {
                    defaults_used = true;
                }
                let interval = self.full_attention_interval.unwrap_or(4).max(1);
                let full = self.block_count / interval;
                let gdn = self.block_count.saturating_sub(full);
                let conv_k = u64::from(self.ssm_conv_kernel.unwrap_or(4));
                let state_s = u64::from(self.ssm_state_size.unwrap_or(128));
                let groups = u64::from(self.ssm_group_count.unwrap_or(16));
                let d_inner = u64::from(
                    self.ssm_inner_size
                        .unwrap_or_else(|| self.embedding_length.max(1)),
                );
                let conv_floats = conv_k
                    .saturating_sub(1)
                    .saturating_mul(d_inner + 2 * groups * state_s);
                let state_floats = state_s.saturating_mul(d_inner);
                let gdn_bytes = u64::from(gdn)
                    .saturating_mul(conv_floats.saturating_add(state_floats))
                    .saturating_mul(4);
                (u64::from(full), 0u64, gdn_bytes)
            }
            "inkling2_loop" | "inkling2" => {
                // 24 physical -> 48 logical slots: 40 SWA (w=1024) + 8 Global, plus ShortConv on all slots.
                if self.shortconv_l_cache.is_none() {
                    defaults_used = true;
                }
                let logical = u64::from(self.logical_layer_count());
                let full = (logical / 6).max(1).min(logical);
                let swa = logical.saturating_sub(full);
                let l_cache = u64::from(self.shortconv_l_cache.unwrap_or(4));
                let channels = 2 * n_kv * head_dim_k + 2 * u64::from(self.embedding_length);
                let sconv_bytes = logical
                    .saturating_mul(l_cache.saturating_sub(1))
                    .saturating_mul(channels)
                    .saturating_mul(4);
                (full, swa, sconv_bytes)
            }
            "lfm3" => {
                // 24-layer LFM3: 6 Full GQA + 5 SWA (w=256) + 13 ShortConv.
                if self.shortconv_l_cache.is_none() {
                    defaults_used = true;
                }
                let total = u64::from(self.block_count);
                let (full, swa, sconv) = match (self.attn_layer_count, self.shortconv_layer_count) {
                    (Some(attn_n), Some(sconv_n))
                        if u64::from(attn_n).saturating_add(u64::from(sconv_n)) == total =>
                    {
                        let attn = u64::from(attn_n);
                        let sconv = u64::from(sconv_n);
                        let full = if self.sliding_window.unwrap_or(0) > 0 {
                            attn.div_ceil(2)
                        } else {
                            attn
                        };
                        let swa = attn.saturating_sub(full);
                        (full, swa, sconv)
                    }
                    _ => {
                        defaults_used = true;
                        let (full, swa, sconv) = lfm3_hybrid_layer_split(self.block_count);
                        (u64::from(full), u64::from(swa), u64::from(sconv))
                    }
                };
                let l_cache = u64::from(self.shortconv_l_cache.unwrap_or(7));
                let sconv_bytes = sconv
                    .saturating_mul(l_cache.saturating_sub(1))
                    .saturating_mul(u64::from(self.embedding_length))
                    .saturating_mul(4);
                (full, swa, sconv_bytes)
            }
            "gemma3" => {
                // 5:1 SWA (e.g. 15 SWA + 3 Full for 18-layer FunctionGemma 270M).
                let total = u64::from(self.block_count);
                let full = (total / 6).max(1).min(total);
                let swa = total.saturating_sub(full);
                (full, swa, 0)
            }
            _ => (u64::from(self.block_count), 0u64, 0u64),
        };

        if swa_layers > 0 && !swa_full && self.sliding_window.is_none() {
            defaults_used = true;
        }
        let swa_window = u64::from(self.sliding_window.unwrap_or(1024));
        let swa_cells = if swa_full {
            ctx
        } else {
            // llama.cpp pads SWA cell ring to GGML_PAD(n_swa + n_ubatch, 256).
            let raw = swa_window.saturating_add(ubatch.max(128) as u64);
            raw.div_ceil(256).saturating_mul(256).min(ctx)
        };

        let full_kv_elems = full_layers
            .saturating_mul(ctx)
            .saturating_mul(kv_elems_per_layer_tok)
            .saturating_mul(slots);
        let swa_kv_elems = swa_layers
            .saturating_mul(swa_cells)
            .saturating_mul(kv_elems_per_layer_tok)
            .saturating_mul(slots);
        let kv_cache_bytes =
            kv_dtype.bytes_for_elements(full_kv_elems.saturating_add(swa_kv_elems));
        let recurrent_state_bytes = recurrent_per_slot_bytes.saturating_mul(slots);

        // Compute graph scratchpad: derived from measured `(embedding_length, feed_forward_length, ubatch)`
        // when present, falling back to a conservative parameter-tier heuristic (marking `defaults_used`).
        let ub = ubatch.max(64) as u64;
        let compute_scratch_bytes = if self.embedding_length > 0 && self.feed_forward_length > 0 {
            let emb = u64::from(self.embedding_length);
            let ffn = u64::from(self.feed_forward_length);
            ub.saturating_mul(emb.saturating_mul(4).saturating_add(ffn.saturating_mul(6)))
                .saturating_mul(4)
                .saturating_add(64 * 1024 * 1024)
        } else {
            defaults_used = true;
            let hidden = u64::from(self.embedding_length.max(512));
            if self.total_params >= 10_000_000_000 {
                let scaled = hidden.saturating_mul(ub).saturating_mul(96);
                scaled.clamp(384 * 1024 * 1024, 900 * 1024 * 1024)
            } else if self.total_params >= 1_000_000_000 {
                160 * 1024 * 1024
            } else {
                96 * 1024 * 1024
            }
        };

        let weights_bytes = self.total_tensor_bytes;
        let cpu_embd_bytes = self.token_embd_bytes;
        // Full GPU offload (`-ngl 99`) uploads all tensors including `token_embd.weight`.
        let gpu_weights_bytes = self.non_embd_bytes.saturating_add(self.token_embd_bytes);
        let total_bytes = weights_bytes
            .saturating_add(recurrent_state_bytes)
            .saturating_add(kv_cache_bytes)
            .saturating_add(compute_scratch_bytes);
        let gpu_vram_bytes = gpu_weights_bytes
            .saturating_add(recurrent_state_bytes)
            .saturating_add(kv_cache_bytes)
            .saturating_add(compute_scratch_bytes);

        MeasuredMemoryBudget {
            context_length: ctx_len,
            kv_dtype,
            n_parallel: n_parallel.max(1),
            swa_full,
            weights_bytes,
            gpu_weights_bytes,
            cpu_embd_bytes,
            recurrent_state_bytes,
            kv_cache_bytes,
            compute_scratch_bytes,
            total_bytes,
            gpu_vram_bytes,
            defaults_used,
        }
    }
}

#[derive(Default)]
struct HeaderParseBudget {
    total_string_bytes: usize,
}

impl HeaderParseBudget {
    fn charge_string(&mut self, len: usize) -> Result<()> {
        self.total_string_bytes = self
            .total_string_bytes
            .checked_add(len)
            .filter(|&tot| tot <= MAX_TOTAL_HEADER_STRING_BYTES)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "GGUF total header string bytes exceed safety budget {MAX_TOTAL_HEADER_STRING_BYTES}"
                )
            })?;
        Ok(())
    }
}

/// Inspect a GGUF v3 file on disk in constant memory (reads only the header and
/// tensor table, never the weight payload).
pub fn inspect_gguf_file(path: &Path) -> Result<GgufPreflight> {
    let file = File::open(path).with_context(|| format!("opening GGUF file {}", path.display()))?;
    let mut reader = BufReader::new(file);
    inspect_gguf_reader(&mut reader)
        .with_context(|| format!("parsing GGUF v3 header of {}", path.display()))
}

/// Inspect a GGUF v3 stream from any [`Read`] source.
pub fn inspect_gguf_reader<R: Read>(r: &mut R) -> Result<GgufPreflight> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).context("reading GGUF magic")?;
    if magic != GGUF_MAGIC {
        bail!(
            "invalid GGUF magic: expected {:?}, got {:?}",
            GGUF_MAGIC,
            magic
        );
    }
    let version = read_u32(r)?;
    if !(2..=3).contains(&version) {
        bail!("unsupported GGUF version {version} (expected v2 or v3)");
    }
    let tensor_count = read_u64(r)?;
    let kv_count = read_u64(r)?;
    if tensor_count > MAX_HEADER_TENSOR_COUNT {
        bail!("GGUF tensor count {tensor_count} exceeds safety cap {MAX_HEADER_TENSOR_COUNT}");
    }
    if kv_count > MAX_HEADER_KV_COUNT {
        bail!("GGUF KV count {kv_count} exceeds safety cap {MAX_HEADER_KV_COUNT}");
    }

    let mut budget = HeaderParseBudget::default();
    let mut architecture = String::new();
    let mut name: Option<String> = None;
    let mut scalars: BTreeMap<String, u64> = BTreeMap::new();
    let mut per_layer_kv_counts: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    let mut hadamard_version: Option<u32> = None;
    let mut hadamard_block_size: Option<u32> = None;
    let mut hadamard_sign_widths: Vec<u32> = Vec::new();
    let mut hadamard_inverse_names: Vec<String> = Vec::new();
    let mut hadamard_gdn_v_grouped = false;
    let mut has_chat_template = false;

    for _ in 0..kv_count {
        let key = read_gguf_string(r, &mut budget)?;
        let val_type = read_u32(r)?;
        match (key.as_str(), val_type) {
            ("general.architecture", 8) => {
                architecture = read_gguf_string(r, &mut budget)?;
            }
            ("general.name", 8) => {
                name = Some(read_gguf_string(r, &mut budget)?);
            }
            ("tokenizer.chat_template", 8) => {
                let tpl = read_gguf_string(r, &mut budget)?;
                has_chat_template = !tpl.trim().is_empty();
            }
            ("prism.hadamard.version", t) if is_int_type(t) => {
                hadamard_version = Some(read_int_as_u64(r, t)? as u32);
            }
            ("prism.hadamard.block_size", t) if is_int_type(t) => {
                hadamard_block_size = Some(read_int_as_u64(r, t)? as u32);
            }
            ("prism.hadamard.gdn_v_grouped", 7) => {
                hadamard_gdn_v_grouped = read_u8(r)? != 0;
            }
            ("prism.hadamard.sign_widths", 9) => {
                let elem_type = read_u32(r)?;
                let len = read_bounded_len(r, MAX_HEADER_ARRAY_LEN, "array")?;
                for _ in 0..len {
                    if is_int_type(elem_type) {
                        hadamard_sign_widths.push(read_int_as_u64(r, elem_type)? as u32);
                    } else {
                        skip_gguf_value(r, elem_type, 1, &mut budget)?;
                    }
                }
            }
            ("prism.hadamard.inverse_weight_names", 9) => {
                let elem_type = read_u32(r)?;
                let len = read_bounded_len(r, MAX_HEADER_ARRAY_LEN, "array")?;
                for _ in 0..len {
                    if elem_type == 8 {
                        hadamard_inverse_names.push(read_gguf_string(r, &mut budget)?);
                    } else {
                        skip_gguf_value(r, elem_type, 1, &mut budget)?;
                    }
                }
            }
            (_, t) if is_int_type(t) => {
                let v = read_int_as_u64(r, t)?;
                if is_tracked_scalar_key(&key) {
                    scalars.insert(key, v);
                }
            }
            (_, 9) if key.ends_with(".attention.head_count_kv") => {
                // Per-layer KV head count array (e.g. LFM3 has 0 for ShortConv, 4 for GQA).
                let elem_type = read_u32(r)?;
                let len = read_bounded_len(r, MAX_HEADER_ARRAY_LEN, "array")?;
                let mut max_kv = 0u64;
                let mut attn_layers = 0u32;
                let mut sconv_layers = 0u32;
                for _ in 0..len {
                    if is_int_type(elem_type) {
                        let v = read_int_as_u64(r, elem_type)?;
                        max_kv = max_kv.max(v);
                        if v > 0 {
                            attn_layers = attn_layers.saturating_add(1);
                        } else {
                            sconv_layers = sconv_layers.saturating_add(1);
                        }
                    } else {
                        skip_gguf_value(r, elem_type, 1, &mut budget)?;
                    }
                }
                scalars.insert(key.clone(), max_kv);
                if is_int_type(elem_type) && len > 0 {
                    per_layer_kv_counts.insert(key, (attn_layers, sconv_layers));
                }
            }
            (_, t) => {
                skip_gguf_value(r, t, 0, &mut budget)?;
            }
        }
    }

    if architecture.is_empty() {
        bail!("GGUF header missing required `general.architecture` metadata");
    }

    let get_arch_u32 = |suffix: &str| -> Option<u32> {
        let key = format!("{architecture}.{suffix}");
        scalars.get(&key).map(|&v| v as u32)
    };
    let kv_layer_split = per_layer_kv_counts
        .get(&format!("{architecture}.attention.head_count_kv"))
        .copied();

    let mut quant_histogram: BTreeMap<u32, QuantHistogramEntry> = BTreeMap::new();
    let mut total_params = 0u64;
    let mut total_tensor_bytes = 0u64;
    let mut token_embd_bytes = 0u64;

    for _ in 0..tensor_count {
        let tname = read_gguf_string(r, &mut budget)?;
        let n_dims = read_u32(r)?;
        if n_dims > 8 {
            bail!("GGUF tensor `{tname}` has invalid rank {n_dims}");
        }
        let elems = if n_dims == 0 {
            0u64
        } else {
            let mut acc = 1u64;
            for _ in 0..n_dims {
                let dim = read_u64(r)?;
                acc = acc.checked_mul(dim).ok_or_else(|| {
                    anyhow::anyhow!("GGUF tensor `{tname}` dimension product overflows u64")
                })?;
            }
            acc
        };
        let raw_type = read_u32(r)?;
        let _offset = read_u64(r)?;
        let gtype = GgmlType::from_u32(raw_type);
        let Some(bytes) = gtype.tensor_bytes(elems) else {
            bail!("unsupported or unknown GGUF tensor type id {raw_type} for tensor `{tname}`");
        };

        total_params = total_params.saturating_add(elems);
        total_tensor_bytes = total_tensor_bytes.saturating_add(bytes);
        if tname == "token_embd.weight" {
            token_embd_bytes = token_embd_bytes.saturating_add(bytes);
        }

        let entry = quant_histogram
            .entry(raw_type)
            .or_insert_with(|| QuantHistogramEntry {
                ggml_type_id: raw_type,
                name: gtype.name().to_string(),
                tensor_count: 0,
                params: 0,
                bytes: 0,
            });
        entry.tensor_count += 1;
        entry.params = entry.params.saturating_add(elems);
        entry.bytes = entry.bytes.saturating_add(bytes);
    }

    let hadamard = hadamard_block_size.map(|block_size| PrismHadamardSpec {
        version: hadamard_version.unwrap_or(1),
        block_size,
        sign_widths: hadamard_sign_widths,
        inverse_weight_names: hadamard_inverse_names,
        gdn_v_grouped: hadamard_gdn_v_grouped,
    });

    let non_embd_bytes = total_tensor_bytes.saturating_sub(token_embd_bytes);

    Ok(GgufPreflight {
        version,
        tensor_count,
        kv_count,
        architecture: architecture.clone(),
        name,
        block_count: get_arch_u32("block_count").unwrap_or(0),
        embedding_length: get_arch_u32("embedding_length").unwrap_or(0),
        feed_forward_length: get_arch_u32("feed_forward_length").unwrap_or(0),
        head_count: get_arch_u32("attention.head_count").unwrap_or(0),
        head_count_kv: get_arch_u32("attention.head_count_kv").unwrap_or(0),
        attn_layer_count: kv_layer_split.map(|(a, _)| a),
        shortconv_layer_count: kv_layer_split.map(|(_, s)| s),
        key_length: get_arch_u32("attention.key_length").unwrap_or(0),
        value_length: get_arch_u32("attention.value_length").unwrap_or(0),
        context_length: get_arch_u32("context_length").unwrap_or(0),
        sliding_window: get_arch_u32("attention.sliding_window"),
        full_attention_interval: get_arch_u32("full_attention_interval"),
        ssm_conv_kernel: get_arch_u32("ssm.conv_kernel"),
        ssm_state_size: get_arch_u32("ssm.state_size"),
        ssm_group_count: get_arch_u32("ssm.group_count"),
        ssm_time_step_rank: get_arch_u32("ssm.time_step_rank"),
        ssm_inner_size: get_arch_u32("ssm.inner_size"),
        shortconv_l_cache: get_arch_u32("shortconv.l_cache"),
        loop_start: get_arch_u32("loop.start"),
        loop_end: get_arch_u32("loop.end"),
        loop_count: get_arch_u32("loop.count"),
        expert_count: get_arch_u32("expert_count"),
        expert_used_count: get_arch_u32("expert_used_count"),
        hadamard,
        has_chat_template,
        total_params,
        total_tensor_bytes,
        token_embd_bytes,
        non_embd_bytes,
        quant_histogram,
    })
}

fn is_int_type(val_type: u32) -> bool {
    matches!(val_type, 0 | 1 | 2 | 3 | 4 | 5 | 10 | 11)
}

fn is_tracked_scalar_key(key: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        ".block_count",
        ".embedding_length",
        ".feed_forward_length",
        ".attention.head_count",
        ".attention.head_count_kv",
        ".attention.key_length",
        ".attention.value_length",
        ".context_length",
        ".attention.sliding_window",
        ".full_attention_interval",
        ".ssm.conv_kernel",
        ".ssm.state_size",
        ".ssm.group_count",
        ".ssm.time_step_rank",
        ".ssm.inner_size",
        ".shortconv.l_cache",
        ".loop.start",
        ".loop.end",
        ".loop.count",
        ".expert_count",
        ".expert_used_count",
    ];
    SUFFIXES.iter().any(|s| key.ends_with(s))
}

fn read_u8<R: Read>(r: &mut R) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_le_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn read_bounded_len<R: Read>(r: &mut R, cap: usize, label: &str) -> Result<usize> {
    let raw = read_u64(r)?;
    let len = usize::try_from(raw)
        .map_err(|_| anyhow::anyhow!("GGUF {label} length {raw} overflows usize"))?;
    if len > cap {
        bail!("GGUF {label} length {len} exceeds safety cap {cap}");
    }
    Ok(len)
}

fn read_int_as_u64<R: Read>(r: &mut R, val_type: u32) -> Result<u64> {
    Ok(match val_type {
        0 => u64::from(read_u8(r)?),
        1 => (read_u8(r)? as i8).max(0) as u64,
        2 => u64::from(read_u16(r)?),
        3 => (read_u16(r)? as i16).max(0) as u64,
        4 => u64::from(read_u32(r)?),
        5 => (read_u32(r)? as i32).max(0) as u64,
        10 => read_u64(r)?,
        11 => (read_u64(r)? as i64).max(0) as u64,
        other => bail!("expected integer GGUF type, got {other}"),
    })
}

fn read_gguf_string<R: Read>(r: &mut R, budget: &mut HeaderParseBudget) -> Result<String> {
    let len = read_bounded_len(r, MAX_HEADER_STRING_BYTES, "string")?;
    budget.charge_string(len)?;
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn skip_bytes<R: Read>(r: &mut R, mut n: usize) -> Result<()> {
    let mut scratch = [0u8; 4096];
    while n > 0 {
        let take = n.min(scratch.len());
        r.read_exact(&mut scratch[..take])?;
        n -= take;
    }
    Ok(())
}

fn skip_gguf_value<R: Read>(
    r: &mut R,
    val_type: u32,
    depth: usize,
    budget: &mut HeaderParseBudget,
) -> Result<()> {
    match val_type {
        0 | 1 | 7 => skip_bytes(r, 1),
        2 | 3 => skip_bytes(r, 2),
        4..=6 => skip_bytes(r, 4),
        10..=12 => skip_bytes(r, 8),
        8 => {
            let len = read_bounded_len(r, MAX_HEADER_STRING_BYTES, "string")?;
            budget.charge_string(len)?;
            skip_bytes(r, len)
        }
        9 => {
            let next_depth = depth + 1;
            if next_depth > MAX_ARRAY_NESTING_DEPTH {
                bail!(
                    "GGUF nested array depth {next_depth} exceeds safety cap {MAX_ARRAY_NESTING_DEPTH}"
                );
            }
            let elem_type = read_u32(r)?;
            let len = read_bounded_len(r, MAX_HEADER_ARRAY_LEN, "array")?;
            for _ in 0..len {
                skip_gguf_value(r, elem_type, next_depth, budget)?;
            }
            Ok(())
        }
        other => bail!("unknown GGUF value type {other}"),
    }
}

/// Specification for generating a valid, tiny (< 50 KiB) synthetic GGUF v3
/// fixture in memory for hermetic Layer-1 CI testing across all 4 architectures
/// and all 18 cohort quantization types.
#[derive(Debug, Clone)]
pub struct SyntheticGgufSpec {
    pub architecture: String,
    pub name: String,
    pub u32_kvs: Vec<(String, u32)>,
    pub bool_kvs: Vec<(String, bool)>,
    pub u32_array_kvs: Vec<(String, Vec<u32>)>,
    pub string_array_kvs: Vec<(String, Vec<String>)>,
    pub tensors: Vec<(String, Vec<u64>, GgmlType)>,
}

/// Encode a valid GGUF v3 binary header + minimal tensor descriptors for tests.
pub fn encode_synthetic_gguf_v3(spec: &SyntheticGgufSpec) -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    out.extend_from_slice(&GGUF_MAGIC);
    out.extend_from_slice(&3u32.to_le_bytes()); // version 3
    out.extend_from_slice(&(spec.tensors.len() as u64).to_le_bytes());
    let kv_count = 2
        + spec.u32_kvs.len()
        + spec.bool_kvs.len()
        + spec.u32_array_kvs.len()
        + spec.string_array_kvs.len();
    out.extend_from_slice(&(kv_count as u64).to_le_bytes());

    write_kv_str(&mut out, "general.architecture", &spec.architecture);
    write_kv_str(&mut out, "general.name", &spec.name);
    for (k, v) in &spec.u32_kvs {
        write_gguf_str(&mut out, k);
        out.extend_from_slice(&4u32.to_le_bytes()); // UINT32
        out.extend_from_slice(&v.to_le_bytes());
    }
    for (k, v) in &spec.bool_kvs {
        write_gguf_str(&mut out, k);
        out.extend_from_slice(&7u32.to_le_bytes()); // BOOL
        out.push(u8::from(*v));
    }
    for (k, vals) in &spec.u32_array_kvs {
        write_gguf_str(&mut out, k);
        out.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
        out.extend_from_slice(&4u32.to_le_bytes()); // UINT32
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    for (k, vals) in &spec.string_array_kvs {
        write_gguf_str(&mut out, k);
        out.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
        out.extend_from_slice(&8u32.to_le_bytes()); // STRING
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for s in vals {
            write_gguf_str(&mut out, s);
        }
    }

    let mut offset = 0u64;
    for (tname, dims, gtype) in &spec.tensors {
        write_gguf_str(&mut out, tname);
        out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        let elems = if dims.is_empty() {
            0u64
        } else {
            let mut acc = 1u64;
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
                acc = acc.saturating_mul(d);
            }
            acc
        };
        out.extend_from_slice(&gtype.id().to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        let bytes = gtype.tensor_bytes(elems).unwrap_or(0);
        offset = offset.saturating_add(bytes.div_ceil(32).saturating_mul(32));
    }
    out
}

fn write_gguf_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u64).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn write_kv_str(out: &mut Vec<u8>, k: &str, v: &str) {
    write_gguf_str(out, k);
    out.extend_from_slice(&8u32.to_le_bytes()); // STRING
    write_gguf_str(out, v);
}
