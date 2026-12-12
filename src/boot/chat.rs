//! `selfware boot --chat`: hardware-aware setup & model-fit Q&A with
//! Google FunctionGemma 270M IT (`functiongemma-270m-it-UD-Q6_K_XL.gguf`).
//!
//! The model is grounded by a system prompt that pins it to setup topics,
//! injects a live **Measured Machine & Capability Brief** probed from the
//! host (`probe_hardware()`, RAM/VRAM/disk readiness across all 4 cohort
//! tiers, and installed local runtimes), and — critically — tells it that
//! CONFIGS COME FROM RECIPE CARDS, so it never invents endpoints or TOML.
//! Retrieval uses setup documentation bundled with the binary, never
//! documentation from the current checkout.

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::model;

/// Grounding system prompt. The last rule is the safety-critical one: a raw
/// tiny model hallucinates configs (wrong endpoints, invalid TOML, wildcard
/// allowed_paths), so it must defer to the deterministic card path.
pub const GROUNDING_PROMPT: &str = "You are the selfware boot assistant, helping a user set up and recover their selfware installation.\n\
Topics you answer: choosing an LLM backend (OpenRouter, Ollama, vLLM, SGLang, LM Studio), API keys, endpoints, context sizes, and common setup errors.\n\
Rules:\n\
- Keep answers short and practical.\n\
- Configurations come from selfware's verified recipe cards, never from you: point the user to `selfware boot` (guided setup) instead of inventing endpoints, model ids, or TOML.\n\
- Always tell the user to verify a setup with `selfware llm-doctor`.\n\
- If a DOCUMENTATION SNIPPET is provided, prefer it over your own knowledge; if you don't know, say so.";

const MAX_SNIPPET_CHARS: usize = 1200;
const MAX_DOC_DEPTH: usize = 8;
const MAX_DOC_FILES: usize = 256;
const MAX_DOC_FILE_BYTES: u64 = 1024 * 1024;
const SETUP_GUIDE: &str = include_str!("setup_guide.md");

/// Tiny stopword list — enough to keep "how do I" from dominating the score.
const STOPWORDS: &[&str] = &[
    "what", "how", "does", "do", "the", "and", "for", "with", "that", "this", "should", "can",
    "selfware", "when", "where", "why", "are", "is", "to", "a", "an", "i",
];

/// Lightweight deterministic tool/intent actions supported by FunctionGemma 270M
/// in `selfware boot --chat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootChatAction {
    /// Report measured CPU/RAM/GPU/VRAM/disk and detected local runtimes.
    DiagnoseHardware,
    /// Audit proxy env vars, TLS cert paths, writable dirs, cached GGUFs, config TOML, ports, and git.
    DiagnoseEnvironment,
    /// Probe the configured LLM endpoint and classify HTTP, auth, TLS, tunnel, stub, or model failures.
    DiagnoseEndpoint,
    /// Recommend the best local cohort tier + cloud fallback for this machine.
    RecommendModel,
    /// Show exact commands to download/activate local or cloud backends.
    ShowDownloadCommands,
    /// Explain realistic tok/s, context windows, and workloads per tier.
    ExplainCapabilities,
    /// Render the exact verified recipe card recommendation and one-command setup.
    ConfigureRecommended,
    /// Build a prioritized step-by-step repair checklist from environment, endpoint, and hardware findings.
    RepairPlan,
}

impl BootChatAction {
    /// All 8 deterministic actions exposed to FunctionGemma 270M.
    pub const ALL: &'static [Self] = &[
        Self::DiagnoseHardware,
        Self::DiagnoseEnvironment,
        Self::DiagnoseEndpoint,
        Self::RecommendModel,
        Self::ConfigureRecommended,
        Self::ShowDownloadCommands,
        Self::ExplainCapabilities,
        Self::RepairPlan,
    ];

    /// Resolve a tool or action identifier by name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "diagnose_hardware" | "hardware" | "diagnose" | "probe" => Some(Self::DiagnoseHardware),
            "diagnose_environment" | "env" | "environment" | "proxy" | "preflight" => {
                Some(Self::DiagnoseEnvironment)
            }
            "diagnose_endpoint" | "endpoint" | "connect" | "connection" | "401" | "502" => {
                Some(Self::DiagnoseEndpoint)
            }
            "recommend_model" | "recommend" | "fit" | "model_fit" => Some(Self::RecommendModel),
            "show_download_commands" | "download" | "commands" | "install" => {
                Some(Self::ShowDownloadCommands)
            }
            "explain_capabilities" | "capabilities" | "speeds" | "tiers" => {
                Some(Self::ExplainCapabilities)
            }
            "configure_recommended" | "configure" | "apply" | "setup" | "auto" => {
                Some(Self::ConfigureRecommended)
            }
            "repair_plan" | "repair" | "fix" | "debug" | "troubleshoot" => Some(Self::RepairPlan),
            _ => None,
        }
    }

    /// Canonical FunctionGemma tool name.
    pub fn tool_name(self) -> &'static str {
        match self {
            Self::DiagnoseHardware => "diagnose_hardware",
            Self::DiagnoseEnvironment => "diagnose_environment",
            Self::DiagnoseEndpoint => "diagnose_endpoint",
            Self::RecommendModel => "recommend_model",
            Self::ShowDownloadCommands => "show_download_commands",
            Self::ExplainCapabilities => "explain_capabilities",
            Self::ConfigureRecommended => "configure_recommended",
            Self::RepairPlan => "repair_plan",
        }
    }
}

/// Return the 8 OpenAI/FunctionGemma tool declarations for `selfware boot --chat`
/// with distinct, single-sentence descriptions tuned for 270M FunctionGemma routing.
pub fn functiongemma_boot_tools_json() -> serde_json::Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "diagnose_hardware",
                "description": "Report measured host CPU, SIMD, GPU, RAM, VRAM, disk space, and installed local inference runtimes.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_environment",
                "description": "Audit proxy variables, TLS CA paths, writable temp and boot directories, cached GGUF headers, config TOML syntax, loopback ports, and git availability.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_endpoint",
                "description": "Probe the configured LLM endpoint to diagnose connection refused, 401 auth, missing /v1 404, 429 rate limit, 502 tunnel, HTML interstitial, stub, or model mismatch errors.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "recommend_model",
                "description": "Recommend which local model tier and cloud fallback best fit this PC.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "configure_recommended",
                "description": "Show the exact verified recipe card, pure-Rust compute backend, KV cache precision, and one-command setup for this PC.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "show_download_commands",
                "description": "List exact CLI commands to download, hot-switch, or launch local GGUF, Ollama, MLX, or vLLM backends.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "explain_capabilities",
                "description": "Compare realistic tokens-per-second speeds, context windows, and suitable coding workloads across all local tiers and cloud cards.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "repair_plan",
                "description": "Generate a prioritized step-by-step repair checklist from measured environment hazards, endpoint failures, and hardware limits.",
                "parameters": {"type": "object", "properties": {}}
            }
        }
    ])
}

/// Return the focused 3-tool OpenAI/FunctionGemma declaration subset used by
/// `selfware boot --auto` onboarding advisory (`configure_recommended`,
/// `diagnose_environment`, `repair_plan`), cutting cold prompt tokens by >50%
/// while preserving deterministic routing.
pub fn functiongemma_auto_onboarding_tools_json() -> serde_json::Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "configure_recommended",
                "description": "Show the exact verified recipe card, pure-Rust compute backend, KV cache precision, and one-command setup for this PC.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_environment",
                "description": "Audit proxy variables, TLS CA paths, writable temp and boot directories, cached GGUF headers, config TOML syntax, loopback ports, and git availability.",
                "parameters": {"type": "object", "properties": {}}
            }
        },
        {
            "type": "function",
            "function": {
                "name": "repair_plan",
                "description": "Generate a prioritized step-by-step repair checklist from measured environment hazards, endpoint failures, and hardware limits.",
                "parameters": {"type": "object", "properties": {}}
            }
        }
    ])
}

/// Compute the adaptive HTTP timeout for [`consult_functiongemma_onboarding_advisory`]
/// based on the active pure-Rust compute backend: CPU SIMD hosts receive a 20s
/// budget for cold prompt prefill, while GPU backends (`AppleMetal`,
/// `NvidiaCuda`, `AmdMlirHip`) keep an 8s budget.
pub fn onboarding_advisory_timeout(
    backend: crate::engine::ComputeBackendKind,
) -> std::time::Duration {
    match backend {
        crate::engine::ComputeBackendKind::CpuSimd => std::time::Duration::from_secs(20),
        crate::engine::ComputeBackendKind::AppleMetal
        | crate::engine::ComputeBackendKind::NvidiaCuda
        | crate::engine::ComputeBackendKind::AmdMlirHip
        | crate::engine::ComputeBackendKind::Vulkan
        | crate::engine::ComputeBackendKind::OpenCl => std::time::Duration::from_secs(8),
    }
}

/// Installed local inference runtimes discovered on `PATH` / bundle directories.
#[derive(Debug, Clone, Default)]
pub struct InstalledLocalRuntimes {
    pub llama_server: Option<PathBuf>,
    pub ollama: Option<PathBuf>,
    pub mlx_lm_server: Option<PathBuf>,
    pub vllm: Option<PathBuf>,
}

impl InstalledLocalRuntimes {
    /// Human-readable summary of built-in and optional external local runtimes.
    pub fn summary_line(&self) -> String {
        let mut found = vec![
            "built-in pure-Rust engine (InProcessRust: Metal/CUDA/AMD/SIMD + 4-bit KV)".to_string(),
        ];
        if let Some(ref p) = self.llama_server {
            found.push(format!("optional llama-server ({})", p.display()));
        }
        if let Some(ref p) = self.ollama {
            found.push(format!("ollama ({})", p.display()));
        }
        if let Some(ref p) = self.mlx_lm_server {
            found.push(format!("mlx_lm.server ({})", p.display()));
        }
        if let Some(ref p) = self.vllm {
            found.push(format!("vllm ({})", p.display()));
        }
        found.join(", ")
    }
}

