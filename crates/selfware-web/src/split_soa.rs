//! Split-SOA GGUF buffer layout planner & exact repacker for WebGPU (`<= 51 MiB` per binding).
//!
//! Live BrowserStack WebGPU probes caught shipping mobile browsers (Google Pixel 10 PowerVR
//! & Samsung Galaxy Tab S9 Adreno) enforcing `maxStorageBufferBindingSize = 128 MiB` even when
//! `maxBufferSize` is `2–4 GiB`. Uploading a monolithic `191.8 MiB` weight buffer fails WebGPU
//! validation immediately.
//!
//! This module:
//! 1. Plans a universal Split-SOA `GPUBuffer` layout capping **every** storage buffer binding at
//!    `<= 51 MiB` (`53,477,376 B`) with exact `256 B` (`minStorageBufferOffsetAlignment`) internal
//!    alignment between quantized weights (`array<vec4<u32>>`) and packed scales (`array<u32>`).
//! 2. Supports both measured FunctionGemma-270M v4.5 artifacts:
//!    - `Q8L-EMBQ4` (`205.86 MiB` = `215,861,728 B`, `2×45.00 MiB` emb + `2×50.80 MiB` blocks)
//!    - `AWQ+RCO+MXFP4-EMBQ4` (`183.45 MiB` = `192,360,928 B`, `2×45.00 MiB` emb + `39.35 + 39.84 MiB` blocks)
//! 3. Repacks GGML AoS `Q4_0` (`18 B`), `Q8_0` (`34 B`), and OCP `MXFP4` (`17 B`) blocks into
//!    16-byte-aligned Split-SOA slabs with bit-exact dequantization parity.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical cross-platform default browser/WebGPU router model identifier (`FunctionGemma 270M IT`).
pub const DEFAULT_WEB_MODEL_ID: &str = "functiongemma-270m-it";

/// Canonical default browser agent model identifier (`FunctionGemma-270M`).
pub const DEFAULT_WEB_AGENT_MODEL_ID: &str = DEFAULT_WEB_MODEL_ID;

/// First-class sub-byte compressed fallback KV cache precision (`GsqQ4_0`) for browser WebGPU / WASM SIMD.
pub const DEFAULT_FALLBACK_KV_CACHE_PRECISION: KvCachePrecision = KvCachePrecision::GsqQ4_0;

/// Strict universal storage binding ceiling (`51 MiB = 53,477,376 B`), safely below the
/// `128 MiB` WebGPU floor enforced on Pixel 10 and Galaxy Tab S9.
pub const MAX_SAFE_BINDING_BYTES: u64 = 51 * 1024 * 1024;

/// WebGPU specification floor for `maxStorageBufferBindingSize` (`128 MiB`).
pub const WEBGPU_FLOOR_BINDING_BYTES: u64 = 128 * 1024 * 1024;

/// Apple Safari iOS/iPadOS measured `maxBufferSize` (`1,024 MiB`).
pub const SAFARI_MAX_BUFFER_BYTES: u64 = 1024 * 1024 * 1024;

/// Required WebGPU `minStorageBufferOffsetAlignment` (`256 B`).
pub const MIN_STORAGE_OFFSET_ALIGNMENT: u64 = 256;

/// Elements per `Q4_0`, `Q8_0`, and `MXFP4` quantization block (`32`).
pub const QK_BLOCK_32: usize = 32;

/// Raw GGML AoS byte size of one `Q4_0` block (`2 B f16 scale + 16 B nibbles`).
pub const BYTES_Q4_0: usize = 18;

/// Raw GGML AoS byte size of one `Q8_0` block (`2 B f16 scale + 32 B i8 quants`).
pub const BYTES_Q8_0: usize = 34;

/// Raw GGML AoS byte size of one OCP `MXFP4` block (`1 B E8M0 scale + 16 B E2M1 nibbles`).
pub const BYTES_MXFP4: usize = 17;

/// Elements per Group-Salient Quantized RCO `Q4_0` KV group (`64`), matching
/// desktop `src/engine/kv_cache.rs::QK_GSQ_Q4` 1-to-1.
pub const QK_GSQ_Q4: usize = 64;

/// Top-2 salient FP16 outlier trailer bytes per 64-element [`KvCachePrecision::GsqQ4_0`]
/// group (`2 B` local indices `[i0, i1]` + `4 B` IEEE-754 `2×f16` salient deltas).
pub const BYTES_GSQ_Q4_SALIENT: usize = 6;

/// Encoded bytes per 64-element [`KvCachePrecision::GsqQ4_0`] KV group
/// (`2 × 18 B` FWHT/RCO `Q4_0` residual blocks + `6 B` salient FP16 trailer = `42 B`),
/// matching desktop `src/engine/kv_cache.rs::BYTES_GSQ_Q4` 1-to-1.
pub const BYTES_GSQ_Q4: usize = 2 * BYTES_Q4_0 + BYTES_GSQ_Q4_SALIENT;

/// Doubled OCP FP4 E2M1 lookup table (`2 * {0, ±0.5, ±1.0, ±1.5, ±2.0, ±3.0, ±4.0, ±6.0}`).
///
/// Exact bit-for-bit match to `src/engine/k_quants.rs::KVALUES_MXFP4_X2` and `gpu_metal.rs`.
pub const KVALUES_MXFP4_X2: [i8; 16] = [0, 1, 2, 3, 4, 6, 8, 12, 0, -1, -2, -3, -4, -6, -8, -12];

/// Exact measured GGUF weight layout profile for FunctionGemma-270M.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelWeightProfile {
    /// `functiongemma-270m-selfware-v4_5-frontier-q8layers-embq4.gguf` (`215,861,728 B` / `205.86 MiB`).
    Q8lEmbQ4,
    /// `functiongemma-270m-selfware-v4_5-frontier-awq-rco-mxfp4.gguf` (`192,360,928 B` / `183.45 MiB`).
    #[default]
    AwqRcoMxfp4EmbQ4,
}

impl ModelWeightProfile {
    /// Stable C-ABI `profile_code` (`0` = `Q8lEmbQ4`, `1` = `AwqRcoMxfp4EmbQ4`).
    pub const fn profile_code(self) -> u32 {
        match self {
            Self::Q8lEmbQ4 => 0,
            Self::AwqRcoMxfp4EmbQ4 => 1,
        }
    }

