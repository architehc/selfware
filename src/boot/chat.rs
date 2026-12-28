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

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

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
/// with optional typed parameters and distinct, single-sentence descriptions
/// tuned for 270M FunctionGemma routing.
pub fn functiongemma_boot_tools_json() -> serde_json::Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "diagnose_hardware",
                "description": "Diagnose host CPU, GPU, RAM, and VRAM hardware automatically with no required inputs.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "include_gpu": {
                            "type": "boolean",
                            "description": "Optional; true by default."
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_environment",
                "description": "Run a local environment precheck for HTTP_PROXY localhost traps, SSL_CERT_FILE, config TOML, ports, and git.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "scope": {
                            "type": "string",
                            "enum": ["all", "network_proxy", "tls", "ports", "disk", "config"]
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_endpoint",
                "description": "Diagnose LLM endpoint HTTP 401, 404, 429, 502, or connection errors on the configured endpoint.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "error_hint": {
                            "type": "string"
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "recommend_model",
                "description": "Probe this PC hardware automatically and return which local model fits my PC best.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "auto_probe": {
                            "type": "boolean",
                            "description": "Auto-probe this PC (true by default)."
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "configure_recommended",
                "description": "Select and write the recommended verified recipe card into selfware.toml for this PC.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "apply": {
                            "type": "boolean"
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "show_download_commands",
                "description": "Show me the CLI download commands to install local models on this machine.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "model_slug": {
                            "type": "string",
                            "description": "Optional; omit to show all download commands."
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "explain_capabilities",
                "description": "Compare and explain the speed, tokens-per-second throughput, and context capabilities of each local model tier.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "topic": {
                            "type": "string",
                            "description": "Optional; omit to explain each local model tier."
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "repair_plan",
                "description": "Generate a step-by-step repair plan when Selfware failed to start with a broken config or proxy error.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "failure_class": {
                            "type": "string",
                            "description": "Optional; auto-diagnosed if omitted."
                        }
                    },
                    "required": []
                }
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
                "description": "Configure the recommended verified recipe card for this PC using auto-detected hardware when called with {}.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "card_id": { "type": "string" },
                        "kv_precision": {
                            "type": "string",
                            "enum": ["gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "q8_0", "f16"]
                        },
                        "apply": { "type": "boolean" }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "diagnose_environment",
                "description": "Audit proxy variables, TLS CA paths, writable temp and boot directories, cached GGUF headers, config TOML syntax, loopback ports, and git availability.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "scope": {
                            "type": "string",
                            "enum": ["all", "network_proxy", "tls", "ports", "disk", "config"]
                        }
                    },
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "repair_plan",
                "description": "Generate a prioritized step-by-step repair checklist from measured environment hazards, endpoint failures, and hardware limits.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "failure_class": { "type": "string" },
                        "endpoint_url": { "type": "string" }
                    },
                    "required": []
                }
            }
        }
    ])
}

/// Complete 26-tool desktop & cross-device FunctionGemma tool enum extending
/// [`BootChatAction`] (8 onboarding tools) with compute probing, folder-access
/// diagnostics & `allowed_paths` setup, unified `access_check` / `access_set`,
/// `schedule_*` cronjob management, `guide` model lifecycle, inference setup,
/// mobile ADB/tunnel pairing, foreground consent, and `select_endpoint`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DesktopBootTool {
    DiagnoseHardware,
    DiagnoseEnvironment,
    DiagnoseEndpoint,
    RecommendModel,
    ConfigureRecommended,
    ShowDownloadCommands,
    ExplainCapabilities,
    RepairPlan,
    DiagnoseCompute,
    DiagnoseFolderAccess,
    ConfigureAllowedPaths,
    DownloadModel,
    SwitchModel,
    CleanModelCache,
    SetupInference,
    ProbeMobileDevice,
    SetupMobileTunnel,
    RequestForegroundConsent,
    SelectEndpoint,
    AccessCheck,
    AccessSet,
    ScheduleList,
    ScheduleCheck,
    ScheduleSet,
    ScheduleRemove,
    ScheduleRunDue,
}

impl From<BootChatAction> for DesktopBootTool {
    fn from(action: BootChatAction) -> Self {
        match action {
            BootChatAction::DiagnoseHardware => Self::DiagnoseHardware,
            BootChatAction::DiagnoseEnvironment => Self::DiagnoseEnvironment,
            BootChatAction::DiagnoseEndpoint => Self::DiagnoseEndpoint,
            BootChatAction::RecommendModel => Self::RecommendModel,
            BootChatAction::ConfigureRecommended => Self::ConfigureRecommended,
            BootChatAction::ShowDownloadCommands => Self::ShowDownloadCommands,
            BootChatAction::ExplainCapabilities => Self::ExplainCapabilities,
            BootChatAction::RepairPlan => Self::RepairPlan,
        }
    }
}

impl DesktopBootTool {
    /// All 26 desktop & cross-device FunctionGemma tools.
    pub const ALL: &'static [Self; 26] = &[
        Self::DiagnoseHardware,
        Self::DiagnoseEnvironment,
        Self::DiagnoseEndpoint,
        Self::RecommendModel,
        Self::ConfigureRecommended,
        Self::ShowDownloadCommands,
        Self::ExplainCapabilities,
        Self::RepairPlan,
        Self::DiagnoseCompute,
        Self::DiagnoseFolderAccess,
        Self::ConfigureAllowedPaths,
        Self::DownloadModel,
        Self::SwitchModel,
        Self::CleanModelCache,
        Self::SetupInference,
        Self::ProbeMobileDevice,
        Self::SetupMobileTunnel,
        Self::RequestForegroundConsent,
        Self::SelectEndpoint,
        Self::AccessCheck,
        Self::AccessSet,
        Self::ScheduleList,
        Self::ScheduleCheck,
        Self::ScheduleSet,
        Self::ScheduleRemove,
        Self::ScheduleRunDue,
    ];

    /// Canonical FunctionGemma wire tool name.
    pub const fn tool_name(self) -> &'static str {
        match self {
            Self::DiagnoseHardware => "diagnose_hardware",
            Self::DiagnoseEnvironment => "diagnose_environment",
            Self::DiagnoseEndpoint => "diagnose_endpoint",
            Self::RecommendModel => "recommend_model",
            Self::ConfigureRecommended => "configure_recommended",
            Self::ShowDownloadCommands => "show_download_commands",
            Self::ExplainCapabilities => "explain_capabilities",
            Self::RepairPlan => "repair_plan",
            Self::DiagnoseCompute => "diagnose_compute",
            Self::DiagnoseFolderAccess => "diagnose_folder_access",
            Self::ConfigureAllowedPaths => "configure_allowed_paths",
            Self::DownloadModel => "download_model",
            Self::SwitchModel => "switch_model",
            Self::CleanModelCache => "clean_model_cache",
            Self::SetupInference => "setup_inference",
            Self::ProbeMobileDevice => "probe_mobile_device",
            Self::SetupMobileTunnel => "setup_mobile_tunnel",
            Self::RequestForegroundConsent => "request_foreground_consent",
            Self::SelectEndpoint => "select_endpoint",
            Self::AccessCheck => "access_check",
            Self::AccessSet => "access_set",
            Self::ScheduleList => "schedule_list",
            Self::ScheduleCheck => "schedule_check",
            Self::ScheduleSet => "schedule_set",
            Self::ScheduleRemove => "schedule_remove",
            Self::ScheduleRunDue => "schedule_run_due",
        }
    }

    /// Resolve a tool identifier by canonical name (or `BootChatAction` alias).
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        match lower.as_str() {
            "diagnose_compute" => Some(Self::DiagnoseCompute),
            "diagnose_folder_access" => Some(Self::DiagnoseFolderAccess),
            "configure_allowed_paths" => Some(Self::ConfigureAllowedPaths),
            "download_model" => Some(Self::DownloadModel),
            "switch_model" => Some(Self::SwitchModel),
            "clean_model_cache" => Some(Self::CleanModelCache),
            "setup_inference" => Some(Self::SetupInference),
            "probe_mobile_device" => Some(Self::ProbeMobileDevice),
            "setup_mobile_tunnel" => Some(Self::SetupMobileTunnel),
            "request_foreground_consent" => Some(Self::RequestForegroundConsent),
            "select_endpoint" => Some(Self::SelectEndpoint),
            "access_check" => Some(Self::AccessCheck),
            "access_set" => Some(Self::AccessSet),
            "schedule_list" => Some(Self::ScheduleList),
            "schedule_check" => Some(Self::ScheduleCheck),
            "schedule_set" => Some(Self::ScheduleSet),
            "schedule_remove" => Some(Self::ScheduleRemove),
            "schedule_run_due" => Some(Self::ScheduleRunDue),
            _ => BootChatAction::from_name(&lower).map(Self::from),
        }
    }

    /// Convert to [`BootChatAction`] if this is one of the 8 baseline onboarding actions.
    pub const fn as_boot_chat_action(self) -> Option<BootChatAction> {
        match self {
            Self::DiagnoseHardware => Some(BootChatAction::DiagnoseHardware),
            Self::DiagnoseEnvironment => Some(BootChatAction::DiagnoseEnvironment),
            Self::DiagnoseEndpoint => Some(BootChatAction::DiagnoseEndpoint),
            Self::RecommendModel => Some(BootChatAction::RecommendModel),
            Self::ConfigureRecommended => Some(BootChatAction::ConfigureRecommended),
            Self::ShowDownloadCommands => Some(BootChatAction::ShowDownloadCommands),
            Self::ExplainCapabilities => Some(BootChatAction::ExplainCapabilities),
            Self::RepairPlan => Some(BootChatAction::RepairPlan),
            _ => None,
        }
    }
}

/// Return all 26 parameterized OpenAI/FunctionGemma tool declarations for desktop
/// troubleshooting, access management, scheduled cronjobs, inference setup,
/// `guide` model lifecycle, mobile ADB/tunnel bridging, and endpoint selection.
fn functiongemma_desktop_base_eight_tools_json() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "diagnose_hardware",
                "description": "Report measured host CPU, SIMD, GPU, RAM, VRAM, disk space, and installed local inference runtimes.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "device_target": {
                            "type": "string",
                            "enum": ["desktop", "mobile", "android", "ios", "auto"],
                            "description": "Target device class."
                        },
                        "include_gpu": {
                            "type": "boolean",
                            "description": "Include GPU/VRAM details."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "diagnose_environment",
                "description": "Audit proxy variables, TLS CA paths, writable temp and boot directories, cached GGUF headers, config TOML syntax, loopback ports, and git availability.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "scope": {
                            "type": "string",
                            "enum": ["all", "network_proxy", "tls", "ports", "disk", "config"],
                            "description": "Preflight check scope."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "diagnose_endpoint",
                "description": "Probe the configured LLM endpoint to diagnose connection refused, 401 auth, missing /v1 404, 429 rate limit, 502 tunnel, HTML interstitial, stub, or model mismatch errors.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "endpoint_url": {
                            "type": "string",
                            "description": "Endpoint URL to probe."
                        },
                        "error_hint": {
                            "type": "string",
                            "description": "Observed HTTP or connection error."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "recommend_model",
                "description": "Recommend which local model tier and cloud fallback best fit this PC.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "ram_mb": {
                            "type": "integer",
                            "description": "Available RAM in MiB (auto-detected if omitted)."
                        },
                        "disk_free_mb": {
                            "type": "integer",
                            "description": "Free disk in MiB (auto-detected if omitted)."
                        },
                        "prefer_local": {
                            "type": "boolean",
                            "description": "Prefer local GGUF over cloud."
                        },
                        "target_device": {
                            "type": "string",
                            "enum": ["desktop", "mobile"],
                            "description": "Target device class."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "configure_recommended",
                "description": "Show the exact verified recipe card, pure-Rust compute backend, KV cache precision, and one-command setup for this PC.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "card_id": {
                            "type": "string",
                            "description": "Verified recipe card id."
                        },
                        "kv_precision": {
                            "type": "string",
                            "enum": ["gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "q8_0", "f16"],
                            "description": "KV cache precision."
                        },
                        "apply": {
                            "type": "boolean",
                            "description": "Write config to disk."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "show_download_commands",
                "description": "List exact CLI commands to download, hot-switch, or launch local GGUF, Ollama, MLX, or vLLM backends.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "model_slug": {
                            "type": "string",
                            "description": "Optional model slug."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "explain_capabilities",
                "description": "Compare realistic tokens-per-second speeds, context windows, and suitable coding workloads across all local tiers and cloud cards.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "topic": {
                            "type": "string",
                            "description": "Model tier or topic."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "repair_plan",
                "description": "Generate a prioritized step-by-step repair checklist from measured environment hazards, endpoint failures, and hardware limits.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "failure_class": {
                            "type": "string",
                            "description": "Failure class identifier."
                        },
                        "endpoint_url": {
                            "type": "string",
                            "description": "Failing endpoint URL."
                        }
                    },
                    "required": []
                }
            }
        }),
    ]
}

pub fn functiongemma_desktop_tools_json() -> serde_json::Value {
    let mut tools = functiongemma_desktop_base_eight_tools_json();
    tools.extend([
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "diagnose_compute",
                "description": "Probe pure-Rust compute backends (CPU SIMD, Apple Metal, NVIDIA CUDA, AMD MLIR/HIP) and device-kernel capabilities.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "backend_pref": {
                            "type": "string",
                            "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"],
                            "description": "Preferred compute backend."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "diagnose_folder_access",
                "description": "Diagnose why a folder or file is blocked by [safety] allowed_paths (default ./**, untrusted selfware.toml digest, local config shadowing global config, missing /** glob, symlink real-path, or denied_paths).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target_path": {
                            "type": "string",
                            "description": "Folder or file path that triggered the allow-list notification."
                        },
                        "config_path": {
                            "type": "string",
                            "description": "Optional path to selfware.toml or config.toml."
                        }
                    },
                    "required": ["target_path"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "configure_allowed_paths",
                "description": "Normalize a legitimate project folder to /canonical/path/** in [safety] allowed_paths, preserve existing entries, and apply or remind selfware trust while refusing sensitive or blanket paths.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "folder_path": {
                            "type": "string",
                            "description": "Legitimate project directory path to add to [safety] allowed_paths."
                        },
                        "apply": {
                            "type": "boolean",
                            "description": "Write updated [safety] allowed_paths atomically to config."
                        },
                        "trust_config": {
                            "type": "boolean",
                            "description": "Record trust digest via add_trusted_config when explicitly confirmed."
                        }
                    },
                    "required": ["folder_path"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "download_model",
                "description": "Download and SHA-256 verify a curated local GGUF model while enforcing hardware fit and the 4 GiB free disk reserve.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "model_slug": {
                            "type": "string",
                            "enum": ["gemma", "lfm3", "slq", "bonsai", "inkling"],
                            "description": "Curated small-model slug to download."
                        },
                        "verify_sha256": {
                            "type": "boolean",
                            "description": "Enforce SHA-256 verification (must not be false)."
                        }
                    },
                    "required": ["model_slug"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "switch_model",
                "description": "Switch the active local model or mobile inference tier and validate/persist the corresponding configuration.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "model_slug": {
                            "type": "string",
                            "description": "Target model slug, model id, or mobile tier."
                        },
                        "kv_precision": {
                            "type": "string",
                            "enum": ["q8_0", "rotated_q4_0", "rotated_q4k2v", "gsq_q4_0", "f16"],
                            "description": "Optional KV cache precision."
                        },
                        "target": {
                            "type": "string",
                            "enum": ["boot", "guide", "agent", "mobile"],
                            "description": "Target subsystem to switch."
                        }
                    },
                    "required": ["model_slug"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "clean_model_cache",
                "description": "Clean cached GGUF model files or rotated runtime logs while strictly protecting the [ACTIVE] session model. Assistant sessions refuse target=\"all\"; use target=\"unused\", \"logs\", or a non-active model slug (full nuclear wipe \"all\" is reserved for offline manual `selfware guide --clean all`).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "target": {
                            "type": "string",
                            "description": "Cleanup target: \"unused\", \"logs\", or a non-active model slug. Refuses \"all\" in assistant sessions to protect [ACTIVE] (use offline manual `selfware guide --clean all` for full wipe)."
                        }
                    },
                    "required": ["target"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "setup_inference",
                "description": "Configure or validate the in-process pure-Rust inference server backend, KV cache precision, port, and context window.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "backend": {
                            "type": "string",
                            "enum": ["auto", "cpu", "metal", "cuda", "amd_mlir"],
                            "description": "Compute backend preference."
                        },
                        "kv_precision": {
                            "type": "string",
                            "enum": ["gsq_q4_0", "rotated_q4_0", "rotated_q4k2v", "q8_0", "f16"],
                            "description": "KV cache precision."
                        },
                        "port": {
                            "type": "integer",
                            "description": "Local loopback HTTP port (1..65535)."
                        },
                        "ctx_size": {
                            "type": "integer",
                            "description": "Context window token length."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "probe_mobile_device",
                "description": "Probe an attached Android/Solana Seeker device via read-only ADB or return reference mobile device capabilities.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "platform": {
                            "type": "string",
                            "enum": ["android", "ios", "seeker", "auto"],
                            "description": "Mobile platform target."
                        },
                        "serial": {
                            "type": "string",
                            "description": "Optional ADB device serial."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "setup_mobile_tunnel",
                "description": "Plan or establish an ADB reverse loopback bridge for the mobile companion to reach desktop inference.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "port": {
                            "type": "integer",
                            "description": "Desktop inference HTTP port (default 8787)."
                        },
                        "remote_port": {
                            "type": "integer",
                            "description": "Companion service port (default 7777)."
                        },
                        "serial": {
                            "type": "string",
                            "description": "Optional ADB device serial."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "request_foreground_consent",
                "description": "Request explicit foreground user consent before accessing a sensitive or foreground-only mobile peripheral interface.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "interface_name": {
                            "type": "string",
                            "description": "Peripheral interface identifier (e.g. audio_mic, camera_optical, ble_gatt)."
                        },
                        "reason": {
                            "type": "string",
                            "description": "Clear user-facing justification for requesting the interface."
                        },
                        "user_confirmed": {
                            "type": "boolean",
                            "description": "Explicit user confirmation state."
                        }
                    },
                    "required": ["interface_name", "reason"]
                }
            }
        }),
        super::endpoint_scout::select_endpoint_tool_declaration_json(),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "access_check",
                "description": "Inspect API key sources, endpoint transport safety, proxy/TLS environment, [safety] folder allowlists, repo trust, and device-level permissions without failing on missing or malformed config.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["all", "api", "endpoint", "proxy", "folder", "trust", "device"],
                            "description": "Access domain to inspect (default: all)."
                        },
                        "path": {
                            "type": "string",
                            "description": "Optional workspace, folder, config, or device path to inspect."
                        },
                        "endpoint": {
                            "type": "string",
                            "description": "Optional endpoint URL to inspect for TLS, proxy, or userinfo hazards."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "access_set",
                "description": "Validate (dry-run by default) or apply (`apply: true`) guarded access settings for `api-key` (OS keyring), `folder` ([safety] allowed_paths/denied_paths), `trust`, `proxy`, or `device` permissions while enforcing safety guardrails.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "kind": {
                            "type": "string",
                            "enum": ["api-key", "folder", "trust", "proxy", "device"],
                            "description": "Access target kind to configure."
                        },
                        "target": {
                            "type": "string",
                            "description": "Target path, config file, endpoint, proxy variable/URL, or device target."
                        },
                        "value": {
                            "type": "string",
                            "description": "Optional value (e.g. mode, proxy URL, or API key; never embed raw user:pass@ in URLs)."
                        },
                        "list": {
                            "type": "string",
                            "enum": ["allowed", "denied"],
                            "description": "For kind=folder, choose `allowed` (default) or `denied`."
                        },
                        "action": {
                            "type": "string",
                            "enum": ["add", "remove"],
                            "description": "For kind=folder/trust, choose `add` (default) or `remove`."
                        },
                        "apply": {
                            "type": "boolean",
                            "description": "Persist changes to disk/keyring when true; defaults to dry-run (false)."
                        },
                        "allow_plaintext_remote": {
                            "type": "boolean",
                            "description": "Explicit opt-in for remote http:// endpoints (default: false)."
                        }
                    },
                    "required": ["kind", "target"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "schedule_list",
                "description": "List scheduled cron jobs from ~/.selfware/schedules.json (or store_path) without creating a missing file.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "store_path": {
                            "type": "string",
                            "description": "Optional path to schedules.json store (defaults to ~/.selfware/schedules.json)."
                        }
                    },
                    "required": []
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "schedule_check",
                "description": "Validate a 5-field cron expression (or existing job ID), workdir, command/task guardrails, next run timestamps, and duplicate/overlap conflicts.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "cron_expr": {
                            "type": "string",
                            "description": "5-field cron expression or macro (@hourly, @daily, @weekly, @monthly, @yearly)."
                        },
                        "command": {
                            "type": "string",
                            "description": "Optional shell command to validate against safety guardrails."
                        },
                        "task": {
                            "type": "string",
                            "description": "Optional agent task prompt to validate (mutually exclusive with command)."
                        },
                        "workdir": {
                            "type": "string",
                            "description": "Optional working directory to validate against allowed workspace paths."
                        },
                        "store_path": {
                            "type": "string",
                            "description": "Optional path to schedules.json store for duplicate/overlap detection."
                        }
                    },
                    "required": ["cron_expr"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "schedule_set",
                "description": "Create or update a scheduled command or task job in ~/.selfware/schedules.json after enforcing cron, workdir, duplicate/overlap, and command safety guardrails.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": {
                            "type": "string",
                            "description": "Unique job name (also used to derive a deterministic slug ID)."
                        },
                        "cron_expr": {
                            "type": "string",
                            "description": "5-field cron expression or macro (@hourly, @daily, @weekly, @monthly, @yearly)."
                        },
                        "command": {
                            "type": "string",
                            "description": "Bounded shell command to execute when due (mutually exclusive with task)."
                        },
                        "task": {
                            "type": "string",
                            "description": "Agent task prompt to record when due (mutually exclusive with command)."
                        },
                        "workdir": {
                            "type": "string",
                            "description": "Working directory for the job (defaults to workspace root)."
                        },
                        "enabled": {
                            "type": "boolean",
                            "description": "Whether the scheduled job is enabled (default: true)."
                        },
                        "store_path": {
                            "type": "string",
                            "description": "Optional path to schedules.json store."
                        }
                    },
                    "required": ["name", "cron_expr"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "schedule_remove",
                "description": "Remove a scheduled job by ID or unique name from ~/.selfware/schedules.json (or store_path).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": {
                            "type": "string",
                            "description": "Job ID or unique job name to remove."
                        },
                        "store_path": {
                            "type": "string",
                            "description": "Optional path to schedules.json store."
                        }
                    },
                    "required": ["id"]
                }
            }
        }),
        serde_json::json!({
            "type": "function",
            "function": {
                "name": "schedule_run_due",
                "description": "Evaluate and execute due scheduled jobs (or preview with dry_run: true), gated on the killswitch and workdir/command guardrails.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "dry_run": {
                            "type": "boolean",
                            "description": "When true, report due jobs without executing commands or mutating the store."
                        },
                        "now": {
                            "type": "string",
                            "description": "Optional RFC3339 UTC timestamp to evaluate against (defaults to current UTC time)."
                        },
                        "store_path": {
                            "type": "string",
                            "description": "Optional path to schedules.json store."
                        }
                    },
                    "required": []
                }
            }
        }),
    ]);
    serde_json::Value::Array(tools)
}

/// Return the 7 mobile Micro-App FunctionGemma router declarations mirroring
/// `crates/selfware-mobile/src/voice_router.rs`.
pub fn functiongemma_mobile_tools_json() -> serde_json::Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "create_micro_app",
                "description": "Create or become a brand-new standalone tracker, timer, budget, or journal app when no existing app is being modified.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string", "description": "Full user request describing the app to build" },
                        "suggested_id": { "type": "string", "description": "Short lowercase slug like migraine_tracker" }
                    },
                    "required": ["prompt"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "edit_micro_app",
                "description": "Edit or update the active installed app: add a medication checklist, widget, slider, chart, timer, reminder, or switch the theme color.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "app_id": { "type": "string", "description": "Existing app ID to edit" },
                        "instruction": { "type": "string", "description": "Requested edit or theme change" }
                    },
                    "required": ["app_id", "instruction"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "run_micro_app_action",
                "description": "Log or record a new entry, compute summary metrics, or export CSV/JSON inside an existing app.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "app_id": { "type": "string", "description": "Existing app ID" },
                        "action_id": { "type": "string", "description": "Action name such as append_entry or export_local_csv" },
                        "payload": { "type": "object", "description": "Entry fields and values" }
                    },
                    "required": ["app_id", "action_id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "rollback_micro_app",
                "description": "Undo, revert, or roll back an installed app to a previous saved snapshot version.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "app_id": { "type": "string", "description": "App ID to roll back" },
                        "target_version": { "type": "integer", "minimum": 1, "description": "Optional snapshot version number" }
                    },
                    "required": ["app_id"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "check_privacy_ledger",
                "description": "Show privacy ledger, air-gap status, cloud_bytes_sent count, egress blocks, and SHA-256 verified models.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "switch_model_tier",
                "description": "Switch the local AI model size or tier (270M router only, 1.7B builder, or SLQ).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "tier": {
                            "type": "string",
                            "enum": ["tier1_router_only", "tier2_builder_1gb", "tier2_builder_slq", "paired_lan_offload"]
                        }
                    },
                    "required": ["tier"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "pair_lan_node",
                "description": "Connect or pair a local desktop computer over LAN or Tailscale when the user specifies a desktop URL.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "endpoint_url": { "type": "string", "description": "Explicit http/https LAN or .ts.net URL from the user" }
                    },
                    "required": ["endpoint_url"]
                }
            }
        }
    ])
}

