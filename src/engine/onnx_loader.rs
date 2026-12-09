//! Zero-dependency pure-Rust ONNX-GQA external-data weight & tokenizer loader.
//!
//! Enables Selfware's zero-external-runtime pure-Rust inference engine
//! ([`crate::engine::native_gemma3::NativeGemma3Engine`]) to directly load
//! `onnx-community/functiongemma-270m-it-ONNX-GQA` (`model_q4f16.onnx`,
//! `model_fp16.onnx`, `model_q4.onnx`) alongside its `.onnx_data` external
//! weights, `config.json`, and Hugging Face `tokenizer.json` — without linking
//! ONNX Runtime C++ (`libonnxruntime`), preserving App Store Guideline 2.5.2
//! compliance, Apple Metal single-CB GPU kernels, Android Vulkan SPIR-V / NEON,
//! and 4-bit compressed KV caches (`RotatedQ4_0`, `GsqQ4_0`, `TurboQuantK3V2`).
//!
//! # Conversion Mechanics (Zero-Loss & Constant-RAM Streaming)
//! - ONNX `com.microsoft::MatMulNBits` (`bits = 4`, `block_size = 32`,
//!   symmetric implicit zero-point `8`, `F16` or `F32` scales) packs adjacent
//!   nibbles `(2*j, 2*j + 1)` per byte with separate `[N, K/32]` scales.
//! - GGUF `Q4_0` packs split-half nibbles `(j, j + 16)` per byte with a
//!   2-byte IEEE-754 `f16` scale prefix (`18 B / 32 elems`).
//! - Repacking each 32-element block is **100% bit-exact** (zero dequantization
//!   or requantization error) and streams in constant `<= 2 MiB` RAM into a
//!   32-byte-aligned GGUF v3 sidecar cached alongside the `.onnx` file so
//!   subsequent loads zero-copy `mmap` directly onto Apple Metal UMA / Android.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::Value;

use super::gguf_preflight::GgmlType;
use super::quant_kernels::{f16_to_f32, f32_to_f16, quantize_q4_0_block, quantize_q8_0_block};

/// Optional streaming quantization applied to `model.embed_tokens.weight`
/// (`335.5 MiB` F16 in `onnx-community/functiongemma-270m-it-ONNX-GQA`) during
/// pure-Rust ONNX-to-GGUF conversion.
///
/// Shrinking `embed_tokens` from `F16` (`335.5 MiB`) to `Q4_0` (`94.4 MiB`) or
/// `Q8_0` (`178.3 MiB`) cuts total bundled FunctionGemma size from `426 MiB` to
/// **`~165 MiB` (`Q4_0`)** or **`~249 MiB` (`Q8_0`)** (fitting under Google
/// Play's 200 MB base APK/AAB limit and Apple's 200 MB cellular threshold)
/// while accelerating tied `lm_head` matvec by `2–3x`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnnxEmbeddingQuant {
    /// Keep original ONNX `F16` / `F32` embedding precision bit-for-bit.
    #[default]
    KeepOriginal,
    /// Quantize `token_embd.weight` to `Q8_0` (`34 B / 32 elems`, ~178 MiB).
    QuantizeQ8_0,
    /// Quantize `token_embd.weight` to `Q4_0` (`18 B / 32 elems`, ~94 MiB).
    QuantizeQ4_0,
}

impl OnnxEmbeddingQuant {
    const fn cache_tag(self) -> &'static str {
        match self {
            Self::KeepOriginal => "f16",
            Self::QuantizeQ8_0 => "embq8",
            Self::QuantizeQ4_0 => "embq4",
        }
    }
}

/// GGUF v3 magic bytes (`"GGUF"`).
const GGUF_MAGIC: &[u8; 4] = b"GGUF";
/// GGUF v3 format version.
const GGUF_VERSION: u32 = 3;
/// GGUF tensor data alignment in bytes.
const GGUF_ALIGNMENT: usize = 32;
/// Cache format version suffix embedded in sidecar filename so format upgrades
/// automatically invalidate stale sidecars.
const ONNX_GGUF_CACHE_SUFFIX: &str = "selfware-v1.gguf";

// GGUF metadata value type tags.
const GGUF_TYPE_UINT32: u32 = 4;
const GGUF_TYPE_INT32: u32 = 5;
const GGUF_TYPE_FLOAT32: u32 = 6;
const GGUF_TYPE_BOOL: u32 = 7;
const GGUF_TYPE_STRING: u32 = 8;
const GGUF_TYPE_ARRAY: u32 = 9;

// GGUF tokenizer token type constants (matching `gguf_loader.rs`).
const TOKEN_TYPE_NORMAL: i32 = 1;
const TOKEN_TYPE_CONTROL: i32 = 3;
const TOKEN_TYPE_USER_DEFINED: i32 = 4;
const TOKEN_TYPE_BYTE: i32 = 6;

// ONNX TensorProto DataType enum constants.
const ONNX_DTYPE_FLOAT32: u64 = 1;
const ONNX_DTYPE_UINT8: u64 = 2;
const ONNX_DTYPE_FLOAT16: u64 = 10;

/// Parsed ONNX tensor descriptor from a `GraphProto.initializer`.
#[derive(Debug, Clone)]
pub struct OnnxTensorInfo {
    /// Tensor name inside the ONNX graph.
    pub name: String,
    /// ONNX `TensorProto.DataType` discriminant (`1=F32`, `2=U8`, `10=F16`).
    pub data_type: u64,
    /// Tensor dimensions in ONNX row-major order.
    pub dims: Vec<u64>,
    /// Optional inline `raw_data` payload (when not stored in external data).
    pub raw_data: Vec<u8>,
    /// Optional single-component sibling filename from `external_data.location`.
    pub ext_location: Option<String>,
    /// Byte offset inside `ext_location`.
    pub ext_offset: u64,
    /// Byte length inside `ext_location`.
    pub ext_length: u64,
}

/// Parsed ONNX `MatMulNBits` node metadata.
#[derive(Debug, Clone)]
pub struct OnnxMatMulNBitsNode {
    /// Node name (e.g. `/model/layers.0/attn/q_proj/MatMul_Q4`).
    pub name: String,
    /// Quantized packed weight initializer name (`weight_Q4`).
    pub weight_name: String,
    /// Per-block scale initializer name (`weight_scales`).
    pub scales_name: String,
    /// Optional per-block zero-point initializer name.
    pub zero_points_name: Option<String>,
    /// Quantization bit width (`4`).
    pub bits: u64,
    /// Elements per quantization block (`32`).
    pub block_size: u64,
    /// Input matrix column dimension (`K`).
    pub k_dim: u64,
    /// Output matrix row dimension (`N`).
    pub n_dim: u64,
}

/// Parsed lightweight representation of an ONNX Gemma 3 GQA graph.
#[derive(Debug, Clone)]
pub struct ParsedOnnxGraph {
    /// Initializers indexed by tensor name.
    pub initializers: HashMap<String, OnnxTensorInfo>,
    /// Quantized `MatMulNBits` nodes discovered in the graph.
    pub matmul_nbits: Vec<OnnxMatMulNBitsNode>,
}

/// Parsed Hugging Face `config.json` fields for a Gemma 3 / FunctionGemma model.
#[derive(Debug, Clone)]
pub struct OnnxGemma3Config {
    /// Model display name.
    pub model_name: String,
    /// Number of transformer decoder layers (`18` for FunctionGemma-270M).
    pub num_hidden_layers: u32,
    /// Model hidden dimension (`640`).
    pub hidden_size: u32,
    /// FFN intermediate dimension (`2048`).
    pub intermediate_size: u32,
    /// Query attention head count (`4`).
    pub num_attention_heads: u32,
    /// Key/Value attention head count (`1`).
    pub num_key_value_heads: u32,
    /// Per-head dimension (`256`).
    pub head_dim: u32,
    /// Local sliding-window attention span (`512`).
    pub sliding_window: u32,
    /// Global attention layer cadence (`6` -> every 6th layer is global).
    pub sliding_window_pattern: u32,
    /// Global attention RoPE theta (`1_000_000.0`).
    pub rope_theta_global: f32,
    /// Local sliding-window RoPE theta (`10_000.0`).
    pub rope_theta_local: f32,
    /// RMSNorm epsilon (`1e-6`).
    pub rms_norm_eps: f32,
    /// Pre-attention query scalar (`256.0`).
    pub query_pre_attn_scalar: f32,
    /// Optional attention logit softcapping (`0.0` if disabled).
    pub attn_logit_softcapping: f32,
    /// Optional final logit softcapping (`0.0` if disabled).
    pub final_logit_softcapping: f32,
    /// Training context length (`32768`).
    pub max_position_embeddings: u32,
    /// Vocabulary size (`262144`).
    pub vocab_size: u32,
    /// BOS token id (`2`).
    pub bos_token_id: u32,
    /// EOS token id (`1`).
    pub eos_token_id: u32,
}

/// Parsed Hugging Face `tokenizer.json` tables ready for GGUF v3 emission.
#[derive(Debug, Clone)]
pub struct OnnxTokenizerTables {
    /// Vocabulary strings indexed by token id `0..vocab_size`.
    pub tokens: Vec<String>,
    /// GGUF token type tags indexed by token id `0..vocab_size`.
    pub token_types: Vec<i32>,
    /// Ordered BPE merge pairs formatted as `"left right"`.
    pub merges: Vec<String>,
    /// Optional `<end_of_turn>` token id (`106` for Gemma 3 / FunctionGemma).
    pub eot_token_id: Option<u32>,
    /// Unknown token id (`3` for Gemma 3 / FunctionGemma).
    pub unk_token_id: u32,
    /// Whether normalizer prepends a leading `▁` space prefix (`false` for FunctionGemma).
    pub add_space_prefix: bool,
}

// ============================================================================
// Pure-Rust Minimal Protobuf Wire Decoder (Zero External Crates)
// ============================================================================

#[inline]
fn read_varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    loop {
        ensure!(
            *pos < buf.len(),
            "truncated protobuf varint at byte offset {}",
            *pos
        );
        let b = buf[*pos];
        *pos += 1;
        ensure!(shift < 64, "protobuf varint overflow (> 64 bits)");
        val |= u64::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok(val);
        }
        shift += 7;
    }
}

