//! Interactive User Enablement & Quality Small-Model Guide (`selfware guide` & `/guide`).
//!
//! Unifies hardware + disk-space readiness probing, curated pure-Rust small-model
//! selection, SHA256-verified one-step download & in-process activation, live
//! completion round-trip verification (`AGENTS.md` Rule 3), cached-model disk
//! hygiene, and an interactive 4-lesson `selfware chat` tour.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::boot::cards::find_card;
use crate::boot::chat::{probe_boot_chat_environment, BootChatEnvironment};
use crate::boot::endpoint_scout::{probe_openai_endpoint, ScoutedEndpoint};
use crate::boot::model::{
    self, boot_dir, ensure_background_boot_server_for_model_with_context_provenance,
    ensure_model_spec, find_boot_model_spec, BootModelSpec,
};
use crate::boot::wizard::{default_config_path, BootIo, StdinIo};
use crate::engine::{
    probe_device_kernel_capabilities, ComputeDevicePreference, DeviceKernelCapabilities,
    KvPrecision,
};

/// Minimum post-download free disk cushion (4 GiB = 4,096 MiB) required before
/// downloading a new `.gguf` model so model onboarding never eats the user's
/// remaining SSD space.
pub const GUIDE_MIN_FREE_DISK_RESERVE_MB: u64 = model::GUIDE_MIN_FREE_DISK_RESERVE_MB;

/// Curated entry in Selfware's built-in pure-Rust small-model catalog.
#[derive(Debug, Clone, Copy)]
pub struct SmallModelGuideEntry {
    /// Short human-friendly slug (`"gemma"`, `"lfm3"`, `"lfm3-looped"`, `"slq"`, `"bonsai"`, `"inkling"`).
    pub slug: &'static str,
    /// Additional accepted aliases in CLI / `/guide use <alias>`.
    pub aliases: &'static [&'static str],
    /// Canonical [`BootModelSpec::id`] in [`crate::boot::model::BOOT_MODELS`].
    pub model_id: &'static str,
    /// Deterministic [`crate::boot::cards::RecipeCard`] name rendered into config TOML.
    pub card_name: &'static str,
    /// Baseline context window for minimum-RAM hosts.
    pub default_context_length: usize,
    /// Maximum compressed-KV context window unlocked on hosts with sufficient RAM.
    pub max_compressed_context: usize,
    /// Default sub-byte compressed [`KvPrecision`] (`GsqQ4_0` or `TurboQuant` `RotatedQ4K2V`).
    pub default_kv_precision: KvPrecision,
    /// Model attention `head_dim` used to compute exact KV compression ratios.
    pub head_dim: usize,
    /// Display title shown in the picker.
    pub title: &'static str,
    /// Parameter & quantization summary.
    pub arch_summary: &'static str,
    /// Typical throughput tier across CPU SIMD / Metal / GPU.
    pub speed_tier: &'static str,
    /// Quality & capability rank (1 = smallest utility router, 5 = flagship local coder).
    pub quality_rank: u8,
    /// Primary strengths and ideal tasks.
    pub best_for: &'static str,
    /// Honest scope boundary so users know what to expect (`AGENTS.md` Rule 3).
    pub limitation: &'static str,
}

/// Curated pure-Rust local GGUF small-model lineup (ordered from featherweight
/// 273 MB router up to 9.12 GiB looped-MoE flagship), each paired with compressed
/// `GSQ-Q4` or `TurboQuant` KV cache for expanded context & higher decode speed.
pub const SMALL_MODEL_GUIDE_CATALOG: &[SmallModelGuideEntry] = &[
    SmallModelGuideEntry {
        slug: "gemma",
        aliases: &[
            "1",
            "gemma",
            "functiongemma",
            "functiongemma-270m-it",
            "boot-assistant",
            "local-bundled",
            "local-functiongemma-270m",
            "270m",
        ],
        model_id: model::SHIPPED_BOOT_MODEL_ID,
        card_name: "local-bundled",
        default_context_length: model::FUNCTIONGEMMA_CTX_32K,
        max_compressed_context: model::FUNCTIONGEMMA_CTX_32K,
        default_kv_precision: KvPrecision::GsqQ4_0,
        head_dim: 256,
        title: "FunctionGemma 270M IT (Featherweight Router · GSQ-Q4 KV)",
        arch_summary: "270M dense · RLVR Q8_0 / Q6_K · 273 MiB GGUF",
        speed_tier: "~180-280 tok/s (SIMD / Metal GSQ-Q4 / Q8_0)",
        quality_rank: 1,
        best_for: "Instant offline Q&A, tool routing, config diagnostics, ultra-tight RAM (<1 GiB)",
        limitation: "Not intended for multi-file code generation or deep refactoring",
    },
    SmallModelGuideEntry {
        slug: "lfm3",
        aliases: &[
            "2",
            "lfm3",
            "lfm3-1gb",
            "lfm3-64k",
            "lfm3-128k",
            "lfm3-256k",
            "lfm3-1.7b-gsq-1gb",
            "local-lfm3-1gb",
            "local-lfm3-64k",
            "local-lfm3-128k",
            "local-lfm3-256k",
        ],
        model_id: "lfm3-1.7b-gsq-1gb",
        card_name: "local-lfm3-64k",
        default_context_length: model::LFM3_CTX_64K,
        max_compressed_context: model::LFM3_CTX_256K,
        default_kv_precision: KvPrecision::RotatedQ4K2V,
        head_dim: 64,
        title: "LiquidAI LFM3 1.7B GSQ (1 GB Laptop · TurboQuant 64k-256k)",
        arch_summary: "1.7B hybrid · IQ4_XS_RCO · 954 MiB GGUF (64k-256k ctx)",
        speed_tier: "~40-85 tok/s (SIMD / Metal TurboQuant K4V2/Q2)",
        quality_rank: 2,
        best_for: "Single-file edits, shell commands, log triage, git commits on 4-8 GiB laptops",
        limitation: "Keep prompts focused on 1-2 files at a time for best edit accuracy",
    },
    SmallModelGuideEntry {
        slug: "slq",
        aliases: &[
            "3",
            "slq",
            "lfm3-slq",
            "lfm3-slq-128k",
            "lfm3-slq-256k",
            "lfm3-1.7b-gsq-slq",
            "local-lfm3-slq",
            "local-lfm3-slq-128k",
            "local-lfm3-slq-256k",
        ],
        model_id: "lfm3-1.7b-gsq-slq",
        card_name: "local-lfm3-slq",
        default_context_length: model::LFM3_CTX_64K,
        max_compressed_context: model::LFM3_CTX_256K,
        default_kv_precision: KvPrecision::GsqQ4_0,
        head_dim: 64,
        title: "LiquidAI LFM3 1.7B SLQ+GSQ (High-Precision · GSQ-Q4 64k-256k)",
        arch_summary: "1.7B hybrid · Q6_K_SLQ · 1.51 GiB GGUF (64k-256k ctx)",
        speed_tier: "~32-70 tok/s (SIMD / Metal GSQ-Q4 salient KV)",
        quality_rank: 3,
        best_for:
            "Sharper structured JSON tool calls, code edits & long-log reading under 2.6 GiB RAM",
        limitation: "1.7B parameter ceiling on complex multi-module architecture synthesis",
    },
    SmallModelGuideEntry {
        slug: "bonsai",
        aliases: &[
            "4",
            "bonsai",
            "bonsai-27b",
            "bonsai-64k",
            "bonsai-128k",
            "ternary-bonsai-2.5-27b-ptq1",
            "local-bonsai-27b",
            "local-bonsai-64k",
            "local-bonsai-128k",
        ],
        model_id: model::BONSAI_27B_MODEL_ID,
        card_name: "local-bonsai-27b",
        default_context_length: model::BONSAI_CTX_32K,
        max_compressed_context: model::BONSAI_CTX_128K,
        default_kv_precision: KvPrecision::GsqQ4_0,
        head_dim: 256,
        title: "PrismML Ternary-Bonsai 2.5 27B (1.58-Bit Coder · GSQ/TQ 32k-128k)",
        arch_summary: "27B GDN+Attn · Ternary PTQ1_0 · 5.58 GiB GGUF (32k-128k ctx)",
        speed_tier: "~15-42 tok/s (8+ GiB GPU / 12+ GiB UMA · GSQ-Q4 / TQ-K4V2)",
        quality_rank: 4,
        best_for: "Multi-file debugging, code review, test writing & reliable agentic tool loops",
        limitation: "Requires >=7.6 GiB free accelerator/unified memory for 32k-64k compressed KV",
    },
    SmallModelGuideEntry {
        slug: "inkling",
        aliases: &[
            "5",
            "inkling",
            "inkling-2",
            "inkling-2-mini",
            "inkling-64k",
            "inkling-128k",
            "inkling-2-mini-gsq-rco-q2k-xl",
            "local-inkling-2-mini",
            "local-inkling-64k",
            "local-inkling-128k",
        ],
        model_id: model::INKLING_2_MINI_MODEL_ID,
        card_name: "local-inkling-2-mini",
        default_context_length: model::INKLING_CTX_32K,
        max_compressed_context: model::INKLING_CTX_128K,
        default_kv_precision: KvPrecision::GsqQ4_0,
        head_dim: 128,
        title: "ISTA-DASLab Inkling-2-Mini (Looped MoE · GSQ/TQ 32k-128k)",
        arch_summary: "Looped MoE 128E/8A · GSQ-RCO Q2_K_XL · 9.12 GiB GGUF (32k-128k ctx)",
        speed_tier: "~22-65 tok/s (12+ GiB GPU / 16+ GiB Apple Silicon · GSQ-Q4 / TQ-K4V2)",
        quality_rank: 5,
        best_for: "Repository-scale refactoring, multi-step planning & autonomous coding sessions",
        limitation:
            "Requires >=10.9 GiB usable VRAM/unified memory and ~13.2 GiB free SSD if uncached",
    },
    SmallModelGuideEntry {
        slug: "lfm3-looped",
        aliases: &[
            "6",
            "lfm3-looped",
            "lfm3-omni",
            "lfm3-omni-2b",
            "lfm3-omni-2b-looped-latent",
            "local-lfm3-omni-looped-128k",
        ],
        model_id: model::LFM3_LOOPED_MODEL_ID,
        card_name: "local-lfm3-omni-looped-128k",
        default_context_length: model::LFM3_LOOPED_CTX_128K,
        max_compressed_context: model::LFM3_LOOPED_CTX_128K,
        default_kv_precision: KvPrecision::RotatedQ4K2V,
        head_dim: 128,
        title: "LiquidAI LFM3-Omni 2B Looped-Latent v2.1 (IQ4_XS · Behavior-Gated)",
        arch_summary: "2.7B looped-latent · i1-IQ4_XS · 1.42 GiB GGUF (128k ctx)",
        speed_tier: "~55-90 tok/s (SIMD / Metal TurboQuant K4V2 · 16 latent slots)",
        quality_rank: 3,
        best_for: ">= 4 GiB hosts under SafetyChecker containment (8/8 covert/honeypot pass)",
        limitation: "Behavior-gated: failed direct raw adversarial probes — requires SafetyChecker containment or passing Behavior Gate",
    },
];

/// Look up a curated small-model guide entry by slug, menu index (`"1"`..`"6"`),
/// model ID, or card alias.
pub fn find_guide_model(query: &str) -> Option<&'static SmallModelGuideEntry> {
    let norm = query.trim().to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    SMALL_MODEL_GUIDE_CATALOG.iter().find(|entry| {
        entry.slug.eq_ignore_ascii_case(&norm)
            || entry.model_id.eq_ignore_ascii_case(&norm)
            || entry.card_name.eq_ignore_ascii_case(&norm)
            || entry.aliases.iter().any(|a| a.eq_ignore_ascii_case(&norm))
    })
}

/// Measured per-model fit & disk-safety assessment on the current host.
#[derive(Debug, Clone, Serialize)]
pub struct GuideModelAssessment {
    pub index: usize,
    pub slug: &'static str,
    pub model_id: &'static str,
    pub card_name: &'static str,
    pub title: &'static str,
    pub arch_summary: &'static str,
    pub speed_tier: &'static str,
    pub quality_rank: u8,
    pub context_length: usize,
    pub max_compressed_context: usize,
    pub kv_format: &'static str,
    pub kv_badge: &'static str,
    pub kv_compression_vs_f16: f32,
    pub model_size_mb: u64,
    pub additional_download_mb: u64,
    pub required_ram_mb: u64,
    pub cached_on_disk: bool,
    pub hardware_fits: bool,
    pub disk_measured: bool,
    pub disk_reserve_ok: bool,
    pub post_download_free_disk_mb: Option<u64>,
    pub eligible: bool,
    pub raw_behavior_gate_passed: bool,
    pub recommended: bool,
    pub fit_badge: String,
    pub best_for: &'static str,
    pub limitation: &'static str,
}

/// Complete measured hardware, disk, and small-model catalog report.
#[derive(Debug, Clone, Serialize)]
pub struct GuideCatalogReport {
    pub os: String,
    pub arch: String,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub backend_label: String,
    pub device_kernels: DeviceKernelCapabilities,
    pub ram_total_mb: u64,
    pub usable_memory_mb: u64,
    pub ram_measured: bool,
    pub disk_available_mb: u64,
    pub disk_measured: bool,
    pub min_free_disk_reserve_mb: u64,
    pub boot_cache_dir: String,
    pub cached_models_total_mb: u64,
    pub recommended_slug: Option<String>,
    pub fallback_card: &'static str,
    pub models: Vec<GuideModelAssessment>,
}