    /// Canonical v4.5 GGUF artifact filename for this FunctionGemma-270M profile.
    pub const fn gguf_filename(self) -> &'static str {
        match self {
            Self::Q8lEmbQ4 => "functiongemma-270m-selfware-v4_5-frontier-q8layers-embq4.gguf",
            Self::AwqRcoMxfp4EmbQ4 => {
                "functiongemma-270m-selfware-v4_5-frontier-awq-rco-mxfp4.gguf"
            }
        }
    }

    /// Exact total GGUF file size in bytes (measured directly from v4.5 artifacts).
    pub const fn gguf_file_bytes(self) -> u64 {
        match self {
            Self::Q8lEmbQ4 => 215_861_728,
            Self::AwqRcoMxfp4EmbQ4 => 192_360_928,
        }
    }

    /// Exact GGUF header + 262,144-token SentencePiece vocabulary bytes (WASM heap only, `0 B` VRAM).
    pub const fn header_and_vocab_bytes(self) -> u64 {
        14_729_184
    }

    /// Canonical artifact label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Q8lEmbQ4 => "v4.5 Q8L-EMBQ4 (205.86 MiB)",
            Self::AwqRcoMxfp4EmbQ4 => "v4.5 AWQ+RCO+MXFP4-EMBQ4 (183.45 MiB)",
        }
    }
}

/// KV cache precision tier for FunctionGemma-270M (`15` SWA@512 + `3` Global@`context_len`,
/// `n_head_kv = 1`, `head_dim = 256`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvCachePrecision {
    /// Standard IEEE `F16` KV cache (`2 B/elem`, `13.50 MiB` @ `2048` ctx).
    F16,
    /// FWHT-rotated `Q4_0` KV cache (`18 B / 32 elems`, `3.56×` smaller than `F32`).
    RotatedQ4_0,
    /// Asymmetric `TurboQuantK3V2` KV cache (`K=3b, V=2b`, `5.57×` smaller than `F16`).
    TurboQuantK3V2,
    /// GSQ-RCO 4-bit KV cache with top-2 FP16 salient outlier channels per 64-element group
    /// (`42 B / 64 elems`, `~3.05×` smaller than `F16` / `~6.10×` smaller than `F32`).
    #[default]
    #[serde(rename = "gsq_q4_0", alias = "gsq_rco_q4_0", alias = "gsq_rco")]
    GsqQ4_0,
}

impl KvCachePrecision {
    /// Stable C-ABI `kv_code` (`0 = F16`, `1 = RotatedQ4_0`, `2 = TurboQuantK3V2`, `3 = GsqQ4_0`).
    pub const fn kv_code(self) -> u32 {
        match self {
            Self::F16 => 0,
            Self::RotatedQ4_0 => 1,
            Self::TurboQuantK3V2 => 2,
            Self::GsqQ4_0 => 3,
        }
    }

    /// Canonical identifier matching desktop `KvPrecision::as_str`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::F16 => "f16",
            Self::RotatedQ4_0 => "rotated_q4_0",
            Self::TurboQuantK3V2 => "turboquant_k3v2",
            Self::GsqQ4_0 => "gsq_q4_0",
        }
    }

    /// Parse a KV precision token or fall back to [`Self::GsqQ4_0`] (`"gsq_q4_0"`) when `None`, blank, or unrecognized.
    pub fn parse_or_gsq_rco_fallback(raw: Option<&str>) -> Self {
        let Some(token) = raw else {
            return Self::GsqQ4_0;
        };
        match token.trim().to_ascii_lowercase().as_str() {
            "f16" | "fp16" | "float16" => Self::F16,
            "rotated_q4_0" | "rotatedq4_0" | "rotated-q4_0" | "q4_rot" => Self::RotatedQ4_0,
            "turboquant_k3v2" | "turbo_quant_k3_v2" | "turboquant-k3v2" | "turboquant" | "k3v2" => {
                Self::TurboQuantK3V2
            }
            "gsq_q4_0" | "gsq-q4_0" | "gsq-q4-0" | "gsqq4_0" | "gsq_rco" | "gsq-rco" | "gsqrco"
            | "gsq_rco_q4_0" | "gsq-rco-q4-0" | "gsq_rco_kv" | "gsq-rco-kv" | "rco_gsq" | "gsq"
            | "rco" | "" => Self::GsqQ4_0,
            _ => Self::GsqQ4_0,
        }
    }

    /// Exact byte budget for FunctionGemma-270M (`15` local SWA@512 + `3` global@`context_len`).
    pub fn kv_buffer_bytes(self, context_len: u32) -> u64 {
        let local_tokens = 15u64 * 512u64;
        let global_tokens = 3u64 * u64::from(context_len);
        let total_token_layers = local_tokens + global_tokens;
        let head_dim = 256u64;
        // K + V vectors per token-layer.
        let total_elems_per_kv = total_token_layers * head_dim;
        let raw_bytes = match self {
            // F16: 2 bytes per element for both K and V.
            Self::F16 => total_elems_per_kv * 2 * 2,
            // Q4_0: 18 bytes per 32 elements for both K and V.
            Self::RotatedQ4_0 => (total_elems_per_kv / 32) * 18 * 2,
            // TurboQuantK3V2: K = 3-bit (12 B + 2 B scale = 14 B/32), V = 2-bit (8 B + 2 B scale = 10 B/32).
            Self::TurboQuantK3V2 => (total_elems_per_kv / 32) * (14 + 10),
            // GsqQ4_0: 42 bytes per 64 elements (2x18 B FWHT/RCO Q4_0 + 6 B top-2 FP16 outliers) for both K and V.
            Self::GsqQ4_0 => (total_elems_per_kv / (QK_GSQ_Q4 as u64)) * (BYTES_GSQ_Q4 as u64) * 2,
        };
        align_up(raw_bytes, MIN_STORAGE_OFFSET_ALIGNMENT)
    }

    /// Compression ratio relative to `F16` KV (`2 B/elem`).
    pub fn compression_vs_f16(self, context_len: u32) -> f64 {
        let f16_bytes = (15u64 * 512u64 + 3u64 * u64::from(context_len)) * 256u64 * 2 * 2;
        let actual = self.kv_buffer_bytes(context_len).max(1);
        (f16_bytes as f64) / (actual as f64)
    }

    /// Compression ratio relative to `F32` KV (`4 B/elem`).
    pub fn compression_vs_f32(self, context_len: u32) -> f64 {
        let f32_bytes = (15u64 * 512u64 + 3u64 * u64::from(context_len)) * 256u64 * 2 * 4;
        let actual = self.kv_buffer_bytes(context_len).max(1);
        (f32_bytes as f64) / (actual as f64)
    }
}

/// Errors produced by Split-SOA buffer planning or block repacking.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SplitSoaError {
    /// Device storage binding ceiling is below the minimum required buffer size.
    #[error("buffer '{name}' ({bytes} B) exceeds limit ({limit} B)")]
    BindingExceedsLimit {
        /// Buffer identifier.
        name: String,
        /// Required buffer size in bytes.
        bytes: u64,
        /// Enforced limit in bytes.
        limit: u64,
    },
    /// Invalid context window length (must be a non-zero multiple of 256).
    #[error("invalid context length {0} (must be in 512..=32768 and multiple of 256)")]
    InvalidContextLength(u32),
    /// Input AoS byte slice length is not a multiple of the quantization block size.
    #[error("invalid {format} AoS byte length {actual} (must be a multiple of {block_bytes})")]
    MisalignedBlockInput {
        /// Quantization format label.
        format: &'static str,
        /// Provided byte length.
        actual: usize,
        /// Expected block stride in bytes.
        block_bytes: usize,
    },
    /// Malformed SOA buffer dimensions.
    #[error("invalid {format} SOA layout: {detail}")]
    InvalidSoaLayout {
        /// Quantization format label.
        format: &'static str,
        /// Failure detail.
        detail: String,
    },
}