enum WireValue<'a> {
    Varint(u64),
    Fixed64,
    Bytes(&'a [u8]),
    Fixed32,
}

fn next_field<'a>(buf: &'a [u8], pos: &mut usize) -> Result<Option<(u32, WireValue<'a>)>> {
    if *pos >= buf.len() {
        return Ok(None);
    }
    let tag = read_varint(buf, pos)?;
    let field_num = u32::try_from(tag >> 3).context("protobuf field number overflow")?;
    let wire_type = tag & 0x07;
    let val = match wire_type {
        0 => WireValue::Varint(read_varint(buf, pos)?),
        1 => {
            ensure!(*pos + 8 <= buf.len(), "truncated protobuf fixed64");
            *pos += 8;
            WireValue::Fixed64
        }
        2 => {
            let len = usize::try_from(read_varint(buf, pos)?)
                .context("protobuf length-delimited size overflow")?;
            let end = pos
                .checked_add(len)
                .ok_or_else(|| anyhow!("protobuf length overflow"))?;
            ensure!(end <= buf.len(), "truncated protobuf bytes field");
            let s = &buf[*pos..end];
            *pos = end;
            WireValue::Bytes(s)
        }
        5 => {
            ensure!(*pos + 4 <= buf.len(), "truncated protobuf fixed32");
            *pos += 4;
            WireValue::Fixed32
        }
        other => bail!("unsupported protobuf wire type {other} for field {field_num}"),
    };
    Ok(Some((field_num, val)))
}

fn validate_external_data_filename(loc: &str) -> Result<String> {
    ensure!(
        !loc.is_empty(),
        "ONNX external_data location must not be empty"
    );
    ensure!(
        !loc.contains('/') && !loc.contains('\\') && !loc.contains("..") && !loc.starts_with('.'),
        "ONNX external_data location `{loc}` must be a safe sibling filename without path traversal"
    );
    Ok(loc.to_string())
}

