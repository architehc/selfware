//! Pure-Rust zero-dependency LoRA adapter loader and runtime delta executor
//! for shared-base multi-capsule FunctionGemma / Gemma 3 serving.
//!
//! Enables loading **one** read-only 4-bit base GGUF (`~150 MiB` shared across
//! all capsules and instances) alongside lightweight hot-swappable per-capsule
//! MLX LoRA adapters (`adapters.safetensors` + `adapter_config.json`, `~15 MiB`
//! F32 / `~7.2 MiB` F16 per `rank=16` capsule) with:
//! - Exact SHA-256 provenance binding over `adapters.safetensors` bytes
//! - Fail-closed structural validation (dimensions, finite weights, paired
//!   `lora_a`/`lora_b`, rank consistency, and valid adapter IDs)
//! - Exact matvec / batched-matmul delta math (`y += scale * B_t * (A_t * x)`)
//!   matching MLX's `[in_dim, rank]` / `[rank, out_dim]` layout
//! - Contiguous 16-byte-aligned F32 packed slab ready for single-buffer Apple
//!   Metal `MetalWeightRegion` upload (`AGENTS.md` Rules 3 & 4).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Maximum permitted safetensors JSON header length (`64 MiB`) to prevent
/// hostile or corrupt files from triggering unbounded allocations.
const MAX_SAFETENSORS_HEADER_BYTES: usize = 64 * 1024 * 1024;

/// Byte alignment for each matrix slice inside [`Gemma3LoraAdapter::packed_f32_bytes`]
/// so every `MetalWeightRegion` offset satisfies Apple Silicon 16-byte alignment.
const PACKED_SLICE_ALIGN_BYTES: usize = 16;

/// Architectural geometry required to validate a Gemma 3 LoRA adapter fail-closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gemma3LoraGeometry {
    /// Number of transformer layers (`block_count`).
    pub n_layers: usize,
    /// Model embedding dimension (`n_embd`).
    pub n_embd: usize,
    /// Attention query projection output dimension (`n_head * head_dim_k`).
    pub q_dim: usize,
    /// Attention K/V projection output dimension (`n_head_kv * head_dim_k`).
    pub kv_dim: usize,
    /// Attention output projection input dimension (`n_head * head_dim_v`).
    pub o_in_dim: usize,
    /// Feed-forward intermediate dimension (`n_ff`).
    pub n_ff: usize,
}

/// Public machine-readable metadata for one registered LoRA adapter, surfaced
/// via `/health`, `/v1/runtime/quant`, and execution attribution headers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoraAdapterSummary {
    /// Canonical adapter identifier (e.g. `"boot_hw"`, `"coding_agent_loop"`).
    pub adapter_id: String,
    /// Lowercase 64-hex SHA-256 digest of the exact `adapters.safetensors` bytes.
    pub sha256: String,
    /// LoRA rank (`r`).
    pub rank: usize,
    /// Effective LoRA scaling multiplier (`alpha / rank`, matching MLX `lora_parameters.scale`).
    pub scale: f32,
    /// Number of transformer layers covered by this adapter.
    pub num_layers: usize,
    /// Total number of LoRA weight tensors loaded (`lora_a` + `lora_b`).
    pub tensor_count: usize,
    /// Total scalar parameters across all loaded `lora_a` and `lora_b` tensors.
    pub param_count: usize,
    /// Total packed F32 weight bytes held in memory (`param_count * 4`, plus alignment padding).
    pub weight_bytes: usize,
}

/// One validated LoRA linear delta pair `(A_t, B_t)` for a single projection
/// `y = W_base * x + scale * B_t * (A_t * x)`.
///
/// MLX stores `lora_a` as `[in_dim, rank]` and `lora_b` as `[rank, out_dim]`.
/// At load time we transpose both matrices into row-major `[rank, in_dim]` and
/// `[out_dim, rank]` so both CPU dot-products and Metal `matvec_f32` / `matmul_mt_f32`
/// stream sequentially along the reduction axis.
#[derive(Debug, Clone)]
pub struct LoraLinearPair {
    /// Input feature dimension (`in_dim`).
    pub in_dim: usize,
    /// Output feature dimension (`out_dim`).
    pub out_dim: usize,
    /// Low-rank bottleneck dimension (`rank`).
    pub rank: usize,
    /// Effective scale factor (`scale = alpha / rank`).
    pub scale: f32,
    /// Transposed `A_t` stored row-major as `[rank, in_dim]`.
    pub a_t: Vec<f32>,
    /// Transposed `B_t` stored row-major as `[out_dim, rank]`.
    pub b_t: Vec<f32>,
    /// 16-byte-aligned byte offset of `a_t` inside [`Gemma3LoraAdapter::packed_f32_bytes`].
    pub a_byte_offset: usize,
    /// 16-byte-aligned byte offset of `b_t` inside [`Gemma3LoraAdapter::packed_f32_bytes`].
    pub b_byte_offset: usize,
}

