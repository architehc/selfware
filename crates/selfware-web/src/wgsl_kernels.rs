//! Production WGSL compute shaders for FunctionGemma-270M on WebGPU.
//!
//! Provides all 9 compute stages of the single-encoder-per-token FunctionGemma-270M
//! WebGPU pipeline (zero mid-token CPU readbacks):
//! 1. `embed_lookup_q4_0`
//! 2. `rmsnorm_f32`
//! 3. `fused_qkv_matvec_q8_0`
//! 4. `matvec_mxfp4`
//! 5. `gemma3_qkv_prep_rope_kv_write_f16`
//! 6. `flash_attn_decode_f16`
//! 7. `fused_gate_up_geglu_q8_0`
//! 8. `lmhead_q4_0_partial_argmax`
//! 9. `argmax_reduce_final`
//!
//! Every kernel supports two explicit code-generation profiles:
//! - **Fast path** (`subgroups` + `packed_4x8_integer_dot_product` + optional `shader-f16`)
//!   targeting Chrome 134+, Edge, and Safari 26+.
//! - **Universal fallback** (workgroup binary-tree reduction + `unpack4xI8` / bit-extract +
//!   `pack2x16float`/`unpack2x16float`) targeting Firefox, Intel Gen-7/9, and older Safari.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical ordered list of all 9 FunctionGemma-270M WebGPU kernel identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WgslKernelId {
    /// Tied `Q4_0` Split-SOA embedding row lookup scaled by `sqrt(640.0)`.
    EmbedLookupQ4_0,
    /// `F32` RMSNorm (with optional fused residual addition).
    RmsnormF32,
    /// Fused `Q/K/V` (`1536 × 640`) `Q8_0` Split-SOA matrix-vector product.
    FusedQkvMatvecQ8_0,
    /// OCP `MXFP4` (GGUF ID 39, E2M1 LUT + E8M0 scale) Split-SOA matrix-vector product.
    MatvecMxfp4,
    /// Gemma 3 per-head `Q`/`K` RMSNorm + dual-theta NeoX RoPE + ring `F16` KV cache write.
    Gemma3QkvPrepRopeKvWriteF16,
    /// MQA (`4` query heads / `1` KV head, `head_dim = 256`) online-softmax Flash Decode.
    FlashAttnDecodeF16,
    /// Fused `gate` + `up` `Q8_0` projection with inline `GeGLU` (`gelu_tanh(gate) * up`).
    FusedGateUpGegluQ8_0,
    /// Sharded tied `Q4_0` LM-head matvec emitting per-workgroup partial `(token_id, logit)` argmax.
    LmheadQ4_0PartialArgmax,
    /// Final single-workgroup reduction over partial `(token_id, logit)` pairs into an `8 B` readback.
    ArgmaxReduceFinal,
}

impl WgslKernelId {
    /// All 9 canonical kernels in pipeline execution order.
    pub const ALL: [Self; 9] = [
        Self::EmbedLookupQ4_0,
        Self::RmsnormF32,
        Self::FusedQkvMatvecQ8_0,
        Self::MatvecMxfp4,
        Self::Gemma3QkvPrepRopeKvWriteF16,
        Self::FlashAttnDecodeF16,
        Self::FusedGateUpGegluQ8_0,
        Self::LmheadQ4_0PartialArgmax,
        Self::ArgmaxReduceFinal,
    ];

    /// Exact WGSL `@compute` entry-point symbol name.
    pub const fn entry_point(self) -> &'static str {
        match self {
            Self::EmbedLookupQ4_0 => "embed_lookup_q4_0",
            Self::RmsnormF32 => "rmsnorm_f32",
            Self::FusedQkvMatvecQ8_0 => "fused_qkv_matvec_q8_0",
            Self::MatvecMxfp4 => "matvec_mxfp4",
            Self::Gemma3QkvPrepRopeKvWriteF16 => "gemma3_qkv_prep_rope_kv_write_f16",
            Self::FlashAttnDecodeF16 => "flash_attn_decode_f16",
            Self::FusedGateUpGegluQ8_0 => "fused_gate_up_geglu_q8_0",
            Self::LmheadQ4_0PartialArgmax => "lmhead_q4_0_partial_argmax",
            Self::ArgmaxReduceFinal => "argmax_reduce_final",
        }
    }

    /// Short engineering description of this shader stage.
    pub const fn summary(self) -> &'static str {
        match self {
            Self::EmbedLookupQ4_0 => {
                "Split-SOA Q4_0 token embedding lookup across 2x45 MiB shards with sqrt(640) scaling"
            }
            Self::RmsnormF32 => {
                "F32 RMSNorm (Gemma 3 pre-offset +1.0 weights) with optional fused residual add"
            }
            Self::FusedQkvMatvecQ8_0 => {
                "Fused Q+K+V (1536x640) Q8_0 Split-SOA matvec with workgroup x_smem caching"
            }
            Self::MatvecMxfp4 => {
                "OCP MXFP4 (E2M1 LUT + E8M0 scale) Split-SOA matvec for 183.45 MiB v4.5 frontier GGUF"
            }
            Self::Gemma3QkvPrepRopeKvWriteF16 => {
                "Per-head Q/K RMSNorm (head_dim=256), dual-theta NeoX RoPE (10k/1M), F16 KV ring write"
            }
            Self::FlashAttnDecodeF16 => {
                "MQA 4:1 online-softmax Flash Attention decode over F16 SWA(512)/Global(2048) KV"
            }
            Self::FusedGateUpGegluQ8_0 => {
                "Fused FFN gate+up (2048x640) Q8_0 matvec with inline gelu_tanh(gate)*up GeGLU"
            }
            Self::LmheadQ4_0PartialArgmax => {
                "Sharded 131,072-row Q4_0 tied LM-head emitting 512 partial (id, logit) pairs per shard"
            }
            Self::ArgmaxReduceFinal => {
                "Single-workgroup 1024->1 final argmax reducing GPU readback from 1 MiB to 8 bytes"
            }
        }
    }

    /// Workgroup dimensions `(x, y, z)` declared by this kernel.
    pub const fn workgroup_size(self) -> [u32; 3] {
        match self {
            Self::EmbedLookupQ4_0 => [128, 1, 1],
            Self::RmsnormF32 => [128, 1, 1],
            Self::FusedQkvMatvecQ8_0 => [128, 1, 1],
            Self::MatvecMxfp4 => [128, 1, 1],
            Self::Gemma3QkvPrepRopeKvWriteF16 => [128, 1, 1],
            Self::FlashAttnDecodeF16 => [64, 1, 1],
            Self::FusedGateUpGegluQ8_0 => [128, 1, 1],
            Self::LmheadQ4_0PartialArgmax => [128, 1, 1],
            Self::ArgmaxReduceFinal => [256, 1, 1],
        }
    }
}

/// Explicit WebGPU shader feature negotiation profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WgslFeatureProfile {
    /// Whether `shader-f16` (`enable f16;`) is supported by the active WebGPU adapter.
    pub shader_f16: bool,
    /// Whether `subgroups` (`enable subgroups;`, `subgroupAdd`) is supported.
    pub subgroups: bool,
    /// Whether WGSL `packed_4x8_integer_dot_product` (`dot4I8Packed`) is supported.
    pub packed_4x8_dot: bool,
}

impl WgslFeatureProfile {
    /// Fast path for Chrome 134+, Edge, and Safari 26+ with hardware subgroups and `f16`.
    pub const fn fast_path() -> Self {
        Self {
            shader_f16: true,
            subgroups: true,
            packed_4x8_dot: true,
        }
    }

    /// WebGPU `f16` path without subgroup extensions (widest hardware WebGPU 1.0 compatibility).
    pub const fn f16_universal() -> Self {
        Self {
            shader_f16: true,
            subgroups: false,
            packed_4x8_dot: false,
        }
    }

    /// Strictly universal WebGPU 1.0 fallback (Firefox, Intel Gen-7/9, older Safari):
    /// zero optional WGSL extensions, pure workgroup tree reductions.
    pub const fn universal_fallback() -> Self {
        Self {
            shader_f16: false,
            subgroups: false,
            packed_4x8_dot: false,
        }
    }

    /// Human-readable tier tag for telemetry.
    pub const fn label(self) -> &'static str {
        if self.subgroups && self.packed_4x8_dot && self.shader_f16 {
            "webgpu-f16-subgroups-dot4i8"
        } else if self.subgroups {
            "webgpu-subgroups"
        } else if self.shader_f16 {
            "webgpu-f16-universal"
        } else {
            "webgpu-universal-tree-reduce"
        }
    }
}

/// Generated WGSL shader artifact paired with its metadata and feature requirements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WgslKernelArtifact {
    /// Kernel identifier.
    pub id: WgslKernelId,
    /// Exact `@compute` entry-point name.
    pub entry_point: String,
    /// Human-readable summary.
    pub summary: String,
    /// Feature profile used to emit this WGSL module.
    pub profile: WgslFeatureProfile,
    /// Workgroup dimensions `[x, y, z]`.
    pub workgroup_size: [u32; 3],
    /// Complete WGSL source text.
    pub source: String,
    /// Exact byte length of `source`.
    pub source_bytes: usize,
}