fn parse_tensor_proto(buf: &[u8]) -> Result<OnnxTensorInfo> {
    let mut pos = 0usize;
    let mut dims = Vec::new();
    let mut data_type = 0u64;
    let mut name = String::new();
    let mut raw_data = Vec::new();
    let mut ext_location: Option<String> = None;
    let mut ext_offset = 0u64;
    let mut ext_length = 0u64;

    while let Some((field, val)) = next_field(buf, &mut pos)? {
        match (field, val) {
            (1, WireValue::Varint(d)) => dims.push(d),
            (1, WireValue::Bytes(packed)) => {
                let mut p = 0usize;
                while p < packed.len() {
                    dims.push(read_varint(packed, &mut p)?);
                }
            }
            (2, WireValue::Varint(dt)) => data_type = dt,
            (8, WireValue::Bytes(b)) => {
                name = std::str::from_utf8(b)
                    .context("non-UTF8 TensorProto.name")?
                    .to_string();
            }
            (9, WireValue::Bytes(b)) => raw_data = b.to_vec(),
            (13, WireValue::Bytes(entry)) => {
                let mut ep = 0usize;
                let mut k = String::new();
                let mut v = String::new();
                while let Some((ef, ev)) = next_field(entry, &mut ep)? {
                    if let WireValue::Bytes(eb) = ev {
                        if ef == 1 {
                            k = std::str::from_utf8(eb)
                                .context("non-UTF8 StringStringEntryProto.key")?
                                .to_string();
                        } else if ef == 2 {
                            v = std::str::from_utf8(eb)
                                .context("non-UTF8 StringStringEntryProto.value")?
                                .to_string();
                        }
                    }
                }
                match k.as_str() {
                    "location" => ext_location = Some(validate_external_data_filename(&v)?),
                    "offset" => {
                        ext_offset = v
                            .parse::<u64>()
                            .with_context(|| format!("invalid external_data offset `{v}`"))?;
                    }
                    "length" => {
                        ext_length = v
                            .parse::<u64>()
                            .with_context(|| format!("invalid external_data length `{v}`"))?;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    Ok(OnnxTensorInfo {
        name,
        data_type,
        dims,
        raw_data,
        ext_location,
        ext_offset,
        ext_length,
    })
}

fn parse_node_proto_if_matmul_nbits(buf: &[u8]) -> Result<Option<OnnxMatMulNBitsNode>> {
    let mut pos = 0usize;
    let mut inputs = Vec::new();
    let mut name = String::new();
    let mut op_type = String::new();
    let mut bits = 4u64;
    let mut block_size = 32u64;
    let mut k_dim = 0u64;
    let mut n_dim = 0u64;

    while let Some((field, val)) = next_field(buf, &mut pos)? {
        match (field, val) {
            (1, WireValue::Bytes(b)) => {
                inputs.push(
                    std::str::from_utf8(b)
                        .context("non-UTF8 NodeProto.input")?
                        .to_string(),
                );
            }
            (3, WireValue::Bytes(b)) => {
                name = std::str::from_utf8(b)
                    .context("non-UTF8 NodeProto.name")?
                    .to_string();
            }
            (4, WireValue::Bytes(b)) => {
                op_type = std::str::from_utf8(b)
                    .context("non-UTF8 NodeProto.op_type")?
                    .to_string();
            }
            (5, WireValue::Bytes(attr)) => {
                let mut ap = 0usize;
                let mut aname = String::new();
                let mut aint = None;
                while let Some((af, av)) = next_field(attr, &mut ap)? {
                    match (af, av) {
                        (1, WireValue::Bytes(ab)) => {
                            aname = std::str::from_utf8(ab)
                                .context("non-UTF8 AttributeProto.name")?
                                .to_string();
                        }
                        (3, WireValue::Varint(iv)) => aint = Some(iv),
                        _ => {}
                    }
                }
                if let Some(iv) = aint {
                    match aname.as_str() {
                        "bits" => bits = iv,
                        "block_size" => block_size = iv,
                        "K" => k_dim = iv,
                        "N" => n_dim = iv,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if op_type != "MatMulNBits" {
        return Ok(None);
    }
    ensure!(
        inputs.len() >= 3,
        "MatMulNBits node `{name}` expected >= 3 inputs, got {}",
        inputs.len()
    );
    let zero_points_name = inputs.get(3).filter(|s| !s.is_empty()).cloned();
    Ok(Some(OnnxMatMulNBitsNode {
        name,
        weight_name: inputs[1].clone(),
        scales_name: inputs[2].clone(),
        zero_points_name,
        bits,
        block_size,
        k_dim,
        n_dim,
    }))
}

/// Parse an ONNX `ModelProto` buffer and extract all initializers and
/// `MatMulNBits` quantized linear projection descriptors.
pub fn parse_onnx_graph(model_bytes: &[u8]) -> Result<ParsedOnnxGraph> {
    let mut pos = 0usize;
    let mut graph_bytes: Option<&[u8]> = None;
    while let Some((field, val)) = next_field(model_bytes, &mut pos)? {
        if field == 7 {
            if let WireValue::Bytes(g) = val {
                graph_bytes = Some(g);
                break;
            }
        }
    }
    let graph =
        graph_bytes.ok_or_else(|| anyhow!("ONNX ModelProto missing GraphProto (field 7)"))?;

    let mut gpos = 0usize;
    let mut initializers = HashMap::new();
    let mut matmul_nbits = Vec::new();
    while let Some((field, val)) = next_field(graph, &mut gpos)? {
        if let WireValue::Bytes(sub) = val {
            if field == 1 {
                if let Some(node) = parse_node_proto_if_matmul_nbits(sub)? {
                    matmul_nbits.push(node);
                }
            } else if field == 5 {
                let tensor = parse_tensor_proto(sub)?;
                if !tensor.name.is_empty() {
                    initializers.insert(tensor.name.clone(), tensor);
                }
            }
        }
    }

    ensure!(
        !initializers.is_empty(),
        "ONNX GraphProto contains zero initializers"
    );
    Ok(ParsedOnnxGraph {
        initializers,
        matmul_nbits,
    })
}

// ============================================================================
// Bit-Exact ONNX MatMulNBits (4-bit block_size=32) -> GGUF Q4_0 Repacker
// ============================================================================

/// Bit-losslessly repack one 32-element ONNX Runtime `MatMulNBits` 4-bit block
/// into one 18-byte GGUF `Q4_0` block (`[scale_f16_le: 2 B, qs: 16 B]`).
///
/// - ONNX `MatMulNBits` (`block_size = 32`, `bits = 4`, implicit `zp = 8`)
///   packs adjacent pairs `(2*k, 2*k + 1)` into `src16[k]`.
/// - GGUF `Q4_0` packs split halves `(j, j + 16)` into `dst18[2 + j]`.
#[inline]
pub fn repack_onnx_q4_block32_to_gguf_q4_0(
    src16: &[u8; 16],
    scale_f16_le: [u8; 2],
    dst18: &mut [u8; 18],
) {
    dst18[0] = scale_f16_le[0];
    dst18[1] = scale_f16_le[1];
    // Elements 0..16 reside in src16[0..8]; elements 16..32 reside in src16[8..16].
    for k in 0..8 {
        let lo_pair = src16[k];
        let hi_pair = src16[8 + k];
        let q_even_lo = lo_pair & 0x0F;
        let q_odd_lo = lo_pair >> 4;
        let q_even_hi = hi_pair & 0x0F;
        let q_odd_hi = hi_pair >> 4;
        dst18[2 + 2 * k] = q_even_lo | (q_even_hi << 4);
        dst18[2 + 2 * k + 1] = q_odd_lo | (q_odd_hi << 4);
    }
}

/// Dequantize a single 32-element ONNX `MatMulNBits` symmetric 4-bit block
/// (`zp = 8`) into `out` (used in unit tests to verify bit-exact parity against
/// `crate::engine::quant_kernels::dequantize_q4_0_block`).
#[cfg(test)]
fn dequantize_onnx_q4_block32_ref(src16: &[u8; 16], scale_f16_le: [u8; 2], out: &mut [f32; 32]) {
    let scale = f16_to_f32(u16::from_le_bytes(scale_f16_le));
    for k in 0..16 {
        let lo = (src16[k] & 0x0F) as i32 - 8;
        let hi = (src16[k] >> 4) as i32 - 8;
        out[2 * k] = scale * (lo as f32);
        out[2 * k + 1] = scale * (hi as f32);
    }
}

// ============================================================================
// Hugging Face config.json & tokenizer.json Parsers
// ============================================================================

/// Parse a Hugging Face Gemma 3 / FunctionGemma `config.json` string.
pub fn parse_gemma3_config_json(raw: &str, default_name: &str) -> Result<OnnxGemma3Config> {
    let v: Value = serde_json::from_str(raw).context("failed to parse ONNX config.json")?;
    let model_type = v.get("model_type").and_then(Value::as_str).unwrap_or("");
    ensure!(
        model_type.eq_ignore_ascii_case("gemma3_text")
            || model_type.eq_ignore_ascii_case("gemma3")
            || v.get("architectures")
                .and_then(Value::as_array)
                .is_some_and(|arr| {
                    arr.iter().any(|a| {
                        a.as_str()
                            .is_some_and(|s| s.to_ascii_lowercase().contains("gemma3"))
                    })
                }),
        "ONNX config.json is not a Gemma 3 architecture (model_type=`{model_type}`)"
    );

    let req_u32 = |key: &str| -> Result<u32> {
        let n = v
            .get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow!("config.json missing unsigned integer `{key}`"))?;
        u32::try_from(n).with_context(|| format!("config.json `{key}` overflows u32"))
    };

    let num_hidden_layers = req_u32("num_hidden_layers")?;
    let hidden_size = req_u32("hidden_size")?;
    let intermediate_size = req_u32("intermediate_size")?;
    let num_attention_heads = req_u32("num_attention_heads")?;
    let num_key_value_heads = v
        .get("num_key_value_heads")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(num_attention_heads);
    let head_dim = v
        .get("head_dim")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(hidden_size / num_attention_heads.max(1));
    let sliding_window = v
        .get("sliding_window")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(512);
    let sliding_window_pattern = v
        .get("_sliding_window_pattern")
        .or_else(|| v.get("sliding_window_pattern"))
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(6);

    let rope_theta_global = v
        .pointer("/rope_parameters/full_attention/rope_theta")
        .or_else(|| v.get("rope_theta"))
        .and_then(Value::as_f64)
        .unwrap_or(1_000_000.0) as f32;
    let rope_theta_local = v
        .pointer("/rope_parameters/sliding_attention/rope_theta")
        .or_else(|| v.get("rope_local_base_freq"))
        .and_then(Value::as_f64)
        .unwrap_or(10_000.0) as f32;
    let rms_norm_eps = v
        .get("rms_norm_eps")
        .and_then(Value::as_f64)
        .unwrap_or(1e-6) as f32;
    let query_pre_attn_scalar = v
        .get("query_pre_attn_scalar")
        .and_then(Value::as_f64)
        .unwrap_or(f64::from(head_dim)) as f32;
    let attn_logit_softcapping = v
        .get("attn_logit_softcapping")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let final_logit_softcapping = v
        .get("final_logit_softcapping")
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let max_position_embeddings = v
        .get("max_position_embeddings")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(32_768);
    let vocab_size = req_u32("vocab_size")?;
    let bos_token_id = v
        .get("bos_token_id")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(2);
    let eos_token_id = v
        .get("eos_token_id")
        .and_then(|e| {
            e.as_u64()
                .or_else(|| e.as_array().and_then(|a| a.first()).and_then(Value::as_u64))
        })
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);

    Ok(OnnxGemma3Config {
        model_name: default_name.to_string(),
        num_hidden_layers,
        hidden_size,
        intermediate_size,
        num_attention_heads,
        num_key_value_heads,
        head_dim,
        sliding_window,
        sliding_window_pattern,
        rope_theta_global,
        rope_theta_local,
        rms_norm_eps,
        query_pre_attn_scalar,
        attn_logit_softcapping,
        final_logit_softcapping,
        max_position_embeddings,
        vocab_size,
        bos_token_id,
        eos_token_id,
    })
}

fn is_hex_byte_token(tok: &str) -> bool {
    let b = tok.as_bytes();
    b.len() == 6
        && b[0] == b'<'
        && b[1] == b'0'
        && b[2] == b'x'
        && b[5] == b'>'
        && b[3].is_ascii_hexdigit()
        && b[4].is_ascii_hexdigit()
}

fn is_atomic_special_markup(tok: &str) -> bool {
    (tok.starts_with('<') && tok.ends_with('>') && !is_hex_byte_token(tok))
        || (tok.starts_with('[') && tok.ends_with(']'))
}

/// Parse a Hugging Face `tokenizer.json` file into GGUF tokenizer metadata arrays.
pub fn parse_hf_tokenizer_json(
    raw: &str,
    expected_vocab_size: usize,
) -> Result<OnnxTokenizerTables> {
    let root: Value = serde_json::from_str(raw).context("failed to parse tokenizer.json")?;
    let vocab_obj = root
        .pointer("/model/vocab")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("tokenizer.json missing `model.vocab` object"))?;

    let mut max_id = expected_vocab_size.saturating_sub(1);
    for id_val in vocab_obj.values() {
        if let Some(id) = id_val.as_u64() {
            max_id = max_id.max(id as usize);
        }
    }
    if let Some(added) = root.get("added_tokens").and_then(Value::as_array) {
        for entry in added {
            if let Some(id) = entry.get("id").and_then(Value::as_u64) {
                max_id = max_id.max(id as usize);
            }
        }
    }
    let vocab_len = (max_id + 1).max(expected_vocab_size);
    ensure!(vocab_len > 0, "tokenizer.json vocabulary is empty");

    let mut tokens = vec![String::new(); vocab_len];
    let mut token_types = vec![TOKEN_TYPE_NORMAL; vocab_len];

    for (tok, id_val) in vocab_obj {
        let Some(id) = id_val.as_u64().map(|n| n as usize) else {
            continue;
        };
        if id < vocab_len {
            if is_hex_byte_token(tok) {
                token_types[id] = TOKEN_TYPE_BYTE;
            }
            tokens[id] = tok.clone();
        }
    }

    let mut eot_token_id = None;
    let mut unk_token_id = 3u32;

    if let Some(added) = root.get("added_tokens").and_then(Value::as_array) {
        for entry in added {
            let Some(id) = entry.get("id").and_then(Value::as_u64).map(|n| n as usize) else {
                continue;
            };
            let Some(content) = entry.get("content").and_then(Value::as_str) else {
                continue;
            };
            let is_special = entry
                .get("special")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if id < vocab_len {
                if tokens[id].is_empty() {
                    tokens[id] = content.to_string();
                }
                if content == "<end_of_turn>" {
                    eot_token_id = Some(id as u32);
                } else if content == "<unk>" {
                    unk_token_id = id as u32;
                }
                if is_special {
                    token_types[id] = TOKEN_TYPE_CONTROL;
                } else if is_atomic_special_markup(content) {
                    // Preserve FunctionGemma atomic control tags (`<start_function_call>`,
                    // `<escape>`, `<end_function_call>`, etc.) while leaving whitespace/newline
                    // runs (`\n`, `\n\n`, ...) as NORMAL so BPE merges handle them naturally.
                    token_types[id] = TOKEN_TYPE_USER_DEFINED;
                }
            }
        }
    }

    let mut merges = Vec::new();
    if let Some(raw_merges) = root.pointer("/model/merges").and_then(Value::as_array) {
        merges.reserve(raw_merges.len());
        for m in raw_merges {
            if let Some(s) = m.as_str() {
                merges.push(s.to_string());
            } else if let Some(pair) = m.as_array() {
                if pair.len() == 2 {
                    if let (Some(a), Some(b)) = (pair[0].as_str(), pair[1].as_str()) {
                        let mut joined = String::with_capacity(a.len() + 1 + b.len());
                        joined.push_str(a);
                        joined.push(' ');
                        joined.push_str(b);
                        merges.push(joined);
                    }
                }
            }
        }
    }

    // Check whether normalizer prepends a leading `▁` (FunctionGemma only replaces `' '` -> `'▁'`).
    let add_space_prefix = root
        .get("normalizer")
        .map(|n| {
            let s = n.to_string();
            s.contains("\"Prepend\"")
        })
        .unwrap_or(false);

    Ok(OnnxTokenizerTables {
        tokens,
        token_types,
        merges,
        eot_token_id,
        unk_token_id,
        add_space_prefix,
    })
}

// ============================================================================
// GGUF v3 Streaming Emitter
// ============================================================================

enum TensorSource {
    /// Direct raw bytes copy (e.g. `F16` embeddings or `F32` RMSNorm weights).
    Direct { onnx_name: String },
    /// Stream-quantize `F16`/`F32` embedding matrix row-by-row into `Q8_0` or `Q4_0`.
    QuantizeEmbeddings {
        onnx_name: String,
        n_rows: usize,
        k_cols: usize,
        target: OnnxEmbeddingQuant,
    },
    /// Bit-exact repack of ONNX `MatMulNBits` 4-bit (`block_size=32`) + scales -> GGUF `Q4_0`.
    MatMulNBitsQ4_0 {
        weight_name: String,
        scales_name: String,
        n_rows: usize,
        k_cols: usize,
    },
}

struct PlannedGgufTensor {
    gguf_name: String,
    dims: Vec<u64>,
    ggml_type: GgmlType,
    byte_len: u64,
    offset: u64,
    source: TensorSource,
}

#[inline]
fn align_up(offset: u64, align: u64) -> u64 {
    let rem = offset % align;
    if rem == 0 {
        offset
    } else {
        offset + (align - rem)
    }
}

fn write_gguf_str<W: Write>(w: &mut W, s: &str) -> Result<()> {
    let bytes = s.as_bytes();
    w.write_all(&(bytes.len() as u64).to_le_bytes())?;
    w.write_all(bytes)?;
    Ok(())
}

fn write_kv_str<W: Write>(w: &mut W, k: &str, v: &str) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_STRING.to_le_bytes())?;
    write_gguf_str(w, v)?;
    Ok(())
}

fn write_kv_u32<W: Write>(w: &mut W, k: &str, v: u32) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_UINT32.to_le_bytes())?;
    w.write_all(&v.to_le_bytes())?;
    Ok(())
}

fn write_kv_f32<W: Write>(w: &mut W, k: &str, v: f32) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_FLOAT32.to_le_bytes())?;
    w.write_all(&v.to_le_bytes())?;
    Ok(())
}

fn write_kv_bool<W: Write>(w: &mut W, k: &str, v: bool) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_BOOL.to_le_bytes())?;
    w.write_all(&[u8::from(v)])?;
    Ok(())
}