/// Per-model readiness row combining `boot::model` RAM/disk checks and `engine` hardware fit.
#[derive(Debug, Clone)]
pub struct CohortTierAssessment {
    pub spec: &'static model::BootModelSpec,
    pub context_length: usize,
    pub readiness: model::ModelResourceReadiness,
    pub cached_on_disk: bool,
    pub hardware_fits: bool,
}

/// Live hardware, disk, runtime, and cohort readiness snapshot for `boot --chat`.
#[derive(Debug, Clone)]
pub struct BootChatEnvironment {
    pub hw: crate::engine::HardwareProfile,
    pub capabilities: crate::engine::hardware_probe::PcCapabilityReport,
    pub memory: model::BootMemorySnapshot,
    pub disk_available_mb: u64,
    pub disk_measured: bool,
    pub boot_dir: PathBuf,
    pub runtimes: InstalledLocalRuntimes,
    pub tiers: Vec<CohortTierAssessment>,
}

/// Pure `PATH` lookup for an executable without spawning a shell subprocess.
pub fn find_executable_in_path(
    bin_name: &str,
    path_env: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let path_env = path_env?;
    let candidates: Vec<String> = if cfg!(windows) && !bin_name.ends_with(".exe") {
        vec![
            format!("{bin_name}.exe"),
            format!("{bin_name}.cmd"),
            bin_name.to_string(),
        ]
    } else {
        vec![bin_name.to_string()]
    };
    for dir in std::env::split_paths(path_env) {
        for cand in &candidates {
            let full = dir.join(cand);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// Discover installed local LLM runtimes (`llama-server`, `ollama`, `mlx_lm.server`, `vllm`).
pub fn detect_installed_local_runtimes() -> InstalledLocalRuntimes {
    let path_env = std::env::var_os("PATH");
    InstalledLocalRuntimes {
        llama_server: model::find_llama_server(),
        ollama: find_executable_in_path("ollama", path_env.as_deref()),
        mlx_lm_server: find_executable_in_path("mlx_lm.server", path_env.as_deref()),
        vllm: find_executable_in_path("vllm", path_env.as_deref()),
    }
}

/// Assemble a [`BootChatEnvironment`] from explicit hardware, memory, disk, and
/// runtime snapshots (used by [`probe_boot_chat_environment`] and hermetic unit tests).
pub fn build_boot_chat_environment_from_parts(
    hw: crate::engine::HardwareProfile,
    memory: model::BootMemorySnapshot,
    disk_available_mb: u64,
    disk_measured: bool,
    boot_dir: &Path,
    runtimes: InstalledLocalRuntimes,
) -> BootChatEnvironment {
    let capabilities = crate::engine::hardware_probe::PcCapabilityReport::from_hardware_profile(hw);
    build_boot_chat_environment_from_parts_with_capabilities(
        capabilities,
        memory,
        disk_available_mb,
        disk_measured,
        boot_dir,
        runtimes,
    )
}

fn build_boot_chat_environment_from_parts_with_capabilities(
    capabilities: crate::engine::hardware_probe::PcCapabilityReport,
    memory: model::BootMemorySnapshot,
    disk_available_mb: u64,
    disk_measured: bool,
    boot_dir: &Path,
    runtimes: InstalledLocalRuntimes,
) -> BootChatEnvironment {
    let hw = capabilities.hardware.clone();
    let ordered_ids = [
        model::SHIPPED_BOOT_MODEL_ID,
        "lfm3-1.7b-gsq-1gb",
        "lfm3-1.7b-gsq-slq",
        model::BONSAI_27B_MODEL_ID,
        model::INKLING_2_MINI_MODEL_ID,
    ];

    let mut tiers = Vec::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        let Some(spec) = model::find_boot_model_spec(id) else {
            continue;
        };
        let context_length = model::resolve_boot_model_context(Some(spec.id), None);
        let cached_path = boot_dir.join(spec.file_name);
        let cached_on_disk = !hw.simulated
            && std::fs::symlink_metadata(&cached_path)
                .map(|m| !m.file_type().is_symlink() && m.is_file() && m.len() == spec.size_bytes)
                .unwrap_or(false);
        let readiness = model::evaluate_model_resource_readiness_with_measurement(
            spec,
            context_length,
            cached_on_disk,
            memory.system_available_mb,
            memory.measured,
            disk_available_mb,
            disk_measured,
        );
        let hardware_fits = hw.can_fit_cohort_model(spec.id, context_length);
        tiers.push(CohortTierAssessment {
            spec,
            context_length,
            readiness,
            cached_on_disk,
            hardware_fits,
        });
    }

    BootChatEnvironment {
        hw,
        capabilities,
        memory,
        disk_available_mb,
        disk_measured,
        boot_dir: boot_dir.to_path_buf(),
        runtimes,
        tiers,
    }
}

/// Probe host hardware, memory, disk space, installed runtimes, and cohort readiness
/// across all pinned models in [`model::BOOT_MODELS`].
pub fn probe_boot_chat_environment(boot_dir: &Path) -> BootChatEnvironment {
    let capabilities = crate::engine::hardware_probe::probe_pc_capabilities();
    let hw = &capabilities.hardware;
    let memory = if hw.simulated {
        model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: hw.ram_available_mb,
            system_total_mb: hw.ram_total_mb,
            measured: hw.ram_available_measured,
        }
    } else {
        model::measure_memory_snapshot()
    };
    let (disk_available_mb, disk_measured) = if hw.simulated {
        match hw.disk_available_mb {
            Some(mb) => (mb, true),
            None => (0, false),
        }
    } else {
        model::detect_available_disk_measured(boot_dir)
    };
    let runtimes = detect_installed_local_runtimes();
    build_boot_chat_environment_from_parts_with_capabilities(
        capabilities,
        memory,
        disk_available_mb,
        disk_measured,
        boot_dir,
        runtimes,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CohortFitVerdict {
    Fits,
    CpuSlowOrTight,
    MemoryUnmeasured,
    DiskUnmeasured,
    InsufficientDisk,
    InsufficientMemory,
}

impl CohortFitVerdict {
    const fn banner_badge(self) -> &'static str {
        match self {
            Self::Fits => "FITS",
            Self::CpuSlowOrTight => "CPU-SLOW/TIGHT",
            Self::MemoryUnmeasured => "UNMEASURED",
            Self::DiskUnmeasured => "DISK UNMEASURED",
            Self::InsufficientDisk => "LOW DISK",
            Self::InsufficientMemory => "TOO LARGE",
        }
    }

    const fn brief_label(self) -> &'static str {
        match self {
            Self::Fits => "FITS",
            Self::CpuSlowOrTight => "TIGHT_OR_CPU_BOUND",
            Self::MemoryUnmeasured => "MEMORY_UNMEASURED",
            Self::DiskUnmeasured => "DISK UNMEASURED",
            Self::InsufficientDisk => "INSUFFICIENT_DISK",
            Self::InsufficientMemory => "INSUFFICIENT_MEMORY",
        }
    }

    const fn recommend_badge(self) -> &'static str {
        match self {
            Self::Fits => "FITS",
            Self::CpuSlowOrTight => "TIGHT / CPU-SLOW",
            Self::MemoryUnmeasured => "UNMEASURED",
            Self::DiskUnmeasured => "DISK UNMEASURED",
            Self::InsufficientDisk => "LOW DISK",
            Self::InsufficientMemory => "EXCEEDS RAM/VRAM",
        }
    }
}

fn has_measured_discrete_vram_fit(
    hw: &crate::engine::HardwareProfile,
    t: &CohortTierAssessment,
) -> bool {
    t.hardware_fits
        && hw.preferred_backend().is_gpu()
        && hw
            .primary_gpu()
            .is_some_and(|g| !g.unified_memory && g.vram_total_mb > 0)
}

fn classify_cohort_tier_fit(
    hw: &crate::engine::HardwareProfile,
    t: &CohortTierAssessment,
) -> CohortFitVerdict {
    if !t.readiness.ram_measured && !has_measured_discrete_vram_fit(hw, t) {
        return CohortFitVerdict::MemoryUnmeasured;
    }
    if !t.hardware_fits && !t.readiness.ram_ok {
        return CohortFitVerdict::InsufficientMemory;
    }
    if !t.readiness.disk_measured {
        return CohortFitVerdict::DiskUnmeasured;
    }
    if !t.readiness.disk_ok {
        return CohortFitVerdict::InsufficientDisk;
    }
    if t.hardware_fits {
        CohortFitVerdict::Fits
    } else {
        CohortFitVerdict::CpuSlowOrTight
    }
}