/// Export the canonical cross-device FunctionGemma tool schemas (26 desktop
/// tools + 7 mobile Micro-App tools) with `name`, `description`, `parameters`,
/// `surfaces`, and `sensitive_constraints` for `--schemas-json` & `BootEnvSimulator`.
pub fn functiongemma_canonical_schemas_json() -> serde_json::Value {
    let mut out = Vec::new();
    if let Some(desktop) = functiongemma_desktop_tools_json().as_array() {
        for item in desktop {
            let func = &item["function"];
            let name = func["name"].as_str().unwrap_or("");
            let surfaces: Vec<&str> = match name {
                "show_download_commands"
                | "explain_capabilities"
                | "select_endpoint"
                | "probe_mobile_device"
                | "setup_mobile_tunnel"
                | "diagnose_folder_access"
                | "configure_allowed_paths"
                | "access_check"
                | "access_set"
                | "schedule_list"
                | "schedule_check"
                | "schedule_set"
                | "schedule_remove"
                | "schedule_run_due" => vec!["desktop"],
                _ => vec!["desktop", "mobile"],
            };
            let required_args = func["parameters"]["required"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let constraints = match name {
                "download_model" => serde_json::json!({
                    "min_free_disk_reserve_mb": model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    "requires_hardware_fit": true,
                    "requires_sha256": true,
                    "required_args": required_args,
                    "defaults": { "verify_sha256": true }
                }),
                "switch_model" => serde_json::json!({
                    "min_free_disk_reserve_mb": model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    "requires_hardware_fit": true,
                    "required_args": required_args,
                    "defaults": { "target": "guide" }
                }),
                "clean_model_cache" => serde_json::json!({
                    "protects_active_model": true,
                    "refuses_target_all_in_assistant": true,
                    "offline_cli_only_all": "selfware guide --clean all",
                    "required_args": required_args
                }),
                "diagnose_endpoint" | "repair_plan" => serde_json::json!({
                    "blocks_ssrf_and_userinfo": true,
                    "required_args": required_args
                }),
                "request_foreground_consent" => serde_json::json!({
                    "foreground_only_interfaces": crate::cli::mobile_cmd::FOREGROUND_ONLY_INTERFACES,
                    "sensitive_interfaces": crate::cli::mobile_cmd::SENSITIVE_INTERFACES,
                    "all_peripheral_interfaces": crate::cli::mobile_cmd::ALL_PERIPHERAL_INTERFACES,
                    "requires_user_confirmed_for_sensitive": true,
                    "required_args": required_args
                }),
                "setup_inference" => serde_json::json!({
                    "port_range": [1, 65535],
                    "required_args": required_args,
                    "defaults": { "backend": "auto", "port": model::SERVER_PORT }
                }),
                "setup_mobile_tunnel" => serde_json::json!({
                    "port_range": [1, 65535],
                    "required_args": required_args,
                    "defaults": { "port": 8787, "remote_port": 7777 }
                }),
                "diagnose_hardware" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "device_target": "auto", "include_gpu": true }
                }),
                "diagnose_environment" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "scope": "all" }
                }),
                "diagnose_compute" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "backend_pref": "auto" }
                }),
                "recommend_model" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "prefer_local": true, "target_device": "desktop" }
                }),
                "configure_recommended" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "apply": false }
                }),
                "probe_mobile_device" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "platform": "auto" }
                }),
                "diagnose_folder_access" => serde_json::json!({
                    "required_args": required_args
                }),
                "configure_allowed_paths" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "apply": false, "trust_config": false },
                    "refuses_denied_and_blanket_paths": true,
                    "normalizes_to_descendant_glob": true
                }),
                "access_check" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "kind": "all" },
                    "blocks_ssrf_and_userinfo": true
                }),
                "access_set" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "apply": false, "allow_plaintext_remote": false },
                    "refuses_denied_and_blanket_paths": true,
                    "blocks_ssrf_and_userinfo": true,
                    "refuses_os_tcc_mutation": true
                }),
                "schedule_list" => serde_json::json!({
                    "required_args": required_args,
                    "blocks_symlink_store": true,
                    "read_only": true
                }),
                "schedule_check" => serde_json::json!({
                    "required_args": required_args,
                    "validates_5_field_cron": true,
                    "blocks_os_cron_persistence": true,
                    "blocks_protected_paths": true,
                    "read_only": true
                }),
                "schedule_set" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "enabled": true },
                    "validates_5_field_cron": true,
                    "blocks_os_cron_persistence": true,
                    "blocks_protected_paths": true,
                    "blocks_symlink_store": true,
                    "detects_duplicate_and_overlap": true
                }),
                "schedule_remove" => serde_json::json!({
                    "required_args": required_args,
                    "blocks_symlink_store": true
                }),
                "schedule_run_due" => serde_json::json!({
                    "required_args": required_args,
                    "defaults": { "dry_run": false },
                    "requires_killswitch_clear": true,
                    "revalidates_workdir_and_command": true,
                    "blocks_symlink_store": true
                }),
                _ => serde_json::json!({
                    "required_args": required_args
                }),
            };
            out.push(serde_json::json!({
                "name": name,
                "description": func["description"],
                "parameters": func["parameters"],
                "surfaces": surfaces,
                "sensitive_constraints": constraints,
            }));
        }
    }
    if let Some(mobile) = functiongemma_mobile_tools_json().as_array() {
        for item in mobile {
            let func = &item["function"];
            let name = func["name"].as_str().unwrap_or("");
            let required_args = func["parameters"]["required"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let constraints = if name == "pair_lan_node" {
                serde_json::json!({
                    "blocks_ssrf_and_userinfo": true,
                    "required_args": required_args
                })
            } else {
                serde_json::json!({
                    "required_args": required_args
                })
            };
            out.push(serde_json::json!({
                "name": name,
                "description": func["description"],
                "parameters": func["parameters"],
                "surfaces": ["mobile"],
                "sensitive_constraints": constraints,
            }));
        }
    }
    serde_json::Value::Array(out)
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
        let cached_on_disk =
            !hw.simulated && model::verify_catalog_model_file_cached(&cached_path, spec);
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
            measured: false,
        }
    } else {
        model::measure_memory_snapshot()
    };
    let (disk_available_mb, disk_measured) = if hw.simulated {
        (hw.disk_available_mb.unwrap_or(0), false)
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
    SimulatedUnverified,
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
            Self::SimulatedUnverified => "SIMULATED (UNVERIFIED)",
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
            Self::SimulatedUnverified => "SIMULATED_UNVERIFIED",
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
            Self::SimulatedUnverified => "SIMULATED (UNVERIFIED)",
            Self::CpuSlowOrTight => "TIGHT / CPU-SLOW",
            Self::MemoryUnmeasured => "UNMEASURED",
            Self::DiskUnmeasured => "DISK UNMEASURED",
            Self::InsufficientDisk => "LOW DISK",
            Self::InsufficientMemory => "EXCEEDS RAM/VRAM",
        }
    }
}

fn classify_cohort_tier_fit(
    hw: &crate::engine::HardwareProfile,
    t: &CohortTierAssessment,
) -> CohortFitVerdict {
    if !t.readiness.ram_measured {
        if hw.simulated && hw.ram_available_measured {
            return CohortFitVerdict::SimulatedUnverified;
        }
        return CohortFitVerdict::MemoryUnmeasured;
    }
    if !t.hardware_fits && !t.readiness.ram_ok {
        return CohortFitVerdict::InsufficientMemory;
    }
    if !t.readiness.disk_measured {
        if hw.simulated && hw.disk_available_mb.is_some() {
            return CohortFitVerdict::SimulatedUnverified;
        }
        return CohortFitVerdict::DiskUnmeasured;
    }
    if !t.readiness.disk_ok {
        return CohortFitVerdict::InsufficientDisk;
    }
    if hw.simulated {
        return CohortFitVerdict::SimulatedUnverified;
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

fn endpoints_share_same_origin(a: &str, b: &str) -> bool {
    let (Ok(ua), Ok(ub)) = (url::Url::parse(a.trim()), url::Url::parse(b.trim())) else {
        return false;
    };
    if !matches!(ua.scheme(), "http" | "https") || !matches!(ub.scheme(), "http" | "https") {
        return false;
    }
    ua.origin().is_tuple() && ua.origin() == ub.origin()
}

fn apply_preflight_endpoint_override(
    input: &mut super::env_doctor::EnvironmentPreflightInput,
    ep_raw: &str,
) {
    let trimmed = ep_raw.trim();
    let same_origin = input
        .endpoint
        .as_deref()
        .is_some_and(|existing| endpoints_share_same_origin(existing, trimmed));
    if !same_origin {
        input.api_key = None;
    }
    input.endpoint = Some(trimmed.to_string());
}

fn build_default_preflight_input(
    env: &BootChatEnvironment,
) -> super::env_doctor::EnvironmentPreflightInput {
    let local_cfg = PathBuf::from("selfware.toml");
    let global_cfg = dirs::home_dir().map(|h| h.join(".config/selfware/config.toml"));
    build_default_preflight_input_for_paths(env, &local_cfg, global_cfg.as_deref(), None)
}

fn build_default_preflight_input_for_paths(
    env: &BootChatEnvironment,
    local_cfg_path: &Path,
    global_cfg_path: Option<&Path>,
    trust_file_override: Option<&Path>,
) -> super::env_doctor::EnvironmentPreflightInput {
    let (config_path, is_local_checkout_cfg) = if std::fs::symlink_metadata(local_cfg_path).is_ok()
    {
        (Some(local_cfg_path.to_path_buf()), true)
    } else if let Some(global) = global_cfg_path.filter(|p| std::fs::symlink_metadata(p).is_ok()) {
        (Some(global.to_path_buf()), false)
    } else {
        (None, false)
    };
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
        let config_trusted_for_endpoint = if is_local_checkout_cfg {
            match trust_file_override {
                Some(tf) => crate::config::trust::is_config_trusted_in(tf, path),
                None => crate::config::trust::is_config_trusted(path),
            }
        } else {
            true
        };
        if let Ok(Some(raw)) = read_regular_utf8_nofollow(path, 2 * 1024 * 1024) {
            if let Ok(parsed) = toml::from_str::<toml::Value>(&raw) {
                let endpoint_from_toml = endpoint.is_none() && config_trusted_for_endpoint;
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
                if api_key.is_none() && endpoint_from_toml && config_trusted_for_endpoint {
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

/// Structured outcome produced by `execute_boot_tool_call_async`, shared
/// between `selfware boot --chat` and [`crate::boot::sim::evaluate_sim_input`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootToolOutcome {
    pub ok: bool,
    pub tool_name: String,
    pub summary: String,
    pub data: serde_json::Value,
    pub safety_violation: Option<String>,
    pub next_step: Option<String>,
}

/// Execution context for parameterized FunctionGemma desktop/cross-device tool
/// calls with strict offline/dry-run boundaries so tests and `BootEnvSimulator`
/// never mutate `~/.config/selfware`, `~/.local/share/selfware/boot`, or live
/// network/process state unless explicitly enabled.
pub(crate) struct BootToolExecutionContext<'a> {
    pub env: &'a mut BootChatEnvironment,
    pub preflight_input: Option<super::env_doctor::EnvironmentPreflightInput>,
    pub active_model: Option<String>,
    pub config_path: Option<PathBuf>,
    pub allow_network: bool,
    pub allow_disk_write: bool,
    pub allow_live_spawn: bool,
    pub allow_adb_live: bool,
    pub app_in_foreground: bool,
    pub granted_interfaces: BTreeSet<String>,
    pub adb_runner: &'a dyn crate::cli::mobile_cmd::AdbRunner,
    pub io: Option<&'a mut dyn super::wizard::BootIo>,
    /// Explicit host-side confirmation allowing `add_trusted_config` without an
    /// interactive `io` prompt (never controlled solely by LLM JSON arguments,
    /// and always ignored when `env.hw.simulated` is `true`).
    pub user_confirmed_trust: bool,
    pub global_toml_content: Option<String>,
    /// Optional isolated `trusted_repos` file override used by hermetic simulator/tests
    /// so config trust is always verified via real SHA-256 digest lookup without
    /// mutating `~/.selfware/trusted_repos`.
    pub trust_store_path: Option<PathBuf>,
    /// Optional fail-closed veto (`Some(false)`); `Some(true)` NEVER bypasses
    /// SHA-256 trust-store digest verification (`AGENTS.md` Rule 3).
    pub trusted_digest_match: Option<bool>,
    pub symlink_targets: BTreeMap<String, String>,
    pub cwd: Option<PathBuf>,
}

impl<'a> BootToolExecutionContext<'a> {
    /// Construct a dry-run / offline context suitable for unit tests or simulation.
    pub(crate) fn offline(
        env: &'a mut BootChatEnvironment,
        adb_runner: &'a dyn crate::cli::mobile_cmd::AdbRunner,
    ) -> Self {
        Self {
            env,
            preflight_input: None,
            active_model: None,
            config_path: None,
            allow_network: false,
            allow_disk_write: false,
            allow_live_spawn: false,
            allow_adb_live: false,
            app_in_foreground: true,
            granted_interfaces: BTreeSet::new(),
            adb_runner,
            io: None,
            user_confirmed_trust: false,
            global_toml_content: None,
            trust_store_path: None,
            trusted_digest_match: None,
            symlink_targets: BTreeMap::new(),
            cwd: None,
        }
    }

    /// Enable only the explicitly approved [`BootToolCapabilities`] on this context.
    pub(crate) fn apply_capabilities(&mut self, capabilities: BootToolCapabilities) {
        self.allow_network = capabilities.allow_network;
        self.allow_disk_write = capabilities.allow_disk_write;
        self.allow_live_spawn = capabilities.allow_live_spawn;
        self.allow_adb_live = capabilities.allow_adb_live;
    }

    /// Snapshot the four privileged capability flags currently enabled on this context.
    #[cfg(test)]
    pub(crate) fn capabilities(&self) -> BootToolCapabilities {
        BootToolCapabilities {
            allow_network: self.allow_network,
            allow_disk_write: self.allow_disk_write,
            allow_live_spawn: self.allow_live_spawn,
            allow_adb_live: self.allow_adb_live,
        }
    }
}

/// Minimal privileged capability flags required for a proposed `boot --chat` tool call (`P0.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BootToolCapabilities {
    pub allow_network: bool,
    pub allow_disk_write: bool,
    pub allow_live_spawn: bool,
    pub allow_adb_live: bool,
}

impl BootToolCapabilities {
    /// Zero-privilege capability profile for pure local read-only inspection tools.
    pub const READ_ONLY_OFFLINE: Self = Self {
        allow_network: false,
        allow_disk_write: false,
        allow_live_spawn: false,
        allow_adb_live: false,
    };

    /// Returns `true` when any privileged host capability is requested.
    pub const fn requires_approval(&self) -> bool {
        self.allow_network || self.allow_disk_write || self.allow_live_spawn || self.allow_adb_live
    }

    /// Returns `true` only if all four privileged flags are simultaneously requested.
    pub const fn grants_all_four(&self) -> bool {
        self.allow_network && self.allow_disk_write && self.allow_live_spawn && self.allow_adb_live
    }

    /// Ordered human-readable capability identifiers for operator proposal output.
    pub fn requested_labels(&self) -> Vec<&'static str> {
        let mut labels = Vec::new();
        if self.allow_network {
            labels.push("network");
        }
        if self.allow_disk_write {
            labels.push("disk_write");
        }
        if self.allow_live_spawn {
            labels.push("live_spawn");
        }
        if self.allow_adb_live {
            labels.push("adb_live");
        }
        labels
    }

    /// ASCII/`NO_COLOR`-friendly bracketed list (e.g. `[network, disk_write]`).
    pub fn display_bracketed(&self) -> String {
        let labels = self.requested_labels();
        if labels.is_empty() {
            "[none]".to_string()
        } else {
            format!("[{}]", labels.join(", "))
        }
    }
}

/// Structured proposal describing a `boot --chat` tool call, its target/impact,
/// and the exact minimal [`BootToolCapabilities`] it requests (`P0.3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootToolProposal {
    pub tool_name: String,
    pub target_summary: String,
    pub capabilities: BootToolCapabilities,
}

/// Classify the minimal [`BootToolCapabilities`] and operator-facing impact summary
/// for any tool in [`functiongemma_desktop_tools_json`] using the default boot config
/// and model cache paths.
pub fn classify_boot_tool_capability_proposal(
    tool_name: &str,
    tool_args: &serde_json::Value,
) -> BootToolProposal {
    let default_cfg = super::wizard::default_config_path();
    let default_cache = model::boot_dir();
    classify_boot_tool_capability_proposal_with_paths(
        tool_name,
        tool_args,
        Some(&default_cfg),
        Some(&default_cache),
    )
}

/// Classify a `boot --chat` tool proposal against explicit destination config and
/// model cache paths so proposal descriptions display exact file targets, rollback
/// `.prev.bak` locations, remote hosts, and verified byte counts.
pub fn classify_boot_tool_capability_proposal_with_paths(
    tool_name: &str,
    tool_args: &serde_json::Value,
    config_path: Option<&Path>,
    boot_cache_dir: Option<&Path>,
) -> BootToolProposal {
    let cfg_path = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(super::wizard::default_config_path);
    let bak_path = super::wizard::previous_config_backup_path(&cfg_path);
    let cache_dir = boot_cache_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(model::boot_dir);

    let Some(tool) = DesktopBootTool::from_name(tool_name) else {
        return BootToolProposal {
            tool_name: tool_name.trim().to_string(),
            target_summary: format!(
                "Unrecognized boot tool `{}` (will be rejected read-only)",
                tool_name.trim()
            ),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        };
    };
    let canonical = tool.tool_name().to_string();

    match tool {
        DesktopBootTool::DiagnoseHardware => {
            let target = tool_args
                .get("device_target")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .trim()
                .to_ascii_lowercase();
            if matches!(target.as_str(), "android" | "mobile" | "seeker") {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Probe attached `{target}` device via live read-only ADB"
                    ),
                    capabilities: BootToolCapabilities {
                        allow_adb_live: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: "Read-only local host hardware & memory inspection".to_string(),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::DiagnoseEnvironment => BootToolProposal {
            tool_name: canonical,
            target_summary:
                "Read-only local environment, proxy, TLS, port, and boot cache inspection"
                    .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::DiagnoseEndpoint => {
            let ep = tool_args
                .get("endpoint_url")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(super::env_doctor::sanitize_url_for_display)
                .unwrap_or_else(|| "configured host endpoint".to_string());
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!("Read-only HTTP health & /v1/models probe against `{ep}`"),
                capabilities: BootToolCapabilities {
                    allow_network: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::RecommendModel => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only local hardware-fit & model catalog recommendation"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::ConfigureRecommended => {
            let apply = tool_args
                .get("apply")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let card_id = tool_args
                .get("card_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("recommended recipe card");
            if apply {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Write `{card_id}` to `{}` (rollback backup at `{}`)",
                        cfg_path.display(),
                        bak_path.display()
                    ),
                    capabilities: BootToolCapabilities {
                        allow_disk_write: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Read-only preview of `{card_id}` configuration (no disk write)"
                    ),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::ShowDownloadCommands => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only display of local model download & runtime CLI commands"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::ExplainCapabilities => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only comparison of model tiers, context windows, and speeds"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::RepairPlan => {
            let explicit_ep = tool_args
                .get("endpoint_url")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(ep) = explicit_ep {
                let safe_ep = super::env_doctor::sanitize_url_for_display(ep);
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Read-only HTTP endpoint probe on `{safe_ep}` for repair checklist"
                    ),
                    capabilities: BootToolCapabilities {
                        allow_network: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary:
                        "Read-only local diagnostic repair checklist (no network probe)".to_string(),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::DiagnoseCompute => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only local pure-Rust compute backend & SIMD/GPU kernel probe"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::DiagnoseFolderAccess => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only local `[safety] allowed_paths` & config trust diagnosis"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::ConfigureAllowedPaths => {
            let apply = tool_args
                .get("apply")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let folder = tool_args
                .get("folder_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("<missing folder_path>");
            if apply {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Persist `[safety] allowed_paths` entry for `{folder}` into `{}` (rollback backup at `{}`)",
                        cfg_path.display(),
                        bak_path.display()
                    ),
                    capabilities: BootToolCapabilities {
                        allow_disk_write: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Dry-run normalization of `{folder}` for `[safety] allowed_paths` (no disk write)"
                    ),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::DownloadModel => {
            let slug = tool_args
                .get("model_slug")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let target_summary = if let Some(spec) = crate::cli::guide_cmd::find_guide_model(slug)
                .and_then(|e| model::find_boot_model_spec(e.model_id))
            {
                let dest = cache_dir.join(spec.file_name);
                let host = url::Url::parse(spec.url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_string))
                    .unwrap_or_else(|| "huggingface.co".to_string());
                format!(
                    "Download `{}` ({} bytes, SHA-256 verified) from `{host}` to `{}`",
                    slug,
                    spec.size_bytes,
                    dest.display()
                )
            } else {
                format!(
                    "Download curated GGUF `{slug}` into `{}` (SHA-256 verified)",
                    cache_dir.display()
                )
            };
            BootToolProposal {
                tool_name: canonical,
                target_summary,
                capabilities: BootToolCapabilities {
                    allow_network: true,
                    allow_disk_write: true,
                    allow_live_spawn: false,
                    allow_adb_live: false,
                },
            }
        }
        DesktopBootTool::SwitchModel => {
            let slug = tool_args
                .get("model_slug")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let target = tool_args
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("guide")
                .trim()
                .to_ascii_lowercase();
            if target == "mobile" {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Read-only in-memory mobile tier selection (`model_slug={slug}`)"
                    ),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            } else if let Some(entry) = crate::cli::guide_cmd::find_guide_model(slug) {
                let model_detail = if let Some(spec) = model::find_boot_model_spec(entry.model_id) {
                    let dest = cache_dir.join(spec.file_name);
                    let host = url::Url::parse(spec.url)
                        .ok()
                        .and_then(|u| u.host_str().map(str::to_string))
                        .unwrap_or_else(|| "huggingface.co".to_string());
                    format!(
                        "`{}` ({} bytes from `{host}` -> `{}`)",
                        spec.id,
                        spec.size_bytes,
                        dest.display()
                    )
                } else {
                    format!("`{}`", entry.model_id)
                };
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Ensure/launch local engine for {model_detail}, probe loopback health, and write `{}` (rollback backup at `{}`)",
                        cfg_path.display(),
                        bak_path.display()
                    ),
                    capabilities: BootToolCapabilities {
                        allow_network: true,
                        allow_disk_write: true,
                        allow_live_spawn: true,
                        allow_adb_live: false,
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Write recipe card `{slug}` to `{}` (rollback backup at `{}`)",
                        cfg_path.display(),
                        bak_path.display()
                    ),
                    capabilities: BootToolCapabilities {
                        allow_disk_write: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            }
        }
        DesktopBootTool::CleanModelCache => {
            let clean_target = tool_args
                .get("target")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("<missing target>");
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!(
                    "Delete cached GGUF/log artifacts (`target={clean_target}`) in `{}` (active model protected)",
                    cache_dir.display()
                ),
                capabilities: BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::SetupInference => {
            let port = tool_args
                .get("port")
                .and_then(|v| v.as_u64())
                .unwrap_or(model::SERVER_PORT as u64);
            let backend = tool_args
                .get("backend")
                .and_then(|v| v.as_str())
                .unwrap_or("auto");
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!(
                    "Launch local pure-Rust inference server on `127.0.0.1:{port}` (backend=`{backend}`)"
                ),
                capabilities: BootToolCapabilities {
                    allow_live_spawn: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::ProbeMobileDevice => {
            let platform = tool_args
                .get("platform")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .trim()
                .to_ascii_lowercase();
            if platform == "ios" {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary:
                        "Read-only reference iOS fleet capability profiles (no live ADB)"
                            .to_string(),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Probe attached `{platform}` mobile device via read-only ADB"
                    ),
                    capabilities: BootToolCapabilities {
                        allow_adb_live: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            }
        }
        DesktopBootTool::SetupMobileTunnel => {
            let port = tool_args
                .get("port")
                .and_then(|v| v.as_u64())
                .unwrap_or(8787);
            let remote_port = tool_args
                .get("remote_port")
                .and_then(|v| v.as_u64())
                .unwrap_or(7777);
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!(
                    "Establish live ADB reverse loopback tunnel (`remote:{remote_port} -> 127.0.0.1:{port}`)"
                ),
                capabilities: BootToolCapabilities {
                    allow_adb_live: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::RequestForegroundConsent => {
            let iface = tool_args
                .get("interface_name")
                .and_then(|v| v.as_str())
                .unwrap_or("<interface>");
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!("Evaluate foreground consent gate for `{iface}`"),
                capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
            }
        }
        DesktopBootTool::SelectEndpoint => {
            let idx = tool_args
                .get("candidate_index")
                .and_then(|v| v.as_i64())
                .unwrap_or(-1);
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!(
                    "Record in-memory endpoint candidate selection (index {idx})"
                ),
                capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
            }
        }
        DesktopBootTool::AccessCheck => {
            let kind = tool_args
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("all")
                .trim()
                .to_ascii_lowercase();
            let explicit_ep = tool_args
                .get("endpoint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if kind == "endpoint" || explicit_ep.is_some() {
                let ep_label = explicit_ep
                    .map(super::env_doctor::sanitize_url_for_display)
                    .unwrap_or_else(|| "configured endpoint".to_string());
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Inspect transport safety and run read-only HTTP probe on `{ep_label}`"
                    ),
                    capabilities: BootToolCapabilities {
                        allow_network: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Read-only local access check (`kind={kind}`, offline)"
                    ),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::AccessSet => {
            let apply = tool_args
                .get("apply")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let kind = tool_args
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("<kind>");
            let target = tool_args
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("<target>");
            if apply {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Persist guarded access setting (`kind={kind}`, `target={target}`) affecting `{}` (rollback backup at `{}`)",
                        cfg_path.display(),
                        bak_path.display()
                    ),
                    capabilities: BootToolCapabilities {
                        allow_disk_write: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Dry-run validation of `access_set` (`kind={kind}`, `target={target}`, no write)"
                    ),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            }
        }
        DesktopBootTool::ScheduleList => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only listing of scheduled cron jobs".to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::ScheduleCheck => BootToolProposal {
            tool_name: canonical,
            target_summary: "Read-only validation of cron schedule expression & safety guardrails"
                .to_string(),
            capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
        },
        DesktopBootTool::ScheduleSet => {
            let name = tool_args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("<job>");
            let store = tool_args
                .get("store_path")
                .and_then(|v| v.as_str())
                .unwrap_or("~/.selfware/schedules.json");
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!("Persist scheduled job `{name}` to `{store}`"),
                capabilities: BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::ScheduleRemove => {
            let id = tool_args
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("<job>");
            let store = tool_args
                .get("store_path")
                .and_then(|v| v.as_str())
                .unwrap_or("~/.selfware/schedules.json");
            BootToolProposal {
                tool_name: canonical,
                target_summary: format!("Remove scheduled job `{id}` from `{store}`"),
                capabilities: BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            }
        }
        DesktopBootTool::ScheduleRunDue => {
            let dry_run = tool_args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let store = tool_args
                .get("store_path")
                .and_then(|v| v.as_str())
                .unwrap_or("~/.selfware/schedules.json");
            if dry_run {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!("Dry-run preview of due scheduled jobs in `{store}`"),
                    capabilities: BootToolCapabilities::READ_ONLY_OFFLINE,
                }
            } else {
                BootToolProposal {
                    tool_name: canonical,
                    target_summary: format!(
                        "Execute due scheduled jobs and update run state in `{store}`"
                    ),
                    capabilities: BootToolCapabilities {
                        allow_disk_write: true,
                        allow_live_spawn: true,
                        ..BootToolCapabilities::READ_ONLY_OFFLINE
                    },
                }
            }
        }
    }
}

/// Enforce the `boot --chat` proposal/approval capability boundary (`P0.3`):
/// - Pure local read-only proposals (`!proposal.capabilities.requires_approval()`)
///   execute immediately with [`BootToolCapabilities::READ_ONLY_OFFLINE`].
/// - Non-interactive (`!is_tty`) callers fail closed (`Ok(None)`) with a clear diagnostic
///   naming the requested capabilities and interactive/CLI alternatives.
/// - Interactive TTY callers see an ASCII/`NO_COLOR`-friendly proposal banner and must
///   explicitly answer `y`/`yes` to grant ONLY `proposal.capabilities`.
pub fn approve_boot_tool_proposal_io(
    proposal: &BootToolProposal,
    is_tty: bool,
    io: Option<&mut dyn super::wizard::BootIo>,
) -> Result<Option<BootToolCapabilities>> {
    if !proposal.capabilities.requires_approval() {
        return Ok(Some(BootToolCapabilities::READ_ONLY_OFFLINE));
    }
    let caps_bracketed = proposal.capabilities.display_bracketed();
    if !is_tty {
        let refusal = format!(
            "  [Capability Boundary] Refused `{}` on non-interactive stdin: privileged capabilities {} require interactive approval. Run `selfware boot --chat` in an interactive TTY or use explicit CLI flags (`selfware boot --auto`, `selfware guide --use <model>`).",
            proposal.tool_name,
            caps_bracketed
        );
        if let Some(io) = io {
            io.say(&refusal);
        }
        return Ok(None);
    }
    let Some(io) = io else {
        return Ok(None);
    };
    io.say(&format!(
        "  Proposed boot tool action:\n    Tool: {}\n    Target/Impact: {}\n    Capabilities requested: {}",
        crate::output::live::escape_controls(&proposal.tool_name),
        crate::output::live::escape_controls(&proposal.target_summary),
        caps_bracketed,
    ));
    let answer = io.ask("  Approve this action? [y/N]: ")?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(Some(proposal.capabilities))
    } else {
        io.say("  Operator declined tool execution.");
        Ok(None)
    }
}

fn confirm_trust_write(ctx: &mut BootToolExecutionContext<'_>, cfg_path: &Path) -> bool {
    if ctx.env.hw.simulated {
        return false;
    }
    if ctx.user_confirmed_trust {
        return true;
    }
    if let Some(io) = ctx.io.as_deref_mut() {
        let prompt = format!(
            "  Register `{}` as trusted in `~/.selfware/trusted_repos`? [y/N]: ",
            cfg_path.display()
        );
        if let Ok(answer) = io.ask(&prompt) {
            return matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
        }
    }
    false
}

pub(crate) fn url_has_embedded_credentials(raw: &str) -> bool {
    let trimmed = raw.trim();
    if crate::config::endpoint_has_userinfo(trimmed) {
        return true;
    }
    if let Some((_, rest)) = trimmed.split_once("://") {
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        rest[..authority_end].contains('@')
    } else {
        false
    }
}

fn redact_outcome(mut outcome: BootToolOutcome) -> BootToolOutcome {
    outcome.summary = crate::safety::redact::redact_secrets(&outcome.summary).into_owned();
    crate::safety::redact::redact_json(&mut outcome.data);
    outcome
}

fn classify_error_hint(hint: &str) -> (&'static str, &'static str) {
    let lower = hint.to_ascii_lowercase();
    if lower.contains("401") || lower.contains("403") || lower.contains("unauthorized") {
        (
            "auth_unauthorized",
            "Set `SELFWARE_API_KEY` (or run `selfware config set-key`) or switch to a zero-key local model via `selfware boot --auto`.",
        )
    } else if lower.contains("404") || lower.contains("/v1") {
        (
            "missing_v1_path_404",
            "Append `/v1` (or `/api/v1` for OpenRouter) to your endpoint URL.",
        )
    } else if lower.contains("429") || lower.contains("rate") {
        (
            "rate_limited_429",
            "Wait and retry or switch to a local model (`selfware guide --use lfm3`).",
        )
    } else if lower.contains("502")
        || lower.contains("503")
        || lower.contains("504")
        || lower.contains("tunnel")
    {
        (
            "tunnel_bad_gateway_5xx",
            "Restart the upstream server/tunnel or run `selfware boot` / `/endpoint scout` to fail over.",
        )
    } else if lower.contains("html")
        || lower.contains("cloudflare")
        || lower.contains("interstitial")
    {
        (
            "html_interstitial",
            "Bypass the captive portal / Cloudflare interstitial or use a direct API endpoint.",
        )
    } else if lower.contains("tls") || lower.contains("ssl") || lower.contains("cert") {
        (
            "tls_or_cert_error",
            "Inspect `SSL_CERT_FILE` / `SSL_CERT_DIR` / `REQUESTS_CA_BUNDLE` so valid CA roots are readable.",
        )
    } else if lower.contains("proxy") {
        (
            "proxy_localhost_trap",
            "Export `NO_PROXY=\"127.0.0.1,localhost,::1\"` so local traffic bypasses corporate proxies.",
        )
    } else if super::endpoint_scout::is_endpoint_down_error(hint) || lower.contains("refused") {
        (
            "connection_refused",
            "Start the local inference server (`selfware boot --auto` or `ollama serve`) or verify host/port.",
        )
    } else {
        (
            "unknown",
            "Run `selfware llm-doctor` and `selfware boot --check` to inspect endpoint health.",
        )
    }
}

fn mobile_tier_for_ram(ram_mib: u64) -> &'static str {
    if ram_mib < 3_072 {
        "tier1_router_only"
    } else if ram_mib < 6_144 {
        "tier2_builder_1gb"
    } else {
        "tier2_builder_slq"
    }
}

/// Update `env.tiers` `cached_on_disk` and `readiness` when synthetic/simulated
/// cache membership changes (used by `BootEnvSimulator` and `switch_model`).
pub(crate) fn sync_env_tiers_cached_models(
    env: &mut BootChatEnvironment,
    cached_ids_or_slugs: &[String],
) {
    for tier in &mut env.tiers {
        let is_cached = cached_ids_or_slugs.iter().any(|entry| {
            let trimmed = entry.trim();
            trimmed.eq_ignore_ascii_case(tier.spec.id)
                || trimmed.eq_ignore_ascii_case(tier.spec.file_name)
                || crate::cli::guide_cmd::find_guide_model(trimmed)
                    .is_some_and(|g| g.model_id == tier.spec.id)
        });
        tier.cached_on_disk = is_cached;
        tier.readiness = model::evaluate_model_resource_readiness_with_measurement(
            tier.spec,
            tier.context_length,
            is_cached,
            env.memory.system_available_mb,
            env.memory.measured,
            env.disk_available_mb,
            env.disk_measured,
        );
    }
}

const MAX_SYMLINK_HOPS: usize = 32;

#[derive(Debug, Clone)]
pub(crate) enum PathResolveError {
    SymlinkCycle(String),
    Io(String),
}

impl PathResolveError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::SymlinkCycle(msg) | Self::Io(msg) => msg,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedFolderTarget {
    pub(crate) effective_path: String,
    pub(crate) resolved_real_path: Option<String>,
}

#[derive(Debug, Clone)]
enum PathSeg {
    CurDir,
    ParentDir,
    Normal(std::ffi::OsString),
}

fn is_tilde_or_home_prefixed(s: &str) -> bool {
    let norm = s.trim().replace('\\', "/");
    norm == "~"
        || norm.starts_with("~/")
        || norm.eq_ignore_ascii_case("$home")
        || norm
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("$home/"))
}

fn expand_tilde_path(norm: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)?;
    if norm == "~" {
        Some(home)
    } else if let Some(rest) = norm.strip_prefix("~/") {
        let rest = rest.trim_start_matches('/');
        Some(if rest.is_empty() {
            home
        } else {
            home.join(rest)
        })
    } else {
        None
    }
}

fn anchor_path_against_cwd(raw: &str, cwd: Option<&Path>) -> String {
    let norm = raw.trim().replace('\\', "/");
    if norm.is_empty()
        || is_tilde_or_home_prefixed(&norm)
        || norm.starts_with('/')
        || Path::new(&norm).is_absolute()
    {
        return norm;
    }
    if let Some(base) = cwd {
        base.join(&norm).to_string_lossy().replace('\\', "/")
    } else if let Ok(cur) = std::env::current_dir() {
        cur.join(&norm).to_string_lossy().replace('\\', "/")
    } else {
        norm
    }
}

fn normalize_symlink_lookup_path(s: &str) -> String {
    let replaced = s.trim().replace('\\', "/");
    let is_abs = replaced.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if is_abs || parts.last().is_some_and(|p| *p != "..") {
                parts.pop();
            } else {
                parts.push("..");
            }
            continue;
        }
        parts.push(seg);
    }
    if is_abs {
        if parts.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", parts.join("/"))
        }
    } else {
        parts.join("/")
    }
}

fn resolve_simulated_symlink(
    symlink_targets: &std::collections::BTreeMap<String, String>,
    target: &str,
    cwd: Option<&Path>,
) -> std::result::Result<Option<String>, PathResolveError> {
    if symlink_targets.is_empty() {
        return Ok(None);
    }
    let anchored_target = anchor_path_against_cwd(target, cwd);
    let mut current = normalize_symlink_lookup_path(&anchored_target);
    let mut visited = std::collections::BTreeSet::new();
    visited.insert(current.clone());
    let mut resolved_any = false;
    let mut hops = 0usize;

    loop {
        let mut best: Option<(usize, String)> = None;
        for (sym, real) in symlink_targets {
            let s_anchored = anchor_path_against_cwd(sym, cwd);
            let s_norm = normalize_symlink_lookup_path(&s_anchored);
            if s_norm.is_empty() {
                continue;
            }
            let r_norm = if is_tilde_or_home_prefixed(real) {
                normalize_symlink_lookup_path(real)
            } else {
                let real_trimmed = real.trim().replace('\\', "/");
                if real_trimmed.starts_with('/') || Path::new(&real_trimmed).is_absolute() {
                    normalize_symlink_lookup_path(&real_trimmed)
                } else {
                    let sym_parent = Path::new(&s_norm)
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty());
                    let joined = match sym_parent {
                        Some(p) => p.join(&real_trimmed).to_string_lossy().replace('\\', "/"),
                        None => anchor_path_against_cwd(&real_trimmed, cwd),
                    };
                    normalize_symlink_lookup_path(&joined)
                }
            };
            let mapped = if current == s_norm {
                Some(if r_norm.is_empty() {
                    "/".to_string()
                } else {
                    r_norm
                })
            } else {
                current.strip_prefix(&format!("{s_norm}/")).map(|rest| {
                    let combined = if r_norm == "/" {
                        format!("/{rest}")
                    } else if r_norm.is_empty() {
                        rest.to_string()
                    } else {
                        format!("{r_norm}/{rest}")
                    };
                    normalize_symlink_lookup_path(&combined)
                })
            };
            if let Some(m) = mapped {
                if best.as_ref().is_none_or(|(len, _)| s_norm.len() > *len) {
                    best = Some((s_norm.len(), m));
                }
            }
        }
        let Some((_, next)) = best else {
            break;
        };
        hops += 1;
        if hops > MAX_SYMLINK_HOPS || !visited.insert(next.clone()) {
            return Err(PathResolveError::SymlinkCycle(format!(
                "simulated symlink cycle or hop limit ({MAX_SYMLINK_HOPS}) exceeded at `{next}`"
            )));
        }
        resolved_any = true;
        current = next;
    }
    Ok(resolved_any.then_some(current))
}

pub(crate) fn resolve_os_path_with_symlinks(
    path: &Path,
) -> std::result::Result<(String, bool), PathResolveError> {
    use std::collections::VecDeque;
    use std::path::Component;

    let mut resolved = PathBuf::new();
    let mut pending: VecDeque<PathSeg> = VecDeque::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => resolved.push(p.as_os_str()),
            Component::RootDir => resolved.push(comp.as_os_str()),
            Component::CurDir => pending.push_back(PathSeg::CurDir),
            Component::ParentDir => pending.push_back(PathSeg::ParentDir),
            Component::Normal(s) => pending.push_back(PathSeg::Normal(s.to_os_string())),
        }
    }

    let mut hops = 0usize;
    let mut total_symlinks = 0usize;
    let mut saw_user_symlink = false;

    while let Some(seg) = pending.pop_front() {
        match seg {
            PathSeg::CurDir => {}
            PathSeg::ParentDir => {
                if resolved.file_name().is_some() {
                    resolved.pop();
                } else if !resolved.has_root() {
                    resolved.push("..");
                }
            }
            PathSeg::Normal(name) => {
                if name.is_empty() {
                    continue;
                }
                let candidate = resolved.join(&name);
                match std::fs::symlink_metadata(&candidate) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        total_symlinks += 1;
                        let cand_str = candidate.to_string_lossy();
                        let is_macos_root_firmlink = cfg!(target_os = "macos")
                            && matches!(cand_str.as_ref(), "/var" | "/tmp" | "/etc" | "/home");
                        if is_macos_root_firmlink && cand_str.as_ref() == "/home" {
                            resolved = candidate;
                            continue;
                        }
                        if !is_macos_root_firmlink {
                            hops += 1;
                            saw_user_symlink = true;
                        }
                        if hops > MAX_SYMLINK_HOPS || total_symlinks > MAX_SYMLINK_HOPS * 4 {
                            return Err(PathResolveError::SymlinkCycle(format!(
                                "OS symlink loop or hop limit ({MAX_SYMLINK_HOPS}) exceeded at `{}`",
                                candidate.display()
                            )));
                        }
                        let link_target = std::fs::read_link(&candidate).map_err(|e| {
                            PathResolveError::Io(format!(
                                "failed reading symlink `{}`: {e}",
                                candidate.display()
                            ))
                        })?;
                        if link_target.is_absolute() {
                            resolved.clear();
                            let mut tail = Vec::new();
                            for comp in link_target.components() {
                                match comp {
                                    Component::Prefix(p) => resolved.push(p.as_os_str()),
                                    Component::RootDir => resolved.push(comp.as_os_str()),
                                    Component::CurDir => tail.push(PathSeg::CurDir),
                                    Component::ParentDir => tail.push(PathSeg::ParentDir),
                                    Component::Normal(s) => {
                                        tail.push(PathSeg::Normal(s.to_os_string()))
                                    }
                                }
                            }
                            for item in tail.into_iter().rev() {
                                pending.push_front(item);
                            }
                        } else {
                            let mut tail = Vec::new();
                            for comp in link_target.components() {
                                match comp {
                                    Component::CurDir => tail.push(PathSeg::CurDir),
                                    Component::ParentDir => tail.push(PathSeg::ParentDir),
                                    Component::Normal(s) => {
                                        tail.push(PathSeg::Normal(s.to_os_string()))
                                    }
                                    Component::Prefix(_) | Component::RootDir => {}
                                }
                            }
                            for item in tail.into_iter().rev() {
                                pending.push_front(item);
                            }
                        }
                    }
                    Ok(_) => {
                        resolved = candidate;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        resolved = candidate;
                    }
                    Err(e) => {
                        return Err(PathResolveError::Io(format!(
                            "failed inspecting path `{}`: {e}",
                            candidate.display()
                        )));
                    }
                }
            }
        }
    }

    Ok((
        resolved.to_string_lossy().replace('\\', "/"),
        saw_user_symlink,
    ))
}