impl LoraLinearPair {
    /// Accumulate `out += scale * B_t * (A_t * x)` for a single token vector.
    pub fn add_matvec(&self, x: &[f32], out: &mut [f32], tmp_rank: &mut [f32]) {
        debug_assert!(x.len() >= self.in_dim);
        debug_assert!(out.len() >= self.out_dim);
        debug_assert!(tmp_rank.len() >= self.rank);

        let x_slice = &x[..self.in_dim];
        for (r, slot) in tmp_rank.iter_mut().take(self.rank).enumerate() {
            let a_row = &self.a_t[r * self.in_dim..(r + 1) * self.in_dim];
            let mut acc = 0.0f32;
            for (av, xv) in a_row.iter().zip(x_slice.iter()) {
                acc += (*av) * (*xv);
            }
            *slot = acc;
        }

        let h = &tmp_rank[..self.rank];
        let s = self.scale;
        for (o, out_val) in out.iter_mut().take(self.out_dim).enumerate() {
            let b_row = &self.b_t[o * self.rank..(o + 1) * self.rank];
            let mut acc = 0.0f32;
            for (bv, hv) in b_row.iter().zip(h.iter()) {
                acc += (*bv) * (*hv);
            }
            *out_val += s * acc;
        }
    }

    /// Accumulate `out_batch[t] += scale * B_t * (A_t * x_batch[t])` across `batch_size` tokens.
    pub fn add_matmul_batch(
        &self,
        x_batch: &[f32],
        batch_size: usize,
        out_batch: &mut [f32],
        tmp_rank: &mut [f32],
    ) {
        for t in 0..batch_size {
            let x_t = &x_batch[t * self.in_dim..(t + 1) * self.in_dim];
            let out_t = &mut out_batch[t * self.out_dim..(t + 1) * self.out_dim];
            self.add_matvec(x_t, out_t, tmp_rank);
        }
    }
}

/// Optional LoRA delta pairs attached to all 7 linear projections of one Gemma 3 block.
#[derive(Debug, Clone, Default)]
pub struct Gemma3LayerLora {
    /// `self_attn.q_proj` (`n_embd -> q_dim`).
    pub attn_q: Option<LoraLinearPair>,
    /// `self_attn.k_proj` (`n_embd -> kv_dim`).
    pub attn_k: Option<LoraLinearPair>,
    /// `self_attn.v_proj` (`n_embd -> kv_dim`).
    pub attn_v: Option<LoraLinearPair>,
    /// `self_attn.o_proj` (`o_in_dim -> n_embd`).
    pub attn_o: Option<LoraLinearPair>,
    /// `mlp.gate_proj` (`n_embd -> n_ff`).
    pub ffn_gate: Option<LoraLinearPair>,
    /// `mlp.up_proj` (`n_embd -> n_ff`).
    pub ffn_up: Option<LoraLinearPair>,
    /// `mlp.down_proj` (`n_ff -> n_embd`).
    pub ffn_down: Option<LoraLinearPair>,
}

/// Complete, validated, immutable Gemma 3 LoRA adapter ready for zero-copy CPU
/// or single-buffer Apple Metal runtime hot-swap on top of a shared 4-bit base.
#[derive(Debug, Clone)]
pub struct Gemma3LoraAdapter {
    /// Canonical identifier registered on the engine/server.
    pub adapter_id: String,
    /// Source directory containing `adapters.safetensors` and `adapter_config.json`.
    pub adapter_dir: PathBuf,
    /// Lowercase hex SHA-256 of the exact `adapters.safetensors` bytes.
    pub sha256: String,
    /// Maximum LoRA rank across all loaded projections.
    pub rank: usize,
    /// Effective LoRA scaling multiplier (`lora_parameters.scale`).
    pub scale: f32,
    /// Total loaded tensor count (`2 * pair_count`).
    pub tensor_count: usize,
    /// Total scalar parameter count across all pairs.
    pub param_count: usize,
    /// Per-layer LoRA projections (`layers.len() == geometry.n_layers`).
    pub layers: Vec<Gemma3LayerLora>,
    /// Contiguous 16-byte-aligned F32 bytes holding every `a_t` and `b_t` matrix.
    pub packed_f32_bytes: Vec<u8>,
}

impl Gemma3LoraAdapter {
    /// Return machine-readable provenance summary for `/health` and `/v1/runtime/quant`.
    pub fn summary(&self) -> LoraAdapterSummary {
        LoraAdapterSummary {
            adapter_id: self.adapter_id.clone(),
            sha256: self.sha256.clone(),
            rank: self.rank,
            scale: self.scale,
            num_layers: self.layers.len(),
            tensor_count: self.tensor_count,
            param_count: self.param_count,
            weight_bytes: self.packed_f32_bytes.len(),
        }
    }