/// Format the concise welcome banner shown at the start of `selfware boot --chat`.
pub fn format_boot_chat_welcome_banner(env: &BootChatEnvironment, base_url: &str) -> String {
    let total_gib = env.hw.ram_total_mb as f64 / 1024.0;
    let avail_ram_note = if env.memory.measured {
        format!(
            "{:.1} GiB free / {:.1} GiB total",
            env.memory.system_available_mb as f64 / 1024.0,
            total_gib
        )
    } else {
        format!("unmeasured free / {:.1} GiB total", total_gib)
    };
    let gpu_note = if let Some(gpu) = env.hw.primary_gpu() {
        let vram_gib = gpu.vram_total_mb as f64 / 1024.0;
        if gpu.unified_memory {
            format!(
                "{} ({:.1} GiB unified, {} MiB usable budget)",
                gpu.name,
                vram_gib,
                env.hw.effective_accelerator_memory_mb()
            )
        } else if gpu.vram_total_mb > 0 {
            format!("{} ({:.1} GiB VRAM, {:?})", gpu.name, vram_gib, gpu.vendor)
        } else {
            format!("{} ({:?})", gpu.name, gpu.vendor)
        }
    } else {
        format!("CPU-only ({})", env.hw.cpu_isa.label())
    };
    let disk_note = if env.disk_measured {
        format!("{:.1} GiB free", env.disk_available_mb as f64 / 1024.0)
    } else {
        "unmeasured".to_string()
    };
    let recommended = env.hw.recommended_cohort_model_id();
    let compute_backend = env.capabilities.selected_compute_backend.as_str();
    let kv_precision = env.capabilities.recommended_kv_precision.as_str();
    let rec_card = env.capabilities.recommended_card_name.as_str();

    let mut fit_badges = Vec::new();
    for t in &env.tiers {
        let status = classify_cohort_tier_fit(&env.hw, t).banner_badge();
        let cached = if t.cached_on_disk { " [cached]" } else { "" };
        fit_badges.push(format!("{}: {status}{cached}", t.spec.id));
    }

    format!(
        "  Boot assistant ready ({base_url} · FunctionGemma 270M IT · 32k ctx · pure-Rust compute: {compute_backend} · KV: {kv_precision}).\n\
         \x20 Measured host: {os}/{arch} · {cores} cores ({isa}) · RAM {avail_ram_note} · Accelerator: {gpu_note} · Disk: {disk_note}\n\
         \x20 Local runtimes: {runtimes}\n\
         \x20 Cohort fit: {fits}\n\
         \x20 Recommended model for this machine: `{recommended}` (card: `{rec_card}`) — {rationale}\n\
         \x20 Shortcuts: `/hardware` · `/env` · `/endpoint` · `/fit` · `/download` · `/capabilities` · `/configure` · `/repair` · `exit` (configs come from `selfware boot` recipe cards)\n",
        os = env.hw.os,
        arch = env.hw.arch,
        cores = env.hw.cpu_cores,
        isa = env.hw.cpu_isa.label(),
        runtimes = env.runtimes.summary_line(),
        fits = fit_badges.join(" | "),
        rationale = env.hw.recommendation_rationale(),
    )
}