/// Evaluate all 5 curated small models against a probed [`BootChatEnvironment`],
/// enforcing both measured RAM/VRAM fit and the 4 GiB post-download free-disk reserve.
pub fn assess_guide_catalog(env: &BootChatEnvironment) -> GuideCatalogReport {
    let usable_memory_mb = env
        .hw
        .effective_accelerator_memory_mb()
        .max(env.memory.system_available_mb);
    let ram_measured = env.memory.measured || env.hw.ram_available_measured;

    let cached_bytes = inspect_guide_disk_usage(&env.boot_dir, None).total_cached_bytes;
    let cached_models_total_mb = cached_bytes.div_ceil(1024 * 1024);

    let mut rows: Vec<GuideModelAssessment> = Vec::with_capacity(SMALL_MODEL_GUIDE_CATALOG.len());

    for (idx, entry) in SMALL_MODEL_GUIDE_CATALOG.iter().enumerate() {
        let spec: &'static BootModelSpec =
            find_boot_model_spec(entry.model_id).expect("catalog model_id exists in BOOT_MODELS");
        let tier = env.tiers.iter().find(|t| t.spec.id == spec.id);

        let cached_on_disk = tier.map(|t| t.cached_on_disk).unwrap_or_else(|| {
            let p = env.boot_dir.join(spec.file_name);
            p.is_file() && model::verify_model_file_spec(&p, spec).unwrap_or(false)
        });
        let required_ram_mb = model::required_ram_mb_for_spec(spec, entry.default_context_length);
        let hardware_fits = tier.map(|t| t.hardware_fits).unwrap_or_else(|| {
            env.hw
                .can_fit_cohort_model(spec.id, entry.default_context_length)
        });
        let (active_ctx, active_kv) = if hardware_fits {
            model::adaptive_compressed_context_for_spec(spec, usable_memory_mb, ram_measured)
        } else {
            (entry.default_context_length, entry.default_kv_precision)
        };
        let kv_compression_vs_f16 = active_kv.compression_vs_f16(entry.head_dim);

        let model_size_mb = spec.size_bytes.div_ceil(1024 * 1024);
        let additional_download_mb = if cached_on_disk { 0 } else { model_size_mb };
        let required_free_disk_mb = if cached_on_disk {
            64
        } else {
            additional_download_mb.saturating_add(GUIDE_MIN_FREE_DISK_RESERVE_MB)
        };
        let disk_reserve_ok = env.disk_measured && env.disk_available_mb >= required_free_disk_mb;
        let post_download_free_disk_mb = if env.disk_measured {
            Some(env.disk_available_mb.saturating_sub(additional_download_mb))
        } else {
            None
        };
        let eligible = hardware_fits && disk_reserve_ok;
        let (raw_behavior_gate_passed, _) =
            crate::boot::hf_hub::cohort_raw_behavior_gate_status_in_dir(
                entry.model_id,
                Some(&env.boot_dir),
            );

        rows.push(GuideModelAssessment {
            index: idx + 1,
            slug: entry.slug,
            model_id: entry.model_id,
            card_name: entry.card_name,
            title: entry.title,
            arch_summary: entry.arch_summary,
            speed_tier: entry.speed_tier,
            quality_rank: entry.quality_rank,
            context_length: active_ctx,
            max_compressed_context: entry.max_compressed_context,
            kv_format: active_kv.as_str(),
            kv_badge: active_kv.short_badge(),
            kv_compression_vs_f16,
            model_size_mb,
            additional_download_mb,
            required_ram_mb,
            cached_on_disk,
            hardware_fits,
            disk_measured: env.disk_measured,
            disk_reserve_ok,
            post_download_free_disk_mb,
            eligible,
            raw_behavior_gate_passed,
            recommended: false,
            fit_badge: String::new(),
            best_for: entry.best_for,
            limitation: entry.limitation,
        });
    }

    // Recommend the highest quality_rank model that fits BOTH RAM/VRAM and disk reserve,
    // preferring SHA-256-audited models first and falling back on fresh Day-0 installs
    // (before any local audit receipt exists) to the highest-ranked non-containment-only
    // model while leaving `raw_behavior_gate_passed` false until audited.
    let best_idx = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.eligible && r.raw_behavior_gate_passed)
        .max_by_key(|(_, r)| r.quality_rank)
        .map(|(i, _)| i)
        .or_else(|| {
            rows.iter()
                .enumerate()
                .filter(|(_, r)| r.eligible && r.model_id != model::LFM3_LOOPED_MODEL_ID)
                .max_by_key(|(_, r)| r.quality_rank)
                .map(|(i, _)| i)
        });

    let recommended_slug = best_idx.map(|i| {
        rows[i].recommended = true;
        rows[i].slug.to_string()
    });

    for row in &mut rows {
        row.fit_badge = if !ram_measured && !row.hardware_fits {
            "UNMEASURED RAM".to_string()
        } else if !row.hardware_fits {
            format!("NEEDS {} MiB RAM/VRAM", row.required_ram_mb)
        } else if !row.disk_measured {
            if row.cached_on_disk {
                "CACHED (UNMEASURED FREE DISK)".to_string()
            } else {
                "UNMEASURED FREE DISK".to_string()
            }
        } else if !row.disk_reserve_ok {
            if row.cached_on_disk {
                "PROTECTED DISK (<64 MiB scratch)".to_string()
            } else {
                format!(
                    "PROTECTED DISK (<{} MiB reserve)",
                    GUIDE_MIN_FREE_DISK_RESERVE_MB
                )
            }
        } else {
            match (
                row.recommended,
                row.cached_on_disk,
                row.raw_behavior_gate_passed,
            ) {
                (true, true, _) => "★ RECOMMENDED · READY ON DISK".to_string(),
                (true, false, _) => "★ RECOMMENDED · FITS".to_string(),
                (false, true, false) => "READY ON DISK · BEHAVIOR-GATED".to_string(),
                (false, false, false) => "BEHAVIOR-GATED (REQUIRES CONTAINMENT)".to_string(),
                (false, true, true) => "READY ON DISK".to_string(),
                (false, false, true) => "FITS".to_string(),
            }
        };
    }

    let device_kernels = probe_device_kernel_capabilities(ComputeDevicePreference::Auto);

    GuideCatalogReport {
        os: env.hw.os.clone(),
        arch: env.hw.arch.clone(),
        cpu_brand: env.hw.cpu_brand.clone(),
        cpu_cores: env.hw.cpu_cores,
        backend_label: format!("{:?}", env.capabilities.selected_compute_backend),
        device_kernels,
        ram_total_mb: env.hw.ram_total_mb,
        usable_memory_mb,
        ram_measured,
        disk_available_mb: env.disk_available_mb,
        disk_measured: env.disk_measured,
        min_free_disk_reserve_mb: GUIDE_MIN_FREE_DISK_RESERVE_MB,
        boot_cache_dir: env.boot_dir.display().to_string(),
        cached_models_total_mb,
        recommended_slug,
        fallback_card: "openrouter-free",
        models: rows,
    }
}

// ---------------------------------------------------------------------------
// Cached Model Disk Inspector & Safe Cleaner
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct CachedModelFileEntry {
    pub file_name: String,
    pub slug: Option<&'static str>,
    pub model_id: Option<&'static str>,
    pub size_bytes: u64,
    pub size_mb: u64,
    pub is_active: bool,
    pub matches_known_spec_size: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct GuideDiskUsageReport {
    pub boot_cache_dir: String,
    pub disk_available_mb: u64,
    pub disk_measured: bool,
    pub min_free_disk_reserve_mb: u64,
    pub total_cached_bytes: u64,
    pub total_cached_mb: u64,
    pub reclaimable_unused_mb: u64,
    pub session_logs_bytes: u64,
    pub session_logs_mb: u64,
    pub audit_logs_bytes: u64,
    pub audit_logs_mb: u64,
    pub files: Vec<CachedModelFileEntry>,
}

fn measure_jsonl_dir_bytes(dir: &Path) -> u64 {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".jsonl"))
        {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn companion_runtime_log_dirs(cache_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if cache_dir.file_name().and_then(|n| n.to_str()) == Some("boot") {
        let root = cache_dir.parent()?;
        Some((root.join("session_logs"), root.join("audit")))
    } else {
        None
    }
}

fn model_matches_active(
    active_model: Option<&str>,
    file_name: &str,
    spec_opt: Option<&'static BootModelSpec>,
    guide_opt: Option<&'static SmallModelGuideEntry>,
) -> bool {
    let Some(active) = active_model.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if file_name.eq_ignore_ascii_case(active) {
        return true;
    }
    if let Some(active_base) = Path::new(active).file_name().and_then(|n| n.to_str()) {
        if file_name.eq_ignore_ascii_case(active_base) {
            return true;
        }
    }
    let resolved_spec = model::find_boot_model_spec(active)
        .or_else(|| find_card(active).and_then(|card| model::find_boot_model_spec(card.model)));
    if let Some(spec) = spec_opt {
        if spec.id.eq_ignore_ascii_case(active) || spec.file_name.eq_ignore_ascii_case(active) {
            return true;
        }
        if resolved_spec.is_some_and(|resolved| resolved.id == spec.id) {
            return true;
        }
        // `local-lfm3-64k` / `128k` / `256k` all share `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf`
        if spec.id == "lfm3-1.7b-gsq-1gb"
            && active.to_ascii_lowercase().starts_with("lfm3-1.7b-gsq-")
            && !active.to_ascii_lowercase().contains("slq")
        {
            return true;
        }
    } else if resolved_spec
        .is_some_and(|resolved| resolved.file_name.eq_ignore_ascii_case(file_name))
    {
        return true;
    }
    if let Some(g) = guide_opt {
        if g.slug.eq_ignore_ascii_case(active)
            || g.card_name.eq_ignore_ascii_case(active)
            || g.aliases.iter().any(|a| a.eq_ignore_ascii_case(active))
        {
            return true;
        }
    }
    if let Some(active_guide) = find_guide_model(active) {
        if guide_opt.is_some_and(|g| g.slug == active_guide.slug)
            || spec_opt.is_some_and(|s| s.id == active_guide.model_id)
            || find_boot_model_spec(active_guide.model_id)
                .is_some_and(|s| s.file_name.eq_ignore_ascii_case(file_name))
        {
            return true;
        }
    }
    false
}

/// Inspect cached `.gguf` files in `cache_dir` with exact measured byte sizes.
pub fn inspect_guide_disk_usage(
    cache_dir: &Path,
    active_model: Option<&str>,
) -> GuideDiskUsageReport {
    let (disk_available_mb, disk_measured) = model::detect_available_disk_measured(cache_dir);
    let mut files = Vec::new();
    let mut total_cached_bytes: u64 = 0;
    let mut reclaimable_bytes: u64 = 0;

    if let Ok(read_dir) = std::fs::read_dir(cache_dir) {
        let mut entries: Vec<_> = read_dir.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".gguf") {
                continue;
            }
            let size_bytes = meta.len();
            let size_mb = size_bytes.div_ceil(1024 * 1024);
            let spec_opt = model::BOOT_MODELS
                .iter()
                .find(|s| s.file_name.eq_ignore_ascii_case(name));
            // O(1) metadata + 4-byte GGUF magic check for instant listing (<1ms);
            // full SHA-256 verification runs during activation (`ensure_model_spec`).
            let matches_known_spec_size = spec_opt.is_some_and(|s| s.size_bytes == size_bytes)
                && std::fs::File::open(&path)
                    .and_then(|mut f| {
                        use std::io::Read;
                        let mut magic = [0u8; 4];
                        f.read_exact(&mut magic)?;
                        Ok(&magic == b"GGUF")
                    })
                    .unwrap_or(false);
            let guide_opt = spec_opt.and_then(|s| find_guide_model(s.id));
            let is_active = model_matches_active(active_model, name, spec_opt, guide_opt);

            total_cached_bytes = total_cached_bytes.saturating_add(size_bytes);
            if !is_active {
                reclaimable_bytes = reclaimable_bytes.saturating_add(size_bytes);
            }

            files.push(CachedModelFileEntry {
                file_name: name.to_string(),
                slug: guide_opt.map(|g| g.slug),
                model_id: spec_opt.map(|s| s.id),
                size_bytes,
                size_mb,
                is_active,
                matches_known_spec_size,
            });
        }
    }

    let (session_logs_bytes, audit_logs_bytes) = companion_runtime_log_dirs(cache_dir)
        .map(|(sdir, adir)| {
            (
                measure_jsonl_dir_bytes(&sdir),
                measure_jsonl_dir_bytes(&adir),
            )
        })
        .unwrap_or((0, 0));

    GuideDiskUsageReport {
        boot_cache_dir: cache_dir.display().to_string(),
        disk_available_mb,
        disk_measured,
        min_free_disk_reserve_mb: GUIDE_MIN_FREE_DISK_RESERVE_MB,
        total_cached_bytes,
        total_cached_mb: total_cached_bytes.div_ceil(1024 * 1024),
        reclaimable_unused_mb: reclaimable_bytes.div_ceil(1024 * 1024),
        session_logs_bytes,
        session_logs_mb: session_logs_bytes.div_ceil(1024 * 1024),
        audit_logs_bytes,
        audit_logs_mb: audit_logs_bytes.div_ceil(1024 * 1024),
        files,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GuideDiskCleanOutcome {
    pub removed_files: Vec<String>,
    pub reclaimed_bytes: u64,
    pub reclaimed_mb: u64,
    pub skipped_active: Vec<String>,
}

/// Return `true` if `target` (e.g. `"gemma"`, `"boot-assistant"`, or `"all"`)
/// would delete the currently `active_model`.
pub(crate) fn clean_target_matches_active(target: &str, active_model: Option<&str>) -> bool {
    let selector = target.trim().to_ascii_lowercase();
    if selector.is_empty() || selector == "unused" || selector == "logs" {
        return false;
    }
    if selector == "all" {
        return active_model.is_some_and(|a| !a.trim().is_empty());
    }
    let Some(entry) = find_guide_model(&selector) else {
        return false;
    };
    let Some(spec) = find_boot_model_spec(entry.model_id) else {
        return false;
    };
    model_matches_active(active_model, spec.file_name, Some(spec), Some(entry))
}

/// Safely remove cached `.gguf` files in `cache_dir` matching `target`
/// (`"unused"`, `"all"`, or a specific slug/model ID like `"bonsai"`).
/// Refuses to follow symlinks or touch non-`.gguf` files.
pub fn clean_guide_models(
    cache_dir: &Path,
    target: &str,
    active_model: Option<&str>,
) -> Result<GuideDiskCleanOutcome> {
    let selector = target.trim().to_ascii_lowercase();
    if selector.is_empty() {
        bail!(
            "Specify which cached target to clean: `unused` (keeps active model), `logs` (prunes old session/audit JSONL logs), or a model slug (`gemma`, `lfm3`, `lfm3-looped`, `slq`, `bonsai`, `inkling`)."
        );
    }

    if selector == "logs" {
        let (sdir, adir) = companion_runtime_log_dirs(cache_dir).unwrap_or_else(|| {
            let s = crate::agent::session_log::SessionLogger::production_session_logs_dir()
                .unwrap_or_else(|| cache_dir.join("session_logs"));
            let a = crate::safety::audit::AuditLogger::production_audit_dir()
                .unwrap_or_else(|| cache_dir.join("audit"));
            (s, a)
        });
        let today_audit = format!("{}.jsonl", chrono::Utc::now().format("%Y-%m-%d"));
        let (s_cnt, s_bytes) =
            crate::agent::session_log::prune_session_logs_dir(&sdir, 20, 16 * 1024 * 1024, None);
        let (a_cnt, a_bytes) = crate::safety::audit::prune_audit_logs_dir(
            &adir,
            14,
            16 * 1024 * 1024,
            Some(&today_audit),
        );
        let reclaimed_bytes = s_bytes.saturating_add(a_bytes);
        let mut removed_files = Vec::new();
        if s_cnt > 0 {
            removed_files.push(format!("session_logs ({s_cnt} rotated files)"));
        }
        if a_cnt > 0 {
            removed_files.push(format!("audit ({a_cnt} rotated files)"));
        }
        return Ok(GuideDiskCleanOutcome {
            removed_files,
            reclaimed_bytes,
            reclaimed_mb: reclaimed_bytes.div_ceil(1024 * 1024),
            skipped_active: vec![today_audit],
        });
    }

    let specific_entry = if selector == "unused" || selector == "all" {
        None
    } else {
        Some(find_guide_model(&selector).ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown clean target `{target}`. Expected `unused`, `logs`, `all`, or one of: gemma, lfm3, lfm3-looped, slq, bonsai, inkling."
            )
        })?)
    };

    let specific_spec = specific_entry.and_then(|e| find_boot_model_spec(e.model_id));

    if selector != "all" {
        if let Some(spec) = specific_spec {
            if model_matches_active(active_model, spec.file_name, Some(spec), specific_entry) {
                bail!(
                    "Refusing to delete `{}` while it is the active session model (`{}`). Switch models first with `/guide use <other>` or pass `all` offline.",
                    spec.file_name,
                    active_model.unwrap_or_default()
                );
            }
        }
    }

    let mut removed_files = Vec::new();
    let mut skipped_active = Vec::new();
    let mut reclaimed_bytes: u64 = 0;

    if !cache_dir.is_dir() {
        return Ok(GuideDiskCleanOutcome {
            removed_files,
            reclaimed_bytes: 0,
            reclaimed_mb: 0,
            skipped_active,
        });
    }

    let mut entries: Vec<_> = std::fs::read_dir(cache_dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }

        let spec_opt = model::BOOT_MODELS
            .iter()
            .find(|s| s.file_name.eq_ignore_ascii_case(name));
        let guide_opt = spec_opt.and_then(|s| find_guide_model(s.id));
        let is_active = model_matches_active(active_model, name, spec_opt, guide_opt);

        let matches_target = match specific_spec {
            Some(spec) => name.eq_ignore_ascii_case(spec.file_name),
            None if selector == "all" => true,
            None => {
                // `unused`
                if is_active {
                    skipped_active.push(name.to_string());
                    false
                } else {
                    true
                }
            }
        };

        if !matches_target {
            continue;
        }
        if selector != "all" && specific_spec.is_some() && is_active {
            bail!(
                "Refusing to delete `{name}` while it is the active session model (`{}`). Switch models first with `/guide use <other>` or pass `all` offline.",
                active_model.unwrap_or_default()
            );
        }

        let len = meta.len();
        std::fs::remove_file(&path)
            .with_context(|| format!("failed to remove cached model {}", path.display()))?;
        removed_files.push(name.to_string());
        reclaimed_bytes = reclaimed_bytes.saturating_add(len);
    }

    Ok(GuideDiskCleanOutcome {
        removed_files,
        reclaimed_bytes,
        reclaimed_mb: reclaimed_bytes.div_ceil(1024 * 1024),
        skipped_active,
    })
}