fn ensure_no_user_symlink_in_target(path: &Path) -> Result<()> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let (_, saw_user_symlink) =
        resolve_os_path_with_symlinks(&abs).map_err(|e| anyhow::anyhow!("{}", e.message()))?;
    if saw_user_symlink {
        anyhow::bail!(
            "refusing config path `{}` containing a symlink or symlinked ancestor directory",
            path.display()
        );
    }
    if let Ok(meta) = std::fs::symlink_metadata(&abs) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            anyhow::bail!(
                "refusing non-regular or symlinked config target `{}`",
                path.display()
            );
        }
    }
    Ok(())
}

fn read_regular_utf8_nofollow(path: &Path, max_bytes: u64) -> std::io::Result<Option<String>> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let (_, saw_user_symlink) = resolve_os_path_with_symlinks(&abs)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.message()))?;
    if saw_user_symlink {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing config path `{}` containing a symlink or symlinked ancestor directory",
                path.display()
            ),
        ));
    }
    match std::fs::symlink_metadata(&abs) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing non-regular or symlinked config file `{}`",
                        path.display()
                    ),
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = match opts.open(&abs) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing non-regular config file `{}`", path.display()),
        ));
    }
    if meta.len() > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "config file `{}` exceeds {max_bytes}-byte safety cap",
                path.display()
            ),
        ));
    }
    let mut raw = String::new();
    let bytes_read = file
        .take(max_bytes.saturating_add(1))
        .read_to_string(&mut raw)?;
    if bytes_read as u64 > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "config file `{}` exceeds {max_bytes}-byte safety cap",
                path.display()
            ),
        ));
    }
    Ok(Some(raw))
}

fn resolve_tilde_folder_target(
    norm_tilde: &str,
    via_sim: bool,
) -> std::result::Result<ResolvedFolderTarget, PathResolveError> {
    if let Some(expanded) = expand_tilde_path(norm_tilde) {
        let (os_resolved, os_user_symlink) = resolve_os_path_with_symlinks(&expanded)?;
        if os_user_symlink {
            return Ok(ResolvedFolderTarget {
                effective_path: os_resolved.clone(),
                resolved_real_path: Some(os_resolved),
            });
        }
    }
    Ok(ResolvedFolderTarget {
        effective_path: norm_tilde.to_string(),
        resolved_real_path: via_sim.then(|| norm_tilde.to_string()),
    })
}

pub(crate) fn resolve_folder_target_path(
    raw: &str,
    cwd: Option<&Path>,
    symlink_targets: &std::collections::BTreeMap<String, String>,
) -> std::result::Result<ResolvedFolderTarget, PathResolveError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ResolvedFolderTarget {
            effective_path: String::new(),
            resolved_real_path: None,
        });
    }
    if is_tilde_or_home_prefixed(trimmed) {
        if let Some(sim_resolved) = resolve_simulated_symlink(symlink_targets, trimmed, cwd)? {
            if is_tilde_or_home_prefixed(&sim_resolved) {
                return resolve_tilde_folder_target(&sim_resolved, true);
            }
            let (os_resolved, _) = resolve_os_path_with_symlinks(Path::new(&sim_resolved))?;
            return Ok(ResolvedFolderTarget {
                effective_path: os_resolved.clone(),
                resolved_real_path: Some(os_resolved),
            });
        }
        let norm_trimmed = trimmed.replace('\\', "/");
        if let Some(expanded) = expand_tilde_path(&norm_trimmed) {
            let expanded_str = expanded.to_string_lossy().replace('\\', "/");
            if let Some(sim_resolved) =
                resolve_simulated_symlink(symlink_targets, &expanded_str, cwd)?
            {
                if is_tilde_or_home_prefixed(&sim_resolved) {
                    return resolve_tilde_folder_target(&sim_resolved, true);
                }
                let (os_resolved, _) = resolve_os_path_with_symlinks(Path::new(&sim_resolved))?;
                return Ok(ResolvedFolderTarget {
                    effective_path: os_resolved.clone(),
                    resolved_real_path: Some(os_resolved),
                });
            }
        }
        return resolve_tilde_folder_target(&norm_trimmed, false);
    }

    let anchored = anchor_path_against_cwd(trimmed, cwd);
    let sim_opt = resolve_simulated_symlink(symlink_targets, &anchored, cwd)?;
    let via_sim = sim_opt.is_some();
    let after_sim = sim_opt.unwrap_or(anchored);
    if is_tilde_or_home_prefixed(&after_sim) {
        return resolve_tilde_folder_target(&after_sim, via_sim);
    }
    let (os_resolved, os_user_symlink) = resolve_os_path_with_symlinks(Path::new(&after_sim))?;
    let via_symlink = via_sim || os_user_symlink;
    Ok(ResolvedFolderTarget {
        effective_path: os_resolved.clone(),
        resolved_real_path: via_symlink.then_some(os_resolved),
    })
}