/// One planned `GPUBuffer` allocation with `256 B`-aligned Split-SOA sub-regions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedGpuBuffer {
    /// Logical WebGPU buffer identifier (e.g. `"buf_emb_lo"`).
    pub name: String,
    /// Human-readable description of tensor contents.
    pub contents: String,
    /// Quantization / storage encoding summary.
    pub encoding: String,
    /// Byte offset of quantized payload (`0` for primary sub-buffer).
    pub quants_offset: u64,
    /// Exact byte length of quantized payload.
    pub quants_bytes: u64,
    /// `256 B`-aligned byte offset of packed scale sub-buffer (or `0` if unquantized).
    pub scales_offset: u64,
    /// Exact byte length of packed scales (or `0` if unquantized).
    pub scales_bytes: u64,
    /// Total `GPUBuffer` allocation size in bytes (`<= MAX_SAFE_BINDING_BYTES`).
    pub total_bytes: u64,
    /// Convenience size in MiB rounded to 3 decimal places.
    pub total_mib_x1000: u64,
}

fn default_web_agent_model_id_string() -> String {
    DEFAULT_WEB_AGENT_MODEL_ID.to_string()
}

fn default_fallback_kv_cache_precision() -> KvCachePrecision {
    DEFAULT_FALLBACK_KV_CACHE_PRECISION
}

/// Complete Split-SOA WebGPU memory and binding plan for FunctionGemma-270M.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SplitBufferPlan {
    /// Canonical default browser agent model identifier (`"functiongemma-270m-it"`).
    pub default_agent_model_id: &'static str,
    /// Model profile planned.
    pub profile: ModelWeightProfile,
    /// Profile display label.
    pub profile_label: String,
    /// KV precision selected.
    pub kv_precision: KvCachePrecision,
    /// First-class compressed KV cache fallback precision (`KvCachePrecision::GsqQ4_0`).
    pub kv_fallback_precision: KvCachePrecision,
    /// Global attention context length.
    pub context_len: u32,
    /// All planned `GPUBuffer` allocations.
    pub buffers: Vec<PlannedGpuBuffer>,
    /// Largest single `GPUBuffer` storage binding in bytes.
    pub max_single_binding_bytes: u64,
    /// Largest single binding in MiB.
    pub max_single_binding_mib: f64,
    /// Total GPU VRAM bytes across all weights, KV, scratch, and readback ring.
    pub total_vram_bytes: u64,
    /// Total GPU VRAM in MiB.
    pub total_vram_mib: f64,
    /// Estimated WASM heap bytes (header + 262k vocab + 16 MiB streaming repack staging + runtime).
    pub estimated_wasm_heap_bytes: u64,
    /// Total resident browser tab memory (`VRAM + WASM heap`) in MiB.
    pub total_tab_memory_mib: f64,
    /// True when every buffer is `<= 51 MiB` (`MAX_SAFE_BINDING_BYTES`).
    pub all_bindings_under_51_mib: bool,
    /// True when compatible with Pixel 10 & Galaxy Tab S9 (`maxStorageBufferBindingSize = 128 MiB`).
    pub fits_pixel10_tab_s9_128mib: bool,
    /// True when compatible with Safari iOS/iPadOS (`maxBufferSize = 1,024 MiB`).
    pub fits_safari_1024mib: bool,
    /// KV cache compression ratio vs `F32`.
    pub kv_compression_vs_f32: f64,
}

impl<'de> Deserialize<'de> for SplitBufferPlan {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct SplitBufferPlanWire {
            #[serde(default = "default_web_agent_model_id_string")]
            default_agent_model_id: String,
            profile: ModelWeightProfile,
            profile_label: String,
            kv_precision: KvCachePrecision,
            #[serde(default = "default_fallback_kv_cache_precision")]
            kv_fallback_precision: KvCachePrecision,
            context_len: u32,
            buffers: Vec<PlannedGpuBuffer>,
            max_single_binding_bytes: u64,
            max_single_binding_mib: f64,
            total_vram_bytes: u64,
            total_vram_mib: f64,
            estimated_wasm_heap_bytes: u64,
            total_tab_memory_mib: f64,
            all_bindings_under_51_mib: bool,
            fits_pixel10_tab_s9_128mib: bool,
            fits_safari_1024mib: bool,
            kv_compression_vs_f32: f64,
        }

        let wire = SplitBufferPlanWire::deserialize(deserializer)?;
        let default_agent_model_id = if wire.default_agent_model_id == DEFAULT_WEB_AGENT_MODEL_ID {
            DEFAULT_WEB_AGENT_MODEL_ID
        } else {
            return Err(serde::de::Error::custom(format!(
                "unsupported web agent model id '{}', expected '{DEFAULT_WEB_AGENT_MODEL_ID}'",
                wire.default_agent_model_id
            )));
        };

        Ok(Self {
            default_agent_model_id,
            profile: wire.profile,
            profile_label: wire.profile_label,
            kv_precision: wire.kv_precision,
            kv_fallback_precision: wire.kv_fallback_precision,
            context_len: wire.context_len,
            buffers: wire.buffers,
            max_single_binding_bytes: wire.max_single_binding_bytes,
            max_single_binding_mib: wire.max_single_binding_mib,
            total_vram_bytes: wire.total_vram_bytes,
            total_vram_mib: wire.total_vram_mib,
            estimated_wasm_heap_bytes: wire.estimated_wasm_heap_bytes,
            total_tab_memory_mib: wire.total_tab_memory_mib,
            all_bindings_under_51_mib: wire.all_bindings_under_51_mib,
            fits_pixel10_tab_s9_128mib: wire.fits_pixel10_tab_s9_128mib,
            fits_safari_1024mib: wire.fits_safari_1024mib,
            kv_compression_vs_f32: wire.kv_compression_vs_f32,
        })
    }
}

/// Align `value` upward to the nearest multiple of `alignment` (power of two).
#[inline]
pub const fn align_up(value: u64, alignment: u64) -> u64 {
    let mask = alignment - 1;
    (value + mask) & !mask
}