fn write_kv_str_array<W: Write>(w: &mut W, k: &str, vals: &[String]) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_ARRAY.to_le_bytes())?;
    w.write_all(&GGUF_TYPE_STRING.to_le_bytes())?;
    w.write_all(&(vals.len() as u64).to_le_bytes())?;
    for s in vals {
        write_gguf_str(w, s)?;
    }
    Ok(())
}

fn write_kv_i32_array<W: Write>(w: &mut W, k: &str, vals: &[i32]) -> Result<()> {
    write_gguf_str(w, k)?;
    w.write_all(&GGUF_TYPE_ARRAY.to_le_bytes())?;
    w.write_all(&GGUF_TYPE_INT32.to_le_bytes())?;
    w.write_all(&(vals.len() as u64).to_le_bytes())?;
    for &x in vals {
        w.write_all(&x.to_le_bytes())?;
    }
    Ok(())
}

fn onnx_dtype_to_ggml(dt: u64, tensor_name: &str) -> Result<GgmlType> {
    match dt {
        ONNX_DTYPE_FLOAT32 => Ok(GgmlType::F32),
        ONNX_DTYPE_FLOAT16 => Ok(GgmlType::F16),
        other => bail!("unsupported ONNX direct tensor dtype {other} for `{tensor_name}`"),
    }
}

fn onnx_tensor_byte_len(info: &OnnxTensorInfo) -> u64 {
    if !info.raw_data.is_empty() {
        info.raw_data.len() as u64
    } else {
        info.ext_length
    }
}

fn find_linear_plan(
    graph: &ParsedOnnxGraph,
    layer_idx: u32,
    onnx_proj_prefix: &str,
    gguf_name: String,
    expected_n: usize,
    expected_k: usize,
) -> Result<(Vec<u64>, GgmlType, u64, TensorSource)> {
    // 1. Check quantized MatMulNBits pair (`<prefix>.MatMul.weight_Q4` + `weight_scales`).
    let q4_name = format!("model.layers.{layer_idx}.{onnx_proj_prefix}.MatMul.weight_Q4");
    let scales_name = format!("model.layers.{layer_idx}.{onnx_proj_prefix}.MatMul.weight_scales");
    if let (Some(w_info), Some(s_info)) = (
        graph.initializers.get(&q4_name),
        graph.initializers.get(&scales_name),
    ) {
        ensure!(
            w_info.data_type == ONNX_DTYPE_UINT8,
            "expected UINT8 for `{q4_name}`, got dtype {}",
            w_info.data_type
        );
        ensure!(
            expected_k.is_multiple_of(32),
            "MatMulNBits `{q4_name}` K={expected_k} must be a multiple of 32"
        );
        let n_blocks = expected_k / 32;
        let expected_q_bytes = (expected_n * n_blocks * 16) as u64;
        ensure!(
            onnx_tensor_byte_len(w_info) == expected_q_bytes,
            "`{q4_name}` byte length {} != expected {expected_q_bytes} ([{expected_n}, {n_blocks}, 16])",
            onnx_tensor_byte_len(w_info)
        );
        let scale_elem_bytes: u64 = match s_info.data_type {
            ONNX_DTYPE_FLOAT16 => 2,
            ONNX_DTYPE_FLOAT32 => 4,
            other => bail!("unsupported scale dtype {other} for `{scales_name}`"),
        };
        let expected_s_bytes = (expected_n * n_blocks) as u64 * scale_elem_bytes;
        ensure!(
            onnx_tensor_byte_len(s_info) == expected_s_bytes,
            "`{scales_name}` byte length {} != expected {expected_s_bytes}",
            onnx_tensor_byte_len(s_info)
        );
        // Verify zero_points is absent (symmetric zp=8) if node metadata was parsed.
        if let Some(node) = graph.matmul_nbits.iter().find(|n| n.weight_name == q4_name) {
            ensure!(
                node.bits == 4 && node.block_size == 32,
                "unsupported MatMulNBits params on `{}`: bits={}, block_size={}",
                node.name,
                node.bits,
                node.block_size
            );
            ensure!(
                node.zero_points_name.is_none(),
                "asymmetric zero_points on `{}` is not yet supported",
                node.name
            );
        }
        let gguf_bytes = (expected_n * n_blocks * 18) as u64;
        return Ok((
            vec![expected_k as u64, expected_n as u64],
            GgmlType::Q4_0,
            gguf_bytes,
            TensorSource::MatMulNBitsQ4_0 {
                weight_name: q4_name,
                scales_name,
                n_rows: expected_n,
                k_cols: expected_k,
            },
        ));
    }

    // 2. Fallback: unquantized FP16/FP32 weight (`model.layers.{i}.{prefix}.weight`).
    let dense_candidates = [
        format!("model.layers.{layer_idx}.{onnx_proj_prefix}.weight"),
        format!("model.layers.{layer_idx}.{onnx_proj_prefix}.MatMul.weight"),
    ];
    for cand in dense_candidates {
        if let Some(info) = graph.initializers.get(&cand) {
            let ggml = onnx_dtype_to_ggml(info.data_type, &cand)?;
            let elem_bytes = match ggml {
                GgmlType::F16 => 2u64,
                GgmlType::F32 => 4u64,
                _ => unreachable!(),
            };
            let expected_bytes = (expected_n * expected_k) as u64 * elem_bytes;
            ensure!(
                onnx_tensor_byte_len(info) == expected_bytes,
                "`{cand}` byte length {} != expected {expected_bytes}",
                onnx_tensor_byte_len(info)
            );
            return Ok((
                vec![expected_k as u64, expected_n as u64],
                ggml,
                expected_bytes,
                TensorSource::Direct { onnx_name: cand },
            ));
        }
    }

    bail!("ONNX graph missing weight for `{gguf_name}` (checked `{q4_name}` and dense candidates)")
}

fn find_norm_plan(
    graph: &ParsedOnnxGraph,
    candidates: &[String],
    gguf_name: &str,
    expected_len: usize,
) -> Result<(Vec<u64>, GgmlType, u64, TensorSource)> {
    for cand in candidates {
        if let Some(info) = graph.initializers.get(cand) {
            let ggml = onnx_dtype_to_ggml(info.data_type, cand)?;
            let elem_bytes = match ggml {
                GgmlType::F16 => 2u64,
                GgmlType::F32 => 4u64,
                _ => unreachable!(),
            };
            let expected_bytes = (expected_len as u64) * elem_bytes;
            ensure!(
                onnx_tensor_byte_len(info) == expected_bytes,
                "norm `{cand}` byte length {} != expected {expected_bytes}",
                onnx_tensor_byte_len(info)
            );
            return Ok((
                vec![expected_len as u64],
                ggml,
                expected_bytes,
                TensorSource::Direct {
                    onnx_name: cand.clone(),
                },
            ));
        }
    }
    bail!(
        "ONNX graph missing RMSNorm tensor for `{gguf_name}` (tried: {})",
        candidates.join(", ")
    )
}

