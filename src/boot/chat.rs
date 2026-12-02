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

use std::io::{BufRead, Read, Write};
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
    /// Recommend the best local cohort tier + cloud fallback for this machine.
    RecommendModel,
    /// Show exact commands to download/activate local or cloud backends.
    ShowDownloadCommands,
    /// Explain realistic tok/s, context windows, and workloads per tier.
    ExplainCapabilities,
}

impl BootChatAction {
    /// Resolve a tool or action identifier by name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "diagnose_hardware" | "hardware" | "diagnose" | "probe" => Some(Self::DiagnoseHardware),
            "recommend_model" | "recommend" | "fit" | "model_fit" => Some(Self::RecommendModel),
            "show_download_commands" | "download" | "commands" | "install" => {
                Some(Self::ShowDownloadCommands)
            }
            "explain_capabilities" | "capabilities" | "speeds" | "tiers" => {
                Some(Self::ExplainCapabilities)
            }
            _ => None,
        }
    }

    /// Canonical FunctionGemma tool name.
    pub fn tool_name(self) -> &'static str {
        match self {
            Self::DiagnoseHardware => "diagnose_hardware",
            Self::RecommendModel => "recommend_model",
            Self::ShowDownloadCommands => "show_download_commands",
            Self::ExplainCapabilities => "explain_capabilities",
        }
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
    /// Human-readable summary of installed local server binaries.
    pub fn summary_line(&self) -> String {
        let mut found = Vec::new();
        if let Some(ref p) = self.llama_server {
            found.push(format!("llama-server ({})", p.display()));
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
        if found.is_empty() {
            "none on PATH (`selfware` auto-fetches pinned llama-server b12859 on demand)"
                .to_string()
        } else {
            found.join(", ")
        }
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
        let context_length = if spec.id == model::SHIPPED_BOOT_MODEL_ID {
            model::FUNCTIONGEMMA_CTX_32K
        } else {
            model::resolve_boot_model_context(Some(spec.id), None)
        };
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
    let hw = crate::engine::probe_hardware();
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
    build_boot_chat_environment_from_parts(
        hw,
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
    if !t.cached_on_disk {
        if !t.readiness.disk_measured {
            return CohortFitVerdict::DiskUnmeasured;
        }
        if !t.readiness.disk_ok {
            return CohortFitVerdict::InsufficientDisk;
        }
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

    let mut fit_badges = Vec::new();
    for t in &env.tiers {
        let status = classify_cohort_tier_fit(&env.hw, t).banner_badge();
        let cached = if t.cached_on_disk { " [cached]" } else { "" };
        fit_badges.push(format!("{}: {status}{cached}", t.spec.id));
    }

    format!(
        "  Boot assistant ready ({base_url} · FunctionGemma 270M IT · 32k ctx).\n\
         \x20 Measured host: {os}/{arch} · {cores} cores ({isa}) · RAM {avail_ram_note} · Accelerator: {gpu_note} · Disk: {disk_note}\n\
         \x20 Local runtimes: {runtimes}\n\
         \x20 Cohort fit: {fits}\n\
         \x20 Recommended model for this machine: `{recommended}` — {rationale}\n\
         \x20 Shortcuts: `/hardware` · `/fit` · `/download` · `/capabilities` · `exit` (configs come from `selfware boot` recipe cards)\n",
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

    let mut lines = vec![
        format!(
            "- Host: {}/{} | CPU: {} ({} cores, {}) | Preferred backend: {} (usable accelerator budget: {} MiB)",
            env.hw.os,
            env.hw.arch,
            env.hw.cpu_brand,
            env.hw.cpu_cores,
            env.hw.cpu_isa.label(),
            env.hw.preferred_backend().as_str(),
            env.hw.effective_accelerator_memory_mb(),
        ),
        format!("- Memory: {ram_line}"),
        format!("- GPU / Accelerator: {gpu_line}"),
        format!("- Disk: {disk_line}"),
        format!("- Installed local runtimes: {}", env.runtimes.summary_line()),
        format!(
            "- Recommended model for this host: `{}` ({})",
            env.hw.recommended_cohort_model_id(),
            env.hw.recommendation_rationale()
        ),
        "- Local Cohort Fit & Realistic Expectations:".to_string(),
    ];

    for t in &env.tiers {
        let fit_str = classify_cohort_tier_fit(&env.hw, t).brief_label();
        let disk_str = if t.cached_on_disk {
            "cached on disk"
        } else if !t.readiness.disk_measured {
            "disk unmeasured"
        } else if t.readiness.disk_ok {
            "disk ok"
        } else {
            "LOW DISK"
        };
        let profile_note = match t.spec.id {
            "boot-assistant" => "~150-240 tok/s, 32k ctx — setup Q&A, endpoint scouting, routing (not multi-file coding)",
            "lfm3-1.7b-gsq-1gb" => "~30-65 tok/s, 64k-256k ctx (q8_0<=128k, q4_0@256k) — single-file edits, shell/git helpers",
            "lfm3-1.7b-gsq-slq" => "~25-55 tok/s, 64k-256k ctx (higher-precision Q6_K_SLQ) — lightweight coding & log analysis",
            model::BONSAI_27B_MODEL_ID => "~12-35 tok/s (GPU/Metal), 32k ctx — dense 27B ternary coder (<8 GiB via PrismML llama.cpp)",
            model::INKLING_2_MINI_MODEL_ID => "~18-55 tok/s (12+ GiB VRAM / 16+ GiB unified), 32k-128k bounded SWA — flagship repo-scale MoE",
            _ => "local GGUF tier",
        };
        lines.push(format!(
            "  * `{}`: {fit_str} (needs {} MiB RAM, {} MiB disk, {disk_str}) — {profile_note}",
            t.spec.id, t.readiness.required_ram_mb, t.readiness.required_disk_mb
        ));
    }

    lines.push(
        "- Activation commands: `selfware boot` (write verified recipe card: local-bundled, local-lfm3-64k/128k/256k, local-lfm3-slq, local-bonsai-27b, local-inkling-2-mini, local-mlx, ollama, vllm, lmstudio, selfware-design, openrouter-free), `/endpoint upgrade <gemma|lfm3|lfm3-256k|slq|bonsai|inkling>` (live TUI switch), `selfware engine probe`, `selfware models fit`, `selfware llm-doctor`."
            .to_string(),
    );

    lines.join("\n")
}

/// Execute one of the four deterministic onboarding actions against `env`.
pub fn execute_boot_chat_action(action: BootChatAction, env: &BootChatEnvironment) -> String {
    let has_unified = env.hw.primary_gpu().is_some_and(|g| g.unified_memory);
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
                "  • Preferred Engine Backend: {} ({} MiB usable accelerator budget)",
                env.hw.preferred_backend().as_str(),
                env.hw.effective_accelerator_memory_mb()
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
                    "Recommended Model for This Host: `{rec_id}` (Memory formula: Weights + KV Cache + Compute Headroom)"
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
                    if t.cached_on_disk {
                        "already cached"
                    } else if !t.readiness.disk_measured {
                        "disk unmeasured"
                    } else if t.readiness.disk_ok {
                        "disk ready"
                    } else {
                        "insufficient free disk"
                    }
                ));
            }
            if env.hw.os == "macos" && env.hw.arch == "aarch64" {
                out.push(
                    "  • Apple Silicon tip: Unified memory avoids PCIe offload cliffs; `llama-server` uses Metal automatically, or run `mlx_lm.server --port 8080` with the `local-mlx` card in `selfware boot`."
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
            let short = match rec_id {
                model::INKLING_2_MINI_MODEL_ID => "inkling",
                model::BONSAI_27B_MODEL_ID => "bonsai",
                "lfm3-1.7b-gsq-slq" => "slq",
                "lfm3-1.7b-gsq-1gb" => "lfm3",
                _ => "gemma",
            };
            let mut out = vec![
                "Commands to Download, Configure & Verify:".to_string(),
                "  1. Write a verified config from a recipe card (recommended):".to_string(),
                "     selfware boot".to_string(),
                "     selfware llm-doctor".to_string(),
                format!(
                    "  2. Download & hot-switch inside the live Selfware TUI (recommended tier `{rec_id}`):"
                ),
                format!("     /endpoint upgrade {short}"),
                "     (All tiers: `/endpoint upgrade gemma`, `lfm3`, `lfm3-256k`, `slq`, `bonsai`, `inkling`)".to_string(),
                "  3. Inspect hardware & exact memory/KV execution plan:".to_string(),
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
            "Realistic Capabilities, Speeds & Context Windows by Tier:",
            "  • Tier 1 — `boot-assistant` (FunctionGemma 270M IT, 273 MB GGUF, ~520 MiB RAM, 32k ctx):",
            "    Speed: ~150-240 tok/s on CPU/Metal. Best for: setup Q&A, endpoint scouting, lightweight function routing. Not for multi-file coding.",
            "  • Tier 2 — `lfm3-1.7b-gsq-1gb` / `lfm3-1.7b-gsq-slq` (1.00-1.59 GB GGUF, ~1.58-2.61 GiB RAM, 64k-256k ctx):",
            "    Speed: ~25-65 tok/s on CPU/GPU (`-np 1 --no-repack`, `q8_0` KV <=128k, `q4_0` KV @256k). Best for: single-file edits, commit messages, log triage.",
            "  • Tier 3 — `ternary-bonsai-2.5-27b-ptq1` (5.58 GiB PTQ1_0 GGUF, ~7.45-7.70 GiB VRAM/RAM, 32k ctx):",
            "    Speed: ~12-35 tok/s on 8 GiB GPU / 12+ GiB Apple Silicon (PrismML Hadamard kernels, `--min-p 0`). Best for: multi-file code edits, test debugging, tool calling.",
            "  • Tier 4 — `inkling-2-mini-gsq-rco-q2k-xl` (9.12 GiB looped MoE 128E/8A, ~10.9-11.6 GiB VRAM/RAM, 32k-128k ctx):",
            "    Speed: ~18-55 tok/s on 12+ GiB VRAM / 16+ GiB unified RAM (`LLAMA_ARG_SWA_FULL=0` bounded SWA). Best for: repository-scale agentic engineering & refactoring.",
            "  • Cloud — `selfware-design` (`deepseek-v4.1-flash`, 1M ctx) / `openrouter-free`:",
            "    Zero local RAM/VRAM overhead; full 1M-token multi-file reasoning when local memory is constrained. Configure via `selfware boot` and verify with `selfware llm-doctor`.",
        ]
        .join("\n"),
    }
}

/// Detect direct slash commands in the `boot>` REPL (`/hardware`, `/fit`,
/// `/download`, `/capabilities`).
pub fn detect_direct_boot_chat_command(input: &str) -> Option<BootChatAction> {
    let trimmed = input.trim();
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
    actions
}

/// Parse a native FunctionGemma `<start_function_call>call:NAME{...}<end_function_call>`
/// invocation from model output if present.
pub fn parse_functiongemma_tool_call(reply: &str) -> Option<BootChatAction> {
    if let Some(after_start) = reply.split("<start_function_call>").nth(1) {
        let inner = after_start
            .split("<end_function_call>")
            .next()
            .unwrap_or(after_start)
            .trim();
        let after_call = inner.strip_prefix("call:").unwrap_or(inner);
        let name = after_call
            .split(|c: char| c == '{' || c == '(' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if let Some(action) = BootChatAction::from_name(name) {
            return Some(action);
        }
    }
    for action in [
        BootChatAction::DiagnoseHardware,
        BootChatAction::RecommendModel,
        BootChatAction::ShowDownloadCommands,
        BootChatAction::ExplainCapabilities,
    ] {
        let marker = format!("call:{}", action.tool_name());
        if reply.contains(&marker) {
            return Some(action);
        }
    }
    None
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
/// outputs (`diagnose_hardware`, `recommend_model`, `show_download_commands`,
/// `explain_capabilities`), and the bundled documentation snippet.
pub fn build_hardware_guided_messages(
    question: &str,
    snippet: Option<&str>,
    env: &BootChatEnvironment,
) -> serde_json::Value {
    let hw_brief = build_hardware_capability_brief(env);
    let mut system = format!(
        "{GROUNDING_PROMPT}\n\
         - Ground every hardware/model recommendation in the MEASURED MACHINE & CAPABILITY BRIEF below: explain WHY a model fits this host's RAM/VRAM/bandwidth, HOW to download or activate it (`selfware boot`, `/endpoint upgrade <tier>`, `ollama pull`, `mlx_lm.server`), and WHAT speeds, context windows, and coding tasks are realistic.\n\
         - You may also invoke `<start_function_call>call:diagnose_hardware{{}}<end_function_call>`, `<start_function_call>call:recommend_model{{}}<end_function_call>`, `<start_function_call>call:show_download_commands{{}}<end_function_call>`, or `<start_function_call>call:explain_capabilities{{}}<end_function_call>` when a structured hardware/setup report is needed.\n\n\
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
        "temperature": 0.3,
        "max_tokens": 640,
        "stream": false,
    });
    crate::safety::redact::redact_json(&mut body);
    body
}

/// One round-trip against the boot-assistant server; returns the reply text.
pub async fn ask_once(
    client: &reqwest::Client,
    base_url: &str,
    body: &serde_json::Value,
) -> Result<String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let resp = client.post(&url).json(body).send().await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("boot assistant returned HTTP {}: {}", status, text);
    }
    let json: serde_json::Value = resp.json().await?;
    json.get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|c| c.as_str())
        .map(|s| s.trim().to_string())
        .context("boot assistant reply had no message content")
}

