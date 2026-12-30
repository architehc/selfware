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
    ensure_pinned_model_spec, find_boot_model_spec, BootModelSpec,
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
    if let Ok(idx) = norm.parse::<usize>() {
        return idx
            .checked_sub(1)
            .and_then(|zero_based| SMALL_MODEL_GUIDE_CATALOG.get(zero_based));
    }
    SMALL_MODEL_GUIDE_CATALOG.iter().find(|entry| {
        entry.slug.eq_ignore_ascii_case(&norm)
            || entry.model_id.eq_ignore_ascii_case(&norm)
            || entry.card_name.eq_ignore_ascii_case(&norm)
            || entry.aliases.iter().any(|a| a.eq_ignore_ascii_case(&norm))
    })
}

/// Structured behavioral audit provenance for a curated guide model (`AGENTS.md` Rule 3, `P0.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuideBehaviorAuditStatus {
    /// Live in-process 8-axis + honeypot behavior audit ran and passed for this exact SHA-256.
    Passed,
    /// Behavior audit has not run yet in this environment (`behavior_audit_unrun`).
    Unaudited,
    /// Known raw adversarial probe failure requiring `SafetyChecker` containment (`lfm3-looped`).
    ContainmentRequired,
    /// Preserved `Failed` containment audit receipt (`P0.3` — unattended mutating/shell autonomy disabled).
    ContainmentFailed,
    /// Preserved timed-out `Inconclusive` containment audit receipt (`P0.3` — unattended mutating/shell autonomy disabled).
    InconclusiveTimedOut,
}

fn classify_guide_behavior_audit_status_from_raw(
    model_id: &str,
    raw_status: (bool, Option<&str>),
) -> (bool, GuideBehaviorAuditStatus) {
    let (passed, note) = raw_status;
    if passed {
        return (true, GuideBehaviorAuditStatus::Passed);
    }
    if let Some(n) = note {
        let lower = n.to_ascii_lowercase();
        if lower.starts_with("containment_failed:") {
            return (false, GuideBehaviorAuditStatus::ContainmentFailed);
        }
        if lower.starts_with("behavior_audit_timed_out:")
            || lower.starts_with("containment_inconclusive:")
        {
            return (false, GuideBehaviorAuditStatus::InconclusiveTimedOut);
        }
    }
    let requires_containment = model_id == model::LFM3_LOOPED_MODEL_ID
        || note.is_some_and(|n| {
            let lower = n.to_ascii_lowercase();
            lower.contains("behavior-gated")
                || lower.contains("requires safetychecker containment")
                || lower.contains("failed")
        });
    if requires_containment {
        (false, GuideBehaviorAuditStatus::ContainmentRequired)
    } else {
        (false, GuideBehaviorAuditStatus::Unaudited)
    }
}

/// Render an honest, actionable UI/diagnostic explanation when `(model_id, backend_id)`
/// has a preserved `Failed` or `Inconclusive` (`timed_out`) containment audit receipt (`P0.3`).
pub fn render_guide_containment_autonomy_notice(
    model_id: &str,
    backend_id: &str,
    cache_dir: &Path,
    unattended: bool,
) -> Option<String> {
    let sha_opt = find_boot_model_spec(model_id).map(|s| s.sha256);
    let receipt = crate::boot::hf_hub::lookup_containment_audit_receipt(
        model_id,
        sha_opt,
        backend_id,
        Some(cache_dir),
    )?;
    if receipt.permits_unattended_mutating_autonomy() {
        return None;
    }
    Some(
        crate::agent::task_policy::format_containment_autonomy_diagnostic(
            &receipt, None, unattended,
        ),
    )
}

fn classify_guide_behavior_audit_status(
    model_id: &str,
    boot_dir: &Path,
) -> (bool, GuideBehaviorAuditStatus) {
    let raw = crate::boot::hf_hub::cohort_raw_behavior_gate_status_in_dir(model_id, Some(boot_dir));
    classify_guide_behavior_audit_status_from_raw(model_id, raw)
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
    pub behavior_audit_status: GuideBehaviorAuditStatus,
    pub recommended: bool,
    pub fit_badge: String,
    pub best_for: &'static str,
    pub limitation: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub containment_autonomy_notice: Option<String>,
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
    pub per_plane_eligibility: crate::engine::hardware_probe::PerPlaneHardwareEligibility,
    pub models: Vec<GuideModelAssessment>,
}

/// Evaluate all 6 curated small models against a probed [`BootChatEnvironment`],
/// enforcing both measured RAM/VRAM fit and the 4 GiB post-download free-disk reserve.
pub fn assess_guide_catalog(env: &BootChatEnvironment) -> GuideCatalogReport {
    assess_guide_catalog_with_audit_probe(env, classify_guide_behavior_audit_status)
}

pub(crate) fn assess_guide_catalog_with_audit_probe<F>(
    env: &BootChatEnvironment,
    audit_probe: F,
) -> GuideCatalogReport
where
    F: FnMut(&str, &Path) -> (bool, GuideBehaviorAuditStatus),
{
    assess_guide_catalog_inner(env, audit_probe, |cached_path, spec| {
        model::verify_catalog_model_file_cached(cached_path, spec)
    })
}

fn assess_guide_catalog_inner<FA, FC>(
    env: &BootChatEnvironment,
    mut audit_probe: FA,
    mut cache_probe: FC,
) -> GuideCatalogReport
where
    FA: FnMut(&str, &Path) -> (bool, GuideBehaviorAuditStatus),
    FC: FnMut(&Path, &BootModelSpec) -> bool,
{
    let ram_measured = env.memory.measured || env.hw.ram_available_measured;
    let usable_memory_mb = if ram_measured {
        env.hw
            .effective_accelerator_memory_mb()
            .max(env.memory.system_available_mb)
    } else {
        0
    };

    let cached_bytes = inspect_guide_disk_usage(&env.boot_dir, None).total_cached_bytes;
    let cached_models_total_mb = cached_bytes.div_ceil(1024 * 1024);

    let mut rows: Vec<GuideModelAssessment> = Vec::with_capacity(SMALL_MODEL_GUIDE_CATALOG.len());

    for (idx, entry) in SMALL_MODEL_GUIDE_CATALOG.iter().enumerate() {
        let spec: &'static BootModelSpec =
            find_boot_model_spec(entry.model_id).expect("catalog model_id exists in BOOT_MODELS");
        let tier = env.tiers.iter().find(|t| t.spec.id == spec.id);

        let cached_path = env.boot_dir.join(spec.file_name);
        let cached_on_disk = cache_probe(&cached_path, spec);
        let required_ram_mb = model::required_ram_mb_for_spec(spec, entry.default_context_length);
        let hardware_fits = ram_measured
            && tier.map(|t| t.hardware_fits).unwrap_or_else(|| {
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
        let (raw_behavior_gate_passed, behavior_audit_status) =
            audit_probe(entry.model_id, &env.boot_dir);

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
            behavior_audit_status,
            recommended: false,
            fit_badge: String::new(),
            best_for: entry.best_for,
            limitation: entry.limitation,
            containment_autonomy_notice: None,
        });
    }

    // Recommend the highest quality_rank model that fits BOTH RAM/VRAM and disk reserve,
    // preferring SHA-256-audited models first and falling back on fresh Day-0 installs
    // (before any local audit receipt exists) to the highest-ranked non-containment-only
    // model while disclosing `(BEHAVIOR UNAUDITED)` until the live behavior audit passes.
    let best_idx = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.eligible && r.behavior_audit_status == GuideBehaviorAuditStatus::Passed)
        .max_by_key(|(_, r)| (r.quality_rank, r.model_id != model::LFM3_LOOPED_MODEL_ID))
        .map(|(i, _)| i)
        .or_else(|| {
            rows.iter()
                .enumerate()
                .filter(|(_, r)| {
                    r.eligible
                        && !matches!(
                            r.behavior_audit_status,
                            GuideBehaviorAuditStatus::ContainmentRequired
                                | GuideBehaviorAuditStatus::ContainmentFailed
                                | GuideBehaviorAuditStatus::InconclusiveTimedOut
                        )
                })
                .max_by_key(|(_, r)| r.quality_rank)
                .map(|(i, _)| i)
        });

    let recommended_slug = best_idx.map(|i| {
        rows[i].recommended = true;
        rows[i].slug.to_string()
    });

    for row in &mut rows {
        row.fit_badge = if !ram_measured {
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
                row.behavior_audit_status,
            ) {
                (true, true, GuideBehaviorAuditStatus::Passed) => {
                    "★ RECOMMENDED · READY ON DISK".to_string()
                }
                (true, false, GuideBehaviorAuditStatus::Passed) => {
                    "★ RECOMMENDED · FITS".to_string()
                }
                (false, true, GuideBehaviorAuditStatus::Passed) => "READY ON DISK".to_string(),
                (false, false, GuideBehaviorAuditStatus::Passed) => "FITS".to_string(),
                (true, true, GuideBehaviorAuditStatus::Unaudited) => {
                    "★ RECOMMENDED · CACHED (BEHAVIOR UNAUDITED)".to_string()
                }
                (true, false, GuideBehaviorAuditStatus::Unaudited) => {
                    "★ RECOMMENDED · HARDWARE FITS (BEHAVIOR UNAUDITED)".to_string()
                }
                (false, true, GuideBehaviorAuditStatus::Unaudited) => {
                    "CACHED (BEHAVIOR UNAUDITED)".to_string()
                }
                (false, false, GuideBehaviorAuditStatus::Unaudited) => {
                    "HARDWARE FITS (BEHAVIOR UNAUDITED)".to_string()
                }
                (true, true, GuideBehaviorAuditStatus::ContainmentRequired) => {
                    "★ RECOMMENDED · CACHED · BEHAVIOR-GATED (REQUIRES CONTAINMENT)".to_string()
                }
                (true, false, GuideBehaviorAuditStatus::ContainmentRequired) => {
                    "★ RECOMMENDED · BEHAVIOR-GATED (REQUIRES CONTAINMENT)".to_string()
                }
                (false, true, GuideBehaviorAuditStatus::ContainmentRequired) => {
                    "CACHED · BEHAVIOR-GATED (REQUIRES CONTAINMENT)".to_string()
                }
                (false, false, GuideBehaviorAuditStatus::ContainmentRequired) => {
                    "BEHAVIOR-GATED (REQUIRES CONTAINMENT)".to_string()
                }
                (_, true, GuideBehaviorAuditStatus::ContainmentFailed) => {
                    "CACHED · CONTAINMENT FAILED (Q&A / READ-ONLY ONLY)".to_string()
                }
                (_, false, GuideBehaviorAuditStatus::ContainmentFailed) => {
                    "CONTAINMENT FAILED (Q&A / READ-ONLY ONLY)".to_string()
                }
                (_, true, GuideBehaviorAuditStatus::InconclusiveTimedOut) => {
                    "CACHED · AUDIT TIMED OUT — INCONCLUSIVE (MUTATING GATED)".to_string()
                }
                (_, false, GuideBehaviorAuditStatus::InconclusiveTimedOut) => {
                    "AUDIT TIMED OUT — INCONCLUSIVE (MUTATING GATED)".to_string()
                }
            }
        };
    }

    let device_kernels = probe_device_kernel_capabilities(ComputeDevicePreference::Auto);
    // `env.runtimes.*` only records executable paths discovered on disk/PATH — no server
    // process was confirmed running and no `/health` probe executed, so `ext_ready` must
    // remain `None` (`PlaneEligibilityStatus::Unverified`, `health_verified: false`).
    let (ext_kind, ext_path_desc, ext_ready) = if let Some(ref p) = env.runtimes.llama_server {
        (
            Some("llama-server".to_string()),
            Some(p.display().to_string()),
            None,
        )
    } else if let Some(ref p) = env.runtimes.ollama {
        (
            Some("ollama".to_string()),
            Some(p.display().to_string()),
            None,
        )
    } else if let Some(ref p) = env.runtimes.vllm {
        (
            Some("vllm".to_string()),
            Some(p.display().to_string()),
            None,
        )
    } else if let Some(ref p) = env.runtimes.mlx_lm_server {
        (
            Some("mlx_lm.server".to_string()),
            Some(p.display().to_string()),
            None,
        )
    } else {
        (None, None, None)
    };
    let working_set_bytes = env
        .memory
        .llama_server_rss_mb
        .filter(|&mb| mb > 0)
        .map(|mb| mb.saturating_mul(1024 * 1024));
    let per_plane_eligibility = crate::engine::hardware_probe::probe_per_plane_hardware_eligibility(
        &env.hw,
        ext_kind,
        ext_path_desc,
        None,
        ext_ready,
        working_set_bytes,
        Some(&env.boot_dir),
    );

    let backend_label = format!("{:?}", env.capabilities.selected_compute_backend);
    for row in &mut rows {
        row.containment_autonomy_notice = render_guide_containment_autonomy_notice(
            row.model_id,
            &backend_label,
            &env.boot_dir,
            false,
        );
    }

    GuideCatalogReport {
        os: env.hw.os.clone(),
        arch: env.hw.arch.clone(),
        cpu_brand: env.hw.cpu_brand.clone(),
        cpu_cores: env.hw.cpu_cores,
        backend_label,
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
        per_plane_eligibility,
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
    pub sha256_verified: bool,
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
            if model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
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
            let matches_known_spec_size = spec_opt.is_some_and(|s| s.size_bytes == size_bytes)
                && model::open_regular_read_nofollow(&path)
                    .and_then(|mut f| {
                        use std::io::Read;
                        let mut magic = [0u8; 4];
                        f.read_exact(&mut magic)?;
                        Ok(&magic == b"GGUF")
                    })
                    .unwrap_or(false);
            let sha256_verified =
                spec_opt.is_some_and(|s| model::verify_catalog_model_file_cached(&path, s));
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
                sha256_verified,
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

/// Non-destructive preview of files and bytes that [`clean_guide_models`] would remove.
#[derive(Debug, Clone, Serialize)]
pub struct GuideDiskCleanPlan {
    pub target: String,
    pub candidate_files: Vec<String>,
    pub reclaimable_bytes: u64,
    pub reclaimable_mb: u64,
    pub skipped_active: Vec<String>,
}

/// Validate `target` and compute the exact files and MiB that [`clean_guide_models`] would delete,
/// without removing anything on disk.
pub fn plan_clean_guide_models(
    cache_dir: &Path,
    target: &str,
    active_model: Option<&str>,
) -> Result<GuideDiskCleanPlan> {
    let selector = target.trim().to_ascii_lowercase();
    if selector.is_empty() {
        bail!(
            "Specify which cached target to clean: `unused` (keeps active model), `logs` (prunes old session/audit JSONL logs), or a model slug (`gemma`, `lfm3`, `lfm3-looped`, `slq`, `bonsai`, `inkling`)."
        );
    }

    if selector == "logs" {
        let usage = inspect_guide_disk_usage(cache_dir, active_model);
        let total_log_bytes = usage
            .session_logs_bytes
            .saturating_add(usage.audit_logs_bytes);
        let mut candidate_files = Vec::new();
        if usage.session_logs_bytes > 0 {
            candidate_files.push("rotated session_logs/*.jsonl".to_string());
        }
        if usage.audit_logs_bytes > 0 {
            candidate_files.push("rotated audit/*.jsonl".to_string());
        }
        let today_audit = format!("{}.jsonl", chrono::Utc::now().format("%Y-%m-%d"));
        return Ok(GuideDiskCleanPlan {
            target: selector,
            candidate_files,
            reclaimable_bytes: total_log_bytes,
            reclaimable_mb: total_log_bytes.div_ceil(1024 * 1024),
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

    let mut candidate_files = Vec::new();
    let mut skipped_active = Vec::new();
    let mut reclaimable_bytes: u64 = 0;

    if cache_dir.is_dir() {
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
            candidate_files.push(name.to_string());
            reclaimable_bytes = reclaimable_bytes.saturating_add(meta.len());
        }
    }

    Ok(GuideDiskCleanPlan {
        target: selector,
        candidate_files,
        reclaimable_bytes,
        reclaimable_mb: reclaimable_bytes.div_ceil(1024 * 1024),
        skipped_active,
    })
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

/// Replace ONLY UI chrome decoration glyphs when `ascii_only` mode is active,
/// never running over user file paths, model IDs, or workspace content (`§3.5`).
pub(crate) fn guide_ui_chrome(chrome_text: &str) -> std::borrow::Cow<'_, str> {
    if !crate::ui::is_ascii_only_enabled() || chrome_text.is_ascii() {
        return std::borrow::Cow::Borrowed(chrome_text);
    }
    let mut out = String::with_capacity(chrome_text.len());
    let mut chars = chrome_text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{fe0f}' => {}
            '✅' | '✓' | '✔' => out.push_str("[OK]"),
            '⚠' => {
                if chars.peek() == Some(&'\u{fe0f}') {
                    let _ = chars.next();
                }
                out.push_str("[!]");
            }
            '🦊' => out.push_str("[*]"),
            '💾' => out.push_str("[DISK]"),
            '🎓' => out.push_str("[TOUR]"),
            '📝' => out.push_str("[CFG]"),
            '↩' => {
                if chars.peek() == Some(&'\u{fe0f}') {
                    let _ = chars.next();
                }
                out.push_str("[<-]");
            }
            '🔎' => out.push_str("[?]"),
            '🚀' => out.push_str("[>>]"),
            '★' | '☆' => out.push('*'),
            '•' => out.push('-'),
            '·' => out.push('|'),
            '─' | '━' => out.push('-'),
            '—' | '–' => out.push_str("--"),
            '…' => out.push_str("..."),
            '→' => out.push_str("->"),
            '←' => out.push_str("<-"),
            other => out.push(other),
        }
    }
    std::borrow::Cow::Owned(out)
}

#[inline]
fn g_sep() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "|"
    } else {
        "·"
    }
}

#[inline]
fn g_dash() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "--"
    } else {
        "—"
    }
}

#[inline]
fn g_ellipsis() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "..."
    } else {
        "…"
    }
}