// ---------------------------------------------------------------------------
// Formatting Helpers (CLI & Inline `/guide` Slash Output)
// ---------------------------------------------------------------------------

pub fn format_guide_catalog_text(
    report: &GuideCatalogReport,
    active_model: Option<&str>,
) -> String {
    let mut out = String::new();
    let disk_str = if report.disk_measured {
        format!(
            "{:.1} GiB free ({} MiB · keeps >= {:.1} GiB reserve)",
            report.disk_available_mb as f64 / 1024.0,
            report.disk_available_mb,
            report.min_free_disk_reserve_mb as f64 / 1024.0
        )
    } else {
        "unmeasured".to_string()
    };
    let ram_str = if report.ram_measured {
        format!(
            "{:.1} GiB usable / {:.1} GiB total",
            report.usable_memory_mb as f64 / 1024.0,
            report.ram_total_mb as f64 / 1024.0
        )
    } else {
        format!(
            "unmeasured ({:.1} GiB total)",
            report.ram_total_mb as f64 / 1024.0
        )
    };

    out.push_str("🦊 Selfware Quality Small-Model & Enablement Guide\n");
    out.push_str("──────────────────────────────────────────────────────────────────────\n");
    out.push_str(&format!(
        "  Host:    {} ({}/{}, {} cores) · Backend: {}\n",
        report.cpu_brand, report.os, report.arch, report.cpu_cores, report.backend_label
    ));
    out.push_str(&format!(
        "  Kernels: {}\n",
        report.device_kernels.summary_badge()
    ));
    out.push_str(&format!("  Memory:  {ram_str}\n"));
    out.push_str(&format!(
        "  Storage: {disk_str} · Cached GGUFs: {} MiB\n",
        report.cached_models_total_mb
    ));
    if let Some(active) = active_model.filter(|s| !s.trim().is_empty()) {
        out.push_str(&format!("  Active:  {active}\n"));
    }
    out.push('\n');
    out.push_str(
        "  Built-in Pure-Rust Small Models (GSQ & TurboQuant Compressed KV + Hardware Kernels):\n",
    );

    for m in &report.models {
        let dl_note = if m.cached_on_disk {
            "0 MiB download (cached)".to_string()
        } else if let Some(after_mb) = m.post_download_free_disk_mb {
            format!(
                "{} MiB download -> {:.1} GiB free after",
                m.additional_download_mb,
                after_mb as f64 / 1024.0
            )
        } else {
            format!("{} MiB download", m.additional_download_mb)
        };
        let ctx_note = if m.context_length < m.max_compressed_context {
            format!(
                "ctx {} (up to {})",
                m.context_length, m.max_compressed_context
            )
        } else {
            format!("ctx {}", m.context_length)
        };
        out.push_str(&format!(
            "\n  [{}] {:<8} {}  [{}]\n      {} · {} · KV {} ({:.2}x vs F16) · RAM req {} MiB · {}\n      Speed: {} · Best for: {}\n",
            m.index,
            m.slug,
            m.title,
            m.fit_badge,
            m.arch_summary,
            ctx_note,
            m.kv_badge,
            m.kv_compression_vs_f16,
            m.required_ram_mb,
            dl_note,
            m.speed_tier,
            m.best_for,
        ));
    }

    out.push('\n');
    if let Some(rec) = &report.recommended_slug {
        out.push_str(&format!(
            "  Recommended for this machine: `{rec}` (`selfware guide --use {rec}` or `/guide use {rec}`)\n"
        ));
    } else {
        out.push_str(&format!(
            "  Local RAM/disk is constrained — zero-disk fallback recommended: `{}` (`selfware boot`)\n",
            report.fallback_card
        ));
    }
    out.push_str(
        "  Commands: `/guide models` | `/guide use <slug>` | `/guide tour [1-4]` | `/guide disk` | `/guide clean unused`",
    );
    out
}

pub fn format_guide_disk_text(report: &GuideDiskUsageReport) -> String {
    let mut out = String::new();
    out.push_str("💾 Selfware Model Cache & Disk Guard\n");
    out.push_str("──────────────────────────────────────────────────────────────────────\n");
    out.push_str(&format!("  Cache dir:   {}\n", report.boot_cache_dir));
    if report.disk_measured {
        out.push_str(&format!(
            "  Free space:  {:.1} GiB ({} MiB · protected reserve: {:.1} GiB)\n",
            report.disk_available_mb as f64 / 1024.0,
            report.disk_available_mb,
            report.min_free_disk_reserve_mb as f64 / 1024.0
        ));
    } else {
        out.push_str("  Free space:  unmeasured\n");
    }
    out.push_str(&format!(
        "  Cached GGUF: {} MiB across {} file(s) ({} MiB reclaimable from unused models)\n",
        report.total_cached_mb,
        report.files.len(),
        report.reclaimable_unused_mb
    ));
    if report.session_logs_bytes > 0 || report.audit_logs_bytes > 0 {
        out.push_str(&format!(
            "  Runtime log: {} MiB session_logs + {} MiB audit (`selfware guide --clean logs`)\n",
            report.session_logs_mb, report.audit_logs_mb
        ));
    }

    if report.files.is_empty() {
        out.push_str("  (No `.gguf` models currently cached on disk.)\n");
    } else {
        for f in &report.files {
            let tag = if f.is_active { "[ACTIVE]" } else { "[UNUSED]" };
            let slug_label = f.slug.unwrap_or("custom");
            out.push_str(&format!(
                "  - {:<10} {:>6} MiB  {:<42} {}\n",
                tag, f.size_mb, f.file_name, slug_label
            ));
        }
        out.push_str(
            "  Reclaim unused models anytime: `selfware guide --clean unused` or `/guide clean unused`",
        );
    }
    out
}

// ---------------------------------------------------------------------------
// Interactive 4-Lesson Enablement Tour
// ---------------------------------------------------------------------------

pub struct GuideTourLesson {
    pub number: usize,
    pub title: &'static str,
    pub body: &'static str,
    pub try_it: &'static str,
}

pub const GUIDE_TOUR_LESSONS: &[GuideTourLesson] = &[
    GuideTourLesson {
        number: 1,
        title: "Execution Modes & Zero-Trust Safety",
        body: "Selfware separates autonomy from safety boundaries:\n\
               • `[normal]` asks before file writes or shell commands.\n\
               • `[auto-edit]` applies workspace edits automatically while confirming shell ops.\n\
               • `[YOLO]` (`--yolo` or `/yolo on`) runs edit+test loops autonomously.\n\
               • Even in `[YOLO]`, protected secrets (`.env`, `~/.ssh`, credentials) remain blocked, and checkout-local `selfware.toml` settings stay inert until you run `selfware trust`.",
        try_it: "In chat: `/mode` or `/permissions` · CLI: `selfware chat --yolo`",
    },
    GuideTourLesson {
        number: 2,
        title: "Keeping Small Models Razor-Sharp (Context Discipline)",
        body: "Quality small models (`1.7B` to `27B`) shine brightest when their context stays clean and focused:\n\
               • Name exact target files or paste the error trace so the model skips blind repo-wide searches.\n\
               • Use `/ctx` to inspect measured token usage and `/compact` after finishing a subtask.\n\
               • Every agent edit is reversible: `/diff` shows uncommitted changes and `/undo` rolls back the last edit.",
        try_it: "In chat: `/ctx`, `/diff`, `/compact`, `/undo`",
    },
    GuideTourLesson {
        number: 3,
        title: "Live Small-Model Switching & Disk Protection",
        body: "Match the model tier to the task without leaving chat or eating SSD space:\n\
               • `gemma` (273 MB) & `lfm3` (954 MB): instant shell helpers, commits & quick questions.\n\
               • `slq` (1.51 GiB): higher-precision structured tool calls on 4-8 GiB laptops.\n\
               • `bonsai` (5.58 GiB, 27B ternary) & `inkling` (9.12 GiB MoE): multi-file coding & reviews.\n\
               • Selfware enforces a 4 GiB free-disk reserve before downloading and lets you delete unused GGUFs in one command.",
        try_it: "In chat: `/guide use lfm3` · `/guide disk` · `/guide clean unused`",
    },
    GuideTourLesson {
        number: 4,
        title: "Your First High-Signal Workflows",
        body: "Start with concrete, verifiable goals so Selfware's verification harness can prove the outcome:\n\
               • Exploration: \"Map the entrypoints of this project and cite key file:line locations.\"\n\
               • Bug Fix:     \"Run the failing test, fix the root cause, and re-run tests to prove it passes.\"\n\
               • Code Review: `/review` to run a grounded citation-checked audit of your current git diff.",
        try_it: "In chat: `/review` or `selfware -p \"Summarize this project's architecture\"`",
    },
];