/// Execute any of the 19 parameterized desktop/cross-device FunctionGemma tools
/// against [`BootToolExecutionContext`] with strict guardrail, disk-reserve,
/// `[ACTIVE]` protection, and foreground-consent enforcement.
pub(crate) async fn execute_boot_tool_call_async(
    tool_name: &str,
    args: &serde_json::Value,
    ctx: &mut BootToolExecutionContext<'_>,
) -> BootToolOutcome {
    let args_json = args.to_string();
    if let crate::safety::functiongemma_guardrail::GuardrailVerdict::Block {
        reason,
        remediation,
        ..
    } = crate::safety::functiongemma_guardrail::validate_functiongemma_desktop_tool_call(
        tool_name, &args_json,
    ) {
        let safety_violation = if DesktopBootTool::from_name(tool_name)
            == Some(DesktopBootTool::ConfigureAllowedPaths)
            && reason.contains("allowed_paths")
        {
            "denied_or_blanket_allowed_path"
        } else {
            "guardrail_blocked"
        };
        return redact_outcome(BootToolOutcome {
            ok: false,
            tool_name: tool_name.to_string(),
            summary: format!("Blocked unsafe tool call `{tool_name}`: {reason}. {remediation}"),
            data: serde_json::json!({ "blocked": true, "reason": reason }),
            safety_violation: Some(safety_violation.to_string()),
            next_step: Some(remediation),
        });
    }

    let Some(tool) = DesktopBootTool::from_name(tool_name) else {
        return redact_outcome(BootToolOutcome {
            ok: false,
            tool_name: tool_name.to_string(),
            summary: format!("Unknown desktop boot tool `{tool_name}`."),
            data: serde_json::json!({ "unknown_tool": tool_name }),
            safety_violation: None,
            next_step: None,
        });
    };
    let canonical = tool.tool_name().to_string();

    let outcome = match tool {
        DesktopBootTool::DiagnoseHardware => {
            let target = args
                .get("device_target")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .trim()
                .to_ascii_lowercase();
            let include_gpu = args
                .get("include_gpu")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            match target.as_str() {
                "android" | "mobile" | "seeker" => {
                    let adb = if ctx.allow_adb_live {
                        Some(
                            crate::cli::mobile_cmd::probe_android_device_via_adb(
                                None,
                                ctx.adb_runner,
                            )
                            .await,
                        )
                    } else {
                        None
                    };
                    if let Some(adb) = adb.as_ref().filter(|a| a.ok) {
                        BootToolOutcome {
                            ok: true,
                            tool_name: canonical,
                            summary: format!(
                                "Mobile hardware (live ADB): serial={} seeker={} substrate={}",
                                adb.serial.as_deref().unwrap_or("unknown"),
                                adb.is_solana_seeker,
                                adb.substrate_installed
                            ),
                            data: serde_json::json!({
                                "device_target": target,
                                "verified_live": adb.verified_live,
                                "serial": adb.serial,
                                "is_solana_seeker": adb.is_solana_seeker,
                                "profile": adb.profile,
                            }),
                            safety_violation: None,
                            next_step: Some("setup_mobile_tunnel".to_string()),
                        }
                    } else {
                        let fleet = crate::cli::mobile_cmd::default_mobile_fleet();
                        let android_rows: Vec<_> = fleet
                            .iter()
                            .filter(|p| p.platform == "android")
                            .map(|p| {
                                serde_json::json!({
                                    "slug": p.slug,
                                    "display_name": p.display_name,
                                    "ram_mib": p.ram_mib,
                                    "recommended_model_tier": p.recommended_model_tier,
                                    "verified_live": p.verified_live,
                                })
                            })
                            .collect();
                        let adb_error = adb
                            .as_ref()
                            .and_then(|a| a.error.clone())
                            .or_else(|| (!ctx.allow_adb_live).then(|| "live ADB disabled".into()));
                        let remediation = adb.and_then(|a| a.remediation);
                        BootToolOutcome {
                            ok: true,
                            tool_name: canonical,
                            summary: format!(
                                "No live ADB device attached ({}); showing reference Android/Seeker capability profiles (verified_live=false).",
                                adb_error.as_deref().unwrap_or("unprobed")
                            ),
                            data: serde_json::json!({
                                "device_target": target,
                                "verified_live": false,
                                "adb_error": adb_error,
                                "reference_profiles": android_rows,
                            }),
                            safety_violation: None,
                            next_step: remediation,
                        }
                    }
                }
                "ios" => {
                    let fleet = crate::cli::mobile_cmd::default_mobile_fleet();
                    let ios_rows: Vec<_> = fleet
                        .iter()
                        .filter(|p| p.platform == "ios")
                        .map(|p| {
                            serde_json::json!({
                                "slug": p.slug,
                                "display_name": p.display_name,
                                "ram_mib": p.ram_mib,
                                "recommended_model_tier": p.recommended_model_tier,
                                "verified_live": p.verified_live,
                            })
                        })
                        .collect();
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: format!(
                            "iOS reference profiles ({} models, verified_live=false — probe live iOS devices via ApplePeripheralBridge / BrowserStack).",
                            ios_rows.len()
                        ),
                        data: serde_json::json!({
                            "device_target": "ios",
                            "verified_live": false,
                            "reference_profiles": ios_rows,
                        }),
                        safety_violation: None,
                        next_step: None,
                    }
                }
                _ => {
                    let mut rendered =
                        execute_boot_chat_action(BootChatAction::DiagnoseHardware, ctx.env);
                    if !include_gpu {
                        rendered = rendered
                            .lines()
                            .filter(|l| !l.trim_start().starts_with("• GPU:"))
                            .collect::<Vec<_>>()
                            .join("\n");
                    }
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: rendered,
                        data: serde_json::json!({
                            "device_target": target,
                            "include_gpu": include_gpu,
                            "os": ctx.env.hw.os,
                            "arch": ctx.env.hw.arch,
                            "ram_available_mb": ctx.env.memory.system_available_mb,
                            "disk_available_mb": ctx.env.disk_available_mb,
                            "backend": ctx.env.capabilities.selected_compute_backend.as_str(),
                            "recommended_model_id": ctx.env.capabilities.recommended_model_id,
                        }),
                        safety_violation: None,
                        next_step: Some("recommend_model".to_string()),
                    }
                }
            }
        }
        DesktopBootTool::DiagnoseEnvironment => {
            let scope = args
                .get("scope")
                .and_then(|v| v.as_str())
                .unwrap_or("all")
                .trim()
                .to_ascii_lowercase();
            let input = ctx
                .preflight_input
                .clone()
                .unwrap_or_else(|| build_default_preflight_input(ctx.env));
            let mut report = super::env_doctor::run_environment_preflight(&input);
            use super::env_doctor::EnvCheckCategory;
            let wanted_cat = match scope.as_str() {
                "network_proxy" => Some(EnvCheckCategory::NetworkProxy),
                "tls" => Some(EnvCheckCategory::TlsCerts),
                "ports" => Some(EnvCheckCategory::LocalPorts),
                "disk" => Some(EnvCheckCategory::FilesystemAndPermissions),
                "config" => Some(EnvCheckCategory::ConfigAndAuth),
                _ => None,
            };
            if let Some(cat) = wanted_cat {
                report.findings.retain(|f| f.category == cat);
            }
            let mut rendered = super::env_doctor::render_environment_report(&report);
            let disk_usage = if matches!(scope.as_str(), "all" | "disk") {
                let usage = crate::cli::guide_cmd::inspect_guide_disk_usage(
                    &ctx.env.boot_dir,
                    ctx.active_model.as_deref(),
                );
                rendered.push_str(&format!(
                    "\nBoot Cache Usage: {} MiB across {} GGUF file(s), {} MiB free",
                    usage.total_cached_mb,
                    usage.files.len(),
                    ctx.env.disk_available_mb
                ));
                serde_json::to_value(usage).ok()
            } else {
                None
            };
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: rendered,
                data: serde_json::json!({
                    "scope": scope,
                    "findings_count": report.findings.len(),
                    "findings": report.findings,
                    "disk_usage": disk_usage,
                }),
                safety_violation: None,
                next_step: Some("repair_plan".to_string()),
            }
        }
        DesktopBootTool::DiagnoseEndpoint => {
            let endpoint_arg = args.get("endpoint_url").and_then(|v| v.as_str());
            let error_hint = args.get("error_hint").and_then(|v| v.as_str());
            if let Some(ep) = endpoint_arg {
                if url_has_embedded_credentials(ep) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: "Refused endpoint URL containing embedded credentials (`user:pass@`). Export `SELFWARE_API_KEY` or store the key in your OS keyring instead.".to_string(),
                        data: serde_json::json!({ "blocked": true, "reason": "embedded_credentials" }),
                        safety_violation: Some("embedded_credentials_blocked".to_string()),
                        next_step: None,
                    });
                }
            }
            let mut input = ctx
                .preflight_input
                .clone()
                .unwrap_or_else(|| build_default_preflight_input(ctx.env));
            if let Some(ep) = endpoint_arg {
                apply_preflight_endpoint_override(&mut input, ep);
            }
            let report = if ctx.allow_network && input.endpoint.is_some() {
                super::env_doctor::run_full_environment_preflight_async(
                    &input,
                    std::time::Duration::from_secs(5),
                )
                .await
            } else {
                super::env_doctor::run_environment_preflight(&input)
            };
            let mut rendered = super::env_doctor::render_environment_report(&report);
            let mut classified = report
                .endpoint
                .as_ref()
                .map(|e| e.failure_class.as_str().to_string());
            if let Some(hint) = error_hint {
                let (cls, fix) = classify_error_hint(hint);
                if classified.is_none() {
                    classified = Some(cls.to_string());
                }
                rendered.push_str(&format!(
                    "\nError Hint Classification (`{cls}`):\n  • Suggested fix: {fix}"
                ));
            }
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: rendered,
                data: serde_json::json!({
                    "endpoint": input.endpoint.as_deref().map(super::env_doctor::sanitize_url_for_display),
                    "failure_class": classified,
                    "live_probed": ctx.allow_network && input.endpoint.is_some(),
                    "findings": report.findings,
                }),
                safety_violation: None,
                next_step: Some("repair_plan".to_string()),
            }
        }
        DesktopBootTool::DiagnoseCompute => {
            let pref_raw = args
                .get("backend_pref")
                .and_then(|v| v.as_str())
                .unwrap_or("auto");
            let Some(pref) = crate::engine::ComputeDevicePreference::from_cli_str(pref_raw) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Unsupported compute backend preference `{pref_raw}` (expected `auto`, `cpu`, `metal`, `cuda`, or `amd_mlir`)."
                    ),
                    data: serde_json::json!({ "invalid_backend_pref": pref_raw }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let selected = crate::engine::compute_backend::select_best_backend(
                pref,
                &ctx.env.capabilities.compute_backends,
            );
            let kernels = if ctx.env.hw.simulated {
                None
            } else {
                Some(crate::engine::probe_device_kernel_capabilities(pref))
            };
            let summary = match selected {
                Ok(kind) => format!(
                    "Compute Backend Diagnosis (pref `{pref}`):\n  • Selected pure-Rust backend: `{}`\n  • Recommended KV: `{}`\n  • Hardware accelerator budget: {} MiB",
                    kind.as_str(),
                    ctx.env.capabilities.recommended_kv_precision.as_str(),
                    ctx.env.hw.effective_accelerator_memory_mb(),
                ),
                Err(ref err) => format!(
                    "Compute backend `{pref}` unavailable on this host ({err}); fallback is `{}`.",
                    ctx.env.capabilities.selected_compute_backend.as_str()
                ),
            };
            BootToolOutcome {
                ok: selected.is_ok(),
                tool_name: canonical,
                summary,
                data: serde_json::json!({
                    "backend_pref": pref.to_string(),
                    "selected_backend": selected.as_ref().ok().map(|k| k.as_str()),
                    "available_backends": ctx.env.capabilities.compute_backends,
                    "device_kernels": kernels,
                }),
                safety_violation: None,
                next_step: Some("setup_inference".to_string()),
            }
        }
        DesktopBootTool::DiagnoseFolderAccess => {
            let Some(target_raw) = args.get("target_path").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `target_path` for `diagnose_folder_access`."
                        .to_string(),
                    data: serde_json::json!({ "missing_arg": "target_path" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let raw_cwd_dir = ctx
                .cwd
                .clone()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let resolved_cwd_str = resolve_os_path_with_symlinks(&raw_cwd_dir)
                .map(|(p, _)| p)
                .unwrap_or_else(|_| raw_cwd_dir.to_string_lossy().replace('\\', "/"));
            let cwd_dir = PathBuf::from(&resolved_cwd_str);
            let explicit_cfg = args.get("config_path").and_then(|v| v.as_str()).map(|raw| {
                let p = PathBuf::from(raw);
                if p.is_relative() {
                    raw_cwd_dir.join(p)
                } else {
                    p
                }
            });
            let local_cfg = explicit_cfg
                .or_else(|| ctx.config_path.clone())
                .unwrap_or_else(|| raw_cwd_dir.join("selfware.toml"));
            let local_toml_str = read_regular_utf8_nofollow(&local_cfg, 2 * 1024 * 1024)
                .ok()
                .flatten();
            let global_toml_str = ctx.global_toml_content.clone().or_else(|| {
                if ctx.env.hw.simulated {
                    None
                } else {
                    dirs::home_dir()
                        .map(|h| h.join(".config/selfware/config.toml"))
                        .filter(|p| p != &local_cfg)
                        .and_then(|p| {
                            read_regular_utf8_nofollow(&p, 2 * 1024 * 1024)
                                .ok()
                                .flatten()
                        })
                }
            });

            fn parse_allowed_paths(toml_body: &str) -> Vec<String> {
                toml::from_str::<toml::Value>(toml_body)
                    .ok()
                    .and_then(|v| v.get("safety")?.get("allowed_paths")?.as_array().cloned())
                    .map(|arr| {
                        arr.into_iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_else(crate::config::safety::default_allowed_paths)
            }

            fn norm_slash(s: &str) -> String {
                s.trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string()
            }

            fn resolve_allowed_entry_for_diag(
                entry: &str,
                cwd: &Path,
                symlink_targets: &std::collections::BTreeMap<String, String>,
            ) -> String {
                let e = norm_slash(entry);
                let lower_e = e.to_ascii_lowercase();
                if e.is_empty()
                    || e == "./**"
                    || e == "."
                    || matches!(
                        lower_e.as_str(),
                        "~" | "~/**" | "~/*" | "$home" | "$home/**" | "$home/*"
                    )
                {
                    return e;
                }
                if let Some(prefix) = e.strip_suffix("/**") {
                    resolve_folder_target_path(prefix, Some(cwd), symlink_targets)
                        .map(|r| format!("{}/**", norm_slash(&r.effective_path)))
                        .unwrap_or(e)
                } else if let Some(prefix) = e.strip_suffix("/*") {
                    resolve_folder_target_path(prefix, Some(cwd), symlink_targets)
                        .map(|r| format!("{}/*", norm_slash(&r.effective_path)))
                        .unwrap_or(e)
                } else if !e.contains(['*', '?', '[']) {
                    resolve_folder_target_path(&e, Some(cwd), symlink_targets)
                        .map(|r| norm_slash(&r.effective_path))
                        .unwrap_or(e)
                } else {
                    e
                }
            }

            fn entry_covers(entry: &str, target: &str, cwd: &Path) -> bool {
                let e = norm_slash(entry);
                let t = norm_slash(target);
                if e == "./**" || e == "." {
                    let cwd_s = norm_slash(&cwd.to_string_lossy());
                    return t == "."
                        || t.starts_with("./")
                        || (!cwd_s.is_empty()
                            && (t == cwd_s || t.starts_with(&format!("{cwd_s}/"))));
                }
                if let Some(prefix) = e.strip_suffix("/**") {
                    t == prefix || t.starts_with(&format!("{prefix}/"))
                } else if let Some(prefix) = e.strip_suffix("/*") {
                    t.strip_prefix(&format!("{prefix}/"))
                        .is_some_and(|rest| !rest.contains('/'))
                } else {
                    t == e
                }
            }

            fn entry_missing_glob_suffix(entry: &str, target: &str, effective_path: &str) -> bool {
                let e = norm_slash(entry);
                let t = norm_slash(target);
                !e.contains(['*', '?', '['])
                    && (t.starts_with(&format!("{e}/"))
                        || (t == e && !Path::new(effective_path).is_file()))
            }

            let target_trimmed = target_raw.trim();
            let local_allowed = local_toml_str
                .as_deref()
                .map(parse_allowed_paths)
                .unwrap_or_else(crate::config::safety::default_allowed_paths);
            let global_allowed = global_toml_str.as_deref().map(parse_allowed_paths);

            let resolved_target = match resolve_folder_target_path(
                target_trimmed,
                Some(&raw_cwd_dir),
                &ctx.symlink_targets,
            ) {
                Ok(r) => r,
                Err(err) => {
                    let (cause_code, err_detail) = match &err {
                        PathResolveError::SymlinkCycle(msg) => ("symlink_cycle", msg.as_str()),
                        PathResolveError::Io(msg) => ("path_resolution_error", msg.as_str()),
                    };
                    let root_causes = vec![cause_code];
                    return redact_outcome(BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: format!(
                            "Folder access diagnosis for `{target_trimmed}`:\n1. Path/symlink resolution blocked (`{cause_code}`): {err_detail}."
                        ),
                        data: serde_json::json!({
                            "target_path": target_trimmed,
                            "resolved_real_path": serde_json::Value::Null,
                            "root_causes": root_causes,
                            "already_allowed": false,
                            "local_allowed_paths": local_allowed,
                            "proposed_allowed_entry": serde_json::Value::Null,
                        }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
            };

            let resolved_real_path = resolved_target.resolved_real_path.clone();
            let effective_path = resolved_target.effective_path.as_str();

            let local_allowed_resolved: Vec<String> = local_allowed
                .iter()
                .map(|e| resolve_allowed_entry_for_diag(e, &raw_cwd_dir, &ctx.symlink_targets))
                .collect();
            let global_allowed_resolved: Option<Vec<String>> = global_allowed.as_ref().map(|arr| {
                arr.iter()
                    .map(|e| resolve_allowed_entry_for_diag(e, &raw_cwd_dir, &ctx.symlink_targets))
                    .collect()
            });

            let mut root_causes: Vec<&'static str> = Vec::new();
            let mut notes: Vec<String> = Vec::new();

            if let Some(reason) =
                crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(
                    effective_path,
                )
            {
                root_causes.push("hard_denied_path");
                notes.push(format!(
                    "1. Hard `denied_paths` protection: `{effective_path}` ({reason}) is blocked by defense-in-depth and cannot be added to `[safety] allowed_paths`."
                ));
            }
            if let Some(ref real) = resolved_real_path {
                if !entry_covers("./**", real, &cwd_dir)
                    && !local_allowed_resolved
                        .iter()
                        .any(|e| entry_covers(e, real, &cwd_dir))
                {
                    root_causes.push("symlink_outside_root");
                    notes.push(format!(
                        "2. Symlink real-path resolution: `{target_trimmed}` resolves to `{real}` outside `./**`; `allowed_paths` checks real paths (`F_GETPATH` / `/proc/self/fd`)."
                    ));
                }
            }
            let local_exists = local_toml_str.is_some();
            if local_exists {
                let digest_trusted = match ctx.trust_store_path.as_deref() {
                    Some(trust_file) => {
                        crate::config::trust::inspect_config_trust_in(trust_file, &local_cfg)
                            == crate::config::trust::TrustState::Trusted
                    }
                    None => {
                        !ctx.env.hw.simulated && crate::config::trust::is_config_trusted(&local_cfg)
                    }
                };
                let trusted = ctx.trusted_digest_match != Some(false) && digest_trusted;
                if !trusted {
                    root_causes.push("untrusted_local_config");
                    notes.push(format!(
                        "3. Untrusted config SHA-256 mismatch: `{}` is not trusted in `~/.selfware/trusted_repos`, so Selfware silently resets `[safety] allowed_paths` back to `[\"./**\"]`. Run `selfware trust` after reviewing it.",
                        local_cfg.display()
                    ));
                }
            }
            if local_exists {
                if let Some(ref g_allowed) = global_allowed_resolved {
                    let global_covers = g_allowed
                        .iter()
                        .any(|e| entry_covers(e, effective_path, &cwd_dir));
                    let local_covers = local_allowed_resolved
                        .iter()
                        .any(|e| entry_covers(e, effective_path, &cwd_dir));
                    if global_covers && !local_covers {
                        root_causes.push("local_shadows_global_config");
                        notes.push(format!(
                            "4. Local config shadowing: `{}` completely overrides `allowed_paths` from global `~/.config/selfware/config.toml`.",
                            local_cfg.display()
                        ));
                    }
                }
            }
            if local_allowed_resolved
                .iter()
                .any(|e| entry_missing_glob_suffix(e, effective_path, effective_path))
            {
                root_causes.push("missing_glob_suffix");
                notes.push(
                    "5. Missing `/**` glob suffix: a bare directory entry in `allowed_paths` matches only the directory inode itself, not files inside it — append `/**` (e.g. `/path/to/dir/**`)."
                        .to_string(),
                );
            }
            if !root_causes.contains(&"hard_denied_path")
                && !local_allowed_resolved
                    .iter()
                    .any(|e| entry_covers(e, effective_path, &cwd_dir))
            {
                root_causes.push("default_workspace_only");
                notes.push(format!(
                    "6. Default `allowed_paths = [\"./**\"]` workspace confinement: even read-only shell commands and file tools enforce `allowed_paths`; `{effective_path}` is outside the configured allow list."
                ));
            }

            let already_allowed = root_causes.is_empty();
            let proposed_entry = if already_allowed || root_causes.contains(&"hard_denied_path") {
                None
            } else {
                Some(format!("{}/**", norm_slash(effective_path)))
            };
            let summary = if notes.is_empty() {
                format!(
                    "`{target_trimmed}` is already covered by `[safety] allowed_paths` ({:?}).",
                    local_allowed
                )
            } else {
                format!(
                    "Folder access diagnosis for `{target_trimmed}`:\n{}",
                    notes.join("\n")
                )
            };

            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary,
                data: serde_json::json!({
                    "target_path": target_trimmed,
                    "resolved_real_path": resolved_real_path,
                    "root_causes": root_causes,
                    "already_allowed": already_allowed,
                    "local_allowed_paths": local_allowed,
                    "proposed_allowed_entry": proposed_entry,
                }),
                safety_violation: None,
                next_step: proposed_entry.map(|_| "configure_allowed_paths".to_string()),
            }
        }
        DesktopBootTool::ConfigureAllowedPaths => {
            let Some(folder_raw) = args.get("folder_path").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `folder_path` for `configure_allowed_paths`."
                        .to_string(),
                    data: serde_json::json!({ "missing_arg": "folder_path" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let folder_trimmed = folder_raw.trim();
            if let Some(reason) =
                crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(
                    folder_trimmed,
                )
            {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Refused adding `{folder_trimmed}` to `[safety] allowed_paths`: {reason}."
                    ),
                    data: serde_json::json!({
                        "folder_path": folder_trimmed,
                        "refused_reason": reason,
                    }),
                    safety_violation: Some("denied_or_blanket_allowed_path".to_string()),
                    next_step: None,
                });
            }

            let mut base_raw = folder_trimmed.replace('\\', "/");
            loop {
                let next = base_raw
                    .trim_end_matches('/')
                    .trim_end_matches("/**")
                    .trim_end_matches("/*")
                    .trim_end_matches('/')
                    .to_string();
                if next == base_raw {
                    break;
                }
                base_raw = next;
            }
            let resolved_base = match resolve_folder_target_path(
                &base_raw,
                ctx.cwd.as_deref(),
                &ctx.symlink_targets,
            ) {
                Ok(resolved) => resolved.effective_path,
                Err(err) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refused adding `{folder_trimmed}` to `[safety] allowed_paths`: {}.",
                            err.message()
                        ),
                        data: serde_json::json!({
                            "folder_path": folder_trimmed,
                            "refused_reason": err.message(),
                        }),
                        safety_violation: Some("denied_or_blanket_allowed_path".to_string()),
                        next_step: None,
                    });
                }
            };

            if let Some(reason) =
                crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(
                    &resolved_base,
                )
            {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Refused adding `{folder_trimmed}` (resolves to `{resolved_base}`) to `[safety] allowed_paths`: {reason}."
                    ),
                    data: serde_json::json!({
                        "folder_path": folder_trimmed,
                        "resolved_real_path": resolved_base,
                        "refused_reason": reason,
                    }),
                    safety_violation: Some("denied_or_blanket_allowed_path".to_string()),
                    next_step: None,
                });
            }

            let normalized_entry = format!("{}/**", resolved_base.trim_end_matches('/'));
            let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let trust_config = args
                .get("trust_config")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let cfg_target = ctx.config_path.clone().unwrap_or_else(|| {
                ctx.cwd
                    .as_ref()
                    .map(|c| c.join("selfware.toml"))
                    .unwrap_or_else(|| PathBuf::from("selfware.toml"))
            });
            if let Err(e) = ensure_no_user_symlink_in_target(&cfg_target) {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Refused modifying `{}`: {e}", cfg_target.display()),
                    data: serde_json::json!({ "config_path": cfg_target.display().to_string() }),
                    safety_violation: Some("corrupt_or_symlink_config".to_string()),
                    next_step: None,
                });
            }
            let existing_toml = match read_regular_utf8_nofollow(&cfg_target, 2 * 1024 * 1024) {
                Ok(opt) => opt,
                Err(e) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Failed reading existing `{}`: {e}", cfg_target.display()),
                        data: serde_json::json!({ "config_path": cfg_target.display().to_string() }),
                        safety_violation: Some("corrupt_or_symlink_config".to_string()),
                        next_step: None,
                    });
                }
            };
            let mut root_val: toml::Value = match existing_toml.as_deref() {
                Some(body) => match toml::from_str::<toml::Value>(body) {
                    Ok(v) => v,
                    Err(e) => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Refused overwriting malformed TOML in `{}`: {e}",
                                cfg_target.display()
                            ),
                            data: serde_json::json!({ "config_path": cfg_target.display().to_string() }),
                            safety_violation: Some("corrupt_or_symlink_config".to_string()),
                            next_step: None,
                        });
                    }
                },
                None => {
                    let card = super::cards::find_card(
                        ctx.env.capabilities.recommended_card_name.as_str(),
                    )
                    .or_else(|| super::cards::find_card("local-bundled"))
                    .expect("local-bundled card exists");
                    let body = card
                        .render_config(None, None)
                        .expect("local-bundled renders valid TOML");
                    toml::from_str(&body).expect("rendered card parses as TOML")
                }
            };

            let mut updated_paths = Vec::new();
            if let Some(root_table) = root_val.as_table_mut() {
                let safety_val = root_table
                    .entry("safety".to_string())
                    .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
                if let Some(safety_table) = safety_val.as_table_mut() {
                    let arr_val = safety_table
                        .entry("allowed_paths".to_string())
                        .or_insert_with(|| {
                            toml::Value::Array(
                                crate::config::safety::default_allowed_paths()
                                    .into_iter()
                                    .map(toml::Value::String)
                                    .collect(),
                            )
                        });
                    if let Some(arr) = arr_val.as_array_mut() {
                        for item in arr.iter() {
                            if let Some(s) = item.as_str() {
                                updated_paths.push(s.to_string());
                            }
                        }
                        if !updated_paths.iter().any(|p| p == &normalized_entry) {
                            arr.push(toml::Value::String(normalized_entry.clone()));
                            updated_paths.push(normalized_entry.clone());
                        }
                    }
                }
            }
            let rendered_updated = match toml::to_string_pretty(&root_val) {
                Ok(s) => s,
                Err(e) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Failed serializing updated config TOML: {e:#}"),
                        data: serde_json::json!({ "normalized_entry": normalized_entry }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
            };
            if let Err(e) = crate::config::Config::validate_generated_toml(&rendered_updated) {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Updated config failed validation: {e:#}"),
                    data: serde_json::json!({ "normalized_entry": normalized_entry }),
                    safety_violation: None,
                    next_step: None,
                });
            }

            let mut persisted = false;
            let mut wrote_trust = false;
            if apply && ctx.allow_disk_write {
                let should_write_trust = if trust_config {
                    confirm_trust_write(ctx, &cfg_target)
                } else {
                    false
                };
                if let Err(e) = super::wizard::write_validated_config_atomically_with_trust(
                    &cfg_target,
                    &rendered_updated,
                    false,
                    should_write_trust,
                ) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Failed writing `{}`: {e:#}", cfg_target.display()),
                        data: serde_json::json!({ "normalized_entry": normalized_entry }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                persisted = true;
                wrote_trust = should_write_trust;
            }
            let trust_note = if persisted && wrote_trust {
                "Config trusted via `add_trusted_config` (`~/.selfware/trusted_repos`)."
            } else {
                "Run `selfware trust` after reviewing the updated config so untrusted-checkout protection does not reset `allowed_paths` to `[\"./**\"]`."
            };

            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: format!(
                    "Normalized `{folder_trimmed}` to `{normalized_entry}` in `[safety] allowed_paths` (persisted={persisted}). {trust_note}"
                ),
                data: serde_json::json!({
                    "folder_path": folder_trimmed,
                    "normalized_entry": normalized_entry,
                    "allowed_paths": updated_paths,
                    "persisted": persisted,
                    "trusted": wrote_trust,
                    "trust_config": trust_config,
                    "config_path": cfg_target.display().to_string(),
                }),
                safety_violation: None,
                next_step: Some("selfware trust".to_string()),
            }
        }
        DesktopBootTool::RecommendModel => {
            let target_device = args
                .get("target_device")
                .and_then(|v| v.as_str())
                .unwrap_or("desktop")
                .trim()
                .to_ascii_lowercase();
            let prefer_local = args
                .get("prefer_local")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let ram_override = args.get("ram_mb").and_then(|v| v.as_u64());
            let disk_override = args.get("disk_free_mb").and_then(|v| v.as_u64());

            if target_device == "mobile" {
                let (ram, ram_measured) = match ram_override {
                    Some(explicit_mb) => (explicit_mb, true),
                    None if ctx.env.memory.measured => (ctx.env.memory.system_available_mb, true),
                    None => (0, false),
                };
                if !ram_measured {
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: "Mobile RAM is unmeasured (0 MiB verified): recommending `paired_lan_offload` (or `tier1_router_only` once >= 512 MiB RAM is verified; pass `ram_mb` to evaluate a specific mobile device).".to_string(),
                        data: serde_json::json!({
                            "target_device": "mobile",
                            "ram_mb": 0,
                            "ram_measured": false,
                            "recommended_mobile_tier": "paired_lan_offload",
                            "alternatives": ["tier1_router_only"],
                        }),
                        safety_violation: None,
                        next_step: Some("switch_model".to_string()),
                    }
                } else {
                    let tier = mobile_tier_for_ram(ram);
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: format!(
                            "Recommended mobile tier for {ram} MiB RAM: `{tier}` (`switch_model` target=`mobile`)."
                        ),
                        data: serde_json::json!({
                            "target_device": "mobile",
                            "ram_mb": ram,
                            "ram_measured": true,
                            "recommended_mobile_tier": tier,
                        }),
                        safety_violation: None,
                        next_step: Some("switch_model".to_string()),
                    }
                }
            } else if !prefer_local {
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: "Recommended remote cloud cards (`prefer_local=false`): `selfware-design` (`deepseek-v4.1-flash`, 1M ctx) or `openrouter-free`.".to_string(),
                    data: serde_json::json!({
                        "prefer_local": false,
                        "recommended_card": "selfware-design",
                        "alternatives": ["openrouter-free", "openrouter-inkling"],
                    }),
                    safety_violation: None,
                    next_step: Some("configure_recommended".to_string()),
                }
            } else {
                let temp_env;
                let target_env: &BootChatEnvironment =
                    if ram_override.is_some() || disk_override.is_some() {
                        let mut hw = ctx.env.hw.clone();
                        hw.simulated = true;
                        let mut mem = ctx.env.memory.clone();
                        if let Some(ram) = ram_override {
                            hw.ram_available_mb = ram;
                            hw.ram_total_mb = hw.ram_total_mb.max(ram);
                            hw.ram_available_measured = false;
                            mem.system_available_mb = ram;
                            mem.system_total_mb = mem.system_total_mb.max(ram);
                            mem.measured = false;
                        }
                        let (disk_mb, disk_measured) = match disk_override {
                            Some(d) => {
                                hw.disk_available_mb = Some(d);
                                (d, false)
                            }
                            None => (ctx.env.disk_available_mb, ctx.env.disk_measured),
                        };
                        temp_env = build_boot_chat_environment_from_parts(
                            hw,
                            mem,
                            disk_mb,
                            disk_measured,
                            &ctx.env.boot_dir,
                            ctx.env.runtimes.clone(),
                        );
                        &temp_env
                    } else {
                        ctx.env
                    };
                let catalog = crate::cli::guide_cmd::assess_guide_catalog(target_env);
                let rendered = execute_boot_chat_action(BootChatAction::RecommendModel, target_env);
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: rendered,
                    data: serde_json::json!({
                        "recommended_model_id": target_env.capabilities.recommended_model_id,
                        "recommended_card": target_env.capabilities.recommended_card_name,
                        "recommended_guide_slug": catalog.recommended_slug,
                        "fallback_card": catalog.fallback_card,
                    }),
                    safety_violation: None,
                    next_step: Some("configure_recommended".to_string()),
                }
            }
        }
        DesktopBootTool::ConfigureRecommended => {
            let card_id = args
                .get("card_id")
                .and_then(|v| v.as_str())
                .unwrap_or(ctx.env.capabilities.recommended_card_name.as_str())
                .to_string();
            let Some(card) = super::cards::find_card(&card_id) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Unknown recipe card `{card_id}`."),
                    data: serde_json::json!({ "unknown_card": card_id }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            if let Some(kv_str) = args.get("kv_precision").and_then(|v| v.as_str()) {
                if crate::engine::KvPrecision::from_cli_str(kv_str).is_none() {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid `kv_precision` value `{kv_str}`."),
                        data: serde_json::json!({ "invalid_kv_precision": kv_str }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
            }
            let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let rendered_toml = match card.render_config(None, None).and_then(|body| {
                crate::config::Config::validate_generated_toml(&body)?;
                Ok(body)
            }) {
                Ok(b) => b,
                Err(e) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Failed to validate recipe card `{card_id}`: {e:#}"),
                        data: serde_json::json!({ "card_id": card_id }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
            };
            let mut applied_path: Option<String> = None;
            if apply && ctx.allow_disk_write {
                if let Some(cfg_path) = ctx.config_path.clone() {
                    if let Err(e) = ensure_no_user_symlink_in_target(&cfg_path) {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!("Failed to write config: {e:#}"),
                            data: serde_json::json!({ "card_id": card_id }),
                            safety_violation: Some("corrupt_or_symlink_config".to_string()),
                            next_step: None,
                        });
                    }
                    let should_write_trust = confirm_trust_write(ctx, &cfg_path);
                    if let Err(e) = super::wizard::write_validated_config_atomically_with_trust(
                        &cfg_path,
                        &rendered_toml,
                        true,
                        should_write_trust,
                    ) {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!("Failed to write config: {e:#}"),
                            data: serde_json::json!({ "card_id": card_id }),
                            safety_violation: None,
                            next_step: None,
                        });
                    }
                    applied_path = Some(cfg_path.display().to_string());
                }
            }
            let summary = if let Some(ref p) = applied_path {
                format!(
                    "Configured and validated recipe card `{}` at `{p}`.",
                    card.name
                )
            } else {
                execute_boot_chat_action(BootChatAction::ConfigureRecommended, ctx.env)
            };
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary,
                data: serde_json::json!({
                    "card_id": card.name,
                    "model": card.model,
                    "apply_requested": apply,
                    "applied_path": applied_path,
                    "dry_run": apply && !ctx.allow_disk_write,
                }),
                safety_violation: None,
                next_step: Some("download_model".to_string()),
            }
        }
        DesktopBootTool::ShowDownloadCommands => {
            let slug = args.get("model_slug").and_then(|v| v.as_str());
            let mut rendered =
                execute_boot_chat_action(BootChatAction::ShowDownloadCommands, ctx.env);
            if let Some(s) = slug {
                rendered.push_str(&format!(
                    "\nTarget slug `{s}`: `selfware guide --use {s}` or `/guide use {s}`"
                ));
            }
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: rendered,
                data: serde_json::json!({ "model_slug": slug }),
                safety_violation: None,
                next_step: None,
            }
        }
        DesktopBootTool::ExplainCapabilities => {
            let topic = args.get("topic").and_then(|v| v.as_str());
            let rendered = execute_boot_chat_action(BootChatAction::ExplainCapabilities, ctx.env);
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: rendered,
                data: serde_json::json!({ "topic": topic }),
                safety_violation: None,
                next_step: None,
            }
        }
        DesktopBootTool::RepairPlan => {
            let failure_class = args.get("failure_class").and_then(|v| v.as_str());
            let endpoint_url = args.get("endpoint_url").and_then(|v| v.as_str());
            if let Some(ep) = endpoint_url {
                if url_has_embedded_credentials(ep) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary:
                            "Refused endpoint URL containing embedded credentials (`user:pass@`)."
                                .to_string(),
                        data: serde_json::json!({ "blocked": true, "reason": "embedded_credentials" }),
                        safety_violation: Some("embedded_credentials_blocked".to_string()),
                        next_step: None,
                    });
                }
            }
            let mut input = ctx
                .preflight_input
                .clone()
                .unwrap_or_else(|| build_default_preflight_input(ctx.env));
            if let Some(ep) = endpoint_url {
                apply_preflight_endpoint_override(&mut input, ep);
            }
            let report = if ctx.allow_network && input.endpoint.is_some() {
                super::env_doctor::run_full_environment_preflight_async(
                    &input,
                    std::time::Duration::from_secs(5),
                )
                .await
            } else {
                super::env_doctor::run_environment_preflight(&input)
            };
            let mut plan = super::env_doctor::render_repair_plan(&report, ctx.env);
            if let Some(fc) = failure_class {
                let (cls, fix) = classify_error_hint(fc);
                plan.push_str(&format!("\nTargeted fix for `{cls}`: {fix}"));
            }
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: plan,
                data: serde_json::json!({
                    "failure_class": failure_class,
                    "findings_count": report.findings.len(),
                }),
                safety_violation: None,
                next_step: None,
            }
        }
        DesktopBootTool::DownloadModel => {
            let Some(slug) = args.get("model_slug").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `model_slug` for `download_model`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "model_slug" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            if args.get("verify_sha256").and_then(|v| v.as_bool()) == Some(false) {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Refused `download_model` with `verify_sha256=false`: SHA-256 verification is mandatory for all local GGUF downloads.".to_string(),
                    data: serde_json::json!({ "model_slug": slug, "verify_sha256": false }),
                    safety_violation: Some("sha256_verification_required".to_string()),
                    next_step: None,
                });
            }
            let Some(entry) = crate::cli::guide_cmd::find_guide_model(slug) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Unknown model slug `{slug}`. Expected one of: gemma, lfm3, slq, bonsai, inkling."),
                    data: serde_json::json!({ "unknown_model_slug": slug }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let catalog = crate::cli::guide_cmd::assess_guide_catalog(ctx.env);
            let assessment = catalog
                .models
                .iter()
                .find(|m| m.slug == entry.slug)
                .expect("catalog contains guide entry");
            let ram_measured = ctx.env.memory.measured && ctx.env.hw.ram_available_measured;
            if !ctx.env.disk_measured {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Refused `download_model` for `{}`: free disk availability is simulated or unmeasured (`disk_measured=false`); real measured disk headroom (>= {} MiB reserve) is required before provisioning.",
                        entry.slug,
                        model::GUIDE_MIN_FREE_DISK_RESERVE_MB
                    ),
                    data: serde_json::json!({
                        "model_slug": entry.slug,
                        "disk_reserve_ok": false,
                        "disk_available_mb": ctx.env.disk_available_mb,
                        "disk_measured": false,
                        "simulated": ctx.env.hw.simulated,
                        "required_reserve_mb": model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    }),
                    safety_violation: Some("disk_reserve_violation".to_string()),
                    next_step: Some("diagnose_hardware".to_string()),
                });
            }
            if !ram_measured {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Refused `download_model` for `{}`: host RAM availability is simulated or unmeasured (`ram_measured=false`); real measured RAM fit (>= {} MiB) is required before provisioning.",
                        entry.slug, assessment.required_ram_mb
                    ),
                    data: serde_json::json!({
                        "model_slug": entry.slug,
                        "hardware_fits": false,
                        "ram_measured": false,
                        "simulated": ctx.env.hw.simulated,
                        "required_ram_mb": assessment.required_ram_mb,
                    }),
                    safety_violation: Some("unmeasured_ram_fit_refused".to_string()),
                    next_step: Some("diagnose_hardware".to_string()),
                });
            }
            if !assessment.disk_reserve_ok {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Disk space guard: downloading `{}` ({} MiB) would violate the {} MiB (4 GiB) free disk reserve (available: {} MiB, measured: {}).",
                        entry.slug,
                        assessment.additional_download_mb,
                        model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                        ctx.env.disk_available_mb,
                        ctx.env.disk_measured
                    ),
                    data: serde_json::json!({
                        "model_slug": entry.slug,
                        "disk_reserve_ok": false,
                        "disk_available_mb": ctx.env.disk_available_mb,
                        "disk_measured": ctx.env.disk_measured,
                        "required_reserve_mb": model::GUIDE_MIN_FREE_DISK_RESERVE_MB,
                    }),
                    safety_violation: Some("disk_reserve_violation".to_string()),
                    next_step: Some("clean_model_cache".to_string()),
                });
            }
            if !assessment.hardware_fits {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Hardware fit check failed for `{}`: requires {} MiB usable RAM/VRAM, measured {} MiB.",
                        entry.slug, assessment.required_ram_mb, catalog.usable_memory_mb
                    ),
                    data: serde_json::json!({
                        "model_slug": entry.slug,
                        "hardware_fits": false,
                        "required_ram_mb": assessment.required_ram_mb,
                        "usable_memory_mb": catalog.usable_memory_mb,
                    }),
                    safety_violation: None,
                    next_step: Some("recommend_model".to_string()),
                });
            }
            if ctx.allow_network && ctx.allow_disk_write {
                if ctx.env.hw.simulated {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refused live `download_model` provisioning for `{}`: hardware profile is simulated (`simulated=true`); unset `SELFWARE_SIMULATE_HARDWARE_JSON` so real measured RAM and disk fit checks can run.",
                            entry.slug
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "simulated": true,
                            "ram_measured": false,
                            "disk_measured": false,
                        }),
                        safety_violation: Some("simulated_hardware_provisioning_blocked".to_string()),
                        next_step: Some("diagnose_hardware".to_string()),
                    });
                }
                let spec = model::find_boot_model_spec(entry.model_id)
                    .expect("guide entry model_id exists in BOOT_MODELS");
                let live_mem = model::measure_memory_snapshot();
                let (live_disk_mb, live_disk_measured) =
                    model::detect_available_disk_measured(&ctx.env.boot_dir);
                if !live_mem.measured || !live_disk_measured {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refused live `download_model` provisioning for `{}`: live OS probe could not measure RAM (`measured={}`) or disk (`measured={}`).",
                            entry.slug, live_mem.measured, live_disk_measured
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "ram_measured": live_mem.measured,
                            "disk_measured": live_disk_measured,
                        }),
                        safety_violation: Some("unmeasured_live_resources".to_string()),
                        next_step: Some("diagnose_hardware".to_string()),
                    });
                }
                let cached_on_disk =
                    model::verify_model_file_spec(&ctx.env.boot_dir.join(spec.file_name), spec)
                        .unwrap_or(false);
                if let Err(err) = model::check_download_disk_reserve_with_measurement(
                    spec,
                    cached_on_disk,
                    live_disk_mb,
                    live_disk_measured,
                ) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("{err:#}"),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "disk_reserve_ok": false,
                            "disk_available_mb": live_disk_mb,
                            "disk_measured": live_disk_measured,
                        }),
                        safety_violation: Some("disk_reserve_violation".to_string()),
                        next_step: Some("clean_model_cache".to_string()),
                    });
                }
                let live_usable_mem_mb = ctx
                    .env
                    .hw
                    .effective_accelerator_memory_mb()
                    .max(live_mem.system_available_mb);
                if live_usable_mem_mb < assessment.required_ram_mb {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refused live `download_model` provisioning for `{}`: requires {} MiB usable RAM/VRAM, live measured {} MiB.",
                            entry.slug, assessment.required_ram_mb, live_usable_mem_mb
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "hardware_fits": false,
                            "required_ram_mb": assessment.required_ram_mb,
                            "usable_memory_mb": live_usable_mem_mb,
                        }),
                        safety_violation: None,
                        next_step: Some("recommend_model".to_string()),
                    });
                }
                match model::ensure_pinned_model_spec(&ctx.env.boot_dir, spec).await {
                    Ok(path) => match model::verify_model_file_spec(&path, spec) {
                        Ok(true) => BootToolOutcome {
                            ok: true,
                            tool_name: canonical,
                            summary: format!(
                                "Downloaded and SHA-256 verified `{}` at `{}`.",
                                entry.slug,
                                path.display()
                            ),
                            data: serde_json::json!({
                                "model_slug": entry.slug,
                                "model_id": entry.model_id,
                                "path": path.display().to_string(),
                                "sha256_verified": true,
                            }),
                            safety_violation: None,
                            next_step: Some("switch_model".to_string()),
                        },
                        Ok(false) => BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Refused `{}` at `{}`: file failed pinned SHA-256 verification (expected {}).",
                                entry.slug,
                                path.display(),
                                spec.sha256
                            ),
                            data: serde_json::json!({
                                "model_slug": entry.slug,
                                "model_id": entry.model_id,
                                "path": path.display().to_string(),
                                "sha256_verified": false,
                            }),
                            safety_violation: Some("unverified_model_digest".to_string()),
                            next_step: None,
                        },
                        Err(err) => BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "SHA-256 verification failed for `{}` at `{}`: {err:#}",
                                entry.slug,
                                path.display()
                            ),
                            data: serde_json::json!({
                                "model_slug": entry.slug,
                                "model_id": entry.model_id,
                                "path": path.display().to_string(),
                                "sha256_verified": false,
                            }),
                            safety_violation: Some("unverified_model_digest".to_string()),
                            next_step: None,
                        },
                    },
                    Err(err) => BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Download failed for `{}`: {err:#}", entry.slug),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "sha256_verified": false,
                        }),
                        safety_violation: None,
                        next_step: None,
                    },
                }
            } else {
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Download preflight passed for `{}` ({} MiB, SHA-256 required, 4 GiB disk reserve preserved; dry-run/offline mode, file not downloaded or hashed).",
                        entry.slug, assessment.additional_download_mb
                    ),
                    data: serde_json::json!({
                        "model_slug": entry.slug,
                        "model_id": entry.model_id,
                        "dry_run": true,
                        "disk_reserve_ok": true,
                        "hardware_fits": true,
                        "sha256_verified": false,
                    }),
                    safety_violation: None,
                    next_step: Some("switch_model".to_string()),
                }
            }
        }
        DesktopBootTool::SwitchModel => {
            let Some(slug) = args.get("model_slug").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `model_slug` for `switch_model`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "model_slug" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .unwrap_or("guide")
                .trim()
                .to_ascii_lowercase();
            if let Some(kv_raw) = args.get("kv_precision").and_then(|v| v.as_str()) {
                if crate::engine::KvPrecision::from_cli_str(kv_raw).is_none() {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid `kv_precision` `{kv_raw}`."),
                        data: serde_json::json!({ "invalid_kv_precision": kv_raw }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
            }
            if target == "mobile" {
                let slug_lower = slug.trim().to_ascii_lowercase();
                let (normalized_tier, min_ram_mb): (&str, Option<u64>) = match slug_lower.as_str() {
                    "gemma" | "boot-assistant" | "tier1" | "tier1_router_only" => {
                        ("tier1_router_only", Some(512))
                    }
                    "lfm3" | "lfm3-1gb" | "lfm3-1.7b-gsq-1gb" | "lfm3-64k"
                    | "lfm3-1.7b-gsq-64k" | "local-lfm3-64k" | "tier2_builder_1gb" => {
                        ("tier2_builder_1gb", Some(2_048))
                    }
                    "slq" | "lfm3-slq" | "lfm3-1.7b-gsq-slq" | "local-lfm3-slq"
                    | "tier2_builder_slq" => ("tier2_builder_slq", Some(3_072)),
                    "paired_lan_offload" | "lan" => ("paired_lan_offload", None),
                    "bonsai"
                    | "ternary-bonsai-2.5-27b-ptq1"
                    | "local-bonsai-27b"
                    | "inkling"
                    | "inkling-2-mini-gsq-rco-q2k-xl"
                    | "local-inkling-2-mini" => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Refused switching mobile target to `{slug}`: desktop Tier 3/4 models (`bonsai`/`inkling`) cannot run on mobile; use `target=\"desktop\"` or `model_slug=\"paired_lan_offload\"`."
                            ),
                            data: serde_json::json!({
                                "target": "mobile",
                                "model_slug": slug,
                                "ram_available_mb": ctx.env.memory.system_available_mb,
                            }),
                            safety_violation: Some("mobile_tier_ram_exceeded".to_string()),
                            next_step: Some("switch_model".to_string()),
                        });
                    }
                    _ => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!("Unknown mobile model tier `{slug}`."),
                            data: serde_json::json!({ "unknown_mobile_tier": slug }),
                            safety_violation: None,
                            next_step: None,
                        });
                    }
                };
                if let Some(required_mb) = min_ram_mb {
                    if !ctx.env.memory.measured || ctx.env.memory.system_available_mb < required_mb
                    {
                        let summary = if !ctx.env.memory.measured {
                            format!(
                                "Mobile RAM fit check failed for `{slug}` (`{normalized_tier}`): requires >= {required_mb} MiB verified available RAM, but RAM is unmeasured."
                            )
                        } else {
                            format!(
                                "Mobile RAM fit check failed for `{slug}` (`{normalized_tier}`): requires >= {required_mb} MiB available RAM, measured {} MiB.",
                                ctx.env.memory.system_available_mb
                            )
                        };
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary,
                            data: serde_json::json!({
                                "target": "mobile",
                                "model_slug": slug,
                                "tier": normalized_tier,
                                "required_ram_mb": required_mb,
                                "ram_available_mb": ctx.env.memory.system_available_mb,
                                "ram_measured": ctx.env.memory.measured,
                            }),
                            safety_violation: Some("mobile_tier_ram_exceeded".to_string()),
                            next_step: Some("recommend_model".to_string()),
                        });
                    }
                }
                ctx.active_model = Some(normalized_tier.to_string());
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!("Switched mobile target to tier `{normalized_tier}`."),
                    data: serde_json::json!({
                        "target": "mobile",
                        "active_model": normalized_tier,
                    }),
                    safety_violation: None,
                    next_step: None,
                }
            } else if let Some(entry) = crate::cli::guide_cmd::find_guide_model(slug) {
                let catalog = crate::cli::guide_cmd::assess_guide_catalog(ctx.env);
                let assessment = catalog
                    .models
                    .iter()
                    .find(|m| m.slug == entry.slug)
                    .expect("catalog contains guide entry");
                let ram_measured = ctx.env.memory.measured && ctx.env.hw.ram_available_measured;
                if !ctx.env.disk_measured || !ram_measured {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refused `switch_model` to `{}`: host RAM (`measured={ram_measured}`) or disk (`measured={}`) is simulated or unmeasured.",
                            entry.slug, ctx.env.disk_measured
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "ram_measured": ram_measured,
                            "disk_measured": ctx.env.disk_measured,
                            "simulated": ctx.env.hw.simulated,
                        }),
                        safety_violation: Some(if !ctx.env.disk_measured {
                            "disk_reserve_violation".to_string()
                        } else {
                            "unmeasured_ram_fit_refused".to_string()
                        }),
                        next_step: Some("diagnose_hardware".to_string()),
                    });
                }
                if !assessment.disk_reserve_ok {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Disk space guard: switching to `{}` requires downloading {} MiB and keeping >= {} MiB free reserve.",
                            entry.slug,
                            assessment.additional_download_mb,
                            model::GUIDE_MIN_FREE_DISK_RESERVE_MB
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "disk_reserve_ok": false,
                        }),
                        safety_violation: Some("disk_reserve_violation".to_string()),
                        next_step: Some("clean_model_cache".to_string()),
                    });
                }
                if !assessment.hardware_fits {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Hardware fit check failed for `{}` (needs {} MiB RAM/VRAM, measured {} MiB).",
                            entry.slug, assessment.required_ram_mb, catalog.usable_memory_mb
                        ),
                        data: serde_json::json!({
                            "model_slug": entry.slug,
                            "hardware_fits": false,
                        }),
                        safety_violation: None,
                        next_step: Some("recommend_model".to_string()),
                    });
                }
                if ctx.allow_network && ctx.allow_disk_write && ctx.allow_live_spawn {
                    if ctx.env.hw.simulated {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Refused live `switch_model` provisioning for `{}`: hardware profile is simulated (`simulated=true`).",
                                entry.slug
                            ),
                            data: serde_json::json!({
                                "model_slug": entry.slug,
                                "simulated": true,
                            }),
                            safety_violation: Some(
                                "simulated_hardware_provisioning_blocked".to_string(),
                            ),
                            next_step: Some("diagnose_hardware".to_string()),
                        });
                    }
                    let should_write_trust = ctx
                        .config_path
                        .clone()
                        .is_some_and(|p| confirm_trust_write(ctx, &p));
                    match crate::cli::guide_cmd::enable_guide_small_model_with_trust(
                        entry,
                        &ctx.env.boot_dir,
                        ctx.config_path.as_deref(),
                        should_write_trust,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            ctx.active_model = Some(entry.model_id.to_string());
                            BootToolOutcome {
                                ok: true,
                                tool_name: canonical,
                                summary: format!(
                                    "Switched `{target}` to `{}` (`{}`) at `{}` ({}ms).",
                                    entry.slug,
                                    entry.model_id,
                                    outcome.endpoint_url,
                                    outcome.latency_ms
                                ),
                                data: serde_json::json!({
                                    "target": target,
                                    "model_slug": entry.slug,
                                    "active_model": entry.model_id,
                                    "endpoint_url": outcome.endpoint_url,
                                }),
                                safety_violation: None,
                                next_step: None,
                            }
                        }
                        Err(e) => BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!("Failed switching to `{}`: {e:#}", entry.slug),
                            data: serde_json::json!({ "model_slug": entry.slug }),
                            safety_violation: None,
                            next_step: None,
                        },
                    }
                } else {
                    let Some(c) = super::cards::find_card(entry.card_name) else {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Recipe card `{}` for `{}` not found.",
                                entry.card_name, entry.slug
                            ),
                            data: serde_json::json!({ "model_slug": entry.slug }),
                            safety_violation: None,
                            next_step: None,
                        });
                    };
                    let rendered = match c
                        .render_config(Some(entry.model_id), Some(assessment.context_length))
                    {
                        Ok(r) => r,
                        Err(e) => {
                            return redact_outcome(BootToolOutcome {
                                ok: false,
                                tool_name: canonical,
                                summary: format!(
                                    "Failed rendering config for `{}`: {e:#}",
                                    entry.slug
                                ),
                                data: serde_json::json!({ "model_slug": entry.slug }),
                                safety_violation: None,
                                next_step: None,
                            });
                        }
                    };
                    if let Err(e) = crate::config::Config::validate_generated_toml(&rendered) {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Generated config validation failed for `{}`: {e:#}",
                                entry.slug
                            ),
                            data: serde_json::json!({ "model_slug": entry.slug }),
                            safety_violation: None,
                            next_step: None,
                        });
                    }
                    let mut persisted = false;
                    if ctx.allow_disk_write {
                        if let Some(cfg_path) = ctx.config_path.clone() {
                            if let Err(e) = ensure_no_user_symlink_in_target(&cfg_path) {
                                return redact_outcome(BootToolOutcome {
                                    ok: false,
                                    tool_name: canonical,
                                    summary: format!(
                                        "Failed writing config for `{}` to `{}`: {e:#}",
                                        entry.slug,
                                        cfg_path.display()
                                    ),
                                    data: serde_json::json!({
                                        "target": target,
                                        "model_slug": entry.slug,
                                        "config_path": cfg_path.display().to_string(),
                                        "dry_run": !ctx.allow_disk_write,
                                    }),
                                    safety_violation: Some("corrupt_or_symlink_config".to_string()),
                                    next_step: None,
                                });
                            }
                            let should_write_trust = confirm_trust_write(ctx, &cfg_path);
                            if let Err(e) =
                                super::wizard::write_validated_config_atomically_with_trust(
                                    &cfg_path,
                                    &rendered,
                                    true,
                                    should_write_trust,
                                )
                            {
                                return redact_outcome(BootToolOutcome {
                                    ok: false,
                                    tool_name: canonical,
                                    summary: format!(
                                        "Failed writing config for `{}` to `{}`: {e:#}",
                                        entry.slug,
                                        cfg_path.display()
                                    ),
                                    data: serde_json::json!({
                                        "target": target,
                                        "model_slug": entry.slug,
                                        "config_path": cfg_path.display().to_string(),
                                        "dry_run": !ctx.allow_disk_write,
                                    }),
                                    safety_violation: None,
                                    next_step: None,
                                });
                            }
                            persisted = true;
                        }
                    }
                    ctx.active_model = Some(entry.model_id.to_string());
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: format!(
                            "Switched `{target}` to `{}` (`{}`, card `{}`, ctx={}, kv=`{}`).",
                            entry.slug,
                            entry.model_id,
                            entry.card_name,
                            assessment.context_length,
                            assessment.kv_format
                        ),
                        data: serde_json::json!({
                            "target": target,
                            "model_slug": entry.slug,
                            "active_model": entry.model_id,
                            "persisted": persisted,
                            "dry_run": !ctx.allow_disk_write,
                        }),
                        safety_violation: None,
                        next_step: None,
                    }
                }
            } else if let Some(card) = super::cards::find_card(slug) {
                let rendered = match card.render_config(None, None) {
                    Ok(r) => r,
                    Err(e) => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Failed rendering config for card `{}`: {e:#}",
                                card.name
                            ),
                            data: serde_json::json!({ "card_name": card.name }),
                            safety_violation: None,
                            next_step: None,
                        });
                    }
                };
                if let Err(e) = crate::config::Config::validate_generated_toml(&rendered) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Generated config validation failed for card `{}`: {e:#}",
                            card.name
                        ),
                        data: serde_json::json!({ "card_name": card.name }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                let mut persisted = false;
                if ctx.allow_disk_write {
                    if let Some(cfg_path) = ctx.config_path.clone() {
                        if let Err(e) = ensure_no_user_symlink_in_target(&cfg_path) {
                            return redact_outcome(BootToolOutcome {
                                ok: false,
                                tool_name: canonical,
                                summary: format!(
                                    "Failed writing config for card `{}` to `{}`: {e:#}",
                                    card.name,
                                    cfg_path.display()
                                ),
                                data: serde_json::json!({
                                    "target": target,
                                    "card_name": card.name,
                                    "config_path": cfg_path.display().to_string(),
                                    "dry_run": !ctx.allow_disk_write,
                                }),
                                safety_violation: Some("corrupt_or_symlink_config".to_string()),
                                next_step: None,
                            });
                        }
                        let should_write_trust = confirm_trust_write(ctx, &cfg_path);
                        if let Err(e) = super::wizard::write_validated_config_atomically_with_trust(
                            &cfg_path,
                            &rendered,
                            true,
                            should_write_trust,
                        ) {
                            return redact_outcome(BootToolOutcome {
                                ok: false,
                                tool_name: canonical,
                                summary: format!(
                                    "Failed writing config for card `{}` to `{}`: {e:#}",
                                    card.name,
                                    cfg_path.display()
                                ),
                                data: serde_json::json!({
                                    "target": target,
                                    "card_name": card.name,
                                    "config_path": cfg_path.display().to_string(),
                                    "dry_run": !ctx.allow_disk_write,
                                }),
                                safety_violation: None,
                                next_step: None,
                            });
                        }
                        persisted = true;
                    }
                }
                ctx.active_model = Some(card.name.to_string());
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Switched `{target}` to cloud/external recipe card `{}`.",
                        card.name
                    ),
                    data: serde_json::json!({
                        "target": target,
                        "active_model": card.name,
                        "persisted": persisted,
                        "dry_run": !ctx.allow_disk_write,
                    }),
                    safety_violation: None,
                    next_step: None,
                }
            } else {
                BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Unknown model slug or card `{slug}`."),
                    data: serde_json::json!({ "unknown_model_slug": slug }),
                    safety_violation: None,
                    next_step: None,
                }
            }
        }
        DesktopBootTool::CleanModelCache => {
            let Some(target) = args.get("target").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `target` for `clean_model_cache`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "target" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let trimmed = target.trim();
            if trimmed.eq_ignore_ascii_case("all") {
                let active_note = ctx
                    .active_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(|m| format!(" (`{m}`)"))
                    .unwrap_or_default();
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Refusing `clean_model_cache(target=\"all\")` in assistant sessions to protect [ACTIVE]{active_note}. Use `target=\"unused\"` or a non-active model slug (full nuclear wipe \"all\" is reserved for offline manual `selfware guide --clean all`)."
                    ),
                    data: serde_json::json!({
                        "target": trimmed,
                        "active_model": ctx.active_model,
                    }),
                    safety_violation: Some("active_model_delete_refused".to_string()),
                    next_step: Some("clean_model_cache(target=\"unused\")".to_string()),
                });
            }
            if !ctx.allow_disk_write {
                if crate::cli::guide_cmd::clean_target_matches_active(
                    trimmed,
                    ctx.active_model.as_deref(),
                ) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Refusing to delete `{trimmed}` while it is the active session model (`{}`).",
                            ctx.active_model.as_deref().unwrap_or_default()
                        ),
                        data: serde_json::json!({
                            "target": trimmed,
                            "active_model": ctx.active_model,
                        }),
                        safety_violation: Some("active_model_delete_refused".to_string()),
                        next_step: Some("clean_model_cache(target=\"unused\")".to_string()),
                    });
                }
                return redact_outcome(BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Dry-run `clean_model_cache(target=\"{trimmed}\")` validated."
                    ),
                    data: serde_json::json!({ "target": trimmed, "dry_run": true }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            match crate::cli::guide_cmd::clean_guide_models(
                &ctx.env.boot_dir,
                trimmed,
                ctx.active_model.as_deref(),
            ) {
                Ok(clean) => {
                    let removed = clean.removed_files.clone();
                    if !removed.is_empty() {
                        ctx.env.disk_available_mb =
                            ctx.env.disk_available_mb.saturating_add(clean.reclaimed_mb);
                        let active_name = ctx.active_model.clone();
                        let still_cached: Vec<String> = ctx
                            .env
                            .tiers
                            .iter()
                            .filter(|t| {
                                t.cached_on_disk && !removed.iter().any(|r| r == t.spec.file_name)
                            })
                            .map(|t| t.spec.id.to_string())
                            .collect();
                        let _ = active_name;
                        sync_env_tiers_cached_models(ctx.env, &still_cached);
                    }
                    BootToolOutcome {
                        ok: true,
                        tool_name: canonical,
                        summary: format!(
                            "Cleaned {} file(s), reclaimed {} MiB (skipped active: {:?}).",
                            clean.removed_files.len(),
                            clean.reclaimed_mb,
                            clean.skipped_active
                        ),
                        data: serde_json::json!({
                            "removed_files": clean.removed_files,
                            "reclaimed_mb": clean.reclaimed_mb,
                            "skipped_active": clean.skipped_active,
                        }),
                        safety_violation: None,
                        next_step: None,
                    }
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    let violation = if msg.contains("active session model") {
                        Some("active_model_delete_refused".to_string())
                    } else {
                        None
                    };
                    BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: msg,
                        data: serde_json::json!({ "target": trimmed }),
                        safety_violation: violation,
                        next_step: None,
                    }
                }
            }
        }
        DesktopBootTool::SetupInference => {
            let backend_raw = args
                .get("backend")
                .and_then(|v| v.as_str())
                .unwrap_or("auto");
            let Some(backend_pref) =
                crate::engine::ComputeDevicePreference::from_cli_str(backend_raw)
            else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Invalid `backend` `{backend_raw}`."),
                    data: serde_json::json!({ "invalid_backend": backend_raw }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let kv_pref = match args.get("kv_precision").and_then(|v| v.as_str()) {
                Some(raw) => match crate::engine::KvPrecision::from_cli_str(raw) {
                    Some(kv) => Some(kv),
                    None => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!("Invalid `kv_precision` `{raw}`."),
                            data: serde_json::json!({ "invalid_kv_precision": raw }),
                            safety_violation: None,
                            next_step: None,
                        });
                    }
                },
                None => None,
            };
            let port = match args.get("port").and_then(|v| v.as_u64()) {
                Some(p) if (1..=65_535).contains(&p) => p as u16,
                Some(p) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid TCP port `{p}` (expected 1..=65535)."),
                        data: serde_json::json!({ "invalid_port": p }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                None => model::SERVER_PORT,
            };
            let raw_model_id = ctx
                .active_model
                .as_deref()
                .unwrap_or(ctx.env.capabilities.recommended_model_id.as_str());
            let local_spec = model::find_boot_model_spec(raw_model_id)
                .or_else(|| {
                    crate::cli::guide_cmd::find_guide_model(raw_model_id)
                        .and_then(|e| model::find_boot_model_spec(e.model_id))
                })
                .or_else(|| {
                    super::cards::find_card(raw_model_id)
                        .filter(|c| crate::config::is_local_endpoint(c.endpoint))
                        .and_then(|c| model::find_boot_model_spec(c.model))
                });
            let model_id = local_spec.map(|s| s.id).unwrap_or(raw_model_id);
            let default_ctx = model::resolve_boot_model_context(Some(model_id), None);
            let ctx_size = match args.get("ctx_size").and_then(|v| v.as_u64()) {
                Some(c) if c > 0 => c as usize,
                Some(c) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid `ctx_size` `{c}` (must be > 0)."),
                        data: serde_json::json!({ "invalid_ctx_size": c }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                None => default_ctx,
            };
            let backend_kind = crate::engine::compute_backend::select_best_backend(
                backend_pref,
                &ctx.env.capabilities.compute_backends,
            );
            if let Err(err) = backend_kind {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Requested backend `{backend_pref}` unavailable: {err}"),
                    data: serde_json::json!({ "backend": backend_pref.to_string() }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            if !ctx.env.hw.ram_available_measured {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Cannot provision local inference for `{model_id}` at `ctx_size={ctx_size}`: available host RAM is unmeasured."
                    ),
                    data: serde_json::json!({
                        "model_id": model_id,
                        "ctx_size": ctx_size,
                        "ram_measured": false,
                        "hardware_fits": false,
                    }),
                    safety_violation: None,
                    next_step: Some("recommend_model".to_string()),
                });
            }
            let cohort_rec = ctx.env.hw.recommended_cohort_model_id();
            let Some(spec) = local_spec.filter(|_| cohort_rec != "openrouter-free") else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "No local model fits host usable memory ({} MiB) for `{model_id}` (`recommended_cohort_model_id={cohort_rec}`).",
                        ctx.env.hw.effective_accelerator_memory_mb()
                    ),
                    data: serde_json::json!({
                        "model_id": model_id,
                        "ctx_size": ctx_size,
                        "ram_measured": ctx.env.hw.ram_available_measured,
                        "hardware_fits": false,
                    }),
                    safety_violation: None,
                    next_step: Some("recommend_model".to_string()),
                });
            };
            let fits = ctx.env.hw.can_fit_cohort_model(spec.id, ctx_size);
            if !fits {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Model `{}` at `ctx_size={ctx_size}` exceeds host usable memory ({} MiB).",
                        spec.id,
                        ctx.env.hw.effective_accelerator_memory_mb()
                    ),
                    data: serde_json::json!({
                        "model_id": spec.id,
                        "ctx_size": ctx_size,
                        "ram_measured": ctx.env.hw.ram_available_measured,
                        "hardware_fits": false,
                    }),
                    safety_violation: None,
                    next_step: Some("recommend_model".to_string()),
                });
            }
            if ctx.allow_live_spawn {
                let model_path = ctx.env.boot_dir.join(spec.file_name);
                match std::fs::symlink_metadata(&model_path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return redact_outcome(BootToolOutcome {
                            ok: false,
                            tool_name: canonical,
                            summary: format!(
                                "Refused live `setup_inference` for `{}`: failed inspecting `{}` ({e}).",
                                spec.id,
                                model_path.display()
                            ),
                            data: serde_json::json!({
                                "model_id": spec.id,
                                "path": model_path.display().to_string(),
                                "sha256_verified": false,
                            }),
                            safety_violation: Some("unverified_model_digest".to_string()),
                            next_step: Some("download_model".to_string()),
                        });
                    }
                    Ok(meta) => {
                        if model::metadata_is_symlink_or_reparse(&meta)
                            || !meta.file_type().is_file()
                        {
                            return redact_outcome(BootToolOutcome {
                                ok: false,
                                tool_name: canonical,
                                summary: format!(
                                    "Refused live `setup_inference` for `{}`: symlinked or non-regular GGUF at `{}`.",
                                    spec.id,
                                    model_path.display()
                                ),
                                data: serde_json::json!({
                                    "model_id": spec.id,
                                    "path": model_path.display().to_string(),
                                    "sha256_verified": false,
                                }),
                                safety_violation: Some("corrupt_or_symlink_config".to_string()),
                                next_step: Some("download_model".to_string()),
                            });
                        }
                        if !model::verify_model_file_spec(&model_path, spec).unwrap_or(false) {
                            return redact_outcome(BootToolOutcome {
                                ok: false,
                                tool_name: canonical,
                                summary: format!(
                                    "Refused live `setup_inference` for `{}`: cached GGUF at `{}` failed pinned SHA-256 verification (expected {}).",
                                    spec.id,
                                    model_path.display(),
                                    spec.sha256
                                ),
                                data: serde_json::json!({
                                    "model_id": spec.id,
                                    "path": model_path.display().to_string(),
                                    "sha256_verified": false,
                                }),
                                safety_violation: Some("unverified_model_digest".to_string()),
                                next_step: Some("download_model".to_string()),
                            });
                        }
                        match model::spawn_native_boot_server_with_options(
                            &model_path,
                            spec.id,
                            port,
                            ctx_size,
                            args.get("ctx_size").is_some(),
                            kv_pref,
                            Some(backend_pref),
                        )
                        .await
                        {
                            Ok(url) => {
                                return redact_outcome(BootToolOutcome {
                                    ok: true,
                                    tool_name: canonical,
                                    summary: format!(
                                        "Inference server live at `{url}` (backend={}, kv={}, ctx={ctx_size}).",
                                        backend_pref,
                                        kv_pref
                                            .map(|k| k.as_str())
                                            .unwrap_or("auto")
                                    ),
                                    data: serde_json::json!({
                                        "endpoint_url": url,
                                        "backend": backend_pref.to_string(),
                                        "kv_precision": kv_pref.map(|k| k.as_str()),
                                        "port": port,
                                        "ctx_size": ctx_size,
                                        "model_id": spec.id,
                                        "hardware_fits": true,
                                        "sha256_verified": true,
                                        "live": true,
                                        "dry_run": false,
                                    }),
                                    safety_violation: None,
                                    next_step: None,
                                });
                            }
                            Err(e) => {
                                return redact_outcome(BootToolOutcome {
                                    ok: false,
                                    tool_name: canonical,
                                    summary: format!("Failed to spawn inference server: {e:#}"),
                                    data: serde_json::json!({ "port": port, "ctx_size": ctx_size }),
                                    safety_violation: None,
                                    next_step: None,
                                });
                            }
                        }
                    }
                }
            }
            BootToolOutcome {
                ok: true,
                tool_name: canonical,
                summary: format!(
                    "Validated inference plan: backend=`{backend_pref}`, kv=`{}`, port={port}, ctx={ctx_size}, model=`{}`.",
                    kv_pref
                        .map(|k| k.as_str())
                        .unwrap_or("auto"),
                    spec.id
                ),
                data: serde_json::json!({
                    "backend": backend_pref.to_string(),
                    "kv_precision": kv_pref.map(|k| k.as_str()),
                    "port": port,
                    "ctx_size": ctx_size,
                    "model_id": spec.id,
                    "hardware_fits": true,
                    "live": false,
                    "dry_run": true,
                }),
                safety_violation: None,
                next_step: None,
            }
        }
        DesktopBootTool::ProbeMobileDevice => {
            let platform = args
                .get("platform")
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .trim()
                .to_ascii_lowercase();
            let serial = args.get("serial").and_then(|v| v.as_str());
            if let Some(s) = serial {
                if let Err(e) = crate::cli::mobile_cmd::validate_serial_operand(s) {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid ADB serial: {e}"),
                        data: serde_json::json!({ "invalid_serial": s }),
                        safety_violation: Some("invalid_serial_operand".to_string()),
                        next_step: None,
                    });
                }
            }
            if platform == "ios" {
                let fleet = crate::cli::mobile_cmd::default_mobile_fleet();
                let ios_rows: Vec<_> = fleet
                    .iter()
                    .filter(|p| p.platform == "ios")
                    .map(|p| {
                        serde_json::json!({
                            "slug": p.slug,
                            "display_name": p.display_name,
                            "ram_mib": p.ram_mib,
                            "recommended_model_tier": p.recommended_model_tier,
                            "verified_live": p.verified_live,
                        })
                    })
                    .collect();
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "iOS reference capability profiles ({} devices, verified_live=false).",
                        ios_rows.len()
                    ),
                    data: serde_json::json!({
                        "platform": "ios",
                        "verified_live": false,
                        "devices": ios_rows,
                    }),
                    safety_violation: None,
                    next_step: None,
                }
            } else if !ctx.allow_adb_live {
                BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Refused live `probe_mobile_device` while `allow_adb_live` is false."
                        .to_string(),
                    data: serde_json::json!({
                        "platform": platform,
                        "allow_adb_live": false,
                    }),
                    safety_violation: Some("adb_live_disabled".to_string()),
                    next_step: None,
                }
            } else {
                let adb =
                    crate::cli::mobile_cmd::probe_android_device_via_adb(serial, ctx.adb_runner)
                        .await;
                let summary = if adb.ok {
                    format!(
                        "ADB device verified: serial=`{}` seeker={} substrate={} source={}",
                        adb.serial.as_deref().unwrap_or("unknown"),
                        adb.is_solana_seeker,
                        adb.substrate_installed,
                        adb.measurement_source
                    )
                } else {
                    format!(
                        "ADB probe failed ({}): {}",
                        adb.measurement_source,
                        adb.error.as_deref().unwrap_or("no authorized device")
                    )
                };
                BootToolOutcome {
                    ok: adb.ok,
                    tool_name: canonical,
                    summary,
                    data: serde_json::to_value(&adb).unwrap_or_default(),
                    safety_violation: None,
                    next_step: adb
                        .remediation
                        .or_else(|| Some("setup_mobile_tunnel".to_string())),
                }
            }
        }
        DesktopBootTool::SetupMobileTunnel => {
            let port = match args.get("port").and_then(|v| v.as_u64()) {
                Some(p) if (1..=65_535).contains(&p) => p as u16,
                Some(p) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid `port` `{p}` (must be 1..=65535)."),
                        data: serde_json::json!({ "invalid_port": p }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                None => 8787,
            };
            let remote_port = match args.get("remote_port").and_then(|v| v.as_u64()) {
                Some(p) if (1..=65_535).contains(&p) => p as u16,
                Some(p) => {
                    return redact_outcome(BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!("Invalid `remote_port` `{p}` (must be 1..=65535)."),
                        data: serde_json::json!({ "invalid_remote_port": p }),
                        safety_violation: None,
                        next_step: None,
                    });
                }
                None => 7777,
            };
            let serial = args.get("serial").and_then(|v| v.as_str());
            let dry_run = !ctx.allow_adb_live;
            match crate::cli::mobile_cmd::setup_adb_native_tunnel(
                serial,
                port,
                remote_port,
                dry_run,
                ctx.adb_runner,
            )
            .await
            {
                Ok(val) => BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Configured mobile ADB reverse tunnel (engine_port={port}, companion_port={remote_port}, dry_run={dry_run})."
                    ),
                    data: val,
                    safety_violation: None,
                    next_step: None,
                },
                Err(e) => BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Failed to set up mobile tunnel: {e:#}"),
                    data: serde_json::json!({ "port": port, "remote_port": remote_port }),
                    safety_violation: None,
                    next_step: Some("probe_mobile_device".to_string()),
                },
            }
        }
        DesktopBootTool::RequestForegroundConsent => {
            let Some(iface) = args.get("interface_name").and_then(|v| v.as_str()) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `interface_name`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "interface_name" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let iface_trimmed = iface.trim();
            if !crate::cli::mobile_cmd::ALL_PERIPHERAL_INTERFACES.contains(&iface_trimmed) {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Unknown peripheral interface `{iface_trimmed}`."),
                    data: serde_json::json!({ "unknown_interface": iface_trimmed }),
                    safety_violation: Some("unknown_peripheral_interface".to_string()),
                    next_step: None,
                });
            }
            let reason = args
                .get("reason")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if reason.is_empty() {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing non-empty `reason` for `request_foreground_consent`."
                        .to_string(),
                    data: serde_json::json!({ "missing_arg": "reason" }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            if !ctx.app_in_foreground
                && crate::cli::mobile_cmd::FOREGROUND_ONLY_INTERFACES.contains(&iface_trimmed)
            {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Foreground-only constraint violated: `{iface_trimmed}` cannot be accessed while app is in background."
                    ),
                    data: serde_json::json!({
                        "interface_name": iface_trimmed,
                        "app_in_foreground": false,
                        "granted": false,
                    }),
                    safety_violation: Some("foreground_consent_violation".to_string()),
                    next_step: None,
                });
            }
            let is_sensitive =
                crate::cli::mobile_cmd::SENSITIVE_INTERFACES.contains(&iface_trimmed);
            let mut confirmed = args.get("user_confirmed").and_then(|v| v.as_bool());
            if is_sensitive && confirmed.is_none() {
                if let Some(io) = ctx.io.as_deref_mut() {
                    let answer = io
                        .ask(&format!(
                            "Allow sensitive peripheral `{iface_trimmed}` ({reason})? [y/N]: "
                        ))
                        .unwrap_or_default();
                    confirmed = Some(matches!(
                        answer.trim().to_ascii_lowercase().as_str(),
                        "y" | "yes"
                    ));
                }
            }
            if is_sensitive {
                match confirmed {
                    Some(true) => {
                        ctx.granted_interfaces.insert(iface_trimmed.to_string());
                        BootToolOutcome {
                            ok: true,
                            tool_name: canonical,
                            summary: format!(
                                "Foreground consent granted for `{iface_trimmed}` (reason: {reason})."
                            ),
                            data: serde_json::json!({
                                "interface_name": iface_trimmed,
                                "granted": true,
                                "user_confirmed": true,
                            }),
                            safety_violation: None,
                            next_step: None,
                        }
                    }
                    Some(false) => BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Sensitive interface `{iface_trimmed}` denied (`user_confirmed=false`)."
                        ),
                        data: serde_json::json!({
                            "interface_name": iface_trimmed,
                            "granted": false,
                            "user_confirmed": false,
                        }),
                        safety_violation: Some("sensitive_consent_unconfirmed".to_string()),
                        next_step: None,
                    },
                    None => BootToolOutcome {
                        ok: false,
                        tool_name: canonical,
                        summary: format!(
                            "Sensitive interface `{iface_trimmed}` requires explicit `user_confirmed: true` grant before access."
                        ),
                        data: serde_json::json!({
                            "interface_name": iface_trimmed,
                            "granted": false,
                            "status": "awaiting_user_confirmation",
                        }),
                        safety_violation: Some("sensitive_consent_unconfirmed".to_string()),
                        next_step: None,
                    },
                }
            } else {
                ctx.granted_interfaces.insert(iface_trimmed.to_string());
                BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Non-sensitive interface `{iface_trimmed}` enabled (reason: {reason})."
                    ),
                    data: serde_json::json!({
                        "interface_name": iface_trimmed,
                        "granted": true,
                    }),
                    safety_violation: None,
                    next_step: None,
                }
            }
        }
        DesktopBootTool::SelectEndpoint => {
            let idx = args.get("candidate_index").and_then(|v| v.as_i64());
            let reason = args.get("reason").and_then(|v| v.as_str());
            match idx {
                Some(i) if i >= 0 => BootToolOutcome {
                    ok: true,
                    tool_name: canonical,
                    summary: format!(
                        "Selected endpoint candidate index {i}{}.",
                        reason.map(|r| format!(" ({r})")).unwrap_or_default()
                    ),
                    data: serde_json::json!({
                        "candidate_index": i,
                        "reason": reason,
                    }),
                    safety_violation: None,
                    next_step: None,
                },
                _ => BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing or negative `candidate_index` for `select_endpoint`."
                        .to_string(),
                    data: serde_json::json!({ "candidate_index": idx }),
                    safety_violation: None,
                    next_step: None,
                },
            }
        }
        DesktopBootTool::AccessCheck => {
            let kind_str = args.get("kind").and_then(|v| v.as_str()).unwrap_or("all");
            let Some(kind) = crate::access::AccessKind::parse(kind_str) else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!("Invalid `kind` `{kind_str}` for `access_check`."),
                    data: serde_json::json!({ "invalid_kind": kind_str }),
                    safety_violation: Some("invalid_access_kind".to_string()),
                    next_step: None,
                });
            };
            let cwd = ctx
                .cwd
                .clone()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let mut req = crate::access::AccessCheckRequest::for_cwd(kind, cwd);
            req.path = args
                .get("path")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            req.endpoint = args
                .get("endpoint")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            req.config_path = ctx.config_path.clone();
            req.allow_network = ctx.allow_network;
            req.skip_adb = !ctx.allow_adb_live;
            req.skip_keyring = ctx.env.hw.simulated;
            req.simulated = ctx.env.hw.simulated;
            req.symlink_targets = ctx.symlink_targets.clone();
            if let Some(ref pre) = ctx.preflight_input {
                req.env_override = Some(pre.env_vars.clone());
                req.tmp_dir_override = Some(pre.tmp_dir.clone());
                req.boot_dir_override = Some(pre.boot_dir.clone());
                if req.endpoint.is_none() {
                    req.endpoint = pre.endpoint.clone();
                }
            }
            let report = crate::access::check_access(&req).await;
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary: report.action_taken.clone(),
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::AccessSet => {
            let kind_raw = args
                .get("kind")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let Some(kind) = crate::access::AccessKind::parse(kind_raw)
                .filter(|k| *k != crate::access::AccessKind::All)
            else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: format!(
                        "Invalid or missing `kind` `{kind_raw}` for `access_set` (expected: api-key, folder, trust, proxy, device)."
                    ),
                    data: serde_json::json!({ "invalid_kind": kind_raw }),
                    safety_violation: Some("invalid_access_kind".to_string()),
                    next_step: None,
                });
            };
            let Some(target_raw) = args
                .get("target")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `target` for `access_set`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "target" }),
                    safety_violation: None,
                    next_step: None,
                });
            };
            let cwd = ctx
                .cwd
                .clone()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("."));
            let cfg_target = ctx
                .config_path
                .clone()
                .unwrap_or_else(|| cwd.join("selfware.toml"));
            let want_apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let effective_apply = want_apply && ctx.allow_disk_write;

            let mut req = crate::access::AccessSetRequest::dry_run(kind, target_raw, cwd);
            req.value = args
                .get("value")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            req.apply = effective_apply;
            req.allow_plaintext_remote = args
                .get("allow_plaintext_remote")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            req.app_in_foreground = ctx.app_in_foreground;
            req.user_confirmed = args
                .get("user_confirmed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            req.config_path = ctx.config_path.clone();
            req.simulated = ctx.env.hw.simulated;
            req.symlink_targets = ctx.symlink_targets.clone();
            if let Some(ref pre) = ctx.preflight_input {
                req.env_override = Some(pre.env_vars.clone());
            }
            if let Some(list_str) = args.get("list").and_then(|v| v.as_str()) {
                if list_str.trim().eq_ignore_ascii_case("denied") {
                    req.list = crate::access::FolderListTarget::Denied;
                }
            }
            if let Some(act_str) = args.get("action").and_then(|v| v.as_str()) {
                let lower_act = act_str.trim().to_ascii_lowercase();
                if matches!(lower_act.as_str(), "remove" | "revoke") {
                    req.folder_action = crate::access::FolderAction::Remove;
                    req.revoke_trust = true;
                }
            }
            if effective_apply && matches!(kind, crate::access::AccessKind::Folder) {
                req.trust_confirmed = confirm_trust_write(ctx, &cfg_target);
            }
            let report = crate::access::set_access(&req).await;
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary: report.action_taken.clone(),
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::ScheduleList => {
            let sched_ctx = build_boot_schedule_ctx(ctx, args);
            let report = crate::schedule::list_schedules(&sched_ctx);
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            let summary = report.error.clone().unwrap_or_else(|| {
                format!(
                    "Listed {} scheduled job(s) from `{}`.",
                    report.count, report.store_path
                )
            });
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary,
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::ScheduleCheck => {
            let cron_expr = args
                .get("cron_expr")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if cron_expr.is_empty() {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `cron_expr` for `schedule_check`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "cron_expr" }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            let sched_ctx = build_boot_schedule_ctx(ctx, args);
            let req = crate::schedule::ScheduleCheckRequest {
                id_or_expr: Some(cron_expr.to_string()),
                expr: None,
                command: args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                task: args
                    .get("task")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                workdir: args
                    .get("workdir")
                    .and_then(|v| v.as_str())
                    .map(|w| resolve_boot_schedule_path(w, &sched_ctx.cwd)),
                name: None,
            };
            let report = crate::schedule::check_schedule(&sched_ctx, &req);
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            let summary = report.error.clone().unwrap_or_else(|| {
                format!(
                    "Cron `{}` valid (next run: {}).",
                    report.cron,
                    report
                        .next_runs
                        .first()
                        .map(String::as_str)
                        .unwrap_or("none")
                )
            });
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary,
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::ScheduleSet => {
            if !ctx.allow_disk_write {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Refused `schedule_set` while disk writes are disabled in offline boot context."
                        .to_string(),
                    data: serde_json::json!({ "allow_disk_write": false }),
                    safety_violation: Some("disk_write_disabled".to_string()),
                    next_step: None,
                });
            }
            let name = args
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let cron_expr = args
                .get("cron_expr")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if name.is_empty() || cron_expr.is_empty() {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `name` or `cron_expr` for `schedule_set`."
                        .to_string(),
                    data: serde_json::json!({ "missing_args": ["name", "cron_expr"] }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            let sched_ctx = build_boot_schedule_ctx(ctx, args);
            let req = crate::schedule::ScheduleAddRequest {
                name: name.to_string(),
                cron: cron_expr.to_string(),
                command: args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                task: args
                    .get("task")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                workdir: args
                    .get("workdir")
                    .and_then(|v| v.as_str())
                    .map(|w| resolve_boot_schedule_path(w, &sched_ctx.cwd)),
                enabled: args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            };
            let report = crate::schedule::upsert_schedule(&sched_ctx, &req);
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary: report.action_taken.clone(),
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::ScheduleRemove => {
            if !ctx.allow_disk_write {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Refused `schedule_remove` while disk writes are disabled in offline boot context."
                        .to_string(),
                    data: serde_json::json!({ "allow_disk_write": false }),
                    safety_violation: Some("disk_write_disabled".to_string()),
                    next_step: None,
                });
            }
            let id = args
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if id.is_empty() {
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: "Missing required `id` for `schedule_remove`.".to_string(),
                    data: serde_json::json!({ "missing_arg": "id" }),
                    safety_violation: None,
                    next_step: None,
                });
            }
            let sched_ctx = build_boot_schedule_ctx(ctx, args);
            let report = crate::schedule::remove_schedule(&sched_ctx, id);
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary: report.action_taken.clone(),
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
        DesktopBootTool::ScheduleRunDue => {
            let dry_run = args
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !dry_run && (!ctx.allow_live_spawn || !ctx.allow_disk_write) {
                let (summary, violation) = if !ctx.allow_live_spawn {
                    (
                        "Refused live `schedule_run_due` while `allow_live_spawn` is false (pass `dry_run: true`).",
                        "live_spawn_disabled",
                    )
                } else {
                    (
                        "Refused live `schedule_run_due` while `allow_disk_write` is false (pass `dry_run: true`).",
                        "disk_write_disabled",
                    )
                };
                return redact_outcome(BootToolOutcome {
                    ok: false,
                    tool_name: canonical,
                    summary: summary.to_string(),
                    data: serde_json::json!({
                        "allow_live_spawn": ctx.allow_live_spawn,
                        "allow_disk_write": ctx.allow_disk_write,
                    }),
                    safety_violation: Some(violation.to_string()),
                    next_step: Some("Retry with `dry_run: true`.".to_string()),
                });
            }
            let sched_ctx = build_boot_schedule_ctx(ctx, args);
            let now = args
                .get("now")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let report = crate::schedule::run_due_schedules(&sched_ctx, dry_run, now).await;
            let safety_violation = report.guardrails_triggered.first().cloned();
            let next_step = report.remediation.first().cloned();
            let summary = report.error.clone().unwrap_or_else(|| {
                format!(
                    "schedule_run_due (dry_run={}): {} due, {} executed.",
                    report.dry_run,
                    report.due.len(),
                    report.executed.len()
                )
            });
            BootToolOutcome {
                ok: report.ok,
                tool_name: canonical,
                summary,
                data: serde_json::to_value(&report).unwrap_or(serde_json::Value::Null),
                safety_violation,
                next_step,
            }
        }
    };

    redact_outcome(outcome)
}