/// Structural WGSL validation errors.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WgslValidationError {
    /// Missing `@compute` stage annotation.
    #[error("WGSL shader '{0}' is missing @compute annotation")]
    MissingComputeStage(String),
    /// Missing `@workgroup_size(...)` attribute.
    #[error("WGSL shader '{0}' is missing valid @workgroup_size(...) attribute")]
    MissingWorkgroupSize(String),
    /// Missing expected `fn <entry_point>` declaration.
    #[error("WGSL shader '{0}' does not declare expected entry point fn {0}")]
    MissingEntryPoint(String),
    /// Unbalanced braces, parentheses, or brackets.
    #[error("WGSL shader '{0}' has unbalanced delimiter: {1}")]
    UnbalancedDelimiters(String, String),
    /// Missing or duplicate `@group(g) @binding(b)` declarations.
    #[error("WGSL shader '{0}' has invalid bindings: {1}")]
    InvalidBindings(String, String),
    /// Feature mismatch between emitted WGSL directives/builtins and requested profile.
    #[error("WGSL shader '{0}' violates feature profile: {1}")]
    FeatureProfileViolation(String, String),
}

/// Structured validation report produced by [`validate_wgsl_shader`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WgslValidationReport {
    /// Entry-point name validated.
    pub entry_point: String,
    /// Profile checked against.
    pub profile_label: String,
    /// True when all structural checks passed.
    pub valid: bool,
    /// Number of unique `(@group, @binding)` pairs declared.
    pub binding_count: usize,
    /// Whether `enable f16;` is declared.
    pub enables_f16: bool,
    /// Whether `enable subgroups;` is declared.
    pub enables_subgroups: bool,
    /// Parsed workgroup size token (e.g. `"128, 1, 1"`).
    pub workgroup_size_expr: String,
    /// Source byte length.
    pub source_bytes: usize,
}

/// Build the WGSL source string for a single kernel under `profile`.
pub fn generate_wgsl_kernel(id: WgslKernelId, profile: WgslFeatureProfile) -> WgslKernelArtifact {
    let source = match id {
        WgslKernelId::EmbedLookupQ4_0 => wgsl_embed_lookup_q4_0(profile),
        WgslKernelId::RmsnormF32 => wgsl_rmsnorm_f32(profile),
        WgslKernelId::FusedQkvMatvecQ8_0 => wgsl_fused_qkv_matvec_q8_0(profile),
        WgslKernelId::MatvecMxfp4 => wgsl_matvec_mxfp4(profile),
        WgslKernelId::Gemma3QkvPrepRopeKvWriteF16 => {
            wgsl_gemma3_qkv_prep_rope_kv_write_f16(profile)
        }
        WgslKernelId::FlashAttnDecodeF16 => wgsl_flash_attn_decode_f16(profile),
        WgslKernelId::FusedGateUpGegluQ8_0 => wgsl_fused_gate_up_geglu_q8_0(profile),
        WgslKernelId::LmheadQ4_0PartialArgmax => wgsl_lmhead_q4_0_partial_argmax(profile),
        WgslKernelId::ArgmaxReduceFinal => wgsl_argmax_reduce_final(profile),
    };
    let source_bytes = source.len();
    WgslKernelArtifact {
        id,
        entry_point: id.entry_point().to_string(),
        summary: id.summary().to_string(),
        profile,
        workgroup_size: id.workgroup_size(),
        source,
        source_bytes,
    }
}

/// Generate all 9 FunctionGemma-270M WGSL kernels for `profile`.
pub fn generate_all_wgsl_kernels(profile: WgslFeatureProfile) -> Vec<WgslKernelArtifact> {
    WgslKernelId::ALL
        .iter()
        .map(|&id| generate_wgsl_kernel(id, profile))
        .collect()
}

/// Structurally validate a WGSL compute shader against its expected entry point and feature profile.
pub fn validate_wgsl_shader(
    artifact: &WgslKernelArtifact,
) -> Result<WgslValidationReport, WgslValidationError> {
    validate_wgsl_source(&artifact.entry_point, artifact.profile, &artifact.source)
}

/// Structurally validate raw WGSL compute shader source text against `entry_point` and `profile`.
pub fn validate_wgsl_source(
    entry_point: &str,
    profile: WgslFeatureProfile,
    source: &str,
) -> Result<WgslValidationReport, WgslValidationError> {
    let name = entry_point.to_string();
    let stripped = strip_wgsl_comments(source);

    if !stripped.contains("@compute") {
        return Err(WgslValidationError::MissingComputeStage(name));
    }

    let wg_expr = extract_workgroup_size(&stripped)
        .ok_or_else(|| WgslValidationError::MissingWorkgroupSize(name.clone()))?;
    let dims: Vec<u32> = wg_expr
        .split(',')
        .map(|tok| tok.trim().trim_end_matches('u').parse::<u32>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| WgslValidationError::MissingWorkgroupSize(name.clone()))?;
    if dims.is_empty() || dims.len() > 3 || dims.contains(&0) {
        return Err(WgslValidationError::MissingWorkgroupSize(name));
    }

    let expected_fn = format!("fn {name}(");
    if !stripped.contains(&expected_fn) {
        return Err(WgslValidationError::MissingEntryPoint(name));
    }

    check_balanced_delimiters(&name, &stripped)?;
    let bindings = extract_group_bindings(&name, &stripped)?;
    if bindings.is_empty() {
        return Err(WgslValidationError::InvalidBindings(
            name,
            "no @group/@binding declarations found".to_string(),
        ));
    }

    let enables_f16 = stripped.contains("enable f16;");
    let enables_subgroups = stripped.contains("enable subgroups;");
    let uses_subgroup_add = stripped.contains("subgroupAdd(");
    let uses_dot4i8 = stripped.contains("dot4I8Packed(");

    if enables_f16 && !profile.shader_f16 {
        return Err(WgslValidationError::FeatureProfileViolation(
            name,
            "emitted 'enable f16;' when shader_f16=false".to_string(),
        ));
    }
    if (enables_subgroups || uses_subgroup_add) && !profile.subgroups {
        return Err(WgslValidationError::FeatureProfileViolation(
            name,
            "used subgroup primitives when subgroups=false".to_string(),
        ));
    }
    if uses_dot4i8 && !profile.packed_4x8_dot {
        return Err(WgslValidationError::FeatureProfileViolation(
            name,
            "used dot4I8Packed when packed_4x8_dot=false".to_string(),
        ));
    }

    Ok(WgslValidationReport {
        entry_point: name,
        profile_label: profile.label().to_string(),
        valid: true,
        binding_count: bindings.len(),
        enables_f16,
        enables_subgroups,
        workgroup_size_expr: wg_expr,
        source_bytes: source.len(),
    })
}

fn strip_wgsl_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    while i < bytes.len() {
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                block_depth += 1;
                i += 2;
            } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            block_depth = 1;
            i += 2;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn extract_workgroup_size(src: &str) -> Option<String> {
    let idx = src.find("@workgroup_size(")?;
    let rest = &src[idx + "@workgroup_size(".len()..];
    let end = rest.find(')')?;
    Some(rest[..end].trim().to_string())
}

fn check_balanced_delimiters(name: &str, src: &str) -> Result<(), WgslValidationError> {
    let mut stack: Vec<char> = Vec::new();
    for ch in src.chars() {
        match ch {
            '{' | '(' | '[' => stack.push(ch),
            '}' if stack.pop() != Some('{') => {
                return Err(WgslValidationError::UnbalancedDelimiters(
                    name.to_string(),
                    "unexpected '}'".to_string(),
                ));
            }
            ')' if stack.pop() != Some('(') => {
                return Err(WgslValidationError::UnbalancedDelimiters(
                    name.to_string(),
                    "unexpected ')'".to_string(),
                ));
            }
            ']' if stack.pop() != Some('[') => {
                return Err(WgslValidationError::UnbalancedDelimiters(
                    name.to_string(),
                    "unexpected ']'".to_string(),
                ));
            }
            _ => {}
        }
    }
    if let Some(unclosed) = stack.pop() {
        return Err(WgslValidationError::UnbalancedDelimiters(
            name.to_string(),
            format!("unclosed '{unclosed}'"),
        ));
    }
    Ok(())
}

fn extract_group_bindings(
    name: &str,
    src: &str,
) -> Result<BTreeSet<(u32, u32)>, WgslValidationError> {
    let mut seen = BTreeSet::new();
    let mut cursor = src;
    while let Some(g_idx) = cursor.find("@group(") {
        let after_g = &cursor[g_idx + "@group(".len()..];
        let Some(g_end) = after_g.find(')') else {
            return Err(WgslValidationError::InvalidBindings(
                name.to_string(),
                "unterminated @group(".to_string(),
            ));
        };
        let group: u32 = after_g[..g_end].trim().parse().map_err(|_| {
            WgslValidationError::InvalidBindings(
                name.to_string(),
                "non-integer @group index".to_string(),
            )
        })?;
        let rest = &after_g[g_end + 1..];
        let trimmed = rest.trim_start();
        let Some(after_b_prefix) = trimmed.strip_prefix("@binding(") else {
            return Err(WgslValidationError::InvalidBindings(
                name.to_string(),
                format!("@group({group}) not immediately followed by @binding(...)"),
            ));
        };
        let Some(b_end) = after_b_prefix.find(')') else {
            return Err(WgslValidationError::InvalidBindings(
                name.to_string(),
                "unterminated @binding(".to_string(),
            ));
        };
        let binding: u32 = after_b_prefix[..b_end].trim().parse().map_err(|_| {
            WgslValidationError::InvalidBindings(
                name.to_string(),
                "non-integer @binding index".to_string(),
            )
        })?;
        if !seen.insert((group, binding)) {
            return Err(WgslValidationError::InvalidBindings(
                name.to_string(),
                format!("duplicate @group({group}) @binding({binding})"),
            ));
        }
        cursor = &after_b_prefix[b_end + 1..];
    }
    Ok(seen)
}