    /// Load and fail-closed validate an MLX LoRA adapter directory containing
    /// `adapter_config.json` and `adapters.safetensors`.
    pub fn load_mlx_dir(adapter_id: &str, dir: &Path, geom: Gemma3LoraGeometry) -> Result<Self> {
        let clean_id = validate_lora_adapter_id(adapter_id)?;
        let cfg_path = dir.join("adapter_config.json");
        let st_path = dir.join("adapters.safetensors");
        ensure!(
            cfg_path.is_file(),
            "LoRA adapter `{clean_id}` missing adapter_config.json at {}",
            cfg_path.display()
        );
        ensure!(
            st_path.is_file(),
            "LoRA adapter `{clean_id}` missing adapters.safetensors at {}",
            st_path.display()
        );

        let cfg_raw = fs::read_to_string(&cfg_path)
            .with_context(|| format!("failed reading {}", cfg_path.display()))?;
        let cfg: MlxAdapterConfig = serde_json::from_str(&cfg_raw)
            .with_context(|| format!("invalid JSON in {}", cfg_path.display()))?;
        if let Some(ft) = cfg.fine_tune_type.as_deref() {
            ensure!(
                ft.eq_ignore_ascii_case("lora"),
                "LoRA adapter `{clean_id}` has unsupported fine_tune_type `{ft}` (expected `lora`)"
            );
        }
        let cfg_rank = cfg.lora_parameters.rank;
        let scale = cfg.lora_parameters.scale;
        ensure!(
            cfg_rank > 0,
            "LoRA adapter `{clean_id}` has invalid rank {cfg_rank}"
        );
        ensure!(
            scale.is_finite() && scale > 0.0,
            "LoRA adapter `{clean_id}` has non-finite or non-positive scale {scale}"
        );

        let st_bytes =
            fs::read(&st_path).with_context(|| format!("failed reading {}", st_path.display()))?;
        let sha256 = hex_sha256(&st_bytes);
        let tensors = parse_safetensors_f32(&st_bytes)
            .with_context(|| format!("failed parsing safetensors {}", st_path.display()))?;
        ensure!(
            !tensors.is_empty(),
            "LoRA adapter `{clean_id}` safetensors contains zero tensors"
        );

        #[derive(Default)]
        struct RawPair {
            a: Option<(Vec<usize>, Vec<f32>)>,
            b: Option<(Vec<usize>, Vec<f32>)>,
        }

        let mut grouped: HashMap<(usize, Gemma3ProjKind), RawPair> = HashMap::new();
        for (name, (shape, data)) in tensors {
            let (layer_idx, proj_kind, side) = parse_gemma3_lora_tensor_name(&name)?;
            ensure!(
                layer_idx < geom.n_layers,
                "LoRA adapter `{clean_id}` tensor `{name}` layer {layer_idx} >= model n_layers {}",
                geom.n_layers
            );
            ensure!(
                shape.len() == 2,
                "LoRA adapter `{clean_id}` tensor `{name}` must be 2D, got shape {shape:?}"
            );
            for (idx, &v) in data.iter().enumerate() {
                ensure!(
                    v.is_finite(),
                    "LoRA adapter `{clean_id}` tensor `{name}` contains non-finite value at index {idx}"
                );
            }
            let entry = grouped.entry((layer_idx, proj_kind)).or_default();
            match side {
                LoraSide::A => {
                    ensure!(entry.a.is_none(), "duplicate lora_a tensor `{name}`");
                    entry.a = Some((shape, data));
                }
                LoraSide::B => {
                    ensure!(entry.b.is_none(), "duplicate lora_b tensor `{name}`");
                    entry.b = Some((shape, data));
                }
            }
        }

        let mut layers = vec![Gemma3LayerLora::default(); geom.n_layers];
        let mut packed_f32_bytes: Vec<u8> = Vec::new();
        let mut tensor_count = 0usize;
        let mut param_count = 0usize;
        let mut max_rank = 0usize;

        // Deterministic sort order by `(layer_idx, proj_kind)` for reproducible byte offsets.
        let mut keys: Vec<(usize, Gemma3ProjKind)> = grouped.keys().copied().collect();
        keys.sort();

        for (layer_idx, proj_kind) in keys {
            let raw = grouped
                .remove(&(layer_idx, proj_kind))
                .expect("key present");
            let (a_shape, a_data) = raw.a.ok_or_else(|| {
                anyhow!(
                    "LoRA adapter `{clean_id}` layer {layer_idx} {:?} missing lora_a partner",
                    proj_kind
                )
            })?;
            let (b_shape, b_data) = raw.b.ok_or_else(|| {
                anyhow!(
                    "LoRA adapter `{clean_id}` layer {layer_idx} {:?} missing lora_b partner",
                    proj_kind
                )
            })?;

            let (expected_in, expected_out) = proj_kind.dims(geom);
            // MLX layout: lora_a = [in_dim, rank], lora_b = [rank, out_dim].
            // Also support standard PEFT layout: lora_a = [rank, in_dim], lora_b = [out_dim, rank]
            // when unambiguously distinct from MLX layout.
            let (rank, a_t, b_t) = if a_shape[0] == expected_in
                && a_shape[1] == cfg_rank
                && b_shape[0] == cfg_rank
                && b_shape[1] == expected_out
            {
                let a_t = transpose_2d(&a_data, expected_in, cfg_rank);
                let b_t = transpose_2d(&b_data, cfg_rank, expected_out);
                (cfg_rank, a_t, b_t)
            } else if a_shape[0] == cfg_rank
                && a_shape[1] == expected_in
                && b_shape[0] == expected_out
                && b_shape[1] == cfg_rank
            {
                (cfg_rank, a_data, b_data)
            } else {
                bail!(
                    "LoRA adapter `{clean_id}` layer {layer_idx} {:?} shape mismatch: \
                     got lora_a={a_shape:?} lora_b={b_shape:?}, expected MLX [{expected_in}, {cfg_rank}]/[{cfg_rank}, {expected_out}] \
                     or PEFT [{cfg_rank}, {expected_in}]/[{expected_out}, {cfg_rank}]",
                    proj_kind
                );
            };

            let a_byte_offset = append_aligned_f32(&mut packed_f32_bytes, &a_t);
            let b_byte_offset = append_aligned_f32(&mut packed_f32_bytes, &b_t);
            tensor_count += 2;
            param_count += a_t.len() + b_t.len();
            max_rank = max_rank.max(rank);

            let pair = LoraLinearPair {
                in_dim: expected_in,
                out_dim: expected_out,
                rank,
                scale,
                a_t,
                b_t,
                a_byte_offset,
                b_byte_offset,
            };

            let dst = &mut layers[layer_idx];
            match proj_kind {
                Gemma3ProjKind::AttnQ => dst.attn_q = Some(pair),
                Gemma3ProjKind::AttnK => dst.attn_k = Some(pair),
                Gemma3ProjKind::AttnV => dst.attn_v = Some(pair),
                Gemma3ProjKind::AttnO => dst.attn_o = Some(pair),
                Gemma3ProjKind::FfnGate => dst.ffn_gate = Some(pair),
                Gemma3ProjKind::FfnUp => dst.ffn_up = Some(pair),
                Gemma3ProjKind::FfnDown => dst.ffn_down = Some(pair),
            }
        }

        ensure!(
            tensor_count > 0 && max_rank > 0,
            "LoRA adapter `{clean_id}` loaded zero valid Gemma 3 linear pairs"
        );

        Ok(Self {
            adapter_id: clean_id,
            adapter_dir: dir.to_path_buf(),
            sha256,
            rank: max_rank,
            scale,
            tensor_count,
            param_count,
            layers,
            packed_f32_bytes,
        })
    }
}