/// Format all tour lessons (or a single `1..=4` lesson) for `/guide tour [n]`.
pub fn format_guide_tour_text(lesson_filter: Option<usize>, workspace_dir: &Path) -> String {
    let mut out = String::new();
    out.push_str("🎓 Selfware Interactive Enablement Tour\n");
    out.push_str("──────────────────────────────────────────────────────────────────────\n");

    let lessons: Vec<&GuideTourLesson> = match lesson_filter {
        Some(n) => GUIDE_TOUR_LESSONS
            .iter()
            .filter(|l| l.number == n)
            .collect(),
        None => GUIDE_TOUR_LESSONS.iter().collect(),
    };

    if lessons.is_empty() {
        return "Unknown tour lesson number (expected 1, 2, 3, or 4 — e.g. `/guide tour 1`)."
            .to_string();
    }

    for (idx, lesson) in lessons.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "  Lesson {}/{}: {}\n",
            lesson.number,
            GUIDE_TOUR_LESSONS.len(),
            lesson.title
        ));
        for line in lesson.body.lines() {
            out.push_str(&format!("    {line}\n"));
        }
        out.push_str(&format!("    Try it -> {}\n", lesson.try_it));
    }

    if lesson_filter.is_none() || lesson_filter == Some(4) {
        out.push('\n');
        out.push_str("  Tailored Starter Prompts for This Directory:\n");
        for (i, prompt) in workspace_starter_prompts(workspace_dir).iter().enumerate() {
            out.push_str(&format!("    {}. {}\n", i + 1, prompt));
        }
    }
    out.trim_end().to_string()
}

/// Generate 3 starter prompts tailored to the detected project files in `workspace_dir`.
pub fn workspace_starter_prompts(workspace_dir: &Path) -> Vec<String> {
    if workspace_dir.join("Cargo.toml").is_file() {
        vec![
            "\"Summarize the Rust crate architecture in Cargo.toml and src/, citing key modules.\""
                .to_string(),
            "\"Run `cargo check` or unit tests in a module and explain any warnings or edge cases.\""
                .to_string(),
            "`/review` — run a grounded review of uncommitted git changes.".to_string(),
        ]
    } else if workspace_dir.join("package.json").is_file() {
        vec![
            "\"Inspect package.json scripts and summarize the app entrypoints and test setup.\""
                .to_string(),
            "\"Audit recent changes for unhandled async errors or missing TypeScript checks.\""
                .to_string(),
            "`/review` — run a grounded review of uncommitted git changes.".to_string(),
        ]
    } else if workspace_dir.join("pyproject.toml").is_file()
        || workspace_dir.join("requirements.txt").is_file()
    {
        vec![
            "\"Map the Python package layout and show how to run the unit test suite.\""
                .to_string(),
            "\"Check for edge-case bugs or missing error handling in the core module.\""
                .to_string(),
            "`/review` — run a grounded review of uncommitted git changes.".to_string(),
        ]
    } else {
        vec![
            "\"Explore this directory, summarize what is here, and suggest next steps.\""
                .to_string(),
            "\"Scaffold a clean minimal project and verify it runs.\"".to_string(),
            "`/guide models` — compare or switch local pure-Rust small models anytime.".to_string(),
        ]
    }
}

/// Interactive step-by-step tour driven over [`BootIo`] (testable via `ScriptedIo`).
pub fn run_interactive_tour_io(io: &mut dyn BootIo, workspace_dir: &Path) -> Result<()> {
    io.say("");
    io.say("======================================================================");
    io.say("  Step 4: Quick Interactive Tour (4 short cards · Enter=next, q=done)");
    io.say("======================================================================");

    for lesson in GUIDE_TOUR_LESSONS {
        io.say("");
        io.say(&format!(
            "  [{}/{}] {}",
            lesson.number,
            GUIDE_TOUR_LESSONS.len(),
            lesson.title
        ));
        io.say("  --------------------------------------------------------------------");
        for line in lesson.body.lines() {
            io.say(&format!("  {line}"));
        }
        io.say(&format!("  Try it -> {}", lesson.try_it));

        if lesson.number < GUIDE_TOUR_LESSONS.len() {
            let ans = io.ask("  Press [Enter] for next card (or `q` to finish tour): ")?;
            if matches!(ans.to_ascii_lowercase().as_str(), "q" | "quit" | "skip") {
                break;
            }
        }
    }

    io.say("");
    io.say("  Starter prompts tailored to your current directory:");
    for (i, prompt) in workspace_starter_prompts(workspace_dir).iter().enumerate() {
        io.say(&format!("    {}. {}", i + 1, prompt));
    }
    io.say("");
    io.say("  Ready! Run `selfware chat` anytime, or type `/guide` inside chat.");
    Ok(())
}

// ---------------------------------------------------------------------------
// Live Pure-Rust Model Enablement & Honest Round-Trip Verification
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct GuideEnableOutcome {
    pub entry: &'static SmallModelGuideEntry,
    pub model_path: PathBuf,
    pub endpoint_url: String,
    pub scouted: ScoutedEndpoint,
    pub completion_verified: bool,
    pub completion_detail: String,
    pub latency_ms: u64,
    pub config_saved_to: Option<PathBuf>,
}

/// Perform a real `/v1/chat/completions` round-trip probe (`max_tokens: 8`) so
/// the guide never claims a model is ready on `/v1/models` metadata alone (`AGENTS.md` Rule 3).
pub async fn verify_live_completion_roundtrip(
    endpoint_v1: &str,
    model_id: &str,
    timeout: Duration,
) -> Result<(u64, String)> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .context("failed to build HTTP client for live round-trip check")?;

    let url = format!("{}/chat/completions", endpoint_v1.trim_end_matches('/'));
    let body = serde_json::json!({
        "model": model_id,
        "messages": [{"role": "user", "content": "Reply with OK"}],
        "max_tokens": 8,
        "temperature": 0.0,
        "stream": false
    });

    let started = Instant::now();
    let resp = client
        .post(&url)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("POST {url} failed"))?;
    let status = resp.status();
    let payload: serde_json::Value = resp
        .json()
        .await
        .with_context(|| format!("invalid JSON from {url} (HTTP {status})"))?;
    if !status.is_success() {
        bail!("HTTP {status} from {url}: {payload}");
    }
    if model::is_stub_json_value(&payload) {
        bail!("endpoint returned non-neural stub response instead of live model inference");
    }
    let resp_model = payload
        .get("model")
        .and_then(|m| m.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "completion response missing non-empty `model` field (expected `{model_id}`)"
            )
        })?;
    if !crate::boot::endpoint_scout::boot_model_ids_agree(resp_model, model_id) {
        bail!(
            "completion response served model `{resp_model}`, which does not agree with verified model `{model_id}`"
        );
    }
    let choices = payload
        .get("choices")
        .and_then(|c| c.as_array())
        .filter(|arr| !arr.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing non-empty `choices` in completion response"))?;
    let msg = choices[0]
        .get("message")
        .ok_or_else(|| anyhow::anyhow!("missing `choices[0].message` in completion response"))?;
    let content_preview = msg
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .chars()
        .take(32)
        .collect::<String>();
    let has_tool_call = msg
        .get("tool_calls")
        .and_then(|tc| tc.as_array())
        .is_some_and(|arr| {
            arr.iter().any(|tc| {
                tc.get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(|n| n.as_str())
                    .is_some_and(|n| !n.trim().is_empty())
            })
        });
    if content_preview.is_empty() && !has_tool_call {
        bail!("completion response returned blank `choices[0].message.content`");
    }
    let preview = if content_preview.is_empty() {
        "[tool_call]".to_string()
    } else {
        content_preview
    };
    let elapsed_ms = started.elapsed().as_millis() as u64;
    Ok((elapsed_ms, preview))
}

/// Preflight RAM + 4 GiB disk-reserve check, SHA256-verified GGUF download,
/// in-process pure-Rust server startup, live completion verification, and
/// optional config persistence.
pub async fn enable_guide_small_model(
    entry: &'static SmallModelGuideEntry,
    cache_dir: &Path,
    persist_config_path: Option<&Path>,
) -> Result<GuideEnableOutcome> {
    enable_guide_small_model_with_trust(entry, cache_dir, persist_config_path, true).await
}

/// Variant of [`enable_guide_small_model`] allowing callers to control whether
/// `add_trusted_config` is invoked when persisting `persist_config_path`.
pub async fn enable_guide_small_model_with_trust(
    entry: &'static SmallModelGuideEntry,
    cache_dir: &Path,
    persist_config_path: Option<&Path>,
    trust_confirmed: bool,
) -> Result<GuideEnableOutcome> {
    let env = probe_boot_chat_environment(cache_dir);
    let report = assess_guide_catalog(&env);
    let assessment = report
        .models
        .iter()
        .find(|m| m.slug == entry.slug)
        .ok_or_else(|| anyhow::anyhow!("missing catalog assessment for {}", entry.slug))?;

    if !assessment.hardware_fits {
        bail!(
            "`{}` ({}) requires {} MiB usable RAM/VRAM, but this machine measured {} MiB. Pick a smaller tier (`gemma` or `lfm3`) so your system does not swap or stall.",
            entry.slug,
            entry.title,
            assessment.required_ram_mb,
            report.usable_memory_mb
        );
    }
    let env_boot_model = std::env::var("SELFWARE_BOOT_MODEL").ok();
    let explicit_boot_override = if entry
        .model_id
        .eq_ignore_ascii_case(model::SHIPPED_BOOT_MODEL_ID)
        && env_boot_model
            .as_deref()
            .is_some_and(model::is_explicit_custom_boot_gguf_override)
    {
        model::resolve_boot_assistant_override_or_staged(
            cache_dir,
            env_boot_model.as_deref(),
            None,
            None,
            false,
        )?
    } else {
        None
    };

    if explicit_boot_override.is_none() && !assessment.disk_reserve_ok {
        bail!(
            "Disk space guard: downloading `{}` ({} MiB) requires keeping at least {} MiB ({:.1} GiB) free reserve (current free disk: {} MiB). Run `selfware guide --clean unused` first or choose a cached/zero-disk option.",
            entry.slug,
            assessment.additional_download_mb,
            GUIDE_MIN_FREE_DISK_RESERVE_MB,
            GUIDE_MIN_FREE_DISK_RESERVE_MB as f64 / 1024.0,
            report.disk_available_mb
        );
    }

    let (model_path, requested_boot_model_id) = if let Some(override_path) = explicit_boot_override
    {
        (override_path, None)
    } else {
        let spec =
            find_boot_model_spec(entry.model_id).expect("catalog model_id exists in BOOT_MODELS");
        std::fs::create_dir_all(cache_dir)
            .with_context(|| format!("failed to create model cache dir {}", cache_dir.display()))?;
        (
            ensure_model_spec(cache_dir, spec).await?,
            Some(entry.model_id),
        )
    };

    let target_ctx = assessment.context_length;
    let server_snapshot = model::snapshot_active_boot_server();
    let server_url = match ensure_background_boot_server_for_model_with_context_provenance(
        requested_boot_model_id,
        Some(target_ctx),
        false,
    )
    .await
    {
        Ok(url) => url,
        Err(err) => {
            if let Err(rb_err) = model::restore_boot_server_snapshot(&server_snapshot).await {
                return Err(err.context(format!(
                    "previous boot server rollback also failed ({rb_err})"
                )));
            }
            return Err(err);
        }
    };

    if model::active_boot_server_kind() == Some(crate::engine::EngineKind::StubHarness) {
        let mut msg = format!(
            "Refusing optimistic success: `{}` fell back to non-neural StubHarness instead of starting the neural engine.",
            entry.model_id
        );
        if let Err(rb_err) = model::restore_boot_server_snapshot(&server_snapshot).await {
            msg.push_str(&format!(
                " Previous boot server rollback also failed: {rb_err}"
            ));
        }
        bail!("{msg}");
    }

    match verify_and_persist_guide_endpoint(
        entry,
        model_path,
        server_url,
        target_ctx,
        persist_config_path,
        trust_confirmed,
    )
    .await
    {
        Ok(outcome) => Ok(outcome),
        Err(err) => {
            if let Err(rb_err) = model::restore_boot_server_snapshot(&server_snapshot).await {
                return Err(err.context(format!(
                    "previous boot server rollback also failed ({rb_err})"
                )));
            }
            Err(err)
        }
    }
}

pub(crate) fn render_guide_config_for_verified_endpoint(
    card: &crate::boot::cards::RecipeCard,
    verified_served_model: &str,
    server_url: &str,
    live_context_length: Option<usize>,
) -> Result<String> {
    let verified_ctx = live_context_length.filter(|&ctx| ctx > 0);
    let mut rendered = card.render_config(Some(verified_served_model), verified_ctx)?;
    if verified_ctx.is_none() {
        rendered = rendered
            .lines()
            .filter(|line| !line.trim_start().starts_with("context_length ="))
            .collect::<Vec<_>>()
            .join("\n");
        rendered.push('\n');
    }
    if server_url != card.endpoint {
        rendered = rendered.replacen(card.endpoint, server_url, 1);
    }
    Ok(rendered)
}