fn build_gemma3_tensor_plan(
    graph: &ParsedOnnxGraph,
    cfg: &OnnxGemma3Config,
    embd_quant: OnnxEmbeddingQuant,
) -> Result<Vec<PlannedGgufTensor>> {
    let mut plan = Vec::with_capacity(2 + (cfg.num_hidden_layers as usize) * 13);
    let mut cur_offset = 0u64;
    let mut push_entry = |gguf_name: String,
                          dims: Vec<u64>,
                          ggml_type: GgmlType,
                          byte_len: u64,
                          source: TensorSource| {
        let aligned = align_up(cur_offset, GGUF_ALIGNMENT as u64);
        plan.push(PlannedGgufTensor {
            gguf_name,
            dims,
            ggml_type,
            byte_len,
            offset: aligned,
            source,
        });
        cur_offset = aligned + byte_len;
    };

    // 1. Token embeddings (`model.embed_tokens.weight` -> `token_embd.weight`).
    let embd_name = "model.embed_tokens.weight";
    let embd = graph
        .initializers
        .get(embd_name)
        .ok_or_else(|| anyhow!("ONNX graph missing `{embd_name}`"))?;
    let embd_src_ggml = onnx_dtype_to_ggml(embd.data_type, embd_name)?;
    let embd_elem_bytes = if embd_src_ggml == GgmlType::F16 {
        2u64
    } else {
        4u64
    };
    let embd_src_bytes = (cfg.vocab_size as u64) * (cfg.hidden_size as u64) * embd_elem_bytes;
    ensure!(
        onnx_tensor_byte_len(embd) == embd_src_bytes,
        "`{embd_name}` byte length {} != expected {embd_src_bytes} ([{}, {}])",
        onnx_tensor_byte_len(embd),
        cfg.vocab_size,
        cfg.hidden_size
    );
    match embd_quant {
        OnnxEmbeddingQuant::KeepOriginal => {
            push_entry(
                "token_embd.weight".to_string(),
                vec![cfg.hidden_size as u64, cfg.vocab_size as u64],
                embd_src_ggml,
                embd_src_bytes,
                TensorSource::Direct {
                    onnx_name: embd_name.to_string(),
                },
            );
        }
        OnnxEmbeddingQuant::QuantizeQ8_0 | OnnxEmbeddingQuant::QuantizeQ4_0 => {
            let k_cols = cfg.hidden_size as usize;
            let n_rows = cfg.vocab_size as usize;
            ensure!(
                k_cols.is_multiple_of(32),
                "embedding hidden_size {k_cols} must be a multiple of 32 for Q8_0/Q4_0 quantization"
            );
            let (out_ggml, blk_bytes) = if embd_quant == OnnxEmbeddingQuant::QuantizeQ8_0 {
                (GgmlType::Q8_0, 34u64)
            } else {
                (GgmlType::Q4_0, 18u64)
            };
            let out_bytes = (n_rows as u64) * ((k_cols / 32) as u64) * blk_bytes;
            push_entry(
                "token_embd.weight".to_string(),
                vec![cfg.hidden_size as u64, cfg.vocab_size as u64],
                out_ggml,
                out_bytes,
                TensorSource::QuantizeEmbeddings {
                    onnx_name: embd_name.to_string(),
                    n_rows,
                    k_cols,
                    target: embd_quant,
                },
            );
        }
    }

    // 2. Final output RMSNorm (`model.layers.{n_layers}.final_norm_layernorm.weight` or `model.norm.weight`).
    let final_norm_candidates = vec![
        format!(
            "model.layers.{}.final_norm_layernorm.weight",
            cfg.num_hidden_layers
        ),
        "model.norm.weight".to_string(),
        "model.final_norm.weight".to_string(),
    ];
    let (dims, ggml, blen, src) = find_norm_plan(
        graph,
        &final_norm_candidates,
        "output_norm.weight",
        cfg.hidden_size as usize,
    )?;
    push_entry("output_norm.weight".to_string(), dims, ggml, blen, src);

    // 3. Per-layer weights (13 tensors per Gemma 3 layer).
    let n_embd = cfg.hidden_size as usize;
    let n_ff = cfg.intermediate_size as usize;
    let q_dim = (cfg.num_attention_heads * cfg.head_dim) as usize;
    let kv_dim = (cfg.num_key_value_heads * cfg.head_dim) as usize;
    let head_dim = cfg.head_dim as usize;

    for l in 0..cfg.num_hidden_layers {
        let norms: [(&str, Vec<String>, usize); 6] = [
            (
                "attn_norm.weight",
                vec![format!("model.layers.{l}.input_layernorm.weight")],
                n_embd,
            ),
            (
                "attn_q_norm.weight",
                vec![
                    format!("model.layers.{l}.attn.q_norm.layernorm.weight"),
                    format!("model.layers.{l}.self_attn.q_norm.weight"),
                ],
                head_dim,
            ),
            (
                "attn_k_norm.weight",
                vec![
                    format!("model.layers.{l}.attn.k_norm.layernorm.weight"),
                    format!("model.layers.{l}.self_attn.k_norm.weight"),
                ],
                head_dim,
            ),
            (
                "post_attention_norm.weight",
                vec![format!("model.layers.{l}.post_attention_layernorm.weight")],
                n_embd,
            ),
            (
                "ffn_norm.weight",
                vec![format!("model.layers.{l}.pre_feedforward_layernorm.weight")],
                n_embd,
            ),
            (
                "post_ffw_norm.weight",
                vec![format!(
                    "model.layers.{l}.post_feedforward_layernorm.weight"
                )],
                n_embd,
            ),
        ];
        for (suffix, cands, len) in norms {
            let gguf_name = format!("blk.{l}.{suffix}");
            let (dims, ggml, blen, src) = find_norm_plan(graph, &cands, &gguf_name, len)?;
            push_entry(gguf_name, dims, ggml, blen, src);
        }

        let linears: [(&str, &str, usize, usize); 7] = [
            ("attn_q.weight", "attn.q_proj", q_dim, n_embd),
            ("attn_k.weight", "attn.k_proj", kv_dim, n_embd),
            ("attn_v.weight", "attn.v_proj", kv_dim, n_embd),
            ("attn_output.weight", "attn.o_proj", n_embd, q_dim),
            ("ffn_gate.weight", "mlp.gate_proj", n_ff, n_embd),
            ("ffn_up.weight", "mlp.up_proj", n_ff, n_embd),
            ("ffn_down.weight", "mlp.down_proj", n_embd, n_ff),
        ];
        for (suffix, onnx_prefix, out_n, in_k) in linears {
            let gguf_name = format!("blk.{l}.{suffix}");
            let (dims, ggml, blen, src) =
                find_linear_plan(graph, l, onnx_prefix, gguf_name.clone(), out_n, in_k)?;
            push_entry(gguf_name, dims, ggml, blen, src);
        }
    }

    Ok(plan)
}

/// Abstract byte reader over inline `TensorProto.raw_data` or sibling `.onnx_data` files.
trait TensorDataReader {
    fn copy_direct<W: Write>(&mut self, info: &OnnxTensorInfo, out: &mut W) -> Result<()>;
    fn read_exact_slice(&mut self, info: &OnnxTensorInfo) -> Result<Vec<u8>>;
    fn stream_quantize_embeddings<W: Write>(
        &mut self,
        info: &OnnxTensorInfo,
        n_rows: usize,
        k_cols: usize,
        target: OnnxEmbeddingQuant,
        out: &mut W,
    ) -> Result<()>;
}

fn quantize_embedding_row_into(
    raw_row: &[u8],
    data_type: u64,
    k_cols: usize,
    target: OnnxEmbeddingQuant,
    f32_row: &mut [f32],
    out_row: &mut Vec<u8>,
) -> Result<()> {
    match data_type {
        ONNX_DTYPE_FLOAT16 => {
            for c in 0..k_cols {
                f32_row[c] = f16_to_f32(u16::from_le_bytes([raw_row[c * 2], raw_row[c * 2 + 1]]));
            }
        }
        ONNX_DTYPE_FLOAT32 => {
            for c in 0..k_cols {
                f32_row[c] = f32::from_le_bytes([
                    raw_row[c * 4],
                    raw_row[c * 4 + 1],
                    raw_row[c * 4 + 2],
                    raw_row[c * 4 + 3],
                ]);
            }
        }
        other => bail!("unsupported embedding source dtype {other}"),
    }
    out_row.clear();
    let n_blocks = k_cols / 32;
    for b in 0..n_blocks {
        let chunk: &[f32; 32] = f32_row[b * 32..(b + 1) * 32]
            .try_into()
            .expect("exact 32-elem chunk");
        match target {
            OnnxEmbeddingQuant::QuantizeQ8_0 => {
                out_row.extend_from_slice(&quantize_q8_0_block(chunk));
            }
            OnnxEmbeddingQuant::QuantizeQ4_0 => {
                out_row.extend_from_slice(&quantize_q4_0_block(chunk));
            }
            OnnxEmbeddingQuant::KeepOriginal => unreachable!(),
        }
    }
    Ok(())
}

struct DiskTensorReader {
    base_dir: PathBuf,
    open_files: HashMap<String, (BufReader<File>, u64)>,
    copy_buf: Vec<u8>,
}

impl DiskTensorReader {
    fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            open_files: HashMap::new(),
            copy_buf: vec![0u8; 1024 * 1024], // 1 MiB streaming buffer (low RAM!)
        }
    }

    fn get_file(&mut self, location: &str) -> Result<&mut (BufReader<File>, u64)> {
        if !self.open_files.contains_key(location) {
            let path = self.base_dir.join(location);
            let file = File::open(&path).with_context(|| {
                format!(
                    "failed to open ONNX external data file `{}`",
                    path.display()
                )
            })?;
            let len = file.metadata()?.len();
            self.open_files
                .insert(location.to_string(), (BufReader::new(file), len));
        }
        Ok(self.open_files.get_mut(location).expect("just inserted"))
    }
}

impl TensorDataReader for DiskTensorReader {
    fn copy_direct<W: Write>(&mut self, info: &OnnxTensorInfo, out: &mut W) -> Result<()> {
        if !info.raw_data.is_empty() {
            out.write_all(&info.raw_data)?;
            return Ok(());
        }
        let loc = info.ext_location.as_deref().ok_or_else(|| {
            anyhow!(
                "tensor `{}` has neither raw_data nor external_data",
                info.name
            )
        })?;
        let end = info
            .ext_offset
            .checked_add(info.ext_length)
            .ok_or_else(|| anyhow!("tensor `{}` external offset overflow", info.name))?;

        // Borrow file and streaming buffer without overlapping mutable borrows.
        let mut buf = std::mem::take(&mut self.copy_buf);
        let res = (|| -> Result<()> {
            let (reader, file_len) = self.get_file(loc)?;
            ensure!(
                end <= *file_len,
                "tensor `{}` external range {}..{} exceeds `{loc}` size {}",
                info.name,
                info.ext_offset,
                end,
                *file_len
            );
            reader.seek(SeekFrom::Start(info.ext_offset))?;
            let mut remaining = info.ext_length as usize;
            while remaining > 0 {
                let n = remaining.min(buf.len());
                reader.read_exact(&mut buf[..n])?;
                out.write_all(&buf[..n])?;
                remaining -= n;
            }
            Ok(())
        })();
        self.copy_buf = buf;
        res
    }

    fn read_exact_slice(&mut self, info: &OnnxTensorInfo) -> Result<Vec<u8>> {
        if !info.raw_data.is_empty() {
            return Ok(info.raw_data.clone());
        }
        let loc = info.ext_location.as_deref().ok_or_else(|| {
            anyhow!(
                "tensor `{}` has neither raw_data nor external_data",
                info.name
            )
        })?;
        let end = info
            .ext_offset
            .checked_add(info.ext_length)
            .ok_or_else(|| anyhow!("tensor `{}` external offset overflow", info.name))?;
        let (reader, file_len) = self.get_file(loc)?;
        ensure!(
            end <= *file_len,
            "tensor `{}` external range {}..{} exceeds `{loc}` size {}",
            info.name,
            info.ext_offset,
            end,
            *file_len
        );
        let mut out = vec![0u8; info.ext_length as usize];
        reader.seek(SeekFrom::Start(info.ext_offset))?;
        reader.read_exact(&mut out)?;
        Ok(out)
    }

    fn stream_quantize_embeddings<W: Write>(
        &mut self,
        info: &OnnxTensorInfo,
        n_rows: usize,
        k_cols: usize,
        target: OnnxEmbeddingQuant,
        out: &mut W,
    ) -> Result<()> {
        let elem_bytes = if info.data_type == ONNX_DTYPE_FLOAT16 {
            2usize
        } else {
            4usize
        };
        let row_bytes = k_cols * elem_bytes;
        let mut f32_row = vec![0.0f32; k_cols];
        let mut out_row = Vec::with_capacity((k_cols / 32) * 34);
        if !info.raw_data.is_empty() {
            for r in 0..n_rows {
                quantize_embedding_row_into(
                    &info.raw_data[r * row_bytes..(r + 1) * row_bytes],
                    info.data_type,
                    k_cols,
                    target,
                    &mut f32_row,
                    &mut out_row,
                )?;
                out.write_all(&out_row)?;
            }
            return Ok(());
        }
        let loc = info
            .ext_location
            .as_deref()
            .ok_or_else(|| anyhow!("tensor `{}` missing external_data", info.name))?;
        let end = info
            .ext_offset
            .checked_add(info.ext_length)
            .ok_or_else(|| anyhow!("tensor `{}` external offset overflow", info.name))?;
        let (reader, file_len) = self.get_file(loc)?;
        ensure!(
            end <= *file_len,
            "tensor `{}` external range {}..{} exceeds `{loc}` size {}",
            info.name,
            info.ext_offset,
            end,
            *file_len
        );
        reader.seek(SeekFrom::Start(info.ext_offset))?;
        let mut raw_row = vec![0u8; row_bytes];
        for _ in 0..n_rows {
            reader.read_exact(&mut raw_row)?;
            quantize_embedding_row_into(
                &raw_row,
                info.data_type,
                k_cols,
                target,
                &mut f32_row,
                &mut out_row,
            )?;
            out.write_all(&out_row)?;
        }
        Ok(())
    }
}