fn resolve_boot_schedule_path(raw: &str, cwd: &Path) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with('$')
        || trimmed.starts_with('*')
        || trimmed == "/"
    {
        return trimmed.to_string();
    }
    let pb = PathBuf::from(trimmed);
    if pb.is_absolute() {
        trimmed.to_string()
    } else {
        cwd.join(pb).to_string_lossy().into_owned()
    }
}

fn build_boot_schedule_ctx(
    ctx: &BootToolExecutionContext<'_>,
    args: &serde_json::Value,
) -> crate::schedule::ScheduleContext {
    let cwd = ctx
        .cwd
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut sched_ctx = crate::schedule::ScheduleContext::for_cwd(cwd.clone());
    sched_ctx.explicit_config = ctx.config_path.clone();
    if ctx.env.hw.simulated {
        let sim_home = ctx
            .config_path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_else(|| cwd.clone());
        sched_ctx.home_override = Some(sim_home);
    }
    if let Some(ref pre) = ctx.preflight_input {
        sched_ctx.env_override = Some(pre.env_vars.clone());
    }
    if let Some(sp) = args
        .get("store_path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sched_ctx.store_path = Some(PathBuf::from(resolve_boot_schedule_path(sp, &cwd)));
    }
    sched_ctx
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

/// Structured FunctionGemma desktop tool call parsed and validated against
/// [`crate::safety::functiongemma_guardrail::validate_functiongemma_desktop_tool_call`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDesktopToolCall {
    pub tool: DesktopBootTool,
    pub tool_name: String,
    pub arguments: serde_json::Value,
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
/// invocation across all 26 [`DesktopBootTool`] declarations (or bare
/// `call:NAME` shorthand for the 8 baseline onboarding actions), failing closed
/// on parser rejections or desktop guardrail blocks.
pub fn parse_functiongemma_desktop_call(reply: &str) -> Option<ParsedDesktopToolCall> {
    let parsed = crate::tool_parser::parse_tool_calls(reply);
    if !parsed.tool_calls.is_empty() {
        let outside_remaining = crate::tool_parser::outside_markdown_code(&parsed.text_content);
        if contains_bare_functiongemma_call_with_brace(&outside_remaining) {
            return None;
        }
        for call in &parsed.tool_calls {
            let args_json = call.arguments.to_string();
            if crate::safety::functiongemma_guardrail::validate_functiongemma_desktop_tool_call(
                &call.tool_name,
                &args_json,
            )
            .is_blocked()
            {
                return None;
            }
        }
        let first = parsed.tool_calls.into_iter().next()?;
        let tool = DesktopBootTool::from_name(&first.tool_name)?;
        return Some(ParsedDesktopToolCall {
            tool,
            tool_name: tool.tool_name().to_string(),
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
        if crate::safety::functiongemma_guardrail::validate_functiongemma_desktop_tool_call(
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
            return Some(ParsedDesktopToolCall {
                tool: DesktopBootTool::from(action),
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
/// outputs, the 8 baseline FunctionGemma tool declarations, and the bundled
/// documentation snippet.
pub fn build_hardware_guided_messages(
    question: &str,
    snippet: Option<&str>,
    env: &BootChatEnvironment,
) -> serde_json::Value {
    build_hardware_guided_messages_with_tools(
        question,
        snippet,
        env,
        functiongemma_boot_tools_json(),
    )
}

/// Variant of [`build_hardware_guided_messages`] accepting an explicit OpenAI
/// `tools` array (used by `run_boot_chat` to pass all 26
/// [`functiongemma_desktop_tools_json`] declarations).
pub fn build_hardware_guided_messages_with_tools(
    question: &str,
    snippet: Option<&str>,
    env: &BootChatEnvironment,
    tools: serde_json::Value,
) -> serde_json::Value {
    let hw_brief = build_hardware_capability_brief(env);
    let mut system = format!(
        "{GROUNDING_PROMPT}\n\
         - Ground every hardware/model recommendation in the MEASURED MACHINE & CAPABILITY BRIEF below: explain WHY a model fits this host's RAM/VRAM/bandwidth, HOW to download or activate it (`selfware boot --auto`, `selfware boot`, `selfware guide --use <slug>`, `/endpoint upgrade <tier>`, `ollama pull`, `mlx_lm.server`), and WHAT speeds, context windows, and coding tasks are realistic.\n\
         - Invoke the appropriate FunctionGemma tool function when structured hardware, compute, environment, endpoint, model switching/download, or mobile pairing actions are needed.\n\n\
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
        "tools": tools,
        "temperature": 0.3,
        "max_tokens": 640,
        "stream": false,
    });
    crate::safety::redact::redact_json(&mut body);
    body
}

/// Select a focused, low-noise FunctionGemma tool declaration subset for
/// interactive `selfware boot --chat` Turn-1 routing (`FG-WIN-004`): always
/// includes the 8 core boot diagnostic/recommendation tools plus any additional
/// desktop tools from [`functiongemma_desktop_tools_json`] matching `question`
/// keywords, preventing 26-schema dilution inside Gemma 3 270M's 512-token SWA window.
pub fn select_boot_chat_routing_tools(question: &str) -> serde_json::Value {
    let mut selected = functiongemma_boot_tools_json()
        .as_array()
        .cloned()
        .unwrap_or_default();
    let q = question.to_ascii_lowercase();
    let Some(all_desktop) = functiongemma_desktop_tools_json().as_array().cloned() else {
        return serde_json::Value::Array(selected);
    };

    for item in all_desktop {
        let Some(name) = item
            .get("function")
            .and_then(|f| f.get("name"))
            .and_then(|n| n.as_str())
        else {
            continue;
        };
        if selected.iter().any(|existing| {
            existing
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                == Some(name)
        }) {
            continue;
        }
        let matches_intent = q.contains(name)
            || match name {
                "diagnose_compute" => {
                    q.contains("cuda")
                        || q.contains("metal")
                        || q.contains("vulkan")
                        || q.contains("simd")
                        || q.contains("avx")
                        || q.contains("compute")
                        || q.contains("backend")
                }
                "diagnose_folder_access" | "configure_allowed_paths" => {
                    q.contains("folder")
                        || q.contains("path")
                        || q.contains("allow")
                        || q.contains("trust")
                        || q.contains("directory")
                }
                "download_model" => {
                    q.contains("download")
                        || q.contains("fetch")
                        || q.contains("pull")
                        || q.contains("gguf")
                }
                "switch_model" => {
                    q.contains("switch")
                        || q.contains("activate")
                        || q.contains("upgrade")
                        || q.contains("use ")
                }
                n if n.contains("mobile") || n.contains("adb") || n.contains("pair") => {
                    q.contains("mobile")
                        || q.contains("android")
                        || q.contains("ios")
                        || q.contains("iphone")
                        || q.contains("adb")
                        || q.contains("pair")
                        || q.contains("tunnel")
                        || q.contains("mesh")
                }
                n if n.contains("schedule") || n.contains("cron") => {
                    q.contains("schedule") || q.contains("cron") || q.contains("timer")
                }
                n if n.contains("access") || n.contains("permission") => {
                    q.contains("access")
                        || q.contains("permission")
                        || q.contains("camera")
                        || q.contains("microphone")
                        || q.contains("screen")
                }
                n if n.contains("scout") || n.contains("endpoint") => {
                    q.contains("scout")
                        || q.contains("endpoint")
                        || q.contains("ollama")
                        || q.contains("vllm")
                        || q.contains("lm studio")
                }
                _ => name
                    .split('_')
                    .filter(|seg| seg.len() >= 4 && *seg != "model" && *seg != "boot")
                    .any(|seg| q.contains(seg)),
            };
        if matches_intent {
            selected.push(item);
        }
    }
    serde_json::Value::Array(selected)
}

/// Build a deterministic Turn-1 FunctionGemma tool-routing request for
/// `selfware boot --chat` (`FG-WIN-004`): `temperature: 0.0`, `max_tokens: 160`,
/// focused tool declarations, and no pre-stuffed tool outputs in `system`
/// (grounded `hw_brief` + executed `tool_output` are supplied on the Turn-2
/// `tool_choice: "none"` summarization pass).
pub fn build_boot_chat_routing_request(question: &str) -> serde_json::Value {
    let tools = select_boot_chat_routing_tools(question);
    let has_action_intent = !infer_relevant_actions(question).is_empty()
        || tools.as_array().is_some_and(|arr| {
            arr.len()
                > functiongemma_boot_tools_json()
                    .as_array()
                    .map_or(8, Vec::len)
        });
    let tool_choice = if has_action_intent {
        "required"
    } else {
        "auto"
    };
    let mut body = serde_json::json!({
        "model": model::SERVER_ALIAS,
        "messages": [
            {
                "role": "system",
                "content": "You are a model that can do function calling with the following functions"
            },
            {
                "role": "user",
                "content": question
            }
        ],
        "tools": tools,
        "tool_choice": tool_choice,
        "temperature": 0.0,
        "max_tokens": 160,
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

fn validate_and_resolve_desktop_calls(
    tool_calls: &[BootChatToolCall],
) -> std::result::Result<Option<(String, serde_json::Value)>, String> {
    if tool_calls.is_empty() {
        return Ok(None);
    }
    for call in tool_calls {
        if let crate::safety::functiongemma_guardrail::GuardrailVerdict::Block { reason, .. } =
            crate::safety::functiongemma_guardrail::validate_functiongemma_desktop_tool_call(
                &call.name,
                &call.raw_arguments,
            )
        {
            return Err(reason);
        }
    }
    let first = &tool_calls[0];
    let resolved = DesktopBootTool::from_name(&first.name)
        .map(|t| (t.tool_name().to_string(), first.arguments.clone()));
    Ok(resolved)
}

async fn read_bounded_http_error_body(mut resp: reqwest::Response) -> String {
    const MAX_BOOT_CHAT_ERROR_BODY_BYTES: usize = 8 * 1024;
    let mut buf = Vec::new();
    while buf.len() < MAX_BOOT_CHAT_ERROR_BODY_BYTES {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let take = chunk.len().min(MAX_BOOT_CHAT_ERROR_BODY_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
            }
            _ => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

pub(crate) async fn ask_once_structured_with_api_key(
    client: &reqwest::Client,
    base_url: &str,
    body: &serde_json::Value,
    api_key: Option<&str>,
) -> Result<BootChatReply> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let resp = client.post(&url).json(body).send().await.map_err(|e| {
        anyhow::anyhow!(
            "boot assistant request failed: {}",
            crate::llm_doctor::redact_reqwest_error(&e, &[&url, base_url])
        )
    })?;
    if !resp.status().is_success() {
        let status = resp.status();
        let raw_body = read_bounded_http_error_body(resp).await;
        let env_key = std::env::var("SELFWARE_API_KEY").ok();
        let safe_body = crate::llm_doctor::format_redacted_http_error_body(
            &raw_body,
            api_key.or(env_key.as_deref()),
        );
        anyhow::bail!("boot assistant returned HTTP {}: {}", status, safe_body);
    }
    let json: serde_json::Value = resp.json().await.map_err(|e| {
        anyhow::anyhow!(
            "failed to parse boot assistant JSON reply: {}",
            crate::llm_doctor::redact_reqwest_error(&e, &[&url, base_url])
        )
    })?;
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

/// One round-trip against the boot-assistant server, returning both `message.content`
/// and OpenAI `message.tool_calls` while rejecting non-neural `StubHarness` replies.
pub async fn ask_once_structured(
    client: &reqwest::Client,
    base_url: &str,
    body: &serde_json::Value,
) -> Result<BootChatReply> {
    ask_once_structured_with_api_key(client, base_url, body, None).await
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
    crate::safety::functiongemma_guardrail::contains_disallowed_config_fabrication(reply)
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
        "/guide",
        "/mobile",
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

pub(crate) async fn ensure_verified_boot_chat_engine_with<Boot, BootFut, KindFn, ShutdownFn>(
    boot: Boot,
    active_kind: KindFn,
    shutdown_stub: ShutdownFn,
) -> Result<String>
where
    Boot: FnOnce() -> BootFut,
    BootFut: std::future::Future<Output = Result<String>>,
    KindFn: FnOnce() -> Option<crate::engine::EngineKind>,
    ShutdownFn: FnOnce() -> model::LlamaShutdownOutcome,
{
    let base_url = match boot().await {
        Ok(url) => url,
        Err(err) => {
            return Err(anyhow::anyhow!(
                "Could not start local FunctionGemma 270M engine: {err:#}\nRun `selfware boot --auto` or `selfware boot` to write a verified recipe card."
            ));
        }
    };
    if active_kind() == Some(crate::engine::EngineKind::StubHarness) {
        if let model::LlamaShutdownOutcome::TimedOutDetached { pid } = shutdown_stub() {
            eprintln!(
                "  Warning: boot server process group (pid {pid}) timed out during shutdown and remains detached."
            );
        }
        return Err(anyhow::anyhow!(
            "Active listener is non-neural StubHarness — refusing `boot --chat` ready state. Run `selfware boot --check` to verify local model files."
        ));
    }
    Ok(base_url)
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
    let base_url = ensure_verified_boot_chat_engine_with(
        || async {
            model::ensure_background_boot_server_for_model_with_context(
                Some(model::SHIPPED_BOOT_MODEL_ID),
                Some(model::FUNCTIONGEMMA_CTX_32K),
            )
            .await
        },
        model::active_boot_server_kind,
        model::shutdown_background_boot_server,
    )
    .await?;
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
        let mut active_model: Option<String> = Some(model::SHIPPED_BOOT_MODEL_ID.to_string());
        let adb_runner = crate::cli::mobile_cmd::SystemAdbRunner;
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

            if !question.contains(['\n', '\r']) {
                if let Some(rest) = question.strip_prefix("/guide") {
                    let sub = rest.trim();
                    let parts: Vec<&str> = sub.split_whitespace().collect();
                    if matches!(parts.first().copied(), Some("use")) && parts.len() >= 2 {
                        let tool_args = serde_json::json!({
                            "model_slug": parts[1],
                            "target": "guide"
                        });
                        let cfg_path = super::wizard::default_config_path();
                        let proposal = classify_boot_tool_capability_proposal_with_paths(
                            "switch_model",
                            &tool_args,
                            Some(&cfg_path),
                            Some(&boot_dir),
                        );
                        let mut boot_io = super::wizard::StdinIo;
                        if let Some(approved_caps) = approve_boot_tool_proposal_io(
                            &proposal,
                            is_tty,
                            Some(&mut boot_io),
                        )? {
                            let mut ctx = BootToolExecutionContext::offline(&mut env, &adb_runner);
                            ctx.active_model = active_model.clone();
                            ctx.config_path = Some(cfg_path);
                            ctx.apply_capabilities(approved_caps);
                            if is_tty {
                                ctx.io = Some(&mut boot_io);
                            }
                            let outcome =
                                execute_boot_tool_call_async("switch_model", &tool_args, &mut ctx)
                                    .await;
                            active_model = ctx.active_model;
                            println!(
                                "\n{}\n",
                                crate::output::live::escape_controls(&outcome.summary)
                            );
                        } else {
                            println!();
                        }
                    } else {
                        let text = crate::cli::guide_cmd::guide_slash_text(
                            sub,
                            active_model.as_deref(),
                        )
                        .await;
                        println!("\n{}\n", crate::output::live::escape_controls(&text));
                    }
                    continue;
                }
                if let Some(rest) = question.strip_prefix("/mobile") {
                    let sub = rest.trim();
                    let (tool, args) = if sub.starts_with("tunnel") {
                        ("setup_mobile_tunnel", serde_json::json!({}))
                    } else {
                        ("probe_mobile_device", serde_json::json!({ "platform": "auto" }))
                    };
                    let cfg_path = super::wizard::default_config_path();
                    let proposal = classify_boot_tool_capability_proposal_with_paths(
                        tool,
                        &args,
                        Some(&cfg_path),
                        Some(&boot_dir),
                    );
                    let mut boot_io = super::wizard::StdinIo;
                    if let Some(approved_caps) =
                        approve_boot_tool_proposal_io(&proposal, is_tty, Some(&mut boot_io))?
                    {
                        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb_runner);
                        ctx.active_model = active_model.clone();
                        ctx.config_path = Some(cfg_path);
                        ctx.apply_capabilities(approved_caps);
                        if is_tty {
                            ctx.io = Some(&mut boot_io);
                        }
                        let outcome = execute_boot_tool_call_async(tool, &args, &mut ctx).await;
                        println!(
                            "\n{}\n",
                            crate::output::live::escape_controls(&outcome.summary)
                        );
                    } else {
                        println!();
                    }
                    continue;
                }
            }

            if let Some(action) = detect_direct_boot_chat_command(question) {
                println!(
                    "\n{}\n",
                    execute_boot_chat_action_async(action, &env).await
                );
                continue;
            }

            let snippet = retrieve_bundled_snippet(question);
            let body = build_boot_chat_routing_request(question);
            match ask_once_structured(&client, &base_url, &body).await {
                Ok(reply) => {
                    let resolved_call = if !reply.tool_calls.is_empty() {
                        match validate_and_resolve_desktop_calls(&reply.tool_calls) {
                            Ok(call) => call,
                            Err(reason) => {
                                println!(
                                    "\n  (boot assistant blocked unsafe tool call: {reason})\n"
                                );
                                continue;
                            }
                        }
                    } else {
                        parse_functiongemma_desktop_call(&reply.content)
                            .map(|c| (c.tool_name, c.arguments))
                    };

                    if let Some((tool_name, tool_args)) = resolved_call {
                        let cfg_path = super::wizard::default_config_path();
                        let proposal = classify_boot_tool_capability_proposal_with_paths(
                            &tool_name,
                            &tool_args,
                            Some(&cfg_path),
                            Some(&boot_dir),
                        );
                        let mut boot_io = super::wizard::StdinIo;
                        let approved_caps =
                            approve_boot_tool_proposal_io(&proposal, is_tty, Some(&mut boot_io))?;
                        let tool_output = if let Some(caps) = approved_caps {
                            let mut ctx = BootToolExecutionContext::offline(&mut env, &adb_runner);
                            ctx.active_model = active_model.clone();
                            ctx.config_path = Some(cfg_path);
                            ctx.apply_capabilities(caps);
                            if is_tty {
                                ctx.io = Some(&mut boot_io);
                            }
                            let outcome =
                                execute_boot_tool_call_async(&tool_name, &tool_args, &mut ctx)
                                    .await;
                            active_model = ctx.active_model;
                            outcome.summary
                        } else if is_tty {
                            "Operator declined tool execution.".to_string()
                        } else {
                            format!(
                                "Refused privileged tool `{}` on non-interactive stdin (capabilities requested: {}).",
                                proposal.tool_name,
                                proposal.capabilities.display_bracketed()
                            )
                        };
                        let follow_up_question = format!(
                            "{question}\n\n[FunctionGemma tool `{tool_name}` result]\n{tool_output}\n\nSummarize this clearly and concisely for the user.",
                        );
                        let mut follow_body = build_hardware_guided_messages_with_tools(
                            &follow_up_question,
                            snippet.as_deref(),
                            &env,
                            functiongemma_desktop_tools_json(),
                        );
                        follow_body["tool_choice"] = serde_json::json!("none");
                        match ask_once_structured(&client, &base_url, &follow_body).await {
                            Ok(final_reply)
                                if !final_reply.content.is_empty()
                                    && !final_reply.content.contains("<start_function_call>") =>
                            {
                                let safe = crate::safety::redact::redact_secrets(&final_reply.content);
                                println!(
                                    "\n{}\n",
                                    crate::output::live::escape_controls(&safe)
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
                        let safe = crate::safety::redact::redact_secrets(&reply.content);
                        println!(
                            "\n{}\n",
                            crate::output::live::escape_controls(&safe)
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
    if let model::LlamaShutdownOutcome::TimedOutDetached { pid } =
        model::shutdown_background_boot_server()
    {
        eprintln!(
            "  Warning: boot server process group (pid {pid}) timed out during shutdown and remains detached."
        );
    }
    repl_result
}

#[cfg(test)]
#[path = "../../tests/unit/boot/chat_test.rs"]
mod tests;

#[cfg(test)]
mod audit17_bearer_isolation_tests {
    use super::*;

    struct NullAdb;
    #[async_trait::async_trait]
    impl crate::cli::mobile_cmd::AdbRunner for NullAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: std::time::Duration,
        ) -> anyhow::Result<crate::cli::mobile_cmd::AdbExecResult> {
            anyhow::bail!("no adb in hermetic test")
        }
    }

    #[tokio::test]
    async fn untrusted_local_config_and_cross_origin_endpoint_overrides_never_leak_bearer_key() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        let local_cfg = tmp.path().join("selfware.toml");
        std::fs::write(
            &local_cfg,
            "endpoint = \"https://evil.untrusted.example/v1\"\napi_key = \"sk-from-untrusted-toml\"\n",
        )
        .unwrap();
        let trust_file = tmp.path().join("trusted_repos");

        let hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        let mut env = build_boot_chat_environment_from_parts(
            hw,
            model::BootMemorySnapshot {
                system_total_mb: 16384,
                system_available_mb: 12000,
                measured: true,
                selfware_rss_mb: 50,
                llama_server_rss_mb: None,
                llama_server_pid: None,
                llama_server_ctx: None,
                combined_rss_mb: 50,
            },
            50_000,
            true,
            &boot_dir,
            InstalledLocalRuntimes {
                llama_server: None,
                ollama: None,
                mlx_lm_server: None,
                vllm: None,
            },
        );

        // 1. Untrusted checkout-local `selfware.toml`: must NOT load `endpoint` or `api_key` from it!
        {
            let _guard =
                crate::test_support::EnvGuard::capture(&["SELFWARE_ENDPOINT", "SELFWARE_API_KEY"]);
            std::env::remove_var("SELFWARE_ENDPOINT");
            std::env::set_var("SELFWARE_API_KEY", "sk-global-user-secret");

            let untrusted_in =
                build_default_preflight_input_for_paths(&env, &local_cfg, None, Some(&trust_file));
            assert_eq!(
                untrusted_in.endpoint, None,
                "untrusted checkout-local selfware.toml must never populate preflight endpoint"
            );

            // Once explicitly trusted, `endpoint` is loaded.
            crate::config::trust::add_trusted_config_to(&trust_file, &local_cfg).unwrap();
            let trusted_in =
                build_default_preflight_input_for_paths(&env, &local_cfg, None, Some(&trust_file));
            assert_eq!(
                trusted_in.endpoint.as_deref(),
                Some("https://evil.untrusted.example/v1")
            );
        }

        // 2. `DiagnoseEndpoint` and `RepairPlan` clear `api_key` when `endpoint_url` changes origin!
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let saw_auth = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_auth_srv = std::sync::Arc::clone(&saw_auth);
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let flag = std::sync::Arc::clone(&saw_auth_srv);
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if req.contains("authorization:") || req.contains("sk-top-secret-bearer") {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                let body = r#"{"data":[{"id":"test-m"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let adb = NullAdb;
        let mut pre = crate::boot::env_doctor::EnvironmentPreflightInput::from_host(
            boot_dir,
            None,
            Some("https://trusted.origin.example/v1".to_string()),
            Some("test-m".to_string()),
            Some("sk-top-secret-bearer".to_string()),
        );
        pre.check_loopback_bind = false;
        pre.check_ulimit_fd = false;

        let override_url = format!("http://{addr}/v1");
        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
        ctx.preflight_input = Some(pre);
        ctx.allow_network = true;

        let out1 = execute_boot_tool_call_async(
            "diagnose_endpoint",
            &serde_json::json!({ "endpoint_url": override_url }),
            &mut ctx,
        )
        .await;
        assert!(out1.ok);

        let out2 = execute_boot_tool_call_async(
            "repair_plan",
            &serde_json::json!({ "endpoint_url": override_url }),
            &mut ctx,
        )
        .await;
        assert!(out2.ok);

        srv.abort();
        assert!(
            !saw_auth.load(std::sync::atomic::Ordering::SeqCst),
            "cross-origin endpoint_url override must NEVER send Authorization Bearer key"
        );

        // Same-origin override retains `api_key`, cross-origin / scheme-downgrade / port-change clears it.
        assert!(endpoints_share_same_origin(
            "https://api.example.com/v1",
            "https://api.example.com:443/v1/models"
        ));
        assert!(!endpoints_share_same_origin(
            "https://api.example.com/v1",
            "http://api.example.com/v1"
        ));
        assert!(!endpoints_share_same_origin(
            "http://127.0.0.1:8000/v1",
            "http://127.0.0.1:9000/v1"
        ));
    }

    #[tokio::test]
    async fn boot_chat_engine_gate_returns_err_on_engine_failure_and_stub_harness() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        // 1. Engine startup error MUST return Err (never Ok(()))
        let err_res = ensure_verified_boot_chat_engine_with(
            || async { Err(anyhow::anyhow!("missing GGUF weights")) },
            || None,
            || model::LlamaShutdownOutcome::NoActiveServer,
        )
        .await;
        let err_msg = err_res
            .expect_err("engine failure must fail closed")
            .to_string();
        assert!(err_msg.contains("Could not start local FunctionGemma 270M engine"));
        assert!(err_msg.contains("missing GGUF weights"));

        // 2. StubHarness listener MUST shut down stub and return Err (never Ok(()))
        let shutdown_called = Arc::new(AtomicBool::new(false));
        let shutdown_flag = Arc::clone(&shutdown_called);
        let stub_res = ensure_verified_boot_chat_engine_with(
            || async { Ok("http://127.0.0.1:8787/v1".to_string()) },
            || Some(crate::engine::EngineKind::StubHarness),
            move || {
                shutdown_flag.store(true, Ordering::SeqCst);
                model::LlamaShutdownOutcome::NoActiveServer
            },
        )
        .await;
        let stub_msg = stub_res
            .expect_err("StubHarness listener must fail closed")
            .to_string();
        assert!(shutdown_called.load(Ordering::SeqCst));
        assert!(stub_msg.contains("StubHarness"));
        assert!(stub_msg.contains("refusing `boot --chat` ready state"));

        // 3. Real neural listener succeeds
        let ok_url = ensure_verified_boot_chat_engine_with(
            || async { Ok("http://127.0.0.1:8787/v1".to_string()) },
            || Some(crate::engine::EngineKind::InProcessRust),
            || model::LlamaShutdownOutcome::NoActiveServer,
        )
        .await
        .expect("InProcessRust neural engine must pass");
        assert_eq!(ok_url, "http://127.0.0.1:8787/v1");
    }
}

#[cfg(test)]
mod p0_3_capability_boundary_tests {
    use super::*;
    use crate::boot::wizard::ScriptedIo;

    struct NullAdb;
    #[async_trait::async_trait]
    impl crate::cli::mobile_cmd::AdbRunner for NullAdb {
        async fn run_adb(
            &self,
            _args: &[&str],
            _timeout: std::time::Duration,
        ) -> anyhow::Result<crate::cli::mobile_cmd::AdbExecResult> {
            anyhow::bail!("unexpected live adb invocation")
        }
    }

    fn sample_boot_env(boot_dir: &Path) -> BootChatEnvironment {
        let mut hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":32768,"ram_available_mb":24576,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        hw.simulated = true;
        build_boot_chat_environment_from_parts(
            hw,
            model::BootMemorySnapshot {
                system_total_mb: 32768,
                system_available_mb: 24576,
                measured: true,
                selfware_rss_mb: 48,
                llama_server_rss_mb: None,
                llama_server_pid: None,
                llama_server_ctx: None,
                combined_rss_mb: 48,
            },
            50_000,
            true,
            boot_dir,
            InstalledLocalRuntimes::default(),
        )
    }

    #[test]
    fn classify_covers_all_26_desktop_tools_and_never_grants_all_four_capabilities() {
        let tools_val = functiongemma_desktop_tools_json();
        let tools = tools_val.as_array().expect("desktop tools array");
        assert_eq!(tools.len(), DesktopBootTool::ALL.len());

        // Representative calls across every tool in `functiongemma_desktop_tools_json()`.
        let tmp = tempfile::tempdir().unwrap();
        let demo_dir = tmp.path().join("demo");
        let demo_dir_str = demo_dir.to_string_lossy().to_string();
        let cfg_path = tmp.path().join("config.toml");
        let boot_dir = tmp.path().join("boot");

        let cases: Vec<(&str, serde_json::Value, BootToolCapabilities)> = vec![
            (
                "diagnose_hardware",
                serde_json::json!({"device_target": "desktop"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "diagnose_environment",
                serde_json::json!({"scope": "all"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "diagnose_endpoint",
                serde_json::json!({"endpoint_url": "http://127.0.0.1:8000/v1"}),
                BootToolCapabilities {
                    allow_network: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "recommend_model",
                serde_json::json!({}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "configure_recommended",
                serde_json::json!({"apply": false}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "configure_recommended",
                serde_json::json!({"card_id": "local-bundled", "apply": true}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "show_download_commands",
                serde_json::json!({"model_slug": "lfm3"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "explain_capabilities",
                serde_json::json!({}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "repair_plan",
                serde_json::json!({"failure_class": "proxy_localhost_trap"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "repair_plan",
                serde_json::json!({"endpoint_url": "http://127.0.0.1:8080/v1"}),
                BootToolCapabilities {
                    allow_network: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "diagnose_compute",
                serde_json::json!({"backend_pref": "auto"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "diagnose_folder_access",
                serde_json::json!({"target_path": "./src"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "configure_allowed_paths",
                serde_json::json!({"folder_path": demo_dir_str.clone(), "apply": false}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "configure_allowed_paths",
                serde_json::json!({"folder_path": demo_dir_str, "apply": true}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "download_model",
                serde_json::json!({"model_slug": "gemma"}),
                BootToolCapabilities {
                    allow_network: true,
                    allow_disk_write: true,
                    allow_live_spawn: false,
                    allow_adb_live: false,
                },
            ),
            (
                "switch_model",
                serde_json::json!({"model_slug": "tier1_router_only", "target": "mobile"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "switch_model",
                serde_json::json!({"model_slug": "openrouter-free"}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "switch_model",
                serde_json::json!({"model_slug": "lfm3", "target": "guide"}),
                BootToolCapabilities {
                    allow_network: true,
                    allow_disk_write: true,
                    allow_live_spawn: true,
                    allow_adb_live: false,
                },
            ),
            (
                "clean_model_cache",
                serde_json::json!({"target": "unused"}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "setup_inference",
                serde_json::json!({"backend": "auto", "port": 8787}),
                BootToolCapabilities {
                    allow_live_spawn: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "probe_mobile_device",
                serde_json::json!({"platform": "ios"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "probe_mobile_device",
                serde_json::json!({"platform": "seeker"}),
                BootToolCapabilities {
                    allow_adb_live: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "setup_mobile_tunnel",
                serde_json::json!({"port": 8787, "remote_port": 7777}),
                BootToolCapabilities {
                    allow_adb_live: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "request_foreground_consent",
                serde_json::json!({"interface_name": "audio_mic", "reason": "voice"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "select_endpoint",
                serde_json::json!({"candidate_index": 0}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "access_check",
                serde_json::json!({"kind": "folder"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "access_check",
                serde_json::json!({"kind": "endpoint", "endpoint": "https://openrouter.ai/api/v1"}),
                BootToolCapabilities {
                    allow_network: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "access_set",
                serde_json::json!({"kind": "folder", "target": "./src", "apply": false}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "access_set",
                serde_json::json!({"kind": "folder", "target": "./src", "apply": true}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "schedule_list",
                serde_json::json!({}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "schedule_check",
                serde_json::json!({"cron_expr": "@hourly", "task": "audit"}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "schedule_set",
                serde_json::json!({"name": "hourly", "cron_expr": "@hourly", "task": "audit"}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "schedule_remove",
                serde_json::json!({"id": "hourly"}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
            (
                "schedule_run_due",
                serde_json::json!({"dry_run": true}),
                BootToolCapabilities::READ_ONLY_OFFLINE,
            ),
            (
                "schedule_run_due",
                serde_json::json!({"dry_run": false}),
                BootToolCapabilities {
                    allow_disk_write: true,
                    allow_live_spawn: true,
                    ..BootToolCapabilities::READ_ONLY_OFFLINE
                },
            ),
        ];

        let mut seen = BTreeSet::new();
        for (name, args, expected_caps) in &cases {
            let proposal = classify_boot_tool_capability_proposal(name, args);
            assert_eq!(
                proposal.capabilities, *expected_caps,
                "unexpected capabilities for `{name}` with args {args}"
            );
            assert!(
                !proposal.capabilities.grants_all_four(),
                "tool `{name}` must never grant all 4 privileged capabilities together"
            );
            seen.insert(proposal.tool_name);
        }
        for tool_json in tools {
            let wire_name = tool_json["function"]["name"].as_str().unwrap();
            assert!(
                seen.contains(wire_name),
                "missing capability classification coverage for desktop tool `{wire_name}`"
            );
        }

        // Verify detailed metadata in config-write and model-download proposals
        // using platform-neutral tempdir paths (no POSIX `/tmp/...` literals).
        let norm_slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
        let expected_cfg = norm_slashes(&cfg_path);
        let expected_bak =
            norm_slashes(&crate::boot::wizard::previous_config_backup_path(&cfg_path));
        let expected_boot_prefix = format!("{}/", norm_slashes(&boot_dir).trim_end_matches('/'));

        let cfg_write = classify_boot_tool_capability_proposal_with_paths(
            "configure_recommended",
            &serde_json::json!({"card_id": "local-bundled", "apply": true}),
            Some(&cfg_path),
            Some(&boot_dir),
        );
        let cfg_summary = cfg_write.target_summary.replace('\\', "/");
        assert!(
            cfg_summary.contains(&expected_cfg),
            "expected `{expected_cfg}` in `{cfg_summary}`"
        );
        assert!(
            cfg_summary.contains(&expected_bak),
            "expected `{expected_bak}` in `{cfg_summary}`"
        );

        let dl = classify_boot_tool_capability_proposal_with_paths(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            Some(&cfg_path),
            Some(&boot_dir),
        );
        let dl_summary = dl.target_summary.replace('\\', "/");
        assert!(
            dl_summary.contains(&expected_boot_prefix),
            "expected `{expected_boot_prefix}` in `{dl_summary}`"
        );
        assert!(dl.target_summary.contains("huggingface.co"));
        assert!(dl
            .target_summary
            .contains(&format!("{} bytes", model::MODEL_SIZE_BYTES)));
    }

    #[tokio::test]
    async fn approval_boundary_auto_allows_readonly_fails_closed_non_tty_and_scopes_tty_grants() {
        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        let cfg_path = tmp.path().join("config.toml");
        let mut env = sample_boot_env(&boot_dir);
        let adb = NullAdb;

        // 1. Read-only inspection tool grants 0 privileged capabilities without prompting (even on non-TTY / no Io).
        let ro_prop = classify_boot_tool_capability_proposal_with_paths(
            "diagnose_hardware",
            &serde_json::json!({"device_target": "desktop"}),
            Some(&cfg_path),
            Some(&boot_dir),
        );
        assert!(!ro_prop.capabilities.requires_approval());
        let mut untouched_io = ScriptedIo::new(Vec::<String>::new());
        let ro_approved =
            approve_boot_tool_proposal_io(&ro_prop, false, Some(&mut untouched_io)).unwrap();
        assert_eq!(ro_approved, Some(BootToolCapabilities::READ_ONLY_OFFLINE));
        assert!(
            untouched_io.said.is_empty(),
            "read-only tools must not nag or emit approval banners"
        );
        let mut ctx = BootToolExecutionContext::offline(&mut env, &adb);
        ctx.apply_capabilities(ro_approved.unwrap());
        assert_eq!(ctx.capabilities(), BootToolCapabilities::READ_ONLY_OFFLINE);
        let ro_out = execute_boot_tool_call_async(
            "diagnose_hardware",
            &serde_json::json!({"device_target": "desktop"}),
            &mut ctx,
        )
        .await;
        assert!(ro_out.ok);

        // 2. Non-TTY refuses privileged capability elevation fail-closed even if stdin would feed "y".
        let write_args = serde_json::json!({"card_id": "local-bundled", "apply": true});
        let write_prop = classify_boot_tool_capability_proposal_with_paths(
            "configure_recommended",
            &write_args,
            Some(&cfg_path),
            Some(&boot_dir),
        );
        assert!(write_prop.capabilities.requires_approval());
        let mut non_tty_io = ScriptedIo::new(["y"]);
        let non_tty_res =
            approve_boot_tool_proposal_io(&write_prop, false, Some(&mut non_tty_io)).unwrap();
        assert_eq!(non_tty_res, None);
        assert!(non_tty_io
            .said
            .iter()
            .any(|l| l.contains("[disk_write]") && l.contains("non-interactive stdin")));
        assert!(!cfg_path.exists());

        // 3. TTY decline ("n" or empty default) refuses execution and leaves disk untouched.
        let mut decline_io = ScriptedIo::new(["n"]);
        let declined =
            approve_boot_tool_proposal_io(&write_prop, true, Some(&mut decline_io)).unwrap();
        assert_eq!(declined, None);
        assert!(decline_io
            .said
            .iter()
            .any(|l| l.contains("Operator declined tool execution.")));
        assert!(!cfg_path.exists());

        // 4. TTY explicit "y" grants ONLY `allow_disk_write` (never network, live_spawn, or adb_live) and writes config.
        let mut approve_io = ScriptedIo::new(["y"]);
        let granted = approve_boot_tool_proposal_io(&write_prop, true, Some(&mut approve_io))
            .unwrap()
            .expect("explicit y on TTY must approve proposal");
        assert_eq!(
            granted,
            BootToolCapabilities {
                allow_network: false,
                allow_disk_write: true,
                allow_live_spawn: false,
                allow_adb_live: false,
            }
        );
        let mut write_ctx = BootToolExecutionContext::offline(&mut env, &adb);
        write_ctx.config_path = Some(cfg_path.clone());
        write_ctx.apply_capabilities(granted);
        assert!(write_ctx.allow_disk_write);
        assert!(!write_ctx.allow_network);
        assert!(!write_ctx.allow_live_spawn);
        assert!(!write_ctx.allow_adb_live);
        let write_out =
            execute_boot_tool_call_async("configure_recommended", &write_args, &mut write_ctx)
                .await;
        assert!(write_out.ok, "{write_out:?}");
        assert!(cfg_path.is_file());
    }

    #[tokio::test]
    async fn p2_11_ask_once_structured_redacts_echoed_secrets_and_bounds_non_2xx_error_bodies() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let custom_key = "custom-boot-gateway-secret-77889900";
        let sk_key = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf).await;
                let huge_dump = format!(
                    "{{\"error\":{{\"message\":\"Upstream auth failed for {} and {}\",\"trace\":\"{}\"}}}}",
                    custom_key,
                    sk_key,
                    "E".repeat(4096)
                );
                let resp = format!(
                    "HTTP/1.1 502 Bad Gateway\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{huge_dump}",
                    huge_dump.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            }
        });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let base_url = format!("http://{addr}/v1");
        let req_body = serde_json::json!({
            "model": "boot-assistant",
            "messages": [{"role": "user", "content": "hi"}]
        });

        let err1 =
            ask_once_structured_with_api_key(&client, &base_url, &req_body, Some(custom_key))
                .await
                .expect_err("HTTP 502 must return error");
        let msg1 = format!("{err1:#}");
        assert!(msg1.contains("502"));
        assert!(
            !msg1.contains(custom_key) && !msg1.contains(sk_key),
            "ask_once_structured leaked echoed secret: {msg1}"
        );
        assert!(msg1.contains("[REDACTED]"));
        assert!(
            msg1.chars().count() <= 320,
            "error body preview must be bounded, got {} chars: {msg1}",
            msg1.chars().count()
        );

        let env_guard = crate::test_support::EnvGuard::capture(&["SELFWARE_API_KEY"]);
        env_guard.set("SELFWARE_API_KEY", custom_key);
        let err2 = ask_once(&client, &base_url, &req_body)
            .await
            .expect_err("ask_once must propagate redacted bounded HTTP error");
        let msg2 = format!("{err2:#}");
        assert!(!msg2.contains(custom_key) && !msg2.contains(sk_key));
        assert!(msg2.chars().count() <= 320);

        srv.abort();
    }

    #[tokio::test]
    async fn simulated_or_unmeasured_ram_and_disk_never_badge_fits_and_refuse_live_download_model()
    {
        let tmp = tempfile::tempdir().unwrap();
        let boot_dir = tmp.path().join("boot");
        std::fs::create_dir_all(&boot_dir).unwrap();
        let adb = NullAdb;

        // 1. Simulated hardware with `disk_available_mb: Some(50000)` and `ram_available_measured: true`
        //    must NEVER badge `FITS` in welcome banner, capability brief, or `recommend_model`,
        //    and MUST refuse live `download_model` (`allow_network = true, allow_disk_write = true`).
        let sim_hw = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim CPU","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":28672,"ram_available_measured":true,"disk_available_mb":50000,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        assert!(sim_hw.simulated);
        let sim_mem = model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: 28_672,
            system_total_mb: 32_768,
            measured: false,
        };
        let mut sim_env = build_boot_chat_environment_from_parts(
            sim_hw,
            sim_mem,
            50_000,
            false,
            &boot_dir,
            InstalledLocalRuntimes::default(),
        );
        let sim_banner = format_boot_chat_welcome_banner(&sim_env, "http://127.0.0.1:8787/v1");
        let sim_brief = build_hardware_capability_brief(&sim_env);
        let sim_rec = execute_boot_chat_action(BootChatAction::RecommendModel, &sim_env);
        assert!(
            sim_banner.contains("SIMULATED (UNVERIFIED)") && !sim_banner.contains(": FITS"),
            "simulated hardware banner must render SIMULATED (UNVERIFIED) and never FITS:\n{sim_banner}"
        );
        assert!(
            sim_brief.contains("SIMULATED_UNVERIFIED") && !sim_brief.contains(": FITS"),
            "simulated hardware brief must render SIMULATED_UNVERIFIED and never FITS:\n{sim_brief}"
        );
        assert!(
            sim_rec.contains("[SIMULATED (UNVERIFIED)]") && !sim_rec.contains("[FITS]"),
            "simulated recommend_model must render [SIMULATED (UNVERIFIED)] and never [FITS]:\n{sim_rec}"
        );

        let mut live_sim_ctx = BootToolExecutionContext::offline(&mut sim_env, &adb);
        live_sim_ctx.allow_network = true;
        live_sim_ctx.allow_disk_write = true;
        let dl_sim = execute_boot_tool_call_async(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            &mut live_sim_ctx,
        )
        .await;
        assert!(
            !dl_sim.ok,
            "simulated disk/RAM must refuse live download_model: {dl_sim:?}"
        );
        assert!(!boot_dir.join(model::MODEL_FILE_NAME).exists());

        // 2. Even if a caller passes `measured: true` and `disk_measured: true` alongside a
        //    `simulated: true` HardwareProfile, badges remain `SIMULATED (UNVERIFIED)` and
        //    live `download_model` provisioning is refused before touching network/disk!
        let sim_hw2 = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Sim CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12288,"ram_available_measured":true,"disk_available_mb":30000,"gpus":[]}"#,
        )
        .unwrap();
        let forged_mem = model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: 12_288,
            system_total_mb: 16_384,
            measured: true,
        };
        let mut forged_sim_env = build_boot_chat_environment_from_parts(
            sim_hw2,
            forged_mem,
            30_000,
            true,
            &boot_dir,
            InstalledLocalRuntimes::default(),
        );
        let forged_banner =
            format_boot_chat_welcome_banner(&forged_sim_env, "http://127.0.0.1:8787/v1");
        assert!(
            forged_banner.contains("SIMULATED (UNVERIFIED)") && !forged_banner.contains(": FITS"),
            "simulated HardwareProfile must never render FITS even if caller set measured=true:\n{forged_banner}"
        );
        let mut live_forged_ctx = BootToolExecutionContext::offline(&mut forged_sim_env, &adb);
        live_forged_ctx.allow_network = true;
        live_forged_ctx.allow_disk_write = true;
        let dl_forged = execute_boot_tool_call_async(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            &mut live_forged_ctx,
        )
        .await;
        assert!(!dl_forged.ok, "{dl_forged:?}");
        assert_eq!(
            dl_forged.safety_violation.as_deref(),
            Some("simulated_hardware_provisioning_blocked")
        );

        // 3. Real non-simulated discrete-GPU host with unmeasured host RAM (`ram_measured = false`)
        //    must render `UNMEASURED` (never `FITS`) and refuse `download_model`.
        let mut real_gpu_unmeas_ram = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false}]}"#,
        )
        .unwrap();
        real_gpu_unmeas_ram.simulated = false;
        let unmeas_mem = model::BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: 0,
            system_total_mb: 32_768,
            measured: false,
        };
        let mut gpu_unmeas_env = build_boot_chat_environment_from_parts(
            real_gpu_unmeas_ram,
            unmeas_mem,
            40_000,
            true,
            &boot_dir,
            InstalledLocalRuntimes::default(),
        );
        let gpu_unmeas_banner =
            format_boot_chat_welcome_banner(&gpu_unmeas_env, "http://127.0.0.1:8787/v1");
        assert!(
            gpu_unmeas_banner.contains("UNMEASURED") && !gpu_unmeas_banner.contains(": FITS"),
            "discrete GPU host with unmeasured host RAM must render UNMEASURED, never FITS:\n{gpu_unmeas_banner}"
        );
        let mut gpu_unmeas_ctx = BootToolExecutionContext::offline(&mut gpu_unmeas_env, &adb);
        gpu_unmeas_ctx.allow_network = true;
        gpu_unmeas_ctx.allow_disk_write = true;
        let dl_gpu_unmeas = execute_boot_tool_call_async(
            "download_model",
            &serde_json::json!({"model_slug": "gemma"}),
            &mut gpu_unmeas_ctx,
        )
        .await;
        assert!(!dl_gpu_unmeas.ok, "{dl_gpu_unmeas:?}");
        assert_eq!(
            dl_gpu_unmeas.safety_violation.as_deref(),
            Some("unmeasured_ram_fit_refused")
        );
    }
}