/// `selfware boot --chat`: probe hardware, ensure `llama-server` + FunctionGemma 270M,
/// print the measured hardware & capability banner, and run the interactive Q&A REPL.
pub async fn run_boot_chat() -> Result<()> {
    let boot_dir = model::boot_dir();
    let server_bin = match model::ensure_llama_server(&boot_dir).await {
        Ok(bin) => bin,
        Err(err) => {
            println!("  Could not prepare llama-server ({err:#}).");
            println!("  {}", model::LLAMA_INSTALL_HINT);
            return Ok(());
        }
    };
    let model_path = model::ensure_model(&boot_dir).await?;
    let mut env = probe_boot_chat_environment(&boot_dir);

    println!("  Booting llama-server for FunctionGemma 270M hardware-guided onboarding...");
    let server = model::spawn_server_with_context(
        &server_bin,
        &model_path,
        model::SERVER_ALIAS,
        model::SERVER_PORT,
        model::FUNCTIONGEMMA_CTX_32K,
    )
    .await?;
    println!(
        "{}",
        format_boot_chat_welcome_banner(&env, &server.base_url())
    );

    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("boot> ");
        std::io::stdout().flush()?;
        line.clear();
        if stdin.lock().read_line(&mut line)? == 0 {
            break; // EOF
        }
        let question = line.trim();
        if question.is_empty() {
            continue;
        }
        if crate::input::command_registry::is_exit_command(question) || question == ":q" {
            break;
        }
        // Refresh dynamic RAM/disk readings before answering hardware questions.
        env = probe_boot_chat_environment(&boot_dir);

        if let Some(action) = detect_direct_boot_chat_command(question) {
            println!("\n{}\n", execute_boot_chat_action(action, &env));
            continue;
        }

        let snippet = retrieve_bundled_snippet(question);
        let body = build_hardware_guided_messages(question, snippet.as_deref(), &env);
        match ask_once(&client, &server.base_url(), &body).await {
            Ok(reply) => {
                if let Some(action) = parse_functiongemma_tool_call(&reply) {
                    let tool_output = execute_boot_chat_action(action, &env);
                    let follow_up_question = format!(
                        "{question}\n\n[FunctionGemma tool `{}` result]\n{tool_output}\n\nSummarize this clearly and concisely for the user.",
                        action.tool_name()
                    );
                    let follow_body = build_hardware_guided_messages(
                        &follow_up_question,
                        snippet.as_deref(),
                        &env,
                    );
                    match ask_once(&client, &server.base_url(), &follow_body).await {
                        Ok(final_reply) if !final_reply.contains("<start_function_call>") => {
                            println!("\n{final_reply}\n");
                        }
                        _ => {
                            println!("\n{tool_output}\n");
                        }
                    }
                } else {
                    println!("\n{reply}\n");
                }
            }
            Err(e) => println!("\n  (boot assistant error: {:#})\n", e),
        }
    }
    println!("  Shutting down the boot assistant.");
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/boot/chat_test.rs"]
mod tests;