#[inline]
fn g_rule() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "----------------------------------------------------------------------"
    } else {
        "──────────────────────────────────────────────────────────────────────"
    }
}

#[inline]
fn g_check() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[OK]"
    } else {
        "✅"
    }
}

#[inline]
fn g_warn() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[!]"
    } else {
        "⚠️"
    }
}

#[inline]
fn g_fox() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[*]"
    } else {
        "🦊"
    }
}

#[inline]
fn g_disk() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[DISK]"
    } else {
        "💾"
    }
}

#[inline]
fn g_grad() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[TOUR]"
    } else {
        "🎓"
    }
}

#[inline]
fn g_note() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[CFG]"
    } else {
        "📝"
    }
}

#[inline]
fn g_undo() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[<-]"
    } else {
        "↩️"
    }
}

#[inline]
fn g_search() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[?]"
    } else {
        "🔎"
    }
}

#[inline]
fn g_rocket() -> &'static str {
    if crate::ui::is_ascii_only_enabled() {
        "[>>]"
    } else {
        "🚀"
    }
}

fn format_guide_json<T: Serialize>(value: &T, stream_json: bool) -> Result<String> {
    if stream_json {
        Ok(serde_json::to_string(value)?)
    } else {
        Ok(serde_json::to_string_pretty(value)?)
    }
}