/// Build the structured **Measured Machine & Capability Brief** injected into
/// FunctionGemma's system prompt during `selfware boot --chat`.
pub fn build_hardware_capability_brief(env: &BootChatEnvironment) -> String {
    let total_gib = env.hw.ram_total_mb as f64 / 1024.0;
    let has_unified = env.hw.primary_gpu().is_some_and(|g| g.unified_memory);
    let ram_line = if env.memory.measured {
        format!(
            "{} MiB free / {} MiB total ({:.1} GiB){}",
            env.memory.system_available_mb,
            env.memory.system_total_mb,
            total_gib,
            if has_unified {
                " [Unified CPU+GPU Memory]"
            } else {
                ""
            }
        )
    } else {
        format!("unmeasured free / {:.1} GiB total", total_gib)
    };
    let gpu_line = if env.hw.gpus.is_empty() {
        format!(
            "None detected — CPU inference via {} ({} cores)",
            env.hw.cpu_isa.label(),
            env.hw.cpu_cores
        )
    } else {
        env.hw
            .gpus
            .iter()
            .map(|g| {
                format!(
                    "{} ({:?}, {:.1} GiB{})",
                    g.name,
                    g.vendor,
                    g.vram_total_mb as f64 / 1024.0,
                    if g.unified_memory {
                        " unified"
                    } else {
                        " VRAM"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let disk_line = if env.disk_measured {
        format!(
            "{} MiB ({:.1} GiB) free in {}",
            env.disk_available_mb,
            env.disk_available_mb as f64 / 1024.0,
            env.boot_dir.display()
        )
    } else {
        format!("unmeasured in {}", env.boot_dir.display())
    };
    let active_backend = env.capabilities.selected_compute_backend.as_str();
    let recommended_kv = env.capabilities.recommended_kv_precision.as_str();
    let recommended_card = env.capabilities.recommended_card_name.as_str();
    let active_pipeline = env
        .capabilities
        .compute_backends
        .iter()
        .find(|b| b.kind == env.capabilities.selected_compute_backend && b.available)
        .map(|b| b.compiler_pipeline.as_str())
        .unwrap_or("cpu-simd");

    let mut lines = vec![
        format!(
            "- Host: {}/{} | CPU: {} ({} cores, {}) | Preferred backend: {} | Pure-Rust compute backend: {} ({}) | Usable accelerator budget: {} MiB",
            env.hw.os,
            env.hw.arch,
            env.hw.cpu_brand,
            env.hw.cpu_cores,
            env.hw.cpu_isa.label(),
            env.hw.preferred_backend().as_str(),
            active_backend,
            active_pipeline,
            env.hw.effective_accelerator_memory_mb(),
        ),
        format!(
            "- Pure-Rust Engine Capabilities: FlashAttention + 4-bit RotatedQ4_0 / Q8_0 / F16 paged KV cache (recommended KV: `{recommended_kv}`) + multi-turn prefix cache (zero external binaries required)"
        ),
        format!("- Memory: {ram_line}"),
        format!("- GPU / Accelerator: {gpu_line}"),
        format!("- Disk: {disk_line}"),
        format!("- Installed local runtimes: {}", env.runtimes.summary_line()),
        format!(
            "- Recommended model for this host: `{}` | Verified recipe card: `{}` ({})",
            env.hw.recommended_cohort_model_id(),
            recommended_card,
            env.hw.recommendation_rationale()
        ),
        "- Local Cohort Fit & Realistic Expectations:".to_string(),
    ];

    for t in &env.tiers {
        let fit_str = classify_cohort_tier_fit(&env.hw, t).brief_label();
        let disk_str = if !t.readiness.disk_measured {
            if t.cached_on_disk {
                "cached on disk, disk unmeasured"
            } else {
                "disk unmeasured"
            }
        } else if !t.readiness.disk_ok {
            "LOW DISK"
        } else if t.cached_on_disk {
            "cached on disk"
        } else {
            "disk ok"
        };
        let profile_note = match t.spec.id {
            "boot-assistant" => "~150-240 tok/s, 32k ctx (pure-Rust in-process) — setup Q&A, PC discovery, endpoint scouting, routing (not multi-file coding)",
            "lfm3-1.7b-gsq-1gb" => "~30-65 tok/s, 64k-256k ctx (pure-Rust Q8_0 / 4-bit RotatedQ4_0 KV) — single-file edits, shell/git helpers",
            "lfm3-1.7b-gsq-slq" => "~25-55 tok/s, 64k-256k ctx (higher-precision Q6_K_SLQ in pure Rust) — lightweight coding & log analysis",
            model::BONSAI_27B_MODEL_ID => "~12-35 tok/s (pure-Rust Metal/CUDA/AMD/SIMD PTQ1_0 + Prism Hadamard), 32k ctx — dense 27B ternary coder (<8 GiB)",
            model::INKLING_2_MINI_MODEL_ID => "~18-55 tok/s (12+ GiB VRAM / 16+ GiB unified, pure-Rust iq_lowbit + bounded SWA), 32k-128k ctx — flagship repo-scale MoE",
            _ => "local GGUF tier",
        };
        lines.push(format!(
            "  * `{}`: {fit_str} (needs {} MiB RAM, {} MiB disk, {disk_str}) — {profile_note}",
            t.spec.id, t.readiness.required_ram_mb, t.readiness.required_disk_mb
        ));
    }

    lines.push(
        "- Activation commands: `selfware boot --auto` (auto-configure verified recipe card for this PC), `selfware boot` (write verified recipe card: local-bundled, local-lfm3-64k/128k/256k, local-lfm3-slq, local-bonsai-27b, local-inkling-2-mini, local-mlx, ollama, vllm, lmstudio, selfware-design, openrouter-free), `/endpoint upgrade <gemma|lfm3|lfm3-256k|slq|bonsai|inkling>` (live TUI switch), `selfware engine probe`, `selfware models fit`, `selfware llm-doctor`."
            .to_string(),
    );

    lines.join("\n")
}

/// Short `/endpoint upgrade <alias>` target corresponding to a local cohort model id.
pub fn upgrade_alias_for_model_id(model_id: &str) -> Option<&'static str> {
    match model_id.trim() {
        model::INKLING_2_MINI_MODEL_ID => Some("inkling"),
        model::BONSAI_27B_MODEL_ID => Some("bonsai"),
        "lfm3-1.7b-gsq-slq" => Some("slq"),
        "lfm3-1.7b-gsq-256k" => Some("lfm3-256k"),
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-64k" | "lfm3-1.7b-gsq-128k" => Some("lfm3"),
        "boot-assistant" => Some("gemma"),
        _ => None,
    }
}

/// Format the concise 2-line startup notice displayed on interactive cold-start
/// when no config exists and FunctionGemma 270M (`boot-assistant`) boots to
/// guide onboarding.
pub fn format_cold_start_onboarding_notice(
    caps: &crate::engine::hardware_probe::PcCapabilityReport,
    active_kind: Option<crate::engine::EngineKind>,
) -> String {
    let hw = &caps.hardware;
    let ram_desc = if hw.ram_available_measured {
        format!(
            "{:.1}/{:.1} GiB RAM free",
            hw.ram_available_mb as f64 / 1024.0,
            hw.ram_total_mb as f64 / 1024.0
        )
    } else {
        format!("{:.1} GiB RAM", hw.ram_total_mb as f64 / 1024.0)
    };
    let gpu_desc = hw
        .primary_gpu()
        .map(|g| g.name.as_str())
        .unwrap_or("CPU-only");
    let line1 = format!(
        "Selfware PC Probe: {}/{} · {} ({} cores, {}) · {} · {} · pure-Rust backend: {} (KV: {})",
        hw.os,
        hw.arch,
        hw.cpu_brand,
        hw.cpu_cores,
        hw.cpu_isa.label(),
        ram_desc,
        gpu_desc,
        caps.selected_compute_backend.as_str(),
        caps.recommended_kv_precision.as_str(),
    );
    let engine_note = match active_kind {
        Some(crate::engine::EngineKind::InProcessRust) => {
            "FunctionGemma 270M active in-process (pure-Rust)"
        }
        Some(crate::engine::EngineKind::StubHarness) => {
            "Offline setup assistant active (non-neural StubHarness)"
        }
        Some(
            crate::engine::EngineKind::ManagedLlamaUpstream
            | crate::engine::EngineKind::ManagedLlamaPrism
            | crate::engine::EngineKind::ManagedStrataInkling,
        ) => "FunctionGemma 270M active (external local engine)",
        _ => "FunctionGemma 270M onboarding ready",
    };
    let line2 = if let Some(alias) = upgrade_alias_for_model_id(&caps.recommended_model_id) {
        format!(
            "{engine_note} · Recommended: `{}` — run `/endpoint upgrade {alias}` or `selfware boot --auto`",
            caps.recommended_card_name
        )
    } else {
        format!(
            "{engine_note} · Host below 520 MiB local floor — run `selfware boot --auto` or `selfware boot` for `{}`",
            caps.recommended_card_name
        )
    };
    format!("{line1}\n{line2}")
}

fn discover_active_config_path() -> Option<PathBuf> {
    let local = PathBuf::from("selfware.toml");
    if std::fs::symlink_metadata(&local).is_ok() {
        return Some(local);
    }
    if let Some(home) = dirs::home_dir() {
        let global = home.join(".config/selfware/config.toml");
        if std::fs::symlink_metadata(&global).is_ok() {
            return Some(global);
        }
    }
    None
}

fn build_default_preflight_input(
    env: &BootChatEnvironment,
) -> super::env_doctor::EnvironmentPreflightInput {
    let config_path = discover_active_config_path();
    let mut endpoint = std::env::var("SELFWARE_ENDPOINT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut expected_model = std::env::var("SELFWARE_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut api_key = std::env::var("SELFWARE_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut context_length = None;
    let mut max_tokens = None;

    if let Some(ref path) = config_path {
        if std::fs::symlink_metadata(path)
            .map(|m| !m.file_type().is_symlink() && m.is_file())
            .unwrap_or(false)
        {
            if let Ok(file) = std::fs::File::open(path) {
                let mut raw = String::new();
                let capped = file
                    .take(2 * 1024 * 1024 + 1)
                    .read_to_string(&mut raw)
                    .ok()
                    .filter(|&n| n <= 2 * 1024 * 1024);
                if capped.is_some() {
                    if let Ok(parsed) = toml::from_str::<toml::Value>(&raw) {
                        let endpoint_from_toml = endpoint.is_none();
                        if endpoint_from_toml {
                            endpoint = parsed
                                .get("endpoint")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty());
                        }
                        if expected_model.is_none() {
                            expected_model = parsed
                                .get("model")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty());
                        }
                        if api_key.is_none() && endpoint_from_toml {
                            api_key = parsed
                                .get("api_key")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty());
                        }
                        context_length = parsed
                            .get("context_length")
                            .and_then(|v| v.as_integer())
                            .filter(|&n| n >= 0)
                            .map(|n| n as usize);
                        max_tokens = parsed
                            .get("max_tokens")
                            .and_then(|v| v.as_integer())
                            .filter(|&n| n >= 0)
                            .map(|n| n as usize);
                    }
                }
            }
        }
    }

    let mut input = super::env_doctor::EnvironmentPreflightInput::from_host(
        env.boot_dir.clone(),
        config_path,
        endpoint,
        expected_model,
        api_key,
    );
    input.context_length = context_length;
    input.max_tokens = max_tokens;
    input
}

/// Execute one of the eight deterministic onboarding & diagnostic actions against `env`.
pub fn execute_boot_chat_action(action: BootChatAction, env: &BootChatEnvironment) -> String {
    let has_unified = env.hw.primary_gpu().is_some_and(|g| g.unified_memory);
    let compute_backend = env.capabilities.selected_compute_backend.as_str();
    let kv_precision = env.capabilities.recommended_kv_precision.as_str();
    let rec_card_name = env.capabilities.recommended_card_name.as_str();
    match action {
        BootChatAction::DiagnoseHardware => {
            let mut out = vec![
                "Hardware & Runtime Diagnosis:".to_string(),
                format!(
                    "  • Platform: {}/{} — {} ({} cores, SIMD: {})",
                    env.hw.os,
                    env.hw.arch,
                    env.hw.cpu_brand,
                    env.hw.cpu_cores,
                    env.hw.cpu_isa.label()
                ),
                format!(
                    "  • Memory: {}",
                    if env.memory.measured {
                        format!(
                            "{} MiB available / {} MiB total{}",
                            env.memory.system_available_mb,
                            env.memory.system_total_mb,
                            if has_unified {
                                " (Unified Memory — Metal shares ~75% working-set budget)"
                            } else {
                                " (System DDR RAM)"
                            }
                        )
                    } else {
                        "unmeasured by OS".to_string()
                    }
                ),
            ];
            if env.hw.gpus.is_empty() {
                out.push("  • GPU: None detected (CPU execution path)".to_string());
            } else {
                for gpu in &env.hw.gpus {
                    out.push(format!(
                        "  • GPU: {} ({:?}, {} MiB total / {} MiB free{}, arch: {})",
                        gpu.name,
                        gpu.vendor,
                        gpu.vram_total_mb,
                        gpu.vram_free_mb,
                        if gpu.unified_memory {
                            ", unified memory"
                        } else {
                            ", dedicated VRAM"
                        },
                        gpu.arch_tag.as_deref().unwrap_or("generic")
                    ));
                }
            }
            out.push(format!(
                "  • Pure-Rust Compute Backend: {} (hardware backend: {}, {} MiB usable accelerator budget)",
                compute_backend,
                env.hw.preferred_backend().as_str(),
                env.hw.effective_accelerator_memory_mb()
            ));
            out.push(format!(
                "  • KV Cache & Features: FlashAttention + 4-bit RotatedQ4_0 / Q8_0 / F16 paged KV + prefix cache (recommended KV: `{kv_precision}`)"
            ));
            out.push(format!(
                "  • Recommended Verified Recipe Card: `{rec_card_name}` (model: `{}`)",
                env.capabilities.recommended_model_id
            ));
            out.push(format!(
                "  • Boot Cache Disk ({}): {}",
                env.boot_dir.display(),
                if env.disk_measured {
                    format!(
                        "{} MiB ({:.1} GiB) free",
                        env.disk_available_mb,
                        env.disk_available_mb as f64 / 1024.0
                    )
                } else {
                    "unmeasured".to_string()
                }
            ));
            out.push(format!(
                "  • Installed Local Runtimes: {}",
                env.runtimes.summary_line()
            ));
            out.join("\n")
        }
        BootChatAction::RecommendModel => {
            let rec_id = env.hw.recommended_cohort_model_id();
            let mut out = vec![
                format!(
                    "Recommended Model for This Host: `{rec_id}` → verified recipe card `{rec_card_name}` (Memory formula: Weights + KV Cache + Compute Headroom)"
                ),
                format!(
                    "  • Pure-Rust Engine Plan: backend `{compute_backend}`, recommended KV `{kv_precision}` (4-bit `RotatedQ4_0` supported for tight RAM / 256k ctx)"
                ),
                format!("  • Why: {}", env.hw.recommendation_rationale()),
            ];
            for t in &env.tiers {
                let badge = classify_cohort_tier_fit(&env.hw, t).recommend_badge();
                let marker = if t.spec.id == rec_id {
                    " <-- RECOMMENDED"
                } else {
                    ""
                };
                out.push(format!(
                    "  • `{}` [{badge}]{marker}: {:.2} GiB GGUF, needs {} MiB RAM/VRAM @ {} ctx ({})",
                    t.spec.id,
                    t.spec.size_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                    t.readiness.required_ram_mb,
                    t.context_length,
                    if !t.readiness.disk_measured {
                        if t.cached_on_disk {
                            "cached, disk unmeasured"
                        } else {
                            "disk unmeasured"
                        }
                    } else if !t.readiness.disk_ok {
                        "insufficient free disk"
                    } else if t.cached_on_disk {
                        "already cached"
                    } else {
                        "disk ready"
                    }
                ));
            }
            if env.hw.os == "macos" && env.hw.arch == "aarch64" {
                out.push(
                    "  • Apple Silicon tip: Unified memory avoids PCIe offload cliffs; Selfware's built-in pure-Rust engine uses `apple-metal` zero-copy UMA automatically, or run `mlx_lm.server --port 8080` with the `local-mlx` card in `selfware boot`."
                        .to_string(),
                );
            }
            out.push(
                "  • Zero-VRAM / 1M-context cloud alternatives: `selfware-design` (`deepseek-v4.1-flash`, 1M ctx) or `openrouter-free` via `selfware boot`, then verify with `selfware llm-doctor`."
                    .to_string(),
            );
            out.join("\n")
        }
        BootChatAction::ShowDownloadCommands => {
            let rec_id = env.hw.recommended_cohort_model_id();
            if rec_id == "openrouter-free" {
                return [
                    "Commands to Configure & Verify Remote Inference (host below 520 MiB local RAM floor):",
                    "  1. Configure a remote provider recipe card (`openrouter-free` or `selfware-design`):",
                    "     selfware boot --auto",
                    "     selfware boot",
                    "     selfware boot --cards",
                    "     selfware llm-doctor",
                    "  2. Inspect measured host hardware & cohort fit:",
                    "     selfware engine probe",
                    "     selfware models fit",
                    "  3. Connect an existing LAN or remote OpenAI-compatible server in TUI:",
                    "     /endpoint scout",
                ]
                .join("\n");
            }
            let short = upgrade_alias_for_model_id(rec_id).unwrap_or("gemma");
            let mut out = vec![
                "Commands to Download, Configure & Verify:".to_string(),
                format!(
                    "  1. Auto-configure verified recipe card `{rec_card_name}` (pure-Rust `{compute_backend}`, KV `{kv_precision}`):"
                ),
                "     selfware boot --auto".to_string(),
                "     selfware boot".to_string(),
                "     selfware llm-doctor".to_string(),
                format!(
                    "  2. Download & hot-switch inside the live Selfware TUI (recommended tier `{rec_id}`):"
                ),
                format!("     /endpoint upgrade {short}"),
                "     (All tiers: `/endpoint upgrade gemma`, `lfm3`, `lfm3-256k`, `slq`, `bonsai`, `inkling`)".to_string(),
                "  3. Pure-Rust KV precision tuning (4-bit `RotatedQ4_0` supported) & hardware diagnostics:"
                    .to_string(),
                format!("     SELFWARE_KV_PRECISION={kv_precision} selfware"),
                "     selfware engine probe".to_string(),
                "     selfware models fit".to_string(),
                format!("     selfware engine plan {rec_id}"),
                "  4. External local servers (if preferred):".to_string(),
                "     • Ollama:      ollama pull qwen3:8b && ollama serve   (then choose `ollama` in `selfware boot`)"
                    .to_string(),
            ];
            if env.hw.os == "macos" && env.hw.arch == "aarch64" {
                out.push(
                    "     • Apple MLX:   mlx_lm.server --model mlx-community/Qwen3-8B-4bit --port 8080   (then choose `local-mlx` in `selfware boot`)"
                        .to_string(),
                );
            }
            out.push(
                "     • vLLM/SGLang: vllm serve Qwen/Qwen3-8B --max-model-len 32768 --port 8000   (then choose `vllm` in `selfware boot`)"
                    .to_string(),
            );
            out.join("\n")
        }
        BootChatAction::ExplainCapabilities => [
            &format!(
                "Realistic Capabilities, Speeds & Context Windows (Pure-Rust Engine: `{compute_backend}` + FlashAttention + 4-bit `RotatedQ4_0` KV + prefix cache; recommended card `{rec_card_name}`):"
            ),
            "  • Tier 1 — `boot-assistant` (`local-bundled`, FunctionGemma 270M IT, 273 MB GGUF, ~520 MiB RAM, 32k ctx):",
            "    Speed: ~150-240 tok/s on CPU/Metal in-process in pure Rust. Best for: PC capability onboarding, setup Q&A, endpoint scouting, lightweight function routing. Not for multi-file coding.",
            "  • Tier 2 — `lfm3-1.7b-gsq-1gb` / `lfm3-1.7b-gsq-slq` (`local-lfm3-64k`/`128k`/`256k`/`slq`, 1.00-1.59 GB GGUF, ~1.58-2.61 GiB RAM, 64k-256k ctx):",
            "    Speed: ~25-65 tok/s in pure Rust (`Q8_0` KV <=128k, 4-bit `RotatedQ4_0` KV @256k or tight RAM). Best for: single-file edits, commit messages, log triage.",
            "  • Tier 3 — `ternary-bonsai-2.5-27b-ptq1` (`local-bonsai-27b`, 5.58 GiB PTQ1_0 GGUF, ~7.45-7.70 GiB VRAM/RAM, 32k ctx):",
            "    Speed: ~12-35 tok/s on 8 GiB GPU / 12+ GiB Apple Silicon (pure-Rust `PTQ1_0` SIMD/GPU + Prism Hadamard kernels). Best for: multi-file code edits, test debugging, tool calling.",
            "  • Tier 4 — `inkling-2-mini-gsq-rco-q2k-xl` (`local-inkling-2-mini`, 9.12 GiB looped MoE 128E/8A, ~10.9-11.6 GiB VRAM/RAM, 32k-128k ctx):",
            "    Speed: ~18-55 tok/s on 12+ GiB VRAM / 16+ GiB unified RAM (pure-Rust `iq_lowbit` + bounded SWA + 4-bit `RotatedQ4_0` KV). Best for: repository-scale agentic engineering & refactoring.",
            "  • Cloud — `selfware-design` (`deepseek-v4.1-flash`, 1M ctx) / `openrouter-free`:",
            "    Zero local RAM/VRAM overhead; full 1M-token multi-file reasoning when local memory is constrained. Configure via `selfware boot` and verify with `selfware llm-doctor`.",
        ]
        .join("\n"),
        BootChatAction::ConfigureRecommended => {
            let rec_id = env.capabilities.recommended_model_id.as_str();
            let card = super::cards::find_card(rec_card_name);
            let endpoint = card
                .map(|c| c.endpoint)
                .unwrap_or("http://127.0.0.1:8787/v1");
            let card_model = card.map(|c| c.model).unwrap_or(rec_id);
            let card_ctx = card.map(|c| c.context_length).unwrap_or(32_768);
            let mut out = vec![
                format!("Verified Recipe Card Configuration for This PC: `{rec_card_name}`"),
                format!("  • Endpoint: {endpoint}"),
                format!("  • Model: {card_model} (context: {card_ctx} tokens)"),
                format!(
                    "  • Pure-Rust Engine: backend `{compute_backend}` · recommended KV `{kv_precision}` (supports 4-bit `RotatedQ4_0` KV + FlashAttention + prefix cache)"
                ),
                format!("  • Rationale: {}", env.capabilities.rationale),
                "  • One-command setup:".to_string(),
                "      selfware boot --auto".to_string(),
            ];
            if let Some(alias) = upgrade_alias_for_model_id(rec_id) {
                out.push(format!(
                    "  • Or hot-switch inside the live TUI: `/endpoint upgrade {alias}`"
                ));
            } else {
                out.push(
                    "  • Host RAM is below the 520 MiB local model floor — run `selfware boot` to configure `openrouter-free` or `selfware-design`."
                        .to_string(),
                );
            }
            out.push("  • Verify after setup: `selfware llm-doctor`".to_string());
            out.join("\n")
        }
        BootChatAction::DiagnoseEnvironment => {
            let input = build_default_preflight_input(env);
            let report = super::env_doctor::run_environment_preflight(&input);
            super::env_doctor::render_environment_report(&report)
        }
        BootChatAction::DiagnoseEndpoint => {
            let input = build_default_preflight_input(env);
            let report = super::env_doctor::run_environment_preflight(&input);
            let mut rendered = super::env_doctor::render_environment_report(&report);
            match input.endpoint.as_deref() {
                Some(ep) => {
                    let safe_ep = super::env_doctor::sanitize_url_for_display(ep);
                    rendered.push_str(&format!(
                        "\nEndpoint Preflight Note:\n  • Configured endpoint: {safe_ep}\n  • Run `selfware llm-doctor`, `/endpoint` in `selfware boot --chat`, or `/endpoint scout` to perform a live HTTP reachability & model-catalog probe."
                    ));
                }
                None => {
                    rendered.push_str(
                        "\nEndpoint Preflight Note:\n  • No endpoint configured in `selfware.toml` or `SELFWARE_ENDPOINT` — run `selfware boot --auto` to write a verified recipe card, or `/endpoint scout` to discover live servers.",
                    );
                }
            }
            rendered
        }
        BootChatAction::RepairPlan => {
            let input = build_default_preflight_input(env);
            let report = super::env_doctor::run_environment_preflight(&input);
            super::env_doctor::render_repair_plan(&report, env)
        }
    }
}

/// Async variant of [`execute_boot_chat_action`] with an explicit
/// [`super::env_doctor::EnvironmentPreflightInput`] and timeout, probing live
/// endpoints for [`BootChatAction::DiagnoseEndpoint`] and
/// [`BootChatAction::RepairPlan`].
pub async fn execute_boot_chat_action_with_input_async(
    action: BootChatAction,
    env: &BootChatEnvironment,
    input: &super::env_doctor::EnvironmentPreflightInput,
    timeout: std::time::Duration,
) -> String {
    match action {
        BootChatAction::DiagnoseEnvironment => {
            let report = super::env_doctor::run_environment_preflight(input);
            super::env_doctor::render_environment_report(&report)
        }
        BootChatAction::DiagnoseEndpoint => {
            let report =
                super::env_doctor::run_full_environment_preflight_async(input, timeout).await;
            let mut rendered = super::env_doctor::render_environment_report(&report);
            if report.endpoint.is_none() {
                rendered.push_str(
                    "\nEndpoint Diagnostic:\n  • No endpoint configured in `selfware.toml` or `SELFWARE_ENDPOINT` — run `selfware boot --auto` to configure a verified recipe card or `/endpoint scout` to scan for live servers.",
                );
            }
            rendered
        }
        BootChatAction::RepairPlan => {
            let report =
                super::env_doctor::run_full_environment_preflight_async(input, timeout).await;
            super::env_doctor::render_repair_plan(&report, env)
        }
        other => execute_boot_chat_action(other, env),
    }
}

/// Async variant of [`execute_boot_chat_action`] that runs live endpoint probes
/// for [`BootChatAction::DiagnoseEndpoint`] and [`BootChatAction::RepairPlan`]
/// against the active host configuration.
pub async fn execute_boot_chat_action_async(
    action: BootChatAction,
    env: &BootChatEnvironment,
) -> String {
    match action {
        BootChatAction::DiagnoseEnvironment
        | BootChatAction::DiagnoseEndpoint
        | BootChatAction::RepairPlan => {
            let input = build_default_preflight_input(env);
            execute_boot_chat_action_with_input_async(
                action,
                env,
                &input,
                std::time::Duration::from_secs(5),
            )
            .await
        }
        other => execute_boot_chat_action(other, env),
    }
}

/// Detect direct slash commands in the `boot>` REPL (`/hardware`, `/env`,
/// `/endpoint`, `/fit`, `/download`, `/capabilities`, `/configure`, `/repair`).
/// Multiline pastes starting with `/word\n...` are never hijacked as direct
/// slash commands so full pasted logs/errors reach the assistant intact.
pub fn detect_direct_boot_chat_command(input: &str) -> Option<BootChatAction> {
    let trimmed = input.trim();
    if trimmed.contains(['\n', '\r']) {
        return None;
    }
    let cmd = trimmed.strip_prefix('/')?;
    let head = cmd.split_whitespace().next().unwrap_or("");
    BootChatAction::from_name(head)
}

/// Infer which onboarding actions provide helpful grounded facts for a freeform user question.
pub fn infer_relevant_actions(question: &str) -> Vec<BootChatAction> {
    let words: Vec<String> = question
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();
    let has = |targets: &[&str]| words.iter().any(|w| targets.contains(&w.as_str()));

    let mut actions = Vec::new();
    if has(&[
        "hardware",
        "ram",
        "vram",
        "memory",
        "gpu",
        "cpu",
        "disk",
        "metal",
        "cuda",
        "rocm",
        "vulkan",
        "spec",
        "specs",
        "machine",
        "laptop",
        "mac",
        "apple",
        "diagnose_hardware",
    ]) {
        actions.push(BootChatAction::DiagnoseHardware);
    }
    if has(&[
        "env",
        "environment",
        "preflight",
        "proxy",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
        "ssl",
        "tls",
        "cert",
        "certs",
        "certificate",
        "ca",
        "bundle",
        "ssl_cert_file",
        "tmpdir",
        "tmp",
        "temp",
        "permission",
        "permissions",
        "writable",
        "symlink",
        "corrupt",
        "corrupted",
        "gguf",
        "toml",
        "ulimit",
        "fd",
        "diagnose_environment",
    ]) {
        actions.push(BootChatAction::DiagnoseEnvironment);
    }
    if has(&[
        "endpoint",
        "connect",
        "connection",
        "unreachable",
        "refused",
        "timeout",
        "401",
        "403",
        "404",
        "429",
        "502",
        "503",
        "504",
        "unauthorized",
        "ratelimit",
        "rate",
        "tunnel",
        "ngrok",
        "cloudflare",
        "html",
        "interstitial",
        "mismatch",
        "stub",
        "api_key",
        "apikey",
        "v1",
        "diagnose_endpoint",
    ]) {
        actions.push(BootChatAction::DiagnoseEndpoint);
    }
    if has(&[
        "fit",
        "fits",
        "recommend",
        "recommended",
        "best",
        "which",
        "choose",
        "model",
        "models",
        "tier",
        "tiers",
        "bonsai",
        "inkling",
        "lfm3",
        "gemma",
        "functiongemma",
        "recommend_model",
    ]) {
        actions.push(BootChatAction::RecommendModel);
    }
    if has(&[
        "download",
        "install",
        "activate",
        "upgrade",
        "pull",
        "start",
        "launch",
        "command",
        "commands",
        "ollama",
        "mlx",
        "mlx_lm",
        "vllm",
        "sglang",
        "lmstudio",
        "show_download_commands",
    ]) {
        actions.push(BootChatAction::ShowDownloadCommands);
    }
    if has(&[
        "speed",
        "speeds",
        "fast",
        "tok",
        "tps",
        "tokens",
        "context",
        "window",
        "capable",
        "capabilities",
        "task",
        "tasks",
        "coding",
        "repo",
        "realistic",
        "explain_capabilities",
    ]) {
        actions.push(BootChatAction::ExplainCapabilities);
    }
    if has(&[
        "configure",
        "apply",
        "setup",
        "auto",
        "configure_recommended",
    ]) {
        actions.push(BootChatAction::ConfigureRecommended);
    }
    if has(&[
        "repair",
        "fix",
        "debug",
        "troubleshoot",
        "broken",
        "recover",
        "recovery",
        "error",
        "errors",
        "failing",
        "failed",
        "crash",
        "repair_plan",
    ]) {
        actions.push(BootChatAction::RepairPlan);
    }
    actions
}

/// Structured FunctionGemma boot-chat tool call parsed and validated against
/// [`crate::safety::functiongemma_guardrail::validate_functiongemma_boot_chat_tool_call`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedBootChatCall {
    pub action: BootChatAction,
    pub tool_name: String,
    pub arguments: serde_json::Value,
}

fn find_bare_call_ident_bounds(outside: &str) -> Vec<&str> {
    let bytes = outside.as_bytes();
    let mut found = Vec::new();
    for (pos, _) in outside.match_indices("call:") {
        if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
            continue;
        }
        let after = &outside[pos + "call:".len()..];
        let ident_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if ident_len == 0 {
            continue;
        }
        let ident = &after[..ident_len];
        found.push(ident);
    }
    found
}

pub(crate) fn contains_bare_functiongemma_call_with_brace(outside: &str) -> bool {
    let bytes = outside.as_bytes();
    for (pos, _) in outside.match_indices("call:") {
        if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
            continue;
        }
        if outside[..pos].trim_end().ends_with("<start_function_call>") {
            continue;
        }
        let after = &outside[pos + "call:".len()..];
        let ident_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            .count();
        if ident_len == 0
            || !(after.as_bytes()[0].is_ascii_alphabetic() || after.as_bytes()[0] == b'_')
        {
            continue;
        }
        if after[ident_len..].trim_start().starts_with('{') {
            return true;
        }
    }
    false
}