/// Plan the complete Split-SOA WebGPU buffer layout for FunctionGemma-270M.
///
/// Guarantees every single `GPUBuffer` storage binding stays strictly `<= MAX_SAFE_BINDING_BYTES`
/// (`51 MiB`) and `<= device_max_storage_binding_bytes`.
pub fn plan_split_buffers(
    profile: ModelWeightProfile,
    kv_precision: KvCachePrecision,
    context_len: u32,
    device_max_storage_binding_bytes: u64,
    device_max_buffer_bytes: u64,
) -> Result<SplitBufferPlan, SplitSoaError> {
    if !(512..=32_768).contains(&context_len) || !context_len.is_multiple_of(256) {
        return Err(SplitSoaError::InvalidContextLength(context_len));
    }

    // Tied Q4_0 token_embd.weight (640 x 262,144): split into 2 x 131,072-row shards.
    // Each shard has 131,072 * (640 / 32) = 2,621,440 blocks.
    // Quants: 2,621,440 * 16 B = 41,943,040 B (40.000 MiB).
    // Scales: 2,621,440 * 2 B  =  5,242,880 B ( 5.000 MiB).
    let emb_shard_qs = 41_943_040u64;
    let emb_shard_scales = 5_242_880u64;

    let (blk0_qs, blk0_scales, blk0_enc, blk1_qs, blk1_scales, blk1_enc) = match profile {
        ModelWeightProfile::Q8lEmbQ4 => {
            // 9 layers * 5,918,720 B/layer = 53,268,480 B (1,566,720 Q8_0 blocks per half).
            // Quants: 1,566,720 * 32 B = 50,135,040 B; Scales: 1,566,720 * 2 B = 3,133,440 B.
            (
                50_135_040u64,
                3_133_440u64,
                "Split-SOA Q8_0 (quants: vec4<u32>, scales: f16x2 u32)",
                50_135_040u64,
                3_133_440u64,
                "Split-SOA Q8_0 (quants: vec4<u32>, scales: f16x2 u32)",
            )
        }
        ModelWeightProfile::AwqRcoMxfp4EmbQ4 => {
            // Exact measured v4.5 AWQ+RCO+MXFP4-EMBQ4 split:
            // Layers 0..8: 29,245,440 B Q8_0 (860,160 blocks) + 12,011,520 B MXFP4 (706,560 blocks)
            //   quants = 860,160*32 + 706,560*16 = 27,525,120 + 11,304,960 = 38,830,080 B
            //   scales = 860,160*2  + 706,560*1  =  1,720,320 +    706,560 =  2,426,880 B
            // Layers 9..17: 30,289,920 B Q8_0 (890,880 blocks) + 11,489,280 B MXFP4 (675,840 blocks)
            //   quants = 890,880*32 + 675,840*16 = 28,508,160 + 10,813,440 = 39,321,600 B
            //   scales = 890,880*2  + 675,840*1  =  1,781,760 +    675,840 =  2,457,600 B
            (
                38_830_080u64,
                2_426_880u64,
                "Split-SOA Mixed Q8_0 + OCP MXFP4 (vec4<u32> + f16x2/e8m0x4 u32)",
                39_321_600u64,
                2_457_600u64,
                "Split-SOA Mixed Q8_0 + OCP MXFP4 (vec4<u32> + f16x2/e8m0x4 u32)",
            )
        }
    };

    let kv_bytes = kv_precision.kv_buffer_bytes(context_len);
    let scratch_bytes = align_up(2_621_440, MIN_STORAGE_OFFSET_ALIGNMENT); // 2.50 MiB activations + 1024 partial argmax pairs
    let readback_bytes = 256u64; // 2-slot ping-pong 8B (token_id, logit) MAP_READ ring aligned to 256 B

    let buffers = vec![
        make_soa_buffer(
            "buf_emb_lo",
            "token_embd.weight rows 0..131,072 (tied LM-head shard 0)",
            "Split-SOA Q4_0 (qs: vec4<u32>, scales: f16x2 u32)",
            emb_shard_qs,
            emb_shard_scales,
        ),
        make_soa_buffer(
            "buf_emb_hi",
            "token_embd.weight rows 131,072..262,144 (tied LM-head shard 1)",
            "Split-SOA Q4_0 (qs: vec4<u32>, scales: f16x2 u32)",
            emb_shard_qs,
            emb_shard_scales,
        ),
        make_soa_buffer(
            "buf_blk_0_8",
            "Transformer layers 0..8 attention + FFN weights",
            blk0_enc,
            blk0_qs,
            blk0_scales,
        ),
        make_soa_buffer(
            "buf_blk_9_17",
            "Transformer layers 9..17 attention + FFN weights",
            blk1_enc,
            blk1_qs,
            blk1_scales,
        ),
        make_flat_buffer(
            "buf_norms",
            "output_norm + 6x18 Gemma 3 RMSNorm vectors (109 tensors)",
            "Contiguous F32",
            223_744,
        ),
        make_flat_buffer(
            "buf_kv",
            &format!("KV cache (15 SWA@512 + 3 Global@{context_len})"),
            &format!("{kv_precision:?}"),
            kv_bytes,
        ),
        make_flat_buffer(
            "buf_scratch",
            "Activations (x, qkv, attn_out, ffn_hidden) + 1,024 partial argmax pairs",
            "Contiguous F32 + ArgmaxPair",
            scratch_bytes,
        ),
        make_flat_buffer(
            "buf_readback_ring",
            "2-slot ping-pong MAP_READ staging ring (8 B token_id + max_logit)",
            "MAP_READ | COPY_DST",
            readback_bytes,
        ),
    ];

    let effective_limit = device_max_storage_binding_bytes
        .min(device_max_buffer_bytes)
        .min(MAX_SAFE_BINDING_BYTES);

    let mut max_binding = 0u64;
    let mut total_vram = 0u64;
    for b in &buffers {
        max_binding = max_binding.max(b.total_bytes);
        total_vram += b.total_bytes;
        if b.total_bytes > effective_limit {
            return Err(SplitSoaError::BindingExceedsLimit {
                name: b.name.clone(),
                bytes: b.total_bytes,
                limit: effective_limit,
            });
        }
    }

    // Header + 262k vocab (14.05 MiB) + 16 MiB streaming OPFS staging + ~12 MiB WASM runtime/PQ.
    let estimated_wasm_heap_bytes =
        profile.header_and_vocab_bytes() + 16 * 1024 * 1024 + 12 * 1024 * 1024;
    let total_tab_memory_mib =
        ((total_vram + estimated_wasm_heap_bytes) as f64) / (1024.0 * 1024.0);

    Ok(SplitBufferPlan {
        default_agent_model_id: DEFAULT_WEB_AGENT_MODEL_ID,
        profile,
        profile_label: profile.label().to_string(),
        kv_precision,
        kv_fallback_precision: DEFAULT_FALLBACK_KV_CACHE_PRECISION,
        context_len,
        buffers,
        max_single_binding_bytes: max_binding,
        max_single_binding_mib: round3((max_binding as f64) / (1024.0 * 1024.0)),
        total_vram_bytes: total_vram,
        total_vram_mib: round3((total_vram as f64) / (1024.0 * 1024.0)),
        estimated_wasm_heap_bytes,
        total_tab_memory_mib: round3(total_tab_memory_mib),
        all_bindings_under_51_mib: max_binding <= MAX_SAFE_BINDING_BYTES,
        fits_pixel10_tab_s9_128mib: max_binding <= WEBGPU_FLOOR_BINDING_BYTES,
        fits_safari_1024mib: max_binding <= SAFARI_MAX_BUFFER_BYTES
            && total_vram <= SAFARI_MAX_BUFFER_BYTES,
        kv_compression_vs_f32: round3(kv_precision.compression_vs_f32(context_len)),
    })
}