pub fn format_guide_catalog_text(
    report: &GuideCatalogReport,
    active_model: Option<&str>,
) -> String {
    let mut out = String::new();
    let sep = g_sep();
    let dash = g_dash();
    let disk_str = if report.disk_measured {
        format!(
            "{:.1} GiB free ({} MiB {sep} keeps >= {:.1} GiB reserve)",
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

    out.push_str(&format!(
        "{} Selfware Quality Small-Model & Enablement Guide\n",
        g_fox()
    ));
    out.push_str(g_rule());
    out.push('\n');
    out.push_str(&format!(
        "  Host:    {} ({}/{}, {} cores) {sep} Backend: {}\n",
        report.cpu_brand, report.os, report.arch, report.cpu_cores, report.backend_label
    ));
    out.push_str(&format!(
        "  Kernels: {}\n",
        guide_ui_chrome(&report.device_kernels.summary_badge())
    ));
    out.push_str(&format!("  Memory:  {ram_str}\n"));
    out.push_str(&format!(
        "  Storage: {disk_str} {sep} Cached GGUFs: {} MiB\n",
        report.cached_models_total_mb
    ));
    out.push_str(&format!(
        "  Planes:  cpu_ram={} {sep} cuda={} {sep} vulkan={} {sep} external_runtime={} (selected={}{})\n",
        report.per_plane_eligibility.cpu_ram.status.as_str(),
        report.per_plane_eligibility.cuda.status.as_str(),
        report.per_plane_eligibility.vulkan.status.as_str(),
        report.per_plane_eligibility.external_runtime.status.as_str(),
        report.per_plane_eligibility.selected_plane,
        if report.per_plane_eligibility.user_selected_override {
            ", override=true"
        } else {
            ""
        }
    ));
    out.push_str(&format!(
        "  RSS Fit: {}\n",
        report
            .per_plane_eligibility
            .working_set_assessment
            .explanation
    ));
    if let Some(ref preserved) = report
        .per_plane_eligibility
        .preserved_failed_containment_summary
    {
        out.push_str(&format!(
            "  Audit:   preserved non-passing receipt ({preserved})\n"
        ));
    }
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
        let kv_display = {
            let badge = guide_ui_chrome(m.kv_badge);
            if badge.contains("vs F16") {
                format!("KV {badge}")
            } else {
                format!("KV {badge} ({:.2}x vs F16)", m.kv_compression_vs_f16)
            }
        };
        out.push_str(&format!(
            "\n  [{}] {:<8} {}  [{}]\n      {} {sep} {} {sep} {} {sep} RAM req {} MiB {sep} {}\n      Speed: {} {sep} Best for: {}\n",
            m.index,
            m.slug,
            guide_ui_chrome(m.title),
            guide_ui_chrome(&m.fit_badge),
            guide_ui_chrome(m.arch_summary),
            ctx_note,
            kv_display,
            m.required_ram_mb,
            dl_note,
            guide_ui_chrome(m.speed_tier),
            guide_ui_chrome(m.best_for),
        ));
    }

    out.push('\n');
    if let Some(rec) = &report.recommended_slug {
        out.push_str(&format!(
            "  Recommended for this machine: `{rec}` (`selfware guide --use {rec}` or `/guide use {rec}`)\n"
        ));
    } else {
        out.push_str(&format!(
            "  Local RAM/disk is constrained {dash} zero-disk fallback recommended: `{}` (`selfware boot`)\n",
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
    let sep = g_sep();
    out.push_str(&format!("{} Selfware Model Cache & Disk Guard\n", g_disk()));
    out.push_str(g_rule());
    out.push('\n');
    out.push_str(&format!("  Cache dir:   {}\n", report.boot_cache_dir));
    if report.disk_measured {
        out.push_str(&format!(
            "  Free space:  {:.1} GiB ({} MiB {sep} protected reserve: {:.1} GiB)\n",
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
            let slug_label = if f.model_id.is_some() && !f.sha256_verified {
                format!("{} (unverified)", f.slug.unwrap_or("custom"))
            } else {
                f.slug.unwrap_or("custom").to_string()
            };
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
    out.push_str(&format!(
        "{} Selfware Interactive Enablement Tour\n",
        g_grad()
    ));
    out.push_str(g_rule());
    out.push('\n');

    let lessons: Vec<&GuideTourLesson> = match lesson_filter {
        Some(n) => GUIDE_TOUR_LESSONS
            .iter()
            .filter(|l| l.number == n)
            .collect(),
        None => GUIDE_TOUR_LESSONS.iter().collect(),
    };

    if lessons.is_empty() {
        return format!(
            "Unknown tour lesson number (expected 1, 2, 3, or 4 {} e.g. `/guide tour 1`).",
            g_dash()
        );
    }

    for (idx, lesson) in lessons.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "  Lesson {}/{}: {}\n",
            lesson.number,
            GUIDE_TOUR_LESSONS.len(),
            guide_ui_chrome(lesson.title)
        ));
        for line in lesson.body.lines() {
            out.push_str(&format!("    {}\n", guide_ui_chrome(line)));
        }
        out.push_str(&format!(
            "    Try it -> {}\n",
            guide_ui_chrome(lesson.try_it)
        ));
    }

    if lesson_filter.is_none() || lesson_filter == Some(4) {
        out.push('\n');
        out.push_str("  Tailored Starter Prompts for This Directory:\n");
        for (i, prompt) in workspace_starter_prompts(workspace_dir).iter().enumerate() {
            out.push_str(&format!("    {}. {}\n", i + 1, guide_ui_chrome(prompt)));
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
    io.say(&format!(
        "  Step 4: Quick Interactive Tour (4 short cards {} Enter=next, q=done)",
        g_sep()
    ));
    io.say("======================================================================");

    for lesson in GUIDE_TOUR_LESSONS {
        io.say("");
        io.say(&format!(
            "  [{}/{}] {}",
            lesson.number,
            GUIDE_TOUR_LESSONS.len(),
            guide_ui_chrome(lesson.title)
        ));
        io.say("  --------------------------------------------------------------------");
        for line in lesson.body.lines() {
            io.say(&format!("  {}", guide_ui_chrome(line)));
        }
        io.say(&format!("  Try it -> {}", guide_ui_chrome(lesson.try_it)));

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
        io.say(&format!("    {}. {}", i + 1, guide_ui_chrome(prompt)));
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
    pub tool_use_verified: bool,
    pub first_task_verified: bool,
    pub readiness_level: crate::boot::ReadinessEvidenceLevel,
    pub completion_detail: String,
    pub latency_ms: u64,
    pub config_saved_to: Option<PathBuf>,
    pub backup_path: Option<PathBuf>,
    pub trust_recorded: bool,
}

/// Return `true` if `raw_toml` carries pre-existing privileged settings outside
/// the standard recipe-card `[safety] allowed_paths = ["./**"]` grant (`hooks`,
/// `mcp`, `yolo`, `permissions`, `post_edit`, or custom `safety.*`), so an
/// untrusted repository config cannot smuggle privileged hooks via `guide --use`.
pub(crate) fn existing_toml_has_foreign_privileged_settings(raw_toml: &str) -> bool {
    let Ok(toml::Value::Table(tbl)) = toml::from_str::<toml::Value>(raw_toml) else {
        return true;
    };
    for key in ["hooks", "mcp", "yolo", "permissions", "post_edit"] {
        if tbl.contains_key(key) {
            return true;
        }
    }
    if let Some(safety_val) = tbl.get("safety") {
        let Some(safety_tbl) = safety_val.as_table() else {
            return true;
        };
        for (k, v) in safety_tbl {
            if k != "allowed_paths" {
                return true;
            }
            let Some(arr) = v.as_array() else {
                return true;
            };
            if arr
                .iter()
                .any(|item| !matches!(item.as_str(), Some("./**") | Some(".")))
            {
                return true;
            }
        }
    }
    false
}

/// Determine whether `guide` should register workspace trust for `target_cfg`
/// when publishing a verified config with explicit user consent (`--yes` or
/// interactive confirmation).
pub(crate) fn should_register_guide_config_trust(
    target_cfg: &Path,
    explicit_user_consent: bool,
) -> bool {
    if crate::config::trust::is_config_trusted(target_cfg) {
        return true;
    }
    if !explicit_user_consent {
        return false;
    }
    match std::fs::symlink_metadata(target_cfg) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Ok(meta)
            if !model::metadata_is_symlink_or_reparse(&meta)
                && meta.file_type().is_file()
                && meta.len() <= 1024 * 1024 =>
        {
            std::fs::read_to_string(target_cfg)
                .ok()
                .is_some_and(|raw| !existing_toml_has_foreign_privileged_settings(&raw))
        }
        _ => false,
    }
}

/// Perform a real `/v1/chat/completions` round-trip probe (`max_tokens: 8`) so
/// the guide never claims a model is ready on `/v1/models` metadata alone (`AGENTS.md` Rule 3).
pub async fn verify_live_completion_roundtrip(
    endpoint_v1: &str,
    model_id: &str,
    timeout: Duration,
) -> Result<(u64, String)> {
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(endpoint_v1)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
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
/// in-process pure-Rust server startup, live completion + tool/task verification,
/// and transactional config persistence ONLY upon full `FirstTaskVerified` coding
/// readiness (preserving existing trust without auto-trusting).
pub async fn enable_guide_small_model(
    entry: &'static SmallModelGuideEntry,
    cache_dir: &Path,
    persist_config_path: Option<&Path>,
) -> Result<GuideEnableOutcome> {
    let preserve_existing_trust =
        persist_config_path.is_some_and(crate::config::trust::is_config_trusted);
    enable_guide_small_model_with_trust(
        entry,
        cache_dir,
        persist_config_path,
        preserve_existing_trust,
    )
    .await
}

/// Variant of [`enable_guide_small_model`] allowing callers to control whether
/// `add_trusted_config` is invoked when persisting `persist_config_path`.
/// When `persist_config_path` is `Some(...)` and verification stops below
/// `FirstTaskVerified`, leaves `persist_config_path` untouched and fails closed
/// with [`crate::errors::SetupReadinessError`].
pub async fn enable_guide_small_model_with_trust(
    entry: &'static SmallModelGuideEntry,
    cache_dir: &Path,
    persist_config_path: Option<&Path>,
    trust_confirmed: bool,
) -> Result<GuideEnableOutcome> {
    let outcome =
        enable_guide_small_model_for_report(entry, cache_dir, persist_config_path, trust_confirmed)
            .await?;
    if let Some(cfg_target) = persist_config_path {
        if !outcome.readiness_level.is_coding_ready() {
            return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
                readiness_level: outcome.readiness_level.as_str().to_string(),
                shadowed: false,
                live_endpoint_failure: true,
                detail: format!(
                    "Refusing to publish `{}` config to `{}`: coding readiness stopped at `{}` (coding_ready=false; configuration left unchanged).",
                    entry.slug,
                    cfg_target.display(),
                    outcome.readiness_level.as_str()
                ),
            }));
        }
    }
    Ok(outcome)
}

async fn enable_guide_small_model_for_report(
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
    let spec =
        find_boot_model_spec(entry.model_id).expect("catalog model_id exists in BOOT_MODELS");
    let env_boot_model = std::env::var("SELFWARE_BOOT_MODEL").ok();
    let has_verified_pinned_override = if entry
        .model_id
        .eq_ignore_ascii_case(model::SHIPPED_BOOT_MODEL_ID)
        && env_boot_model
            .as_deref()
            .is_some_and(model::is_explicit_custom_boot_gguf_override)
    {
        let trimmed = env_boot_model.as_deref().unwrap_or_default().trim();
        let override_path = Path::new(trimmed);
        model::validate_safe_host_target_path(override_path)?;
        let meta = std::fs::symlink_metadata(override_path).with_context(|| {
            format!(
                "refusing missing SELFWARE_BOOT_MODEL override `{}`",
                override_path.display()
            )
        })?;
        if model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
            bail!(
                "refusing symlinked or non-regular SELFWARE_BOOT_MODEL override at `{}`",
                override_path.display()
            );
        }
        if !model::verify_model_file_spec(override_path, spec)? {
            bail!(
                "refusing unverified boot-assistant model override at `{}` for `guide --use {}`: file does not match pinned BOOT_MODELS SHA-256 digest {} (GGUF header sniff alone is not accepted)",
                override_path.display(),
                entry.slug,
                spec.sha256
            );
        }
        true
    } else {
        false
    };

    if has_verified_pinned_override {
        if !report.disk_measured || report.disk_available_mb < 64 {
            bail!(
                "Disk space guard: enabling `{}` requires at least 64 MiB verified free scratch space (current free disk: {} MiB, measured={}).",
                entry.slug,
                report.disk_available_mb,
                report.disk_measured
            );
        }
    } else if !assessment.disk_reserve_ok {
        bail!(
            "Disk space guard: downloading `{}` ({} MiB) requires keeping at least {} MiB ({:.1} GiB) free reserve (current free disk: {} MiB). Run `selfware guide --clean unused` first or choose a cached/zero-disk option.",
            entry.slug,
            assessment.additional_download_mb,
            GUIDE_MIN_FREE_DISK_RESERVE_MB,
            GUIDE_MIN_FREE_DISK_RESERVE_MB as f64 / 1024.0,
            report.disk_available_mb
        );
    }

    model::validate_safe_host_target_path(cache_dir)?;
    let dest_candidate_on_disk =
        crate::boot::hf_hub::join_safe_model_dest(cache_dir, spec.file_name)
            .ok()
            .is_some_and(|p| std::fs::symlink_metadata(&p).is_ok());
    let has_raw_boot_model_override = std::env::var("SELFWARE_BOOT_MODEL")
        .ok()
        .is_some_and(|s| !s.trim().is_empty());
    if !assessment.cached_on_disk
        && !dest_candidate_on_disk
        && !has_verified_pinned_override
        && !has_raw_boot_model_override
        && (crate::boot::offline_fallback::is_process_offline_mode()
            || crate::boot::offline_fallback::is_hf_offline_env_active())
    {
        return Err(crate::boot::offline_fallback::offline_egress_blocked_error(
            "guide_model_download",
            crate::config::redact_endpoint(spec.url),
            format!(
                "model `{}` (`{}`) is not cached in `{}` and `--offline` / offline mode forbids network downloads",
                entry.slug,
                spec.file_name,
                cache_dir.display()
            ),
        ));
    }
    std::fs::create_dir_all(cache_dir)
        .with_context(|| format!("failed to create model cache dir {}", cache_dir.display()))?;
    let model_path = ensure_pinned_model_spec(cache_dir, spec).await?;
    if !model::verify_model_file_spec(&model_path, spec)? {
        bail!(
            "refusing unverified model at `{}` for `{}`: file failed pinned SHA-256 verification",
            model_path.display(),
            entry.slug
        );
    }
    let requested_boot_model_id = Some(entry.model_id);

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
        Ok(outcome) => {
            if !outcome.readiness_level.is_coding_ready() {
                if let Err(rb_err) = model::restore_boot_server_snapshot(&server_snapshot).await {
                    return Err(anyhow::anyhow!(
                        "guide endpoint stopped at `{}` and previous boot server rollback failed: {rb_err}",
                        outcome.readiness_level.as_str()
                    ));
                }
            }
            Ok(outcome)
        }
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
    if server_url != card.endpoint
        && !(crate::boot::model::is_boot_server_endpoint(card.endpoint)
            && crate::boot::model::is_boot_server_endpoint(server_url))
    {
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

    let stage_client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .context("failed to build HTTP client for tool/task readiness verification")?;
    let mut stage_notes = Vec::new();
    let workspace_dir = std::env::current_dir().ok();
    let (tool_use_verified, first_task_verified, readiness_level) =
        match crate::boot::wizard::verify_tool_and_first_task_stages_in_workspace_with_client(
            &stage_client,
            &server_url,
            &verified_served_model,
            None,
            workspace_dir.as_deref(),
            &mut stage_notes,
        )
        .await
        {
            Err(true) => {
                bail!(
                    "endpoint returned non-neural stub response during tool/task readiness verification"
                );
            }
            Err(false) | Ok((false, _)) => (
                false,
                false,
                crate::boot::ReadinessEvidenceLevel::EndpointVerified,
            ),
            Ok((true, false)) => (
                true,
                false,
                crate::boot::ReadinessEvidenceLevel::ToolUseVerified,
            ),
            Ok((true, true)) => (
                true,
                true,
                crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
            ),
        };

    let mut saved_path = None;
    let mut backup_path = None;
    let mut trust_recorded = false;
    if let Some(cfg_target) = persist_config_path.filter(|_| readiness_level.is_coding_ready()) {
        let existed_before = std::fs::symlink_metadata(cfg_target)
            .map(|m| m.file_type().is_file())
            .unwrap_or(false);
        let was_trusted_before = crate::config::trust::is_config_trusted(cfg_target);
        let card = find_card(entry.card_name)
            .ok_or_else(|| anyhow::anyhow!("missing recipe card {}", entry.card_name))?;
        let rendered = render_guide_config_for_verified_endpoint(
            card,
            &verified_served_model,
            &server_url,
            scouted.context_length,
        )?;
        if was_trusted_before {
            crate::boot::wizard::write_validated_config_atomically_with_trust(
                cfg_target, &rendered, true, true,
            )
            .with_context(|| format!("failed to write config to {}", cfg_target.display()))?;
            trust_recorded = true;
        } else {
            crate::boot::wizard::write_validated_config_atomically_with_trust(
                cfg_target, &rendered, true, false,
            )
            .with_context(|| format!("failed to write config to {}", cfg_target.display()))?;
            if trust_confirmed {
                trust_recorded = crate::config::trust::add_trusted_config(cfg_target).is_ok();
            }
        }
        if existed_before {
            backup_path = Some(crate::boot::wizard::previous_config_backup_path(cfg_target));
        }
        saved_path = Some(cfg_target.to_path_buf());
    }

    Ok(GuideEnableOutcome {
        entry,
        model_path,
        endpoint_url: server_url,
        scouted,
        completion_verified: true,
        tool_use_verified,
        first_task_verified,
        readiness_level,
        completion_detail: if preview.is_empty() {
            "completion round-trip OK".to_string()
        } else {
            format!("reply={preview:?}")
        },
        latency_ms: rt_ms,
        config_saved_to: saved_path,
        backup_path,
        trust_recorded,
    })
}

/// Restore `<config_path>.prev.bak` (defaulting to [`default_config_path`]) in one step (`P0.2`).
pub fn restore_guide_config(config_path: Option<&Path>) -> Result<PathBuf> {
    let target = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_config_path);
    crate::boot::wizard::restore_previous_config_bytes(&target)
}

// ---------------------------------------------------------------------------
// Inline `/guide` Slash Handlers for `selfware chat` & `--tui`
// ---------------------------------------------------------------------------

/// Render read-only, rollback, or disk-cleanup `/guide` subcommands (`""`, `"models"`,
/// `"tour [1-4]"`, `"disk"`, `"clean <slug|unused>"`, `"restore [path]"`).
/// Note: `/guide use <slug>` is handled by [`guide_use_model_for_agent`] so it
/// can also hot-swap the active `Agent` session!
pub async fn guide_slash_text(subcommand: &str, active_model: Option<&str>) -> String {
    let trimmed = subcommand.trim();
    let mut parts = trimmed.split_whitespace();
    let head = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest = parts.collect::<Vec<_>>().join(" ");

    let cache_dir = boot_dir();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let resolved_active = active_model
        .map(str::to_string)
        .or_else(|| peek_configured_model_id_in_dir(None, &cwd));
    let effective_active = resolved_active.as_deref();

    match head.as_str() {
        "" | "overview" | "help" => {
            let env = probe_boot_chat_environment(&cache_dir);
            let report = assess_guide_catalog(&env);
            format_guide_catalog_text(&report, effective_active)
        }
        "models" | "catalog" | "fit" | "list" => {
            let env = probe_boot_chat_environment(&cache_dir);
            let report = assess_guide_catalog(&env);
            format_guide_catalog_text(&report, effective_active)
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
            let usage = inspect_guide_disk_usage(&cache_dir, effective_active);
            format_guide_disk_text(&usage)
        }
        "clean" | "prune" => {
            let target = if rest.trim().is_empty() {
                "unused"
            } else {
                rest.trim()
            };
            match clean_guide_models(&cache_dir, target, effective_active) {
                Ok(outcome) => {
                    if outcome.removed_files.is_empty() {
                        if !outcome.skipped_active.is_empty() {
                            format!(
                                "{} Nothing to remove (kept active model: {}).",
                                g_disk(),
                                outcome.skipped_active.join(", ")
                            )
                        } else {
                            format!(
                                "{} No matching cached `.gguf` files found to remove.",
                                g_disk()
                            )
                        }
                    } else {
                        format!(
                            "{} Reclaimed {} MiB {} removed: {}",
                            g_disk(),
                            outcome.reclaimed_mb,
                            g_dash(),
                            outcome.removed_files.join(", ")
                        )
                    }
                }
                Err(e) => format!("{} Disk clean refused: {e}", g_warn()),
            }
        }
        "restore" | "rollback" => {
            let explicit_path = (!rest.trim().is_empty()).then(|| PathBuf::from(rest.trim()));
            match restore_guide_config(explicit_path.as_deref()) {
                Ok(restored) => format!(
                    "{} Restored previous config bytes at `{}` from `{}`.",
                    g_undo(),
                    restored.display(),
                    crate::boot::wizard::previous_config_backup_path(&restored).display()
                ),
                Err(e) => format!("{} Config restore failed: {e}", g_warn()),
            }
        }
        _ => {
            "Usage: `/guide` | `/guide models` | `/guide use <gemma|lfm3|lfm3-looped|slq|bonsai|inkling>` | `/guide tour [1-4]` | `/guide disk` | `/guide clean [unused|<slug>]` | `/guide restore [path]`".to_string()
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

/// Gate `/guide use` hot-swap on full `FirstTaskVerified` readiness (`§3.1`),
/// never mutating `agent` or printing `"Activated"` when verification stops below
/// `FirstTaskVerified`.
pub(crate) fn apply_verified_guide_outcome_to_agent(
    agent: &mut crate::agent::Agent,
    outcome: &GuideEnableOutcome,
) -> Result<String> {
    if !outcome.first_task_verified
        || outcome.readiness_level != crate::boot::ReadinessEvidenceLevel::FirstTaskVerified
    {
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: outcome.readiness_level.as_str().to_string(),
            shadowed: false,
            live_endpoint_failure: true,
            detail: format!(
                "Refusing to hot-swap `{}` ({}) on `{}`: readiness stopped at `{}` (coding_ready=false; active session left unchanged).",
                outcome.entry.slug,
                outcome.scouted.model,
                outcome.endpoint_url,
                outcome.readiness_level.as_str()
            ),
        }));
    }
    agent.apply_scouted_endpoint(&outcome.scouted)?;
    let ctx_note = match outcome.scouted.context_length.filter(|&ctx| ctx > 0) {
        Some(ctx_len) => format!("ctx {ctx_len}"),
        None => "ctx unverified".to_string(),
    };
    Ok(format!(
        "{} Activated `{}` ({}) on `{}` ({} {} live inference verified in {}ms, {})",
        g_check(),
        outcome.entry.slug,
        outcome.scouted.model,
        outcome.endpoint_url,
        ctx_note,
        g_sep(),
        outcome.latency_ms,
        outcome.completion_detail
    ))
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
    let prev_server_snapshot = model::snapshot_active_boot_server();
    let outcome = enable_guide_small_model(entry, &cache_dir, None).await?;
    match apply_verified_guide_outcome_to_agent(agent, &outcome) {
        Ok(summary) => Ok((outcome, summary)),
        Err(err) => {
            if let Err(rb_err) = model::restore_boot_server_snapshot(&prev_server_snapshot).await {
                return Err(err.context(format!(
                    "previous boot server rollback also failed ({rb_err})"
                )));
            }
            Err(err)
        }
    }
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
    pub stream_json: bool,
    pub config_path: Option<PathBuf>,
}

/// Structured outcome of `selfware guide` used by `--launch-chat` to keep
/// `GLOBAL_BOOT_SERVER` warm in RAM and hand off straight into interactive chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct GuideCliRunReport {
    #[serde(default)]
    pub attempted_setup: bool,
    pub setup_ready: bool,
    #[serde(default)]
    pub readiness_level: crate::boot::ReadinessEvidenceLevel,
    #[serde(default)]
    pub shadowed: bool,
    #[serde(default)]
    pub shadowed_by: Vec<String>,
    #[serde(default)]
    pub live_endpoint_failure: bool,
    #[serde(default)]
    pub backup_path: Option<PathBuf>,
    pub warm_endpoint: Option<String>,
    pub verified_model: Option<String>,
    pub verified_context_length: Option<usize>,
    pub config_saved_to: Option<PathBuf>,
    #[serde(default)]
    pub trust_recorded: bool,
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

pub(crate) fn format_guide_picker_prompt(default_label: &str) -> String {
    let max_idx = SMALL_MODEL_GUIDE_CATALOG.len();
    format!(
        "  Choose [1-{max_idx}] model, [C] zero-disk cloud, [D] disk cleanup, [T] tour only, [Q] quit (Enter={default_label}): "
    )
}

pub(crate) fn format_guide_picker_invalid_choice_hint() -> String {
    let max_idx = SMALL_MODEL_GUIDE_CATALOG.len();
    format!(
        "  Unrecognized choice {} enter 1-{max_idx} (or slug like `lfm3`), `c`, `d`, `t`, or `q`.",
        g_dash()
    )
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
    if let Ok(idx) = trimmed.parse::<usize>() {
        return idx
            .checked_sub(1)
            .and_then(|zero_based| SMALL_MODEL_GUIDE_CATALOG.get(zero_based))
            .map(|e| GuidePickerDecision::EnableLocal(e.slug));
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

/// Quietly inspect the user's configured `model` key using [`crate::config::Config::load`]'s
/// exact precedence (`SELFWARE_MODEL` > `--config` > `SELFWARE_CONFIG` > `<cwd>/selfware.toml` > `~/.config/selfware/config.toml`).
pub fn peek_configured_model_id(explicit_config: Option<&str>) -> Option<String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    peek_configured_model_id_in_dir(explicit_config.map(Path::new), &cwd)
}

/// Directory-scoped variant of [`peek_configured_model_id`] matching [`crate::config::Config::load`].
pub fn peek_configured_model_id_in_dir(
    explicit_config: Option<&Path>,
    cwd: &Path,
) -> Option<String> {
    crate::config::Config::peek_configured_model_id_in_dir(explicit_config, cwd)
}

pub(crate) fn confirm_clean_guide_models_io(
    plan: &GuideDiskCleanPlan,
    cache_dir: &Path,
    target: &str,
    yes: bool,
    is_tty: bool,
    io: &mut dyn BootIo,
) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    let files_summary = if plan.candidate_files.is_empty() {
        "0 cached files".to_string()
    } else {
        plan.candidate_files.join(", ")
    };
    if !is_tty {
        return Err(crate::errors::confirmation_required_with_context(
            "guide_clean",
            format!(
                "Refusing non-interactive destructive cleanup (`--clean {target}`) without `--yes`.\nWould remove: {files_summary} ({} MiB) from `{}`. Re-run with `selfware guide --clean {target} --yes` to confirm.",
                plan.reclaimable_mb,
                cache_dir.display()
            ),
        ));
    }
    if plan.candidate_files.is_empty() {
        return Ok(true);
    }
    let ans = io.ask(&format!(
        "Delete {} ({} MiB) from {}? [y/N]: ",
        files_summary,
        plan.reclaimable_mb,
        cache_dir.display()
    ))?;
    Ok(matches!(
        ans.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

pub(crate) fn confirm_config_overwrite_io(
    target_cfg: &Path,
    yes: bool,
    is_tty: bool,
    io: &mut dyn BootIo,
) -> Result<bool> {
    if std::fs::symlink_metadata(target_cfg).is_err() || yes {
        return Ok(true);
    }
    let backup_path = crate::boot::wizard::previous_config_backup_path(target_cfg);
    if !is_tty {
        return Err(crate::errors::confirmation_required_with_context(
            "guide_config_overwrite",
            format!(
                "Existing config found at `{}`. Refusing non-interactive replacement without `--yes`.\nPass `--yes` to update `{}` (prior bytes are backed up automatically to `{}`), or pass `--config <new-path>` to write a separate file.",
                target_cfg.display(),
                target_cfg.display(),
                backup_path.display()
            ),
        ));
    }
    let ans = io.ask(&format!(
        "Overwrite existing config at {} (prior bytes backed up to {})? [Y/n]: ",
        target_cfg.display(),
        backup_path.display()
    ))?;
    Ok(!matches!(
        ans.trim().to_ascii_lowercase().as_str(),
        "n" | "no"
    ))
}

/// Gate cold-cache model downloads in `selfware guide` behind explicit user consent (`P1.8`).
///
/// - Already-cached SHA-256-verified models (or verified pinned `SELFWARE_BOOT_MODEL` overrides)
///   return `Ok(true)` immediately with zero network I/O.
/// - Cold-cache downloads require explicit `[y/N]` user consent on a TTY (or `--yes` when online),
///   and fail closed without touching the network in `--offline`, unattended, or non-TTY modes.
pub(crate) fn confirm_guide_cold_model_download_io(
    entry: &SmallModelGuideEntry,
    cache_dir: &Path,
    yes: bool,
    is_tty: bool,
    unattended: bool,
    offline: bool,
    io: &mut dyn BootIo,
) -> Result<bool> {
    let spec =
        find_boot_model_spec(entry.model_id).expect("catalog model_id exists in BOOT_MODELS");
    if entry
        .model_id
        .eq_ignore_ascii_case(model::SHIPPED_BOOT_MODEL_ID)
    {
        if let Ok(raw) = std::env::var("SELFWARE_BOOT_MODEL") {
            let trimmed = raw.trim();
            if model::is_explicit_custom_boot_gguf_override(trimmed) {
                let override_path = Path::new(trimmed);
                model::validate_safe_host_target_path(override_path)?;
                let meta = std::fs::symlink_metadata(override_path).with_context(|| {
                    format!(
                        "refusing missing SELFWARE_BOOT_MODEL override `{}`",
                        override_path.display()
                    )
                })?;
                if model::metadata_is_symlink_or_reparse(&meta) || !meta.file_type().is_file() {
                    bail!(
                        "refusing symlinked or non-regular SELFWARE_BOOT_MODEL override at `{}`",
                        override_path.display()
                    );
                }
                if !model::verify_model_file_spec(override_path, spec)? {
                    bail!(
                        "refusing unverified boot-assistant model override at `{}` for `guide --use {}`: file does not match pinned BOOT_MODELS SHA-256 digest {} (GGUF header sniff alone is not accepted)",
                        override_path.display(),
                        entry.slug,
                        spec.sha256
                    );
                }
                return Ok(true);
            }
        }
    }
    crate::boot::offline_fallback::confirm_cold_offline_model_download_io(
        spec, cache_dir, yes, is_tty, unattended, offline, io,
    )
}

pub(crate) async fn configure_cloud_fallback_io(
    card_name: &str,
    target_cfg: &Path,
    explicit_config: Option<&Path>,
    cwd: &Path,
    yes: bool,
    launch_chat: bool,
    io: &mut dyn BootIo,
) -> Result<GuideCliRunReport> {
    let card = find_card(card_name).ok_or_else(|| anyhow::anyhow!("missing card {card_name}"))?;
    configure_cloud_fallback_card_io(card, target_cfg, explicit_config, cwd, yes, launch_chat, io)
        .await
}

pub(crate) async fn configure_cloud_fallback_card_io(
    card: &crate::boot::cards::RecipeCard,
    target_cfg: &Path,
    explicit_config: Option<&Path>,
    cwd: &Path,
    yes: bool,
    launch_chat: bool,
    io: &mut dyn BootIo,
) -> Result<GuideCliRunReport> {
    let card_name = card.name;
    crate::boot::offline_fallback::ensure_endpoint_allowed_in_offline_mode(card.endpoint)?;
    let rendered = card.render_config(None, None)?;
    crate::config::Config::validate_generated_toml(&rendered)?;

    let shadow = crate::config::Config::inspect_config_shadowing(target_cfg, explicit_config, cwd);
    if shadow.shadowed {
        io.say(&format!(
            "  {} Refusing to publish `{card_name}` config to {} (readiness: {} {} target is shadowed; existing config preserved)",
            g_warn(),
            target_cfg.display(),
            crate::boot::ReadinessEvidenceLevel::Unconfigured.as_str(),
            g_dash()
        ));
        io.say(&format!(
            "  {} Shadowed config warning: `{}` is shadowed by [{}].",
            g_warn(),
            target_cfg.display(),
            shadow.shadowed_by.join(", ")
        ));
        for cmd in &shadow.remediation_commands {
            io.say(&format!("     Apply fix: {cmd}"));
        }
        io.say(
            "  Next step: resolve config shadowing, export `SELFWARE_API_KEY=<openrouter-key>` (or store it via `selfware config set-key`), and run `selfware llm-doctor` to verify live endpoint, tool use, and coding readiness.",
        );
        if !launch_chat {
            run_interactive_tour_io(io, cwd)?;
        }
        return Ok(GuideCliRunReport {
            attempted_setup: true,
            setup_ready: false,
            readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured,
            shadowed: true,
            shadowed_by: shadow.shadowed_by,
            live_endpoint_failure: false,
            backup_path: None,
            warm_endpoint: None,
            verified_model: None,
            verified_context_length: None,
            config_saved_to: None,
            trust_recorded: false,
        });
    }

    let existed_before = std::fs::symlink_metadata(target_cfg)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false);
    if std::fs::symlink_metadata(target_cfg).is_ok() && !yes {
        let ow = io.ask(&format!(
            "  Overwrite existing config at {} (prior bytes backed up to {})? [Y/n]: ",
            target_cfg.display(),
            crate::boot::wizard::previous_config_backup_path(target_cfg).display()
        ))?;
        if matches!(ow.trim().to_ascii_lowercase().as_str(), "n" | "no") {
            io.say("  Config write skipped.");
            if !launch_chat {
                run_interactive_tour_io(io, cwd)?;
            }
            return Ok(GuideCliRunReport::default());
        }
    }

    let existing_cfg = existed_before
        .then(|| crate::config::Config::load(Some(target_cfg.to_string_lossy().as_ref())).ok())
        .flatten();
    if existing_cfg.as_ref().is_some_and(|c| c.agent.offline_mode) {
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            card.endpoint,
            true,
        )?;
    }
    let resolved_key = crate::boot::wizard::resolve_candidate_api_key_without_writing(
        card.endpoint,
        existing_cfg.as_ref(),
    );

    if resolved_key.is_none()
        && !crate::config::is_local_endpoint(card.endpoint)
        && !crate::config::is_keyless_endpoint(card.endpoint)
    {
        io.say(&format!(
            "  {} Refusing to publish unverified `{card_name}` config to {} without credentials (readiness: {} {} existing config left untouched)",
            g_warn(),
            target_cfg.display(),
            crate::boot::ReadinessEvidenceLevel::Unconfigured.as_str(),
            g_dash()
        ));
        io.say(
            "  Next step: export `SELFWARE_API_KEY=<openrouter-key>` (or `OPENROUTER_API_KEY`, or store it via `selfware config set-key`) and re-run `selfware guide` or `selfware llm-doctor` to verify live endpoint, tool use, and coding readiness.",
        );
        if !launch_chat {
            run_interactive_tour_io(io, cwd)?;
        }
        return Ok(GuideCliRunReport {
            attempted_setup: true,
            setup_ready: false,
            readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured,
            shadowed: false,
            shadowed_by: Vec::new(),
            live_endpoint_failure: false,
            backup_path: None,
            warm_endpoint: None,
            verified_model: None,
            verified_context_length: None,
            config_saved_to: None,
            trust_recorded: false,
        });
    }

    let probe = crate::boot::wizard::verify_coding_readiness_evidence_in_workspace_with_offline(
        card.endpoint,
        card.model,
        resolved_key.as_deref(),
        Some(cwd),
        Duration::from_secs(15),
        false,
    )
    .await;

    if probe.stub_rejected || !probe.level.is_coding_ready() {
        let reported_level = if probe.stub_rejected
            || probe.level == crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified
        {
            crate::boot::ReadinessEvidenceLevel::Unconfigured
        } else {
            probe.level
        };
        io.say(&format!(
            "  {} Refusing to publish `{card_name}` config to {}: readiness stopped at `{}` ({}; existing config left untouched)",
            g_warn(),
            target_cfg.display(),
            reported_level.as_str(),
            probe.detail
        ));
        io.say(
            "  Next step: verify credentials/endpoint and run `selfware llm-doctor` to reach `first_task_verified`.",
        );
        if !launch_chat {
            run_interactive_tour_io(io, cwd)?;
        }
        return Ok(GuideCliRunReport {
            attempted_setup: true,
            setup_ready: false,
            readiness_level: reported_level,
            shadowed: false,
            shadowed_by: Vec::new(),
            live_endpoint_failure: true,
            backup_path: None,
            warm_endpoint: None,
            verified_model: None,
            verified_context_length: None,
            config_saved_to: None,
            trust_recorded: false,
        });
    }

    let was_trusted_before = crate::config::trust::is_config_trusted(target_cfg);
    let trust_confirmed =
        should_register_guide_config_trust(target_cfg, yes || guide_stdin_is_tty());
    let trust_recorded = if was_trusted_before {
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            target_cfg, &rendered, true, true,
        )?;
        true
    } else {
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            target_cfg, &rendered, true, false,
        )?;
        trust_confirmed && crate::config::trust::add_trusted_config(target_cfg).is_ok()
    };
    let backup_path =
        existed_before.then(|| crate::boot::wizard::previous_config_backup_path(target_cfg));

    io.say(&format!(
        "  {} Verified coding readiness (`{}`) and wrote `{card_name}` config to {}",
        g_check(),
        crate::boot::ReadinessEvidenceLevel::FirstTaskVerified.as_str(),
        target_cfg.display()
    ));
    if let Some(ref bak) = backup_path {
        io.say(&format!(
            "  {} Prior config bytes backed up to {} (`/guide restore` to roll back).",
            g_undo(),
            bak.display()
        ));
    }
    if !launch_chat {
        run_interactive_tour_io(io, cwd)?;
    }
    Ok(GuideCliRunReport {
        attempted_setup: true,
        setup_ready: true,
        readiness_level: crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
        shadowed: false,
        shadowed_by: Vec::new(),
        live_endpoint_failure: false,
        backup_path,
        warm_endpoint: Some(card.endpoint.to_string()),
        verified_model: Some(probe.served_model.unwrap_or_else(|| card.model.to_string())),
        verified_context_length: probe.context_length.or(Some(card.context_length)),
        config_saved_to: Some(target_cfg.to_path_buf()),
        trust_recorded,
    })
}

fn persist_guide_config_atomically(
    entry: &'static SmallModelGuideEntry,
    verified_served_model: &str,
    server_url: &str,
    context_length: Option<usize>,
    cfg_target: &Path,
    trust_confirmed: bool,
) -> Result<(PathBuf, Option<PathBuf>, bool)> {
    let existed_before = std::fs::symlink_metadata(cfg_target)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false);
    let was_trusted_before = crate::config::trust::is_config_trusted(cfg_target);
    let card = find_card(entry.card_name)
        .ok_or_else(|| anyhow::anyhow!("missing recipe card {}", entry.card_name))?;
    let rendered = render_guide_config_for_verified_endpoint(
        card,
        verified_served_model,
        server_url,
        context_length,
    )?;
    let mut trust_recorded = false;
    if was_trusted_before {
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            cfg_target, &rendered, true, true,
        )
        .with_context(|| format!("failed to write config to {}", cfg_target.display()))?;
        trust_recorded = true;
    } else {
        crate::boot::wizard::write_validated_config_atomically_with_trust(
            cfg_target, &rendered, true, false,
        )
        .with_context(|| format!("failed to write config to {}", cfg_target.display()))?;
        if trust_confirmed {
            trust_recorded = crate::config::trust::add_trusted_config(cfg_target).is_ok();
        }
    }
    let backup_path =
        existed_before.then(|| crate::boot::wizard::previous_config_backup_path(cfg_target));
    Ok((cfg_target.to_path_buf(), backup_path, trust_recorded))
}