/// Parse a native FunctionGemma `<start_function_call>call:NAME{...}<end_function_call>`
/// invocation (or bare `call:NAME` shorthand outside markdown code spans) from
/// model output, preserving JSON arguments and failing closed on rejections or
/// guardrail blocks.
pub fn parse_functiongemma_boot_call(reply: &str) -> Option<ParsedBootChatCall> {
    let parsed = crate::tool_parser::parse_tool_calls(reply);
    if !parsed.tool_calls.is_empty() {
        let outside_remaining = crate::tool_parser::outside_markdown_code(&parsed.text_content);
        if contains_bare_functiongemma_call_with_brace(&outside_remaining) {
            return None;
        }
        for call in &parsed.tool_calls {
            let args_json = call.arguments.to_string();
            if crate::safety::functiongemma_guardrail::validate_functiongemma_boot_chat_tool_call(
                &call.tool_name,
                &args_json,
            )
            .is_blocked()
            {
                return None;
            }
        }
        let first = parsed.tool_calls.into_iter().next()?;
        let action = BootChatAction::from_name(&first.tool_name)?;
        return Some(ParsedBootChatCall {
            action,
            tool_name: first.tool_name,
            arguments: first.arguments,
        });
    }

    let outside = crate::tool_parser::outside_markdown_code(reply);
    if !parsed.rejections.is_empty()
        || outside.contains("<start_function_call>")
        || outside.contains("<end_function_call>")
        || contains_bare_functiongemma_call_with_brace(&outside)
    {
        return None;
    }

    let idents = find_bare_call_ident_bounds(&outside);
    if idents.is_empty() {
        return None;
    }
    for ident in &idents {
        if crate::safety::functiongemma_guardrail::validate_functiongemma_boot_chat_tool_call(
            ident, "{}",
        )
        .is_blocked()
        {
            return None;
        }
    }
    for ident in idents {
        if let Some(action) = BootChatAction::ALL
            .iter()
            .copied()
            .find(|a| a.tool_name() == ident)
        {
            return Some(ParsedBootChatCall {
                action,
                tool_name: ident.to_string(),
                arguments: serde_json::json!({}),
            });
        }
    }
    None
}