fn make_soa_buffer(
    name: &str,
    contents: &str,
    encoding: &str,
    quants_bytes: u64,
    scales_bytes: u64,
) -> PlannedGpuBuffer {
    let scales_offset = align_up(quants_bytes, MIN_STORAGE_OFFSET_ALIGNMENT);
    let total_bytes = align_up(scales_offset + scales_bytes, MIN_STORAGE_OFFSET_ALIGNMENT);
    PlannedGpuBuffer {
        name: name.to_string(),
        contents: contents.to_string(),
        encoding: encoding.to_string(),
        quants_offset: 0,
        quants_bytes,
        scales_offset,
        scales_bytes,
        total_bytes,
        total_mib_x1000: (total_bytes * 1000) / (1024 * 1024),
    }
}

fn make_flat_buffer(
    name: &str,
    contents: &str,
    encoding: &str,
    raw_bytes: u64,
) -> PlannedGpuBuffer {
    let total_bytes = align_up(raw_bytes, MIN_STORAGE_OFFSET_ALIGNMENT);
    PlannedGpuBuffer {
        name: name.to_string(),
        contents: contents.to_string(),
        encoding: encoding.to_string(),
        quants_offset: 0,
        quants_bytes: raw_bytes,
        scales_offset: 0,
        scales_bytes: 0,
        total_bytes,
        total_mib_x1000: (total_bytes * 1000) / (1024 * 1024),
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

// ---------------------------------------------------------------------------
// Exact IEEE-754 f16 & OCP E8M0 Converters
// ---------------------------------------------------------------------------

/// Convert IEEE-754 binary16 (`u16`) to `f32` bit-accurately (normal, subnormal, zero, inf, NaN).
#[inline]
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = u32::from((h >> 10) & 0x1F);
    let mant = u32::from(h & 0x03FF);

    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            // Subnormal f16 -> normalize into f32.
            let mut m = mant;
            let mut e: i32 = -14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            let f32_exp = ((e + 127) as u32) << 23;
            sign | f32_exp | (m << 13)
        }
    } else if exp == 0x1F {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        let f32_exp = (exp + (127 - 15)) << 23;
        sign | f32_exp | (mant << 13)
    };
    f32::from_bits(bits)
}

/// Convert `f32` to IEEE-754 binary16 (`u16`) with round-to-nearest-even.
#[inline]
pub fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32;
    let mant = bits & 0x007F_FFFF;

    if exp == 0xFF {
        // Inf or NaN.
        return if mant == 0 {
            sign | 0x7C00
        } else {
            sign | 0x7C00 | ((mant >> 13) as u16).max(1)
        };
    }

    let unbiased = exp - 127;
    if unbiased > 15 {
        return sign | 0x7C00; // Overflow to infinity.
    }
    if unbiased < -24 {
        return sign; // Underflow to signed zero.
    }
    if unbiased < -14 {
        // Subnormal f16.
        let shift = (-14 - unbiased) as u32;
        let full_mant = mant | 0x0080_0000;
        let shifted = full_mant >> (shift + 13);
        return sign | (shifted as u16);
    }

    let h_exp = ((unbiased + 15) as u16) << 10;
    let h_mant = (mant >> 13) as u16;
    let round_bit = (mant >> 12) & 1;
    let sticky = (mant & 0x0FFF) != 0;
    let mut out = sign | h_exp | h_mant;
    if round_bit != 0 && (sticky || (out & 1) != 0) {
        out = out.wrapping_add(1);
    }
    out
}

/// Exact bit-for-bit match to `ggml_e8m0_to_fp32_half(uint8_t x) = 0.5 * 2^(x - 127)`.
#[inline]
pub fn e8m0_to_f32_half(x: u8) -> f32 {
    if x == 255 {
        return 0.0;
    }
    let bits: u32 = if x < 2 {
        0x0020_0000u32 << x
    } else {
        (u32::from(x) - 1) << 23
    };
    f32::from_bits(bits)
}

// ---------------------------------------------------------------------------
// Split-SOA Repackers & Bit-Exact Dequantizers (Q4_0, Q8_0, MXFP4)
// ---------------------------------------------------------------------------

/// 16-byte-aligned Split-SOA `Q4_0` slab ready for `GPUQueue.writeBuffer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Q4_0SoaBuffer {
    /// Number of 32-element blocks repacked.
    pub n_blocks: usize,
    /// Packed nibbles: `4 × u32` (`vec4<u32>`, `16 B`) per block.
    pub qs_u32: Vec<u32>,
    /// Packed `f16x2` scales: 2 blocks per `u32` (zero-padded if `n_blocks` is odd).
    pub scales_f16x2_u32: Vec<u32>,
}

/// 16-byte-aligned Split-SOA `Q8_0` slab ready for `GPUQueue.writeBuffer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Q8_0SoaBuffer {
    /// Number of 32-element blocks repacked.
    pub n_blocks: usize,
    /// Packed signed `i8` quants: `8 × u32` (`2 × vec4<u32>`, `32 B`) per block.
    pub quants_u32: Vec<u32>,
    /// Packed `f16x2` scales: 2 blocks per `u32` (zero-padded if `n_blocks` is odd).
    pub scales_f16x2_u32: Vec<u32>,
}

/// 16-byte-aligned Split-SOA OCP `MXFP4` slab ready for `GPUQueue.writeBuffer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mxfp4SoaBuffer {
    /// Number of 32-element blocks repacked.
    pub n_blocks: usize,
    /// Packed FP4 E2M1 nibbles: `4 × u32` (`vec4<u32>`, `16 B`) per block.
    pub nibbles_u32: Vec<u32>,
    /// Packed `4 × E8M0` scale bytes per `u32` (zero-padded at tail).
    pub scales_e8m0_u32: Vec<u32>,
}

/// Repack GGML AoS `Q4_0` (`18 B/block`) into 16-byte-aligned Split-SOA buffers.
pub fn repack_q4_0_to_soa(aos: &[u8]) -> Result<Q4_0SoaBuffer, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_Q4_0) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "Q4_0",
            actual: aos.len(),
            block_bytes: BYTES_Q4_0,
        });
    }
    let n_blocks = aos.len() / BYTES_Q4_0;
    let mut qs_u32 = Vec::with_capacity(n_blocks * 4);
    let mut scales_f16x2_u32 = vec![0u32; n_blocks.div_ceil(2)];

    for (b, block) in aos.as_chunks::<BYTES_Q4_0>().0.iter().enumerate() {
        let scale_u16 = u16::from_le_bytes([block[0], block[1]]);
        if (b & 1) == 0 {
            scales_f16x2_u32[b >> 1] |= u32::from(scale_u16);
        } else {
            scales_f16x2_u32[b >> 1] |= u32::from(scale_u16) << 16;
        }
        for w in 0..4 {
            let off = 2 + w * 4;
            qs_u32.push(u32::from_le_bytes([
                block[off],
                block[off + 1],
                block[off + 2],
                block[off + 3],
            ]));
        }
    }

    Ok(Q4_0SoaBuffer {
        n_blocks,
        qs_u32,
        scales_f16x2_u32,
    })
}