/// Validate a LoRA adapter identifier (`[A-Za-z0-9_.-]{1,64}`, no path separators).
pub fn validate_lora_adapter_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 64,
        "LoRA adapter_id must be 1..=64 ASCII characters (got len {})",
        trimmed.len()
    );
    ensure!(
        trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')),
        "LoRA adapter_id `{trimmed}` contains invalid characters (allowed: A-Z, a-z, 0-9, '_', '-', '.')"
    );
    ensure!(
        trimmed != "." && trimmed != ".." && !trimmed.contains(".."),
        "LoRA adapter_id `{trimmed}` must not contain path traversal segments"
    );
    Ok(trimmed.to_string())
}

/// Parse a CLI `--lora-adapter <ID>=<DIR>` specification.
pub fn parse_lora_adapter_cli_spec(raw: &str) -> Result<(String, PathBuf)> {
    let Some((id_part, path_part)) = raw.split_once('=') else {
        bail!("invalid --lora-adapter value `{raw}`: expected `<adapter_id>=<adapter_dir>`");
    };
    let id = validate_lora_adapter_id(id_part)?;
    let dir_str = path_part.trim();
    ensure!(
        !dir_str.is_empty(),
        "invalid --lora-adapter value `{raw}`: adapter directory path must not be empty"
    );
    Ok((id, PathBuf::from(dir_str)))
}