/// Parse a native FunctionGemma `<start_function_call>call:NAME{...}<end_function_call>`
/// invocation from model output if present.
pub fn parse_functiongemma_tool_call(reply: &str) -> Option<BootChatAction> {
    parse_functiongemma_boot_call(reply).map(|call| call.action)
}

/// Extract lowercase keyword tokens (len >= 4, alphanumeric, not stopwords).
pub fn keywords(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .map(|t| t.to_ascii_lowercase())
        .filter(|t| t.len() >= 4 && !STOPWORDS.contains(&t.as_str()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Retrieve only application-owned setup documentation, available in both
/// packaged binaries and source installations regardless of working directory.
pub fn retrieve_bundled_snippet(question: &str) -> Option<String> {
    select_snippet([SETUP_GUIDE], question)
}

fn collect_markdown(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DOC_DEPTH
        || out.len() >= MAX_DOC_FILES
        || crate::safety::source_context::discovery_root_is_private(dir)
    {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read_dir.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if out.len() >= MAX_DOC_FILES {
            break;
        }
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect_markdown(&path, depth + 1, out);
        } else if kind.is_file()
            && path.extension().and_then(|e| e.to_str()) == Some("md")
            && crate::safety::source_context::broad_discovery_file_is_safe(&path)
        {
            out.push(path);
        }
    }
}

/// Keyword retrieval over markdown docs: split every file into paragraphs,
/// score by DISTINCT keyword hits, return the best paragraph (capped at
/// 1200 characters). This utility accepts explicit local data; the boot chat
/// itself uses bundled documentation instead.
pub fn retrieve_snippet(docs_dir: &Path, question: &str) -> Option<String> {
    let mut files = Vec::new();
    collect_markdown(docs_dir, 0, &mut files);
    let documents: Vec<String> = files
        .into_iter()
        .filter_map(|file| {
            let opened = crate::safety::source_context::open_broad_discovery_regular(&file).ok()?;
            let mut content = String::new();
            let bytes_read = opened
                .take(MAX_DOC_FILE_BYTES + 1)
                .read_to_string(&mut content)
                .ok()?;
            if bytes_read as u64 > MAX_DOC_FILE_BYTES {
                return None;
            }
            Some(content)
        })
        .collect();
    select_snippet(documents.iter().map(String::as_str), question)
}

fn select_snippet<'a>(
    documents: impl IntoIterator<Item = &'a str>,
    question: &str,
) -> Option<String> {
    let keys = keywords(question);
    if keys.is_empty() {
        return None;
    }
    let mut best: Option<(usize, String)> = None;
    for content in documents {
        for para in content.split("\n\n") {
            let lower = para.to_ascii_lowercase();
            let score = keys.iter().filter(|k| lower.contains(k.as_str())).count();
            if score == 0 {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|(best_score, _)| score > *best_score)
            {
                let snippet: String = para.trim().chars().take(MAX_SNIPPET_CHARS).collect();
                best = Some((score, snippet));
            }
        }
    }
    best.map(|(_, snippet)| snippet)
}

/// Chat-completion messages: grounding system prompt (+ retrieval snippet
/// when found), then the user's question. Kept deterministic for unit tests.
pub fn build_messages(question: &str, snippet: Option<&str>) -> serde_json::Value {
    let system = match snippet {
        Some(s) => format!("{}\n\nDOCUMENTATION SNIPPET:\n{}", GROUNDING_PROMPT, s),
        None => GROUNDING_PROMPT.to_string(),
    };
    let mut body = serde_json::json!({
        "model": model::SERVER_ALIAS,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": question},
        ],
        "temperature": 0.7,
        "max_tokens": 512,
        "stream": false,
    });
    crate::safety::redact::redact_json(&mut body);
    body
}