fn feature_header(profile: WgslFeatureProfile, wants_f16: bool, wants_subgroups: bool) -> String {
    let mut out = String::new();
    if wants_f16 && profile.shader_f16 {
        out.push_str("enable f16;\n");
    }
    if wants_subgroups && profile.subgroups {
        out.push_str("enable subgroups;\n");
    }
    out
}

// ---------------------------------------------------------------------------
// 1. embed_lookup_q4_0
// ---------------------------------------------------------------------------

fn wgsl_embed_lookup_q4_0(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, false);
    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 1/9: embed_lookup_q4_0
// Split-SOA Q4_0 row lookup from 45 MiB shard (buf_emb_lo or buf_emb_hi) scaled by sqrt(640.0).
struct EmbedParams {{
    local_row: u32,
    n_embd: u32,
    blocks_per_row: u32,
    embed_scale: f32,
}};

@group(0) @binding(0) var<storage, read> emb_qs: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> emb_scales_f16x2: array<u32>;
@group(0) @binding(2) var<storage, read_write> out_x: array<f32>;
@group(0) @binding(3) var<uniform> params: EmbedParams;

fn load_f16_scale(block_idx: u32) -> f32 {{
    let packed = emb_scales_f16x2[block_idx >> 1u];
    let pair = unpack2x16float(packed);
    return select(pair.x, pair.y, (block_idx & 1u) != 0u);
}}