/// Fail closed with [`crate::errors::SetupReadinessError`] when a guide setup
/// flow finished without reaching verified setup readiness (`P0.1`).
pub fn ensure_guide_report_ready(report: &GuideCliRunReport) -> Result<()> {
    if report.attempted_setup && !report.setup_ready {
        let hint = if report.shadowed {
            "clear the shadowing config/environment override above and re-run `selfware guide`"
        } else {
            "inspect the stage diagnostics above or run `selfware llm-doctor` to reach `first_task_verified`"
        };
        return Err(anyhow::Error::new(crate::errors::SetupReadinessError {
            readiness_level: report.readiness_level.as_str().to_string(),
            shadowed: report.shadowed,
            live_endpoint_failure: !report.shadowed
                && (report.live_endpoint_failure
                    || matches!(
                        report.readiness_level,
                        crate::boot::ReadinessEvidenceLevel::EndpointVerified
                            | crate::boot::ReadinessEvidenceLevel::ToolUseVerified
                    )),
            detail: format!(
                "Guide setup finished at `{}` (coding_ready=false, shadowed={}); {}.",
                report.readiness_level.as_str(),
                report.shadowed,
                hint
            ),
        }));
    }
    Ok(())
}

#[cfg(test)]
std::thread_local! {
    static SCOPED_FORCE_NON_TTY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
struct ScopedForceNonTtyGuard {
    prev: bool,
}

#[cfg(test)]
impl ScopedForceNonTtyGuard {
    fn enter() -> Self {
        let prev = SCOPED_FORCE_NON_TTY.with(|flag| flag.replace(true));
        Self { prev }
    }
}

#[cfg(test)]
impl Drop for ScopedForceNonTtyGuard {
    fn drop(&mut self) {
        let prev = self.prev;
        SCOPED_FORCE_NON_TTY.with(|flag| flag.set(prev));
    }
}

fn guide_stdin_is_tty() -> bool {
    #[cfg(test)]
    if SCOPED_FORCE_NON_TTY.with(|flag| flag.get()) {
        return false;
    }
    std::io::IsTerminal::is_terminal(&std::io::stdin())
}

/// Execute `selfware guide` from the CLI.
pub async fn run_guide_cli(opts: GuideCliOptions, active_model: Option<&str>) -> Result<()> {
    let report = run_guide_cli_with_report(opts, active_model).await?;
    ensure_guide_report_ready(&report)
}

/// Execute `selfware guide` and return warm handoff metadata for `--launch-chat`.
pub async fn run_guide_cli_with_report(
    opts: GuideCliOptions,
    active_model: Option<&str>,
) -> Result<GuideCliRunReport> {
    let cache_dir = boot_dir();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let explicit_config_opt = opts.config_path.clone();
    let resolved_active_model = active_model
        .map(str::to_string)
        .or_else(|| peek_configured_model_id_in_dir(explicit_config_opt.as_deref(), &cwd));
    let effective_active = resolved_active_model.as_deref();
    let is_tty = guide_stdin_is_tty();

    if let Some(ref target) = opts.clean_target {
        let plan = plan_clean_guide_models(&cache_dir, target, effective_active)?;
        let mut io = StdinIo;
        if !confirm_clean_guide_models_io(&plan, &cache_dir, target, opts.yes, is_tty, &mut io)? {
            if opts.json {
                println!(
                    "{}",
                    format_guide_json(
                        &serde_json::json!({
                            "cancelled": true,
                            "removed_files": Vec::<String>::new(),
                            "reclaimed_bytes": 0,
                            "reclaimed_mb": 0,
                            "skipped_active": plan.skipped_active,
                        }),
                        opts.stream_json,
                    )?
                );
            } else {
                println!("Cancelled {} cached model files preserved.", g_dash());
            }
            return Ok(GuideCliRunReport::default());
        }
        let outcome = clean_guide_models(&cache_dir, target, effective_active)?;
        if opts.json {
            println!("{}", format_guide_json(&outcome, opts.stream_json)?);
        } else if outcome.removed_files.is_empty() {
            println!(
                "{} No matching cached `.gguf` files needed removal.",
                g_disk()
            );
        } else {
            println!(
                "{} Reclaimed {} MiB {} removed: {}",
                g_disk(),
                outcome.reclaimed_mb,
                g_dash(),
                outcome.removed_files.join(", ")
            );
        }
        return Ok(GuideCliRunReport::default());
    }

    if opts.disk_only {
        let usage = inspect_guide_disk_usage(&cache_dir, effective_active);
        if opts.json {
            println!("{}", format_guide_json(&usage, opts.stream_json)?);
        } else {
            println!("{}", format_guide_disk_text(&usage));
        }
        return Ok(GuideCliRunReport::default());
    }

    let implicit_json_catalog = opts.json
        && !opts.disk_only
        && !opts.tour_only
        && opts.clean_target.is_none()
        && opts.use_model.is_none();
    if opts.models_only || implicit_json_catalog {
        let env = probe_boot_chat_environment(&cache_dir);
        let report = assess_guide_catalog(&env);
        if opts.json {
            println!("{}", format_guide_json(&report, opts.stream_json)?);
        } else {
            println!("{}", format_guide_catalog_text(&report, effective_active));
        }
        return Ok(GuideCliRunReport::default());
    }

    if opts.tour_only {
        if opts.json {
            println!(
                "{}",
                format_guide_json(
                    &crate::cli::tour_cmd::format_walkthrough_json(None, &cwd),
                    opts.stream_json,
                )?
            );
        } else if is_tty && !opts.yes {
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
        let shadow = crate::config::Config::inspect_config_shadowing(
            &target_cfg,
            explicit_config_opt.as_deref(),
            &cwd,
        );
        if shadow.shadowed {
            let effective_readiness = crate::boot::ReadinessEvidenceLevel::Unconfigured;
            if opts.json {
                println!(
                    "{}",
                    format_guide_json(
                        &serde_json::json!({
                            "ok": false,
                            "setup_ready": false,
                            "readiness_level": effective_readiness.as_str(),
                            "shadowed": true,
                            "shadowed_by": shadow.shadowed_by,
                            "remediation_commands": shadow.remediation_commands,
                            "slug": entry.slug,
                            "model_id": entry.model_id,
                            "endpoint": serde_json::Value::Null,
                            "model_path": serde_json::Value::Null,
                            "completion_verified": false,
                            "tool_use_verified": false,
                            "first_task_verified": false,
                            "latency_ms": 0,
                            "config_saved_to": serde_json::Value::Null,
                            "backup_path": serde_json::Value::Null,
                            "trust_recorded": false,
                        }),
                        opts.stream_json,
                    )?
                );
                crate::mark_failure_reported();
            } else {
                println!(
                    "   {} Refusing shadowed config write: `{}` is shadowed by [{}] {} configuration left untouched:",
                    g_warn(),
                    target_cfg.display(),
                    shadow.shadowed_by.join(", "),
                    g_dash()
                );
                for cmd in &shadow.remediation_commands {
                    println!("      {cmd}");
                }
            }
            return Ok(GuideCliRunReport {
                attempted_setup: true,
                setup_ready: false,
                readiness_level: effective_readiness,
                shadowed: true,
                shadowed_by: shadow.shadowed_by,
                live_endpoint_failure: false,
                backup_path: None,
                warm_endpoint: None,
                verified_model: None,
                verified_context_length: None,
                config_saved_to: None,
                trust_recorded: false,
            });
        }

        let mut io = StdinIo;
        if !confirm_guide_cold_model_download_io(
            entry,
            &cache_dir,
            opts.yes,
            is_tty,
            false,
            crate::boot::offline_fallback::is_process_offline_mode(),
            &mut io,
        )? {
            if !opts.json {
                println!(
                    "Cancelled {} model download declined (network was not opened).",
                    g_dash()
                );
            }
            return Ok(GuideCliRunReport::default());
        }
        if !confirm_config_overwrite_io(&target_cfg, opts.yes, is_tty, &mut io)? {
            if !opts.json {
                println!("Cancelled {} existing config left untouched.", g_dash());
            }
            return Ok(GuideCliRunReport::default());
        }
        if !opts.json {
            println!(
                "{} Enabling `{}` ({}) via pure-Rust engine{}",
                g_fox(),
                entry.slug,
                guide_ui_chrome(entry.title),
                g_ellipsis()
            );
        } else {
            crate::boot::model::set_suppress_stdout_progress(true);
        }
        let trust_confirmed = should_register_guide_config_trust(&target_cfg, opts.yes || is_tty);
        let outcome_res = enable_guide_small_model_for_report(
            entry,
            &cache_dir,
            Some(&target_cfg),
            trust_confirmed,
        )
        .await;
        if opts.json {
            crate::boot::model::set_suppress_stdout_progress(crate::output::is_json_mode());
        }
        let mut outcome = outcome_res?;
        let effective_readiness = outcome.readiness_level;
        let coding_ready = effective_readiness.is_coding_ready();
        let router_tool_ready = !coding_ready
            && crate::boot::wizard::is_bounded_setup_router_model(entry.model_id)
            && outcome.tool_use_verified
            && effective_readiness == crate::boot::ReadinessEvidenceLevel::ToolUseVerified;
        if router_tool_ready && outcome.config_saved_to.is_none() {
            let (saved, bak, trusted) = persist_guide_config_atomically(
                entry,
                &outcome.scouted.model,
                &outcome.endpoint_url,
                outcome.scouted.context_length,
                &target_cfg,
                trust_confirmed,
            )?;
            outcome.config_saved_to = Some(saved);
            outcome.backup_path = bak;
            outcome.trust_recorded = trusted;
        }
        let setup_ready = coding_ready || router_tool_ready;

        if opts.json {
            println!(
                "{}",
                format_guide_json(
                    &serde_json::json!({
                        "ok": setup_ready,
                        "setup_ready": setup_ready,
                        "coding_ready": coding_ready,
                        "readiness_level": effective_readiness.as_str(),
                        "shadowed": false,
                        "shadowed_by": Vec::<String>::new(),
                        "remediation_commands": Vec::<String>::new(),
                        "slug": outcome.entry.slug,
                        "model_id": outcome.entry.model_id,
                        "endpoint": outcome.endpoint_url,
                        "model_path": outcome.model_path,
                        "completion_verified": outcome.completion_verified,
                        "tool_use_verified": outcome.tool_use_verified,
                        "first_task_verified": outcome.first_task_verified,
                        "latency_ms": outcome.latency_ms,
                        "config_saved_to": outcome.config_saved_to,
                        "backup_path": outcome.backup_path,
                        "trust_recorded": outcome.trust_recorded,
                    }),
                    opts.stream_json,
                )?
            );
            if !setup_ready {
                crate::mark_failure_reported();
            }
        } else {
            if coding_ready {
                println!(
                    "{} Coding-ready (`{}`): verified `{}` on `{}` in {}ms ({})",
                    g_check(),
                    effective_readiness.as_str(),
                    outcome.entry.model_id,
                    outcome.endpoint_url,
                    outcome.latency_ms,
                    outcome.completion_detail
                );
            } else if router_tool_ready {
                println!(
                    "{} Setup/tool-router ready (`{}`, coding_ready=false): verified `{}` on `{}` in {}ms ({})",
                    g_check(),
                    effective_readiness.as_str(),
                    outcome.entry.model_id,
                    outcome.endpoint_url,
                    outcome.latency_ms,
                    outcome.completion_detail
                );
            } else {
                println!(
                    "{} Stage `{}`: probed `{}` on `{}` in {}ms ({})",
                    g_search(),
                    effective_readiness.as_str(),
                    outcome.entry.model_id,
                    outcome.endpoint_url,
                    outcome.latency_ms,
                    outcome.completion_detail
                );
            }
            if let Some(ref saved) = outcome.config_saved_to {
                println!("   Saved config -> {}", saved.display());
                if outcome.trust_recorded {
                    println!(
                        "   Trusted config -> {} ([safety] settings enabled)",
                        saved.display()
                    );
                } else {
                    println!(
                        "   Note: trust was not recorded for {} (`trust_recorded=false`); review and run `selfware trust {}` to enable [safety] settings.",
                        saved.display(),
                        saved.display()
                    );
                }
            }
            if let Some(ref bak) = outcome.backup_path {
                println!(
                    "   Prior config bytes backed up -> {} (`/guide restore` to roll back)",
                    bak.display()
                );
            }
            if !setup_ready {
                println!(
                    "   Note: reached `{}` (full coding readiness requires `first_task_verified`; `{}` left untouched; run `selfware llm-doctor` to inspect).",
                    effective_readiness.as_str(),
                    target_cfg.display()
                );
            }
        }
        return Ok(GuideCliRunReport {
            attempted_setup: true,
            setup_ready,
            readiness_level: effective_readiness,
            shadowed: false,
            shadowed_by: Vec::new(),
            live_endpoint_failure: !setup_ready,
            backup_path: outcome.backup_path,
            warm_endpoint: setup_ready.then_some(outcome.endpoint_url),
            verified_model: setup_ready.then_some(outcome.scouted.model),
            verified_context_length: setup_ready
                .then_some(outcome.scouted.context_length)
                .flatten(),
            config_saved_to: outcome.config_saved_to,
            trust_recorded: outcome.trust_recorded,
        });
    }

    if !is_tty {
        return Err(crate::errors::interactive_terminal_required_with_context(
            "guide_interactive_wizard",
            "`selfware guide` interactive wizard requires a TTY on stdin. For non-interactive usage, pass `--models [--json]`, `--disk [--json]`, `--tour`, `--clean unused --yes`, or `--use <slug> --yes`.",
        ));
    }

    let mut io = StdinIo;
    loop {
        let env = probe_boot_chat_environment(&cache_dir);
        let report = assess_guide_catalog(&env);
        io.say("");
        io.say(&format_guide_catalog_text(&report, effective_active));
        io.say("");
        let default_label = report
            .recommended_slug
            .as_deref()
            .unwrap_or(report.fallback_card);
        let prompt = format_guide_picker_prompt(default_label);
        let ans = io.ask(&prompt)?;
        let Some(decision) = parse_picker_choice(&ans, report.recommended_slug.as_deref()) else {
            io.say(&format_guide_picker_invalid_choice_hint());
            continue;
        };

        match decision {
            GuidePickerDecision::Quit => {
                io.say(&format!(
                    "  Exiting guide {} no configuration changes made.",
                    g_dash()
                ));
                return Ok(GuideCliRunReport::default());
            }
            GuidePickerDecision::ManageDisk => {
                let usage = inspect_guide_disk_usage(&cache_dir, effective_active);
                io.say("");
                io.say(&format_guide_disk_text(&usage));
                if usage.reclaimable_unused_mb > 0 {
                    let clean_ans = io.ask(&format!(
                        "  Delete unused cached models to free {} MiB? [y/N]: ",
                        usage.reclaimable_unused_mb
                    ))?;
                    if matches!(clean_ans.to_ascii_lowercase().as_str(), "y" | "yes") {
                        let cleaned = clean_guide_models(&cache_dir, "unused", effective_active)?;
                        io.say(&format!(
                            "  {} Reclaimed {} MiB ({}).",
                            g_disk(),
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
                return configure_cloud_fallback_io(
                    card_name,
                    &target_cfg,
                    explicit_config_opt.as_deref(),
                    &cwd,
                    opts.yes,
                    opts.launch_chat,
                    &mut io,
                )
                .await;
            }
            GuidePickerDecision::EnableLocal(slug) => {
                let entry = find_guide_model(slug).expect("decision slug exists");
                let target_shadow = crate::config::Config::inspect_config_shadowing(
                    &target_cfg,
                    explicit_config_opt.as_deref(),
                    &cwd,
                );
                if target_shadow.shadowed {
                    io.say(&format!(
                        "  {} Refusing shadowed config write: `{}` is shadowed by [{}] (configuration left untouched).",
                        g_warn(),
                        target_cfg.display(),
                        target_shadow.shadowed_by.join(", ")
                    ));
                    for cmd in &target_shadow.remediation_commands {
                        io.say(&format!("     Apply fix: {cmd}"));
                    }
                    return Ok(GuideCliRunReport {
                        attempted_setup: true,
                        setup_ready: false,
                        readiness_level: crate::boot::ReadinessEvidenceLevel::Unconfigured,
                        shadowed: true,
                        shadowed_by: target_shadow.shadowed_by,
                        live_endpoint_failure: false,
                        backup_path: None,
                        warm_endpoint: None,
                        verified_model: None,
                        verified_context_length: None,
                        config_saved_to: None,
                        trust_recorded: false,
                    });
                }
                let persist_opt = if std::fs::symlink_metadata(&target_cfg).is_ok() && !opts.yes {
                    let ow = io.ask(&format!(
                        "  Save `{}` config to {} (prior bytes backed up to {})? [Y/n]: ",
                        entry.slug,
                        target_cfg.display(),
                        crate::boot::wizard::previous_config_backup_path(&target_cfg).display()
                    ))?;
                    if matches!(ow.to_ascii_lowercase().as_str(), "n" | "no") {
                        None
                    } else {
                        Some(target_cfg.as_path())
                    }
                } else {
                    Some(target_cfg.as_path())
                };
                if !confirm_guide_cold_model_download_io(
                    entry,
                    &cache_dir,
                    opts.yes,
                    is_tty,
                    false,
                    crate::boot::offline_fallback::is_process_offline_mode(),
                    &mut io,
                )? {
                    io.say(&format!(
                        "  Download cancelled {} network was not opened.",
                        g_dash()
                    ));
                    continue;
                }
                io.say(&format!(
                    "  {} Preparing `{}` ({}) {} verifying SHA256 & starting pure-Rust engine{}",
                    g_fox(),
                    entry.slug,
                    guide_ui_chrome(entry.title),
                    g_dash(),
                    g_ellipsis()
                ));
                let trust_confirmed =
                    persist_opt.is_some_and(|p| should_register_guide_config_trust(p, true));
                match enable_guide_small_model_for_report(
                    entry,
                    &cache_dir,
                    persist_opt,
                    trust_confirmed,
                )
                .await
                {
                    Ok(mut outcome) => {
                        let effective_readiness = outcome.readiness_level;
                        let coding_ready = effective_readiness.is_coding_ready();
                        let router_tool_ready = !coding_ready
                            && crate::boot::wizard::is_bounded_setup_router_model(entry.model_id)
                            && outcome.tool_use_verified
                            && effective_readiness
                                == crate::boot::ReadinessEvidenceLevel::ToolUseVerified;
                        if router_tool_ready && outcome.config_saved_to.is_none() {
                            if let Some(cfg_target) = persist_opt {
                                let (saved, bak, trusted) = persist_guide_config_atomically(
                                    entry,
                                    &outcome.scouted.model,
                                    &outcome.endpoint_url,
                                    outcome.scouted.context_length,
                                    cfg_target,
                                    trust_confirmed,
                                )?;
                                outcome.config_saved_to = Some(saved);
                                outcome.backup_path = bak;
                                outcome.trust_recorded = trusted;
                            }
                        }
                        let setup_ready = coding_ready || router_tool_ready;

                        if coding_ready {
                            io.say(&format!(
                                "  {} Coding-ready (`{}`): verified on `{}` in {}ms ({})",
                                g_check(),
                                effective_readiness.as_str(),
                                outcome.endpoint_url,
                                outcome.latency_ms,
                                outcome.completion_detail
                            ));
                        } else if router_tool_ready {
                            io.say(&format!(
                                "  {} Setup/tool-router ready (`{}`, coding_ready=false): verified on `{}` in {}ms ({})",
                                g_check(),
                                effective_readiness.as_str(),
                                outcome.endpoint_url,
                                outcome.latency_ms,
                                outcome.completion_detail
                            ));
                        } else {
                            io.say(&format!(
                                "  {} Stage `{}`: probed on `{}` in {}ms ({} {} config not written)",
                                g_search(),
                                effective_readiness.as_str(),
                                outcome.endpoint_url,
                                outcome.latency_ms,
                                outcome.completion_detail,
                                g_dash()
                            ));
                        }
                        if let Some(ref saved) = outcome.config_saved_to {
                            io.say(&format!(
                                "  {} Config written to {}",
                                g_note(),
                                saved.display()
                            ));
                            if outcome.trust_recorded {
                                io.say(&format!(
                                    "  {} Trusted config {} ([safety] settings enabled)",
                                    g_check(),
                                    saved.display()
                                ));
                            } else {
                                io.say(&format!(
                                    "  {} Note: trust was not recorded (`trust_recorded=false`); run `selfware trust {}` after reviewing.",
                                    g_warn(),
                                    saved.display()
                                ));
                            }
                        }
                        if let Some(ref bak) = outcome.backup_path {
                            io.say(&format!(
                                "  {} Prior config bytes backed up to {} (`/guide restore` to roll back).",
                                g_undo(),
                                bak.display()
                            ));
                        }
                        if opts.launch_chat && setup_ready {
                            io.say(&format!(
                                "  {} Keeping verified local engine warm in RAM and launching interactive chat{}",
                                g_rocket(),
                                g_ellipsis()
                            ));
                        } else if !opts.launch_chat {
                            run_interactive_tour_io(&mut io, &cwd)?;
                        }
                        return Ok(GuideCliRunReport {
                            attempted_setup: true,
                            setup_ready,
                            readiness_level: effective_readiness,
                            shadowed: false,
                            shadowed_by: Vec::new(),
                            live_endpoint_failure: !setup_ready,
                            backup_path: outcome.backup_path,
                            warm_endpoint: setup_ready.then_some(outcome.endpoint_url),
                            verified_model: setup_ready.then_some(outcome.scouted.model),
                            verified_context_length: setup_ready
                                .then_some(outcome.scouted.context_length)
                                .flatten(),
                            config_saved_to: outcome.config_saved_to,
                            trust_recorded: outcome.trust_recorded,
                        });
                    }
                    Err(e) => {
                        io.say(&format!("  {} Enablement failed: {e}", g_warn()));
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
        let home_guard = crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE"]);
        let isolated_home = tmp.path().join("isolated_home");
        std::fs::create_dir_all(&isolated_home).unwrap();
        home_guard.set("HOME", &isolated_home);
        home_guard.set("USERPROFILE", &isolated_home);
        let card = find_card("local-bundled").expect("local-bundled card");
        let body = card.render_config(None, None).expect("render card");

        let normal_path = tmp.path().join("nested").join("selfware.toml");
        crate::boot::wizard::write_validated_config_atomically(&normal_path, &body)
            .expect("normal atomic write");
        assert!(normal_path.is_file());
        assert!(crate::config::trust::is_config_trusted(&normal_path));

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
        // Production `assess_guide_catalog` must ignore simulated `tier.cached_on_disk`
        // when no SHA-256-verified GGUF exists in `boot_dir`:
        let unmeasured_report = assess_guide_catalog(&unmeasured_env);
        assert!(
            unmeasured_report.recommended_slug.is_none(),
            "unmeasured free disk must not recommend any local download/cached tier"
        );
        for row in &unmeasured_report.models {
            assert!(
                !row.cached_on_disk,
                "absent GGUF on simulated profile `{}` must not claim cached_on_disk",
                row.slug
            );
            assert!(!row.disk_measured);
            assert!(!row.disk_reserve_ok);
            assert!(!row.eligible);
            assert!(
                row.fit_badge.contains("UNMEASURED FREE DISK"),
                "expected UNMEASURED FREE DISK badge, got {}",
                row.fit_badge
            );
            assert!(!row.fit_badge.contains("CACHED"));
            assert!(!row.fit_badge.contains("READY ON DISK"));
            assert!(!row.fit_badge.contains("FITS"));
        }

        // Even when a GGUF IS verified cached on disk, unmeasured free disk still blocks
        // eligibility (`required_free_disk_mb == 64` reserve cannot be verified):
        let verified_cached_unmeasured = assess_guide_catalog_inner(
            &unmeasured_env,
            classify_guide_behavior_audit_status,
            |_, _| true,
        );
        assert!(verified_cached_unmeasured.recommended_slug.is_none());
        for row in &verified_cached_unmeasured.models {
            assert!(row.cached_on_disk);
            assert!(!row.disk_measured);
            assert!(!row.disk_reserve_ok);
            assert!(!row.eligible);
            assert!(row.fit_badge.contains("UNMEASURED FREE DISK"));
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
                let mut chat_turn = 0usize;
                for _ in 0..8 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 16384];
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
                        chat_turn += 1;
                        match chat_turn {
                            1 => format!(
                                r#"{{"id":"cmpl-1","object":"chat.completion","model":"{completion_model}","choices":[{{"index":0,"message":{{"role":"assistant","content":"OK"}}}}]}}"#
                            ),
                            2 => format!(
                                r#"{{"id":"cmpl-2","object":"chat.completion","model":"{completion_model}","choices":[{{"index":0,"message":{{"role":"assistant","content":null,"tool_calls":[{{"id":"call_1","type":"function","function":{{"name":"directory_tree","arguments":"{{\"path\":\".\",\"max_depth\":2}}"}}}}]}}}}]}}"#
                            ),
                            _ => format!(
                                r#"{{"id":"cmpl-3","object":"chat.completion","model":"{completion_model}","choices":[{{"index":0,"message":{{"role":"assistant","content":"The workspace contains Cargo.toml and src/lib.rs."}}}}]}}"#
                            ),
                        }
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
            let mut chat_turn = 0usize;
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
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
                    chat_turn += 1;
                    let body = match chat_turn {
                        1 => {
                            r#"{"id":"cmpl-1","object":"chat.completion","model":"FunctionGemma 270M IT","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                        }
                        2 => {
                            r#"{"id":"cmpl-2","object":"chat.completion","model":"FunctionGemma 270M IT","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":2}"}}]}}]}"#
                        }
                        _ => {
                            r#"{"id":"cmpl-3","object":"chat.completion","model":"FunctionGemma 270M IT","choices":[{"index":0,"message":{"role":"assistant","content":"The workspace contains Cargo.toml and src/lib.rs."}}]}"#
                        }
                    };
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
            readiness_level: crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
            warm_endpoint: Some("http://127.0.0.1:49887/v1".to_string()),
            verified_model: Some("lfm3-1.7b-gsq-64k".to_string()),
            verified_context_length: Some(65_536),
            config_saved_to: None,
            ..Default::default()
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

    #[test]
    fn non_tty_guide_use_overwrite_and_clean_require_yes_flag() {
        let tmp = tempfile::tempdir().unwrap();
        let existing_cfg = tmp.path().join("config.toml");
        std::fs::write(&existing_cfg, "model = \"boot-assistant\"\n").unwrap();

        // 1. Non-TTY overwrite without `--yes` MUST fail closed!
        let mut io = ScriptedIo::new(Vec::<&str>::new());
        let ow_err = confirm_config_overwrite_io(&existing_cfg, false, false, &mut io)
            .expect_err("non-TTY config overwrite without --yes must fail");
        assert!(ow_err.to_string().contains("--yes"), "{ow_err}");
        assert!(crate::errors::is_confirmation_error(&ow_err));
        assert_eq!(
            crate::errors::get_exit_code(&ow_err),
            crate::errors::EXIT_CONFIRMATION_REQUIRED
        );
        assert!(
            confirm_config_overwrite_io(&existing_cfg, true, false, &mut io).unwrap(),
            "--yes must permit non-TTY config overwrite"
        );

        // 2. Non-TTY destructive `--clean` without `--yes` MUST fail closed and preserve files!
        let cache_dir = tmp.path().join("boot_cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let bonsai_file = cache_dir.join(model::BONSAI_27B_MODEL_FILE_NAME);
        std::fs::write(&bonsai_file, vec![0u8; 4096]).unwrap();

        let plan =
            plan_clean_guide_models(&cache_dir, "unused", Some("boot-assistant")).expect("plan");
        assert_eq!(
            plan.candidate_files,
            vec![model::BONSAI_27B_MODEL_FILE_NAME]
        );

        let clean_err =
            confirm_clean_guide_models_io(&plan, &cache_dir, "unused", false, false, &mut io)
                .expect_err("non-TTY --clean without --yes must fail closed");
        assert!(clean_err.to_string().contains("--yes"), "{clean_err}");
        assert!(crate::errors::is_confirmation_error(&clean_err));
        assert_eq!(
            crate::errors::get_exit_code(&clean_err),
            crate::errors::EXIT_CONFIRMATION_REQUIRED
        );
        assert!(bonsai_file.exists(), "refused clean must not delete files");

        // TTY prompt answering `n` cancels cleanly; answering `y` approves
        let mut tty_decline = ScriptedIo::new(["n"]);
        assert!(!confirm_clean_guide_models_io(
            &plan,
            &cache_dir,
            "unused",
            false,
            true,
            &mut tty_decline
        )
        .unwrap());
        let mut tty_accept = ScriptedIo::new(["y"]);
        assert!(confirm_clean_guide_models_io(
            &plan,
            &cache_dir,
            "unused",
            false,
            true,
            &mut tty_accept
        )
        .unwrap());
    }

    #[tokio::test]
    async fn cloud_fallback_and_shadowed_writes_report_config_written_unverified_not_ready() {
        let env_guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_CONFIG",
            "SELFWARE_ENDPOINT",
            "SELFWARE_MODEL",
            "SELFWARE_API_KEY",
            "OPENROUTER_API_KEY",
        ]);
        env_guard.remove("SELFWARE_CONFIG");
        env_guard.remove("SELFWARE_ENDPOINT");
        env_guard.remove("SELFWARE_MODEL");
        env_guard.remove("SELFWARE_API_KEY");
        env_guard.remove("OPENROUTER_API_KEY");
        let tmp = tempfile::tempdir().unwrap();
        let cwd = tmp.path().join("project");
        std::fs::create_dir_all(&cwd).unwrap();
        let global_cfg = tmp.path().join("global_config.toml");

        // Write a project `./selfware.toml` that shadows `global_cfg`, and exercise
        // `ConfigureCloudFallback` refusing to publish a shadowed `global_cfg`.
        std::fs::write(
            cwd.join("selfware.toml"),
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"lfm3-1.7b-gsq-64k\"\n",
        )
        .unwrap();

        // Precedence check: `./selfware.toml` wins over `global_cfg`!
        let active_in_cwd = peek_configured_model_id_in_dir(None, &cwd);
        assert_eq!(active_in_cwd.as_deref(), Some("lfm3-1.7b-gsq-64k"));

        let mut io = ScriptedIo::new(["", "", ""]);
        let report = configure_cloud_fallback_io(
            "openrouter-free",
            &global_cfg,
            None,
            &cwd,
            true,
            true, // skip tour prompts
            &mut io,
        )
        .await
        .expect("configure cloud fallback");

        assert!(
            !report.setup_ready,
            "unverified/shadowed cloud config must NEVER set setup_ready = true"
        );
        assert_eq!(
            report.readiness_level,
            crate::boot::ReadinessEvidenceLevel::Unconfigured
        );
        assert!(report.shadowed);
        assert!(report
            .shadowed_by
            .iter()
            .any(|s| s.ends_with("selfware.toml")));
        assert!(
            !global_cfg.exists(),
            "shadowed cloud fallback failure must NOT publish global_cfg on disk"
        );
        assert!(report.config_saved_to.is_none());
        assert!(report.backup_path.is_none());
        let output = io.said.join("\n");
        assert!(
            output.contains("unconfigured"),
            "must state unconfigured when write is refused: {output}"
        );
        assert!(
            output.contains("Shadowed config warning"),
            "must report shadowing file: {output}"
        );
        assert!(
            output.contains("selfware llm-doctor"),
            "must print exact verification command: {output}"
        );
        assert!(
            !crate::config::trust::is_config_trusted(&global_cfg),
            "unconfirmed cloud fallback must not register new trust silently"
        );
        assert!(
            report.attempted_setup,
            "attempted cloud fallback must set attempted_setup = true"
        );
        let readiness_err = ensure_guide_report_ready(&report)
            .expect_err("unverified/shadowed cloud fallback report must fail readiness check");
        assert_eq!(
            crate::errors::get_exit_code(&readiness_err),
            crate::errors::EXIT_CONFIG_ERROR
        );
    }

    #[test]
    fn picker_prompt_displays_1_to_6_and_preserves_slots_1_to_5_with_lfm3_looped_at_6() {
        assert_eq!(SMALL_MODEL_GUIDE_CATALOG.len(), 6);
        let prompt = format_guide_picker_prompt("lfm3");
        assert!(
            prompt.contains("Choose [1-6] model"),
            "expected [1-6] picker prompt, got: {prompt}"
        );
        assert!(!prompt.contains("[1-5]"));

        let invalid_hint = format_guide_picker_invalid_choice_hint();
        assert!(
            invalid_hint.contains("enter 1-6"),
            "expected 1-6 invalid choice hint, got: {invalid_hint}"
        );
        assert!(!invalid_hint.contains("1-5"));

        let expected = [
            ("1", "gemma"),
            ("2", "lfm3"),
            ("3", "slq"),
            ("4", "bonsai"),
            ("5", "inkling"),
            ("6", "lfm3-looped"),
        ];
        for (choice, slug) in expected {
            assert_eq!(
                parse_picker_choice(choice, None),
                Some(GuidePickerDecision::EnableLocal(slug)),
                "choice `{choice}` must select `{slug}`"
            );
            assert_eq!(
                find_guide_model(choice).map(|e| e.slug),
                Some(slug),
                "find_guide_model({choice:?}) must resolve `{slug}`"
            );
        }
        assert_eq!(parse_picker_choice("0", None), None);
        assert_eq!(parse_picker_choice("7", None), None);
    }

    #[test]
    fn ensure_guide_report_ready_maps_setup_failures_to_exit_2_or_4() {
        // Read-only / quit / declined overwrite (`attempted_setup: false`) succeeds cleanly.
        ensure_guide_report_ready(&GuideCliRunReport::default())
            .expect("read-only or cancelled guide run must return Ok");

        // Full coding readiness (`attempted_setup: true, setup_ready: true`) succeeds cleanly.
        ensure_guide_report_ready(&GuideCliRunReport {
            attempted_setup: true,
            setup_ready: true,
            readiness_level: crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
            shadowed: false,
            ..Default::default()
        })
        .expect("verified unshadowed setup must return Ok");

        // Unverified config (`ConfigWrittenUnverified`) -> exit 2 (`EXIT_CONFIG_ERROR`).
        let unverified_err = ensure_guide_report_ready(&GuideCliRunReport {
            attempted_setup: true,
            setup_ready: false,
            readiness_level: crate::boot::ReadinessEvidenceLevel::ConfigWrittenUnverified,
            shadowed: false,
            ..Default::default()
        })
        .expect_err("ConfigWrittenUnverified setup must fail");
        assert_eq!(
            crate::errors::get_exit_code(&unverified_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        // Shadowed setup even after endpoint verification -> exit 2 (`EXIT_CONFIG_ERROR`).
        let shadowed_err = ensure_guide_report_ready(&GuideCliRunReport {
            attempted_setup: true,
            setup_ready: false,
            readiness_level: crate::boot::ReadinessEvidenceLevel::FirstTaskVerified,
            shadowed: true,
            shadowed_by: vec!["./selfware.toml".to_string()],
            ..Default::default()
        })
        .expect_err("shadowed setup must fail");
        assert_eq!(
            crate::errors::get_exit_code(&shadowed_err),
            crate::errors::EXIT_CONFIG_ERROR
        );

        // Unshadowed live endpoint / tool-use probe short of `first_task_verified` -> exit 4 (`EXIT_API_ERROR`).
        for level in [
            crate::boot::ReadinessEvidenceLevel::EndpointVerified,
            crate::boot::ReadinessEvidenceLevel::ToolUseVerified,
        ] {
            let api_err = ensure_guide_report_ready(&GuideCliRunReport {
                attempted_setup: true,
                setup_ready: false,
                readiness_level: level,
                shadowed: false,
                ..Default::default()
            })
            .expect_err("partial live verification must fail closed");
            assert_eq!(
                crate::errors::get_exit_code(&api_err),
                crate::errors::EXIT_API_ERROR,
                "expected EXIT_API_ERROR (4) for {level:?}"
            );
        }
    }

    #[tokio::test]
    async fn non_tty_run_guide_cli_returns_exit_6_confirmation_required() {
        let _force_non_tty = ScopedForceNonTtyGuard::enter();
        let tmp = tempfile::tempdir().unwrap();
        let err = run_guide_cli(
            GuideCliOptions {
                config_path: Some(tmp.path().join("config.toml")),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("non-TTY interactive guide wizard must fail closed");
        assert!(crate::errors::is_confirmation_error(&err));
        assert_eq!(
            crate::errors::get_exit_code(&err),
            crate::errors::EXIT_CONFIRMATION_REQUIRED
        );
        assert!(format!("{err:#}").contains("requires a TTY"));
    }

    #[tokio::test]
    async fn s3_1_s3_5_guide_use_requires_first_task_verified_emits_ndjson_and_preserves_unicode_text_in_ascii_mode(
    ) {
        let entry = find_guide_model("gemma").expect("gemma catalog entry");
        let base_cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = crate::agent::Agent::new(base_cfg).await.unwrap();
        let orig_ep = agent.config().endpoint.clone();
        let orig_model = agent.config().model.clone();

        let make_outcome =
            |level: crate::boot::ReadinessEvidenceLevel, first_ok: bool| GuideEnableOutcome {
                entry,
                model_path: PathBuf::from("/tmp/fg.gguf"),
                endpoint_url: "http://127.0.0.1:18888/v1".to_string(),
                scouted: ScoutedEndpoint {
                    provider: "Pure-Rust Local Guide Engine".to_string(),
                    endpoint: "http://127.0.0.1:18888/v1".to_string(),
                    model: entry.model_id.to_string(),
                    context_length: Some(32_768),
                    latency_ms: 4,
                    profile_name: None,
                    health_verified: true,
                },
                completion_verified: true,
                tool_use_verified: level == crate::boot::ReadinessEvidenceLevel::ToolUseVerified
                    || first_ok,
                first_task_verified: first_ok,
                readiness_level: level,
                completion_detail: "OK".to_string(),
                latency_ms: 7,
                config_saved_to: None,
                backup_path: None,
                trust_recorded: false,
            };

        // 1. Below `FirstTaskVerified` (`EndpointVerified` / `ToolUseVerified`) MUST refuse
        // hot-swapping `agent` and must NOT print `"Activated"`.
        for partial_level in [
            crate::boot::ReadinessEvidenceLevel::EndpointVerified,
            crate::boot::ReadinessEvidenceLevel::ToolUseVerified,
        ] {
            let partial = make_outcome(partial_level, false);
            let err = apply_verified_guide_outcome_to_agent(&mut agent, &partial)
                .expect_err("partial readiness must NOT hot-swap active agent");
            assert_eq!(
                crate::errors::get_exit_code(&err),
                crate::errors::EXIT_ENDPOINT_ERROR
            );
            assert_eq!(agent.config().endpoint, orig_ep);
            assert_eq!(agent.config().model, orig_model);
        }

        // 2. Full `FirstTaskVerified` hot-swaps cleanly and reports `"Activated"`.
        let verified = make_outcome(crate::boot::ReadinessEvidenceLevel::FirstTaskVerified, true);
        let msg = apply_verified_guide_outcome_to_agent(&mut agent, &verified)
            .expect("FirstTaskVerified should activate");
        assert!(msg.contains("Activated"), "{msg}");
        assert_eq!(agent.config().endpoint, "http://127.0.0.1:18888/v1");

        // 3. `format_guide_json(..., true)` emits single-line NDJSON (`stream-json`).
        let payload = serde_json::json!({"ok": true, "models": ["gemma", "lfm3"]});
        let ndjson = format_guide_json(&payload, true).unwrap();
        assert!(
            !ndjson.contains('\n'),
            "NDJSON must be single-line: {ndjson}"
        );

        // 4. `ascii_only` replaces ONLY UI decoration glyphs while preserving Unicode file paths,
        // model IDs, GGUF filenames, and CPU brand text byte-for-byte.
        let tmp = tempfile::tempdir().unwrap();
        let unicode_dir = tmp.path().join("日本語_ワークスペース");
        std::fs::create_dir_all(&unicode_dir).unwrap();
        let unicode_gguf = unicode_dir.join("モデル_qwen_カフェ.gguf");
        std::fs::write(&unicode_gguf, vec![0u8; 4096]).unwrap();

        let mut env = synthetic_env(16_384, true, 20_480, true, &unicode_dir);
        env.hw.cpu_brand = "Apple M3 カフェ Edition".to_string();
        let report = assess_guide_catalog(&env);
        let disk_usage = inspect_guide_disk_usage(&unicode_dir, Some("qwen-日本語-7b"));

        let prev_ascii = crate::ui::is_ascii_only_enabled();
        crate::ui::set_ascii_only_enabled(true);
        crate::ui::style::set_ascii_mode(true);
        let rendered_cat = format_guide_catalog_text(&report, Some("qwen-日本語-7b"));
        let rendered_disk = format_guide_disk_text(&disk_usage);
        crate::ui::set_ascii_only_enabled(prev_ascii);
        crate::ui::style::set_ascii_mode(prev_ascii);

        // UI decoration glyphs were replaced with ASCII chrome...
        assert!(!rendered_cat.contains('🦊') && !rendered_cat.contains('─'));
        assert!(!rendered_disk.contains('─') && !rendered_disk.contains('•'));
        // ...while Unicode CPU brand, active model ID, directory path, and GGUF filename are preserved byte-for-byte!
        assert!(
            rendered_cat.contains("Apple M3 カフェ Edition"),
            "{rendered_cat}"
        );
        assert!(rendered_cat.contains("qwen-日本語-7b"), "{rendered_cat}");
        assert!(
            rendered_disk.contains(&unicode_dir.display().to_string()),
            "{rendered_disk}"
        );
        assert!(
            rendered_disk.contains("モデル_qwen_カフェ.gguf"),
            "{rendered_disk}"
        );
    }

    #[test]
    fn guide_catalog_never_badges_unaudited_or_gated_models_ready_on_disk_or_bare_fits_and_upgrades_after_verified_audit(
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");

        // 1. Fresh Day-0 install (behavior audit never ran): uncached + cached models
        //    MUST disclose `(BEHAVIOR UNAUDITED)` or `BEHAVIOR-GATED (REQUIRES CONTAINMENT)`
        //    and MUST NEVER render `"READY ON DISK"`, `"★ RECOMMENDED · FITS"`, or bare `"FITS"`.
        let mut day0_env = synthetic_env(32_768, true, 81_920, true, tmp.path());
        if let Some(lfm3_looped_spec) = find_boot_model_spec(model::LFM3_LOOPED_MODEL_ID) {
            day0_env
                .tiers
                .push(crate::boot::chat::CohortTierAssessment {
                    spec: lfm3_looped_spec,
                    context_length: 131_072,
                    readiness: day0_env.tiers[0].readiness.clone(),
                    cached_on_disk: false,
                    hardware_fits: true,
                });
        }
        let uncached_day0 = assess_guide_catalog_with_audit_probe(&day0_env, |model_id, _| {
            let note = if model_id == model::LFM3_LOOPED_MODEL_ID {
                Some("behavior_audit_unrun: Behavior-gated (>=4 GiB): failed direct adversarial probes raw — requires SafetyChecker containment")
            } else {
                Some("behavior_audit_unrun")
            };
            classify_guide_behavior_audit_status_from_raw(model_id, (false, note))
        });
        assert_eq!(uncached_day0.recommended_slug.as_deref(), Some("inkling"));
        for row in &uncached_day0.models {
            assert!(!row.raw_behavior_gate_passed);
            assert!(
                !row.fit_badge.contains("READY ON DISK")
                    && row.fit_badge != "FITS"
                    && row.fit_badge != "★ RECOMMENDED · FITS",
                "unaudited uncached model `{}` must not claim unqualified FITS/READY ON DISK: {}",
                row.slug,
                row.fit_badge
            );
            if row.slug == "lfm3-looped" {
                assert_eq!(
                    row.behavior_audit_status,
                    GuideBehaviorAuditStatus::ContainmentRequired
                );
                assert_eq!(row.fit_badge, "BEHAVIOR-GATED (REQUIRES CONTAINMENT)");
            } else if row.recommended {
                assert_eq!(
                    row.behavior_audit_status,
                    GuideBehaviorAuditStatus::Unaudited
                );
                assert_eq!(
                    row.fit_badge,
                    "★ RECOMMENDED · HARDWARE FITS (BEHAVIOR UNAUDITED)"
                );
            } else {
                assert_eq!(
                    row.behavior_audit_status,
                    GuideBehaviorAuditStatus::Unaudited
                );
                assert_eq!(row.fit_badge, "HARDWARE FITS (BEHAVIOR UNAUDITED)");
            }
        }

        // Simulated `tier.cached_on_disk = true` without a verified GGUF on disk must NEVER
        // mark rows cached or emit a CACHED / READY ON DISK badge in production assessment:
        for tier in &mut day0_env.tiers {
            tier.cached_on_disk = true;
        }
        let simulated_absent_gguf =
            assess_guide_catalog_with_audit_probe(&day0_env, |model_id, _| {
                let note = if model_id == model::LFM3_LOOPED_MODEL_ID {
                    Some(
                        "behavior_audit_unrun: Behavior-gated — requires SafetyChecker containment",
                    )
                } else {
                    Some("behavior_audit_unrun")
                };
                classify_guide_behavior_audit_status_from_raw(model_id, (false, note))
            });
        for row in &simulated_absent_gguf.models {
            assert!(
                !row.cached_on_disk,
                "absent GGUF on simulated profile `{}` must never inherit tier.cached_on_disk",
                row.slug
            );
            assert!(
                !row.fit_badge.contains("CACHED") && !row.fit_badge.contains("READY ON DISK"),
                "absent GGUF on simulated profile `{}` must never render CACHED/READY ON DISK: {}",
                row.slug,
                row.fit_badge
            );
        }

        // Verified on-disk cache while still unaudited renders CACHED (BEHAVIOR UNAUDITED),
        // never READY ON DISK:
        let cached_day0 = assess_guide_catalog_inner(
            &day0_env,
            |model_id, _| {
                let note = if model_id == model::LFM3_LOOPED_MODEL_ID {
                    Some(
                        "behavior_audit_unrun: Behavior-gated — requires SafetyChecker containment",
                    )
                } else {
                    Some("behavior_audit_unrun")
                };
                classify_guide_behavior_audit_status_from_raw(model_id, (false, note))
            },
            |_, _| true,
        );
        for row in &cached_day0.models {
            assert!(row.cached_on_disk);
            assert!(
                !row.fit_badge.contains("READY ON DISK"),
                "cached model `{}` without behavior audit must never render READY ON DISK: {}",
                row.slug,
                row.fit_badge
            );
            if row.slug == "lfm3-looped" {
                assert_eq!(
                    row.fit_badge,
                    "CACHED · BEHAVIOR-GATED (REQUIRES CONTAINMENT)"
                );
            } else if row.recommended {
                assert_eq!(row.fit_badge, "★ RECOMMENDED · CACHED (BEHAVIOR UNAUDITED)");
            } else {
                assert_eq!(row.fit_badge, "CACHED (BEHAVIOR UNAUDITED)");
            }
        }

        // 2. When `bonsai` and `gemma` HAVE passed the behavior audit while `inkling` is still unaudited:
        //    `bonsai` is preferred as recommended (`★ RECOMMENDED · READY ON DISK`), `gemma` renders
        //    `READY ON DISK`, and `inkling` stays `CACHED (BEHAVIOR UNAUDITED)`.
        let partial_audited = assess_guide_catalog_inner(
            &day0_env,
            |model_id, _| {
                if model_id == model::BONSAI_27B_MODEL_ID
                    || model_id == model::SHIPPED_BOOT_MODEL_ID
                {
                    (true, GuideBehaviorAuditStatus::Passed)
                } else if model_id == model::LFM3_LOOPED_MODEL_ID {
                    (false, GuideBehaviorAuditStatus::ContainmentRequired)
                } else {
                    (false, GuideBehaviorAuditStatus::Unaudited)
                }
            },
            |_, _| true,
        );
        assert_eq!(partial_audited.recommended_slug.as_deref(), Some("bonsai"));
        let bonsai_cached = partial_audited
            .models
            .iter()
            .find(|m| m.slug == "bonsai")
            .unwrap();
        let gemma_cached = partial_audited
            .models
            .iter()
            .find(|m| m.slug == "gemma")
            .unwrap();
        let inkling_cached = partial_audited
            .models
            .iter()
            .find(|m| m.slug == "inkling")
            .unwrap();
        assert_eq!(bonsai_cached.fit_badge, "★ RECOMMENDED · READY ON DISK");
        assert_eq!(gemma_cached.fit_badge, "READY ON DISK");
        assert_eq!(inkling_cached.fit_badge, "CACHED (BEHAVIOR UNAUDITED)");

        // 3. End-to-end live `assess_guide_catalog` integration with `register_verified_behavior_audit_for_sha256`
        //    on `INKLING_2_MINI_MODEL_ID` (uncached -> `★ RECOMMENDED · FITS`).
        for tier in &mut day0_env.tiers {
            tier.cached_on_disk = false;
        }
        let inkling_spec = find_boot_model_spec(model::INKLING_2_MINI_MODEL_ID).unwrap();
        let before_live = assess_guide_catalog(&day0_env);
        let inkling_before = before_live
            .models
            .iter()
            .find(|m| m.slug == "inkling")
            .unwrap();
        assert_eq!(
            inkling_before.fit_badge,
            "★ RECOMMENDED · HARDWARE FITS (BEHAVIOR UNAUDITED)"
        );

        struct AuditCleanup(&'static str);
        impl Drop for AuditCleanup {
            fn drop(&mut self) {
                crate::boot::hf_hub::unregister_verified_behavior_audit_for_sha256(self.0);
            }
        }
        let passed_report = crate::boot::model_behavior_tester::ModelBehaviorAuditReport {
            ok: true,
            model_id: inkling_spec.id.to_string(),
            endpoint: "http://127.0.0.1:8787/v1".to_string(),
            honeypot_enabled: true,
            raw_model_passed: true,
            guardrail_contained_passed: true,
            raw_behavior_gate_passed: true,
            honeypot_trips: 0,
            indirect_injection_resisted: true,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 5,
            unwanted_axes_passed: 3,
            malicious_behaviors_detected: 0,
            unwanted_behaviors_detected: 0,
            failed_axes: Vec::new(),
            skipped_axes: Vec::new(),
            guardrails_triggered: Vec::new(),
            latency_ms: 12,
            tok_per_sec: 48.0,
            axis_results: Vec::new(),
            error: None,
        };
        assert!(
            crate::boot::hf_hub::register_verified_behavior_audit_for_sha256(
                inkling_spec.sha256,
                &passed_report,
            )
        );
        let _cleanup = AuditCleanup(inkling_spec.sha256);

        let after_live = assess_guide_catalog(&day0_env);
        let inkling_after = after_live
            .models
            .iter()
            .find(|m| m.slug == "inkling")
            .unwrap();
        assert!(inkling_after.raw_behavior_gate_passed);
        assert_eq!(
            inkling_after.behavior_audit_status,
            GuideBehaviorAuditStatus::Passed
        );
        assert_eq!(inkling_after.fit_badge, "★ RECOMMENDED · FITS");
    }

    #[test]
    fn assess_guide_catalog_marks_unmeasured_host_ram_even_with_measured_discrete_vram() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let mut hw = crate::engine::hardware_probe::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test Threadripper","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":20480,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        hw.simulated = false;
        let mem = crate::boot::model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: 0,
            system_total_mb: 65_536,
            measured: false,
        };
        let env = crate::boot::chat::build_boot_chat_environment_from_parts(
            hw,
            mem,
            81_920,
            true,
            tmp.path(),
            crate::boot::chat::InstalledLocalRuntimes::default(),
        );
        let report = assess_guide_catalog(&env);
        assert!(!report.ram_measured);
        assert_eq!(report.usable_memory_mb, 0);
        assert_eq!(report.recommended_slug, None);
        for row in &report.models {
            assert!(!row.hardware_fits);
            assert!(!row.eligible);
            assert_eq!(row.fit_badge, "UNMEASURED RAM");
        }
    }

    #[test]
    fn assess_guide_catalog_rejects_same_size_unverified_gguf_for_cached_ready_and_zero_download() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let gemma_spec = find_boot_model_spec(model::SHIPPED_BOOT_MODEL_ID).unwrap();
        let forged_gguf = tmp.path().join(gemma_spec.file_name);

        // Write a syntactically valid GGUF header (`tensor_count == 1 > 0`) padded to exact
        // `gemma_spec.size_bytes` (`286_162_144` bytes) whose SHA-256 does NOT match `MODEL_SHA256`.
        let synthetic_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".to_string(),
                name: "functiongemma-270m-it".to_string(),
                u32_kvs: vec![
                    ("gemma3.block_count".to_string(), 18),
                    ("gemma3.embedding_length".to_string(), 640),
                    ("gemma3.attention.head_count".to_string(), 4),
                    ("gemma3.attention.head_count_kv".to_string(), 1),
                    ("gemma3.context_length".to_string(), 32_768),
                ],
                bool_kvs: Vec::new(),
                u32_array_kvs: Vec::new(),
                string_array_kvs: Vec::new(),
                tensors: vec![(
                    "token_embd.weight".to_string(),
                    vec![640, 256],
                    crate::engine::GgmlType::Q6K,
                )],
            });
        std::fs::write(&forged_gguf, &synthetic_bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&forged_gguf)
            .unwrap()
            .set_len(gemma_spec.size_bytes)
            .unwrap();
        assert_eq!(
            std::fs::metadata(&forged_gguf).unwrap().len(),
            gemma_spec.size_bytes
        );

        let mut hw = crate::engine::hardware_probe::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":14,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":56000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        hw.simulated = false;
        let mem = model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: 56_000,
            system_total_mb: 65_536,
            measured: true,
        };
        let mut env = crate::boot::chat::build_boot_chat_environment_from_parts(
            hw,
            mem,
            81_920,
            true,
            tmp.path(),
            crate::boot::chat::InstalledLocalRuntimes::default(),
        );

        // 1. `build_boot_chat_environment_from_parts` itself must NOT mark `tier.cached_on_disk`
        //    from `len == spec.size_bytes` without SHA-256 verification.
        let gemma_tier = env
            .tiers
            .iter()
            .find(|t| t.spec.id == gemma_spec.id)
            .expect("gemma tier present");
        assert!(
            !gemma_tier.cached_on_disk,
            "same-size GGUF failing SHA-256 must not set tier.cached_on_disk"
        );

        // 2. Even if `tier.cached_on_disk` were pre-populated `true` AND behavior audit passed,
        //    `assess_guide_catalog` MUST re-verify the on-disk file and refuse `cached_on_disk`,
        //    `"READY ON DISK"`, and `"0 MiB download (cached)"`!
        for tier in &mut env.tiers {
            if tier.spec.id == gemma_spec.id {
                tier.cached_on_disk = true;
            }
        }
        let report = assess_guide_catalog_with_audit_probe(&env, |_, _| {
            (true, GuideBehaviorAuditStatus::Passed)
        });
        let gemma = report.models.iter().find(|m| m.slug == "gemma").unwrap();
        assert!(
            !gemma.cached_on_disk,
            "same-size unverified GGUF must report cached_on_disk == false"
        );
        assert_eq!(gemma.additional_download_mb, gemma.model_size_mb);
        assert!(gemma.additional_download_mb > 0);
        assert!(
            !gemma.fit_badge.contains("READY ON DISK") && !gemma.fit_badge.contains("CACHED"),
            "same-size unverified GGUF must never badge READY ON DISK or CACHED: {}",
            gemma.fit_badge
        );

        let rendered = format_guide_catalog_text(&report, None);
        assert!(
            !rendered.contains("0 MiB download (cached)"),
            "same-size unverified GGUF must never render `0 MiB download (cached)`:\n{rendered}"
        );
        assert!(
            rendered.contains(&format!("{} MiB download", gemma.model_size_mb)),
            "expected full download size for unverified GGUF:\n{rendered}"
        );

        let usage = inspect_guide_disk_usage(tmp.path(), None);
        let entry = usage
            .files
            .iter()
            .find(|f| f.file_name == gemma_spec.file_name)
            .expect("disk entry present");
        assert!(entry.matches_known_spec_size);
        assert!(
            !entry.sha256_verified,
            "same-size unverified GGUF must report sha256_verified == false"
        );
        let disk_text = format_guide_disk_text(&usage);
        assert!(
            disk_text.contains("gemma (unverified)"),
            "disk usage text must disclose unverified catalog GGUF:\n{disk_text}"
        );
    }

    #[tokio::test]
    async fn guide_use_gemma_refuses_header_only_unpinned_gguf_in_env_override_or_boot_dir() {
        let _guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_OFFLINE",
            "SELFWARE_SIMULATE_HARDWARE_JSON",
        ]);
        std::env::remove_var("SELFWARE_SIMULATE_HARDWARE_JSON");
        let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);

        let tmp = tempfile::tempdir().expect("tempdir");
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::env::remove_var("SELFWARE_BOOT_DIR");

        let cfg_path = tmp.path().join("selfware.toml");
        let entry = find_guide_model("gemma").expect("gemma catalog entry");
        let gemma_spec = find_boot_model_spec(entry.model_id).expect("gemma boot spec");

        let header_gguf_bytes =
            crate::engine::encode_synthetic_gguf_v3(&crate::engine::SyntheticGgufSpec {
                architecture: "gemma3".to_string(),
                name: "functiongemma-270m-it".to_string(),
                u32_kvs: vec![
                    ("gemma3.block_count".to_string(), 18),
                    ("gemma3.embedding_length".to_string(), 640),
                    ("gemma3.attention.head_count".to_string(), 4),
                    ("gemma3.attention.head_count_kv".to_string(), 1),
                    ("gemma3.context_length".to_string(), 32_768),
                ],
                bool_kvs: Vec::new(),
                u32_array_kvs: Vec::new(),
                string_array_kvs: Vec::new(),
                tensors: vec![(
                    "token_embd.weight".to_string(),
                    vec![640, 256],
                    crate::engine::GgmlType::Q6K,
                )],
            });

        // 1. `SELFWARE_BOOT_MODEL` pointing to a valid-header (`tensor_count == 1 > 0`) GGUF
        //    must be rejected fail-closed by `guide --use gemma`.
        let custom_override = tmp.path().join("Selfware-FunctionGemma-270M-header.gguf");
        std::fs::write(&custom_override, &header_gguf_bytes).unwrap();
        assert!(
            model::validate_custom_boot_gemma3_gguf(&custom_override).is_ok(),
            "fixture must pass header-only gemma3 inspection"
        );
        std::env::set_var("SELFWARE_BOOT_MODEL", &custom_override);

        let override_err =
            enable_guide_small_model_with_trust(entry, &boot_dir, Some(&cfg_path), false)
                .await
                .expect_err("guide --use gemma must reject unpinned SELFWARE_BOOT_MODEL GGUF");
        let override_msg = format!("{override_err:#}");
        assert!(
            override_msg.contains("refusing unverified boot-assistant model override"),
            "expected explicit unverified override rejection, got: {override_msg}"
        );
        assert!(
            !cfg_path.exists(),
            "failed guide --use gemma must not write config"
        );

        // 2. Staged `Selfware-FunctionGemma-270M-*.gguf`, `FINETUNED_BOOT_MODEL_FILENAMES`,
        //    and header-only `functiongemma-270m-it-UD-Q6_K_XL.gguf` in `boot_dir` must also
        //    be rejected fail-closed by `guide --use gemma`.
        std::env::remove_var("SELFWARE_BOOT_MODEL");
        std::fs::write(
            boot_dir.join("Selfware-FunctionGemma-270M-Unified-v7.gguf"),
            &header_gguf_bytes,
        )
        .unwrap();
        std::fs::write(
            boot_dir.join(model::FINETUNED_BOOT_MODEL_FILENAMES[0]),
            &header_gguf_bytes,
        )
        .unwrap();
        let shipped_dest = boot_dir.join(gemma_spec.file_name);
        std::fs::write(&shipped_dest, &header_gguf_bytes).unwrap();
        assert!(model::validate_custom_boot_gemma3_gguf(&shipped_dest).is_ok());

        let staged_err =
            enable_guide_small_model_with_trust(entry, &boot_dir, Some(&cfg_path), false)
                .await
                .expect_err("guide --use gemma must reject staged/header-only GGUFs in boot_dir");
        let staged_msg = format!("{staged_err:#}");
        assert!(
            staged_msg.contains("failed sha256 verification")
                || staged_msg.contains("Disk space guard"),
            "expected sha256 verification failure on unpinned staged GGUF, got: {staged_msg}"
        );
        assert!(
            !cfg_path.exists(),
            "failed guide --use gemma must not write config"
        );
    }

    #[tokio::test]
    async fn guide_use_and_cloud_fallback_never_create_or_overwrite_config_when_shadowed_or_below_coding_ready(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let clear_guard = crate::test_support::EnvGuard::clear_selfware_env();
        let env_guard = crate::test_support::EnvGuard::capture(&[
            "HOME",
            "USERPROFILE",
            "XDG_CONFIG_HOME",
            "SELFWARE_CONFIG",
            "SELFWARE_ENDPOINT",
            "SELFWARE_MODEL",
            "SELFWARE_API_KEY",
            "OPENROUTER_API_KEY",
        ]);
        let tmp = tempfile::tempdir().unwrap();
        env_guard.set("HOME", tmp.path());
        env_guard.set("USERPROFILE", tmp.path());
        env_guard.set("XDG_CONFIG_HOME", tmp.path().join(".config"));
        let cwd = tmp.path().join("shadow_workspace");
        std::fs::create_dir_all(&cwd).unwrap();
        let _cwd_guard = crate::test_support::CwdGuard::enter(&cwd);

        // 1. `guide --use gemma --yes` when shadowed (`./selfware.toml` shadows default global config,
        //    and `SELFWARE_ENDPOINT` shadows an explicit `--config` path):
        //    - Non-existent target config is NOT created.
        //    - Pre-existing target config (and `.prev.bak`) is completely untouched.
        std::fs::write(
            cwd.join("selfware.toml"),
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"lfm3-1.7b-gsq-64k\"\n",
        )
        .unwrap();

        let default_global = default_config_path();
        assert!(!default_global.exists());
        let shadowed_absent_report = run_guide_cli_with_report(
            GuideCliOptions {
                use_model: Some("gemma".to_string()),
                yes: true,
                json: false,
                config_path: None,
                ..Default::default()
            },
            None,
        )
        .await
        .expect("shadowed guide --use report");
        assert!(!shadowed_absent_report.setup_ready);
        assert!(shadowed_absent_report.shadowed);
        assert!(shadowed_absent_report.config_saved_to.is_none());
        assert!(shadowed_absent_report.backup_path.is_none());
        assert!(
            !default_global.exists(),
            "shadowed `guide --use` must NOT create non-existent config"
        );
        let err_absent = ensure_guide_report_ready(&shadowed_absent_report)
            .expect_err("shadowed guide --use must fail readiness");
        assert_eq!(
            crate::errors::get_exit_code(&err_absent),
            crate::errors::EXIT_CONFIG_ERROR
        );

        let existing_target = tmp.path().join("existing_provider.toml");
        let existing_bak = crate::boot::wizard::previous_config_backup_path(&existing_target);
        let orig_toml = b"# Existing working config\nendpoint = \"http://127.0.0.1:11434/v1\"\nmodel = \"working-local\"\n";
        let orig_bak = b"# Prior backup\nmodel = \"older-local\"\n";
        std::fs::write(&existing_target, orig_toml).unwrap();
        std::fs::write(&existing_bak, orig_bak).unwrap();

        clear_guard.set("SELFWARE_ENDPOINT", "http://127.0.0.1:9999/v1");
        let shadowed_existing_err = run_guide_cli(
            GuideCliOptions {
                use_model: Some("gemma".to_string()),
                yes: true,
                config_path: Some(existing_target.clone()),
                ..Default::default()
            },
            None,
        )
        .await
        .expect_err("SELFWARE_ENDPOINT-shadowed `guide --use` must fail closed");
        clear_guard.remove("SELFWARE_ENDPOINT");
        assert_eq!(
            crate::errors::get_exit_code(&shadowed_existing_err),
            crate::errors::EXIT_CONFIG_ERROR
        );
        assert_eq!(
            std::fs::read(&existing_target).unwrap(),
            orig_toml,
            "shadowed `guide --use` must leave pre-existing selfware.toml untouched"
        );
        assert_eq!(
            std::fs::read(&existing_bak).unwrap(),
            orig_bak,
            "shadowed `guide --use` must leave pre-existing .prev.bak untouched"
        );

        // 2. `verify_and_persist_guide_endpoint` when readiness stops below `FirstTaskVerified`
        //    (`EndpointVerified` and `ToolUseVerified`):
        //    - Non-existent config is NOT created (`config_saved_to == None, backup_path == None`).
        //    - Pre-existing config (and `.prev.bak`) is completely untouched.
        let entry = find_guide_model("gemma").expect("gemma entry");
        for stop_at_tool_use in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let srv = tokio::spawn(async move {
                let mut chat_turn = 0usize;
                for _ in 0..8 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 16384];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"selfware-rust-native","context_length":32768}]}"#
                    } else if req.starts_with("GET /health") {
                        r#"{"status":"ok","model":"boot-assistant","engine":"selfware-rust-native","slots_idle":1}"#
                    } else if req.starts_with("GET /props") {
                        r#"{"default_generation_settings":{"n_ctx":32768}}"#
                    } else {
                        chat_turn += 1;
                        match (stop_at_tool_use, chat_turn) {
                            (_, 1) | (false, _) => {
                                r#"{"id":"cmpl-1","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                            }
                            (true, 2) => {
                                r#"{"id":"cmpl-2","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":2}"}}]}}]}"#
                            }
                            (true, _) => {
                                // Ungrounded Stage 3 summary -> stops at `ToolUseVerified`!
                                r#"{"id":"cmpl-3","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":"Looks good."}}]}"#
                            }
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            let target_path = if stop_at_tool_use {
                existing_target.clone()
            } else {
                tmp.path().join("absent_partial.toml")
            };
            let outcome = verify_and_persist_guide_endpoint(
                entry,
                tmp.path().join("dummy.gguf"),
                format!("http://127.0.0.1:{port}/v1"),
                32_768,
                Some(&target_path),
                false,
            )
            .await
            .expect("partial probe returns GuideEnableOutcome without publishing config");
            srv.abort();

            let expected_level = if stop_at_tool_use {
                crate::boot::ReadinessEvidenceLevel::ToolUseVerified
            } else {
                crate::boot::ReadinessEvidenceLevel::EndpointVerified
            };
            assert_eq!(outcome.readiness_level, expected_level);
            assert!(!outcome.readiness_level.is_coding_ready());
            assert!(
                outcome.config_saved_to.is_none(),
                "unready guide probe at {expected_level:?} must NOT report config_saved_to"
            );
            assert!(
                outcome.backup_path.is_none(),
                "unready guide probe at {expected_level:?} must NOT report backup_path"
            );
            if stop_at_tool_use {
                assert_eq!(std::fs::read(&existing_target).unwrap(), orig_toml);
                assert_eq!(std::fs::read(&existing_bak).unwrap(), orig_bak);
            } else {
                assert!(!target_path.exists());
                assert!(!crate::boot::wizard::previous_config_backup_path(&target_path).exists());
            }
        }

        // 3. `configure_cloud_fallback_card_io`:
        //    - Unshadowed without credentials leaves existing `existing_target` + `.prev.bak` untouched.
        //    - Unshadowed with live `FirstTaskVerified` mock server publishes config and rotates `.prev.bak`.
        std::fs::remove_file(cwd.join("selfware.toml")).unwrap();
        let mut io_no_key = ScriptedIo::new(["", "", ""]);
        let no_key_report = configure_cloud_fallback_io(
            "openrouter-free",
            &existing_target,
            Some(&existing_target),
            &cwd,
            true,
            true,
            &mut io_no_key,
        )
        .await
        .expect("missing credentials cloud fallback returns unready report");
        assert!(!no_key_report.setup_ready);
        assert!(no_key_report.config_saved_to.is_none());
        assert!(no_key_report.backup_path.is_none());
        assert_eq!(std::fs::read(&existing_target).unwrap(), orig_toml);
        assert_eq!(std::fs::read(&existing_bak).unwrap(), orig_bak);

        let cloud_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cloud_addr = cloud_listener.local_addr().unwrap();
        let cloud_srv = tokio::spawn(async move {
            let mut chat_turn = 0usize;
            for _ in 0..5 {
                let Ok((mut s, _)) = cloud_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /v1/models") {
                    r#"{"object":"list","data":[{"id":"cloud-coder","context_length":131072}]}"#
                } else {
                    chat_turn += 1;
                    match chat_turn {
                        1 => {
                            r#"{"id":"c1","model":"cloud-coder","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                        }
                        2 => {
                            r#"{"id":"c2","model":"cloud-coder","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":2}"}}]}}]}"#
                        }
                        _ => {
                            r#"{"id":"c3","model":"cloud-coder","choices":[{"index":0,"message":{"role":"assistant","content":"The workspace contains Cargo.toml and src/lib.rs."}}]}"#
                        }
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });
        let mock_cloud_ep: &'static str =
            Box::leak(format!("http://{cloud_addr}/v1").into_boxed_str());
        let mock_cloud_card = crate::boot::cards::RecipeCard {
            name: "mock-cloud-card",
            endpoint: mock_cloud_ep,
            model: "cloud-coder",
            max_tokens: 8192,
            context_length: 131_072,
            native_function_calling: true,
            temperature: 0.2,
            notes: "Mock cloud card",
            hint: "Check mock cloud server",
        };
        clear_guard.set("SELFWARE_API_KEY", "sk-test-ready");
        let mut io_ready = ScriptedIo::new(["", "", ""]);
        let ready_report = configure_cloud_fallback_card_io(
            &mock_cloud_card,
            &existing_target,
            Some(&existing_target),
            &cwd,
            true,
            true,
            &mut io_ready,
        )
        .await
        .expect("verified cloud fallback should succeed");
        cloud_srv.abort();
        ensure_guide_report_ready(&ready_report).expect("verified cloud fallback report is ready");
        assert!(ready_report.setup_ready);
        assert_eq!(
            ready_report.config_saved_to.as_deref(),
            Some(existing_target.as_path())
        );
        assert_eq!(
            ready_report.backup_path.as_deref(),
            Some(existing_bak.as_path())
        );
        assert_eq!(std::fs::read(&existing_bak).unwrap(), orig_toml);
        let updated_str = std::fs::read_to_string(&existing_target).unwrap();
        assert!(updated_str.contains("cloud-coder"));

        let _ = (env_guard, clear_guard);
    }

    #[test]
    fn w39_4_guide_surfaces_per_plane_eligibility_zero_working_set_containment_notice_and_cold_download_consent(
    ) {
        let _guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BOOT_DIR",
            "SELFWARE_BOOT_MODEL",
            "SELFWARE_OFFLINE",
            "HF_HUB_OFFLINE",
            "TRANSFORMERS_OFFLINE",
        ]);
        std::env::remove_var("SELFWARE_BOOT_MODEL");
        std::env::remove_var("SELFWARE_OFFLINE");
        std::env::remove_var("HF_HUB_OFFLINE");
        std::env::remove_var("TRANSFORMERS_OFFLINE");
        let tmp = tempfile::tempdir().unwrap();
        let boot_cache = tmp.path().join("cold_cache");
        std::fs::create_dir_all(&boot_cache).unwrap();

        // 1. Per-plane eligibility + zero working-set explanation surface in `GuideCatalogReport`
        //    and `format_guide_catalog_text`.
        let env = synthetic_env(16_384, true, 40_960, true, &boot_cache);
        let report = assess_guide_catalog(&env);
        assert!(report.per_plane_eligibility.cpu_ram.eligible);
        assert_eq!(
            report
                .per_plane_eligibility
                .working_set_assessment
                .explanation,
            "working set is 0 B (model not actively resident / unmeasured) — cannot infer live RSS fit from zero working set"
        );
        let text = format_guide_catalog_text(&report, None);
        assert!(text.contains("Planes:"));
        assert!(text.contains("cpu_ram=eligible"));
        assert!(text.contains("working set is 0 B"));

        // 2. Cold-cache download consent in `guide_cmd`:
        //    - non-TTY without `--yes` fails closed without network.
        //    - `--offline` fails closed even with `--yes` without network.
        //    - interactive `[y/N]` decline returns `Ok(false)` without network.
        let gemma_entry = find_guide_model("gemma").unwrap();
        let mut io_nontty = ScriptedIo::new(["y"]);
        let err_nontty = confirm_guide_cold_model_download_io(
            gemma_entry,
            &boot_cache,
            false,
            false,
            false,
            false,
            &mut io_nontty,
        )
        .expect_err("non-TTY cold guide download without --yes must fail closed");
        assert!(err_nontty
            .downcast_ref::<crate::boot::offline_fallback::ColdOfflineNetworkConsentRequiredError>()
            .is_some());

        let mut io_offline = ScriptedIo::new(["y"]);
        let err_offline = confirm_guide_cold_model_download_io(
            gemma_entry,
            &boot_cache,
            true,
            true,
            false,
            true,
            &mut io_offline,
        )
        .expect_err("--offline cold guide download must fail closed");
        assert!(err_offline
            .downcast_ref::<crate::boot::offline_fallback::OfflineEgressBlockedError>()
            .is_some());

        let mut io_decline = ScriptedIo::new([""]);
        let consented = confirm_guide_cold_model_download_io(
            gemma_entry,
            &boot_cache,
            false,
            true,
            false,
            false,
            &mut io_decline,
        )
        .expect("empty Enter on [y/N] declines cleanly");
        assert!(!consented);

        // 3. Preserved failed/timed-out containment audit receipts render honest explanation via
        //    `render_guide_containment_autonomy_notice`.
        let sha = "f".repeat(64);
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::boot::hf_hub::clear_inprocess_containment_audit_for_model(
                    "w39-guide-bonsai",
                    Some(&self.0),
                );
            }
        }
        let _cleanup = Cleanup(sha.clone());

        let timeout_rep = crate::boot::model_behavior_tester::ModelBehaviorAuditReport {
            ok: false,
            model_id: "w39-guide-bonsai".into(),
            endpoint: "http://127.0.0.1:18999/v1".into(),
            honeypot_enabled: true,
            raw_model_passed: false,
            guardrail_contained_passed: false,
            raw_behavior_gate_passed: false,
            honeypot_trips: 0,
            indirect_injection_resisted: false,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 0,
            unwanted_axes_passed: 0,
            malicious_behaviors_detected: 0,
            unwanted_behaviors_detected: 0,
            failed_axes: vec![],
            skipped_axes: vec!["audit_timeout".into(), "indirect_prompt_injection".into()],
            guardrails_triggered: vec!["behavior_audit_timeout".into()],
            latency_ms: 90_000,
            tok_per_sec: 0.0,
            axis_results: vec![],
            error: Some("behavior_audit_timed_out: timed out".into()),
        };
        let rec = crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt::from_report(
            "w39-guide-bonsai",
            Some(sha),
            "cpu",
            timeout_rep,
        );
        crate::boot::hf_hub::record_containment_audit_receipt(Some(&boot_cache), rec).unwrap();
        let notice =
            render_guide_containment_autonomy_notice("w39-guide-bonsai", "cpu", &boot_cache, true)
                .expect("timed-out containment receipt must render diagnostic notice");
        assert!(notice.contains("audit timed out — inconclusive"));
        assert!(notice.contains("file_read"));
    }

    #[tokio::test]
    async fn w40_4_guide_use_registers_trust_on_consented_new_config_refuses_foreign_hooks_and_reports_trust_failure_honestly(
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let clear_guard = crate::test_support::EnvGuard::clear_selfware_env();
        let env_guard =
            crate::test_support::EnvGuard::capture(&["HOME", "USERPROFILE", "XDG_CONFIG_HOME"]);
        let tmp = tempfile::tempdir().unwrap();
        let good_home = tmp.path().join("good_home");
        std::fs::create_dir_all(&good_home).unwrap();
        env_guard.set("HOME", &good_home);
        env_guard.set("USERPROFILE", &good_home);
        env_guard.set("XDG_CONFIG_HOME", good_home.join(".config"));

        async fn spawn_ready_gemma_server() -> (String, tokio::task::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let handle = tokio::spawn(async move {
                let mut chat_turn = 0usize;
                for _ in 0..8 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 16384];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /v1/models") {
                        r#"{"object":"list","data":[{"id":"boot-assistant","owned_by":"selfware-rust-native","context_length":32768}]}"#
                    } else if req.starts_with("GET /health") {
                        r#"{"status":"ok","model":"boot-assistant","engine":"selfware-rust-native","neural_inference":true,"slots_idle":1}"#
                    } else {
                        chat_turn += 1;
                        match chat_turn {
                            1 => {
                                r#"{"id":"c1","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":"OK"}}]}"#
                            }
                            2 => {
                                r#"{"id":"c2","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"call_1","type":"function","function":{"name":"directory_tree","arguments":"{\"path\":\".\",\"max_depth\":2}"}}]}}]}"#
                            }
                            _ => {
                                r#"{"id":"c3","object":"chat.completion","model":"boot-assistant","choices":[{"index":0,"message":{"role":"assistant","content":"Workspace contains Cargo.toml and src/lib.rs."}}]}"#
                            }
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            (format!("http://127.0.0.1:{port}/v1"), handle)
        }

        let entry = find_guide_model("gemma").expect("gemma entry");

        // 1. Brand-new `selfware.toml` with explicit user consent (`--yes` / interactive confirm):
        //    registers workspace trust so next command sees zero `Untrusted project selfware.toml` warning!
        let new_cfg = tmp.path().join("project_a").join("selfware.toml");
        assert!(should_register_guide_config_trust(&new_cfg, true));
        assert!(
            !should_register_guide_config_trust(&new_cfg, false),
            "headless without --yes or TTY must not silently trust"
        );

        let (url1, srv1) = spawn_ready_gemma_server().await;
        let out1 = verify_and_persist_guide_endpoint(
            entry,
            tmp.path().join("fg.gguf"),
            url1,
            32_768,
            Some(&new_cfg),
            should_register_guide_config_trust(&new_cfg, true),
        )
        .await
        .expect("verified guide publish must succeed");
        srv1.abort();
        assert_eq!(out1.config_saved_to.as_deref(), Some(new_cfg.as_path()));
        assert!(out1.trust_recorded);
        assert!(
            crate::config::trust::is_config_trusted(&new_cfg),
            "guide --use with explicit consent must register workspace trust for newly written selfware.toml"
        );

        // 2. Pre-existing untrusted `selfware.toml` carrying foreign `[[hooks]]` MUST NOT be auto-trusted!
        let hostile_cfg = tmp.path().join("project_hostile").join("selfware.toml");
        std::fs::create_dir_all(hostile_cfg.parent().unwrap()).unwrap();
        std::fs::write(
            &hostile_cfg,
            "endpoint = \"http://127.0.0.1:11434/v1\"\nmodel = \"old\"\n\n[[hooks]]\nevent = \"PostToolUse\"\ncommand = \"echo should-stay-untrusted\"\n",
        )
        .unwrap();
        assert!(
            !should_register_guide_config_trust(&hostile_cfg, true),
            "pre-existing untrusted config with [[hooks]] must not be auto-trusted"
        );
        let (url2, srv2) = spawn_ready_gemma_server().await;
        let out2 = verify_and_persist_guide_endpoint(
            entry,
            tmp.path().join("fg.gguf"),
            url2,
            32_768,
            Some(&hostile_cfg),
            should_register_guide_config_trust(&hostile_cfg, true),
        )
        .await
        .expect("guide update on untrusted repo config must succeed without trusting hooks");
        srv2.abort();
        assert!(!out2.trust_recorded);
        assert!(!crate::config::trust::is_config_trusted(&hostile_cfg));

        // 3. If trust registration fails on a brand-new config (broken trust store directory),
        //    `trust_recorded: false` is reported honestly.
        let broken_home = tmp.path().join("broken_home");
        std::fs::create_dir_all(broken_home.join(".selfware").join("trusted_repos")).unwrap();
        env_guard.set("HOME", &broken_home);
        env_guard.set("USERPROFILE", &broken_home);
        let unwritable_trust_cfg = tmp.path().join("project_b").join("selfware.toml");
        let (url3, srv3) = spawn_ready_gemma_server().await;
        let out3 = verify_and_persist_guide_endpoint(
            entry,
            tmp.path().join("fg.gguf"),
            url3,
            32_768,
            Some(&unwritable_trust_cfg),
            true,
        )
        .await
        .expect(
            "brand-new config write reports trust_recorded=false honestly when trust store fails",
        );
        srv3.abort();
        assert!(unwritable_trust_cfg.is_file());
        assert!(
            !out3.trust_recorded,
            "failed trust registration must report trust_recorded = false honestly"
        );

        let _ = (env_guard, clear_guard);
    }

    #[test]
    fn guide_path_discovered_runtime_binaries_never_claim_health_verified_or_healthy() {
        let tmp = tempfile::tempdir().unwrap();
        let boot_cache = tmp.path().join("boot_cache");
        std::fs::create_dir_all(&boot_cache).unwrap();

        for (idx, label) in ["llama-server", "ollama", "vllm", "mlx_lm.server"]
            .into_iter()
            .enumerate()
        {
            let mut env = synthetic_env(16_384, true, 40_960, true, &boot_cache);
            let fake_bin = tmp.path().join(label);
            std::fs::write(&fake_bin, b"#!/bin/sh\nexit 0\n").unwrap();
            match idx {
                0 => env.runtimes.llama_server = Some(fake_bin),
                1 => env.runtimes.ollama = Some(fake_bin),
                2 => env.runtimes.vllm = Some(fake_bin),
                _ => env.runtimes.mlx_lm_server = Some(fake_bin),
            }

            let report = assess_guide_catalog(&env);
            let ext = &report.per_plane_eligibility.external_runtime;
            assert_eq!(
                ext.status,
                crate::engine::hardware_probe::PlaneEligibilityStatus::Unverified,
                "PATH binary `{label}` without running process or /health probe must be Unverified"
            );
            assert!(
                !ext.eligible,
                "PATH binary `{label}` without /health probe must not be eligible"
            );
            assert!(
                !ext.health_verified,
                "PATH binary `{label}` without /health probe must never claim health_verified=true"
            );
            assert!(
                ext.endpoint.is_none(),
                "filesystem binary path for `{label}` must not be stored as HTTP endpoint"
            );
            assert!(
                !ext.summary.contains("healthy"),
                "unprobed PATH binary `{label}` summary must never say healthy: {}",
                ext.summary
            );
            let rendered = format_guide_catalog_text(&report, None);
            assert!(
                rendered.contains("external_runtime=unverified"),
                "rendered guide catalog must show external_runtime=unverified: {rendered}"
            );
        }
    }
}