/// Dequantize GGML AoS `Q4_0` bytes into `f32` values (matches `quant_kernels.rs::dequantize_q4_0_block`).
pub fn dequantize_q4_0_aos(aos: &[u8]) -> Result<Vec<f32>, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_Q4_0) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "Q4_0",
            actual: aos.len(),
            block_bytes: BYTES_Q4_0,
        });
    }
    let n_blocks = aos.len() / BYTES_Q4_0;
    let mut out = vec![0.0f32; n_blocks * QK_BLOCK_32];
    for (b, block) in aos.as_chunks::<BYTES_Q4_0>().0.iter().enumerate() {
        let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let base = b * QK_BLOCK_32;
        for j in 0..16 {
            let byte = block[2 + j];
            let lo = i32::from(byte & 0x0F) - 8;
            let hi = i32::from(byte >> 4) - 8;
            out[base + j] = (lo as f32) * d;
            out[base + 16 + j] = (hi as f32) * d;
        }
    }
    Ok(out)
}

/// Dequantize a Split-SOA `Q4_0` buffer into `f32` values (bit-exact with [`dequantize_q4_0_aos`]).
pub fn dequantize_q4_0_soa(soa: &Q4_0SoaBuffer) -> Result<Vec<f32>, SplitSoaError> {
    if soa.qs_u32.len() != soa.n_blocks * 4
        || soa.scales_f16x2_u32.len() != soa.n_blocks.div_ceil(2)
    {
        return Err(SplitSoaError::InvalidSoaLayout {
            format: "Q4_0",
            detail: "qs or scales length mismatch".to_string(),
        });
    }
    let mut out = vec![0.0f32; soa.n_blocks * QK_BLOCK_32];
    for b in 0..soa.n_blocks {
        let packed = soa.scales_f16x2_u32[b >> 1];
        let scale_u16 = if (b & 1) == 0 {
            (packed & 0xFFFF) as u16
        } else {
            (packed >> 16) as u16
        };
        let d = f16_to_f32(scale_u16);
        let base = b * QK_BLOCK_32;
        for w in 0..4 {
            let word = soa.qs_u32[b * 4 + w];
            for j in 0..4 {
                let byte = ((word >> (j * 8)) & 0xFF) as u8;
                let idx = w * 4 + j;
                out[base + idx] = (i32::from(byte & 0x0F) - 8) as f32 * d;
                out[base + 16 + idx] = (i32::from(byte >> 4) - 8) as f32 * d;
            }
        }
    }
    Ok(out)
}

/// Repack GGML AoS `Q8_0` (`34 B/block`) into 16-byte-aligned Split-SOA buffers.
pub fn repack_q8_0_to_soa(aos: &[u8]) -> Result<Q8_0SoaBuffer, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_Q8_0) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "Q8_0",
            actual: aos.len(),
            block_bytes: BYTES_Q8_0,
        });
    }
    let n_blocks = aos.len() / BYTES_Q8_0;
    let mut quants_u32 = Vec::with_capacity(n_blocks * 8);
    let mut scales_f16x2_u32 = vec![0u32; n_blocks.div_ceil(2)];

    for (b, block) in aos.as_chunks::<BYTES_Q8_0>().0.iter().enumerate() {
        let scale_u16 = u16::from_le_bytes([block[0], block[1]]);
        if (b & 1) == 0 {
            scales_f16x2_u32[b >> 1] |= u32::from(scale_u16);
        } else {
            scales_f16x2_u32[b >> 1] |= u32::from(scale_u16) << 16;
        }
        for w in 0..8 {
            let off = 2 + w * 4;
            quants_u32.push(u32::from_le_bytes([
                block[off],
                block[off + 1],
                block[off + 2],
                block[off + 3],
            ]));
        }
    }

    Ok(Q8_0SoaBuffer {
        n_blocks,
        quants_u32,
        scales_f16x2_u32,
    })
}

/// Dequantize GGML AoS `Q8_0` bytes into `f32` values (matches `quant_kernels.rs::dequantize_q8_0_block`).
pub fn dequantize_q8_0_aos(aos: &[u8]) -> Result<Vec<f32>, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_Q8_0) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "Q8_0",
            actual: aos.len(),
            block_bytes: BYTES_Q8_0,
        });
    }
    let n_blocks = aos.len() / BYTES_Q8_0;
    let mut out = vec![0.0f32; n_blocks * QK_BLOCK_32];
    for (b, block) in aos.as_chunks::<BYTES_Q8_0>().0.iter().enumerate() {
        let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let base = b * QK_BLOCK_32;
        for i in 0..QK_BLOCK_32 {
            out[base + i] = f32::from(block[2 + i] as i8) * d;
        }
    }
    Ok(out)
}

/// Dequantize a Split-SOA `Q8_0` buffer into `f32` values (bit-exact with [`dequantize_q8_0_aos`]).
pub fn dequantize_q8_0_soa(soa: &Q8_0SoaBuffer) -> Result<Vec<f32>, SplitSoaError> {
    if soa.quants_u32.len() != soa.n_blocks * 8
        || soa.scales_f16x2_u32.len() != soa.n_blocks.div_ceil(2)
    {
        return Err(SplitSoaError::InvalidSoaLayout {
            format: "Q8_0",
            detail: "quants or scales length mismatch".to_string(),
        });
    }
    let mut out = vec![0.0f32; soa.n_blocks * QK_BLOCK_32];
    for b in 0..soa.n_blocks {
        let packed = soa.scales_f16x2_u32[b >> 1];
        let scale_u16 = if (b & 1) == 0 {
            (packed & 0xFFFF) as u16
        } else {
            (packed >> 16) as u16
        };
        let d = f16_to_f32(scale_u16);
        let base = b * QK_BLOCK_32;
        for w in 0..8 {
            let bytes = soa.quants_u32[b * 8 + w].to_le_bytes();
            for j in 0..4 {
                out[base + w * 4 + j] = f32::from(bytes[j] as i8) * d;
            }
        }
    }
    Ok(out)
}