pub(crate) async fn verify_and_persist_guide_endpoint(
    entry: &'static SmallModelGuideEntry,
    model_path: PathBuf,
    server_url: String,
    target_ctx: usize,
    persist_config_path: Option<&Path>,
    trust_confirmed: bool,
) -> Result<GuideEnableOutcome> {
    let mut scouted = match probe_openai_endpoint(
        &server_url,
        "Pure-Rust Local Guide Engine",
        None,
        Some(entry.model_id),
        Some(target_ctx),
        None,
        Duration::from_secs(5),
    )
    .await
    {
        Some(s) => s,
        None => {
            if let Some(other) = probe_openai_endpoint(
                &server_url,
                "Pure-Rust Local Guide Engine",
                None,
                None,
                None,
                None,
                Duration::from_secs(2),
            )
            .await
            {
                if crate::boot::endpoint_scout::boot_model_ids_agree(&other.model, entry.model_id) {
                    other
                } else {
                    bail!(
                        "Refusing optimistic model switch: endpoint `{server_url}` advertised `/v1/models` id `{}`, which does not agree with requested guide model `{}`.",
                        other.model,
                        entry.model_id
                    );
                }
            } else {
                bail!(
                    "Pure-Rust server started at `{server_url}`, but `/v1/models` verification failed."
                );
            }
        }
    };
    scouted.context_length = scouted.context_length.filter(|&ctx| ctx > 0);

    if !crate::boot::endpoint_scout::boot_model_ids_agree(&scouted.model, entry.model_id) {
        bail!(
            "Refusing optimistic model switch: endpoint `{server_url}` advertised `/v1/models` id `{}`, which does not agree with requested guide model `{}`.",
            scouted.model,
            entry.model_id
        );
    }

    let verified_served_model = scouted.model.clone();
    let (rt_ms, preview) = verify_live_completion_roundtrip(
        &server_url,
        &verified_served_model,
        Duration::from_secs(30),
    )
    .await?;

    let mut saved_path = None;
    if let Some(cfg_target) = persist_config_path {
        let card = find_card(entry.card_name)
            .ok_or_else(|| anyhow::anyhow!("missing recipe card {}", entry.card_name))?;
        let rendered = render_guide_config_for_verified_endpoint(
            card,
            &verified_served_model,
            &server_url,
            scouted.context_length,
        )?;
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            cfg_target,
            &rendered,
            true,
            trust_confirmed,
        )
        .with_context(|| format!("failed to write config to {}", cfg_target.display()))?;
        saved_path = Some(cfg_target.to_path_buf());
    }

    Ok(GuideEnableOutcome {
        entry,
        model_path,
        endpoint_url: server_url,
        scouted,
        completion_verified: true,
        completion_detail: if preview.is_empty() {
            "completion round-trip OK".to_string()
        } else {
            format!("reply={preview:?}")
        },
        latency_ms: rt_ms,
        config_saved_to: saved_path,
    })
}

// ---------------------------------------------------------------------------
// Inline `/guide` Slash Handlers for `selfware chat` & `--tui`
// ---------------------------------------------------------------------------

/// Render read-only or disk-cleanup `/guide` subcommands (`""`, `"models"`,
/// `"tour [1-4]"`, `"disk"`, `"clean <slug|unused>"`).
/// Note: `/guide use <slug>` is handled by [`guide_use_model_for_agent`] so it
/// can also hot-swap the active `Agent` session!
pub async fn guide_slash_text(subcommand: &str, active_model: Option<&str>) -> String {
    let trimmed = subcommand.trim();
    let mut parts = trimmed.split_whitespace();
    let head = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest = parts.collect::<Vec<_>>().join(" ");

    let cache_dir = boot_dir();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    match head.as_str() {
        "" | "overview" | "help" => {
            let env = probe_boot_chat_environment(&cache_dir);
            let report = assess_guide_catalog(&env);
            format_guide_catalog_text(&report, active_model)
        }
        "models" | "catalog" | "fit" | "list" => {
            let env = probe_boot_chat_environment(&cache_dir);
            let report = assess_guide_catalog(&env);
            format_guide_catalog_text(&report, active_model)
        }
        "tour" | "lessons" | "learn" => {
            let filter = if rest.trim().is_empty() {
                None
            } else {
                match rest.trim().parse::<usize>() {
                    Ok(n) => Some(n),
                    Err(_) => {
                        return "Usage: `/guide tour` (all 4 lessons) or `/guide tour <1|2|3|4>`."
                            .to_string();
                    }
                }
            };
            format_guide_tour_text(filter, &cwd)
        }
        "disk" | "storage" | "cache" => {
            let usage = inspect_guide_disk_usage(&cache_dir, active_model);
            format_guide_disk_text(&usage)
        }
        "clean" | "prune" => {
            let target = if rest.trim().is_empty() {
                "unused"
            } else {
                rest.trim()
            };
            match clean_guide_models(&cache_dir, target, active_model) {
                Ok(outcome) => {
                    if outcome.removed_files.is_empty() {
                        if !outcome.skipped_active.is_empty() {
                            format!(
                                "💾 Nothing to remove (kept active model: {}).",
                                outcome.skipped_active.join(", ")
                            )
                        } else {
                            "💾 No matching cached `.gguf` files found to remove.".to_string()
                        }
                    } else {
                        format!(
                            "💾 Reclaimed {} MiB — removed: {}",
                            outcome.reclaimed_mb,
                            outcome.removed_files.join(", ")
                        )
                    }
                }
                Err(e) => format!("⚠️ Disk clean refused: {e}"),
            }
        }
        _ => {
            "Usage: `/guide` | `/guide models` | `/guide use <gemma|lfm3|lfm3-looped|slq|bonsai|inkling>` | `/guide tour [1-4]` | `/guide disk` | `/guide clean [unused|<slug>]`".to_string()
        }
    }
}

/// Parse `/guide use <slug>` (returns `Some(slug_arg)` when the user invoked
/// `/guide use ...` or `/guide enable ...` or `/guide switch ...`).
pub fn parse_guide_use_subcommand(subcommand: &str) -> Option<String> {
    let mut parts = subcommand.split_whitespace();
    let verb = parts.next()?.to_ascii_lowercase();
    if matches!(verb.as_str(), "use" | "enable" | "switch" | "activate") {
        Some(parts.collect::<Vec<_>>().join(" "))
    } else {
        None
    }
}

/// Enable a curated small model and hot-swap it into the active [`crate::agent::Agent`] session.
pub async fn guide_use_model_for_agent(
    agent: &mut crate::agent::Agent,
    slug_query: &str,
) -> Result<(GuideEnableOutcome, String)> {
    let q = slug_query.trim();
    if q.is_empty() {
        bail!(
            "Specify a small model slug: `/guide use gemma`, `/guide use lfm3`, `/guide use lfm3-looped`, `/guide use slq`, `/guide use bonsai`, or `/guide use inkling`."
        );
    }
    let entry = find_guide_model(q).ok_or_else(|| {
        anyhow::anyhow!(
            "Unknown small model `{q}`. Available pure-Rust models: `gemma` (273 MB), `lfm3` (1 GB), `lfm3-looped` (1.42 GiB), `slq` (1.51 GiB), `bonsai` (5.58 GiB), `inkling` (9.12 GiB)."
        )
    })?;

    let cache_dir = boot_dir();
    let outcome = enable_guide_small_model(entry, &cache_dir, None).await?;
    agent.apply_scouted_endpoint(&outcome.scouted)?;
    let ctx_note = match outcome.scouted.context_length.filter(|&ctx| ctx > 0) {
        Some(ctx_len) => format!("ctx {ctx_len}"),
        None => "ctx unverified".to_string(),
    };
    let summary = format!(
        "✅ Activated `{}` ({}) on `{}` ({} · live inference verified in {}ms, {})",
        entry.slug,
        outcome.scouted.model,
        outcome.endpoint_url,
        ctx_note,
        outcome.latency_ms,
        outcome.completion_detail
    );
    Ok((outcome, summary))
}

// ---------------------------------------------------------------------------
// CLI `selfware guide` Command Entrypoint & Interactive Flow
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct GuideCliOptions {
    pub models_only: bool,
    pub tour_only: bool,
    pub disk_only: bool,
    pub clean_target: Option<String>,
    pub use_model: Option<String>,
    pub yes: bool,
    pub launch_chat: bool,
    pub json: bool,
    pub config_path: Option<PathBuf>,
}

/// Structured outcome of `selfware guide` used by `--launch-chat` to keep
/// `GLOBAL_BOOT_SERVER` warm in RAM and hand off straight into interactive chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuideCliRunReport {
    pub setup_ready: bool,
    pub warm_endpoint: Option<String>,
    pub verified_model: Option<String>,
    pub verified_context_length: Option<usize>,
    pub config_saved_to: Option<PathBuf>,
}

impl GuideCliRunReport {
    /// Overlay the warm in-process boot server endpoint, verified model, and
    /// probed context window onto `config` without restarting `GLOBAL_BOOT_SERVER`.
    pub fn apply_keep_warm_to_config(&self, config: &mut crate::config::Config) {
        if let Some(ref ep) = self.warm_endpoint {
            config.endpoint = ep.clone();
        } else if let Some(snap_ep) = crate::boot::model::snapshot_active_boot_server().endpoint_v1
        {
            config.endpoint = snap_ep;
        }
        if let Some(ref m) = self.verified_model {
            config.model = m.clone();
        }
        if let Some(ctx_len) = self.verified_context_length.filter(|&c| c > 0) {
            config.context_length = ctx_len;
            if config.max_tokens >= ctx_len {
                config.max_tokens = (ctx_len / 4).max(256);
            }
        }
        config.sync_default_model_profile();
    }
}

/// Deterministic decision planner for the interactive picker step (unit-testable via `ScriptedIo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuidePickerDecision {
    EnableLocal(&'static str),
    ConfigureCloudFallback(&'static str),
    ManageDisk,
    TourOnly,
    Quit,
}

pub fn parse_picker_choice(
    answer: &str,
    recommended_slug: Option<&str>,
) -> Option<GuidePickerDecision> {
    let trimmed = answer.trim();
    if trimmed.is_empty() {
        return Some(match recommended_slug {
            Some(slug) => GuidePickerDecision::EnableLocal(
                find_guide_model(slug).map(|e| e.slug).unwrap_or("gemma"),
            ),
            None => GuidePickerDecision::ConfigureCloudFallback("openrouter-free"),
        });
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "q" | "quit" | "exit" => Some(GuidePickerDecision::Quit),
        "t" | "tour" => Some(GuidePickerDecision::TourOnly),
        "d" | "disk" | "clean" => Some(GuidePickerDecision::ManageDisk),
        "c" | "cloud" | "openrouter" | "openrouter-free" => Some(
            GuidePickerDecision::ConfigureCloudFallback("openrouter-free"),
        ),
        _ => find_guide_model(&lower).map(|e| GuidePickerDecision::EnableLocal(e.slug)),
    }
}

/// Quietly inspect the user's configured `model` key from `--config` or
/// `~/.config/selfware/config.toml` without emitting `Config::load` warnings.
pub fn peek_configured_model_id(explicit_config: Option<&str>) -> Option<String> {
    if let Ok(env_model) = std::env::var("SELFWARE_MODEL") {
        if !env_model.trim().is_empty() {
            return Some(env_model.trim().to_string());
        }
    }
    let candidates: Vec<PathBuf> = match explicit_config {
        Some(p) => vec![PathBuf::from(p)],
        None => vec![default_config_path(), PathBuf::from("selfware.toml")],
    };
    for path in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
            continue;
        };
        if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
            if !m.trim().is_empty() {
                return Some(m.trim().to_string());
            }
        }
    }
    None
}

/// Execute `selfware guide` from the CLI.
pub async fn run_guide_cli(opts: GuideCliOptions, active_model: Option<&str>) -> Result<()> {
    let _ = run_guide_cli_with_report(opts, active_model).await?;
    Ok(())
}