@compute @workgroup_size(128, 1, 1)
fn embed_lookup_q4_0(@builtin(global_invocation_id) gid: vec3<u32>) {{
    let idx = gid.x;
    if (idx >= params.n_embd) {{
        return;
    }}
    let b = idx >> 5u;
    let lane = idx & 31u;
    let block_idx = params.local_row * params.blocks_per_row + b;
    let scale = load_f16_scale(block_idx) * params.embed_scale;
    let qv = emb_qs[block_idx];
    let byte_idx = lane & 15u;
    let word = qv[byte_idx >> 2u];
    let byte_val = (word >> ((byte_idx & 3u) * 8u)) & 0xffu;
    let nib = select(byte_val & 0x0fu, byte_val >> 4u, lane >= 16u);
    out_x[idx] = (f32(i32(nib) - 8)) * scale;
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 2. rmsnorm_f32
// ---------------------------------------------------------------------------

fn wgsl_rmsnorm_f32(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, true);
    let reduce_block = if profile.subgroups {
        r#"    let sg_sum = subgroupAdd(partial);
    if (lid % 32u == 0u) {
        smem_red[lid / 32u] = sg_sum;
    }
    workgroupBarrier();
    if (lid == 0u) {
        var total = 0.0;
        for (var i = 0u; i < 4u; i = i + 1u) {
            total = total + smem_red[i];
        }
        smem_red[0] = inverseSqrt(total / f32(params.dim) + params.eps);
    }
    workgroupBarrier();"#
    } else {
        r#"    smem_red[lid] = partial;
    workgroupBarrier();
    for (var stride = 64u; stride > 0u; stride = stride >> 1u) {
        if (lid < stride) {
            smem_red[lid] = smem_red[lid] + smem_red[lid + stride];
        }
        workgroupBarrier();
    }
    if (lid == 0u) {
        smem_red[0] = inverseSqrt(smem_red[0] / f32(params.dim) + params.eps);
    }
    workgroupBarrier();"#
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 2/9: rmsnorm_f32
// GGUF Gemma 3 RMSNorm weights already include +1.0 offset; supports fused residual add.
struct RmsNormParams {{
    dim: u32,
    weight_offset: u32,
    eps: f32,
    add_residual: u32,
}};

@group(0) @binding(0) var<storage, read> x_in: array<f32>;
@group(0) @binding(1) var<storage, read> norms: array<f32>;
@group(0) @binding(2) var<storage, read_write> x_out: array<f32>;
@group(0) @binding(3) var<uniform> params: RmsNormParams;

var<workgroup> smem_red: array<f32, 128>;

@compute @workgroup_size(128, 1, 1)
fn rmsnorm_f32(@builtin(local_invocation_id) local_id: vec3<u32>) {{
    let lid = local_id.x;
    var partial = 0.0;
    for (var i = lid; i < params.dim; i = i + 128u) {{
        let v = x_in[i];
        partial = fma(v, v, partial);
    }}
{reduce_block}
    let inv_rms = smem_red[0];
    for (var i = lid; i < params.dim; i = i + 128u) {{
        let normed = x_in[i] * inv_rms * norms[params.weight_offset + i];
        if (params.add_residual != 0u) {{
            x_out[i] = x_out[i] + normed;
        }} else {{
            x_out[i] = normed;
        }}
    }}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 3. fused_qkv_matvec_q8_0
// ---------------------------------------------------------------------------

fn wgsl_fused_qkv_matvec_q8_0(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, true);
    let inner_body = if profile.subgroups && profile.packed_4x8_dot {
        r#"    // Fast path: Q8_0 quantized activation + dot4I8Packed + subgroupAdd reduction.
    let row = wg_id.x * 4u + (lid / 32u);
    let lane = lid & 31u;
    let n_blocks = params.in_cols >> 5u;
    var acc = 0.0;
    if (row < params.out_rows) {
        for (var b = lane; b < n_blocks; b = b + 32u) {
            let blk = params.weight_block_offset + row * n_blocks + b;
            let d_w = load_f16_scale(blk);
            let d_x = x_block_scales[b];
            let q0 = w_quants[blk * 2u];
            let q1 = w_quants[blk * 2u + 1u];
            let x0 = x_q8_smem[b * 2u];
            let x1 = x_q8_smem[b * 2u + 1u];
            let idot = dot4I8Packed(q0.x, x0.x) + dot4I8Packed(q0.y, x0.y)
                     + dot4I8Packed(q0.z, x0.z) + dot4I8Packed(q0.w, x0.w)
                     + dot4I8Packed(q1.x, x1.x) + dot4I8Packed(q1.y, x1.y)
                     + dot4I8Packed(q1.z, x1.z) + dot4I8Packed(q1.w, x1.w);
            acc = fma(d_w * d_x, f32(idot), acc);
        }
    }
    let row_sum = subgroupAdd(acc);
    if (lane == 0u && row < params.out_rows) {
        out_qkv[params.out_offset + row] = row_sum;
    }"#
    } else {
        r#"    // Universal path: unpack4xI8 + f32 FMA + 32-lane workgroup tree reduction.
    let row_in_wg = lid >> 5u;
    let lane = lid & 31u;
    let row = wg_id.x * 4u + row_in_wg;
    let n_blocks = params.in_cols >> 5u;
    var acc = 0.0;
    if (row < params.out_rows) {
        for (var b = lane; b < n_blocks; b = b + 32u) {
            let blk = params.weight_block_offset + row * n_blocks + b;
            let d_w = load_f16_scale(blk);
            let q0 = w_quants[blk * 2u];
            let q1 = w_quants[blk * 2u + 1u];
            let base = b * 32u;
            var bsum = 0.0;
            for (var k = 0u; k < 4u; k = k + 1u) {
                let w4a = unpack_i8x4(q0[k]);
                let x4a = vec4<f32>(x_smem[base + k * 4u], x_smem[base + k * 4u + 1u], x_smem[base + k * 4u + 2u], x_smem[base + k * 4u + 3u]);
                bsum = bsum + dot(w4a, x4a);
                let w4b = unpack_i8x4(q1[k]);
                let x4b = vec4<f32>(x_smem[base + 16u + k * 4u], x_smem[base + 16u + k * 4u + 1u], x_smem[base + 16u + k * 4u + 2u], x_smem[base + 16u + k * 4u + 3u]);
                bsum = bsum + dot(w4b, x4b);
            }
            acc = fma(d_w, bsum, acc);
        }
    }
    red_smem[lid] = acc;
    workgroupBarrier();
    for (var s = 16u; s > 0u; s = s >> 1u) {
        if (lane < s) {
            red_smem[lid] = red_smem[lid] + red_smem[lid + s];
        }
        workgroupBarrier();
    }
    if (lane == 0u && row < params.out_rows) {
        out_qkv[params.out_offset + row] = red_smem[lid];
    }"#
    };

    let extra_smem = if profile.subgroups && profile.packed_4x8_dot {
        r#"var<workgroup> x_q8_smem: array<vec4<u32>, 40>;
var<workgroup> x_block_scales: array<f32, 20>;

fn quantize_x_block_to_smem(b: u32) {
    let base = b * 32u;
    var amax = 0.0;
    for (var i = 0u; i < 32u; i = i + 1u) {
        amax = max(amax, abs(x_smem[base + i]));
    }
    let scale = amax / 127.0;
    let inv = select(0.0, 127.0 / amax, amax > 0.0);
    x_block_scales[b] = scale;
    var words0 = vec4<u32>(0u);
    var words1 = vec4<u32>(0u);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let a0 = u32(i32(round(clamp(x_smem[base + k * 4u] * inv, -127.0, 127.0))) & 0xff);
        let a1 = u32(i32(round(clamp(x_smem[base + k * 4u + 1u] * inv, -127.0, 127.0))) & 0xff);
        let a2 = u32(i32(round(clamp(x_smem[base + k * 4u + 2u] * inv, -127.0, 127.0))) & 0xff);
        let a3 = u32(i32(round(clamp(x_smem[base + k * 4u + 3u] * inv, -127.0, 127.0))) & 0xff);
        words0[k] = a0 | (a1 << 8u) | (a2 << 16u) | (a3 << 24u);
        let b0 = u32(i32(round(clamp(x_smem[base + 16u + k * 4u] * inv, -127.0, 127.0))) & 0xff);
        let b1 = u32(i32(round(clamp(x_smem[base + 16u + k * 4u + 1u] * inv, -127.0, 127.0))) & 0xff);
        let b2 = u32(i32(round(clamp(x_smem[base + 16u + k * 4u + 2u] * inv, -127.0, 127.0))) & 0xff);
        let b3 = u32(i32(round(clamp(x_smem[base + 16u + k * 4u + 3u] * inv, -127.0, 127.0))) & 0xff);
        words1[k] = b0 | (b1 << 8u) | (b2 << 16u) | (b3 << 24u);
    }
    x_q8_smem[b * 2u] = words0;
    x_q8_smem[b * 2u + 1u] = words1;
}"#
    } else {
        r#"var<workgroup> red_smem: array<f32, 128>;

fn unpack_i8x4(w: u32) -> vec4<f32> {
    let b0 = bitcast<i32>(w << 24u) >> 24;
    let b1 = bitcast<i32>(w << 16u) >> 24;
    let b2 = bitcast<i32>(w << 8u) >> 24;
    let b3 = bitcast<i32>(w) >> 24;
    return vec4<f32>(f32(b0), f32(b1), f32(b2), f32(b3));
}"#
    };

    let quant_call = if profile.subgroups && profile.packed_4x8_dot {
        r#"    if (lid < (params.in_cols >> 5u)) {
        quantize_x_block_to_smem(lid);
    }
    workgroupBarrier();"#
    } else {
        ""
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 3/9: fused_qkv_matvec_q8_0
// Fused Q+K+V (1536x640) projection reading Split-SOA Q8_0 weights (<=51 MiB slab).
struct MatvecQ8Params {{
    out_rows: u32,
    in_cols: u32,
    weight_block_offset: u32,
    out_offset: u32,
}};

@group(0) @binding(0) var<storage, read> w_quants: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> w_scales_f16x2: array<u32>;
@group(0) @binding(2) var<storage, read> x_in: array<f32>;
@group(0) @binding(3) var<storage, read_write> out_qkv: array<f32>;
@group(0) @binding(4) var<uniform> params: MatvecQ8Params;

var<workgroup> x_smem: array<f32, 640>;
{extra_smem}

fn load_f16_scale(block_idx: u32) -> f32 {{
    let pair = unpack2x16float(w_scales_f16x2[block_idx >> 1u]);
    return select(pair.x, pair.y, (block_idx & 1u) != 0u);
}}

@compute @workgroup_size(128, 1, 1)
fn fused_qkv_matvec_q8_0(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let lid = local_id.x;
    for (var i = lid; i < params.in_cols; i = i + 128u) {{
        x_smem[i] = x_in[i];
    }}
    workgroupBarrier();
{quant_call}
{inner_body}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 4. matvec_mxfp4
// ---------------------------------------------------------------------------

fn wgsl_matvec_mxfp4(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, true);
    let reduce_code = if profile.subgroups {
        r#"    let row_sum = subgroupAdd(acc);
    if (lane == 0u && row < params.out_rows) {
        out_y[params.out_offset + row] = row_sum;
    }"#
    } else {
        r#"    red_smem[lid] = acc;
    workgroupBarrier();
    for (var s = 16u; s > 0u; s = s >> 1u) {
        if (lane < s) {
            red_smem[lid] = red_smem[lid] + red_smem[lid + s];
        }
        workgroupBarrier();
    }
    if (lane == 0u && row < params.out_rows) {
        out_y[params.out_offset + row] = red_smem[lid];
    }"#
    };
    let red_decl = if profile.subgroups {
        ""
    } else {
        "var<workgroup> red_smem: array<f32, 128>;\n"
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 4/9: matvec_mxfp4
// OCP MXFP4 (GGUF ID 39): Split-SOA 16B E2M1 nibbles (vec4<u32>) + 1B E8M0 scale packed 4/u32.
struct MatvecMxfp4Params {{
    out_rows: u32,
    in_cols: u32,
    weight_block_offset: u32,
    out_offset: u32,
}};

const KVALUES_MXFP4_X2 = array<f32, 16>(
    0.0, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0,
    0.0, -1.0, -2.0, -3.0, -4.0, -6.0, -8.0, -12.0
);

@group(0) @binding(0) var<storage, read> w_nibbles: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> w_scales_e8m0_u32: array<u32>;
@group(0) @binding(2) var<storage, read> x_in: array<f32>;
@group(0) @binding(3) var<storage, read_write> out_y: array<f32>;
@group(0) @binding(4) var<uniform> params: MatvecMxfp4Params;

{red_decl}
fn wgsl_e8m0_to_f32_half(x: u32) -> f32 {{
    if (x == 255u) {{
        return 0.0;
    }}
    let bits = select((x - 1u) << 23u, 0x00200000u << x, x < 2u);
    return bitcast<f32>(bits);
}}

fn load_e8m0_scale_half(block_idx: u32) -> f32 {{
    let word = w_scales_e8m0_u32[block_idx >> 2u];
    let e = (word >> ((block_idx & 3u) * 8u)) & 0xffu;
    return wgsl_e8m0_to_f32_half(e);
}}

@compute @workgroup_size(128, 1, 1)
fn matvec_mxfp4(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let lid = local_id.x;
    let row_in_wg = lid >> 5u;
    let lane = lid & 31u;
    let row = wg_id.x * 4u + row_in_wg;
    let n_blocks = params.in_cols >> 5u;
    var acc = 0.0;
    if (row < params.out_rows) {{
        for (var b = lane; b < n_blocks; b = b + 32u) {{
            let blk = params.weight_block_offset + row * n_blocks + b;
            let d_half = load_e8m0_scale_half(blk);
            let qv = w_nibbles[blk];
            let base = b * 32u;
            var bsum = 0.0;
            for (var w_i = 0u; w_i < 4u; w_i = w_i + 1u) {{
                let word = qv[w_i];
                for (var j = 0u; j < 4u; j = j + 1u) {{
                    let byte_val = (word >> (j * 8u)) & 0xffu;
                    let idx = w_i * 4u + j;
                    let w_lo = KVALUES_MXFP4_X2[byte_val & 0x0fu];
                    let w_hi = KVALUES_MXFP4_X2[byte_val >> 4u];
                    bsum = fma(w_lo, x_in[base + idx], fma(w_hi, x_in[base + 16u + idx], bsum));
                }}
            }}
            acc = fma(d_half, bsum, acc);
        }}
    }}
{reduce_code}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 5. gemma3_qkv_prep_rope_kv_write_f16
// ---------------------------------------------------------------------------

fn wgsl_gemma3_qkv_prep_rope_kv_write_f16(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, true, false);
    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 5/9: gemma3_qkv_prep_rope_kv_write_f16
// Per-head Q/K RMSNorm (head_dim=256), dual-theta NeoX RoPE (10k local / 1M global), F16 KV ring write.
struct QkvPrepParams {{
    pos: u32,
    head_dim: u32,
    n_heads_q: u32,
    kv_slot: u32,
    kv_layer_stride_u32: u32,
    q_norm_offset: u32,
    k_norm_offset: u32,
    rope_theta: f32,
    eps: f32,
}};

@group(0) @binding(0) var<storage, read_write> qkv_buf: array<f32>;
@group(0) @binding(1) var<storage, read> norms: array<f32>;
@group(0) @binding(2) var<storage, read_write> kv_cache_f16x2: array<u32>;
@group(0) @binding(3) var<uniform> params: QkvPrepParams;

var<workgroup> smem_sq: array<f32, 128>;

@compute @workgroup_size(128, 1, 1)
fn gemma3_qkv_prep_rope_kv_write_f16(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let head_idx = wg_id.x;
    let lid = local_id.x;
    let half_dim = params.head_dim >> 1u;
    let total_q = params.n_heads_q * params.head_dim;

    // Workgroups 0..n_heads_q process Q heads; n_heads_q processes K; n_heads_q+1 writes V.
    if (head_idx == params.n_heads_q + 1u) {{
        let v_base = total_q + params.head_dim;
        let kv_v_base = params.kv_layer_stride_u32 + params.kv_slot * half_dim;
        if (lid < half_dim) {{
            let v0 = qkv_buf[v_base + lid * 2u];
            let v1 = qkv_buf[v_base + lid * 2u + 1u];
            kv_cache_f16x2[kv_v_base + lid] = pack2x16float(vec2<f32>(v0, v1));
        }}
        return;
    }}

    let is_k = (head_idx == params.n_heads_q);
    let vec_base = select(head_idx * params.head_dim, total_q, is_k);
    let norm_off = select(params.q_norm_offset, params.k_norm_offset, is_k);

    var sq = 0.0;
    if (lid < half_dim) {{
        let a = qkv_buf[vec_base + lid];
        let b = qkv_buf[vec_base + half_dim + lid];
        sq = fma(a, a, b * b);
    }}
    smem_sq[lid] = sq;
    workgroupBarrier();
    for (var s = 64u; s > 0u; s = s >> 1u) {{
        if (lid < s) {{
            smem_sq[lid] = smem_sq[lid] + smem_sq[lid + s];
        }}
        workgroupBarrier();
    }}
    let inv_rms = inverseSqrt(smem_sq[0] / f32(params.head_dim) + params.eps);
    workgroupBarrier();

    if (lid < half_dim) {{
        let x0 = qkv_buf[vec_base + lid] * inv_rms * norms[norm_off + lid];
        let x1 = qkv_buf[vec_base + half_dim + lid] * inv_rms * norms[norm_off + half_dim + lid];
        let freq = pow(params.rope_theta, -2.0 * f32(lid) / f32(params.head_dim));
        let angle = f32(params.pos) * freq;
        let c = cos(angle);
        let s = sin(angle);
        let r0 = x0 * c - x1 * s;
        let r1 = x0 * s + x1 * c;
        qkv_buf[vec_base + lid] = r0;
        qkv_buf[vec_base + half_dim + lid] = r1;
        if (is_k) {{
            let kv_k_base = params.kv_slot * half_dim;
            kv_cache_f16x2[kv_k_base + lid] = pack2x16float(vec2<f32>(r0, r1));
        }}
    }}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 6. flash_attn_decode_f16
// ---------------------------------------------------------------------------

fn wgsl_flash_attn_decode_f16(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, true, true);
    let score_reduce = if profile.subgroups {
        r#"            let sg = subgroupAdd(dot_part);
            if (lid == 0u || lid == 32u) {
                red_smem[lid >> 5u] = sg;
            }
            workgroupBarrier();
            let score = (red_smem[0] + red_smem[1]) * params.attn_scale;"#
    } else {
        r#"            red_smem[lid] = dot_part;
            workgroupBarrier();
            for (var s = 32u; s > 0u; s = s >> 1u) {
                if (lid < s) {
                    red_smem[lid] = red_smem[lid] + red_smem[lid + s];
                }
                workgroupBarrier();
            }
            let score = red_smem[0] * params.attn_scale;"#
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 6/9: flash_attn_decode_f16
// MQA (4 query heads share 1 KV head, head_dim=256) online-softmax Flash Decode.
struct FlashAttnParams {{
    start_pos: u32,
    end_pos: u32,
    ring_cap: u32,
    head_dim: u32,
    kv_v_offset_u32: u32,
    attn_scale: f32,
}};

@group(0) @binding(0) var<storage, read> q_buf: array<f32>;
@group(0) @binding(1) var<storage, read> kv_cache_f16x2: array<u32>;
@group(0) @binding(2) var<storage, read_write> attn_out: array<f32>;
@group(0) @binding(3) var<uniform> params: FlashAttnParams;

var<workgroup> q_smem: array<f32, 256>;
var<workgroup> red_smem: array<f32, 64>;

@compute @workgroup_size(64, 1, 1)
fn flash_attn_decode_f16(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let head = wg_id.x;
    let lid = local_id.x;
    let half_dim = params.head_dim >> 1u;
    let q_base = head * params.head_dim;

    for (var i = lid; i < params.head_dim; i = i + 64u) {{
        q_smem[i] = q_buf[q_base + i];
    }}
    workgroupBarrier();

    var m_max = -1.0e30;
    var l_sum = 0.0;
    var acc0 = 0.0;
    var acc1 = 0.0;
    var acc2 = 0.0;
    var acc3 = 0.0;

    for (var t = params.start_pos; t < params.end_pos; t = t + 1u) {{
        let slot = t % params.ring_cap;
        let k_base = slot * half_dim;
        let v_base = params.kv_v_offset_u32 + slot * half_dim;
        let p0 = unpack2x16float(kv_cache_f16x2[k_base + lid]);
        let p1 = unpack2x16float(kv_cache_f16x2[k_base + lid + 64u]);
        let dot_part = fma(q_smem[lid], p0.x, fma(q_smem[half_dim + lid], p0.y,
                       fma(q_smem[lid + 64u], p1.x, q_smem[half_dim + lid + 64u] * p1.y)));
{score_reduce}
        let m_new = max(m_max, score);
        let alpha = exp(m_max - m_new);
        let beta = exp(score - m_new);
        l_sum = l_sum * alpha + beta;
        m_max = m_new;

        let vp0 = unpack2x16float(kv_cache_f16x2[v_base + lid * 2u]);
        let vp1 = unpack2x16float(kv_cache_f16x2[v_base + lid * 2u + 1u]);
        acc0 = fma(beta, vp0.x, acc0 * alpha);
        acc1 = fma(beta, vp0.y, acc1 * alpha);
        acc2 = fma(beta, vp1.x, acc2 * alpha);
        acc3 = fma(beta, vp1.y, acc3 * alpha);
        workgroupBarrier();
    }}

    let inv_l = select(0.0, 1.0 / l_sum, l_sum > 0.0);
    let out_base = head * params.head_dim + lid * 4u;
    attn_out[out_base] = acc0 * inv_l;
    attn_out[out_base + 1u] = acc1 * inv_l;
    attn_out[out_base + 2u] = acc2 * inv_l;
    attn_out[out_base + 3u] = acc3 * inv_l;
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 7. fused_gate_up_geglu_q8_0
// ---------------------------------------------------------------------------

fn wgsl_fused_gate_up_geglu_q8_0(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, true);
    let reduce_code = if profile.subgroups {
        r#"    let gate_val = subgroupAdd(acc_gate);
    let up_val = subgroupAdd(acc_up);
    if (lane == 0u && row < params.out_rows) {
        out_hidden[row] = gelu_tanh(gate_val) * up_val;
    }"#
    } else {
        r#"    red_gate[lid] = acc_gate;
    red_up[lid] = acc_up;
    workgroupBarrier();
    for (var s = 16u; s > 0u; s = s >> 1u) {
        if (lane < s) {
            red_gate[lid] = red_gate[lid] + red_gate[lid + s];
            red_up[lid] = red_up[lid] + red_up[lid + s];
        }
        workgroupBarrier();
    }
    if (lane == 0u && row < params.out_rows) {
        out_hidden[row] = gelu_tanh(red_gate[lid]) * red_up[lid];
    }"#
    };
    let red_decl = if profile.subgroups {
        ""
    } else {
        "var<workgroup> red_gate: array<f32, 128>;\nvar<workgroup> red_up: array<f32, 128>;\n"
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 7/9: fused_gate_up_geglu_q8_0
// Fused FFN gate + up (2048x640) Q8_0 projection with inline gelu_tanh(gate) * up.
struct GegluParams {{
    out_rows: u32,
    in_cols: u32,
    gate_block_offset: u32,
    up_block_offset: u32,
}};

@group(0) @binding(0) var<storage, read> w_quants: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> w_scales_f16x2: array<u32>;
@group(0) @binding(2) var<storage, read> x_in: array<f32>;
@group(0) @binding(3) var<storage, read_write> out_hidden: array<f32>;
@group(0) @binding(4) var<uniform> params: GegluParams;

var<workgroup> x_smem: array<f32, 640>;
{red_decl}
fn load_f16_scale(block_idx: u32) -> f32 {{
    let pair = unpack2x16float(w_scales_f16x2[block_idx >> 1u]);
    return select(pair.x, pair.y, (block_idx & 1u) != 0u);
}}

fn unpack_i8x4(w: u32) -> vec4<f32> {{
    let b0 = bitcast<i32>(w << 24u) >> 24;
    let b1 = bitcast<i32>(w << 16u) >> 24;
    let b2 = bitcast<i32>(w << 8u) >> 24;
    let b3 = bitcast<i32>(w) >> 24;
    return vec4<f32>(f32(b0), f32(b1), f32(b2), f32(b3));
}}

fn gelu_tanh(x: f32) -> f32 {{
    let c = 0.7978845608;
    return 0.5 * x * (1.0 + tanh(c * (x + 0.044715 * x * x * x)));
}}

@compute @workgroup_size(128, 1, 1)
fn fused_gate_up_geglu_q8_0(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let lid = local_id.x;
    for (var i = lid; i < params.in_cols; i = i + 128u) {{
        x_smem[i] = x_in[i];
    }}
    workgroupBarrier();

    let row = wg_id.x * 4u + (lid >> 5u);
    let lane = lid & 31u;
    let n_blocks = params.in_cols >> 5u;
    var acc_gate = 0.0;
    var acc_up = 0.0;

    if (row < params.out_rows) {{
        for (var b = lane; b < n_blocks; b = b + 32u) {{
            let g_blk = params.gate_block_offset + row * n_blocks + b;
            let u_blk = params.up_block_offset + row * n_blocks + b;
            let dg = load_f16_scale(g_blk);
            let du = load_f16_scale(u_blk);
            let g0 = w_quants[g_blk * 2u];
            let g1 = w_quants[g_blk * 2u + 1u];
            let u0 = w_quants[u_blk * 2u];
            let u1 = w_quants[u_blk * 2u + 1u];
            let base = b * 32u;
            var sg = 0.0;
            var su = 0.0;
            for (var k = 0u; k < 4u; k = k + 1u) {{
                let xa = vec4<f32>(x_smem[base + k * 4u], x_smem[base + k * 4u + 1u], x_smem[base + k * 4u + 2u], x_smem[base + k * 4u + 3u]);
                let xb = vec4<f32>(x_smem[base + 16u + k * 4u], x_smem[base + 16u + k * 4u + 1u], x_smem[base + 16u + k * 4u + 2u], x_smem[base + 16u + k * 4u + 3u]);
                sg = sg + dot(unpack_i8x4(g0[k]), xa) + dot(unpack_i8x4(g1[k]), xb);
                su = su + dot(unpack_i8x4(u0[k]), xa) + dot(unpack_i8x4(u1[k]), xb);
            }}
            acc_gate = fma(dg, sg, acc_gate);
            acc_up = fma(du, su, acc_up);
        }}
    }}
{reduce_code}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 8. lmhead_q4_0_partial_argmax
// ---------------------------------------------------------------------------

fn wgsl_lmhead_q4_0_partial_argmax(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, true);
    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 8/9: lmhead_q4_0_partial_argmax
// Dispatched twice (buf_emb_lo 0..131072 and buf_emb_hi 131072..262144); emits 512 partial pairs/shard.
struct LmHeadParams {{
    shard_rows: u32,
    row_id_base: u32,
    n_embd: u32,
    partial_out_offset: u32,
}};

struct ArgmaxPair {{
    token_id: u32,
    logit: f32,
}};

@group(0) @binding(0) var<storage, read> emb_qs: array<vec4<u32>>;
@group(0) @binding(1) var<storage, read> emb_scales_f16x2: array<u32>;
@group(0) @binding(2) var<storage, read> x_norm: array<f32>;
@group(0) @binding(3) var<storage, read_write> partials: array<ArgmaxPair>;
@group(0) @binding(4) var<uniform> params: LmHeadParams;

var<workgroup> x_smem: array<f32, 640>;
var<workgroup> best_val: array<f32, 128>;
var<workgroup> best_id: array<u32, 128>;

fn load_f16_scale(block_idx: u32) -> f32 {{
    let pair = unpack2x16float(emb_scales_f16x2[block_idx >> 1u]);
    return select(pair.x, pair.y, (block_idx & 1u) != 0u);
}}

@compute @workgroup_size(128, 1, 1)
fn lmhead_q4_0_partial_argmax(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let lid = local_id.x;
    for (var i = lid; i < params.n_embd; i = i + 128u) {{
        x_smem[i] = x_norm[i];
    }}
    workgroupBarrier();

    let n_blocks = params.n_embd >> 5u;
    let rows_per_wg = 256u;
    let wg_start = wg_id.x * rows_per_wg;
    var local_best = -1.0e30;
    var local_idx = 0u;

    for (var step = 0u; step < 2u; step = step + 1u) {{
        let local_row = wg_start + step * 128u + lid;
        if (local_row < params.shard_rows) {{
            var dot_acc = 0.0;
            for (var b = 0u; b < n_blocks; b = b + 1u) {{
                let blk = local_row * n_blocks + b;
                let scale = load_f16_scale(blk);
                let qv = emb_qs[blk];
                let base = b * 32u;
                var bsum = 0.0;
                for (var w_i = 0u; w_i < 4u; w_i = w_i + 1u) {{
                    let word = qv[w_i];
                    for (var j = 0u; j < 4u; j = j + 1u) {{
                        let byte_val = (word >> (j * 8u)) & 0xffu;
                        let idx = w_i * 4u + j;
                        let q_lo = f32(i32(byte_val & 0x0fu) - 8);
                        let q_hi = f32(i32(byte_val >> 4u) - 8);
                        bsum = fma(q_lo, x_smem[base + idx], fma(q_hi, x_smem[base + 16u + idx], bsum));
                    }}
                }}
                dot_acc = fma(scale, bsum, dot_acc);
            }}
            if (dot_acc > local_best) {{
                local_best = dot_acc;
                local_idx = params.row_id_base + local_row;
            }}
        }}
    }}

    best_val[lid] = local_best;
    best_id[lid] = local_idx;
    workgroupBarrier();
    for (var s = 64u; s > 0u; s = s >> 1u) {{
        if (lid < s && best_val[lid + s] > best_val[lid]) {{
            best_val[lid] = best_val[lid + s];
            best_id[lid] = best_id[lid + s];
        }}
        workgroupBarrier();
    }}
    if (lid == 0u) {{
        partials[params.partial_out_offset + wg_id.x] = ArgmaxPair(best_id[0], best_val[0]);
    }}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// 9. argmax_reduce_final
// ---------------------------------------------------------------------------

fn wgsl_argmax_reduce_final(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, false, false);
    format!(
        r#"{header}// Selfware FunctionGemma-270M WebGPU Kernel 9/9: argmax_reduce_final
// Reduces 1,024 partial (token_id, logit) pairs into a single 8-byte MAP_READ staging result.
struct ArgmaxFinalParams {{
    num_partials: u32,
}};

struct ArgmaxPair {{
    token_id: u32,
    logit: f32,
}};

@group(0) @binding(0) var<storage, read> partials: array<ArgmaxPair>;
@group(0) @binding(1) var<storage, read_write> final_out: array<ArgmaxPair>;
@group(0) @binding(2) var<uniform> params: ArgmaxFinalParams;

var<workgroup> best_val: array<f32, 256>;
var<workgroup> best_id: array<u32, 256>;

@compute @workgroup_size(256, 1, 1)
fn argmax_reduce_final(@builtin(local_invocation_id) local_id: vec3<u32>) {{
    let lid = local_id.x;
    var val = -1.0e30;
    var tid = 0u;
    for (var i = lid; i < params.num_partials; i = i + 256u) {{
        let p = partials[i];
        if (p.logit > val) {{
            val = p.logit;
            tid = p.token_id;
        }}
    }}
    best_val[lid] = val;
    best_id[lid] = tid;
    workgroupBarrier();
    for (var s = 128u; s > 0u; s = s >> 1u) {{
        if (lid < s && best_val[lid + s] > best_val[lid]) {{
            best_val[lid] = best_val[lid + s];
            best_id[lid] = best_id[lid + s];
        }}
        workgroupBarrier();
    }}
    if (lid == 0u) {{
        final_out[0] = ArgmaxPair(best_id[0], best_val[0]);
    }}
}}
"#
    )
}

// ---------------------------------------------------------------------------
// First-Class GSQ-RCO Q4_0 (`42 B / 64 elems`) KV Fallback WGSL Shaders
// ---------------------------------------------------------------------------

/// WebGPU WGSL compute shader identifiers for [`crate::split_soa::KvCachePrecision::GsqQ4_0`]
/// (`kv_code = 3`, `42 B / 64 elems` = `2 × 18 B` 64-pt FWHT `Q4_0` + `6 B` top-2 FP16 salient trailer).
///
/// Kept as a dedicated companion set so [`WgslKernelId::ALL`] preserves its exact 9-stage
/// pipeline contract while WebGPU runtimes can swap KV write + Flash Decode to `GsqQ4_0` at
/// long contexts (`up to 32,768` tokens within `< 51 MiB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WgslGsqRcoKernelId {
    /// Per-64-element top-2 FP16 salient outlier extraction + 64-pt Sylvester FWHT + `Q4_0` KV ring write.
    Gemma3KvWriteGsqRcoQ4_0,
    /// MQA `4:1` online-softmax Flash Attention decode over `42 B / 64 elems` `GSQ-RCO Q4_0` KV cache.
    FlashAttnDecodeGsqRcoQ4_0,
}

impl WgslGsqRcoKernelId {
    /// Both `GSQ-RCO Q4_0` KV fallback shaders in pipeline execution order.
    pub const ALL: [Self; 2] = [
        Self::Gemma3KvWriteGsqRcoQ4_0,
        Self::FlashAttnDecodeGsqRcoQ4_0,
    ];

    /// Exact WGSL `@compute` entry-point symbol name.
    pub const fn entry_point(self) -> &'static str {
        match self {
            Self::Gemma3KvWriteGsqRcoQ4_0 => "gemma3_kv_write_gsq_rco_q4_0",
            Self::FlashAttnDecodeGsqRcoQ4_0 => "flash_attn_decode_gsq_rco_q4_0",
        }
    }

    /// Short engineering description of this `GSQ-RCO Q4_0` shader stage.
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Gemma3KvWriteGsqRcoQ4_0 => {
                "Top-2 FP16 salient outlier extraction + 64-pt normalized Sylvester FWHT + Q4_0 KV ring write (42 B/64)"
            }
            Self::FlashAttnDecodeGsqRcoQ4_0 => {
                "MQA 4:1 online-softmax Flash Decode in Hadamard space + exact FP16 salient outlier delta accumulation"
            }
        }
    }

    /// Workgroup dimensions `[x, y, z]` declared by this shader.
    pub const fn workgroup_size(self) -> [u32; 3] {
        [64, 1, 1]
    }
}

/// Generated `GSQ-RCO Q4_0` WGSL shader artifact paired with its feature profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WgslGsqRcoKernelArtifact {
    /// Kernel identifier.
    pub id: WgslGsqRcoKernelId,
    /// Exact `@compute` entry-point name.
    pub entry_point: String,
    /// Human-readable summary.
    pub summary: String,
    /// Feature profile used to emit this WGSL module.
    pub profile: WgslFeatureProfile,
    /// Workgroup dimensions `[x, y, z]`.
    pub workgroup_size: [u32; 3],
    /// Complete WGSL source text.
    pub source: String,
    /// Exact byte length of `source`.
    pub source_bytes: usize,
}

/// Generate one `GSQ-RCO Q4_0` KV fallback WGSL shader for `profile`.
pub fn generate_gsq_rco_wgsl_kernel(
    id: WgslGsqRcoKernelId,
    profile: WgslFeatureProfile,
) -> WgslGsqRcoKernelArtifact {
    let source = match id {
        WgslGsqRcoKernelId::Gemma3KvWriteGsqRcoQ4_0 => wgsl_gemma3_kv_write_gsq_rco_q4_0(profile),
        WgslGsqRcoKernelId::FlashAttnDecodeGsqRcoQ4_0 => {
            wgsl_flash_attn_decode_gsq_rco_q4_0(profile)
        }
    };
    let source_bytes = source.len();
    WgslGsqRcoKernelArtifact {
        id,
        entry_point: id.entry_point().to_string(),
        summary: id.summary().to_string(),
        profile,
        workgroup_size: id.workgroup_size(),
        source,
        source_bytes,
    }
}

/// Generate both `GSQ-RCO Q4_0` KV fallback WGSL shaders for `profile`.
pub fn generate_all_gsq_rco_wgsl_kernels(
    profile: WgslFeatureProfile,
) -> Vec<WgslGsqRcoKernelArtifact> {
    WgslGsqRcoKernelId::ALL
        .iter()
        .map(|&id| generate_gsq_rco_wgsl_kernel(id, profile))
        .collect()
}

/// Structurally validate a `GSQ-RCO Q4_0` WGSL compute shader artifact.
pub fn validate_gsq_rco_wgsl_shader(
    artifact: &WgslGsqRcoKernelArtifact,
) -> Result<WgslValidationReport, WgslValidationError> {
    validate_wgsl_source(&artifact.entry_point, artifact.profile, &artifact.source)
}

fn wgsl_gemma3_kv_write_gsq_rco_q4_0(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, true, false);
    format!(
        r#"{header}// Selfware FunctionGemma-270M GSQ-RCO Q4_0 KV Fallback Shader 1/2: gemma3_kv_write_gsq_rco_q4_0
// Encodes each 64-element K/V group into 42 bytes (2x18B 64-pt FWHT Q4_0 blocks + 6B top-2 FP16 salient trailer)
// packed into u16 storage words (21 u16 words = 42 B per 64-element group).
struct GsqKvWriteParams {{
    kv_slot: u32,
    head_dim: u32,
    kv_v_offset_u16: u32,
    is_value: u32,
}};

@group(0) @binding(0) var<storage, read> kv_vec_in: array<f32>;
@group(0) @binding(1) var<storage, read_write> kv_gsq_u16: array<atomic<u32>>;
@group(0) @binding(2) var<uniform> params: GsqKvWriteParams;

var<workgroup> grp_smem: array<f32, 64>;
var<workgroup> sal_idx: array<u32, 2>;
var<workgroup> sal_f16_packed: u32;
var<workgroup> blk_inv_d: array<f32, 2>;
var<workgroup> blk_d_f16: array<u32, 2>;

fn write_u16_le(word_u16_idx: u32, val_u16: u32) {{
    let u32_idx = word_u16_idx >> 1u;
    let shift = (word_u16_idx & 1u) * 16u;
    let mask = ~(0xffffu << shift);
    atomicAnd(&kv_gsq_u16[u32_idx], mask);
    atomicOr(&kv_gsq_u16[u32_idx], (val_u16 & 0xffffu) << shift);
}}

@compute @workgroup_size(64, 1, 1)
fn gemma3_kv_write_gsq_rco_q4_0(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let g = wg_id.x;
    let lid = local_id.x;
    let base = g * 64u;
    grp_smem[lid] = kv_vec_in[base + lid];
    workgroupBarrier();

    if (lid == 0u) {{
        var i0 = 0u;
        var m0 = -1.0;
        var i1 = 1u;
        var m1 = -1.0;
        for (var i = 0u; i < 64u; i = i + 1u) {{
            let av = abs(grp_smem[i]);
            if (av > m0) {{
                m1 = m0;
                i1 = i0;
                m0 = av;
                i0 = i;
            }} else if (av > m1) {{
                m1 = av;
                i1 = i;
            }}
        }}
        if (i1 == i0) {{
            i1 = select(0u, 1u, i0 == 0u);
        }}
        let packed_s = pack2x16float(vec2<f32>(grp_smem[i0], grp_smem[i1]));
        let recon_s = unpack2x16float(packed_s);
        grp_smem[i0] = grp_smem[i0] - recon_s.x;
        grp_smem[i1] = grp_smem[i1] - recon_s.y;
        sal_idx[0] = i0;
        sal_idx[1] = i1;
        sal_f16_packed = packed_s;
    }}
    workgroupBarrier();

    // 6-stage in-place normalized 64-pt Sylvester FWHT (1/sqrt(64) = 0.125).
    for (var h = 1u; h < 64u; h = h << 1u) {{
        let blk = (lid / h) * (h * 2u);
        let off = lid % h;
        let is_lo = lid < 32u;
        let a_idx = select(0u, blk + off, is_lo);
        let b_idx = select(0u, blk + off + h, is_lo);
        let u = grp_smem[a_idx];
        let v = grp_smem[b_idx];
        workgroupBarrier();
        if (is_lo) {{
            grp_smem[a_idx] = u + v;
            grp_smem[b_idx] = u - v;
        }}
        workgroupBarrier();
    }}
    grp_smem[lid] = grp_smem[lid] * 0.125;
    workgroupBarrier();

    if (lid < 2u) {{
        let sub_base = lid * 32u;
        var amax = 0.0;
        var max_signed = 0.0;
        for (var j = 0u; j < 32u; j = j + 1u) {{
            let val = grp_smem[sub_base + j];
            if (abs(val) > amax) {{
                amax = abs(val);
                max_signed = val;
            }}
        }}
        let d = max_signed / -8.0;
        blk_inv_d[lid] = select(0.0, 1.0 / d, d != 0.0);
        blk_d_f16[lid] = pack2x16float(vec2<f32>(d, 0.0)) & 0xffffu;
    }}
    workgroupBarrier();

    let groups_per_token = params.head_dim >> 6u;
    let slot_u16_base = select(0u, params.kv_v_offset_u16, params.is_value != 0u)
        + (params.kv_slot * groups_per_token + g) * 21u;

    if (lid == 0u) {{
        write_u16_le(slot_u16_base, blk_d_f16[0]);
        write_u16_le(slot_u16_base + 9u, blk_d_f16[1]);
        write_u16_le(slot_u16_base + 18u, (sal_idx[0] & 0xffu) | ((sal_idx[1] & 0xffu) << 8u));
        write_u16_le(slot_u16_base + 19u, sal_f16_packed & 0xffffu);
        write_u16_le(slot_u16_base + 20u, (sal_f16_packed >> 16u) & 0xffffu);
    }}
    if (lid < 16u) {{
        let b_sub = lid >> 3u;
        let pair_j = (lid & 7u) * 2u;
        let s_base = b_sub * 32u;
        let inv = blk_inv_d[b_sub];
        let n0_lo = u32(clamp(i32(floor(grp_smem[s_base + pair_j] * inv + 8.5)), 0, 15));
        let n0_hi = u32(clamp(i32(floor(grp_smem[s_base + 16u + pair_j] * inv + 8.5)), 0, 15));
        let n1_lo = u32(clamp(i32(floor(grp_smem[s_base + pair_j + 1u] * inv + 8.5)), 0, 15));
        let n1_hi = u32(clamp(i32(floor(grp_smem[s_base + 16u + pair_j + 1u] * inv + 8.5)), 0, 15));
        let byte0 = n0_lo | (n0_hi << 4u);
        let byte1 = n1_lo | (n1_hi << 4u);
        let u16_off = select(1u, 10u, b_sub == 1u) + (lid & 7u);
        write_u16_le(slot_u16_base + u16_off, byte0 | (byte1 << 8u));
    }}
}}
"#
    )
}

fn wgsl_flash_attn_decode_gsq_rco_q4_0(profile: WgslFeatureProfile) -> String {
    let header = feature_header(profile, true, true);
    let score_reduce = if profile.subgroups {
        r#"        let sg = subgroupAdd(lane_dot);
        if (lid == 0u || lid == 32u) {
            red_smem[lid >> 5u] = sg;
        }
        workgroupBarrier();
        let score = (red_smem[0] + red_smem[1] + sal_k_dot) * params.attn_scale;"#
    } else {
        r#"        red_smem[lid] = lane_dot;
        workgroupBarrier();
        for (var s = 32u; s > 0u; s = s >> 1u) {
            if (lid < s) {
                red_smem[lid] = red_smem[lid] + red_smem[lid + s];
            }
            workgroupBarrier();
        }
        let score = (red_smem[0] + sal_k_dot) * params.attn_scale;"#
    };

    format!(
        r#"{header}// Selfware FunctionGemma-270M GSQ-RCO Q4_0 KV Fallback Shader 2/2: flash_attn_decode_gsq_rco_q4_0
// MQA 4:1 online-softmax Flash Decode over 42 B / 64-elem GSQ-RCO Q4_0 KV cache (up to 32,768 ctx < 51 MiB).
struct FlashAttnGsqParams {{
    start_pos: u32,
    end_pos: u32,
    ring_cap: u32,
    head_dim: u32,
    kv_v_offset_u16: u32,
    attn_scale: f32,
}};

@group(0) @binding(0) var<storage, read> q_buf: array<f32>;
@group(0) @binding(1) var<storage, read> kv_gsq_u32: array<u32>;
@group(0) @binding(2) var<storage, read_write> attn_out: array<f32>;
@group(0) @binding(3) var<uniform> params: FlashAttnGsqParams;

var<workgroup> q_raw_smem: array<f32, 256>;
var<workgroup> q_rot_smem: array<f32, 256>;
var<workgroup> v_sal_smem: array<f32, 256>;
var<workgroup> red_smem: array<f32, 64>;

fn read_u16_le(u16_idx: u32) -> u32 {{
    let w = kv_gsq_u32[u16_idx >> 1u];
    return (w >> ((u16_idx & 1u) * 16u)) & 0xffffu;
}}

fn read_f16_as_f32(u16_idx: u32) -> f32 {{
    return unpack2x16float(read_u16_le(u16_idx)).x;
}}

fn read_q4_elem(grp_u16_base: u32, elem_in_64: u32) -> f32 {{
    let sub_blk = elem_in_64 >> 5u;
    let lane32 = elem_in_64 & 31u;
    let d = read_f16_as_f32(grp_u16_base + sub_blk * 9u);
    let byte_idx = lane32 & 15u;
    let u16_word = read_u16_le(grp_u16_base + sub_blk * 9u + 1u + (byte_idx >> 1u));
    let byte_val = (u16_word >> ((byte_idx & 1u) * 8u)) & 0xffu;
    let nib = select(byte_val & 0x0fu, byte_val >> 4u, lane32 >= 16u);
    return f32(i32(nib) - 8) * d;
}}

@compute @workgroup_size(64, 1, 1)
fn flash_attn_decode_gsq_rco_q4_0(
    @builtin(workgroup_id) wg_id: vec3<u32>,
    @builtin(local_invocation_id) local_id: vec3<u32>,
) {{
    let head = wg_id.x;
    let lid = local_id.x;
    let q_base = head * params.head_dim;

    for (var g = 0u; g < 4u; g = g + 1u) {{
        let idx = g * 64u + lid;
        let v = q_buf[q_base + idx];
        q_raw_smem[idx] = v;
        q_rot_smem[idx] = v;
        v_sal_smem[idx] = 0.0;
    }}
    workgroupBarrier();

    // Rotate each 64-element Q group into Hadamard space once per token decode.
    for (var g = 0u; g < 4u; g = g + 1u) {{
        let g_base = g * 64u;
        for (var h = 1u; h < 64u; h = h << 1u) {{
            let blk = (lid / h) * (h * 2u);
            let off = lid % h;
            let is_lo = lid < 32u;
            let a_i = g_base + select(0u, blk + off, is_lo);
            let b_i = g_base + select(0u, blk + off + h, is_lo);
            let u = q_rot_smem[a_i];
            let v = q_rot_smem[b_i];
            workgroupBarrier();
            if (is_lo) {{
                q_rot_smem[a_i] = u + v;
                q_rot_smem[b_i] = u - v;
            }}
            workgroupBarrier();
        }}
        q_rot_smem[g_base + lid] = q_rot_smem[g_base + lid] * 0.125;
        workgroupBarrier();
    }}

    var m_max = -1.0e30;
    var l_sum = 0.0;
    var acc_rot0 = 0.0;
    var acc_rot1 = 0.0;
    var acc_rot2 = 0.0;
    var acc_rot3 = 0.0;

    for (var t = params.start_pos; t < params.end_pos; t = t + 1u) {{
        let slot = t % params.ring_cap;
        let k_slot_u16 = slot * 84u;
        var lane_dot = 0.0;
        for (var g = 0u; g < 4u; g = g + 1u) {{
            let k_grp = k_slot_u16 + g * 21u;
            lane_dot = fma(read_q4_elem(k_grp, lid), q_rot_smem[g * 64u + lid], lane_dot);
        }}
        var sal_k_dot = 0.0;
        for (var g = 0u; g < 4u; g = g + 1u) {{
            let k_grp = k_slot_u16 + g * 21u;
            let idx_pair = read_u16_le(k_grp + 18u);
            let i0 = g * 64u + (idx_pair & 63u);
            let i1 = g * 64u + ((idx_pair >> 8u) & 63u);
            let s0 = read_f16_as_f32(k_grp + 19u);
            let s1 = read_f16_as_f32(k_grp + 20u);
            sal_k_dot = fma(q_raw_smem[i0], s0, fma(q_raw_smem[i1], s1, sal_k_dot));
        }}
{score_reduce}
        let m_new = max(m_max, score);
        let alpha = exp(m_max - m_new);
        let beta = exp(score - m_new);
        l_sum = l_sum * alpha + beta;
        m_max = m_new;

        let v_slot_u16 = params.kv_v_offset_u16 + slot * 84u;
        acc_rot0 = fma(beta, read_q4_elem(v_slot_u16, lid), acc_rot0 * alpha);
        acc_rot1 = fma(beta, read_q4_elem(v_slot_u16 + 21u, lid), acc_rot1 * alpha);
        acc_rot2 = fma(beta, read_q4_elem(v_slot_u16 + 42u, lid), acc_rot2 * alpha);
        acc_rot3 = fma(beta, read_q4_elem(v_slot_u16 + 63u, lid), acc_rot3 * alpha);

        for (var g = 0u; g < 4u; g = g + 1u) {{
            v_sal_smem[g * 64u + lid] = v_sal_smem[g * 64u + lid] * alpha;
        }}
        workgroupBarrier();
        if (lid < 4u) {{
            let v_grp = v_slot_u16 + lid * 21u;
            let idx_pair = read_u16_le(v_grp + 18u);
            let i0 = lid * 64u + (idx_pair & 63u);
            let i1 = lid * 64u + ((idx_pair >> 8u) & 63u);
            v_sal_smem[i0] = v_sal_smem[i0] + beta * read_f16_as_f32(v_grp + 19u);
            v_sal_smem[i1] = v_sal_smem[i1] + beta * read_f16_as_f32(v_grp + 20u);
        }}
        workgroupBarrier();
    }}

    q_rot_smem[lid] = acc_rot0;
    q_rot_smem[64u + lid] = acc_rot1;
    q_rot_smem[128u + lid] = acc_rot2;
    q_rot_smem[192u + lid] = acc_rot3;
    workgroupBarrier();

    // Inverse 64-pt normalized Sylvester FWHT back to channel space + salient FP16 sum.
    let inv_l = select(0.0, 1.0 / l_sum, l_sum > 0.0);
    for (var g = 0u; g < 4u; g = g + 1u) {{
        let g_base = g * 64u;
        for (var h = 1u; h < 64u; h = h << 1u) {{
            let blk = (lid / h) * (h * 2u);
            let off = lid % h;
            let is_lo = lid < 32u;
            let a_i = g_base + select(0u, blk + off, is_lo);
            let b_i = g_base + select(0u, blk + off + h, is_lo);
            let u = q_rot_smem[a_i];
            let v = q_rot_smem[b_i];
            workgroupBarrier();
            if (is_lo) {{
                q_rot_smem[a_i] = u + v;
                q_rot_smem[b_i] = u - v;
            }}
            workgroupBarrier();
        }}
        let chan = g_base + lid;
        attn_out[q_base + chan] = (q_rot_smem[chan] * 0.125 + v_sal_smem[chan]) * inv_l;
        workgroupBarrier();
    }}
}}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_9_kernels_validate_across_all_3_feature_profiles() {
        let profiles = [
            WgslFeatureProfile::fast_path(),
            WgslFeatureProfile::f16_universal(),
            WgslFeatureProfile::universal_fallback(),
        ];
        for profile in profiles {
            let kernels = generate_all_wgsl_kernels(profile);
            assert_eq!(kernels.len(), 9);
            for kernel in &kernels {
                let report = validate_wgsl_shader(kernel).unwrap_or_else(|e| {
                    panic!("{} ({:?}) failed: {e}", kernel.entry_point, profile)
                });
                assert!(report.valid);
                assert!(report.binding_count >= 3);
                if !profile.subgroups {
                    assert!(!report.enables_subgroups);
                    assert!(!kernel.source.contains("subgroupAdd"));
                }
                if !profile.packed_4x8_dot {
                    assert!(!kernel.source.contains("dot4I8Packed"));
                }
                if !profile.shader_f16 {
                    assert!(!report.enables_f16);
                }
            }
        }
    }

    #[test]
    fn fast_path_enables_subgroups_and_dot4i8_in_fused_qkv() {
        let k = generate_wgsl_kernel(
            WgslKernelId::FusedQkvMatvecQ8_0,
            WgslFeatureProfile::fast_path(),
        );
        assert!(k.source.contains("enable subgroups;"));
        assert!(k.source.contains("dot4I8Packed("));
        assert!(k.source.contains("subgroupAdd("));
        let rep = validate_wgsl_shader(&k).expect("valid fast path");
        assert!(rep.enables_subgroups);
    }

    #[test]
    fn validator_rejects_broken_braces_and_feature_mismatch() {
        let mut broken = generate_wgsl_kernel(
            WgslKernelId::MatvecMxfp4,
            WgslFeatureProfile::universal_fallback(),
        );
        broken.source.push('}');
        assert!(matches!(
            validate_wgsl_shader(&broken),
            Err(WgslValidationError::UnbalancedDelimiters(_, _))
        ));

        let mut mismatch = generate_wgsl_kernel(
            WgslKernelId::FusedQkvMatvecQ8_0,
            WgslFeatureProfile::fast_path(),
        );
        mismatch.profile = WgslFeatureProfile::universal_fallback();
        assert!(matches!(
            validate_wgsl_shader(&mismatch),
            Err(WgslValidationError::FeatureProfileViolation(_, _))
        ));
    }

    #[test]
    fn gsq_rco_kv_wgsl_shaders_validate_across_all_3_feature_profiles() {
        for profile in [
            WgslFeatureProfile::fast_path(),
            WgslFeatureProfile::f16_universal(),
            WgslFeatureProfile::universal_fallback(),
        ] {
            let kernels = generate_all_gsq_rco_wgsl_kernels(profile);
            assert_eq!(kernels.len(), 2);
            for kernel in &kernels {
                let rep = validate_gsq_rco_wgsl_shader(kernel).unwrap_or_else(|e| {
                    panic!(
                        "GSQ-RCO WGSL {} ({:?}) failed validation: {e}",
                        kernel.entry_point, profile
                    )
                });
                assert!(rep.valid);
                assert!(rep.binding_count >= 3);
                if !profile.subgroups {
                    assert!(!rep.enables_subgroups);
                    assert!(!kernel.source.contains("subgroupAdd"));
                }
                if !profile.shader_f16 {
                    assert!(!rep.enables_f16);
                }
            }
        }
    }
}