/// Repack GGML AoS OCP `MXFP4` (`17 B/block = 1 B E8M0 + 16 B nibbles`) into Split-SOA buffers.
pub fn repack_mxfp4_to_soa(aos: &[u8]) -> Result<Mxfp4SoaBuffer, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_MXFP4) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "MXFP4",
            actual: aos.len(),
            block_bytes: BYTES_MXFP4,
        });
    }
    let n_blocks = aos.len() / BYTES_MXFP4;
    let mut nibbles_u32 = Vec::with_capacity(n_blocks * 4);
    let mut scales_e8m0_u32 = vec![0u32; n_blocks.div_ceil(4)];

    for (b, block) in aos.as_chunks::<BYTES_MXFP4>().0.iter().enumerate() {
        scales_e8m0_u32[b >> 2] |= u32::from(block[0]) << ((b & 3) * 8);
        for w in 0..4 {
            let off = 1 + w * 4;
            nibbles_u32.push(u32::from_le_bytes([
                block[off],
                block[off + 1],
                block[off + 2],
                block[off + 3],
            ]));
        }
    }

    Ok(Mxfp4SoaBuffer {
        n_blocks,
        nibbles_u32,
        scales_e8m0_u32,
    })
}

/// Dequantize GGML AoS OCP `MXFP4` bytes into `f32` values (matches `k_quants.rs::dequantize_mxfp4_block`).
pub fn dequantize_mxfp4_aos(aos: &[u8]) -> Result<Vec<f32>, SplitSoaError> {
    if !aos.len().is_multiple_of(BYTES_MXFP4) {
        return Err(SplitSoaError::MisalignedBlockInput {
            format: "MXFP4",
            actual: aos.len(),
            block_bytes: BYTES_MXFP4,
        });
    }
    let n_blocks = aos.len() / BYTES_MXFP4;
    let mut out = vec![0.0f32; n_blocks * QK_BLOCK_32];
    for (b, block) in aos.as_chunks::<BYTES_MXFP4>().0.iter().enumerate() {
        let d_half = e8m0_to_f32_half(block[0]);
        let base = b * QK_BLOCK_32;
        for j in 0..16 {
            let q = block[1 + j];
            out[base + j] = d_half * f32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize]);
            out[base + 16 + j] = d_half * f32::from(KVALUES_MXFP4_X2[(q >> 4) as usize]);
        }
    }
    Ok(out)
}