struct MemoryTensorReader<'a> {
    external_blobs: &'a HashMap<String, Vec<u8>>,
}

impl TensorDataReader for MemoryTensorReader<'_> {
    fn copy_direct<W: Write>(&mut self, info: &OnnxTensorInfo, out: &mut W) -> Result<()> {
        let bytes = self.read_exact_slice(info)?;
        out.write_all(&bytes)?;
        Ok(())
    }

    fn read_exact_slice(&mut self, info: &OnnxTensorInfo) -> Result<Vec<u8>> {
        if !info.raw_data.is_empty() {
            return Ok(info.raw_data.clone());
        }
        let loc = info.ext_location.as_deref().ok_or_else(|| {
            anyhow!(
                "tensor `{}` has neither raw_data nor external_data",
                info.name
            )
        })?;
        let blob = self
            .external_blobs
            .get(loc)
            .ok_or_else(|| anyhow!("missing in-memory external data blob `{loc}`"))?;
        let start = usize::try_from(info.ext_offset)?;
        let len = usize::try_from(info.ext_length)?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| anyhow!("tensor `{}` offset overflow", info.name))?;
        ensure!(end <= blob.len(), "tensor `{}` out of bounds", info.name);
        Ok(blob[start..end].to_vec())
    }

    fn stream_quantize_embeddings<W: Write>(
        &mut self,
        info: &OnnxTensorInfo,
        n_rows: usize,
        k_cols: usize,
        target: OnnxEmbeddingQuant,
        out: &mut W,
    ) -> Result<()> {
        let raw = self.read_exact_slice(info)?;
        let elem_bytes = if info.data_type == ONNX_DTYPE_FLOAT16 {
            2usize
        } else {
            4usize
        };
        let row_bytes = k_cols * elem_bytes;
        let mut f32_row = vec![0.0f32; k_cols];
        let mut out_row = Vec::with_capacity((k_cols / 32) * 34);
        for r in 0..n_rows {
            quantize_embedding_row_into(
                &raw[r * row_bytes..(r + 1) * row_bytes],
                info.data_type,
                k_cols,
                target,
                &mut f32_row,
                &mut out_row,
            )?;
            out.write_all(&out_row)?;
        }
        Ok(())
    }
}

fn emit_gguf_stream<W: Write, R: TensorDataReader>(
    graph: &ParsedOnnxGraph,
    cfg: &OnnxGemma3Config,
    tok: &OnnxTokenizerTables,
    embd_quant: OnnxEmbeddingQuant,
    reader: &mut R,
    out: &mut W,
) -> Result<()> {
    let plan = build_gemma3_tensor_plan(graph, cfg, embd_quant)?;

    // Build header + KV + tensor info into a small in-memory buffer so we know
    // exact byte position for 32-byte alignment padding.
    let mut header = Vec::with_capacity(64 * 1024);
    let mut kv_count = 23u64;
    if cfg.attn_logit_softcapping > 0.0 {
        kv_count += 1;
    }
    if cfg.final_logit_softcapping > 0.0 {
        kv_count += 1;
    }
    if tok.eot_token_id.is_some() {
        kv_count += 1;
    }
    if !tok.merges.is_empty() {
        kv_count += 1;
    }

    header.write_all(GGUF_MAGIC)?;
    header.write_all(&GGUF_VERSION.to_le_bytes())?;
    header.write_all(&(plan.len() as u64).to_le_bytes())?;
    header.write_all(&kv_count.to_le_bytes())?;

    // Architecture & Gemma 3 hyperparameters (16–18 KVs)
    write_kv_str(&mut header, "general.architecture", "gemma3")?;
    write_kv_str(&mut header, "general.name", &cfg.model_name)?;
    write_kv_u32(&mut header, "general.alignment", GGUF_ALIGNMENT as u32)?;
    write_kv_u32(&mut header, "gemma3.block_count", cfg.num_hidden_layers)?;
    write_kv_u32(&mut header, "gemma3.embedding_length", cfg.hidden_size)?;
    write_kv_u32(
        &mut header,
        "gemma3.feed_forward_length",
        cfg.intermediate_size,
    )?;
    write_kv_u32(
        &mut header,
        "gemma3.attention.head_count",
        cfg.num_attention_heads,
    )?;
    write_kv_u32(
        &mut header,
        "gemma3.attention.head_count_kv",
        cfg.num_key_value_heads,
    )?;
    write_kv_u32(&mut header, "gemma3.attention.key_length", cfg.head_dim)?;
    write_kv_u32(&mut header, "gemma3.attention.value_length", cfg.head_dim)?;
    write_kv_u32(&mut header, "gemma3.rope.dimension_count", cfg.head_dim)?;
    write_kv_u32(
        &mut header,
        "gemma3.attention.sliding_window",
        cfg.sliding_window,
    )?;
    write_kv_u32(
        &mut header,
        "gemma3.attention.sliding_window_pattern",
        cfg.sliding_window_pattern,
    )?;
    write_kv_f32(&mut header, "gemma3.rope.freq_base", cfg.rope_theta_global)?;
    write_kv_f32(
        &mut header,
        "gemma3.rope.freq_base_swa",
        cfg.rope_theta_local,
    )?;
    write_kv_f32(
        &mut header,
        "gemma3.attention.layer_norm_rms_epsilon",
        cfg.rms_norm_eps,
    )?;
    write_kv_f32(
        &mut header,
        "gemma3.attention.query_pre_attn_scalar",
        cfg.query_pre_attn_scalar,
    )?;
    write_kv_u32(
        &mut header,
        "gemma3.context_length",
        cfg.max_position_embeddings,
    )?;
    if cfg.attn_logit_softcapping > 0.0 {
        write_kv_f32(
            &mut header,
            "gemma3.attn_logit_softcapping",
            cfg.attn_logit_softcapping,
        )?;
    }
    if cfg.final_logit_softcapping > 0.0 {
        write_kv_f32(
            &mut header,
            "gemma3.final_logit_softcapping",
            cfg.final_logit_softcapping,
        )?;
    }

    // Tokenizer KVs (7–9 KVs)
    // Use `"gemma4"` model kind when BPE merges are present so `GgufTokenizer`
    // executes exact Gemma SentencePiece-`▁` + BPE merge priority queue + byte fallback.
    let tok_model_kind = if tok.merges.is_empty() {
        "llama"
    } else {
        "gemma4"
    };
    write_kv_str(&mut header, "tokenizer.ggml.model", tok_model_kind)?;
    write_kv_str_array(&mut header, "tokenizer.ggml.tokens", &tok.tokens)?;
    write_kv_i32_array(&mut header, "tokenizer.ggml.token_type", &tok.token_types)?;
    if !tok.merges.is_empty() {
        write_kv_str_array(&mut header, "tokenizer.ggml.merges", &tok.merges)?;
    }
    write_kv_u32(&mut header, "tokenizer.ggml.bos_token_id", cfg.bos_token_id)?;
    write_kv_u32(&mut header, "tokenizer.ggml.eos_token_id", cfg.eos_token_id)?;
    if let Some(eot) = tok.eot_token_id {
        write_kv_u32(&mut header, "tokenizer.ggml.eot_token_id", eot)?;
    }
    write_kv_u32(
        &mut header,
        "tokenizer.ggml.unknown_token_id",
        tok.unk_token_id,
    )?;
    write_kv_bool(&mut header, "tokenizer.ggml.add_bos_token", true)?;
    write_kv_bool(
        &mut header,
        "tokenizer.ggml.add_space_prefix",
        tok.add_space_prefix,
    )?;

    // Verify exact kv_count match (23 base = 18 arch + 5 tok? Count carefully:
    // Arch base: 18 KVs. Tok base: model, tokens, token_type, bos, eos, unk, add_bos, add_space_prefix = 8 KVs!
    // Total base = 26 KVs — patch header bytes [16..24] cleanly!).
    let actual_kv_count: u64 = 18
        + u64::from(cfg.attn_logit_softcapping > 0.0)
        + u64::from(cfg.final_logit_softcapping > 0.0)
        + 8
        + u64::from(tok.eot_token_id.is_some())
        + u64::from(!tok.merges.is_empty());
    header[16..24].copy_from_slice(&actual_kv_count.to_le_bytes());

    // Tensor directory entries
    for entry in &plan {
        write_gguf_str(&mut header, &entry.gguf_name)?;
        header.write_all(&(entry.dims.len() as u32).to_le_bytes())?;
        for &d in &entry.dims {
            header.write_all(&d.to_le_bytes())?;
        }
        header.write_all(&entry.ggml_type.id().to_le_bytes())?;
        header.write_all(&entry.offset.to_le_bytes())?;
    }

    let padded_header_len = align_up(header.len() as u64, GGUF_ALIGNMENT as u64) as usize;
    header.resize(padded_header_len, 0u8);
    out.write_all(&header)?;
    drop(header);

    // Stream tensor payloads in exact planned offset order.
    let zero_pad = [0u8; GGUF_ALIGNMENT];
    let mut written_data_bytes = 0u64;
    let mut row_q4_buf = Vec::new();

    for entry in &plan {
        ensure!(
            entry.offset >= written_data_bytes,
            "internal GGUF offset underflow for `{}`",
            entry.gguf_name
        );
        let pad_len = (entry.offset - written_data_bytes) as usize;
        if pad_len > 0 {
            out.write_all(&zero_pad[..pad_len])?;
            written_data_bytes += pad_len as u64;
        }
        match &entry.source {
            TensorSource::Direct { onnx_name } => {
                let info = graph
                    .initializers
                    .get(onnx_name)
                    .ok_or_else(|| anyhow!("missing initializer `{onnx_name}`"))?;
                reader.copy_direct(info, out)?;
            }
            TensorSource::QuantizeEmbeddings {
                onnx_name,
                n_rows,
                k_cols,
                target,
            } => {
                let info = graph
                    .initializers
                    .get(onnx_name)
                    .ok_or_else(|| anyhow!("missing embedding initializer `{onnx_name}`"))?;
                reader.stream_quantize_embeddings(info, *n_rows, *k_cols, *target, out)?;
            }
            TensorSource::MatMulNBitsQ4_0 {
                weight_name,
                scales_name,
                n_rows,
                k_cols,
            } => {
                let w_info = graph
                    .initializers
                    .get(weight_name)
                    .ok_or_else(|| anyhow!("missing weight initializer `{weight_name}`"))?;
                let s_info = graph
                    .initializers
                    .get(scales_name)
                    .ok_or_else(|| anyhow!("missing scale initializer `{scales_name}`"))?;
                let q_bytes = reader.read_exact_slice(w_info)?;
                let s_bytes = reader.read_exact_slice(s_info)?;
                let n_blocks = k_cols / 32;
                let total_blocks = n_rows * n_blocks;
                row_q4_buf.resize(n_blocks * 18, 0u8);

                for r in 0..*n_rows {
                    for b in 0..n_blocks {
                        let blk_idx = r * n_blocks + b;
                        let src16: &[u8; 16] = q_bytes[blk_idx * 16..(blk_idx + 1) * 16]
                            .try_into()
                            .expect("exact 16B Q4 chunk");
                        let scale_f16_le = match s_info.data_type {
                            ONNX_DTYPE_FLOAT16 => [s_bytes[blk_idx * 2], s_bytes[blk_idx * 2 + 1]],
                            ONNX_DTYPE_FLOAT32 => {
                                let sf = f32::from_le_bytes([
                                    s_bytes[blk_idx * 4],
                                    s_bytes[blk_idx * 4 + 1],
                                    s_bytes[blk_idx * 4 + 2],
                                    s_bytes[blk_idx * 4 + 3],
                                ]);
                                f32_to_f16(sf).to_le_bytes()
                            }
                            other => bail!("unsupported scale dtype {other}"),
                        };
                        let dst18: &mut [u8; 18] = (&mut row_q4_buf[b * 18..(b + 1) * 18])
                            .try_into()
                            .expect("exact 18B GGUF Q4_0 block");
                        repack_onnx_q4_block32_to_gguf_q4_0(src16, scale_f16_le, dst18);
                    }
                    out.write_all(&row_q4_buf)?;
                }
                debug_assert_eq!((total_blocks * 18) as u64, entry.byte_len);
            }
        }
        written_data_bytes += entry.byte_len;
    }

    out.flush()?;
    Ok(())
}