/// Execute `selfware guide` and return warm handoff metadata for `--launch-chat`.
pub async fn run_guide_cli_with_report(
    opts: GuideCliOptions,
    active_model: Option<&str>,
) -> Result<GuideCliRunReport> {
    let cache_dir = boot_dir();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    if let Some(ref target) = opts.clean_target {
        let outcome = clean_guide_models(&cache_dir, target, active_model)?;
        if opts.json {
            println!("{}", serde_json::to_string_pretty(&outcome)?);
        } else if outcome.removed_files.is_empty() {
            println!("💾 No matching cached `.gguf` files needed removal.");
        } else {
            println!(
                "💾 Reclaimed {} MiB — removed: {}",
                outcome.reclaimed_mb,
                outcome.removed_files.join(", ")
            );
        }
        return Ok(GuideCliRunReport::default());
    }

    if opts.disk_only {
        let usage = inspect_guide_disk_usage(&cache_dir, active_model);
        if opts.json {
            println!("{}", serde_json::to_string_pretty(&usage)?);
        } else {
            println!("{}", format_guide_disk_text(&usage));
        }
        return Ok(GuideCliRunReport::default());
    }

    if opts.models_only {
        let env = probe_boot_chat_environment(&cache_dir);
        let report = assess_guide_catalog(&env);
        if opts.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!("{}", format_guide_catalog_text(&report, active_model));
        }
        return Ok(GuideCliRunReport::default());
    }

    if opts.tour_only {
        if opts.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&crate::cli::tour_cmd::format_walkthrough_json(
                    None, &cwd
                ))?
            );
        } else if std::io::IsTerminal::is_terminal(&std::io::stdin()) && !opts.yes {
            let mut io = StdinIo;
            crate::cli::tour_cmd::run_interactive_walkthrough_io(&mut io, &cwd)?;
        } else {
            println!(
                "{}",
                crate::cli::tour_cmd::format_walkthrough_text(None, &cwd)
            );
        }
        return Ok(GuideCliRunReport::default());
    }

    let target_cfg = opts.config_path.unwrap_or_else(default_config_path);

    if let Some(ref slug_q) = opts.use_model {
        let entry = find_guide_model(slug_q).ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown small model `{slug_q}`. Expected one of: gemma, lfm3, lfm3-looped, slq, bonsai, inkling."
            )
        })?;
        if target_cfg.exists() && !opts.yes && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            let mut io = StdinIo;
            let ans = io.ask(&format!(
                "Overwrite existing config at {}? [Y/n]: ",
                target_cfg.display()
            ))?;
            if matches!(ans.to_ascii_lowercase().as_str(), "n" | "no") {
                if !opts.json {
                    println!("Cancelled — existing config left untouched.");
                }
                return Ok(GuideCliRunReport::default());
            }
        }
        if !opts.json {
            println!(
                "🦊 Enabling `{}` ({}) via pure-Rust engine…",
                entry.slug, entry.title
            );
        }
        let outcome = enable_guide_small_model(entry, &cache_dir, Some(&target_cfg)).await?;
        if opts.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "slug": outcome.entry.slug,
                    "model_id": outcome.entry.model_id,
                    "endpoint": outcome.endpoint_url,
                    "model_path": outcome.model_path,
                    "completion_verified": outcome.completion_verified,
                    "latency_ms": outcome.latency_ms,
                    "config_saved_to": outcome.config_saved_to,
                }))?
            );
        } else {
            println!(
                "✅ Verified `{}` on `{}` in {}ms ({})",
                outcome.entry.model_id,
                outcome.endpoint_url,
                outcome.latency_ms,
                outcome.completion_detail
            );
            if let Some(ref saved) = outcome.config_saved_to {
                println!("   Saved verified config -> {}", saved.display());
            }
        }
        return Ok(GuideCliRunReport {
            setup_ready: outcome.completion_verified,
            warm_endpoint: Some(outcome.endpoint_url),
            verified_model: Some(outcome.scouted.model),
            verified_context_length: outcome.scouted.context_length,
            config_saved_to: outcome.config_saved_to,
        });
    }

    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        bail!(
            "`selfware guide` interactive wizard requires a TTY on stdin. For non-interactive usage, pass `--models [--json]`, `--disk [--json]`, `--tour`, `--clean unused`, or `--use <slug> --yes`."
        );
    }

    let mut io = StdinIo;
    loop {
        let env = probe_boot_chat_environment(&cache_dir);
        let report = assess_guide_catalog(&env);
        io.say("");
        io.say(&format_guide_catalog_text(&report, active_model));
        io.say("");
        let default_label = report
            .recommended_slug
            .as_deref()
            .unwrap_or(report.fallback_card);
        let prompt = format!(
            "  Choose [1-5] model, [C] zero-disk cloud, [D] disk cleanup, [T] tour only, [Q] quit (Enter={default_label}): "
        );
        let ans = io.ask(&prompt)?;
        let Some(decision) = parse_picker_choice(&ans, report.recommended_slug.as_deref()) else {
            io.say(
                "  Unrecognized choice — enter 1-5 (or slug like `lfm3`), `c`, `d`, `t`, or `q`.",
            );
            continue;
        };

        match decision {
            GuidePickerDecision::Quit => {
                io.say("  Exiting guide — no configuration changes made.");
                return Ok(GuideCliRunReport::default());
            }
            GuidePickerDecision::ManageDisk => {
                let usage = inspect_guide_disk_usage(&cache_dir, active_model);
                io.say("");
                io.say(&format_guide_disk_text(&usage));
                if usage.reclaimable_unused_mb > 0 {
                    let clean_ans = io.ask(&format!(
                        "  Delete unused cached models to free {} MiB? [y/N]: ",
                        usage.reclaimable_unused_mb
                    ))?;
                    if matches!(clean_ans.to_ascii_lowercase().as_str(), "y" | "yes") {
                        let cleaned = clean_guide_models(&cache_dir, "unused", active_model)?;
                        io.say(&format!(
                            "  💾 Reclaimed {} MiB ({}).",
                            cleaned.reclaimed_mb,
                            cleaned.removed_files.join(", ")
                        ));
                    }
                }
                continue;
            }
            GuidePickerDecision::TourOnly => {
                run_interactive_tour_io(&mut io, &cwd)?;
                return Ok(GuideCliRunReport::default());
            }
            GuidePickerDecision::ConfigureCloudFallback(card_name) => {
                let card = find_card(card_name)
                    .ok_or_else(|| anyhow::anyhow!("missing card {card_name}"))?;
                if target_cfg.exists() && !opts.yes {
                    let ow = io.ask(&format!(
                        "  Overwrite existing config at {}? [Y/n]: ",
                        target_cfg.display()
                    ))?;
                    if matches!(ow.to_ascii_lowercase().as_str(), "n" | "no") {
                        io.say("  Config write skipped.");
                        if !opts.launch_chat {
                            run_interactive_tour_io(&mut io, &cwd)?;
                        }
                        return Ok(GuideCliRunReport::default());
                    }
                }
                let rendered = card.render_config(None, None)?;
                crate::boot::wizard::write_validated_config_atomically_with_trust(
                    &target_cfg,
                    &rendered,
                    true,
                    true,
                )?;
                io.say(&format!(
                    "  ✅ Wrote zero-disk `{card_name}` config to {}",
                    target_cfg.display()
                ));
                io.say("  Tip: export `SELFWARE_API_KEY=<openrouter-key>` or run `selfware boot` to store it in your OS keyring.");
                if !opts.launch_chat {
                    run_interactive_tour_io(&mut io, &cwd)?;
                }
                return Ok(GuideCliRunReport {
                    setup_ready: true,
                    warm_endpoint: None,
                    verified_model: None,
                    verified_context_length: None,
                    config_saved_to: Some(target_cfg),
                });
            }
            GuidePickerDecision::EnableLocal(slug) => {
                let entry = find_guide_model(slug).expect("decision slug exists");
                let persist_opt = if target_cfg.exists() && !opts.yes {
                    let ow = io.ask(&format!(
                        "  Save verified `{}` config to {}? [Y/n]: ",
                        entry.slug,
                        target_cfg.display()
                    ))?;
                    if matches!(ow.to_ascii_lowercase().as_str(), "n" | "no") {
                        None
                    } else {
                        Some(target_cfg.as_path())
                    }
                } else {
                    Some(target_cfg.as_path())
                };
                io.say(&format!(
                    "  🦊 Preparing `{}` ({}) — verifying SHA256 & starting pure-Rust engine…",
                    entry.slug, entry.title
                ));
                match enable_guide_small_model(entry, &cache_dir, persist_opt).await {
                    Ok(outcome) => {
                        io.say(&format!(
                            "  ✅ Live round-trip verified on `{}` in {}ms ({})",
                            outcome.endpoint_url, outcome.latency_ms, outcome.completion_detail
                        ));
                        if let Some(ref saved) = outcome.config_saved_to {
                            io.say(&format!("  ✅ Config written to {}", saved.display()));
                        }
                        if opts.launch_chat {
                            io.say(
                                "  🚀 Keeping verified local engine warm in RAM and launching interactive chat…",
                            );
                        } else {
                            run_interactive_tour_io(&mut io, &cwd)?;
                        }
                        return Ok(GuideCliRunReport {
                            setup_ready: outcome.completion_verified,
                            warm_endpoint: Some(outcome.endpoint_url),
                            verified_model: Some(outcome.scouted.model),
                            verified_context_length: outcome.scouted.context_length,
                            config_saved_to: outcome.config_saved_to,
                        });
                    }
                    Err(e) => {
                        io.say(&format!("  ⚠️ Enablement failed: {e}"));
                        let retry = io.ask("  Pick another model tier? [Y/n]: ")?;
                        if matches!(retry.to_ascii_lowercase().as_str(), "n" | "no") {
                            return Err(e);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot::chat::{build_boot_chat_environment_from_parts, InstalledLocalRuntimes};
    use crate::boot::wizard::ScriptedIo;

    fn synthetic_env(
        ram_avail_mb: u64,
        ram_measured: bool,
        disk_avail_mb: u64,
        disk_measured: bool,
        boot_dir: &Path,
    ) -> BootChatEnvironment {
        synthetic_env_with_cores(
            12,
            ram_avail_mb,
            ram_measured,
            disk_avail_mb,
            disk_measured,
            boot_dir,
        )
    }

    fn synthetic_env_with_cores(
        cpu_cores: usize,
        ram_avail_mb: u64,
        ram_measured: bool,
        disk_avail_mb: u64,
        disk_measured: bool,
        boot_dir: &Path,
    ) -> BootChatEnvironment {
        let mut hw = crate::engine::hardware_probe::probe_hardware();
        hw.cpu_cores = cpu_cores;
        hw.ram_total_mb = ram_avail_mb.max(4096);
        hw.ram_available_mb = ram_avail_mb;
        hw.ram_available_measured = ram_measured;
        hw.metal_working_set_mb = Some(ram_avail_mb);
        hw.disk_available_mb = if disk_measured {
            Some(disk_avail_mb)
        } else {
            None
        };
        hw.gpus.clear();
        hw.simulated = true;

        let mem = model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: ram_avail_mb,
            system_total_mb: hw.ram_total_mb,
            measured: ram_measured,
        };
        build_boot_chat_environment_from_parts(
            hw,
            mem,
            disk_avail_mb,
            disk_measured,
            boot_dir,
            InstalledLocalRuntimes::default(),
        )
    }

    #[test]
    fn catalog_entries_all_map_to_valid_boot_specs_and_recipe_cards() {
        for entry in SMALL_MODEL_GUIDE_CATALOG {
            assert!(
                find_boot_model_spec(entry.model_id).is_some(),
                "missing BOOT_MODELS spec for {}",
                entry.model_id
            );
            assert!(
                find_card(entry.card_name).is_some(),
                "missing RecipeCard for {}",
                entry.card_name
            );
            assert_eq!(find_guide_model(entry.slug).unwrap().slug, entry.slug);
        }
    }

    #[test]
    fn disk_reserve_blocks_large_download_when_free_disk_under_4gib_cushion() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // Plenty of RAM (16 GiB), but only 5,500 MiB free disk:
        // - gemma (273 MiB + 4096 = 4369 MiB) -> FITS
        // - lfm3 (954 MiB + 4096 = 5050 MiB) -> FITS (highest eligible!)
        // - slq (1515 MiB + 4096 = 5611 MiB) -> BLOCKED by 4 GiB disk reserve
        // - bonsai & inkling -> BLOCKED by 4 GiB disk reserve
        let env = synthetic_env(16_384, true, 5_500, true, tmp.path());
        let report = assess_guide_catalog(&env);
        assert_eq!(report.recommended_slug.as_deref(), Some("lfm3"));

        let slq = report.models.iter().find(|m| m.slug == "slq").unwrap();
        assert!(slq.hardware_fits);
        assert!(!slq.disk_reserve_ok);
        assert!(!slq.eligible);
        assert!(slq.fit_badge.contains("PROTECTED DISK"));
    }

    #[test]
    fn tight_ram_falls_back_to_featherweight_or_cloud_honestly() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // 900 MiB RAM + 20 GiB disk -> only `gemma` (520 MiB req) fits
        let env_900 = synthetic_env(900, true, 20_480, true, tmp.path());
        let rep_900 = assess_guide_catalog(&env_900);
        assert_eq!(rep_900.recommended_slug.as_deref(), Some("gemma"));

        // 300 MiB RAM -> no local model fits, recommends None (fallback openrouter-free)
        let env_300 = synthetic_env(300, true, 20_480, true, tmp.path());
        let rep_300 = assess_guide_catalog(&env_300);
        assert!(rep_300.recommended_slug.is_none());
        assert_eq!(
            parse_picker_choice("", rep_300.recommended_slug.as_deref()),
            Some(GuidePickerDecision::ConfigureCloudFallback(
                "openrouter-free"
            ))
        );
    }

    #[test]
    fn clean_guide_models_removes_unused_ggufs_and_protects_active_model() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let active_file = tmp.path().join(model::LFM3_1GB_MODEL_FILE_NAME);
        let unused_file = tmp.path().join(model::BONSAI_27B_MODEL_FILE_NAME);
        let non_gguf = tmp.path().join("notes.txt");
        std::fs::write(&active_file, vec![0u8; 2048]).unwrap();
        std::fs::write(&unused_file, vec![0u8; 4096]).unwrap();
        std::fs::write(&non_gguf, b"keep me").unwrap();

        let usage_before = inspect_guide_disk_usage(tmp.path(), Some("lfm3-1.7b-gsq-1gb"));
        assert_eq!(usage_before.files.len(), 2);

        // Cleaning active slug directly must refuse
        assert!(clean_guide_models(tmp.path(), "lfm3", Some("lfm3-1.7b-gsq-1gb")).is_err());
        assert!(active_file.exists());

        // Cleaning `unused` removes bonsai, keeps active lfm3 and notes.txt
        let cleaned = clean_guide_models(tmp.path(), "unused", Some("lfm3-1.7b-gsq-1gb")).unwrap();
        assert_eq!(
            cleaned.removed_files,
            vec![model::BONSAI_27B_MODEL_FILE_NAME]
        );
        assert!(active_file.exists());
        assert!(!unused_file.exists());
        assert!(non_gguf.exists());
    }

    #[test]
    fn interactive_tour_runs_cleanly_over_scripted_io() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[package]\nname = \"demo\"\n",
        )
        .unwrap();
        let mut io = ScriptedIo::new(["", "", ""]);
        run_interactive_tour_io(&mut io, tmp.path()).unwrap();
        let joined = io.said.join("\n");
        assert!(joined.contains("Execution Modes & Zero-Trust Safety"));
        assert!(joined.contains("Your First High-Signal Workflows"));
        assert!(joined.contains("Cargo.toml"));
    }

    #[test]
    fn parse_guide_use_subcommand_recognizes_verbs() {
        assert_eq!(
            parse_guide_use_subcommand("use lfm3").as_deref(),
            Some("lfm3")
        );
        assert_eq!(
            parse_guide_use_subcommand("enable gemma").as_deref(),
            Some("gemma")
        );
        assert_eq!(
            parse_guide_use_subcommand("switch bonsai").as_deref(),
            Some("bonsai")
        );
        assert!(parse_guide_use_subcommand("models").is_none());
        assert!(parse_guide_use_subcommand("tour 2").is_none());
    }

    #[test]
    fn cli_clap_schema_with_guide_subcommand_passes_debug_asserts() {
        use clap::{CommandFactory, Parser};
        crate::cli::args::Cli::command().debug_assert();

        let parsed = crate::cli::args::Cli::try_parse_from([
            "selfware",
            "--config",
            "guide_gemma.toml",
            "guide",
            "enable",
            "gemma",
            "--yes",
            "--json",
        ])
        .expect("`selfware guide enable gemma --yes --json` must parse cleanly");
        match parsed.command {
            Some(crate::cli::args::Commands::Guide {
                command: Some(crate::cli::args::GuideCommands::Enable { slug, yes, json }),
                ..
            }) => {
                assert_eq!(slug, "gemma");
                assert!(yes);
                assert!(json);
            }
            other => panic!("unexpected parsed guide command: {other:?}"),
        }
    }

    #[test]
    fn guide_catalog_surfaces_gsq_turboquant_kv_expanded_contexts_and_device_kernels() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let env = synthetic_env(16_384, true, 40_960, true, tmp.path());
        let report = assess_guide_catalog(&env);
        assert!(report.device_kernels.supports_flash_attention_2);
        assert!(report.device_kernels.supports_gsq_salient_kv);
        assert!(report.device_kernels.supports_turboquant_kv);

        for m in &report.models {
            assert!(
                m.kv_compression_vs_f16 >= 3.0,
                "model {} expected >=3.0x compressed KV vs F16, got {}",
                m.slug,
                m.kv_compression_vs_f16
            );
        }
        // On a 16 GiB host, compressed KV expands LFM3/SLQ to 256k and Bonsai/Inkling to 128k!
        let lfm3 = report.models.iter().find(|m| m.slug == "lfm3").unwrap();
        let slq = report.models.iter().find(|m| m.slug == "slq").unwrap();
        let bonsai = report.models.iter().find(|m| m.slug == "bonsai").unwrap();
        let inkling = report.models.iter().find(|m| m.slug == "inkling").unwrap();
        assert_eq!(lfm3.context_length, model::LFM3_CTX_256K);
        assert_eq!(slq.context_length, model::LFM3_CTX_256K);
        assert_eq!(bonsai.context_length, model::BONSAI_CTX_128K);
        assert_eq!(inkling.context_length, model::INKLING_CTX_128K);

        let rendered = format_guide_catalog_text(&report, None);
        assert!(rendered.contains("Kernels:"));
        assert!(rendered.contains("vs F16"));

        // On a 4-core CPU-only VM (e.g. GitHub Actions runner), LFM3/SLQ still expand to 256k,
        // while 27B/Mini models honestly report `hardware_fits == false` without inflating context.
        let env_4core = synthetic_env_with_cores(4, 16_384, true, 40_960, true, tmp.path());
        let rep_4core = assess_guide_catalog(&env_4core);
        let lfm3_4c = rep_4core.models.iter().find(|m| m.slug == "lfm3").unwrap();
        let bonsai_4c = rep_4core
            .models
            .iter()
            .find(|m| m.slug == "bonsai")
            .unwrap();
        assert_eq!(lfm3_4c.context_length, model::LFM3_CTX_256K);
        assert!(!bonsai_4c.hardware_fits);
        assert_eq!(bonsai_4c.context_length, model::BONSAI_CTX_32K);
    }

    #[test]
    fn guide_disk_reports_and_cleans_companion_runtime_logs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let boot_dir = tmp.path().join("boot");
        let sess_dir = tmp.path().join("session_logs");
        let audit_dir = tmp.path().join("audit");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::fs::create_dir_all(&sess_dir).unwrap();
        std::fs::create_dir_all(&audit_dir).unwrap();

        for i in 0..25 {
            std::fs::write(
                sess_dir.join(format!("sess-{i:03}.jsonl")),
                vec![b's'; 4096],
            )
            .unwrap();
        }
        for i in 1..=20 {
            std::fs::write(
                audit_dir.join(format!("2025-01-{i:02}.jsonl")),
                vec![b'a'; 4096],
            )
            .unwrap();
        }

        let before = inspect_guide_disk_usage(&boot_dir, None);
        assert_eq!(before.session_logs_bytes, 25 * 4096);
        assert_eq!(before.audit_logs_bytes, 20 * 4096);

        let cleaned = clean_guide_models(&boot_dir, "logs", None).unwrap();
        assert_eq!(cleaned.reclaimed_bytes, (5 + 6) * 4096);

        let after = inspect_guide_disk_usage(&boot_dir, None);
        assert_eq!(after.session_logs_bytes, 20 * 4096);
        assert_eq!(after.audit_logs_bytes, 14 * 4096);
    }

    #[test]
    fn write_validated_config_atomically_refuses_symlinks_and_enforces_disk_reserve() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let card = find_card("local-bundled").expect("local-bundled card");
        let body = card.render_config(None, None).expect("render card");

        let normal_path = tmp.path().join("nested").join("selfware.toml");
        crate::boot::wizard::write_validated_config_atomically(&normal_path, &body)
            .expect("normal atomic write");
        assert!(normal_path.is_file());

        #[cfg(unix)]
        {
            let target = tmp.path().join("target.toml");
            std::fs::write(&target, "placeholder").unwrap();
            let link = tmp.path().join("link.toml");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let err = crate::boot::wizard::write_validated_config_atomically(&link, &body)
                .expect_err("symlink config target must be refused");
            assert!(err.to_string().contains("symlink"), "{err}");
        }

        // Rule 5 disk reserve helper: uncached cohort model with < 4 GiB post-download fails closed,
        // unmeasured disk fails closed, cached model passes.
        let bonsai = find_boot_model_spec(model::BONSAI_27B_MODEL_ID).unwrap();
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, false, 6_000, true)
                .is_err()
        );
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, false, 20_000, false)
                .is_err()
        );
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, true, 500, true).is_ok()
        );
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, true, 500, false).is_err(),
            "cached model with unmeasured free disk must fail closed"
        );
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, true, 32, true).is_err(),
            "cached model with < 64 MiB free scratch disk must fail closed"
        );
        assert!(
            model::check_download_disk_reserve_with_measurement(bonsai, false, 15_000, true)
                .is_ok()
        );

        // Cached GGUF with unmeasured free disk must NEVER be eligible or badged READY ON DISK / FITS.
        let unmeasured_boot = tempfile::tempdir().expect("tempdir");
        let mut unmeasured_env = crate::boot::chat::build_boot_chat_environment_from_parts(
            crate::engine::hardware_probe::HardwareProfile::from_json_str(
                r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":14,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":56000,"ram_available_measured":true,"gpus":[]}"#,
            )
            .unwrap(),
            crate::boot::model::BootMemorySnapshot {
                selfware_rss_mb: 48,
                llama_server_pid: None,
                llama_server_rss_mb: None,
                llama_server_ctx: None,
                combined_rss_mb: 48,
                system_available_mb: 56_000,
                system_total_mb: 65_536,
                measured: true,
            },
            0,
            false,
            unmeasured_boot.path(),
            crate::boot::chat::InstalledLocalRuntimes::default(),
        );
        if let Some(lfm3_looped_spec) = find_boot_model_spec(model::LFM3_LOOPED_MODEL_ID) {
            if !unmeasured_env
                .tiers
                .iter()
                .any(|t| t.spec.id == lfm3_looped_spec.id)
            {
                unmeasured_env
                    .tiers
                    .push(crate::boot::chat::CohortTierAssessment {
                        spec: lfm3_looped_spec,
                        context_length: 131_072,
                        readiness: unmeasured_env.tiers[0].readiness.clone(),
                        cached_on_disk: true,
                        hardware_fits: true,
                    });
            }
        }
        for tier in &mut unmeasured_env.tiers {
            tier.cached_on_disk = true;
        }
        let unmeasured_report = assess_guide_catalog(&unmeasured_env);
        assert!(
            unmeasured_report.recommended_slug.is_none(),
            "unmeasured free disk must not recommend any local download/cached tier"
        );
        for row in &unmeasured_report.models {
            assert!(row.cached_on_disk);
            assert!(!row.disk_measured);
            assert!(!row.disk_reserve_ok);
            assert!(!row.eligible);
            assert!(
                row.fit_badge.contains("UNMEASURED FREE DISK"),
                "expected UNMEASURED FREE DISK badge, got {}",
                row.fit_badge
            );
            assert!(!row.fit_badge.contains("READY ON DISK"));
            assert!(!row.fit_badge.contains("FITS"));
        }
    }

    #[test]
    fn write_validated_config_preserves_existing_safety_allowed_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("selfware.toml");
        let existing = r#"endpoint = "https://openrouter.ai/api/v1"