/// Discover `<adapter_id>/adapters.safetensors` subdirectories inside `--lora-dir <DIR>`
/// in deterministic sorted order.
pub fn discover_lora_adapters_in_dir(dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    ensure!(
        dir.is_dir(),
        "--lora-dir path `{}` does not exist or is not a directory",
        dir.display()
    );
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in
        fs::read_dir(dir).with_context(|| format!("failed reading --lora-dir {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if !path.join("adapters.safetensors").is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let id = validate_lora_adapter_id(name)?;
        found.push((id, path));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    ensure!(
        !found.is_empty(),
        "--lora-dir `{}` contains zero `<adapter_id>/adapters.safetensors` directories",
        dir.display()
    );
    Ok(found)
}

#[derive(Debug, Deserialize)]
struct MlxAdapterConfig {
    #[serde(default)]
    fine_tune_type: Option<String>,
    lora_parameters: MlxLoraParams,
}

#[derive(Debug, Deserialize)]
struct MlxLoraParams {
    rank: usize,
    scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Gemma3ProjKind {
    AttnQ,
    AttnK,
    AttnV,
    AttnO,
    FfnGate,
    FfnUp,
    FfnDown,
}

impl Gemma3ProjKind {
    fn dims(self, geom: Gemma3LoraGeometry) -> (usize, usize) {
        match self {
            Self::AttnQ => (geom.n_embd, geom.q_dim),
            Self::AttnK | Self::AttnV => (geom.n_embd, geom.kv_dim),
            Self::AttnO => (geom.o_in_dim, geom.n_embd),
            Self::FfnGate | Self::FfnUp => (geom.n_embd, geom.n_ff),
            Self::FfnDown => (geom.n_ff, geom.n_embd),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoraSide {
    A,
    B,
}

fn parse_gemma3_lora_tensor_name(name: &str) -> Result<(usize, Gemma3ProjKind, LoraSide)> {
    // Expected canonical MLX format:
    //   `model.layers.<L>.self_attn.<proj>.lora_{a|b}`
    //   `model.layers.<L>.mlp.<proj>.lora_{a|b}`
    // Also accept optional `base_model.model.` prefix and `.weight` suffix.
    let stripped = name
        .strip_prefix("base_model.model.")
        .unwrap_or(name)
        .strip_suffix(".weight")
        .unwrap_or(name);
    let rest = stripped.strip_prefix("model.layers.").ok_or_else(|| {
        anyhow!("unexpected LoRA tensor name `{name}` (missing `model.layers.` prefix)")
    })?;
    let mut parts = rest.split('.');
    let layer_str = parts
        .next()
        .ok_or_else(|| anyhow!("missing layer index in `{name}`"))?;
    let layer_idx: usize = layer_str
        .parse()
        .with_context(|| format!("invalid layer index `{layer_str}` in `{name}`"))?;
    let block = parts
        .next()
        .ok_or_else(|| anyhow!("missing block name in `{name}`"))?;
    let proj = parts
        .next()
        .ok_or_else(|| anyhow!("missing projection name in `{name}`"))?;
    let side_str = parts
        .next()
        .ok_or_else(|| anyhow!("missing lora_a/lora_b suffix in `{name}`"))?;
    ensure!(
        parts.next().is_none(),
        "unexpected trailing components in LoRA tensor name `{name}`"
    );

    let proj_kind = match (block, proj) {
        ("self_attn", "q_proj") => Gemma3ProjKind::AttnQ,
        ("self_attn", "k_proj") => Gemma3ProjKind::AttnK,
        ("self_attn", "v_proj") => Gemma3ProjKind::AttnV,
        ("self_attn", "o_proj") => Gemma3ProjKind::AttnO,
        ("mlp", "gate_proj") => Gemma3ProjKind::FfnGate,
        ("mlp", "up_proj") => Gemma3ProjKind::FfnUp,
        ("mlp", "down_proj") => Gemma3ProjKind::FfnDown,
        _ => bail!("unsupported Gemma 3 LoRA projection `{block}.{proj}` in `{name}`"),
    };
    let side = match side_str {
        "lora_a" | "lora_A" => LoraSide::A,
        "lora_b" | "lora_B" => LoraSide::B,
        _ => bail!("unsupported LoRA matrix suffix `{side_str}` in `{name}`"),
    };
    Ok((layer_idx, proj_kind, side))
}

#[derive(Debug, Deserialize)]
struct SafetensorsEntry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

fn parse_safetensors_f32(bytes: &[u8]) -> Result<HashMap<String, (Vec<usize>, Vec<f32>)>> {
    ensure!(
        bytes.len() >= 8,
        "safetensors file truncated (< 8 bytes header length)"
    );
    let header_len_u64 = u64::from_le_bytes(bytes[0..8].try_into().expect("8 bytes"));
    let header_len =
        usize::try_from(header_len_u64).context("safetensors header length overflows usize")?;
    ensure!(
        header_len > 0 && header_len <= MAX_SAFETENSORS_HEADER_BYTES,
        "safetensors header length {header_len} out of bounds (1..={MAX_SAFETENSORS_HEADER_BYTES})"
    );
    let data_start = 8usize
        .checked_add(header_len)
        .ok_or_else(|| anyhow!("safetensors header offset overflow"))?;
    ensure!(
        data_start <= bytes.len(),
        "safetensors header ends at {data_start} beyond file len {}",
        bytes.len()
    );

    let header_str = std::str::from_utf8(&bytes[8..data_start])
        .context("safetensors header is not valid UTF-8")?;
    let header_val: serde_json::Value =
        serde_json::from_str(header_str).context("safetensors header is not valid JSON")?;
    let header_map = header_val
        .as_object()
        .ok_or_else(|| anyhow!("safetensors header root must be a JSON object"))?;

    let payload = &bytes[data_start..];
    let mut out: HashMap<String, (Vec<usize>, Vec<f32>)> = HashMap::new();
    for (name, val) in header_map {
        if name == "__metadata__" {
            continue;
        }
        let entry: SafetensorsEntry = serde_json::from_value(val.clone())
            .with_context(|| format!("malformed safetensors entry `{name}`"))?;
        let [start, end] = entry.data_offsets;
        ensure!(
            start <= end && end <= payload.len(),
            "safetensors tensor `{name}` offsets [{start}..{end}] out of payload bounds {}",
            payload.len()
        );
        let elem_count = entry
            .shape
            .iter()
            .try_fold(1usize, |acc, &d| acc.checked_mul(d))
            .ok_or_else(|| anyhow!("tensor `{name}` element count overflow"))?;
        let slice = &payload[start..end];
        let values = match entry.dtype.as_str() {
            "F32" => {
                ensure!(
                    slice.len() == elem_count * 4,
                    "F32 tensor `{name}` byte len {} != expected {}",
                    slice.len(),
                    elem_count * 4
                );
                slice
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect()
            }
            "F16" => {
                ensure!(
                    slice.len() == elem_count * 2,
                    "F16 tensor `{name}` byte len {} != expected {}",
                    slice.len(),
                    elem_count * 2
                );
                slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f16_bits_to_f32(u16::from_le_bytes(*c)))
                    .collect()
            }
            "BF16" => {
                ensure!(
                    slice.len() == elem_count * 2,
                    "BF16 tensor `{name}` byte len {} != expected {}",
                    slice.len(),
                    elem_count * 2
                );
                slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| f32::from_bits(u32::from(u16::from_le_bytes(*c)) << 16))
                    .collect()
            }
            other => bail!("unsupported safetensors dtype `{other}` for tensor `{name}`"),
        };
        out.insert(name.clone(), (entry.shape, values));
    }
    Ok(out)
}

fn transpose_2d(src: &[f32], rows: usize, cols: usize) -> Vec<f32> {
    debug_assert_eq!(src.len(), rows * cols);
    let mut dst = vec![0.0f32; rows * cols];
    for r in 0..rows {
        let row_base = r * cols;
        for c in 0..cols {
            dst[c * rows + r] = src[row_base + c];
        }
    }
    dst
}

fn append_aligned_f32(buf: &mut Vec<u8>, data: &[f32]) -> usize {
    let rem = buf.len() % PACKED_SLICE_ALIGN_BYTES;
    if rem != 0 {
        buf.resize(buf.len() + (PACKED_SLICE_ALIGN_BYTES - rem), 0u8);
    }
    let offset = buf.len();
    buf.reserve(data.len() * 4);
    for &v in data {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    offset
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Exact IEEE-754 binary16 -> binary32 conversion (zero external crates).
#[inline]
fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        // Subnormal: normalize mantissa
        let mut f = frac;
        let mut e = 127u32 - 14;
        while (f & 0x0400) == 0 {
            f <<= 1;
            e -= 1;
        }
        f &= 0x03FF;
        return f32::from_bits(sign | (e << 23) | (f << 13));
    }
    if exp == 0x1F {
        // Inf or NaN
        return f32::from_bits(sign | 0x7F80_0000 | (frac << 13));
    }
    let f32_exp = (exp + (127 - 15)) << 23;
    f32::from_bits(sign | f32_exp | (frac << 13))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    fn write_synthetic_safetensors(path: &Path, tensors: &[(&str, &str, Vec<usize>, Vec<u8>)]) {
        let mut hdr = serde_json::Map::new();
        let mut payload: Vec<u8> = Vec::new();
        for (name, dtype, shape, raw) in tensors {
            let start = payload.len();
            payload.extend_from_slice(raw);
            let end = payload.len();
            hdr.insert(
                (*name).to_string(),
                json!({
                    "dtype": dtype,
                    "shape": shape,
                    "data_offsets": [start, end],
                }),
            );
        }
        let hdr_bytes = serde_json::to_vec(&serde_json::Value::Object(hdr)).unwrap();
        let mut file_bytes = Vec::with_capacity(8 + hdr_bytes.len() + payload.len());
        file_bytes.extend_from_slice(&(hdr_bytes.len() as u64).to_le_bytes());
        file_bytes.extend_from_slice(&hdr_bytes);
        file_bytes.extend_from_slice(&payload);
        fs::write(path, file_bytes).unwrap();
    }

    fn f32_bytes(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 4);
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn bf16_bytes(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 2);
        for v in vals {
            let hi = (v.to_bits() >> 16) as u16;
            out.extend_from_slice(&hi.to_le_bytes());
        }
        out
    }

    pub(in crate::engine) fn write_synthetic_gemma3_mlx_lora_dir(
        dir: &Path,
        geom: Gemma3LoraGeometry,
        rank: usize,
        scale: f32,
        seed: u64,
    ) {
        fs::create_dir_all(dir).unwrap();
        let cfg = json!({
            "fine_tune_type": "lora",
            "num_layers": geom.n_layers,
            "lora_parameters": { "rank": rank, "scale": scale, "dropout": 0.0 }
        });
        fs::write(
            dir.join("adapter_config.json"),
            serde_json::to_vec_pretty(&cfg).unwrap(),
        )
        .unwrap();

        let mut state = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut next_f32 = || -> f32 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let bits = ((state >> 40) as u32) as f32 / ((1u32 << 24) as f32);
            (bits - 0.5) * 0.25
        };

        let mut owned: Vec<(String, &'static str, Vec<usize>, Vec<u8>)> = Vec::new();
        for l in 0..geom.n_layers {
            let specs: [(&str, usize, usize); 7] = [
                ("self_attn.q_proj", geom.n_embd, geom.q_dim),
                ("self_attn.k_proj", geom.n_embd, geom.kv_dim),
                ("self_attn.v_proj", geom.n_embd, geom.kv_dim),
                ("self_attn.o_proj", geom.o_in_dim, geom.n_embd),
                ("mlp.gate_proj", geom.n_embd, geom.n_ff),
                ("mlp.up_proj", geom.n_embd, geom.n_ff),
                ("mlp.down_proj", geom.n_ff, geom.n_embd),
            ];
            for (proj, in_dim, out_dim) in specs {
                let a_vals: Vec<f32> = (0..in_dim * rank).map(|_| next_f32()).collect();
                let b_vals: Vec<f32> = (0..rank * out_dim).map(|_| next_f32()).collect();
                owned.push((
                    format!("model.layers.{l}.{proj}.lora_a"),
                    "F32",
                    vec![in_dim, rank],
                    f32_bytes(&a_vals),
                ));
                owned.push((
                    format!("model.layers.{l}.{proj}.lora_b"),
                    "F32",
                    vec![rank, out_dim],
                    f32_bytes(&b_vals),
                ));
            }
        }
        let mut hdr = serde_json::Map::new();
        let mut payload: Vec<u8> = Vec::new();
        for (name, dtype, shape, raw) in &owned {
            let start = payload.len();
            payload.extend_from_slice(raw);
            let end = payload.len();
            hdr.insert(
                name.clone(),
                json!({
                    "dtype": dtype,
                    "shape": shape,
                    "data_offsets": [start, end],
                }),
            );
        }
        let hdr_bytes = serde_json::to_vec(&serde_json::Value::Object(hdr)).unwrap();
        let mut file_bytes = Vec::with_capacity(8 + hdr_bytes.len() + payload.len());
        file_bytes.extend_from_slice(&(hdr_bytes.len() as u64).to_le_bytes());
        file_bytes.extend_from_slice(&hdr_bytes);
        file_bytes.extend_from_slice(&payload);
        fs::write(dir.join("adapters.safetensors"), file_bytes).unwrap();
    }

    #[test]
    fn mlx_lora_load_and_matvec_matches_fused_weight_exactly() {
        let td = tempfile::tempdir().unwrap();
        let geom = Gemma3LoraGeometry {
            n_layers: 2,
            n_embd: 4,
            q_dim: 6,
            kv_dim: 2,
            o_in_dim: 6,
            n_ff: 8,
        };
        let rank = 2usize;
        let scale = 2.0f32;

        // MLX layout: lora_a = [in_dim=4, rank=2], lora_b = [rank=2, out_dim=6]
        let a_mlx: Vec<f32> = vec![0.25, -0.5, 0.75, 0.5, -0.25, 1.0, 0.5, -0.75];
        let b_mlx: Vec<f32> = vec![
            0.5, -0.25, 0.75, 0.125, -0.5, 0.25, // r=0
            -0.5, 0.5, 0.25, -0.75, 0.125, 1.0, // r=1
        ];
        // Also test BF16 decoding on layer 1 k_proj [4, 2] x [2, 2]
        let ka_mlx: Vec<f32> = vec![1.0, 0.0, 0.0, 1.0, -0.5, 0.5, 0.25, -0.25];
        let kb_mlx: Vec<f32> = vec![0.5, -0.5, 0.25, 0.75];

        fs::write(
            td.path().join("adapter_config.json"),
            serde_json::to_string(&json!({
                "fine_tune_type": "lora",
                "lora_parameters": { "rank": rank, "scale": scale }
            }))
            .unwrap(),
        )
        .unwrap();
        write_synthetic_safetensors(
            &td.path().join("adapters.safetensors"),
            &[
                (
                    "model.layers.0.self_attn.q_proj.lora_a",
                    "F32",
                    vec![4, 2],
                    f32_bytes(&a_mlx),
                ),
                (
                    "model.layers.0.self_attn.q_proj.lora_b",
                    "F32",
                    vec![2, 6],
                    f32_bytes(&b_mlx),
                ),
                (
                    "model.layers.1.self_attn.k_proj.lora_a",
                    "BF16",
                    vec![4, 2],
                    bf16_bytes(&ka_mlx),
                ),
                (
                    "model.layers.1.self_attn.k_proj.lora_b",
                    "BF16",
                    vec![2, 2],
                    bf16_bytes(&kb_mlx),
                ),
            ],
        );

        let adapter = Gemma3LoraAdapter::load_mlx_dir("boot_hw", td.path(), geom).unwrap();
        assert_eq!(adapter.adapter_id, "boot_hw");
        assert_eq!(adapter.sha256.len(), 64);
        assert_eq!(adapter.rank, 2);
        assert_eq!(adapter.tensor_count, 4);

        let q_pair = adapter.layers[0].attn_q.as_ref().unwrap();
        assert_eq!(q_pair.a_byte_offset % PACKED_SLICE_ALIGN_BYTES, 0);
        assert_eq!(q_pair.b_byte_offset % PACKED_SLICE_ALIGN_BYTES, 0);

        // Compare `W_base @ x + scale * B_t @ (A_t @ x)` against `(W_base + scale * (A @ B)^T) @ x`.
        let w_base: Vec<f32> = (0..6 * 4).map(|i| ((i as f32) - 10.0) * 0.1).collect();
        let x: Vec<f32> = vec![1.25, -0.5, 0.75, 2.0];

        // 1. Runtime LoRA path
        let mut y_runtime = vec![0.0f32; 6];
        for o in 0..6 {
            let mut acc = 0.0f32;
            for i in 0..4 {
                acc += w_base[o * 4 + i] * x[i];
            }
            y_runtime[o] = acc;
        }
        let mut tmp_r = vec![0.0f32; rank];
        q_pair.add_matvec(&x, &mut y_runtime, &mut tmp_r);

        // 2. Explicitly fused `W_fused[o, i] = W_base[o, i] + scale * sum_r A_mlx[i, r] * B_mlx[r, o]`
        let mut y_fused = [0.0f32; 6];
        for o in 0..6 {
            let mut acc = 0.0f32;
            for i in 0..4 {
                let mut delta = 0.0f32;
                for r in 0..rank {
                    delta += a_mlx[i * rank + r] * b_mlx[r * 6 + o];
                }
                acc += (w_base[o * 4 + i] + scale * delta) * x[i];
            }
            y_fused[o] = acc;
        }

        for o in 0..6 {
            let diff = (y_runtime[o] - y_fused[o]).abs();
            assert!(
                diff < 1e-5,
                "output dim {o} mismatch: runtime={} fused={} diff={diff}",
                y_runtime[o],
                y_fused[o]
            );
        }

        // Verify batched matmul matches single-token matvec identically across 2 tokens.
        let x2: Vec<f32> = vec![1.25, -0.5, 0.75, 2.0, -1.0, 0.25, 0.5, -0.75];
        let mut out_batch = vec![0.0f32; 12];
        q_pair.add_matmul_batch(&x2, 2, &mut out_batch, &mut tmp_r);
        let mut out_single0 = vec![0.0f32; 6];
        let mut out_single1 = vec![0.0f32; 6];
        q_pair.add_matvec(&x2[0..4], &mut out_single0, &mut tmp_r);
        q_pair.add_matvec(&x2[4..8], &mut out_single1, &mut tmp_r);
        for i in 0..6 {
            assert!((out_batch[i] - out_single0[i]).abs() < 1e-6);
            assert!((out_batch[6 + i] - out_single1[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn fail_closed_on_shape_mismatch_missing_partner_and_non_finite() {
        let geom = Gemma3LoraGeometry {
            n_layers: 1,
            n_embd: 4,
            q_dim: 6,
            kv_dim: 2,
            o_in_dim: 6,
            n_ff: 8,
        };

        // Case 1: Missing lora_b partner
        let td1 = tempfile::tempdir().unwrap();
        fs::write(
            td1.path().join("adapter_config.json"),
            r#"{"fine_tune_type":"lora","lora_parameters":{"rank":2,"scale":2.0}}"#,
        )
        .unwrap();
        write_synthetic_safetensors(
            &td1.path().join("adapters.safetensors"),
            &[(
                "model.layers.0.self_attn.q_proj.lora_a",
                "F32",
                vec![4, 2],
                f32_bytes(&[0.1; 8]),
            )],
        );
        assert!(Gemma3LoraAdapter::load_mlx_dir("bad_missing", td1.path(), geom).is_err());

        // Case 2: Wrong out_dim shape
        let td2 = tempfile::tempdir().unwrap();
        fs::write(
            td2.path().join("adapter_config.json"),
            r#"{"fine_tune_type":"lora","lora_parameters":{"rank":2,"scale":2.0}}"#,
        )
        .unwrap();
        write_synthetic_safetensors(
            &td2.path().join("adapters.safetensors"),
            &[
                (
                    "model.layers.0.self_attn.q_proj.lora_a",
                    "F32",
                    vec![4, 2],
                    f32_bytes(&[0.1; 8]),
                ),
                (
                    "model.layers.0.self_attn.q_proj.lora_b",
                    "F32",
                    vec![2, 9],
                    f32_bytes(&[0.1; 18]),
                ),
            ],
        );
        assert!(Gemma3LoraAdapter::load_mlx_dir("bad_shape", td2.path(), geom).is_err());

        // Case 3: NaN weight fails closed
        let td3 = tempfile::tempdir().unwrap();
        fs::write(
            td3.path().join("adapter_config.json"),
            r#"{"fine_tune_type":"lora","lora_parameters":{"rank":2,"scale":2.0}}"#,
        )
        .unwrap();
        write_synthetic_safetensors(
            &td3.path().join("adapters.safetensors"),
            &[
                (
                    "model.layers.0.self_attn.q_proj.lora_a",
                    "F32",
                    vec![4, 2],
                    f32_bytes(&[f32::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                ),
                (
                    "model.layers.0.self_attn.q_proj.lora_b",
                    "F32",
                    vec![2, 6],
                    f32_bytes(&[0.1; 12]),
                ),
            ],
        );
        assert!(Gemma3LoraAdapter::load_mlx_dir("bad_nan", td3.path(), geom).is_err());

        // Case 4: Invalid adapter IDs (path traversal / slash)
        assert!(validate_lora_adapter_id("../evil").is_err());
        assert!(validate_lora_adapter_id("a/b").is_err());
        assert!(validate_lora_adapter_id("").is_err());
        assert_eq!(validate_lora_adapter_id("boot_hw").unwrap(), "boot_hw");
    }

    #[test]
    fn f16_ieee_conversion_handles_normal_zero_subnormal_and_negative() {
        assert_eq!(f16_bits_to_f32(0x0000), 0.0);
        assert_eq!(f16_bits_to_f32(0x3C00), 1.0);
        assert_eq!(f16_bits_to_f32(0xBC00), -1.0);
        assert_eq!(f16_bits_to_f32(0x4000), 2.0);
        assert!((f16_bits_to_f32(0x3800) - 0.5).abs() < 1e-6);
        assert!((f16_bits_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-12);
    }
}