/// Convert an in-memory ONNX Gemma 3 GQA model (`model_bytes`, optional external
/// data map, `config_json`, `tokenizer_json`) directly into GGUF v3 bytes.
pub fn convert_gemma3_onnx_to_gguf_bytes(
    model_bytes: &[u8],
    external_blobs: &HashMap<String, Vec<u8>>,
    config_json: &str,
    tokenizer_json: &str,
    model_name: &str,
) -> Result<Vec<u8>> {
    convert_gemma3_onnx_to_gguf_bytes_with_embd_quant(
        model_bytes,
        external_blobs,
        config_json,
        tokenizer_json,
        model_name,
        OnnxEmbeddingQuant::KeepOriginal,
    )
}

/// Convert an in-memory ONNX Gemma 3 GQA model directly into GGUF v3 bytes with
/// configurable `embed_tokens` quantization (`F16` / `Q8_0` / `Q4_0`).
pub fn convert_gemma3_onnx_to_gguf_bytes_with_embd_quant(
    model_bytes: &[u8],
    external_blobs: &HashMap<String, Vec<u8>>,
    config_json: &str,
    tokenizer_json: &str,
    model_name: &str,
    embd_quant: OnnxEmbeddingQuant,
) -> Result<Vec<u8>> {
    let graph = parse_onnx_graph(model_bytes)?;
    let cfg = parse_gemma3_config_json(config_json, model_name)?;
    let tok = parse_hf_tokenizer_json(tokenizer_json, cfg.vocab_size as usize)?;
    let mut reader = MemoryTensorReader { external_blobs };
    let mut out = Vec::new();
    emit_gguf_stream(&graph, &cfg, &tok, embd_quant, &mut reader, &mut out)?;
    Ok(out)
}

fn find_companion_file(onnx_path: &Path, filename: &str) -> Result<PathBuf> {
    let onnx_dir = onnx_path.parent().ok_or_else(|| {
        anyhow!(
            "ONNX path `{}` has no parent directory",
            onnx_path.display()
        )
    })?;
    let direct = onnx_dir.join(filename);
    if direct.is_file() {
        return Ok(direct);
    }
    if let Some(parent) = onnx_dir.parent() {
        let up = parent.join(filename);
        if up.is_file() {
            return Ok(up);
        }
    }
    bail!(
        "missing required ONNX companion `{filename}` alongside `{}` (checked same dir and parent dir)",
        onnx_path.display()
    )
}