/// Hardware-aware chat-completion messages used by `selfware boot --chat`:
/// injects the live **Measured Machine & Capability Brief**, grounded tool
/// outputs (`diagnose_hardware`, `diagnose_environment`, `diagnose_endpoint`,
/// `recommend_model`, `configure_recommended`, `show_download_commands`,
/// `explain_capabilities`, `repair_plan`), the 8 FunctionGemma tool
/// declarations, and the bundled documentation snippet.
pub fn build_hardware_guided_messages(
    question: &str,
    snippet: Option<&str>,
    env: &BootChatEnvironment,
) -> serde_json::Value {
    let hw_brief = build_hardware_capability_brief(env);
    let mut system = format!(
        "{GROUNDING_PROMPT}\n\
         - Ground every hardware/model recommendation in the MEASURED MACHINE & CAPABILITY BRIEF below: explain WHY a model fits this host's RAM/VRAM/bandwidth, HOW to download or activate it (`selfware boot --auto`, `selfware boot`, `/endpoint upgrade <tier>`, `ollama pull`, `mlx_lm.server`), and WHAT speeds, context windows, and coding tasks are realistic.\n\
         - You may also invoke `<start_function_call>call:diagnose_hardware{{}}<end_function_call>`, `<start_function_call>call:diagnose_environment{{}}<end_function_call>`, `<start_function_call>call:diagnose_endpoint{{}}<end_function_call>`, `<start_function_call>call:recommend_model{{}}<end_function_call>`, `<start_function_call>call:configure_recommended{{}}<end_function_call>`, `<start_function_call>call:show_download_commands{{}}<end_function_call>`, `<start_function_call>call:explain_capabilities{{}}<end_function_call>`, or `<start_function_call>call:repair_plan{{}}<end_function_call>` when a structured diagnostic or setup report is needed.\n\n\
         MEASURED MACHINE & CAPABILITY BRIEF:\n{hw_brief}"
    );

    let actions = infer_relevant_actions(question);
    if !actions.is_empty() {
        system.push_str("\n\nGROUNDED TOOL OUTPUTS:\n");
        for (idx, action) in actions.into_iter().take(2).enumerate() {
            if idx > 0 {
                system.push_str("\n\n");
            }
            system.push_str(&format!(
                "[{}]\n{}",
                action.tool_name(),
                execute_boot_chat_action(action, env)
            ));
        }
    }

    if let Some(s) = snippet {
        system.push_str("\n\nDOCUMENTATION SNIPPET:\n");
        system.push_str(s);
    }

    let mut body = serde_json::json!({
        "model": model::SERVER_ALIAS,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": question},
        ],
        "tools": functiongemma_boot_tools_json(),
        "temperature": 0.3,
        "max_tokens": 640,
        "stream": false,
    });
    crate::safety::redact::redact_json(&mut body);
    body
}

/// An OpenAI `choices[0].message.tool_calls` entry returned by `native_server` or `llama-server`.
#[derive(Debug, Clone, PartialEq)]
pub struct BootChatToolCall {
    pub name: String,
    pub arguments: serde_json::Value,
    pub raw_arguments: String,
}

/// Structured chat completion reply inspecting both `message.content` and `message.tool_calls`.
#[derive(Debug, Clone, PartialEq)]
pub struct BootChatReply {
    pub content: String,
    pub tool_calls: Vec<BootChatToolCall>,
    pub has_explicit_content: bool,
}

fn parse_openai_message_reply(message: &serde_json::Value) -> BootChatReply {
    let (content, has_explicit_content) = match message.get("content") {
        Some(serde_json::Value::String(s)) => (s.trim().to_string(), true),
        _ => (String::new(), false),
    };
    let mut tool_calls = Vec::new();
    if let Some(arr) = message.get("tool_calls").and_then(|v| v.as_array()) {
        for call in arr {
            let Some(func) = call.get("function") else {
                continue;
            };
            let Some(name) = func
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let (raw_arguments, arguments) = match func.get("arguments") {
                Some(serde_json::Value::String(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        ("{}".to_string(), serde_json::json!({}))
                    } else {
                        let parsed = serde_json::from_str::<serde_json::Value>(trimmed)
                            .unwrap_or_else(|_| serde_json::Value::String(s.clone()));
                        (s.clone(), parsed)
                    }
                }
                Some(other) => (other.to_string(), other.clone()),
                None => ("{}".to_string(), serde_json::json!({})),
            };
            tool_calls.push(BootChatToolCall {
                name: name.to_string(),
                arguments,
                raw_arguments,
            });
        }
    }
    BootChatReply {
        content,
        tool_calls,
        has_explicit_content,
    }
}

fn validate_and_resolve_boot_chat_calls(
    tool_calls: &[BootChatToolCall],
) -> std::result::Result<Option<BootChatAction>, String> {
    if tool_calls.is_empty() {
        return Ok(None);
    }
    for call in tool_calls {
        if let crate::safety::functiongemma_guardrail::GuardrailVerdict::Block { reason, .. } =
            crate::safety::functiongemma_guardrail::validate_functiongemma_boot_chat_tool_call(
                &call.name,
                &call.raw_arguments,
            )
        {
            return Err(reason);
        }
    }
    Ok(BootChatAction::from_name(&tool_calls[0].name))
}

/// One round-trip against the boot-assistant server, returning both `message.content`
/// and OpenAI `message.tool_calls` while rejecting non-neural `StubHarness` replies.
pub async fn ask_once_structured(
    client: &reqwest::Client,
    base_url: &str,
    body: &serde_json::Value,
) -> Result<BootChatReply> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let resp = client.post(&url).json(body).send().await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("boot assistant returned HTTP {}: {}", status, text);
    }
    let json: serde_json::Value = resp.json().await?;
    if model::is_stub_json_value(&json) {
        anyhow::bail!("boot assistant returned non-neural StubHarness reply");
    }
    let message = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .context("boot assistant reply had no message")?;
    let reply = parse_openai_message_reply(message);
    if !reply.has_explicit_content && reply.tool_calls.is_empty() {
        anyhow::bail!("boot assistant reply had no message content or tool_calls");
    }
    Ok(reply)
}

/// One round-trip against the boot-assistant server; returns the reply text
/// (formatting OpenAI `message.tool_calls` into FunctionGemma call markup when
/// `message.content` is empty).
pub async fn ask_once(
    client: &reqwest::Client,
    base_url: &str,
    body: &serde_json::Value,
) -> Result<String> {
    let reply = ask_once_structured(client, base_url, body).await?;
    if !reply.content.is_empty() {
        return Ok(reply.content);
    }
    if !reply.tool_calls.is_empty() {
        let formatted: Vec<String> = reply
            .tool_calls
            .iter()
            .map(|tc| {
                let args = if tc.raw_arguments.trim().is_empty() {
                    "{}"
                } else {
                    tc.raw_arguments.trim()
                };
                format!(
                    "<start_function_call>call:{}{args}<end_function_call>",
                    tc.name
                )
            })
            .collect();
        return Ok(formatted.join("\n"));
    }
    Ok(String::new())
}

fn contains_disallowed_config_fabrication(reply: &str) -> bool {
    let lower = reply.to_ascii_lowercase();
    lower.contains("allowed_paths")
        || lower.contains("endpoint =")
        || lower.contains("endpoint=")
        || lower.contains("api_key =")
        || lower.contains("api_key=")
        || lower.contains("[safety]")
        || lower.contains("[agent]")
}