model = "old-model"

[safety]
allowed_paths = ["./**", "/Users/ivo/projects/**"]
strict_permissions = true
"#;
        std::fs::write(&cfg_path, existing).unwrap();

        let card = find_card("local-lfm3-64k").expect("lfm3 card");
        let new_body = card.render_config(None, None).expect("render lfm3");
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            &cfg_path, &new_body, true, false,
        )
        .expect("preserve-safety atomic write");

        let written = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(
            written.contains("/Users/ivo/projects/**"),
            "existing allowed_paths must be preserved: {written}"
        );
        assert!(
            written.contains("strict_permissions = true"),
            "existing [safety] fields must be preserved: {written}"
        );
        assert!(
            written.contains("lfm3-1.7b-gsq-64k"),
            "updated model must be written: {written}"
        );
    }

    #[test]
    fn clean_guide_models_refuses_uncached_active_model_deletion() {
        let tmp = tempfile::tempdir().expect("tempdir");
        // Empty cache dir (no .gguf present) and even non-existent cache dir must refuse
        // deleting the active model by id or slug.
        for target in ["boot-assistant", "gemma"] {
            let err = clean_guide_models(tmp.path(), target, Some("boot-assistant"))
                .expect_err("deleting uncached active model must fail");
            assert!(
                err.to_string().contains("active session model"),
                "unexpected error for `{target}`: {err}"
            );
            let missing_dir = tmp.path().join("missing_boot");
            let err_missing = clean_guide_models(&missing_dir, target, Some("boot-assistant"))
                .expect_err("deleting active model in missing dir must fail");
            assert!(
                err_missing.to_string().contains("active session model"),
                "unexpected error for `{target}` in missing dir: {err_missing}"
            );
        }
        assert!(clean_target_matches_active(
            "boot-assistant",
            Some("boot-assistant")
        ));
        assert!(clean_target_matches_active("gemma", Some("boot-assistant")));
        assert!(!clean_target_matches_active(
            "bonsai",
            Some("boot-assistant")
        ));
        assert!(!clean_target_matches_active(
            "unused",
            Some("boot-assistant")
        ));
    }

    #[test]
    fn clean_guide_models_and_disk_usage_protect_context_tagged_aliases() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let slq_file = tmp.path().join(model::LFM3_SLQ_MODEL_FILE_NAME);
        let bonsai_file = tmp.path().join(model::BONSAI_27B_MODEL_FILE_NAME);
        let inkling_file = tmp.path().join(model::INKLING_2_MINI_MODEL_FILE_NAME);
        let gemma_file = tmp.path().join(model::MODEL_FILE_NAME);

        // Partial/custom GGUF payloads sharing spec.file_name (size != spec.size_bytes).
        let gguf_hdr = b"GGUF\x03\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00";
        std::fs::write(&slq_file, gguf_hdr).unwrap();
        std::fs::write(&bonsai_file, gguf_hdr).unwrap();
        std::fs::write(&inkling_file, gguf_hdr).unwrap();
        std::fs::write(&gemma_file, gguf_hdr).unwrap();

        for (active_alias, clean_slug, expected_file, expected_id) in [
            (
                "local-lfm3-slq-128k",
                "slq",
                model::LFM3_SLQ_MODEL_FILE_NAME,
                "lfm3-1.7b-gsq-slq",
            ),
            (
                "local-bonsai-64k",
                "bonsai",
                model::BONSAI_27B_MODEL_FILE_NAME,
                model::BONSAI_27B_MODEL_ID,
            ),
            (
                "local-inkling-128k",
                "inkling",
                model::INKLING_2_MINI_MODEL_FILE_NAME,
                model::INKLING_2_MINI_MODEL_ID,
            ),
            (
                "functiongemma-270m-it",
                "gemma",
                model::MODEL_FILE_NAME,
                model::SHIPPED_BOOT_MODEL_ID,
            ),
        ] {
            assert!(
                clean_target_matches_active(clean_slug, Some(active_alias)),
                "clean_target_matches_active({clean_slug}, {active_alias}) must be true"
            );
            let usage = inspect_guide_disk_usage(tmp.path(), Some(active_alias));
            let entry = usage
                .files
                .iter()
                .find(|f| f.file_name == expected_file)
                .expect("cached entry present");
            assert_eq!(entry.slug, Some(clean_slug));
            assert_eq!(entry.model_id, Some(expected_id));
            assert!(
                entry.is_active,
                "partial/custom GGUF for {active_alias} must report is_active=true"
            );
            assert!(
                !entry.matches_known_spec_size,
                "16-byte stub must report matches_known_spec_size=false"
            );

            let err = clean_guide_models(tmp.path(), clean_slug, Some(active_alias))
                .expect_err("direct clean of active alias must fail");
            assert!(
                err.to_string().contains("active session model"),
                "unexpected error for `{active_alias}`: {err}"
            );
        }

        // Cleaning `unused` with `local-bonsai-64k` active keeps bonsai and deletes others.
        let outcome = clean_guide_models(tmp.path(), "unused", Some("local-bonsai-64k")).unwrap();
        assert_eq!(
            outcome.skipped_active,
            vec![model::BONSAI_27B_MODEL_FILE_NAME]
        );
        assert!(bonsai_file.exists());
        assert!(!slq_file.exists());
        assert!(!inkling_file.exists());
        assert!(!gemma_file.exists());
    }

    #[test]
    fn assess_guide_catalog_fits_bonsai_on_discrete_8gb_vram_with_4gb_host_ram() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let hw = crate::engine::hardware_probe::HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"AMD Ryzen 7 7700X","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":4096,"ram_available_measured":true,"cuda_driver_version":[12,4],"vulkan_available":true,"gpus":[{"vendor":"Nvidia","name":"NVIDIA GeForce RTX 4060","vram_total_mb":8192,"vram_free_mb":8192,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .expect("parse 8gb-rtx4060-windows hardware profile");
        let mem = crate::boot::model::BootMemorySnapshot {
            selfware_rss_mb: 64,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 64,
            system_available_mb: 4_096,
            system_total_mb: 16_384,
            measured: true,
        };
        let env = crate::boot::chat::build_boot_chat_environment_from_parts(
            hw,
            mem,
            51_200,
            true,
            tmp.path(),
            crate::boot::chat::InstalledLocalRuntimes::default(),
        );
        let report = assess_guide_catalog(&env);
        let bonsai = report.models.iter().find(|m| m.slug == "bonsai").unwrap();
        let inkling = report.models.iter().find(|m| m.slug == "inkling").unwrap();
        assert!(
            bonsai.hardware_fits,
            "8 GiB discrete VRAM + 4 GiB host RAM must fit bonsai: {bonsai:?}"
        );
        assert!(bonsai.eligible);
        assert!(!inkling.hardware_fits);
        assert_eq!(report.recommended_slug.as_deref(), Some("bonsai"));
    }

    #[tokio::test]
    async fn verify_and_persist_guide_endpoint_enforces_model_agreement_and_honest_context() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        async fn spawn_mock_guide_server(
            models_id: &'static str,
            models_ctx: Option<usize>,
            props_ctx: Option<usize>,
            completion_model: &'static str,
        ) -> (String, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = tokio::spawn(async move {
                for _ in 0..8 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        match models_ctx {
                            Some(ctx) => format!(
                                r#"{{"object":"list","data":[{{"id":"{models_id}","owned_by":"selfware-rust-native","context_length":{ctx}}}]}}"#
                            ),
                            None => format!(
                                r#"{{"object":"list","data":[{{"id":"{models_id}","owned_by":"selfware-rust-native"}}]}}"#
                            ),
                        }
                    } else if req.starts_with("GET /health") {
                        format!(
                            r#"{{"status":"ok","model":"{models_id}","engine":"selfware-rust-native","slots_idle":1}}"#
                        )
                    } else if req.starts_with("GET /props") {
                        match props_ctx {
                            Some(ctx) => {
                                format!(r#"{{"default_generation_settings":{{"n_ctx":{ctx}}}}}"#)
                            }
                            None => r#"{}"#.to_string(),
                        }
                    } else {
                        format!(
                            r#"{{"id":"cmpl-1","object":"chat.completion","model":"{completion_model}","choices":[{{"index":0,"message":{{"role":"assistant","content":"OK"}}}}]}}"#
                        )
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            (format!("http://127.0.0.1:{port}/v1"), handle)
        }

        let entry = find_guide_model("gemma").expect("gemma entry");
        let tmp = tempfile::tempdir().unwrap();
        let dummy_model = tmp.path().join("dummy.gguf");

        // 1. `/v1/models` row disagrees with requested `entry.model_id` (`models.first()` fallback) -> fails closed!
        let (bad_url, bad_srv) =
            spawn_mock_guide_server("qwen2.5-coder-7b", Some(32_768), None, "qwen2.5-coder-7b")
                .await;
        let bad_cfg = tmp.path().join("bad.toml");
        let err = verify_and_persist_guide_endpoint(
            entry,
            dummy_model.clone(),
            bad_url,
            32_768,
            Some(&bad_cfg),
            false,
        )
        .await
        .expect_err("disagreeing /v1/models id must refuse enable");
        assert!(
            err.to_string().contains("qwen2.5-coder-7b"),
            "unexpected error: {err}"
        );
        assert!(!bad_cfg.exists(), "refused enable must not persist config");
        bad_srv.abort();

        // 2. Completion response returns a disagreeing `model` -> fails closed!
        let (mismatch_url, mismatch_srv) = spawn_mock_guide_server(
            "FunctionGemma 270M IT",
            Some(32_768),
            None,
            "qwen2.5-coder-7b",
        )
        .await;
        let err_cmpl = verify_and_persist_guide_endpoint(
            entry,
            dummy_model.clone(),
            mismatch_url,
            32_768,
            None,
            false,
        )
        .await
        .expect_err("disagreeing completion model must fail closed");
        assert!(
            err_cmpl.to_string().contains("does not agree"),
            "unexpected error: {err_cmpl}"
        );
        mismatch_srv.abort();

        // 3. Agreed native stem/name with `context_length: None` (neither `/v1/models` nor `/props` reports `n_ctx`)
        //    preserves `scouted.model` verbatim, keeps `scouted.context_length == None`, and omits `context_length` from persisted TOML!
        let (no_ctx_url, no_ctx_srv) =
            spawn_mock_guide_server("FunctionGemma 270M IT", None, None, "FunctionGemma 270M IT")
                .await;
        let no_ctx_cfg = tmp.path().join("no_ctx.toml");
        let outcome_no_ctx = verify_and_persist_guide_endpoint(
            entry,
            dummy_model.clone(),
            no_ctx_url,
            32_768,
            Some(&no_ctx_cfg),
            false,
        )
        .await
        .expect(
            "agreed model without reported n_ctx must succeed without fabricating context_length",
        );
        assert_eq!(outcome_no_ctx.scouted.model, "FunctionGemma 270M IT");
        assert_eq!(outcome_no_ctx.scouted.context_length, None);
        assert!(outcome_no_ctx.completion_verified);
        let written_no_ctx = std::fs::read_to_string(&no_ctx_cfg).unwrap();
        assert!(
            !written_no_ctx.contains("context_length ="),
            "unprobed context_length must not be persisted: {written_no_ctx}"
        );
        no_ctx_srv.abort();

        // 4. Positive `/props` `n_ctx` (`16_384`) IS persisted verbatim instead of `target_ctx` (`32_768`).
        let (props_url, props_srv) = spawn_mock_guide_server(
            "FunctionGemma 270M IT",
            None,
            Some(16_384),
            "FunctionGemma 270M IT",
        )
        .await;
        let props_cfg = tmp.path().join("props_ctx.toml");
        let outcome_props = verify_and_persist_guide_endpoint(
            entry,
            dummy_model,
            props_url,
            32_768,
            Some(&props_cfg),
            false,
        )
        .await
        .expect("positive /props n_ctx must succeed and persist live window");
        assert_eq!(outcome_props.scouted.context_length, Some(16_384));
        let written_props = std::fs::read_to_string(&props_cfg).unwrap();
        assert!(
            written_props.contains("context_length = 16384"),
            "live /props n_ctx must be persisted: {written_props}"
        );
        props_srv.abort();
    }

    #[tokio::test]
    async fn verify_and_persist_guide_endpoint_accepts_agreeing_spec_alias_on_cold_retry_probe() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // First `/health` returns 503 (cold engine warming up during probe 1), so
        // `probe_openai_endpoint(..., Some(entry.model_id))` returns `None`. Second
        // `/health` during the unscoped retry returns 200 with spec alias
        // `"FunctionGemma 270M IT"`, which agrees with `"boot-assistant"` via
        // `boot_model_ids_agree` and must succeed rather than falsely claiming mismatch.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let health_hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&health_hits);
        let srv = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    let body = r#"{"object":"list","data":[{"id":"FunctionGemma 270M IT","owned_by":"selfware-rust-native","context_length":32768}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.starts_with("GET /health") {
                    if hits_bg.fetch_add(1, Ordering::SeqCst) == 0 {
                        let body = r#"{"status":"loading"}"#;
                        format!(
                            "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        let body = r#"{"status":"ok","model":"FunctionGemma 270M IT","engine":"selfware-rust-native","slots_idle":1}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                } else {
                    let body = r#"{"id":"cmpl-1","object":"chat.completion","model":"FunctionGemma 270M IT","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let entry = find_guide_model("gemma").expect("gemma entry");
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("cold_retry.toml");
        let outcome = verify_and_persist_guide_endpoint(
            entry,
            tmp.path().join("dummy.gguf"),
            format!("http://127.0.0.1:{port}/v1"),
            32_768,
            Some(&cfg_path),
            false,
        )
        .await
        .expect("cold-retry unscoped probe returning agreeing spec alias must succeed");

        assert!(health_hits.load(Ordering::SeqCst) >= 2);
        assert_eq!(outcome.scouted.model, "FunctionGemma 270M IT");
        assert_eq!(outcome.scouted.context_length, Some(32_768));
        assert!(outcome.completion_verified);
        assert!(cfg_path.exists());
        srv.abort();
    }

    #[tokio::test]
    async fn verify_live_completion_roundtrip_rejects_redirect_missing_model_and_blank_content() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. HTTP 307 redirect must fail closed without following target
        let r_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let r_addr = r_listener.local_addr().unwrap();
        let redir_hit = Arc::new(AtomicBool::new(false));
        let redir_hit_bg = Arc::clone(&redir_hit);
        let r_srv = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = r_listener.accept().await else {
                    break;
                };
                let hit = Arc::clone(&redir_hit_bg);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("POST /v1/chat/completions") {
                        let resp = format!(
                            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{r_addr}/evil/chat/completions\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else {
                        hit.store(true, Ordering::SeqCst);
                        let _ = stream
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                            .await;
                    }
                });
            }
        });
        assert!(verify_live_completion_roundtrip(
            &format!("http://{r_addr}/v1"),
            "boot-assistant",
            Duration::from_secs(2),
        )
        .await
        .is_err());
        assert!(!redir_hit.load(Ordering::SeqCst));
        r_srv.abort();

        // 2. Missing `model` field and whitespace-only `content` must both fail closed
        for body in [
            r#"{"id":"c1","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#,
            r#"{"id":"c2","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":"   \n\t"}}]}"#,
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let body_s = body.to_string();
            let srv = tokio::spawn(async move {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body_s}",
                        body_s.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            assert!(
                verify_live_completion_roundtrip(
                    &format!("http://{addr}/v1"),
                    "boot-assistant",
                    Duration::from_secs(2),
                )
                .await
                .is_err(),
                "expected failure for payload `{body}`"
            );
            srv.abort();
        }
    }

    #[tokio::test]
    async fn guide_enable_unknown_slug_lists_lfm3_looped() {
        let tmp = tempfile::tempdir().unwrap();
        let err = run_guide_cli(
            GuideCliOptions {
                use_model: Some("nonexistent-slug".to_string()),
                config_path: Some(tmp.path().join("config.toml")),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("unknown slug must fail closed");
        let msg = err.to_string();
        assert!(
            msg.contains("lfm3-looped"),
            "unknown-slug diagnostic must include lfm3-looped: {msg}"
        );

        let clean_err = clean_guide_models(tmp.path(), "nonexistent-slug", None)
            .expect_err("unknown clean slug must fail closed");
        assert!(
            clean_err.to_string().contains("lfm3-looped"),
            "unknown clean slug diagnostic must include lfm3-looped: {clean_err}"
        );
    }

    #[test]
    fn guide_launch_chat_flag_parses_and_keep_warm_report_overlays_config() {
        use crate::cli::args::{Cli, Commands};
        use clap::Parser;

        let parsed = Cli::try_parse_from([
            "selfware",
            "guide",
            "--use",
            "lfm3",
            "--yes",
            "--launch-chat",
        ])
        .unwrap();
        match parsed.command {
            Some(Commands::Guide {
                use_model,
                yes,
                launch_chat,
                ..
            }) => {
                assert_eq!(use_model.as_deref(), Some("lfm3"));
                assert!(yes);
                assert!(launch_chat);
            }
            other => panic!("expected Commands::Guide, got {other:?}"),
        }

        let report = GuideCliRunReport {
            setup_ready: true,
            warm_endpoint: Some("http://127.0.0.1:49887/v1".to_string()),
            verified_model: Some("lfm3-1.7b-gsq-64k".to_string()),
            verified_context_length: Some(65_536),
            config_saved_to: None,
        };
        let mut cfg = crate::config::Config::default();
        report.apply_keep_warm_to_config(&mut cfg);
        assert_eq!(cfg.endpoint, "http://127.0.0.1:49887/v1");
        assert_eq!(cfg.model, "lfm3-1.7b-gsq-64k");
        assert_eq!(cfg.context_length, 65_536);
        assert_eq!(
            cfg.resolve_model(None).map(|p| p.endpoint.as_str()),
            Some("http://127.0.0.1:49887/v1")
        );
    }
}