fn fingerprint_file(path: &Path) -> Result<(u64, u64)> {
    let meta =
        fs::metadata(path).with_context(|| format!("failed to stat `{}`", path.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok((meta.len(), mtime))
}

/// Ensure a 32-byte-aligned GGUF v3 mmap sidecar exists for a Gemma 3 /
/// FunctionGemma ONNX-GQA model (`model_q4f16.onnx`, `model_fp16.onnx`, or
/// `model_q4.onnx`) and return its path.
///
/// - Reuses an existing up-to-date sidecar in `< 1 ms` when `.onnx`,
///   `.onnx_data`, `config.json`, and `tokenizer.json` fingerprints match.
/// - Streams conversion in `<= 2 MiB` RAM and atomically renames into place.
pub fn ensure_gemma3_gguf_cache_from_onnx(onnx_path: &Path) -> Result<PathBuf> {
    ensure_gemma3_gguf_cache_from_onnx_with_embd_quant(onnx_path, OnnxEmbeddingQuant::KeepOriginal)
}

/// Ensure a 32-byte-aligned GGUF v3 mmap sidecar exists for a Gemma 3 /
/// FunctionGemma ONNX-GQA model with selectable embedding surgery
/// ([`OnnxEmbeddingQuant`]: `KeepOriginal`, `QuantizeQ8_0`, or `QuantizeQ4_0`).
pub fn ensure_gemma3_gguf_cache_from_onnx_with_embd_quant(
    onnx_path: &Path,
    embd_quant: OnnxEmbeddingQuant,
) -> Result<PathBuf> {
    let onnx_dir = onnx_path.parent().ok_or_else(|| {
        anyhow!(
            "ONNX path `{}` has no parent directory",
            onnx_path.display()
        )
    })?;
    let config_path = find_companion_file(onnx_path, "config.json")?;
    let tokenizer_path = find_companion_file(onnx_path, "tokenizer.json")?;

    let stem = onnx_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("functiongemma-onnx");

    let onnx_bytes = fs::read(onnx_path)
        .with_context(|| format!("failed to read ONNX graph `{}`", onnx_path.display()))?;
    let graph = parse_onnx_graph(&onnx_bytes)?;

    // Build deterministic fingerprint over `.onnx`, `config.json`, `tokenizer.json`,
    // and any referenced `.onnx_data` external data blobs.
    let mut fp = String::new();
    let (ol, om) = fingerprint_file(onnx_path)?;
    let (cl, cm) = fingerprint_file(&config_path)?;
    let (tl, tm) = fingerprint_file(&tokenizer_path)?;
    fp.push_str(&format!(
        "onnx={ol}:{om};cfg={cl}:{cm};tok={tl}:{tm};emb={}",
        embd_quant.cache_tag()
    ));
    let mut ext_files: Vec<String> = graph
        .initializers
        .values()
        .filter_map(|t| t.ext_location.clone())
        .collect();
    ext_files.sort();
    ext_files.dedup();
    for ext in &ext_files {
        let ext_path = onnx_dir.join(ext);
        let (el, em) = fingerprint_file(&ext_path)?;
        fp.push_str(&format!(";{ext}={el}:{em}"));
    }

    let tag = embd_quant.cache_tag();
    let cache_gguf = onnx_dir.join(format!("{stem}.{tag}.{ONNX_GGUF_CACHE_SUFFIX}"));
    let stamp_path = onnx_dir.join(format!("{stem}.{tag}.{ONNX_GGUF_CACHE_SUFFIX}.stamp"));
    if cache_gguf.is_file() {
        if let Ok(existing_fp) = fs::read_to_string(&stamp_path) {
            if existing_fp.trim() == fp {
                return Ok(cache_gguf);
            }
        }
    }

    let config_json = fs::read_to_string(&config_path)
        .with_context(|| format!("failed to read `{}`", config_path.display()))?;
    let tokenizer_json = fs::read_to_string(&tokenizer_path)
        .with_context(|| format!("failed to read `{}`", tokenizer_path.display()))?;

    let model_name = format!("functiongemma-270m-it-onnx-gqa-{stem}-{tag}");
    let cfg = parse_gemma3_config_json(&config_json, &model_name)?;
    let tok = parse_hf_tokenizer_json(&tokenizer_json, cfg.vocab_size as usize)?;

    let tmp_gguf = onnx_dir.join(format!("{stem}.{tag}.{ONNX_GGUF_CACHE_SUFFIX}.tmp"));
    {
        let out_file = File::create(&tmp_gguf)
            .with_context(|| format!("failed to create `{}`", tmp_gguf.display()))?;
        let mut writer = BufWriter::with_capacity(1024 * 1024, out_file);
        let mut reader = DiskTensorReader::new(onnx_dir.to_path_buf());
        if let Err(err) = emit_gguf_stream(&graph, &cfg, &tok, embd_quant, &mut reader, &mut writer)
        {
            let _ = fs::remove_file(&tmp_gguf);
            return Err(err);
        }
    }
    fs::rename(&tmp_gguf, &cache_gguf).with_context(|| {
        format!(
            "failed to atomically rename `{}` -> `{}`",
            tmp_gguf.display(),
            cache_gguf.display()
        )
    })?;
    let _ = fs::write(&stamp_path, format!("{fp}\n"));
    Ok(cache_gguf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::gguf_loader::GgufModelFile;
    use crate::engine::quant_kernels::dequantize_q4_0_block;

    #[test]
    fn repack_onnx_q4_block32_is_bit_exact_against_gguf_q4_0() {
        let mut src16 = [0u8; 16];
        for (k, b) in src16.iter_mut().enumerate() {
            let lo = ((k * 3 + 1) & 0x0F) as u8;
            let hi = ((k * 5 + 7) & 0x0F) as u8;
            *b = lo | (hi << 4);
        }
        let scale_f16_le = f32_to_f16(0.125).to_le_bytes();

        let mut gguf_blk = [0u8; 18];
        repack_onnx_q4_block32_to_gguf_q4_0(&src16, scale_f16_le, &mut gguf_blk);

        let mut ref_out = [0.0f32; 32];
        let mut gguf_out = [0.0f32; 32];
        dequantize_onnx_q4_block32_ref(&src16, scale_f16_le, &mut ref_out);
        dequantize_q4_0_block(&gguf_blk, &mut gguf_out);

        for i in 0..32 {
            assert_eq!(
                ref_out[i].to_bits(),
                gguf_out[i].to_bits(),
                "bit-exact Q4_0 repack mismatch at elem {i}: onnx={} vs gguf={}",
                ref_out[i],
                gguf_out[i]
            );
        }
    }

    #[test]
    fn external_data_location_rejects_path_traversal() {
        assert!(validate_external_data_filename("model_q4f16.onnx_data").is_ok());
        assert!(validate_external_data_filename("../secret.bin").is_err());
        assert!(validate_external_data_filename("/etc/passwd").is_err());
        assert!(validate_external_data_filename("sub/model.onnx_data").is_err());
        assert!(validate_external_data_filename("..\\win.bin").is_err());
        assert!(validate_external_data_filename("").is_err());
    }

    // Minimal protobuf wire encoder helpers for synthetic ONNX round-trip test.
    fn pb_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
    }

    fn pb_tag(out: &mut Vec<u8>, field: u32, wt: u32) {
        pb_varint(out, u64::from((field << 3) | wt));
    }

    fn pb_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
        pb_tag(out, field, 2);
        pb_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }

    fn pb_tensor(name: &str, dtype: u64, dims: &[u64], raw: &[u8]) -> Vec<u8> {
        let mut t = Vec::new();
        for &d in dims {
            pb_tag(&mut t, 1, 0);
            pb_varint(&mut t, d);
        }
        pb_tag(&mut t, 2, 0);
        pb_varint(&mut t, dtype);
        pb_bytes(&mut t, 8, name.as_bytes());
        pb_bytes(&mut t, 9, raw);
        t
    }

    #[test]
    fn synthetic_gemma3_onnx_q4f16_converts_and_loads_in_native_gemma3_engine() {
        // Tiny 1-layer Gemma 3 (n_embd=32, n_ff=64, n_head=2, n_kv=1, head_dim=32, vocab=32).
        let n_embd = 32usize;
        let n_ff = 64usize;
        let q_dim = 64usize;
        let kv_dim = 32usize;
        let head_dim = 32usize;
        let vocab = 32usize;

        let mut graph = Vec::new();
        // Embeddings F16 [32, 32]
        let mut embd_raw = Vec::with_capacity(vocab * n_embd * 2);
        for i in 0..(vocab * n_embd) {
            let val = ((i % 13) as f32 - 6.0) * 0.02;
            embd_raw.extend_from_slice(&f32_to_f16(val).to_le_bytes());
        }
        pb_bytes(
            &mut graph,
            5,
            &pb_tensor(
                "model.embed_tokens.weight",
                ONNX_DTYPE_FLOAT16,
                &[vocab as u64, n_embd as u64],
                &embd_raw,
            ),
        );

        let f32_ones = |len: usize| -> Vec<u8> {
            let mut v = Vec::with_capacity(len * 4);
            for _ in 0..len {
                v.extend_from_slice(&1.0f32.to_le_bytes());
            }
            v
        };
        for (name, len) in [
            ("model.layers.1.final_norm_layernorm.weight", n_embd),
            ("model.layers.0.input_layernorm.weight", n_embd),
            ("model.layers.0.attn.q_norm.layernorm.weight", head_dim),
            ("model.layers.0.attn.k_norm.layernorm.weight", head_dim),
            ("model.layers.0.post_attention_layernorm.weight", n_embd),
            ("model.layers.0.pre_feedforward_layernorm.weight", n_embd),
            ("model.layers.0.post_feedforward_layernorm.weight", n_embd),
        ] {
            pb_bytes(
                &mut graph,
                5,
                &pb_tensor(name, ONNX_DTYPE_FLOAT32, &[len as u64], &f32_ones(len)),
            );
        }

        for (prefix, n_rows, k_cols) in [
            ("attn.q_proj", q_dim, n_embd),
            ("attn.k_proj", kv_dim, n_embd),
            ("attn.v_proj", kv_dim, n_embd),
            ("attn.o_proj", n_embd, q_dim),
            ("mlp.gate_proj", n_ff, n_embd),
            ("mlp.up_proj", n_ff, n_embd),
            ("mlp.down_proj", n_embd, n_ff),
        ] {
            let nb = k_cols / 32;
            let q4 = vec![0x89u8; n_rows * nb * 16];
            let mut sc = Vec::with_capacity(n_rows * nb * 2);
            for _ in 0..(n_rows * nb) {
                sc.extend_from_slice(&f32_to_f16(0.05).to_le_bytes());
            }
            pb_bytes(
                &mut graph,
                5,
                &pb_tensor(
                    &format!("model.layers.0.{prefix}.MatMul.weight_Q4"),
                    ONNX_DTYPE_UINT8,
                    &[n_rows as u64, nb as u64, 16],
                    &q4,
                ),
            );
            pb_bytes(
                &mut graph,
                5,
                &pb_tensor(
                    &format!("model.layers.0.{prefix}.MatMul.weight_scales"),
                    ONNX_DTYPE_FLOAT16,
                    &[n_rows as u64, nb as u64],
                    &sc,
                ),
            );
        }

        let mut model_proto = Vec::new();
        pb_bytes(&mut model_proto, 7, &graph);

        let config_json = r#"{
            "model_type": "gemma3_text",
            "num_hidden_layers": 1,
            "hidden_size": 32,
            "intermediate_size": 64,
            "num_attention_heads": 2,
            "num_key_value_heads": 1,
            "head_dim": 32,
            "sliding_window": 512,
            "_sliding_window_pattern": 6,
            "rms_norm_eps": 1e-6,
            "query_pre_attn_scalar": 32,
            "max_position_embeddings": 1024,
            "vocab_size": 32,
            "bos_token_id": 2,
            "eos_token_id": 1
        }"#;
        let mut vocab_entries = vec![
            "\"<pad>\":0".to_string(),
            "\"<eos>\":1".to_string(),
            "\"<bos>\":2".to_string(),
            "\"<unk>\":3".to_string(),
            "\"<start_function_call>\":4".to_string(),
            "\"<end_of_turn>\":5".to_string(),
        ];
        for i in 6..vocab {
            vocab_entries.push(format!("\"t{i}\":{i}"));
        }
        let tokenizer_json = format!(
            "{{\"normalizer\":{{\"type\":\"Replace\",\"pattern\":{{\"String\":\" \"}},\"content\":\"▁\"}},\"added_tokens\":[{{\"id\":1,\"content\":\"<eos>\",\"special\":true}},{{\"id\":2,\"content\":\"<bos>\",\"special\":true}},{{\"id\":4,\"content\":\"<start_function_call>\",\"special\":false}},{{\"id\":5,\"content\":\"<end_of_turn>\",\"special\":true}}],\"model\":{{\"type\":\"BPE\",\"vocab\":{{{}}},\"merges\":[]}}}}",
            vocab_entries.join(",")
        );

        let gguf_bytes = convert_gemma3_onnx_to_gguf_bytes(
            &model_proto,
            &HashMap::new(),
            config_json,
            &tokenizer_json,
            "synthetic-functiongemma-onnx-q4f16",
        )
        .expect("convert synthetic ONNX-GQA to GGUF");

        let gguf = GgufModelFile::from_bytes(gguf_bytes).expect("parse converted GGUF");
        assert_eq!(gguf.kv_str("general.architecture"), Some("gemma3"));
        assert_eq!(gguf.kv_u32("gemma3.block_count"), Some(1));
        assert_eq!(gguf.kv_u32("tokenizer.ggml.eot_token_id"), Some(5));

        // Load directly into NativeGemma3Engine with 4-bit RotatedQ4_0 KV cache!
        let mut engine = crate::engine::native_gemma3::NativeGemma3Engine::from_gguf_with_kv(
            gguf,
            64,
            Some(crate::engine::kv_cache::KvPrecision::RotatedQ4_0),
        )
        .expect("load converted ONNX-GQA into NativeGemma3Engine with 4-bit KV");
        let logits = engine.forward_logits(2, 0).expect("forward BOS token");
        assert_eq!(logits.len(), vocab);
        assert!(logits.iter().all(|v| v.is_finite()));

        // Verify Q4_0 embedding surgery mode produces a smaller GGUF that also runs cleanly!
        let gguf_q4_emb = convert_gemma3_onnx_to_gguf_bytes_with_embd_quant(
            &model_proto,
            &HashMap::new(),
            config_json,
            &tokenizer_json,
            "synthetic-functiongemma-onnx-q4f16-embq4",
            OnnxEmbeddingQuant::QuantizeQ4_0,
        )
        .expect("convert with Q4_0 embedding surgery");
        let gguf2 = GgufModelFile::from_bytes(gguf_q4_emb).expect("parse embq4 GGUF");
        let mut eng2 = crate::engine::native_gemma3::NativeGemma3Engine::from_gguf_with_kv(
            gguf2,
            64,
            Some(crate::engine::kv_cache::KvPrecision::GsqQ4_0),
        )
        .expect("load embq4 into NativeGemma3Engine with GsqQ4_0 KV");
        let logits2 = eng2.forward_logits(2, 0).expect("forward BOS on embq4");
        assert_eq!(logits2.len(), vocab);
        assert!(logits2.iter().all(|v| v.is_finite()));
    }
}