/// Dequantize a Split-SOA `MXFP4` buffer into `f32` values (bit-exact with [`dequantize_mxfp4_aos`]).
pub fn dequantize_mxfp4_soa(soa: &Mxfp4SoaBuffer) -> Result<Vec<f32>, SplitSoaError> {
    if soa.nibbles_u32.len() != soa.n_blocks * 4
        || soa.scales_e8m0_u32.len() != soa.n_blocks.div_ceil(4)
    {
        return Err(SplitSoaError::InvalidSoaLayout {
            format: "MXFP4",
            detail: "nibbles or scales length mismatch".to_string(),
        });
    }
    let mut out = vec![0.0f32; soa.n_blocks * QK_BLOCK_32];
    for b in 0..soa.n_blocks {
        let e = ((soa.scales_e8m0_u32[b >> 2] >> ((b & 3) * 8)) & 0xFF) as u8;
        let d_half = e8m0_to_f32_half(e);
        let base = b * QK_BLOCK_32;
        for w in 0..4 {
            let word = soa.nibbles_u32[b * 4 + w];
            for j in 0..4 {
                let q = ((word >> (j * 8)) & 0xFF) as u8;
                let idx = w * 4 + j;
                out[base + idx] = d_half * f32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize]);
                out[base + 16 + idx] = d_half * f32::from(KVALUES_MXFP4_X2[(q >> 4) as usize]);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_buffer_plan_caps_every_binding_under_51_mib_for_both_profiles_and_kv_tiers() {
        for profile in [
            ModelWeightProfile::Q8lEmbQ4,
            ModelWeightProfile::AwqRcoMxfp4EmbQ4,
        ] {
            for kv in [
                KvCachePrecision::F16,
                KvCachePrecision::RotatedQ4_0,
                KvCachePrecision::TurboQuantK3V2,
                KvCachePrecision::GsqQ4_0,
            ] {
                let plan = plan_split_buffers(
                    profile,
                    kv,
                    2048,
                    WEBGPU_FLOOR_BINDING_BYTES,
                    SAFARI_MAX_BUFFER_BYTES,
                )
                .expect("plan must succeed under Pixel 10 / Tab S9 128 MiB floor");
                assert!(plan.all_bindings_under_51_mib);
                assert!(plan.fits_pixel10_tab_s9_128mib);
                assert!(plan.fits_safari_1024mib);
                assert!(plan.max_single_binding_bytes <= MAX_SAFE_BINDING_BYTES);
                for buf in &plan.buffers {
                    assert_eq!(buf.total_bytes % MIN_STORAGE_OFFSET_ALIGNMENT, 0);
                    assert_eq!(buf.scales_offset % MIN_STORAGE_OFFSET_ALIGNMENT, 0);
                }
            }
        }

        // Exact Q8L-EMBQ4 max binding check (~50.80 MiB) vs MXFP4 max binding (45.00 MiB).
        let q8 = plan_split_buffers(
            ModelWeightProfile::Q8lEmbQ4,
            KvCachePrecision::F16,
            2048,
            WEBGPU_FLOOR_BINDING_BYTES,
            SAFARI_MAX_BUFFER_BYTES,
        )
        .unwrap();
        let mx = plan_split_buffers(
            ModelWeightProfile::AwqRcoMxfp4EmbQ4,
            KvCachePrecision::TurboQuantK3V2,
            2048,
            WEBGPU_FLOOR_BINDING_BYTES,
            SAFARI_MAX_BUFFER_BYTES,
        )
        .unwrap();
        assert_eq!(q8.max_single_binding_bytes, 53_268_480);
        assert_eq!(mx.max_single_binding_bytes, 47_185_920);
        assert!(mx.total_vram_bytes < q8.total_vram_bytes);
        assert!(mx.kv_compression_vs_f32 > 10.0);
    }

    #[test]
    fn q4_0_q8_0_mxfp4_soa_repack_matches_aos_dequant_bit_for_bit() {
        // Odd block count (5 blocks) verifies tail padding of packed scales (f16x2 and e8m0x4).
        let n_blocks = 5usize;

        // 1. Q4_0
        let mut q4_aos = Vec::with_capacity(n_blocks * BYTES_Q4_0);
        for b in 0..n_blocks {
            let scale = f32_to_f16(0.125 * (b as f32 + 1.0));
            q4_aos.extend_from_slice(&scale.to_le_bytes());
            for j in 0..16u8 {
                let lo = (b as u8 * 3 + j) & 0x0F;
                let hi = (b as u8 * 5 + 15 - j) & 0x0F;
                q4_aos.push(lo | (hi << 4));
            }
        }
        let q4_soa = repack_q4_0_to_soa(&q4_aos).unwrap();
        assert_eq!(
            dequantize_q4_0_aos(&q4_aos).unwrap(),
            dequantize_q4_0_soa(&q4_soa).unwrap()
        );

        // 2. Q8_0
        let mut q8_aos = Vec::with_capacity(n_blocks * BYTES_Q8_0);
        for b in 0..n_blocks {
            let scale = f32_to_f16(-0.0625 * (b as f32 + 1.0));
            q8_aos.extend_from_slice(&scale.to_le_bytes());
            for j in 0..32i32 {
                let v = ((j * 9 - 120 + (b as i32) * 11).clamp(-127, 127)) as i8;
                q8_aos.push(v as u8);
            }
        }
        let q8_soa = repack_q8_0_to_soa(&q8_aos).unwrap();
        assert_eq!(
            dequantize_q8_0_aos(&q8_aos).unwrap(),
            dequantize_q8_0_soa(&q8_soa).unwrap()
        );

        // 3. MXFP4 (including E8M0 edge values: 0, 1, 127, 130, 255 NaN sentinel -> 0.0)
        let e8m0_vals = [0u8, 1u8, 127u8, 130u8, 255u8];
        let mut mx_aos = Vec::with_capacity(n_blocks * BYTES_MXFP4);
        for (b, &e) in e8m0_vals.iter().enumerate() {
            mx_aos.push(e);
            for j in 0..16u8 {
                let lo = (b as u8 + j) & 0x0F;
                let hi = (15 - j + b as u8) & 0x0F;
                mx_aos.push(lo | (hi << 4));
            }
        }
        let mx_soa = repack_mxfp4_to_soa(&mx_aos).unwrap();
        assert_eq!(
            dequantize_mxfp4_aos(&mx_aos).unwrap(),
            dequantize_mxfp4_soa(&mx_soa).unwrap()
        );
    }

    #[test]
    fn f16_roundtrip_handles_normals_subnormals_and_zero() {
        for v in [0.0f32, -0.0, 1.0, -2.5, 0.0625, 65504.0, 0.000061035156] {
            let h = f32_to_f16(v);
            let back = f16_to_f32(h);
            assert!((v - back).abs() <= 1e-4, "v={v} back={back}");
        }
        assert_eq!(e8m0_to_f32_half(127), 0.5);
        assert_eq!(e8m0_to_f32_half(128), 1.0);
        assert_eq!(e8m0_to_f32_half(255), 0.0);
    }

    #[test]
    fn default_web_model_and_gsq_rco_kv_precision_meet_51mib_ceiling_up_to_32k_context() {
        assert_eq!(DEFAULT_WEB_MODEL_ID, "functiongemma-270m-it");
        assert_eq!(
            ModelWeightProfile::default(),
            ModelWeightProfile::AwqRcoMxfp4EmbQ4
        );
        assert_eq!(ModelWeightProfile::default().gguf_file_bytes(), 192_360_928);
        assert_eq!(KvCachePrecision::default(), KvCachePrecision::GsqQ4_0);

        for alias in [
            Some("gsq_q4_0"),
            Some("GSQ_RCO"),
            Some("gsq-rco"),
            Some("gsq"),
            Some("rco"),
            Some(""),
            Some("   "),
            Some("unrecognized_future_kv"),
            None,
        ] {
            assert_eq!(
                KvCachePrecision::parse_or_gsq_rco_fallback(alias),
                KvCachePrecision::GsqQ4_0,
                "expected GsqQ4_0 fallback for {alias:?}"
            );
        }
        assert_eq!(
            KvCachePrecision::parse_or_gsq_rco_fallback(Some("fp16")),
            KvCachePrecision::F16
        );
        assert_eq!(
            KvCachePrecision::parse_or_gsq_rco_fallback(Some("q4_rot")),
            KvCachePrecision::RotatedQ4_0
        );
        assert_eq!(
            KvCachePrecision::parse_or_gsq_rco_fallback(Some("turboquant")),
            KvCachePrecision::TurboQuantK3V2
        );

        let ratio_f16 = KvCachePrecision::GsqQ4_0.compression_vs_f16(2048);
        let ratio_f32 = KvCachePrecision::GsqQ4_0.compression_vs_f32(2048);
        assert!((ratio_f16 - (64.0 / 21.0)).abs() < 1e-6);
        assert!((ratio_f32 - (128.0 / 21.0)).abs() < 1e-6);

        for ctx in [2048u32, 8192, 32768] {
            let kv_bytes = KvCachePrecision::GsqQ4_0.kv_buffer_bytes(ctx);
            assert!(
                kv_bytes < MAX_SAFE_BINDING_BYTES,
                "GsqQ4_0 KV at ctx={ctx} ({kv_bytes} B) must stay strictly < 51 MiB"
            );
            let plan = plan_split_buffers(
                ModelWeightProfile::default(),
                KvCachePrecision::default(),
                ctx,
                WEBGPU_FLOOR_BINDING_BYTES,
                SAFARI_MAX_BUFFER_BYTES,
            )
            .expect("default AwqRcoMxfp4EmbQ4 + GsqQ4_0 plan must fit");
            assert!(plan.all_bindings_under_51_mib);
            assert!(plan.fits_pixel10_tab_s9_128mib);
            assert!(plan.fits_safari_1024mib);
            assert!(plan.max_single_binding_bytes <= MAX_SAFE_BINDING_BYTES);
            assert_eq!(plan.kv_compression_vs_f32, 6.095);
        }

        // Verify both Q8lEmbQ4 (profile_code=0) and AwqRcoMxfp4EmbQ4 (profile_code=1) across
        // the full 512..=32,768 context sweep with GsqQ4_0 KV + SplitBufferPlan JSON roundtrip.
        assert_eq!(DEFAULT_WEB_AGENT_MODEL_ID, "functiongemma-270m-it");
        assert_eq!(
            DEFAULT_FALLBACK_KV_CACHE_PRECISION,
            KvCachePrecision::GsqQ4_0
        );
        assert_eq!(KvCachePrecision::GsqQ4_0.kv_buffer_bytes(512), 3_096_576);
        assert_eq!(KvCachePrecision::GsqQ4_0.kv_buffer_bytes(2048), 4_644_864);
        assert_eq!(
            KvCachePrecision::GsqQ4_0.kv_buffer_bytes(32_768),
            35_610_624
        );

        for profile in [
            ModelWeightProfile::Q8lEmbQ4,
            ModelWeightProfile::AwqRcoMxfp4EmbQ4,
        ] {
            for ctx in [512u32, 1024, 2048, 4096, 8192, 16_384, 32_768] {
                let plan = plan_split_buffers(
                    profile,
                    KvCachePrecision::GsqQ4_0,
                    ctx,
                    WEBGPU_FLOOR_BINDING_BYTES,
                    SAFARI_MAX_BUFFER_BYTES,
                )
                .unwrap();
                assert_eq!(plan.default_agent_model_id, "functiongemma-270m-it");
                assert_eq!(plan.kv_fallback_precision, KvCachePrecision::GsqQ4_0);
                assert!(plan.all_bindings_under_51_mib);
                assert!(plan.fits_pixel10_tab_s9_128mib);
                assert!(plan.fits_safari_1024mib);
                let encoded = serde_json::to_string(&plan).unwrap();
                let decoded: SplitBufferPlan = serde_json::from_str(&encoded).unwrap();
                assert_eq!(decoded, plan);
            }
        }
    }
}