/// Consult a live local FunctionGemma 270M server (`gemma_base_url`) to
/// summarize this PC's measured capabilities in 2-3 concise sentences and
/// confirm the recommended verified recipe card (or execute a deterministic
/// `BootChatAction` when FunctionGemma emits a native tool call).
///
/// Safety & honesty (`AGENTS.md` Rules 3 & 5):
/// - Accepts ONLY local loopback URLs (no userinfo, no redirects, adaptive
///   timeout via [`onboarding_advisory_timeout`]: 20s on CPU SIMD, 8s on GPU).
/// - Rejects non-neural `StubHarness` replies, malformed JSON, HTTP non-2xx
///   (including 3xx redirects), and any attempt to emit raw TOML/config keys.
/// - Returns `None` cleanly whenever unreachable or invalid so callers always
///   retain the deterministic hardware report.
pub async fn consult_functiongemma_onboarding_advisory(
    env: &BootChatEnvironment,
    gemma_base_url: &str,
) -> Option<String> {
    let trimmed_url = gemma_base_url.trim();
    if trimmed_url.is_empty()
        || crate::config::endpoint_has_userinfo(trimmed_url)
        || !crate::config::api_key::is_local_endpoint(trimmed_url)
    {
        return None;
    }
    let mut parsed = url::Url::parse(trimmed_url).ok()?;
    parsed.set_query(None);
    parsed.set_fragment(None);
    let base_path = parsed.path().trim_end_matches('/').to_string();
    parsed.set_path(&format!("{base_path}/chat/completions"));
    let endpoint_url = parsed.to_string();

    let hw_brief = build_hardware_capability_brief(env);
    let rec_card = env.capabilities.recommended_card_name.as_str();
    let system_prompt = format!(
        "{GROUNDING_PROMPT}\n\
         - Summarize this PC's measured hardware capabilities in 2-3 concise sentences and confirm the verified recipe card `{rec_card}`.\n\
         - NEVER emit raw TOML, `endpoint =`, `api_key =`, or `allowed_paths` — all configs come strictly from verified recipe cards.\n\
         - If a structured deterministic report is better, invoke one of: \
           `<start_function_call>call:configure_recommended{{}}<end_function_call>`, \
           `<start_function_call>call:diagnose_environment{{}}<end_function_call>`, or \
           `<start_function_call>call:repair_plan{{}}<end_function_call>`.\n\n\
         MEASURED MACHINE & CAPABILITY BRIEF:\n{hw_brief}"
    );

    let mut body = serde_json::json!({
        "model": model::SERVER_ALIAS,
        "messages": [
            {"role": "system", "content": system_prompt},
            {
                "role": "user",
                "content": "Inspect this PC's capabilities and confirm the recommended verified recipe card by calling configure_recommended or summarizing concisely."
            },
        ],
        "tools": functiongemma_auto_onboarding_tools_json(),
        "tool_choice": "required",
        "temperature": 0.0,
        "max_tokens": 160,
        "stream": false,
    });
    crate::safety::redact::redact_json(&mut body);

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(onboarding_advisory_timeout(
            env.capabilities.selected_compute_backend,
        ))
        .build()
        .ok()?;

    let resp = client.post(&endpoint_url).json(&body).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }

    let json: serde_json::Value = resp.json().await.ok()?;
    if model::is_stub_json_value(&json) {
        return None;
    }

    let message = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))?;

    let reply = parse_openai_message_reply(message);
    if !reply.tool_calls.is_empty() {
        let outside_content = crate::tool_parser::outside_markdown_code(&reply.content);
        if contains_bare_functiongemma_call_with_brace(&outside_content) {
            return None;
        }
        return match validate_and_resolve_boot_chat_calls(&reply.tool_calls) {
            Ok(Some(action)) => {
                let tool_output = execute_boot_chat_action_async(action, env).await;
                Some(format!(
                    "[FunctionGemma tool: {}]\n{}",
                    action.tool_name(),
                    tool_output
                ))
            }
            _ => None,
        };
    }

    let raw_content = reply.content.as_str();

    if raw_content.is_empty()
        || raw_content.contains("NON-NEURAL OFFLINE STUB")
        || raw_content.contains("EngineKind::StubHarness")
    {
        return None;
    }

    if let Some(parsed_call) = parse_functiongemma_boot_call(raw_content) {
        let tool_output = execute_boot_chat_action_async(parsed_call.action, env).await;
        return Some(format!(
            "[FunctionGemma tool: {}]\n{}",
            parsed_call.action.tool_name(),
            tool_output
        ));
    }
    let outside = crate::tool_parser::outside_markdown_code(raw_content);
    if !crate::tool_parser::parse_tool_calls(raw_content)
        .rejections
        .is_empty()
        || outside.contains("<start_function_call>")
        || outside.contains("<end_function_call>")
        || contains_bare_functiongemma_call_with_brace(&outside)
    {
        return None;
    }

    if contains_disallowed_config_fabrication(raw_content) {
        return None;
    }

    let cleaned: String = raw_content
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(1_200)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn boot_chat_slash_commands() -> Vec<String> {
    [
        "/hardware",
        "/env",
        "/endpoint",
        "/fit",
        "/download",
        "/capabilities",
        "/configure",
        "/repair",
        "/quit",
        "/exit",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

fn normalize_boot_piped_line(raw: &str) -> String {
    crate::input::paste::normalize_paste_payload(raw)
}

fn next_boot_chat_question(
    editor: Option<&mut crate::input::SelfwareEditor>,
    stdin: &std::io::Stdin,
    is_tty: bool,
) -> Result<Option<String>> {
    if let Some(ed) = editor {
        loop {
            match crate::maybe_block_in_place(|| ed.read_line())? {
                crate::input::ReadlineResult::Line(s) => return Ok(Some(s)),
                crate::input::ReadlineResult::Interrupt
                | crate::input::ReadlineResult::HostCommand(_) => continue,
                crate::input::ReadlineResult::Eof => return Ok(None),
            }
        }
    }

    if is_tty {
        print!("boot> ");
        std::io::stdout().flush()?;
    }
    let mut line = String::new();
    if stdin.lock().read_line(&mut line)? == 0 {
        return Ok(None);
    }
    Ok(Some(normalize_boot_piped_line(&line)))
}

/// `selfware boot --chat`: probe hardware, boot FunctionGemma 270M in-process
/// via Selfware's built-in pure-Rust engine by default (zero external
/// `llama-server` required unless `SELFWARE_USE_LLAMA_SERVER=1`), print the
/// measured hardware & capability banner, and run the interactive Q&A REPL.
pub async fn run_boot_chat() -> Result<()> {
    let boot_dir = model::boot_dir();
    let mut env = probe_boot_chat_environment(&boot_dir);

    println!(
        "  Booting FunctionGemma 270M hardware-guided onboarding (pure-Rust backend: {})...",
        env.capabilities.selected_compute_backend.as_str()
    );
    let base_url = match model::ensure_background_boot_server_for_model_with_context(
        Some(model::SHIPPED_BOOT_MODEL_ID),
        Some(model::FUNCTIONGEMMA_CTX_32K),
    )
    .await
    {
        Ok(url) => url,
        Err(err) => {
            println!("  Could not start local FunctionGemma 270M engine ({err:#}).");
            println!(
                "  Run `selfware boot --auto` or `selfware boot` to write a verified recipe card."
            );
            return Ok(());
        }
    };
    if model::active_boot_server_kind() == Some(crate::engine::EngineKind::StubHarness) {
        println!(
            "  Active listener is non-neural StubHarness — run `selfware boot --check` to verify local model files."
        );
        model::shutdown_background_boot_server();
        return Ok(());
    }
    println!("{}", format_boot_chat_welcome_banner(&env, &base_url));

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let stdin = std::io::stdin();
    let is_tty = stdin.is_terminal();
    let mut editor = if is_tty {
        crate::input::SelfwareEditor::with_custom_prompt(
            crate::input::InputConfig {
                history_path: None,
                syntax_highlight: false,
                show_hints: false,
                tool_names: Vec::new(),
                commands: boot_chat_slash_commands(),
                ..Default::default()
            },
            "boot",
            "> ",
        )
        .ok()
    } else {
        None
    };
    let repl_result: Result<()> = async {
        loop {
            let Some(raw_line) = next_boot_chat_question(editor.as_mut(), &stdin, is_tty)? else {
                break; // EOF
            };
            let question = raw_line.trim();
            if question.is_empty() {
                continue;
            }
            if crate::input::command_registry::is_exit_command(question) || question == ":q" {
                break;
            }
            // Refresh dynamic RAM/disk readings before answering hardware questions.
            env = probe_boot_chat_environment(&boot_dir);

            if let Some(action) = detect_direct_boot_chat_command(question) {
                println!(
                    "\n{}\n",
                    execute_boot_chat_action_async(action, &env).await
                );
                continue;
            }

            let snippet = retrieve_bundled_snippet(question);
            let body = build_hardware_guided_messages(question, snippet.as_deref(), &env);
            match ask_once_structured(&client, &base_url, &body).await {
                Ok(reply) => {
                    let resolved_action = if !reply.tool_calls.is_empty() {
                        match validate_and_resolve_boot_chat_calls(&reply.tool_calls) {
                            Ok(action) => action,
                            Err(reason) => {
                                println!(
                                    "\n  (boot assistant blocked unsafe tool call: {reason})\n"
                                );
                                continue;
                            }
                        }
                    } else {
                        parse_functiongemma_boot_call(&reply.content).map(|c| c.action)
                    };

                    if let Some(action) = resolved_action {
                        let tool_output = execute_boot_chat_action_async(action, &env).await;
                        let follow_up_question = format!(
                            "{question}\n\n[FunctionGemma tool `{}` result]\n{tool_output}\n\nSummarize this clearly and concisely for the user.",
                            action.tool_name()
                        );
                        let mut follow_body = build_hardware_guided_messages(
                            &follow_up_question,
                            snippet.as_deref(),
                            &env,
                        );
                        follow_body["tool_choice"] = serde_json::json!("none");
                        match ask_once_structured(&client, &base_url, &follow_body).await {
                            Ok(final_reply)
                                if !final_reply.content.is_empty()
                                    && !final_reply.content.contains("<start_function_call>") =>
                            {
                                println!(
                                    "\n{}\n",
                                    crate::output::live::escape_controls(&final_reply.content)
                                );
                            }
                            _ => {
                                println!(
                                    "\n{}\n",
                                    crate::output::live::escape_controls(&tool_output)
                                );
                            }
                        }
                    } else if !reply.content.is_empty() {
                        println!(
                            "\n{}\n",
                            crate::output::live::escape_controls(&reply.content)
                        );
                    } else {
                        println!("\n  (boot assistant returned an empty reply)\n");
                    }
                }
                Err(e) => println!("\n  (boot assistant error: {:#})\n", e),
            }
        }
        Ok(())
    }
    .await;
    println!("  Shutting down the boot assistant.");
    model::shutdown_background_boot_server();
    repl_result
}

#[cfg(test)]
#[path = "../../tests/unit/boot/chat_test.rs"]
mod tests;
