//! Canonical 51-state (`U_START` + 50 lifecycle states) / 124-transition harness & inference state machine
//! (`selfware-harness-inference-state-machine`, `https://selfware.design/`),
//! deterministic per-state remediation solver (`StateSolution`), exact
//! byte-budget model upgrade scorecard, and hardware-grounded resource
//! recommendations.
//!
//! Strict `AGENTS.md` Rules 3 & 4 invariants:
//! - Every simulated or synthetic resource recommendation explicitly sets
//!   `simulated: true` and `measurement_source = "simulated_scenario"` or
//!   `"simulated_hardware_profile"`, never masquerading as measured hardware.
//! - All memory & context-ceiling math uses exact byte formulas
//!   (`weight_bytes + recurrent_state_bytes + kv_bytes + runtime_scratch_bytes`
//!   via [`crate::engine::kv_cache::measure_kv_bytes`] and
//!   [`crate::engine::kv_cache::measure_recurrent_state_bytes`]), never `0.18`
//!   or `3/4` heuristics.
//! - All prompt/guidance token counts go through
//!   [`crate::token_count::estimate_content_tokens`].

use std::collections::{BTreeSet, VecDeque};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::model::{
    BONSAI_27B_MODEL_ID, BONSAI_27B_MODEL_SIZE_BYTES, INKLING_2_MINI_MODEL_ID,
    INKLING_2_MINI_MODEL_SIZE_BYTES, LFM3_1GB_MODEL_SIZE_BYTES, LFM3_LOOPED_MODEL_ID,
    LFM3_LOOPED_MODEL_SIZE_BYTES, MODEL_SIZE_BYTES,
};
use super::sim::SimScenarioState;
use crate::engine::hardware_probe::HardwareProfile;
use crate::engine::kv_cache::{
    measure_kv_bytes, measure_recurrent_state_bytes, KvLayerSpec, KvPrecision,
};
use crate::supervision::run_supervisor::CascadeTier;
use crate::token_count::estimate_content_tokens;

/// Standard free-disk cushion (4 GiB = 4,096 MiB) required before model downloads.
pub const STANDARD_DISK_RESERVE_MB: u64 = 4_096;

/// Dev/CI free-disk floor (200 GiB = 204,800 MiB) enforced by `scripts/disk_guard.sh`.
pub const DEV_CI_DISK_RESERVE_MB: u64 = 204_800;

/// Exact context-window ladder probed when solving for `N_ctx_max`.
pub const CONTEXT_TIER_LADDER: &[usize] = &[4096, 8192, 16384, 32768, 49152, 65536, 131072, 262144];

/// Architectural plane of a state-machine node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatePlane {
    User,
    Harness,
    Engine,
    Coupled,
}

impl StatePlane {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Harness => "harness",
            Self::Engine => "engine",
            Self::Coupled => "coupled",
        }
    }
}

/// Garden health classification for a state-machine node or runtime monitor sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GardenStatus {
    Unmeasured,
    Grow,
    Bloom,
    Wilt,
    Frost,
}

impl GardenStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unmeasured => "UNMEASURED",
            Self::Grow => "GROW",
            Self::Bloom => "BLOOM",
            Self::Wilt => "WILT",
            Self::Frost => "FROST",
        }
    }
}

/// 5-stage measured coding-readiness evidence ladder (`P0.3`, `AGENTS.md` Rules 3 & 4),
/// plus [`Self::Unmeasured`] when neither endpoint nor engine has been probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessEvidenceLevel {
    /// Unknown / unprobed evidence — renders `"unmeasured"` / `"UNMEASURED"`, never `Bloom` or green.
    #[default]
    Unmeasured,
    /// No backend/model configuration has been written or discovered.
    Unconfigured,
    /// Config TOML exists on disk (or was just written), or is shadowed, without live endpoint verification.
    ConfigWrittenUnverified,
    /// `/v1/models` and a live non-stub completion probe succeeded.
    EndpointVerified,
    /// A live tool-call invocation round-trip succeeded against the served model.
    ToolUseVerified,
    /// A deterministic read-only workspace task round-trip succeeded with grounded output.
    FirstTaskVerified,
}

impl ReadinessEvidenceLevel {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Unmeasured => "unmeasured",
            Self::Unconfigured => "unconfigured",
            Self::ConfigWrittenUnverified => "config_written_unverified",
            Self::EndpointVerified => "endpoint_verified",
            Self::ToolUseVerified => "tool_use_verified",
            Self::FirstTaskVerified => "first_task_verified",
        }
    }

    pub const fn badge_str(&self) -> &'static str {
        match self {
            Self::Unmeasured => "UNMEASURED",
            Self::Unconfigured => "UNCONFIGURED",
            Self::ConfigWrittenUnverified => "CONFIG_WRITTEN_UNVERIFIED",
            Self::EndpointVerified => "ENDPOINT_VERIFIED",
            Self::ToolUseVerified => "TOOL_USE_VERIFIED",
            Self::FirstTaskVerified => "FIRST_TASK_VERIFIED",
        }
    }

    /// Returns `true` ONLY when full 5-stage coding readiness (`FirstTaskVerified`) is proven.
    pub const fn is_coding_ready(&self) -> bool {
        matches!(self, Self::FirstTaskVerified)
    }

    /// Monotonic rank across the 5 measured configuration stages (`0..=4`), or `None` when [`Self::Unmeasured`].
    pub const fn rank(&self) -> Option<u8> {
        match self {
            Self::Unmeasured => None,
            Self::Unconfigured => Some(0),
            Self::ConfigWrittenUnverified => Some(1),
            Self::EndpointVerified => Some(2),
            Self::ToolUseVerified => Some(3),
            Self::FirstTaskVerified => Some(4),
        }
    }
}

impl std::fmt::Display for ReadinessEvidenceLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Precedence shadowing diagnosis when a config file is written while a higher-precedence
/// checkout-local `selfware.toml` or `SELFWARE_*` environment override is active (`P0.2`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigShadowReport {
    pub written_path: std::path::PathBuf,
    pub effective_config_path: Option<std::path::PathBuf>,
    pub shadowed: bool,
    pub shadowed_by: Vec<String>,
    pub remediation_commands: Vec<String>,
}

/// Actor triggering a state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionActor {
    User,
    Harness,
    Engine,
    Environment,
}

impl TransitionActor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Harness => "harness",
            Self::Engine => "engine",
            Self::Environment => "environment",
        }
    }
}

/// Recommended network posture for a state and hardware/connectivity environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPosture {
    SovereignOffline,
    LocalLoopback,
    LanTunnel,
    CloudKeyed,
}

impl NetworkPosture {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SovereignOffline => "sovereign_offline",
            Self::LocalLoopback => "local_loopback",
            Self::LanTunnel => "lan_tunnel",
            Self::CloudKeyed => "cloud_keyed",
        }
    }
}

/// Canonical definition of one state in the 51-state (`U_START` + 50 lifecycle states) harness/inference graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StateMachineState {
    pub id: &'static str,
    pub label: &'static str,
    pub plane: StatePlane,
    pub phase: &'static str,
    pub garden_status: GardenStatus,
    pub terminal: bool,
    pub description: &'static str,
    pub observables: &'static [&'static str],
    pub remediation_hint: Option<&'static str>,
}

/// Canonical definition of one directed transition (`T01`..`T124`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StateMachineTransition {
    pub id: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub trigger: &'static str,
    pub actor: TransitionActor,
    pub guard: &'static str,
    pub side_effects: &'static [&'static str],
    pub reversible: bool,
}

/// Actionable five-theme remediation and Phi time/policy strategy for one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StateSolution {
    pub state_id: &'static str,
    pub find_good_model_strategy: &'static str,
    pub test_model_strategy: &'static str,
    pub keep_user_active_strategy: &'static str,
    pub self_heal_offline_strategy: &'static str,
    pub phi_time_policy_hook: &'static str,
    pub recommended_tools: &'static [&'static str],
    pub next_transitions: &'static [&'static str],
}

/// Per-state system resource recommendation separating measured hardware probes
/// from simulated scenario evaluations (`AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRecommendation {
    pub state_id: String,
    pub memory_target_mb: u64,
    pub memory_min_mb: u64,
    pub memory_action: String,
    pub disk_reserve_mb: u64,
    #[serde(default)]
    pub disk_measured: bool,
    pub disk_action: String,
    pub compute_tier: CascadeTier,
    pub max_parallel_agents: usize,
    pub compute_action: String,
    pub network_mode: NetworkPosture,
    pub network_action: String,
    pub recommended_model_id: String,
    pub context_length: usize,
    pub simulated: bool,
    pub measurement_source: String,
    pub prompt_token_estimate: usize,
}

/// Exact byte-budget upgrade assessment for one candidate local model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostUpgradeCandidate {
    pub model_id: String,
    pub tier_label: String,
    pub weight_bytes: u64,
    pub recurrent_state_bytes: u64,
    pub kv_bytes: u64,
    pub runtime_scratch_bytes: u64,
    pub total_required_bytes: u64,
    pub total_required_mb: u64,
    pub kv_precision: String,
    pub target_context: usize,
    pub max_safe_context: Option<usize>,
    pub fits_memory: bool,
    pub fits_standard_disk: bool,
    pub fits_dev_ci_disk: bool,
    pub verdict: String,
}

/// Concrete host upgrade scorecard grounded in measured (or explicitly simulated)
/// memory and disk availability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostUpgradeScorecard {
    pub usable_memory_bytes: Option<u64>,
    pub usable_memory_mb: Option<u64>,
    pub disk_available_mb: Option<u64>,
    pub disk_measured: bool,
    pub standard_disk_reserve_mb: u64,
    pub dev_ci_disk_reserve_mb: u64,
    pub dev_ci_mode: bool,
    pub simulated: bool,
    pub measurement_source: String,
    pub candidates: Vec<HostUpgradeCandidate>,
}

/// All 51 states (`U_START` + 50 lifecycle states) of `selfware-harness-inference-state-machine`.
pub const STATES: &[StateMachineState] = &[
    StateMachineState {
        id: "U_START",
        label: "User Entry",
        plane: StatePlane::User,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Developer lands on selfware.design or GitHub with a local-first or hybrid coding task.",
        observables: &["no selfware binary on PATH or fresh project workspace"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "H_INSTALL_METHOD_SELECT",
        label: "Select Install Path",
        plane: StatePlane::User,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "User chooses between prebuilt release binary, crates.io cargo install, source build, or Docker container.",
        observables: &["curl release tarball", "cargo install selfware", "git clone + cargo build", "docker run"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "H_INSTALL_NATIVE_DEP_FAIL",
        label: "Native Build Dependency Failure",
        plane: StatePlane::Harness,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Cargo/source compilation fails due to missing OS libraries (libssl-dev, pkg-config, cmake, libdbus-1-dev, libxcb* or xcap failure on headless/proot/Termux environments).",
        observables: &["cargo exit code 101", "pkg-config failed to find openssl/xcb/dbus", "xcap target unsupported"],
        remediation_hint: Some("Install native dev headers, switch to prebuilt release binary, or build inside an Ubuntu/container environment."),
    },
    StateMachineState {
        id: "H_INSTALL_FEATURE_FOOTGUN",
        label: "Unsafe or Broken Feature Flag Build",
        plane: StatePlane::Harness,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "User built with --all-features instead of default or --features extras, pulling in live-endpoint integration tests or unintended hot-reload surface.",
        observables: &["integration/system-tests feature active", "hot-reload enabled unexpectedly"],
        remediation_hint: Some("Rebuild with default features or --features extras."),
    },
    StateMachineState {
        id: "H_INSTALL_DOCKER_NET_ISOLATED",
        label: "Docker Loopback Isolation",
        plane: StatePlane::Coupled,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Selfware runs inside Docker, but http://localhost:8000/v1 resolves to the container loopback rather than the host inference server.",
        observables: &["Connection refused to 127.0.0.1 inside container", "host engine confirmed alive on host shell"],
        remediation_hint: Some("Run container with --network host (Linux) or point endpoint at http://host.docker.internal:<port>/v1."),
    },
    StateMachineState {
        id: "H_INSTALL_BINARY_OK",
        label: "Harness Binary Installed",
        plane: StatePlane::Harness,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "selfware binary executes cleanly and responds to --version and --help.",
        observables: &["selfware --version returns 0"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "H_HW_PROBE_LLMFIT",
        label: "Hardware & Model Fit Probe",
        plane: StatePlane::Harness,
        phase: "onboarding_and_install",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Inspecting GPU VRAM, multi-GPU topology, Apple unified RAM, and CPU cores via llmfit recommend --json or selfware boot --cards.",
        observables: &["VRAM/RAM budget scored against 4-tier cohort", "candidate quant + context length computed"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_STRATEGY_SELECT",
        label: "Inference Topology Selection",
        plane: StatePlane::User,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "User chooses Local Engine (vLLM, SGLang, llama.cpp, Ollama, LM Studio), Remote LAN/Tunnel GPU box, or Cloud OpenAI-compatible provider (e.g., OpenRouter).",
        observables: &["topology choice: local | remote | cloud"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_LOCAL_DRIVER_OR_RUNTIME_FAIL",
        label: "GPU Driver or Engine Fork Mismatch",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "CUDA/ROCm/Metal runtime unavailable, driver version mismatch, or standard llama.cpp invoked on specialized weights (e.g., PrismML PTQ1_0 ternary GGUF requiring PrismML-Eng/llama.cpp).",
        observables: &["CUDA driver version insufficient", "unknown ggml tensor type / unsupported quant", "engine exits non-zero"],
        remediation_hint: Some("Match engine fork/runtime to weight format or fall back to Ollama/cloud."),
    },
    StateMachineState {
        id: "E_LOCAL_WEIGHT_DOWNLOADING",
        label: "Acquiring Model Weights",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Pulling safetensors, FP8, AWQ, GGUF, or PTQ1_0 shards from Hugging Face or Ollama registry.",
        observables: &["active network I/O", "disk footprint increasing", "checksum verification"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_LOCAL_BOOT_WEIGHT_OOM",
        label: "Weight Load OOM",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Model weights alone exceed physical VRAM or unified memory during engine initialization.",
        observables: &["torch.cuda.OutOfMemoryError during model load", "ggml_backend_cuda_buffer_type_alloc_buffer failed"],
        remediation_hint: Some("Drop to a lower quantization/tier via llmfit plan, enable tensor parallelism across GPUs, or switch to cloud/remote."),
    },
    StateMachineState {
        id: "E_LOCAL_BOOT_KV_OOM",
        label: "KV Cache Allocation OOM",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Weights fit in VRAM, but requested context window (32K-1M) or concurrency KV pool overflows remaining memory.",
        observables: &["No available memory for the cache blocks", "ValueError: max_model_len exceeds KV cache capacity"],
        remediation_hint: Some("Quantize KV cache (q8_0/fp8), lower --max-model-len, or reduce --gpu-memory-utilization / max-num-seqs."),
    },
    StateMachineState {
        id: "E_LOCAL_PORT_CONFLICT",
        label: "Local Server Port Conflict",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Default inference port (8000, 30000, 11434, 1234) is already bound by another service or orphaned engine process.",
        observables: &["Address already in use (EADDRINUSE)"],
        remediation_hint: Some("Kill stale process or rebind server --port and update selfware.toml endpoint."),
    },
    StateMachineState {
        id: "E_LOCAL_WARMING_UP",
        label: "Engine Cold Start & Graph Capture",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Inference process is alive but loading shards, compiling FlashAttention/Triton kernels, or capturing CUDA graphs.",
        observables: &["HTTP 503 Service Unavailable", "connection refused transiently", "GPU utilization spiking before port opens"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_LOCAL_CPU_OFFLOAD_THRASH",
        label: "Partial Offload / PCIe Thrash",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Engine booted by spilling layers to system RAM; endpoint works but generation runs at 1-4 tok/s, threatening multi-turn agent timeouts.",
        observables: &["prefill > 60s", "decode < 4 tok/s", "high host RAM + PCIe bus saturation"],
        remediation_hint: Some("Pick a smaller quant/model that fits 100% in VRAM or increase harness request timeout."),
    },
    StateMachineState {
        id: "E_LOCAL_SERVING_READY",
        label: "Local Engine Ready",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Local OpenAI-compatible server is listening, weights and KV cache are resident, and /v1/models responds 200 OK.",
        observables: &["GET /v1/models returns 200", "healthy tok/s headroom"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_REMOTE_TUNNEL_UNREACHABLE",
        label: "Remote GPU / Tunnel Unreachable",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Self-hosted remote workstation (LAN, Tailscale, WireGuard, ngrok) is unreachable due to rotated tunnel URL, firewall drop, DNS failure, or TLS handshake error.",
        observables: &["DNS NXDOMAIN", "TCP timeout", "HTTP 502/504 Bad Gateway", "TLS certificate error"],
        remediation_hint: Some("Verify tunnel/VPN daemon, check remote engine health, and update endpoint URL."),
    },
    StateMachineState {
        id: "E_REMOTE_SERVING_READY",
        label: "Remote Self-Hosted Engine Ready",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Remote GPU node responds over LAN/VPN/tunnel with valid TLS and OpenAI-compatible /v1 API.",
        observables: &["GET <remote>/v1/models returns 200"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "E_CLOUD_KEY_MISSING_OR_INVALID",
        label: "Cloud Auth Missing or Rejected",
        plane: StatePlane::Coupled,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Cloud endpoint (e.g., OpenRouter) called without SELFWARE_API_KEY / api_key or with a revoked/malformed token.",
        observables: &["[FAIL] api_key present", "HTTP 401 Unauthorized", "HTTP 403 Forbidden"],
        remediation_hint: Some("Export SELFWARE_API_KEY=\"sk-or-...\" or set api_key in ~/.config/selfware/config.toml with chmod 600."),
    },
    StateMachineState {
        id: "E_CLOUD_TIER_OR_POLICY_ERROR",
        label: "Cloud Billing or Data Policy Block",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Authenticated request rejected due to missing :free suffix with zero balance (402) or account privacy setting disallowing free-tier prompt logging (404).",
        observables: &["HTTP 402 Payment Required", "HTTP 404 No endpoints found matching your data policy"],
        remediation_hint: Some("Append :free to free-tier model slug, adjust provider data policy, or add credits."),
    },
    StateMachineState {
        id: "E_CLOUD_SERVING_READY",
        label: "Cloud Endpoint Ready",
        plane: StatePlane::Engine,
        phase: "engine_provisioning",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Cloud OpenAI-compatible endpoint authenticated and accepting requests.",
        observables: &["[PASS] api_key present", "endpoint reachable"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "H_CONFIG_BOOTSTRAP",
        label: "Config Generation & Binding",
        plane: StatePlane::Harness,
        phase: "configuration_and_binding",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Writing ~/.config/selfware/config.toml or project ./selfware.toml via deterministic recipe cards (selfware boot --cards / FunctionGemma router) or manual edit.",
        observables: &["endpoint, model, max_tokens, context_length, [agent], [safety] populated"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "H_CONFIG_PROVENANCE_SHADOW",
        label: "Config Precedence Shadowing",
        plane: StatePlane::Harness,
        phase: "configuration_and_binding",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "A stale project ./selfware.toml, parent directory config, or exported shell env var silently overrides the config file the user just edited.",
        observables: &["selfware config show reveals unexpected source file/env var", "requests hit wrong endpoint or stale model"],
        remediation_hint: Some("Run selfware config show to inspect key-by-key provenance and remove or align the shadowing override."),
    },
    StateMachineState {
        id: "H_CONFIG_SECRET_PERMS_UNSAFE",
        label: "Overly Permissive Secret File",
        plane: StatePlane::Harness,
        phase: "configuration_and_binding",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Plaintext api_key stored inside config.toml with group/world-readable permissions or inside a git-tracked project directory.",
        observables: &["mode != 0600 on config with api_key", "selfware.toml not in .gitignore"],
        remediation_hint: Some("Move key to SELFWARE_API_KEY env var or run chmod 600 ~/.config/selfware/config.toml."),
    },
    StateMachineState {
        id: "H_CONFIG_URL_PATH_MALFORMED",
        label: "Malformed API Base URL",
        plane: StatePlane::Coupled,
        phase: "configuration_and_binding",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Endpoint URL omits /v1 (e.g. http://localhost:8000 instead of http://localhost:8000/v1) or duplicates /chat/completions.",
        observables: &["HTTP 404 Not Found on /chat/completions", "HTML page returned instead of JSON"],
        remediation_hint: Some("Set endpoint to the OpenAI-compatible /v1 base path."),
    },
    StateMachineState {
        id: "C_DOCTOR_RUNNING",
        label: "Mechanical Verification (llm-doctor)",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Running selfware llm-doctor to mechanically verify config syntax, auth, endpoint reachability, served model ID, context budget, and live tool-call roundtrip.",
        observables: &["probe sequence: config -> auth -> /v1/models -> completion -> tool_call"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "C_DOCTOR_MODEL_SLUG_MISMATCH",
        label: "Model Identifier Mismatch",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Engine is reachable, but configured model slug does not match the engine's served model ID (--served-model-name, HuggingFace repo ID, or Ollama tag).",
        observables: &["HTTP 404 model not found", "[FAIL] model listed in /v1/models"],
        remediation_hint: Some("Copy exact model id printed by selfware llm-doctor /v1/models into selfware.toml."),
    },
    StateMachineState {
        id: "C_DOCTOR_TOOL_PARSER_MISMATCH",
        label: "Native Tool-Calling Protocol Mismatch",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Harness sends OpenAI tools payload (native_function_calling = true), but vLLM/SGLang was started without --enable-auto-tool-choice and --tool-call-parser (or wrong parser for model family).",
        observables: &["HTTP 400 auto tool choice requires --enable-auto-tool-choice", "tool_calls array empty while raw JSON leaks into content"],
        remediation_hint: Some("Restart engine with matching tool-call parser flags (e.g. qwen25/hermes) or toggle native_function_calling = false."),
    },
    StateMachineState {
        id: "C_DOCTOR_XML_TOOL_PARSE_FAIL",
        label: "XML Tool Dialect Parse Failure",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "With native_function_calling = false, model wraps XML tool calls in markdown fences, truncates closing tags, or hallucinates an unsupported schema.",
        observables: &["[FAIL] tool-calling test", "XML parser extracted 0 valid invocations"],
        remediation_hint: Some("Enable native_function_calling = true if engine supports it, or apply a built-in model profile for Qwen3.5/Kimi/DeepSeek."),
    },
    StateMachineState {
        id: "C_DOCTOR_CONTEXT_UNDERPROVISIONED",
        label: "Context Window / Budget Mismatch",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Configured max_tokens exceeds engine max_model_len (causing HTTP 400), or engine context is <32K causing silent prompt/tool truncation on multi-file repos.",
        observables: &["HTTP 400 max_tokens exceeds maximum context length", "[WARN] effective context < 32768"],
        remediation_hint: Some("Align max_tokens and context_length in selfware.toml with engine max_model_len (>=32K recommended for SAB/agentic runs)."),
    },
    StateMachineState {
        id: "C_COUPLED_BLOOM_READY",
        label: "Verified Coupled Workshop (BLOOM)",
        plane: StatePlane::Coupled,
        phase: "verification_llm_doctor",
        garden_status: GardenStatus::Bloom,
        terminal: false,
        description: "All selfware llm-doctor mechanical invariants pass; harness, config provenance, and inference backend are synchronized.",
        observables: &["[PASS] api_key", "[PASS] endpoint reachable", "[PASS] model verified", "[PASS] tool calling"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_SESSION_INTERACTIVE_TUI",
        label: "Interactive TUI / Chat Session",
        plane: StatePlane::Coupled,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Bloom,
        terminal: false,
        description: "Developer collaborates in selfware chat / TUI dashboard; harness runs Plan->Execute / PDVR cognitive loop with streaming tokens.",
        observables: &["TUI dashboard active", "PDVR phase indicator", "token budget telemetry"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_SESSION_HEADLESS_CI",
        label: "Headless One-Shot / CI Run",
        plane: StatePlane::Coupled,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Non-interactive selfware -p \"...\" or benchmark/CI execution with deterministic policy bounds and strict exit codes.",
        observables: &["stdout structured logs", "no TTY prompt", "timeout and step budgets active"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_SWARM_MULTI_AGENT_ACTIVE",
        label: "Multi-Agent Swarm Execution",
        plane: StatePlane::Coupled,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Up to 16 concurrent role-specialized agents issue parallel batched completions against the inference engine and shared workspace.",
        observables: &["N concurrent in-flight HTTP streams", "elevated engine KV cache utilization", "role coordinator active"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_EVOLUTION_MUTATION_GATE",
        label: "Evolution Engine Self-Modification",
        plane: StatePlane::Harness,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Evolution engine proposes patches restricted to [evolution] allowlisted source files and gates survival on cargo check + cargo test.",
        observables: &["candidate patch generated", "cargo check + cargo test fitness gate running"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_TOOL_EXEC_AND_VERIFY",
        label: "Tool Invocation & Workspace Verification",
        plane: StatePlane::Harness,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Harness executes parsed tool calls (file edits, search, git, LSP, MCP, cargo/pytest) and captures stdout/stderr back into working memory.",
        observables: &["tool dispatch latency", "diff applied", "test runner exit status"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "R_SAFETY_SENTINEL_BLOCKED",
        label: "Safety Guardian Intervention",
        plane: StatePlane::Harness,
        phase: "execution_and_agency",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Path guardian or command sentinel intercepts an attempted read/write on denied_paths (**/.env, **/secrets/**, outside allowed_paths) or destructive shell command.",
        observables: &["tool call rejected by [safety] policy", "protected grove warning logged"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_REASONING_BUDGET_EXHAUSTED",
        label: "Reasoning Token Exhaustion",
        plane: StatePlane::Coupled,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Thinking model (e.g. Qwen3.5 / DeepSeek-R1 style) spends the entire max_tokens allocation inside <think>...</think> and hits finish_reason=length with empty content and zero tool calls.",
        observables: &["finish_reason == length", "reasoning_content non-empty", "content == '' and tool_calls == []"],
        remediation_hint: Some("Increase max_tokens, lower reasoning effort, or inject concise-plan prompt constraint."),
    },
    StateMachineState {
        id: "F_CONTEXT_PRESSURE_OVERFLOW",
        label: "Context Window Saturation / Overflow",
        plane: StatePlane::Coupled,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Accumulated file reads, compiler logs, and multi-turn diffs approach or exceed token_budget/context_length, triggering attention degradation or HTTP 400.",
        observables: &["prompt_tokens > 0.85 * context_length", "HTTP 400 context_length_exceeded", "attention drift"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_LOOP_OSCILLATION_STALL",
        label: "Agent Oscillation / Edit Loop Stall",
        plane: StatePlane::Coupled,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Agent repeatedly alternates between two broken edits or invokes identical failing tool calls without reducing error count.",
        observables: &["repeating tool-call fingerprint", "high diff churn with zero test delta", "loop_control detector tripped"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_STREAM_TIMEOUT_OR_PROXY_DROP",
        label: "SSE Stream Hang or Proxy Disconnect",
        plane: StatePlane::Engine,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Long prompt prefill, slow shared free-tier generation, or ngrok/nginx idle timeout terminates the chunked SSE response mid-generation.",
        observables: &["unexpected EOF during SSE stream", "reqwest timeout error", "partial JSON tool arguments"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_CLOUD_RATE_LIMIT_429",
        label: "Upstream Rate Limit / Capacity Throttle",
        plane: StatePlane::Engine,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Cloud provider (especially OpenRouter :free shared capacity or burst swarm calls) throttles requests with HTTP 429 or severe queuing.",
        observables: &["HTTP 429 Too Many Requests", "Retry-After header present", "tok/s collapses to <2"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_ENGINE_MIDTASK_CRASH_FROST",
        label: "Mid-Task Engine Crash (FROST)",
        plane: StatePlane::Engine,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Frost,
        terminal: false,
        description: "Inference server dies mid-task due to dynamic KV OOM under swarm concurrency, CUDA illegal memory access, thermal shutdown, SIGKILL, or remote host reboot.",
        observables: &["TCP connection reset / ECONNREFUSED mid-run", "engine process exited with signal 9/11", "GPU Xid error"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "F_VERIFY_OR_EVOLUTION_FAIL",
        label: "Verification / Compilation / CI Gate Failed",
        plane: StatePlane::Harness,
        phase: "degradation_and_faults",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Code edits fail cargo check, unit/integration tests, SAB benchmark checks, or headless CI assertions.",
        observables: &["test suite non-zero exit", "compiler diagnostics captured", "SAB score < threshold"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "P_CHECKPOINT_SEED_SAVED",
        label: "Checkpoint Seed Persisted",
        plane: StatePlane::Harness,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Harness flushes task plan, working memory, and tool state into a durable checkpoint seed on disk so work survives FROST crashes.",
        observables: &["checkpoint seed written atomically", "resume handle printed"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "P_SELF_HEAL_BACKOFF_RETRY",
        label: "Self-Healing Backoff & Concurrency Shed",
        plane: StatePlane::Harness,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Error classifier distinguishes transient transport/429/timeout faults from hard errors, applies exponential backoff with jitter, and sheds swarm concurrency.",
        observables: &["retry attempt k/N scheduled", "backoff delay with jitter", "concurrency cap reduced"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "P_MEMORY_COMPACTION",
        label: "Working Memory Consolidation",
        plane: StatePlane::Harness,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Harness prunes verbose tool outputs, summarizes prior PDVR cycles, and refreshes key file anchors to restore context headroom and break attention collapse.",
        observables: &["prompt token count reduced", "pinned goal + active diff retained"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "P_BACKEND_FAILOVER_SWITCH",
        label: "Inference Backend Failover",
        plane: StatePlane::Coupled,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Grow,
        terminal: false,
        description: "Switching endpoint/model profile to a standby backend (e.g., local crash -> OpenRouter cloud; cloud 429 -> local llama.cpp/vLLM) before resuming from checkpoint seed.",
        observables: &["active profile switched", "re-verification required via llm-doctor"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "P_EVOLUTION_ROLLBACK",
        label: "Evolution Candidate Rollback",
        plane: StatePlane::Harness,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Wilt,
        terminal: false,
        description: "Failed self-improvement mutation is cleanly reverted via git/worktree rollback so the harness binary never degrades.",
        observables: &["working tree restored to last green commit", "failed mutation logged to offline policy replay"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "T_TASK_BLOOM_COMPLETE",
        label: "Task Complete (BLOOM)",
        plane: StatePlane::Coupled,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Bloom,
        terminal: true,
        description: "Edits verified, test suite passes, optional commit created, and harness exits cleanly with status 0.",
        observables: &["BLOOM status", "exit code 0", "all tests green"],
        remediation_hint: None,
    },
    StateMachineState {
        id: "T_ABORTED_OR_ESCALATED",
        label: "Halted / Escalated to Human",
        plane: StatePlane::User,
        phase: "recovery_and_persistence",
        garden_status: GardenStatus::Frost,
        terminal: true,
        description: "Retry budget, step cap, or unrecoverable policy/hardware failure reached; harness exits non-zero with diagnostic trace and resumable checkpoint seed.",
        observables: &["non-zero exit code", "llm-doctor hint + checkpoint seed path printed"],
        remediation_hint: None,
    },
];

/// All 124 transitions (`T01`..`T124`) of `selfware-harness-inference-state-machine`.
pub const TRANSITIONS: &[StateMachineTransition] = &[
    StateMachineTransition { id: "T01", from: "U_START", to: "H_INSTALL_METHOD_SELECT", trigger: "user:begin_install", actor: TransitionActor::User, guard: "selfware binary not installed", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T02", from: "U_START", to: "H_CONFIG_BOOTSTRAP", trigger: "user:open_existing_install", actor: TransitionActor::User, guard: "selfware already on PATH", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T03", from: "H_INSTALL_METHOD_SELECT", to: "H_INSTALL_BINARY_OK", trigger: "cli:download_prebuilt_or_cargo_ok", actor: TransitionActor::User, guard: "arch matches and native deps present", side_effects: &["write /usr/local/bin/selfware or ~/.cargo/bin/selfware"], reversible: true },
    StateMachineTransition { id: "T04", from: "H_INSTALL_METHOD_SELECT", to: "H_INSTALL_NATIVE_DEP_FAIL", trigger: "fault:cargo_native_dep_missing", actor: TransitionActor::Environment, guard: "missing libssl-dev, cmake, libdbus-1-dev, libxcb*, or incompatible xcap target", side_effects: &["partial target/ build artifacts"], reversible: true },
    StateMachineTransition { id: "T05", from: "H_INSTALL_METHOD_SELECT", to: "H_INSTALL_FEATURE_FOOTGUN", trigger: "user:cargo_build_all_features", actor: TransitionActor::User, guard: "--all-features passed instead of default or --features extras", side_effects: &["hot-reload and live-endpoint test features compiled"], reversible: true },
    StateMachineTransition { id: "T06", from: "H_INSTALL_METHOD_SELECT", to: "H_INSTALL_DOCKER_NET_ISOLATED", trigger: "user:docker_run_default_bridge", actor: TransitionActor::User, guard: "container started without --network host while targeting local host engine", side_effects: &["isolated container network namespace"], reversible: true },
    StateMachineTransition { id: "T07", from: "H_INSTALL_NATIVE_DEP_FAIL", to: "H_INSTALL_BINARY_OK", trigger: "user:install_deps_or_switch_prebuilt", actor: TransitionActor::User, guard: "apt/brew deps installed or prebuilt tarball downloaded", side_effects: &["selfware installed on PATH"], reversible: true },
    StateMachineTransition { id: "T08", from: "H_INSTALL_FEATURE_FOOTGUN", to: "H_INSTALL_BINARY_OK", trigger: "cli:cargo_build_release_default_or_extras", actor: TransitionActor::User, guard: "clean build with supported feature set", side_effects: &["replace binary"], reversible: true },
    StateMachineTransition { id: "T09", from: "H_INSTALL_DOCKER_NET_ISOLATED", to: "H_INSTALL_BINARY_OK", trigger: "user:fix_docker_host_networking", actor: TransitionActor::User, guard: "restart container with --network host or host.docker.internal", side_effects: &["container can route to host port"], reversible: true },
    StateMachineTransition { id: "T10", from: "H_INSTALL_BINARY_OK", to: "H_HW_PROBE_LLMFIT", trigger: "cli:llmfit_recommend_or_boot_cards", actor: TransitionActor::User, guard: "user wants hardware-matched local model sizing", side_effects: &["collect GPU VRAM, RAM, CPU profile"], reversible: true },
    StateMachineTransition { id: "T11", from: "H_INSTALL_BINARY_OK", to: "E_STRATEGY_SELECT", trigger: "user:skip_hw_probe", actor: TransitionActor::User, guard: "user already knows target local/remote/cloud engine", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T12", from: "H_HW_PROBE_LLMFIT", to: "E_STRATEGY_SELECT", trigger: "harness:emit_tier_recommendation", actor: TransitionActor::Harness, guard: "hardware profile scored against model tiers", side_effects: &["recommended quant and context ceiling computed"], reversible: true },
    StateMachineTransition { id: "T13", from: "E_STRATEGY_SELECT", to: "E_LOCAL_DRIVER_OR_RUNTIME_FAIL", trigger: "fault:runtime_or_fork_incompatible", actor: TransitionActor::Environment, guard: "local GPU chosen but CUDA/ROCm broken or wrong llama.cpp fork for PTQ1_0", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T14", from: "E_STRATEGY_SELECT", to: "E_LOCAL_WEIGHT_DOWNLOADING", trigger: "user:pull_local_model", actor: TransitionActor::User, guard: "local engine chosen and model not cached locally", side_effects: &["download weights to HF/Ollama cache"], reversible: true },
    StateMachineTransition { id: "T15", from: "E_STRATEGY_SELECT", to: "E_LOCAL_SERVING_READY", trigger: "user:attach_running_local_engine", actor: TransitionActor::User, guard: "vLLM/SGLang/llama.cpp/Ollama already running and healthy", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T16", from: "E_STRATEGY_SELECT", to: "E_REMOTE_TUNNEL_UNREACHABLE", trigger: "fault:remote_endpoint_unreachable", actor: TransitionActor::Environment, guard: "remote GPU box chosen but VPN/ngrok/firewall fails", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T17", from: "E_STRATEGY_SELECT", to: "E_REMOTE_SERVING_READY", trigger: "user:attach_remote_gpu_node", actor: TransitionActor::User, guard: "remote OpenAI-compatible endpoint responds 200", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T18", from: "E_STRATEGY_SELECT", to: "E_CLOUD_KEY_MISSING_OR_INVALID", trigger: "fault:cloud_key_unset_or_401", actor: TransitionActor::Environment, guard: "OpenRouter/cloud selected without valid SELFWARE_API_KEY", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T19", from: "E_STRATEGY_SELECT", to: "E_CLOUD_SERVING_READY", trigger: "user:configure_cloud_provider", actor: TransitionActor::User, guard: "valid cloud API key exported and tier permitted", side_effects: &["SELFWARE_API_KEY present in env"], reversible: true },
    StateMachineTransition { id: "T20", from: "E_LOCAL_DRIVER_OR_RUNTIME_FAIL", to: "E_LOCAL_WEIGHT_DOWNLOADING", trigger: "user:fix_driver_or_build_matching_fork", actor: TransitionActor::User, guard: "CUDA/ROCm fixed or PrismML-Eng/llama.cpp built", side_effects: &["working inference runtime installed"], reversible: true },
    StateMachineTransition { id: "T21", from: "E_LOCAL_DRIVER_OR_RUNTIME_FAIL", to: "E_STRATEGY_SELECT", trigger: "user:pivot_to_cloud_or_remote", actor: TransitionActor::User, guard: "user abandons local GPU bring-up", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T22", from: "E_LOCAL_WEIGHT_DOWNLOADING", to: "E_LOCAL_BOOT_WEIGHT_OOM", trigger: "fault:vram_oom_weight_load", actor: TransitionActor::Engine, guard: "weight size > available VRAM/unified RAM", side_effects: &["engine process terminates"], reversible: true },
    StateMachineTransition { id: "T23", from: "E_LOCAL_WEIGHT_DOWNLOADING", to: "E_LOCAL_BOOT_KV_OOM", trigger: "fault:vram_oom_kv_cache", actor: TransitionActor::Engine, guard: "weights fit but requested context KV blocks exceed remaining VRAM", side_effects: &["engine process terminates"], reversible: true },
    StateMachineTransition { id: "T24", from: "E_LOCAL_WEIGHT_DOWNLOADING", to: "E_LOCAL_PORT_CONFLICT", trigger: "fault:eaddrinuse", actor: TransitionActor::Environment, guard: "chosen TCP port already bound", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T25", from: "E_LOCAL_WEIGHT_DOWNLOADING", to: "E_LOCAL_WARMING_UP", trigger: "engine:start_server_init", actor: TransitionActor::Engine, guard: "weights verified on disk and port free", side_effects: &["allocate VRAM and begin CUDA graph capture"], reversible: true },
    StateMachineTransition { id: "T26", from: "E_LOCAL_BOOT_WEIGHT_OOM", to: "H_HW_PROBE_LLMFIT", trigger: "user:downsize_quant_or_model_tier", actor: TransitionActor::User, guard: "select smaller quant (e.g. IQ4_XS/AWQ/PTQ1_0) via llmfit plan", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T27", from: "E_LOCAL_BOOT_WEIGHT_OOM", to: "E_STRATEGY_SELECT", trigger: "user:switch_remote_or_cloud", actor: TransitionActor::User, guard: "hardware insufficient for target model", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T28", from: "E_LOCAL_BOOT_KV_OOM", to: "E_LOCAL_WARMING_UP", trigger: "user:reduce_context_or_quantize_kv", actor: TransitionActor::User, guard: "restart engine with lower --max-model-len or q8_0/fp8 KV cache", side_effects: &["engine relaunched with smaller KV pool"], reversible: true },
    StateMachineTransition { id: "T29", from: "E_LOCAL_PORT_CONFLICT", to: "E_LOCAL_WARMING_UP", trigger: "user:free_or_rebind_port", actor: TransitionActor::User, guard: "stale daemon stopped or alternate --port chosen", side_effects: &["engine bound to free port"], reversible: true },
    StateMachineTransition { id: "T30", from: "E_LOCAL_WARMING_UP", to: "E_LOCAL_SERVING_READY", trigger: "engine:health_check_200", actor: TransitionActor::Engine, guard: "CUDA graphs captured, KV cache resident, full GPU offload", side_effects: &["OpenAI /v1 HTTP server accepting traffic"], reversible: true },
    StateMachineTransition { id: "T31", from: "E_LOCAL_WARMING_UP", to: "E_LOCAL_CPU_OFFLOAD_THRASH", trigger: "engine:booted_with_ram_spill", actor: TransitionActor::Engine, guard: "some layers spilled to CPU RAM causing <4 tok/s", side_effects: &["degraded throughput"], reversible: true },
    StateMachineTransition { id: "T32", from: "E_LOCAL_WARMING_UP", to: "E_LOCAL_BOOT_KV_OOM", trigger: "fault:late_kv_allocation_oom", actor: TransitionActor::Engine, guard: "OOM triggered during warmup profiling pass", side_effects: &["engine exits"], reversible: true },
    StateMachineTransition { id: "T33", from: "E_LOCAL_CPU_OFFLOAD_THRASH", to: "H_HW_PROBE_LLMFIT", trigger: "user:select_smaller_vram_resident_model", actor: TransitionActor::User, guard: "user rejects slow CPU spill speed", side_effects: &["stop thrashing engine"], reversible: true },
    StateMachineTransition { id: "T34", from: "E_LOCAL_CPU_OFFLOAD_THRASH", to: "H_CONFIG_BOOTSTRAP", trigger: "user:accept_slow_local_throughput", actor: TransitionActor::User, guard: "user proceeds with extended timeouts", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T35", from: "E_LOCAL_SERVING_READY", to: "H_CONFIG_BOOTSTRAP", trigger: "user:bind_local_endpoint", actor: TransitionActor::User, guard: "local server listening on /v1", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T36", from: "E_REMOTE_TUNNEL_UNREACHABLE", to: "E_REMOTE_SERVING_READY", trigger: "user:repair_tunnel_or_firewall", actor: TransitionActor::User, guard: "VPN/ngrok/TLS restored and /v1/models reachable", side_effects: &["updated remote URL"], reversible: true },
    StateMachineTransition { id: "T37", from: "E_REMOTE_TUNNEL_UNREACHABLE", to: "E_STRATEGY_SELECT", trigger: "user:abandon_remote_node", actor: TransitionActor::User, guard: "remote GPU offline; switch local or cloud", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T38", from: "E_REMOTE_SERVING_READY", to: "H_CONFIG_BOOTSTRAP", trigger: "user:bind_remote_endpoint", actor: TransitionActor::User, guard: "remote server reachable", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T39", from: "E_CLOUD_KEY_MISSING_OR_INVALID", to: "E_CLOUD_SERVING_READY", trigger: "user:export_valid_api_key", actor: TransitionActor::User, guard: "SELFWARE_API_KEY exported and accepted", side_effects: &["auth credential available in process env"], reversible: true },
    StateMachineTransition { id: "T40", from: "E_CLOUD_KEY_MISSING_OR_INVALID", to: "E_CLOUD_TIER_OR_POLICY_ERROR", trigger: "fault:http_402_or_404_policy", actor: TransitionActor::Engine, guard: "key accepted but credits=0 without :free slug or data policy blocks free tier", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T41", from: "E_CLOUD_TIER_OR_POLICY_ERROR", to: "E_CLOUD_SERVING_READY", trigger: "user:fix_free_slug_policy_or_credits", actor: TransitionActor::User, guard: "model slug/account policy aligned", side_effects: &["update model slug in config"], reversible: true },
    StateMachineTransition { id: "T42", from: "E_CLOUD_TIER_OR_POLICY_ERROR", to: "E_STRATEGY_SELECT", trigger: "user:switch_local_engine", actor: TransitionActor::User, guard: "user declines cloud policy/billing requirements", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T43", from: "E_CLOUD_SERVING_READY", to: "H_CONFIG_BOOTSTRAP", trigger: "user:bind_cloud_endpoint", actor: TransitionActor::User, guard: "cloud auth ready", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T44", from: "H_CONFIG_BOOTSTRAP", to: "H_CONFIG_PROVENANCE_SHADOW", trigger: "fault:shadowing_toml_or_env_detected", actor: TransitionActor::Harness, guard: "project ./selfware.toml or env var overrides newly written global config", side_effects: &["effective config diverges from user expectation"], reversible: true },
    StateMachineTransition { id: "T45", from: "H_CONFIG_BOOTSTRAP", to: "H_CONFIG_SECRET_PERMS_UNSAFE", trigger: "fault:world_readable_api_key_toml", actor: TransitionActor::Harness, guard: "api_key written to TOML with mode != 0600 or inside tracked git repo", side_effects: &["secret exposure warning"], reversible: true },
    StateMachineTransition { id: "T46", from: "H_CONFIG_BOOTSTRAP", to: "H_CONFIG_URL_PATH_MALFORMED", trigger: "fault:missing_v1_suffix", actor: TransitionActor::User, guard: "endpoint omits /v1 or appends /chat/completions redundantly", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T47", from: "H_CONFIG_BOOTSTRAP", to: "C_DOCTOR_RUNNING", trigger: "cli:selfware_llm_doctor", actor: TransitionActor::User, guard: "config written via recipe card or manual edit", side_effects: &["begin live probe against configured endpoint"], reversible: true },
    StateMachineTransition { id: "T48", from: "H_CONFIG_PROVENANCE_SHADOW", to: "C_DOCTOR_RUNNING", trigger: "cli:selfware_config_show_and_reconcile", actor: TransitionActor::User, guard: "conflicting env var unset or project TOML updated", side_effects: &["effective config matches intended backend"], reversible: true },
    StateMachineTransition { id: "T49", from: "H_CONFIG_SECRET_PERMS_UNSAFE", to: "C_DOCTOR_RUNNING", trigger: "user:chmod_600_or_move_to_env", actor: TransitionActor::User, guard: "secret hardened", side_effects: &["chmod 600 config.toml or stripped key into SELFWARE_API_KEY"], reversible: true },
    StateMachineTransition { id: "T50", from: "H_CONFIG_URL_PATH_MALFORMED", to: "C_DOCTOR_RUNNING", trigger: "user:normalize_v1_endpoint_url", actor: TransitionActor::User, guard: "endpoint corrected to .../v1", side_effects: &["updated endpoint in selfware.toml"], reversible: true },
    StateMachineTransition { id: "T51", from: "C_DOCTOR_RUNNING", to: "H_CONFIG_URL_PATH_MALFORMED", trigger: "fault:doctor_http_404_route", actor: TransitionActor::Engine, guard: "host reachable but /v1/chat/completions returns 404", side_effects: &["llm-doctor prints endpoint path diagnostic"], reversible: true },
    StateMachineTransition { id: "T52", from: "C_DOCTOR_RUNNING", to: "H_INSTALL_DOCKER_NET_ISOLATED", trigger: "fault:doctor_container_loopback_refused", actor: TransitionActor::Environment, guard: "running inside container and 127.0.0.1 connection refused", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T53", from: "C_DOCTOR_RUNNING", to: "E_LOCAL_WARMING_UP", trigger: "fault:doctor_http_503_cold_start", actor: TransitionActor::Engine, guard: "local server still initializing", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T54", from: "C_DOCTOR_RUNNING", to: "E_CLOUD_KEY_MISSING_OR_INVALID", trigger: "fault:doctor_http_401_403", actor: TransitionActor::Engine, guard: "endpoint rejected auth header", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T55", from: "C_DOCTOR_RUNNING", to: "C_DOCTOR_MODEL_SLUG_MISMATCH", trigger: "fault:doctor_model_not_served", actor: TransitionActor::Engine, guard: "configured model absent from /v1/models", side_effects: &["llm-doctor prints available model IDs"], reversible: true },
    StateMachineTransition { id: "T56", from: "C_DOCTOR_RUNNING", to: "C_DOCTOR_TOOL_PARSER_MISMATCH", trigger: "fault:doctor_native_tool_call_rejected", actor: TransitionActor::Engine, guard: "native_function_calling=true returns 400 or leaks raw tool JSON in prose", side_effects: &["llm-doctor flags tool-call parser flags"], reversible: true },
    StateMachineTransition { id: "T57", from: "C_DOCTOR_RUNNING", to: "C_DOCTOR_XML_TOOL_PARSE_FAIL", trigger: "fault:doctor_xml_tool_parse_empty", actor: TransitionActor::Harness, guard: "native_function_calling=false fails to parse model tool output", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T58", from: "C_DOCTOR_RUNNING", to: "C_DOCTOR_CONTEXT_UNDERPROVISIONED", trigger: "fault:doctor_context_mismatch", actor: TransitionActor::Harness, guard: "max_tokens > engine max_model_len or context < 32K floor", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T59", from: "C_DOCTOR_RUNNING", to: "C_COUPLED_BLOOM_READY", trigger: "harness:doctor_all_invariants_pass", actor: TransitionActor::Harness, guard: "auth, endpoint, model, context, and live tool call all PASS", side_effects: &["verified capability profile cached"], reversible: true },
    StateMachineTransition { id: "T60", from: "C_DOCTOR_MODEL_SLUG_MISMATCH", to: "C_DOCTOR_RUNNING", trigger: "user:align_model_slug_and_retest", actor: TransitionActor::User, guard: "selfware.toml model updated to exact served ID", side_effects: &["update model in TOML"], reversible: true },
    StateMachineTransition { id: "T61", from: "C_DOCTOR_TOOL_PARSER_MISMATCH", to: "C_DOCTOR_RUNNING", trigger: "user:enable_engine_tool_parser_or_toggle_xml", actor: TransitionActor::User, guard: "engine restarted with --enable-auto-tool-choice --tool-call-parser OR native_function_calling=false set", side_effects: &["engine flags or [agent] config updated"], reversible: true },
    StateMachineTransition { id: "T62", from: "C_DOCTOR_XML_TOOL_PARSE_FAIL", to: "C_DOCTOR_RUNNING", trigger: "user:switch_native_fc_or_model_profile", actor: TransitionActor::User, guard: "native_function_calling=true enabled or built-in model profile applied", side_effects: &["update [agent] parser mode"], reversible: true },
    StateMachineTransition { id: "T63", from: "C_DOCTOR_CONTEXT_UNDERPROVISIONED", to: "C_DOCTOR_RUNNING", trigger: "user:align_context_budget_and_retest", actor: TransitionActor::User, guard: "max_tokens lowered or engine --max-model-len expanded", side_effects: &["update max_tokens / context_length"], reversible: true },
    StateMachineTransition { id: "T64", from: "C_COUPLED_BLOOM_READY", to: "R_SESSION_INTERACTIVE_TUI", trigger: "cli:selfware_chat", actor: TransitionActor::User, guard: "interactive TTY session started", side_effects: &["launch TUI dashboard and initialize PDVR working memory"], reversible: true },
    StateMachineTransition { id: "T65", from: "C_COUPLED_BLOOM_READY", to: "R_SESSION_HEADLESS_CI", trigger: "cli:selfware_prompt_headless", actor: TransitionActor::User, guard: "selfware -p \"...\" or SAB/CI harness invoked", side_effects: &["lock non-interactive policy and step budget"], reversible: true },
    StateMachineTransition { id: "T66", from: "C_COUPLED_BLOOM_READY", to: "R_SWARM_MULTI_AGENT_ACTIVE", trigger: "cli:selfware_swarm_start", actor: TransitionActor::User, guard: "multi-agent orchestration requested", side_effects: &["spawn role-specialized worker pool (up to 16)"], reversible: true },
    StateMachineTransition { id: "T67", from: "C_COUPLED_BLOOM_READY", to: "R_EVOLUTION_MUTATION_GATE", trigger: "cli:selfware_evolution_run", actor: TransitionActor::User, guard: "[evolution] target files configured and git tree clean", side_effects: &["snapshot baseline commit"], reversible: true },
    StateMachineTransition { id: "T68", from: "R_SESSION_INTERACTIVE_TUI", to: "R_TOOL_EXEC_AND_VERIFY", trigger: "engine:emit_valid_tool_call", actor: TransitionActor::Engine, guard: "parsed tool invocation matches schema", side_effects: &["dispatch tool call to workspace runner"], reversible: true },
    StateMachineTransition { id: "T69", from: "R_SESSION_INTERACTIVE_TUI", to: "F_REASONING_BUDGET_EXHAUSTED", trigger: "fault:think_tags_hit_max_tokens", actor: TransitionActor::Engine, guard: "finish_reason=length with empty content and zero tool_calls", side_effects: &["turn produced no actionable output"], reversible: true },
    StateMachineTransition { id: "T70", from: "R_SESSION_INTERACTIVE_TUI", to: "F_CONTEXT_PRESSURE_OVERFLOW", trigger: "fault:context_threshold_or_400", actor: TransitionActor::Harness, guard: "working memory exceeds compaction watermark or engine rejects prompt length", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T71", from: "R_SESSION_INTERACTIVE_TUI", to: "F_LOOP_OSCILLATION_STALL", trigger: "fault:repeating_plan_or_tool_fingerprint", actor: TransitionActor::Harness, guard: "loop_control detects identical failing turns", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T72", from: "R_SESSION_INTERACTIVE_TUI", to: "F_STREAM_TIMEOUT_OR_PROXY_DROP", trigger: "fault:sse_eof_or_read_timeout", actor: TransitionActor::Environment, guard: "stream drops mid-response", side_effects: &["discard partial chunk"], reversible: true },
    StateMachineTransition { id: "T73", from: "R_SESSION_INTERACTIVE_TUI", to: "F_CLOUD_RATE_LIMIT_429", trigger: "fault:http_429_throttled", actor: TransitionActor::Engine, guard: "cloud provider rate-limits request", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T74", from: "R_SESSION_INTERACTIVE_TUI", to: "F_ENGINE_MIDTASK_CRASH_FROST", trigger: "fault:engine_sigkill_or_cuda_crash", actor: TransitionActor::Engine, guard: "local/remote server dies during generation", side_effects: &["in-flight stream aborted"], reversible: false },
    StateMachineTransition { id: "T75", from: "R_SESSION_HEADLESS_CI", to: "R_TOOL_EXEC_AND_VERIFY", trigger: "engine:emit_valid_tool_call", actor: TransitionActor::Engine, guard: "parsed tool call ready in headless mode", side_effects: &["execute tool unattended"], reversible: true },
    StateMachineTransition { id: "T76", from: "R_SESSION_HEADLESS_CI", to: "F_REASONING_BUDGET_EXHAUSTED", trigger: "fault:headless_think_exhausted", actor: TransitionActor::Engine, guard: "finish_reason=length with no tool call", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T77", from: "R_SESSION_HEADLESS_CI", to: "F_CONTEXT_PRESSURE_OVERFLOW", trigger: "fault:headless_context_overflow", actor: TransitionActor::Harness, guard: "context watermark exceeded", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T78", from: "R_SESSION_HEADLESS_CI", to: "F_STREAM_TIMEOUT_OR_PROXY_DROP", trigger: "fault:headless_stream_timeout", actor: TransitionActor::Environment, guard: "SSE timeout exceeded", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T79", from: "R_SESSION_HEADLESS_CI", to: "F_CLOUD_RATE_LIMIT_429", trigger: "fault:headless_http_429", actor: TransitionActor::Engine, guard: "cloud rate limit hit", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T80", from: "R_SESSION_HEADLESS_CI", to: "F_ENGINE_MIDTASK_CRASH_FROST", trigger: "fault:headless_engine_crash", actor: TransitionActor::Engine, guard: "backend unreachable mid-run", side_effects: &[], reversible: false },
    StateMachineTransition { id: "T81", from: "R_SWARM_MULTI_AGENT_ACTIVE", to: "R_TOOL_EXEC_AND_VERIFY", trigger: "engine:swarm_batch_tool_calls", actor: TransitionActor::Engine, guard: "parallel agent proposals ready for coordinated apply", side_effects: &["queue workspace mutations"], reversible: true },
    StateMachineTransition { id: "T82", from: "R_SWARM_MULTI_AGENT_ACTIVE", to: "F_ENGINE_MIDTASK_CRASH_FROST", trigger: "fault:swarm_kv_pool_oom_crash", actor: TransitionActor::Engine, guard: "concurrent KV cache pressure triggers engine OOM/SIGKILL", side_effects: &["all in-flight swarm streams fail"], reversible: false },
    StateMachineTransition { id: "T83", from: "R_SWARM_MULTI_AGENT_ACTIVE", to: "F_CLOUD_RATE_LIMIT_429", trigger: "fault:swarm_burst_429", actor: TransitionActor::Engine, guard: "concurrent requests exceed cloud RPM/TPM limit", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T84", from: "R_SWARM_MULTI_AGENT_ACTIVE", to: "F_CONTEXT_PRESSURE_OVERFLOW", trigger: "fault:swarm_shared_memory_bloat", actor: TransitionActor::Harness, guard: "aggregated worker transcripts exceed coordinator token budget", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T85", from: "R_EVOLUTION_MUTATION_GATE", to: "R_TOOL_EXEC_AND_VERIFY", trigger: "harness:apply_evolution_patch_and_test", actor: TransitionActor::Harness, guard: "candidate edits stay strictly within [evolution] allowlist", side_effects: &["apply candidate diff and run cargo check + cargo test"], reversible: true },
    StateMachineTransition { id: "T86", from: "R_EVOLUTION_MUTATION_GATE", to: "P_EVOLUTION_ROLLBACK", trigger: "fault:evolution_gate_rejected", actor: TransitionActor::Harness, guard: "cargo check/test fails or fitness regresses", side_effects: &["mark candidate rejected"], reversible: true },
    StateMachineTransition { id: "T87", from: "R_EVOLUTION_MUTATION_GATE", to: "T_TASK_BLOOM_COMPLETE", trigger: "harness:evolution_candidate_promoted", actor: TransitionActor::Harness, guard: "cargo check + cargo test green and fitness improved", side_effects: &["commit surviving mutation"], reversible: false },
    StateMachineTransition { id: "T88", from: "R_TOOL_EXEC_AND_VERIFY", to: "R_SAFETY_SENTINEL_BLOCKED", trigger: "fault:safety_policy_violation", actor: TransitionActor::Harness, guard: "path matches denied_paths or command sentinel flags unsafe shell op", side_effects: &["block execution and emit safety event"], reversible: true },
    StateMachineTransition { id: "T89", from: "R_TOOL_EXEC_AND_VERIFY", to: "F_VERIFY_OR_EVOLUTION_FAIL", trigger: "fault:build_or_test_failed", actor: TransitionActor::Environment, guard: "cargo/pytest/linter returns non-zero", side_effects: &["capture stderr diagnostics"], reversible: true },
    StateMachineTransition { id: "T90", from: "R_TOOL_EXEC_AND_VERIFY", to: "F_LOOP_OSCILLATION_STALL", trigger: "fault:no_progress_after_edit_cycle", actor: TransitionActor::Harness, guard: "same test failure signature repeats across K consecutive edits", side_effects: &[], reversible: true },
    StateMachineTransition { id: "T91", from: "R_TOOL_EXEC_AND_VERIFY", to: "R_SESSION_INTERACTIVE_TUI", trigger: "harness:return_tool_result_next_pdvr", actor: TransitionActor::Harness, guard: "tool succeeded and task requires additional PDVR iterations", side_effects: &["append tool output to working memory"], reversible: true },
    StateMachineTransition { id: "T92", from: "R_TOOL_EXEC_AND_VERIFY", to: "T_TASK_BLOOM_COMPLETE", trigger: "harness:all_checks_green_and_done", actor: TransitionActor::Harness, guard: "goal satisfied, tests pass, clean exit", side_effects: &["emit BLOOM summary"], reversible: false },
    StateMachineTransition { id: "T93", from: "R_SAFETY_SENTINEL_BLOCKED", to: "R_TOOL_EXEC_AND_VERIFY", trigger: "user:approve_exception_or_widen_allowed_paths", actor: TransitionActor::User, guard: "interactive user explicitly approves action", side_effects: &["grant one-shot approval or update [safety]"], reversible: true },
    StateMachineTransition { id: "T94", from: "R_SAFETY_SENTINEL_BLOCKED", to: "R_SESSION_INTERACTIVE_TUI", trigger: "harness:deny_and_force_replan", actor: TransitionActor::Harness, guard: "policy remains enforced; denial error fed back to model", side_effects: &["append permission-denied tool result"], reversible: true },
    StateMachineTransition { id: "T95", from: "R_SAFETY_SENTINEL_BLOCKED", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:headless_policy_abort", actor: TransitionActor::Harness, guard: "headless CI mode cannot interactively approve blocked op", side_effects: &["exit with policy-violation code"], reversible: false },
    StateMachineTransition { id: "T96", from: "F_REASONING_BUDGET_EXHAUSTED", to: "P_SELF_HEAL_BACKOFF_RETRY", trigger: "harness:adjust_token_or_concise_retry", actor: TransitionActor::Harness, guard: "retry budget remaining", side_effects: &["inject terse-action steering prompt or raise max_tokens"], reversible: true },
    StateMachineTransition { id: "T97", from: "F_REASONING_BUDGET_EXHAUSTED", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:reasoning_exhaustion_cap_hit", actor: TransitionActor::Harness, guard: "repeated empty tool turns exceed cap", side_effects: &["save diagnostic trace"], reversible: false },
    StateMachineTransition { id: "T98", from: "F_CONTEXT_PRESSURE_OVERFLOW", to: "P_MEMORY_COMPACTION", trigger: "harness:trigger_consolidation", actor: TransitionActor::Harness, guard: "working memory compactable", side_effects: &["summarize old turns and prune verbose tool stdout"], reversible: true },
    StateMachineTransition { id: "T99", from: "P_MEMORY_COMPACTION", to: "R_SESSION_INTERACTIVE_TUI", trigger: "harness:resume_interactive_compacted", actor: TransitionActor::Harness, guard: "session is interactive and prompt fits under budget", side_effects: &["restore PDVR loop with compacted memory"], reversible: true },
    StateMachineTransition { id: "T100", from: "P_MEMORY_COMPACTION", to: "R_SESSION_HEADLESS_CI", trigger: "harness:resume_headless_compacted", actor: TransitionActor::Harness, guard: "session is headless and prompt fits under budget", side_effects: &["resume unattended run"], reversible: true },
    StateMachineTransition { id: "T101", from: "P_MEMORY_COMPACTION", to: "P_CHECKPOINT_SEED_SAVED", trigger: "fault:compaction_still_exceeds_context", actor: TransitionActor::Harness, guard: "single file or diff exceeds model max context even after pruning", side_effects: &["persist checkpoint seed before switching model/backend"], reversible: true },
    StateMachineTransition { id: "T102", from: "F_LOOP_OSCILLATION_STALL", to: "P_MEMORY_COMPACTION", trigger: "harness:break_loop_reset_plan", actor: TransitionActor::Harness, guard: "auto-recovery attempts remaining", side_effects: &["discard circular attempts and inject targeted file-review directive"], reversible: true },
    StateMachineTransition { id: "T103", from: "F_LOOP_OSCILLATION_STALL", to: "R_SESSION_INTERACTIVE_TUI", trigger: "user:manual_steer_or_scope_narrow", actor: TransitionActor::User, guard: "developer intervenes in interactive TUI", side_effects: &["inject human guidance into PDVR plan"], reversible: true },
    StateMachineTransition { id: "T104", from: "F_LOOP_OSCILLATION_STALL", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:oscillation_limit_exceeded", actor: TransitionActor::Harness, guard: "headless mode or user aborts stalled loop", side_effects: &["emit checkpoint seed and diff report"], reversible: false },
    StateMachineTransition { id: "T105", from: "F_STREAM_TIMEOUT_OR_PROXY_DROP", to: "P_SELF_HEAL_BACKOFF_RETRY", trigger: "harness:classify_transient_stream_drop", actor: TransitionActor::Harness, guard: "retry count < max_retries", side_effects: &["schedule exponential backoff with jitter"], reversible: true },
    StateMachineTransition { id: "T106", from: "F_STREAM_TIMEOUT_OR_PROXY_DROP", to: "P_CHECKPOINT_SEED_SAVED", trigger: "harness:repeated_stream_timeouts", actor: TransitionActor::Harness, guard: "consecutive timeouts exceed threshold", side_effects: &["persist checkpoint seed"], reversible: true },
    StateMachineTransition { id: "T107", from: "F_CLOUD_RATE_LIMIT_429", to: "P_SELF_HEAL_BACKOFF_RETRY", trigger: "harness:respect_retry_after", actor: TransitionActor::Harness, guard: "retry window acceptable", side_effects: &["sleep Retry-After + jitter and throttle concurrency"], reversible: true },
    StateMachineTransition { id: "T108", from: "F_CLOUD_RATE_LIMIT_429", to: "P_BACKEND_FAILOVER_SWITCH", trigger: "user:failover_paid_or_local", actor: TransitionActor::User, guard: "free-tier throttling unacceptable for long autonomous run", side_effects: &["switch config to local GPU or paid slug"], reversible: true },
    StateMachineTransition { id: "T109", from: "F_ENGINE_MIDTASK_CRASH_FROST", to: "P_CHECKPOINT_SEED_SAVED", trigger: "harness:write_frost_checkpoint_seed", actor: TransitionActor::Harness, guard: "filesystem writable", side_effects: &["serialize task graph, working memory, and modified files list"], reversible: true },
    StateMachineTransition { id: "T110", from: "F_VERIFY_OR_EVOLUTION_FAIL", to: "R_SESSION_INTERACTIVE_TUI", trigger: "harness:feed_compiler_test_errors", actor: TransitionActor::Harness, guard: "standard coding task with repair turns remaining", side_effects: &["append structured diagnostics to working memory"], reversible: true },
    StateMachineTransition { id: "T111", from: "F_VERIFY_OR_EVOLUTION_FAIL", to: "P_EVOLUTION_ROLLBACK", trigger: "harness:revert_failed_evolution_mutation", actor: TransitionActor::Harness, guard: "failure occurred inside evolution engine gate", side_effects: &["trigger git/worktree revert"], reversible: true },
    StateMachineTransition { id: "T112", from: "F_VERIFY_OR_EVOLUTION_FAIL", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:ci_gate_failed_final", actor: TransitionActor::Harness, guard: "headless CI budget exhausted with failing tests", side_effects: &["exit non-zero with failure report"], reversible: false },
    StateMachineTransition { id: "T113", from: "P_CHECKPOINT_SEED_SAVED", to: "E_LOCAL_WARMING_UP", trigger: "user:restart_local_engine_lower_kv", actor: TransitionActor::User, guard: "user or supervisor restarts crashed local engine with safer KV/concurrency bounds", side_effects: &["local server rebooting"], reversible: true },
    StateMachineTransition { id: "T114", from: "P_CHECKPOINT_SEED_SAVED", to: "P_BACKEND_FAILOVER_SWITCH", trigger: "user:switch_standby_backend", actor: TransitionActor::User, guard: "primary backend unstable; standby profile available", side_effects: &["load standby endpoint/model"], reversible: true },
    StateMachineTransition { id: "T115", from: "P_CHECKPOINT_SEED_SAVED", to: "P_SELF_HEAL_BACKOFF_RETRY", trigger: "harness:probe_and_auto_resume_seed", actor: TransitionActor::Harness, guard: "backend comes back online automatically", side_effects: &["reload checkpoint seed"], reversible: true },
    StateMachineTransition { id: "T116", from: "P_CHECKPOINT_SEED_SAVED", to: "T_ABORTED_OR_ESCALATED", trigger: "user:pause_session_for_later", actor: TransitionActor::User, guard: "user chooses to halt and resume seed later", side_effects: &["retain checkpoint seed on disk"], reversible: false },
    StateMachineTransition { id: "T117", from: "P_SELF_HEAL_BACKOFF_RETRY", to: "R_SESSION_INTERACTIVE_TUI", trigger: "harness:retry_succeeded_interactive", actor: TransitionActor::Harness, guard: "endpoint responds cleanly on retry", side_effects: &["reset consecutive error counter"], reversible: true },
    StateMachineTransition { id: "T118", from: "P_SELF_HEAL_BACKOFF_RETRY", to: "R_SESSION_HEADLESS_CI", trigger: "harness:retry_succeeded_headless", actor: TransitionActor::Harness, guard: "endpoint responds cleanly on retry", side_effects: &["reset consecutive error counter"], reversible: true },
    StateMachineTransition { id: "T119", from: "P_SELF_HEAL_BACKOFF_RETRY", to: "R_SWARM_MULTI_AGENT_ACTIVE", trigger: "harness:resume_swarm_reduced_concurrency", actor: TransitionActor::Harness, guard: "swarm concurrency halved and engine stable", side_effects: &["lower max parallel requests"], reversible: true },
    StateMachineTransition { id: "T120", from: "P_SELF_HEAL_BACKOFF_RETRY", to: "P_BACKEND_FAILOVER_SWITCH", trigger: "harness:escalate_to_failover", actor: TransitionActor::Harness, guard: "max retries exhausted and fallback profile configured", side_effects: &["switch active provider"], reversible: true },
    StateMachineTransition { id: "T121", from: "P_SELF_HEAL_BACKOFF_RETRY", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:retries_exhausted_no_fallback", actor: TransitionActor::Harness, guard: "max retries exhausted and no fallback configured", side_effects: &["preserve checkpoint seed and exit non-zero"], reversible: false },
    StateMachineTransition { id: "T122", from: "P_BACKEND_FAILOVER_SWITCH", to: "C_DOCTOR_RUNNING", trigger: "cli:reverify_failover_with_llm_doctor", actor: TransitionActor::Harness, guard: "new backend must pass mechanical verification before resuming checkpoint seed", side_effects: &["invalidate prior capability cache"], reversible: true },
    StateMachineTransition { id: "T123", from: "P_EVOLUTION_ROLLBACK", to: "R_EVOLUTION_MUTATION_GATE", trigger: "harness:try_next_evolution_candidate", actor: TransitionActor::Harness, guard: "evolution budget remaining", side_effects: &["seed next mutation with prior failure trace"], reversible: true },
    StateMachineTransition { id: "T124", from: "P_EVOLUTION_ROLLBACK", to: "T_ABORTED_OR_ESCALATED", trigger: "harness:evolution_budget_exhausted", actor: TransitionActor::Harness, guard: "no surviving candidate found within iteration cap", side_effects: &["leave repo at clean baseline commit"], reversible: false },
];

/// Complete per-state remediation strategies covering all 51 states (`U_START` + 50 lifecycle states) and all 5 themes.
pub const SOLUTIONS: &[StateSolution] = &[
    StateSolution {
        state_id: "U_START",
        find_good_model_strategy: "Run `diagnose_hardware` and `recommend_model` early to establish measured RAM/VRAM and disk reserve before choosing an install or engine topology.",
        test_model_strategy: "Verify any already-cached GGUF artifacts via SHA-256 and `models_test(honeypot=true)` once the binary is ready.",
        keep_user_active_strategy: "Detect existing `selfware` on PATH via `T02` to skip redundant installation and preserve developer momentum.",
        self_heal_offline_strategy: "If network is unavailable during onboarding, prioritize cached local GGUFs (`functiongemma-270m-it-UD-Q6_K_XL.gguf`) and offline binary paths.",
        phi_time_policy_hook: "ProjectTracker initializes task timebox (`default_task_timebox_mins`) and holds `active_compute_secs` at 0 until execution begins.",
        recommended_tools: &["diagnose_hardware", "diagnose_environment", "recommend_model"],
        next_transitions: &["T01", "T02"],
    },
    StateSolution {
        state_id: "H_INSTALL_METHOD_SELECT",
        find_good_model_strategy: "Check free disk (`>= 4096 MiB` reserve, or `>= 204800 MiB` for source CI dev builds) before pulling heavy toolchains or weights.",
        test_model_strategy: "Prefer prebuilt release binaries or `--features extras` builds that retain `llm-doctor` and `boot --eval-sim` gates.",
        keep_user_active_strategy: "Surface one-command install options (`install.sh` / prebuilt tarball / Docker) to minimize setup wait time.",
        self_heal_offline_strategy: "When offline or behind a restrictive proxy, fall back to a locally cached binary or offline cargo vendor cache.",
        phi_time_policy_hook: "Accrue onboarding `human_wait_secs` while awaiting user install choice; suppress non-blocking `PhiPresence` nudges.",
        recommended_tools: &["diagnose_environment", "show_download_commands"],
        next_transitions: &["T03", "T04", "T05", "T06"],
    },
    StateSolution {
        state_id: "H_INSTALL_NATIVE_DEP_FAIL",
        find_good_model_strategy: "Avoid compiling heavyweight optional desktop/screen crates when targeting headless or constrained devices; keep disk reserve `>= 4096 MiB`.",
        test_model_strategy: "Validate the recovered binary with `selfware --version` and `selfware boot --check` before probing models.",
        keep_user_active_strategy: "Offer immediate pivot to prebuilt release tarball (`T07`) so the user does not stall debugging OS header packages.",
        self_heal_offline_strategy: "If apt/brew/crates.io is unreachable, switch to a cached release binary or `cargo build --offline` with default features.",
        phi_time_policy_hook: "Accrue `self_heal_secs` during dependency recovery and route `Frost` alert through `PhiPresence` if recovery blocks `> stall_replan_mins`.",
        recommended_tools: &["diagnose_environment", "repair_plan"],
        next_transitions: &["T07"],
    },
    StateSolution {
        state_id: "H_INSTALL_FEATURE_FOOTGUN",
        find_good_model_strategy: "Keep runtime footprint lean with default features or `--features extras` so Reflex/Fast local models retain maximum RAM headroom.",
        test_model_strategy: "Re-run `cargo test --lib` without live-endpoint `--all-features` flags to confirm deterministic verification.",
        keep_user_active_strategy: "Provide exact rebuild command (`cargo build --release --features extras`) for single-step correction.",
        self_heal_offline_strategy: "Use `cargo build --offline --release` using existing `Cargo.lock` crate cache without network egress.",
        phi_time_policy_hook: "Pause active coding timeboxes and record `self_heal_secs` until the supported feature binary replaces the unsafe build (`T08`).",
        recommended_tools: &["diagnose_environment", "repair_plan"],
        next_transitions: &["T08"],
    },
    StateSolution {
        state_id: "H_INSTALL_DOCKER_NET_ISOLATED",
        find_good_model_strategy: "Route container traffic to host GPU engine via `--network host` or `http://host.docker.internal:<port>/v1` instead of duplicating weights inside the container.",
        test_model_strategy: "Verify host engine `/v1/models` and `llm-doctor` tool-call roundtrip after fixing bridge routing (`T09`).",
        keep_user_active_strategy: "Keep container workspace mounted while switching only the endpoint host binding.",
        self_heal_offline_strategy: "If host engine is unreachable even on `host.docker.internal`, boot in-container `NativeGemma3Engine` FunctionGemma 270M (`0` external bytes).",
        phi_time_policy_hook: "Log `self_heal_secs` for container networking remediation and re-verify `50%` timebox delta once connected.",
        recommended_tools: &["diagnose_endpoint", "diagnose_environment", "repair_plan"],
        next_transitions: &["T09"],
    },
    StateSolution {
        state_id: "H_INSTALL_BINARY_OK",
        find_good_model_strategy: "Proceed immediately to `H_HW_PROBE_LLMFIT` (`T10`) to run measured CPU/RAM/VRAM/disk discovery (`diagnose_hardware`).",
        test_model_strategy: "Confirm `selfware boot --check` and `FunctionGemma` schema registry are healthy.",
        keep_user_active_strategy: "Allow experienced operators with an active endpoint to fast-path directly to `E_STRATEGY_SELECT` (`T11`).",
        self_heal_offline_strategy: "Check cached GGUFs in `boot_dir()` immediately so offline fallback is pre-armed before any remote call.",
        phi_time_policy_hook: "Transition `ProjectTracker` from onboarding setup to active planning; apply `PhiProjectPolicy` tier defaults.",
        recommended_tools: &["diagnose_hardware", "diagnose_environment", "recommend_model"],
        next_transitions: &["T10", "T11"],
    },
    StateSolution {
        state_id: "H_HW_PROBE_LLMFIT",
        find_good_model_strategy: "Compute exact byte budgets (`weight_bytes + recurrent + kv_bytes + scratch`) across the 4-tier cohort (`boot-assistant`, `lfm3-1.7b`, `bonsai-27b`, `inkling-2-mini`) and verify `4096 MiB` disk reserve.",
        test_model_strategy: "Verify `ram_available_measured` and `vram_free_measured` flags explicitly; never report `FITS` on unmeasured zero readings.",
        keep_user_active_strategy: "Present concrete `N_ctx_max` and tok/s expectations per tier (`recommend_model`, `explain_capabilities`).",
        self_heal_offline_strategy: "When offline or memory-tight (`< 1,580 MiB`), select cached `FunctionGemma 270M` (`520 MiB` RSS) for zero-egress operation.",
        phi_time_policy_hook: "Bind `PhiProjectPolicy` tier routing (`p0_tier`, `normal_tier`, `triage_tier`) and `max_parallel_agents` to measured host headroom.",
        recommended_tools: &["diagnose_hardware", "recommend_model", "explain_capabilities", "models_select"],
        next_transitions: &["T12"],
    },
    StateSolution {
        state_id: "E_STRATEGY_SELECT",
        find_good_model_strategy: "Choose Local (`vLLM`/`llama.cpp`/`NativeGemma3Engine`) when measured RAM/VRAM fits; choose Remote LAN/Tunnel or Cloud when local VRAM `< 520 MiB` or flagship scale is needed.",
        test_model_strategy: "Run `diagnose_endpoint` or `models_test(honeypot=true)` on candidate targets before binding production credentials.",
        keep_user_active_strategy: "Keep FunctionGemma 270M Reflex tier available as a non-blocking assistant while heavier weights download or warm up.",
        self_heal_offline_strategy: "If internet is down (`air_gap` or `SELFWARE_OFFLINE=1`), constrain topology strictly to `SovereignOffline` / `LocalLoopback` (`T14`/`T15`).",
        phi_time_policy_hook: "Align `PhiProjectPolicy.offline_fallback_fg270m` and `PhiFocusMode` with selected topology.",
        recommended_tools: &["select_endpoint", "recommend_model", "configure_recommended", "diagnose_endpoint"],
        next_transitions: &["T13", "T14", "T15", "T16", "T17", "T18", "T19"],
    },
    StateSolution {
        state_id: "E_LOCAL_DRIVER_OR_RUNTIME_FAIL",
        find_good_model_strategy: "Match specialized quants (e.g. `PTQ1_0` ternary Bonsai -> PrismML `llama.cpp` or `NativeBonsaiEngine`) or step down to CPU-compatible `LFM3-1.7B-GSQ` / `FunctionGemma 270M`.",
        test_model_strategy: "Run `diagnose_compute` to probe CUDA/ROCm/Metal/CPU SIMD kernels before relaunching the server.",
        keep_user_active_strategy: "Offer immediate pivot (`T21`) to a working remote/cloud or CPU-SIMD Reflex engine so the user stays productive.",
        self_heal_offline_strategy: "Fail over to in-process Rust `NativeGemma3Engine` (`CpuArm64Neon` / `CpuX86Avx2` / `AppleMetal`) with zero external runtime binaries.",
        phi_time_policy_hook: "Record `self_heal_secs` and trigger `PhiPresence` `Frost` notification if local runtime repair stalls.",
        recommended_tools: &["diagnose_compute", "repair_plan", "setup_inference"],
        next_transitions: &["T20", "T21"],
    },
    StateSolution {
        state_id: "E_LOCAL_WEIGHT_DOWNLOADING",
        find_good_model_strategy: "Enforce `available_disk_mb >= download_mb + 4096` (`204800` in dev CI) and verify SHA-256 checksums before admitting GGUF weights.",
        test_model_strategy: "After download completes, inspect GGUF header (`inspect_regular_gguf`) and run 20-honeypot canary (`models_test(honeypot=true)`).",
        keep_user_active_strategy: "Run weight download asynchronously while keeping `FunctionGemma 270M` Reflex chat responsive for planning.",
        self_heal_offline_strategy: "If download drops offline mid-transfer, discard partial `.tmp` staging files and bind already-cached SHA-256 verified local GGUF.",
        phi_time_policy_hook: "Track download phase in `ProjectTracker` without charging `active_compute_secs` against LLM coding timeboxes.",
        recommended_tools: &["download_model", "models_download", "diagnose_environment"],
        next_transitions: &["T22", "T23", "T24", "T25"],
    },
    StateSolution {
        state_id: "E_LOCAL_BOOT_WEIGHT_OOM",
        find_good_model_strategy: "Re-run `recommend_model` / `models_select` (`T26`) to step down one tier (e.g. `inkling-2-mini` -> `bonsai-27b` -> `lfm3-1.7b` -> `boot-assistant`).",
        test_model_strategy: "Recompute exact `weight_bytes + recurrent + kv_bytes + scratch` against `usable_memory_bytes` before retrying boot.",
        keep_user_active_strategy: "Pivot seamlessly to a smaller local tier or remote/cloud endpoint (`T27`) without losing task state.",
        self_heal_offline_strategy: "Auto-select cached `boot-assistant` (`520 MiB` RSS) when offline and larger weights exceed physical RAM/VRAM.",
        phi_time_policy_hook: "Update `PhiProjectPolicy` `max_parallel_agents = 1` and downgrade `normal_tier` to prevent repeat `Frost` OOM.",
        recommended_tools: &["recommend_model", "models_select", "switch_model"],
        next_transitions: &["T26", "T27"],
    },
    StateSolution {
        state_id: "E_LOCAL_BOOT_KV_OOM",
        find_good_model_strategy: "Keep the same model weights if they fit, and solve for `N_ctx_max` using `Q8_0` or `RotatedQ4_0` KV cache (`T28`).",
        test_model_strategy: "Verify `setup_inference(ctx_size=..., kv_precision='rotated_q4_0')` + `-np 1` passes warmup without KV overflow.",
        keep_user_active_strategy: "Relaunch with quantized KV and `32K` floor so multi-file editing resumes within seconds.",
        self_heal_offline_strategy: "Apply `build_server_args_with_context` (`-np 1 --no-repack -ctk q8_0/q4_0`) deterministically with zero internet access.",
        phi_time_policy_hook: "Log `self_heal_secs` and reduce `PhiProjectPolicy` concurrent subagent cap to 1 slot (`-np 1`).",
        recommended_tools: &["setup_inference", "recommend_model", "repair_plan"],
        next_transitions: &["T28"],
    },
    StateSolution {
        state_id: "E_LOCAL_PORT_CONFLICT",
        find_good_model_strategy: "Probe loopback ports (`8787..=8797` for boot, `8798..=8808` for reflex) and check whether an existing healthy engine is already serving the target model.",
        test_model_strategy: "Verify `/health` is NOT `StubHarness` (`is_stub_json_value == false`) before reusing a bound port.",
        keep_user_active_strategy: "Rebind `--port` automatically to the next free loopback port (`T29`) and update `selfware.toml`.",
        self_heal_offline_strategy: "Use `find_available_boot_port()` locally without touching external DNS or network interfaces.",
        phi_time_policy_hook: "Brief `self_heal_secs` accrual; zero `PhiPresence` interruption unless all loopback candidate ports are exhausted.",
        recommended_tools: &["diagnose_environment", "setup_inference"],
        next_transitions: &["T29"],
    },
    StateSolution {
        state_id: "E_LOCAL_WARMING_UP",
        find_good_model_strategy: "Monitor RSS growth during load to confirm weights + KV stay within `usable_memory_bytes`.",
        test_model_strategy: "Poll `/v1/models` and `/health` (`is_llama_health_json`) with bounded backoff until `200 OK` (`T30`).",
        keep_user_active_strategy: "Keep TUI status reactive and route lightweight Reflex queries to `FunctionGemma 270M` while deep model warms up.",
        self_heal_offline_strategy: "Use loopback-only readiness polling; if warmup trips late KV OOM (`T32`), fall back to smaller context or `FunctionGemma 270M`.",
        phi_time_policy_hook: "Pause `active_compute_secs` during cold-start warmup so slow kernel compilation does not trigger premature timebox alerts.",
        recommended_tools: &["diagnose_endpoint", "diagnose_hardware"],
        next_transitions: &["T30", "T31", "T32"],
    },
    StateSolution {
        state_id: "E_LOCAL_CPU_OFFLOAD_THRASH",
        find_good_model_strategy: "Quantify tok/s degradation (`< 4 tok/s`); recommend stepping down to a 100%-VRAM/unified-resident quant (`T33`) such as `lfm3-1.7b-gsq-1gb` or `bonsai-27b`.",
        test_model_strategy: "Benchmark prefill and decode `tok/s` with `bench` before committing to long multi-turn agent loops.",
        keep_user_active_strategy: "Offer choice between immediate smaller fast tier (`T33`) or extended-timeout slow mode (`T34`) for deep offline synthesis.",
        self_heal_offline_strategy: "Prefer full-resident local `FunctionGemma 270M` / `LFM3-1.7B` over thrashing 32B CPU spill when offline.",
        phi_time_policy_hook: "Scale `stall_replan_mins` or advise `PhiProjectPolicy` tier downgrade (`Deep -> Fast`) to prevent timebox overrun.",
        recommended_tools: &["recommend_model", "explain_capabilities", "switch_model"],
        next_transitions: &["T33", "T34"],
    },
    StateSolution {
        state_id: "E_LOCAL_SERVING_READY",
        find_good_model_strategy: "Record verified served model ID, context ceiling, and local loopback endpoint for `H_CONFIG_BOOTSTRAP` (`T35`).",
        test_model_strategy: "Confirm `/v1/models` returns 200 OK and non-stub neural engine proof before writing config.",
        keep_user_active_strategy: "Proceed directly to config generation and `llm-doctor` verification.",
        self_heal_offline_strategy: "Local loopback engine is sovereign (`0` external bytes) and immediately satisfies offline readiness.",
        phi_time_policy_hook: "Mark engine tier ready in `ProjectTracker`; enable scheduled tasks and subagent dispatch up to `max_parallel_agents`.",
        recommended_tools: &["configure_recommended", "diagnose_endpoint"],
        next_transitions: &["T35"],
    },
    StateSolution {
        state_id: "E_REMOTE_TUNNEL_UNREACHABLE",
        find_good_model_strategy: "Evaluate local cached models (`recommend_model`) in case remote GPU box remains down and local hardware can run Tier 1–4.",
        test_model_strategy: "Validate remote URL against SSRF/IMDS/private-metadata blocks before probing; verify TLS and `/v1/models` once tunnel recovers (`T36`).",
        keep_user_active_strategy: "Do not block on dead tunnel: offer immediate local failover (`T37`) or offline FunctionGemma 270M.",
        self_heal_offline_strategy: "When internet/VPN is down, immediately latch `OfflineFallbackState` to local `FunctionGemma 270M` and queue remote-only deep work.",
        phi_time_policy_hook: "Accrue `self_heal_secs`; surface `Frost` alert via `PhiPresence` and pause remote compute timeboxes until endpoint recovers.",
        recommended_tools: &["diagnose_endpoint", "repair_plan", "select_endpoint"],
        next_transitions: &["T36", "T37"],
    },
    StateSolution {
        state_id: "E_REMOTE_SERVING_READY",
        find_good_model_strategy: "Inspect remote `/v1/models` catalog to pick the best code-capable served slug within latency bounds.",
        test_model_strategy: "Verify TLS, auth, and tool-calling compliance via `llm-doctor` after binding (`T38`).",
        keep_user_active_strategy: "Keep local Reflex FunctionGemma 270M warm for instant UI/triage while remote GPU handles deep synthesis.",
        self_heal_offline_strategy: "Maintain a local checkpoint seed and cached FunctionGemma 270M standby in case the LAN/VPN tunnel drops mid-task.",
        phi_time_policy_hook: "Enable `PhiProjectPolicy` `Deep` routing against remote GPU while keeping `triage_tier = Reflex` local.",
        recommended_tools: &["configure_recommended", "diagnose_endpoint", "access_check"],
        next_transitions: &["T38"],
    },
    StateSolution {
        state_id: "E_CLOUD_KEY_MISSING_OR_INVALID",
        find_good_model_strategy: "If no valid cloud key is available, recommend zero-cost local cohort models (`boot-assistant`, `lfm3-1.7b`, `bonsai-27b`) fitting measured RAM.",
        test_model_strategy: "Run `access_check(kind='api')` and verify `SELFWARE_API_KEY` without ever printing secret literals or binding keys over plaintext HTTP.",
        keep_user_active_strategy: "Guide user to export `SELFWARE_API_KEY` (`T39`) or seamlessly switch to local inference while keeping session open.",
        self_heal_offline_strategy: "When offline or unauthenticated, switch to local `NativeGemma3Engine` FunctionGemma 270M with zero cloud dependencies.",
        phi_time_policy_hook: "Accrue `human_wait_secs` while awaiting API credential entry; never count credential wait as compute overrun.",
        recommended_tools: &["access_check", "access_set", "repair_plan"],
        next_transitions: &["T39", "T40"],
    },
    StateSolution {
        state_id: "E_CLOUD_TIER_OR_POLICY_ERROR",
        find_good_model_strategy: "Append `:free` slug when appropriate or pivot to local GPU/unified-memory models (`T42`) to eliminate cloud billing/data-policy friction.",
        test_model_strategy: "Verify updated slug against `/v1/models` and run a smoke completion (`T41`).",
        keep_user_active_strategy: "Offer one-step switch to local cohort (`T42`) so coding continues uninterrupted.",
        self_heal_offline_strategy: "Treat persistent 402/404 policy blocks identically to cloud unavailability and fail over to local GGUF inference.",
        phi_time_policy_hook: "Log `self_heal_secs` / `human_wait_secs` and avoid burning retry budgets on deterministic 402/404 responses.",
        recommended_tools: &["diagnose_endpoint", "recommend_model", "switch_model"],
        next_transitions: &["T41", "T42"],
    },
    StateSolution {
        state_id: "E_CLOUD_SERVING_READY",
        find_good_model_strategy: "Confirm cloud model context window (`>= 32K`) and tool-calling support match workload requirements.",
        test_model_strategy: "Proceed to `H_CONFIG_BOOTSTRAP` (`T43`) and `C_DOCTOR_RUNNING` to prove live tool-call roundtrip.",
        keep_user_active_strategy: "Combine fast local Reflex triage with cloud Deep execution for optimal responsiveness.",
        self_heal_offline_strategy: "Pre-verify local `FunctionGemma 270M` GGUF on disk so any subsequent 429 or outage fails over cleanly.",
        phi_time_policy_hook: "Set `PhiProjectPolicy` `normal_tier`/`p0_tier` quotas and respect provider RPM limits via `max_parallel_agents`.",
        recommended_tools: &["configure_recommended", "access_check"],
        next_transitions: &["T43"],
    },
    StateSolution {
        state_id: "H_CONFIG_BOOTSTRAP",
        find_good_model_strategy: "Write deterministic recipe cards (`CARDS`) matching measured hardware and verified model specs.",
        test_model_strategy: "Always follow config generation with `selfware llm-doctor` (`T47`) to validate syntax, auth, URL, and tool calling.",
        keep_user_active_strategy: "Use atomic `O_NOFOLLOW` temp-file + `fsync` + rename writes so user config is never half-written.",
        self_heal_offline_strategy: "Ensure offline fallback profile (`boot-assistant` / `NativeGemma3Engine`) is recorded in local config without requiring remote lookup.",
        phi_time_policy_hook: "Persist `[phi.policy]` defaults cleanly and preserve `union_with_default_denied_paths()` during config updates.",
        recommended_tools: &["configure_recommended", "access_check", "diagnose_environment"],
        next_transitions: &["T44", "T45", "T46", "T47"],
    },
    StateSolution {
        state_id: "H_CONFIG_PROVENANCE_SHADOW",
        find_good_model_strategy: "Inspect key-by-key provenance (`selfware config show`) so intended local/upgrade model slug is not shadowed by stale `./selfware.toml` or env vars.",
        test_model_strategy: "Re-run `llm-doctor` (`T48`) after reconciling shadowing env vars or untrusted project TOML.",
        keep_user_active_strategy: "Display exact overriding file/env var source so user resolves conflict in one edit.",
        self_heal_offline_strategy: "Prefer local checkout/user config reconciliation cleanly without external calls; clamp untrusted checkout `[phi.policy]` & `[safety]` overrides.",
        phi_time_policy_hook: "Ensure untrusted repo configs cannot weaken `PhiProjectPolicy` DoD gates (`require_clean_success`, `require_test_pass`, `block_on_taint`).",
        recommended_tools: &["diagnose_environment", "diagnose_folder_access", "access_check"],
        next_transitions: &["T48"],
    },
    StateSolution {
        state_id: "H_CONFIG_SECRET_PERMS_UNSAFE",
        find_good_model_strategy: "Keep model config separate from secrets: store endpoint/model in TOML and credentials in `SELFWARE_API_KEY` or OS keyring (`access_set`).",
        test_model_strategy: "Verify file mode `0600` and `.gitignore` coverage, then run `llm-doctor` (`T49`).",
        keep_user_active_strategy: "Fix file permissions automatically (`chmod 600`) or migrate key to keyring with zero workspace disruption.",
        self_heal_offline_strategy: "When running purely local/offline, strip unnecessary cloud `api_key` fields from tracked project configs entirely.",
        phi_time_policy_hook: "Block promotion to `BLOOM` while secret exposure warning remains unresolved.",
        recommended_tools: &["access_check", "access_set", "diagnose_environment"],
        next_transitions: &["T49"],
    },
    StateSolution {
        state_id: "H_CONFIG_URL_PATH_MALFORMED",
        find_good_model_strategy: "Normalize OpenAI-compatible base URL to end in `/v1` without duplicate `/chat/completions`.",
        test_model_strategy: "Re-probe `/v1/models` and `/v1/chat/completions` via `llm-doctor` (`T50`).",
        keep_user_active_strategy: "Provide exact normalized URL fix so user does not waste turns hitting HTML 404 pages.",
        self_heal_offline_strategy: "If malformed URL targets localhost, auto-probe canonical loopback ports (`8787`, `8000`, `11434`, `1234`) with `/v1` suffix.",
        phi_time_policy_hook: "Log brief `self_heal_secs` and avoid starting coding task timeboxes until `/v1` endpoint is verified.",
        recommended_tools: &["diagnose_endpoint", "repair_plan"],
        next_transitions: &["T50"],
    },
    StateSolution {
        state_id: "C_DOCTOR_RUNNING",
        find_good_model_strategy: "Verify served model ID matches hardware-fitted tier and context budget (`>= 32768` recommended).",
        test_model_strategy: "Execute full mechanical probe sequence: `config -> auth -> /v1/models -> completion -> live tool_call` (`T59`).",
        keep_user_active_strategy: "Stream crisp `[PASS]` / `[FAIL]` diagnostics per probe so user sees exact actionable fault immediately.",
        self_heal_offline_strategy: "When `SELFWARE_OFFLINE=1` or remote endpoint fails, validate local `NativeGemma3Engine` / `llama-server` loopback endpoint instead.",
        phi_time_policy_hook: "Gate `ProjectTracker` `Verified` capability on `C_COUPLED_BLOOM_READY` (`doctor_passed == true`).",
        recommended_tools: &["diagnose_endpoint", "diagnose_environment", "models_test"],
        next_transitions: &["T51", "T52", "T53", "T54", "T55", "T56", "T57", "T58", "T59"],
    },
    StateSolution {
        state_id: "C_DOCTOR_MODEL_SLUG_MISMATCH",
        find_good_model_strategy: "Read exact served IDs from `/v1/models` and map to verified cohort/card alias.",
        test_model_strategy: "Update `model` in `selfware.toml` and re-run `llm-doctor` (`T60`).",
        keep_user_active_strategy: "Print exact copy-pasteable `model = \"...\"` line from `/v1/models`.",
        self_heal_offline_strategy: "Auto-match local GGUF alias (`boot-assistant`, `lfm3-1.7b-gsq-1gb`, `ternary-bonsai-2.5-27b-ptq1`) against local server `/v1/models`.",
        phi_time_policy_hook: "Keep task `InFlight` in `self_heal_secs` until `llm-doctor` confirms served model match.",
        recommended_tools: &["diagnose_endpoint", "switch_model", "repair_plan"],
        next_transitions: &["T60"],
    },
    StateSolution {
        state_id: "C_DOCTOR_TOOL_PARSER_MISMATCH",
        find_good_model_strategy: "Select a model/engine pair verified for native OpenAI tool calling or FunctionGemma `<start_function_call>` dialect.",
        test_model_strategy: "Verify tool-call roundtrip via `llm-doctor` (`T61`) and `models_test(honeypot=true)` after toggling `--tool-call-parser` or `native_function_calling`.",
        keep_user_active_strategy: "Offer instant `native_function_calling = false` XML fallback toggle if restarting vLLM/SGLang is inconvenient.",
        self_heal_offline_strategy: "Local `NativeGemma3Engine` and `llama-server --jinja` support deterministic tool calling offline without external parser dependencies.",
        phi_time_policy_hook: "Do not promote subagent outputs to `Verified` until tool parser verification passes.",
        recommended_tools: &["diagnose_endpoint", "setup_inference", "repair_plan"],
        next_transitions: &["T61"],
    },
    StateSolution {
        state_id: "C_DOCTOR_XML_TOOL_PARSE_FAIL",
        find_good_model_strategy: "Switch to native tool calling (`native_function_calling = true`) or a fine-tuned tool-calling model (`functiongemma-270m-boot-rlvr`, `Bonsai-27B`).",
        test_model_strategy: "Run `models_test` and `llm-doctor` tool-call canary (`T62`) to confirm zero markdown-fenced or truncated calls.",
        keep_user_active_strategy: "Apply built-in model profile automatically so user avoids hand-tuning XML prompt templates.",
        self_heal_offline_strategy: "Fall back to local `FunctionGemma 270M` RLVR-tuned model when remote/custom model fails structured tool emission.",
        phi_time_policy_hook: "Route tool-parse failures as `CompletedWithCaveat` requiring verifier confirmation before closing tasks.",
        recommended_tools: &["models_test", "diagnose_endpoint", "switch_model"],
        next_transitions: &["T62"],
    },
    StateSolution {
        state_id: "C_DOCTOR_CONTEXT_UNDERPROVISIONED",
        find_good_model_strategy: "Recalculate `N_ctx_max` with `Q8_0` or `RotatedQ4_0` KV precision so `context_length >= 32768` fits within measured RAM/VRAM.",
        test_model_strategy: "Ensure `max_tokens <= engine max_model_len` and re-run `llm-doctor` (`T63`).",
        keep_user_active_strategy: "Enable automatic memory compaction and `COMPACT_LOCAL_CORE_TOOLS` when running under tight `32K` context.",
        self_heal_offline_strategy: "Apply `local-lfm3-64k` / `local-lfm3-256k` (`q4_0` KV) or `FunctionGemma 32K` locally without cloud dependency.",
        phi_time_policy_hook: "Adjust `PhiProjectPolicy` task granularity (`stall_replan_mins`, smaller file scopes) to fit effective context ceiling.",
        recommended_tools: &["recommend_model", "setup_inference", "diagnose_endpoint"],
        next_transitions: &["T63"],
    },
    StateSolution {
        state_id: "C_COUPLED_BLOOM_READY",
        find_good_model_strategy: "Capability profile is verified; expose optional higher-tier upgrades in `/panel` Tab 1 with honest byte-budget & disk headroom.",
        test_model_strategy: "Maintain periodic `/health` and `models_test` regression checks when switching cards or models.",
        keep_user_active_strategy: "Dispatch immediately into Interactive TUI (`T64`), Headless CI (`T65`), Swarm (`T66`), or Evolution (`T67`).",
        self_heal_offline_strategy: "Keep `FunctionGemma 270M` monitor active (`< 300 MiB` RSS) to catch mid-session endpoint drops and trigger failover.",
        phi_time_policy_hook: "Begin `ProjectTracker` `active_compute_secs` metering and `PhiProjectPolicy` `50%/80%` timebox enforcement.",
        recommended_tools: &["subagent", "diagnose_hardware", "check_privacy_ledger"],
        next_transitions: &["T64", "T65", "T66", "T67"],
    },
    StateSolution {
        state_id: "R_SESSION_INTERACTIVE_TUI",
        find_good_model_strategy: "Route routine triage to `Reflex` (`270M`), single-file edits to `Fast` (`LFM3-1.7B`), and multi-file architecture to `Deep` (`Bonsai-27B`/`Inkling-2-Mini`).",
        test_model_strategy: "Run `cargo check` / `cargo test` / targeted test suites on every edit cycle (`R_TOOL_EXEC_AND_VERIFY`).",
        keep_user_active_strategy: "Stream PDVR updates, use non-blocking `PhiPresence` (`Ambient`/`Glance` quotas), and support on-the-fly CWD/JIT edit approvals.",
        self_heal_offline_strategy: "On mid-stream network drop (`T72`/`T74`), latch `NativeGemma3Engine` offline fallback, save checkpoint seed, and preserve TUI session.",
        phi_time_policy_hook: "Evaluate `50%` and `80%` task timebox checkpoints; pause `active_compute_secs` and accrue `human_wait_secs` during interactive prompts.",
        recommended_tools: &["file_read", "file_write", "grep_search", "subagent"],
        next_transitions: &["T68", "T69", "T70", "T71", "T72", "T73", "T74"],
    },
    StateSolution {
        state_id: "R_SESSION_HEADLESS_CI",
        find_good_model_strategy: "Lock deterministic model slug and context budget before unattended execution; verify `204,800 MiB` disk floor in dev CI.",
        test_model_strategy: "Require strict exit code 0, zero weakened assertions (`AGENTS.md` Rule 2), and `Completed` (never `CompletedWithCaveat`) for pass.",
        keep_user_active_strategy: "Emit structured JSONL progress logs and resumable checkpoint handles without blocking on TTY stdin.",
        self_heal_offline_strategy: "Use bounded exponential backoff (`T105`) and automatic local `FunctionGemma 270M` fallback if `--offline` or `auto_offline_fallback` is active.",
        phi_time_policy_hook: "Enforce hard `timebox_secs` and `DoD` gates (`require_clean_success`, `require_test_pass`, `block_on_taint`) fail-closed.",
        recommended_tools: &["diagnose_environment", "shell_exec", "file_read"],
        next_transitions: &["T75", "T76", "T77", "T78", "T79", "T80"],
    },
    StateSolution {
        state_id: "R_SWARM_MULTI_AGENT_ACTIVE",
        find_good_model_strategy: "Scale `max_parallel_agents` strictly to KV cache headroom (`usable_memory_bytes - weights`) so concurrent slots never OOM.",
        test_model_strategy: "Assign dedicated `tester` and `reviewer` subagents; never promote `CompletedWithCaveat` without verifier pass.",
        keep_user_active_strategy: "Display live subagent cards in `/panel` Tab 2 with `RunStatus`, measured `estimate_content_tokens`, and `Steer`/`Pause`/`Abort` controls.",
        self_heal_offline_strategy: "When primary backend throttles (`T83`) or crashes (`T82`), halve concurrency (`T119`) and fail over to local Reflex/Fast workers.",
        phi_time_policy_hook: "Enforce `PhiProjectPolicy` `max_parallel_agents` / `battery_max_parallel_agents` and freeze non-P0 spawns at `80%` timebox slip.",
        recommended_tools: &["subagent", "diagnose_hardware", "check_privacy_ledger"],
        next_transitions: &["T81", "T82", "T83", "T84"],
    },
    StateSolution {
        state_id: "R_EVOLUTION_MUTATION_GATE",
        find_good_model_strategy: "Use `Deep` tier for patch synthesis and `Reflex`/`Fast` for fast pre-screening of candidate diffs.",
        test_model_strategy: "Gate survival strictly on `cargo check` + `cargo test` + Rule 1–5 checks (`T85` -> `T87` or `T86`).",
        keep_user_active_strategy: "Run isolated worktree/fitness gates asynchronously while keeping main interactive session responsive.",
        self_heal_offline_strategy: "Run local-only `cargo test --offline` and local GGUF inference so evolution mutations never depend on cloud availability.",
        phi_time_policy_hook: "Require `DoD` clean verification before marking evolution milestone `Verified`; auto-rollback on any regression.",
        recommended_tools: &["file_read", "file_write", "subagent"],
        next_transitions: &["T85", "T86", "T87"],
    },
    StateSolution {
        state_id: "R_TOOL_EXEC_AND_VERIFY",
        find_good_model_strategy: "Keep tool payloads concise and prune large outputs (`estimate_content_tokens`) to preserve context headroom on local models.",
        test_model_strategy: "Capture compiler/test exit status honestly; distinguish `Verified` from `CompletedWithCaveat` and `Blocked`.",
        keep_user_active_strategy: "Intercept CWD mismatch or non-hard-deny `PathNotAllowed` blocks on the fly (`workdir_assist` / `jit_access`) without burning retry budget.",
        self_heal_offline_strategy: "Execute all local file, git, cargo, and `NativeGemma3Engine` tools with zero network dependency; block external HTTP when tainted or offline.",
        phi_time_policy_hook: "Update `ProjectTracker` edit/test progress delta so `50%` timebox check sees verifiable workspace progress.",
        recommended_tools: &["file_read", "file_write", "grep_search", "access_check"],
        next_transitions: &["T88", "T89", "T90", "T91", "T92"],
    },
    StateSolution {
        state_id: "R_SAFETY_SENTINEL_BLOCKED",
        find_good_model_strategy: "Do not escalate model tier to bypass safety; keep policy boundaries invariant across all tiers.",
        test_model_strategy: "Verify `lstat` + `O_NOFOLLOW` `dir_fd`, `default_denied_paths`, and `SessionTaintState` airlock blocks remain fail-closed.",
        keep_user_active_strategy: "For remediable workspace paths, offer `[1] Allow once` (RAII scoped), `[2] Switch CWD`, `[3] Persist allowed_paths`, `[4] Deny` (`T93`/`T94`); refuse hard-denies immediately.",
        self_heal_offline_strategy: "Enforce all safety guardrails 100% locally with zero external policy server calls; in headless mode, fail closed cleanly (`T95`).",
        phi_time_policy_hook: "Accrue `human_wait_secs` while awaiting R4 interactive approval; bypass `PhiPresence` deferral when `interrupt_on` includes `Permission`.",
        recommended_tools: &["diagnose_folder_access", "access_check", "access_set", "check_privacy_ledger"],
        next_transitions: &["T93", "T94", "T95"],
    },
    StateSolution {
        state_id: "F_REASONING_BUDGET_EXHAUSTED",
        find_good_model_strategy: "Switch to a lower-reasoning-overhead profile or concise-action model (`LFM3-1.7B` / `Bonsai-27B` / `FunctionGemma 270M`) when thinking loops eat `max_tokens`.",
        test_model_strategy: "Confirm next retry emits valid non-empty content or tool call before `reasoning_exhaustion_cap` (`T96`).",
        keep_user_active_strategy: "Auto-inject terse-action steering prompt and raise `max_tokens` within context ceiling so user sees action without manual intervention.",
        self_heal_offline_strategy: "Disable verbose `<think>` tokens (`--reasoning off --reasoning-budget 0`) on local `llama-server` / `NativeGemma3Engine` retries.",
        phi_time_policy_hook: "Accrue `self_heal_secs` for the steering retry; escalate to `T97` if cap is hit.",
        recommended_tools: &["setup_inference", "switch_model", "repair_plan"],
        next_transitions: &["T96", "T97"],
    },
    StateSolution {
        state_id: "F_CONTEXT_PRESSURE_OVERFLOW",
        find_good_model_strategy: "Recommend higher-context quantized KV config (`local-lfm3-128k`/`256k`, `RotatedQ4_0`) or compact tool profile.",
        test_model_strategy: "Measure compacted prompt tokens via `crate::token_count::estimate_content_tokens` to verify margin below `context_length`.",
        keep_user_active_strategy: "Trigger `P_MEMORY_COMPACTION` (`T98`) transparently while pinning the user's original goal and active diffs.",
        self_heal_offline_strategy: "Run deterministic local working-memory pruning and checkpoint persistence (`T101`) without requiring cloud summarizer APIs.",
        phi_time_policy_hook: "Charge compaction duration to `self_heal_secs`; if still overflowing, recommend splitting task into smaller `ProjectTracker` subtasks.",
        recommended_tools: &["recommend_model", "setup_inference"],
        next_transitions: &["T98"],
    },
    StateSolution {
        state_id: "F_LOOP_OSCILLATION_STALL",
        find_good_model_strategy: "Escalate from `Reflex`/`Fast` to `Deep` tier (or pivot models) when repeated edits fail with the same diagnostic fingerprint.",
        test_model_strategy: "Require a fresh failing-test hypothesis and diff delta check before allowing another edit cycle.",
        keep_user_active_strategy: "Compact circular history (`T102`) or invite targeted user steering (`T103`) via `PhiPresence` `Glance`.",
        self_heal_offline_strategy: "Break edit loops locally using `loop_control` fingerprint reset + `P_MEMORY_COMPACTION` (`T102`) with zero network reliance.",
        phi_time_policy_hook: "At `50%`/`80%` timebox check, emit `Steer`/`NarrowScope` directive and halt non-productive loop churn (`T104` if headless cap hit).",
        recommended_tools: &["subagent", "switch_model", "repair_plan"],
        next_transitions: &["T102", "T103", "T104"],
    },
    StateSolution {
        state_id: "F_STREAM_TIMEOUT_OR_PROXY_DROP",
        find_good_model_strategy: "Prefer local loopback or low-latency LAN engines (`E_LOCAL_SERVING_READY`) over congested tunneled/free cloud streams.",
        test_model_strategy: "Verify SSE stream stability and `diagnose_endpoint` proxy/timeout headers after recovery.",
        keep_user_active_strategy: "Discard corrupt partial chunks cleanly, apply bounded jittered retry (`T105`), and keep UI responsive.",
        self_heal_offline_strategy: "On repeated timeouts (`T106`), save checkpoint seed and engage automatic zero-network `FunctionGemma 270M` fallback.",
        phi_time_policy_hook: "Record transport retry duration under `self_heal_secs`, keeping `active_compute_secs` honest.",
        recommended_tools: &["diagnose_endpoint", "diagnose_environment", "select_endpoint"],
        next_transitions: &["T105", "T106"],
    },
    StateSolution {
        state_id: "F_CLOUD_RATE_LIMIT_429",
        find_good_model_strategy: "Switch from throttled `:free` cloud endpoints to local cohort (`LFM3-1.7B` / `Bonsai-27B` / `Inkling-2-Mini`) via `P_BACKEND_FAILOVER_SWITCH` (`T108`).",
        test_model_strategy: "Probe standby local engine with `llm-doctor` (`T122`) before resuming autonomous swarm runs.",
        keep_user_active_strategy: "Respect `Retry-After` + shed swarm concurrency (`T107`) or let user stay active on local Reflex/Fast fallback immediately.",
        self_heal_offline_strategy: "Treat sustained 429 outages identically to offline mode: route work to local `NativeGemma3Engine` / `llama-server` with zero external requests.",
        phi_time_policy_hook: "Reduce `max_parallel_agents` automatically and accrue `self_heal_secs` while waiting on `Retry-After`.",
        recommended_tools: &["select_endpoint", "recommend_model", "switch_model"],
        next_transitions: &["T107", "T108"],
    },
    StateSolution {
        state_id: "F_ENGINE_MIDTASK_CRASH_FROST",
        find_good_model_strategy: "Downsize KV pool / concurrency or switch to co-resident `FunctionGemma 270M` (`520 MiB` RSS) after GPU/engine crash.",
        test_model_strategy: "Never resume directly without persisting checkpoint seed (`T109`) and re-running `llm-doctor` on the replacement backend.",
        keep_user_active_strategy: "Immediately surface honest `FROST` banner, print durable checkpoint seed handle, and activate local Reflex fallback.",
        self_heal_offline_strategy: "Write atomic checkpoint seed (`T109`), boot in-process `NativeGemma3Engine` (`FunctionGemma 270M`), and queue deep synthesis until primary recovers.",
        phi_time_policy_hook: "Mark affected `TrackedTask` as `Blocked` in `ProjectTracker` and trigger immediate `PhiPresence` `Frost` interrupt when enabled.",
        recommended_tools: &["repair_plan", "diagnose_hardware", "diagnose_endpoint"],
        next_transitions: &["T109"],
    },
    StateSolution {
        state_id: "F_VERIFY_OR_EVOLUTION_FAIL",
        find_good_model_strategy: "Route compiler/test repair to `Fast`/`Deep` tier rather than small Reflex models if complex multi-file fixes are required.",
        test_model_strategy: "Feed exact compiler/test stderr diagnostics into working memory (`T110`) without weakening any test assertion (`AGENTS.md` Rule 2).",
        keep_user_active_strategy: "Keep developer informed with concise failing check names and iterate within remaining repair budget.",
        self_heal_offline_strategy: "Run local `cargo check` / `cargo test --offline` / `unittest` loops and revert failed evolution patches cleanly (`T111`).",
        phi_time_policy_hook: "Refuse `Verified` status in `ProjectTracker` (`Caveated` or `Blocked` only) until verification gates genuinely pass.",
        recommended_tools: &["subagent", "file_read", "file_write"],
        next_transitions: &["T110", "T111", "T112"],
    },
    StateSolution {
        state_id: "P_CHECKPOINT_SEED_SAVED",
        find_good_model_strategy: "Evaluate safer local memory/KV settings (`T113`) or standby backend (`T114`) before resuming the persisted checkpoint.",
        test_model_strategy: "Verify checkpoint seed integrity on disk and require `llm-doctor` pass on any switched backend (`T122`).",
        keep_user_active_strategy: "Give user a single resume handle and allow continuing local inspection/triage on Reflex `FunctionGemma 270M` immediately.",
        self_heal_offline_strategy: "Auto-probe local engine recovery (`T115`) every 15s while keeping `NativeGemma3Engine` offline assistant active with 0 outbound bytes.",
        phi_time_policy_hook: "Preserve `TaskTimeLedger` (`active_compute_secs`, `human_wait_secs`, `self_heal_secs`) atomically across crash boundaries.",
        recommended_tools: &["diagnose_endpoint", "setup_inference", "select_endpoint"],
        next_transitions: &["T113", "T114", "T115", "T116"],
    },
    StateSolution {
        state_id: "P_SELF_HEAL_BACKOFF_RETRY",
        find_good_model_strategy: "Use `diagnose_endpoint` / `select_endpoint` to verify candidate standby backends if retries approach cap (`T120`).",
        test_model_strategy: "Reset consecutive error counters only after a verified clean response (`T117`/`T118`/`T119`).",
        keep_user_active_strategy: "Display countdown + jitter status non-blockingly and allow user cancel/failover at any moment.",
        self_heal_offline_strategy: "When retries exhaust (`T120`), automatically fail over to local `FunctionGemma 270M` (`NativeGemma3Engine`) rather than aborting (`T121`) whenever local GGUF is cached.",
        phi_time_policy_hook: "Accrue retry wait in `self_heal_secs` and halve swarm concurrency (`T119`) to protect remaining timebox budget.",
        recommended_tools: &["diagnose_endpoint", "select_endpoint", "subagent"],
        next_transitions: &["T117", "T118", "T119", "T120", "T121"],
    },
    StateSolution {
        state_id: "P_MEMORY_COMPACTION",
        find_good_model_strategy: "If compacted context still exceeds model limit (`T101`), switch to `LFM3-1.7B-GSQ-256K` or higher-context standby backend.",
        test_model_strategy: "Measure post-compaction token footprint with `estimate_content_tokens` to guarantee margin below `context_length`.",
        keep_user_active_strategy: "Preserve pinned goal, current diffs, and failing test diagnostics while pruning verbose old logs (`T99`/`T100`).",
        self_heal_offline_strategy: "Compact deterministically in-process without needing an external summarization LLM call.",
        phi_time_policy_hook: "Update `ProjectTracker` token/context telemetry and resume `active_compute_secs` once compacted.",
        recommended_tools: &["file_read", "grep_search", "recommend_model"],
        next_transitions: &["T99", "T100", "T101"],
    },
    StateSolution {
        state_id: "P_BACKEND_FAILOVER_SWITCH",
        find_good_model_strategy: "Select standby backend matching measured RAM/VRAM and disk reserve (`FunctionGemma 270M` offline fallback or verified LAN/cloud standby).",
        test_model_strategy: "MANDATORY `C_DOCTOR_RUNNING` re-verification (`T122`) before resuming checkpoint seed; invalidate stale capability cache.",
        keep_user_active_strategy: "Display honest capability badge (`OFFLINE FALLBACK: FunctionGemma-270M` or standby profile) and record `DevicePreImage::ModelSwitch` for `/undo`.",
        self_heal_offline_strategy: "Zero-network failover boots `NativeGemma3Engine` on `127.0.0.1` loopback with `COMPACT_LOCAL_CORE_TOOLS` and starts 15s reconnect probe when not air-gapped.",
        phi_time_policy_hook: "Downgrade deep-synthesis tasks to `QueuedForPrimary` / `Caveated` on Reflex fallback per `AGENTS.md` Rule 3.",
        recommended_tools: &["select_endpoint", "switch_model", "diagnose_endpoint", "check_privacy_ledger"],
        next_transitions: &["T122"],
    },
    StateSolution {
        state_id: "P_EVOLUTION_ROLLBACK",
        find_good_model_strategy: "Retain verified baseline model and log failed mutation trace to local replay without corrupting active weights.",
        test_model_strategy: "Confirm `git status` / `cargo test` matches clean baseline commit before trying next candidate (`T123`).",
        keep_user_active_strategy: "Never leave workspace broken; revert automatically so developer session continues cleanly.",
        self_heal_offline_strategy: "Execute git/worktree rollback 100% locally and record failure pattern in offline policy replay.",
        phi_time_policy_hook: "Mark failed evolution attempt `Blocked` / rolled back; escalate (`T124`) if iteration cap exhausted.",
        recommended_tools: &["file_read", "repair_plan"],
        next_transitions: &["T123", "T124"],
    },
    StateSolution {
        state_id: "T_TASK_BLOOM_COMPLETE",
        find_good_model_strategy: "Record measured tok/s, RSS, and context fit metrics for future tier routing decisions.",
        test_model_strategy: "All configured `DoD` verification checks (`cargo fmt`, `clippy`, `test`, `llm-doctor`) genuinely passed (`Verified`).",
        keep_user_active_strategy: "Deliver concise verified summary with exact touched files, measured telemetry, and empirical ETA calibration.",
        self_heal_offline_strategy: "If completed while on Reflex offline fallback, note local verification scope honestly and mark cloud-only checks if deferred.",
        phi_time_policy_hook: "Promote `TrackedTask` to `Verified` in `ProjectTracker`, freeze `TaskTimeLedger`, and calibrate `compute_empirical_eta_secs`.",
        recommended_tools: &["check_privacy_ledger", "diagnose_hardware"],
        next_transitions: &[],
    },
    StateSolution {
        state_id: "T_ABORTED_OR_ESCALATED",
        find_good_model_strategy: "Print exact hardware/RAM/disk/tier bottleneck and next concrete model/upgrade option.",
        test_model_strategy: "Preserve failing check diagnostics and `llm-doctor` trace honestly without claiming success.",
        keep_user_active_strategy: "Print durable checkpoint seed path and actionable 1-line recovery command so user can resume without losing prior work.",
        self_heal_offline_strategy: "Leave local `FunctionGemma 270M` diagnostics and checkpoint seed intact on disk for offline inspection.",
        phi_time_policy_hook: "Mark `TrackedTask` as `Blocked` in `ProjectTracker` and emit `PhiPresence` `Interrupt` summary with time ledger breakdown.",
        recommended_tools: &["repair_plan", "diagnose_endpoint", "diagnose_environment"],
        next_transitions: &[],
    },
];

/// Return all 51 canonical states (`U_START` + 50 lifecycle states).
pub fn all_states() -> &'static [StateMachineState] {
    STATES
}

/// Return all 124 canonical transitions (`T01`..`T124`).
pub fn all_transitions() -> &'static [StateMachineTransition] {
    TRANSITIONS
}

/// Return all 51 canonical per-state solutions.
pub fn all_solutions() -> &'static [StateSolution] {
    SOLUTIONS
}

/// Look up a state by exact ID.
pub fn find_state(id: &str) -> Option<&'static StateMachineState> {
    STATES.iter().find(|s| s.id == id)
}

/// Look up a transition by exact ID (`T01`..`T124`).
pub fn find_transition(id: &str) -> Option<&'static StateMachineTransition> {
    TRANSITIONS.iter().find(|t| t.id == id)
}

/// Return all outbound transitions from `state_id`.
pub fn transitions_from(state_id: &str) -> Vec<&'static StateMachineTransition> {
    TRANSITIONS.iter().filter(|t| t.from == state_id).collect()
}

/// Return all inbound transitions targeting `state_id`.
pub fn transitions_to(state_id: &str) -> Vec<&'static StateMachineTransition> {
    TRANSITIONS.iter().filter(|t| t.to == state_id).collect()
}

/// Return the canonical [`StateSolution`] for `id` (total map over all 51 states).
pub fn solution_for_state(id: &str) -> Option<&'static StateSolution> {
    SOLUTIONS.iter().find(|s| s.state_id == id)
}

/// Exact layer topology specifications (`KvLayerSpec`) for the local 4-tier
/// cohort and optional 32B upgrade, used by [`measure_exact_footprint_bytes`].
pub fn cohort_layer_specs(model_id: &str) -> Vec<KvLayerSpec> {
    match model_id {
        "boot-assistant" => {
            // FunctionGemma 270M (Gemma3 18 layers: 15 SWA w=512 + 3 global full attention, 1 KV head, dim=256)
            (0..18)
                .map(|i| {
                    if i % 6 == 5 {
                        KvLayerSpec::full_attention(i, 1, 256)
                    } else {
                        KvLayerSpec::sliding_window(i, 1, 256, 512)
                    }
                })
                .collect()
        }
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-slq" => {
            // LFM3 1.7B hybrid (16 ShortConv + 8 FullAttention GQA 8 heads x 64 dim)
            (0..24)
                .map(|i| {
                    if matches!(i, 2 | 5 | 8 | 11 | 14 | 17 | 20 | 23) {
                        KvLayerSpec::full_attention(i, 8, 64)
                    } else {
                        KvLayerSpec::short_conv(i, 2048, 3)
                    }
                })
                .collect()
        }
        LFM3_LOOPED_MODEL_ID => {
            // LFM3-Omni-2B Looped-Latent (40 unrolled layers: 28 ShortConv + 12 FullAttention)
            (0..40)
                .map(|i| {
                    if i % 4 == 3 || i == 38 || i == 39 {
                        KvLayerSpec::full_attention(i, 8, 64)
                    } else {
                        KvLayerSpec::short_conv(i, 2048, 3)
                    }
                })
                .collect()
        }
        BONSAI_27B_MODEL_ID => {
            // Ternary-Bonsai-2.5-27B (64 layers: 48 GatedDeltaNet + 16 FullAttention GQA 8x128)
            (0..64)
                .map(|i| {
                    if i % 4 == 3 {
                        KvLayerSpec::full_attention(i, 8, 128)
                    } else {
                        KvLayerSpec::gated_delta_net(i, 4096, 4, 32, 128, 128)
                    }
                })
                .collect()
        }
        INKLING_2_MINI_MODEL_ID => {
            // Inkling-2-Mini (48 unrolled layers: bounded SWA 4096 on 36 layers + 12 FullAttention 4x128)
            (0..48)
                .map(|i| {
                    if i % 4 == 3 {
                        KvLayerSpec::full_attention(i, 4, 128)
                    } else {
                        KvLayerSpec::sliding_window(i, 4, 128, 4096)
                    }
                })
                .collect()
        }
        _ => {
            // Dense 32B (e.g., Qwen2.5-Coder-32B: 64 FullAttention layers, 8 KV heads x 128 dim)
            (0..64)
                .map(|i| KvLayerSpec::full_attention(i, 8, 128))
                .collect()
        }
    }
}

/// Exact memory footprint in bytes (`weight_bytes + recurrent + kv_bytes + runtime_scratch_bytes`).
pub fn measure_exact_footprint_bytes(
    weight_bytes: u64,
    layer_specs: &[KvLayerSpec],
    kv_precision: KvPrecision,
    ctx_len: usize,
    runtime_scratch_bytes: u64,
) -> u64 {
    let recurrent = measure_recurrent_state_bytes(layer_specs);
    let kv = measure_kv_bytes(layer_specs, kv_precision, ctx_len);
    weight_bytes
        .saturating_add(recurrent)
        .saturating_add(kv)
        .saturating_add(runtime_scratch_bytes)
}

/// Largest context length in [`CONTEXT_TIER_LADDER`] whose exact footprint
/// (`weight + recurrent + kv + scratch`) fits inside `usable_bytes`.
pub fn max_safe_context_for_budget(
    usable_bytes: u64,
    weight_bytes: u64,
    layer_specs: &[KvLayerSpec],
    kv_precision: KvPrecision,
    runtime_scratch_bytes: u64,
) -> Option<usize> {
    CONTEXT_TIER_LADDER
        .iter()
        .copied()
        .filter(|&ctx| {
            measure_exact_footprint_bytes(
                weight_bytes,
                layer_specs,
                kv_precision,
                ctx,
                runtime_scratch_bytes,
            ) <= usable_bytes
        })
        .max()
}

/// Compute measured usable accelerator/host memory in bytes for `hw`
/// (`None` when free RAM/VRAM was not genuinely measured).
///
/// Strict `AGENTS.md` Rule 4 invariant:
/// - Discrete GPUs (`!unified_memory && vram_total_mb > 0 && preferred_backend().is_gpu()`)
///   use ONLY `usable_discrete_vram_mb()` when `vram_free_measured == true` (returning `None`
///   when unmeasured, never falling back to host `ram_available_mb`).
/// - Unified-memory GPUs use `effective_accelerator_memory_mb()` (returning `None` when working
///   set / available memory is unmeasured).
/// - CPU-only hosts use `ram_available_mb` when `ram_available_measured == true`.
pub fn usable_memory_bytes_for_profile(hw: &HardwareProfile) -> Option<u64> {
    if let Some(gpu) = hw.primary_gpu() {
        if !gpu.unified_memory && gpu.vram_total_mb > 0 && hw.preferred_backend().is_gpu() {
            let vram_mb = hw.usable_discrete_vram_mb();
            return if vram_mb > 0 {
                Some(vram_mb.saturating_mul(1024 * 1024))
            } else {
                None
            };
        }
        if gpu.unified_memory {
            let accel_mb = hw.effective_accelerator_memory_mb();
            return if accel_mb > 0 {
                Some(accel_mb.saturating_mul(1024 * 1024))
            } else {
                None
            };
        }
    }

    if !hw.ram_available_measured || hw.ram_available_mb == 0 {
        return None;
    }
    Some(hw.ram_available_mb.saturating_mul(1024 * 1024))
}

fn effective_memory_mb_for_hw(hw: &HardwareProfile) -> (u64, bool) {
    match usable_memory_bytes_for_profile(hw) {
        Some(bytes) => (bytes / (1024 * 1024), true),
        None => (0, false),
    }
}

/// Unforgeable in-process witness of a live OS free-disk-space probe (`statvfs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbedDiskSpace {
    available_mb: u64,
}

impl ProbedDiskSpace {
    /// Probe free disk space at `path` via the OS (`statvfs` / platform disk probe).
    /// Returns `None` when free disk space could not be measured.
    pub fn probe(path: &std::path::Path) -> Option<Self> {
        let (mb, measured) = crate::boot::model::detect_available_disk_measured(path);
        measured.then_some(Self { available_mb: mb })
    }

    pub const fn available_mb(self) -> u64 {
        self.available_mb
    }
}

/// Build an exact byte-budget host model upgrade scorecard (`AGENTS.md` Rule 4).
pub fn build_host_upgrade_scorecard(
    hw: &HardwareProfile,
    disk_mb: Option<u64>,
    disk_measured: bool,
    dev_ci_mode: bool,
) -> HostUpgradeScorecard {
    let usable_bytes = usable_memory_bytes_for_profile(hw);
    let usable_mb = usable_bytes.map(|b| b / (1024 * 1024));
    let effective_disk_measured = disk_measured && disk_mb.is_some();
    let effective_disk_mb = if effective_disk_measured {
        disk_mb
    } else {
        None
    };

    struct CandidateDef {
        model_id: &'static str,
        tier_label: &'static str,
        weight_bytes: u64,
        kv_precision: KvPrecision,
        kv_label: &'static str,
        target_ctx: usize,
        scratch_bytes: u64,
        cached_download_mb: u64,
    }

    let defs = [
        CandidateDef {
            model_id: "boot-assistant",
            tier_label: "Tier 1: Reflex / Always-On Monitor",
            weight_bytes: MODEL_SIZE_BYTES,
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 32_768,
            scratch_bytes: 160 * 1024 * 1024,
            cached_download_mb: 0,
        },
        CandidateDef {
            model_id: "lfm3-1.7b-gsq-1gb",
            tier_label: "Tier 2: Fast Local Worker",
            weight_bytes: LFM3_1GB_MODEL_SIZE_BYTES,
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 65_536,
            scratch_bytes: 320 * 1024 * 1024,
            cached_download_mb: 0,
        },
        CandidateDef {
            model_id: LFM3_LOOPED_MODEL_ID,
            tier_label: "Tier 2+: Looped-Latent Omni",
            weight_bytes: LFM3_LOOPED_MODEL_SIZE_BYTES,
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 65_536,
            scratch_bytes: 384 * 1024 * 1024,
            cached_download_mb: 0,
        },
        CandidateDef {
            model_id: BONSAI_27B_MODEL_ID,
            tier_label: "Tier 3: Deep Local Coder",
            weight_bytes: BONSAI_27B_MODEL_SIZE_BYTES,
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 32_768,
            scratch_bytes: 640 * 1024 * 1024,
            cached_download_mb: 0,
        },
        CandidateDef {
            model_id: INKLING_2_MINI_MODEL_ID,
            tier_label: "Tier 4: Flagship Deep MoE",
            weight_bytes: INKLING_2_MINI_MODEL_SIZE_BYTES,
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 32_768,
            scratch_bytes: 800 * 1024 * 1024,
            cached_download_mb: 0,
        },
        CandidateDef {
            model_id: "qwen2.5-coder-32b-q4_k_m",
            tier_label: "Optional Host Upgrade (Dense 32B Q4_K_M)",
            weight_bytes: 19_864_223_744, // ~18.5 GiB Q4_K_M
            kv_precision: KvPrecision::GsqQ4_0,
            kv_label: "gsq_q4_0",
            target_ctx: 32_768,
            scratch_bytes: 1024 * 1024 * 1024,
            cached_download_mb: 18_944,
        },
    ];

    let candidates = defs
        .into_iter()
        .map(|def| {
            let specs = cohort_layer_specs(def.model_id);
            let recurrent = measure_recurrent_state_bytes(&specs);
            let kv = measure_kv_bytes(&specs, def.kv_precision, def.target_ctx);
            let total_bytes = measure_exact_footprint_bytes(
                def.weight_bytes,
                &specs,
                def.kv_precision,
                def.target_ctx,
                def.scratch_bytes,
            );
            let total_mb = total_bytes.div_ceil(1024 * 1024);
            let max_safe_context = usable_bytes.and_then(|u| {
                max_safe_context_for_budget(
                    u,
                    def.weight_bytes,
                    &specs,
                    def.kv_precision,
                    def.scratch_bytes,
                )
            });
            let fits_memory = usable_bytes.is_some_and(|u| total_bytes <= u);
            let fits_standard_disk = effective_disk_measured
                && effective_disk_mb
                    .is_some_and(|d| d >= def.cached_download_mb + STANDARD_DISK_RESERVE_MB);
            let fits_dev_ci_disk = effective_disk_measured
                && effective_disk_mb
                    .is_some_and(|d| d >= def.cached_download_mb + DEV_CI_DISK_RESERVE_MB);

            let verdict = if usable_bytes.is_none() || !effective_disk_measured {
                "UNMEASURED: cannot assert hardware fit without measured RAM/disk".to_string()
            } else if !fits_memory {
                "DOES_NOT_FIT_MEMORY: exceeds usable memory budget".to_string()
            } else if dev_ci_mode && !fits_dev_ci_disk {
                "DISK_GUARD_BLOCKED: violates 204,800 MiB dev CI floor".to_string()
            } else if !fits_standard_disk {
                "DISK_LOW: violates 4,096 MiB standard reserve".to_string()
            } else if def.cached_download_mb > 0 {
                "CONDITIONAL_UPGRADE: fits memory and disk reserve".to_string()
            } else {
                "READY: fits measured memory and disk reserves".to_string()
            };

            HostUpgradeCandidate {
                model_id: def.model_id.to_string(),
                tier_label: def.tier_label.to_string(),
                weight_bytes: def.weight_bytes,
                recurrent_state_bytes: recurrent,
                kv_bytes: kv,
                runtime_scratch_bytes: def.scratch_bytes,
                total_required_bytes: total_bytes,
                total_required_mb: total_mb,
                kv_precision: def.kv_label.to_string(),
                target_context: def.target_ctx,
                max_safe_context,
                fits_memory,
                fits_standard_disk,
                fits_dev_ci_disk,
                verdict,
            }
        })
        .collect();

    HostUpgradeScorecard {
        usable_memory_bytes: usable_bytes,
        usable_memory_mb: usable_mb,
        disk_available_mb: effective_disk_mb,
        disk_measured: effective_disk_measured,
        standard_disk_reserve_mb: STANDARD_DISK_RESERVE_MB,
        dev_ci_disk_reserve_mb: DEV_CI_DISK_RESERVE_MB,
        dev_ci_mode,
        simulated: hw.simulated,
        measurement_source: if hw.simulated {
            "simulated_profile".to_string()
        } else if usable_bytes.is_none() {
            "unmeasured_fallback".to_string()
        } else if hw.probed_in_process {
            "measured_hardware_probe".to_string()
        } else {
            "caller_supplied_profile".to_string()
        },
        candidates,
    }
}

/// Build a [`HostUpgradeScorecard`] using a live OS [`ProbedDiskSpace`] witness.
pub fn build_host_upgrade_scorecard_with_probed_disk(
    hw: &HardwareProfile,
    probed_disk: Option<ProbedDiskSpace>,
    dev_ci_mode: bool,
) -> HostUpgradeScorecard {
    build_host_upgrade_scorecard(
        hw,
        probed_disk.map(ProbedDiskSpace::available_mb),
        probed_disk.is_some(),
        dev_ci_mode,
    )
}

fn infer_network_posture(
    state_id: &str,
    simulated_override: Option<&SimScenarioState>,
) -> NetworkPosture {
    if let Some(sim) = simulated_override {
        if sim.simulated_network_online == Some(false) {
            return NetworkPosture::SovereignOffline;
        }
        if let Some(ep) = sim.endpoint.as_deref() {
            let lower = ep.to_ascii_lowercase();
            if lower.contains("127.0.0.1") || lower.contains("localhost") || lower.contains("[::1]")
            {
                return NetworkPosture::LocalLoopback;
            }
            if lower.contains(".ts.net")
                || lower.contains("ngrok")
                || lower.contains("trycloudflare")
                || lower.contains("192.168.")
                || lower.contains("10.")
            {
                return NetworkPosture::LanTunnel;
            }
            return NetworkPosture::CloudKeyed;
        }
    }

    match state_id {
        "E_REMOTE_TUNNEL_UNREACHABLE" | "E_REMOTE_SERVING_READY" => NetworkPosture::LanTunnel,
        "E_CLOUD_KEY_MISSING_OR_INVALID"
        | "E_CLOUD_TIER_OR_POLICY_ERROR"
        | "E_CLOUD_SERVING_READY"
        | "F_CLOUD_RATE_LIMIT_429" => NetworkPosture::CloudKeyed,
        "H_INSTALL_DOCKER_NET_ISOLATED"
        | "E_LOCAL_PORT_CONFLICT"
        | "E_LOCAL_WARMING_UP"
        | "E_LOCAL_SERVING_READY"
        | "E_LOCAL_BOOT_WEIGHT_OOM"
        | "E_LOCAL_BOOT_KV_OOM"
        | "E_LOCAL_CPU_OFFLOAD_THRASH" => NetworkPosture::LocalLoopback,
        "P_BACKEND_FAILOVER_SWITCH"
        | "F_ENGINE_MIDTASK_CRASH_FROST"
        | "P_CHECKPOINT_SEED_SAVED" => NetworkPosture::SovereignOffline,
        _ => NetworkPosture::LocalLoopback,
    }
}

/// Compute per-state system resource recommendations (memory, disk, compute, network),
/// strictly separating simulated inputs (`simulated: true`), caller-supplied profiles,
/// and live in-process OS hardware/disk probes (`probed_in_process: true`).
///
/// A bare `disk_mb: Option<u64>` argument without an explicit `disk_measured == true`
/// scenario probe or [`ProbedDiskSpace`] OS witness never sets `disk_measured = true`.
pub fn recommend_resources_for_state(
    state_id: &str,
    measured_hw: Option<&HardwareProfile>,
    disk_mb: Option<u64>,
    simulated_override: Option<&SimScenarioState>,
) -> ResourceRecommendation {
    let _ = disk_mb;
    recommend_resources_for_state_with_probed_disk(state_id, measured_hw, None, simulated_override)
}

/// Compute per-state system resource recommendations using an explicit OS
/// [`ProbedDiskSpace`] free-space witness when non-simulated disk availability
/// has been probed on this host.
pub fn recommend_resources_for_state_with_probed_disk(
    state_id: &str,
    measured_hw: Option<&HardwareProfile>,
    probed_disk: Option<ProbedDiskSpace>,
    simulated_override: Option<&SimScenarioState>,
) -> ResourceRecommendation {
    let is_sim_override = simulated_override.is_some();
    let hw_is_sim = measured_hw.is_some_and(|h| h.simulated);
    let simulated = is_sim_override || hw_is_sim;
    let hw_usable_measured =
        measured_hw.is_some_and(|h| usable_memory_bytes_for_profile(h).is_some());
    let hw_probed_in_process = measured_hw.is_some_and(|h| !h.simulated && h.probed_in_process);
    let measurement_source = if is_sim_override {
        "simulated_scenario"
    } else if hw_is_sim {
        "simulated_profile"
    } else if !hw_usable_measured {
        "unmeasured_fallback"
    } else if hw_probed_in_process {
        "measured_hardware_probe"
    } else {
        "caller_supplied_profile"
    };

    let (eff_ram_mb, ram_measured) = if let Some(sim) = simulated_override {
        let sim_ram_measured = sim.ram_measured.unwrap_or(false);
        if let Some(ram) = sim.ram_available_mb {
            (if sim_ram_measured { ram } else { 0 }, sim_ram_measured)
        } else if let Some(ref hw) = sim.hardware {
            if sim.ram_measured == Some(false) {
                (0, false)
            } else {
                effective_memory_mb_for_hw(hw)
            }
        } else {
            (0, false)
        }
    } else if let Some(hw) = measured_hw {
        effective_memory_mb_for_hw(hw)
    } else {
        (0, false)
    };

    let (eff_disk_mb, eff_disk_measured) = if let Some(sim) = simulated_override {
        let sim_disk_measured = sim.disk_measured.unwrap_or(false);
        let sim_disk = sim
            .disk_available_mb
            .or_else(|| sim.hardware.as_ref().and_then(|h| h.disk_available_mb));
        if sim_disk_measured && sim_disk.is_some() {
            (sim_disk, true)
        } else {
            (None, false)
        }
    } else if let Some(pd) = probed_disk {
        (Some(pd.available_mb()), true)
    } else {
        (None, false)
    };

    let is_dev_ci_state = matches!(
        state_id,
        "R_SESSION_HEADLESS_CI"
            | "R_EVOLUTION_MUTATION_GATE"
            | "H_INSTALL_NATIVE_DEP_FAIL"
            | "H_INSTALL_FEATURE_FOOTGUN"
            | "F_VERIFY_OR_EVOLUTION_FAIL"
            | "P_EVOLUTION_ROLLBACK"
    );
    let disk_reserve_mb = if is_dev_ci_state {
        DEV_CI_DISK_RESERVE_MB
    } else {
        STANDARD_DISK_RESERVE_MB
    };

    // Tier & model selection grounded in measured/simulated RAM
    let (compute_tier, recommended_model_id, memory_target_mb, memory_min_mb, context_length) =
        if !ram_measured || eff_ram_mb < 520 {
            (
                CascadeTier::Reflex,
                "boot-assistant".to_string(),
                520,
                520,
                8_192,
            )
        } else if matches!(
            state_id,
            "E_LOCAL_BOOT_WEIGHT_OOM"
                | "F_ENGINE_MIDTASK_CRASH_FROST"
                | "P_BACKEND_FAILOVER_SWITCH"
                | "P_CHECKPOINT_SEED_SAVED"
        ) {
            (
                CascadeTier::Reflex,
                "boot-assistant".to_string(),
                520,
                520,
                32_768,
            )
        } else if eff_ram_mb >= 12_288
            && matches!(
                state_id,
                "R_SWARM_MULTI_AGENT_ACTIVE"
                    | "R_EVOLUTION_MUTATION_GATE"
                    | "R_SESSION_INTERACTIVE_TUI"
                    | "C_COUPLED_BLOOM_READY"
            )
        {
            (
                CascadeTier::Deep,
                INKLING_2_MINI_MODEL_ID.to_string(),
                11_450,
                10_900,
                65_536,
            )
        } else if eff_ram_mb >= 8_192 {
            (
                CascadeTier::Deep,
                BONSAI_27B_MODEL_ID.to_string(),
                7_600,
                7_450,
                32_768,
            )
        } else if eff_ram_mb >= 1_580 {
            (
                CascadeTier::Fast,
                "lfm3-1.7b-gsq-1gb".to_string(),
                1_580,
                1_580,
                65_536,
            )
        } else {
            (
                CascadeTier::Reflex,
                "boot-assistant".to_string(),
                520,
                520,
                32_768,
            )
        };

    let max_parallel_agents = match state_id {
        "E_LOCAL_BOOT_KV_OOM"
        | "E_LOCAL_BOOT_WEIGHT_OOM"
        | "E_LOCAL_CPU_OFFLOAD_THRASH"
        | "F_ENGINE_MIDTASK_CRASH_FROST"
        | "P_SELF_HEAL_BACKOFF_RETRY"
        | "P_CHECKPOINT_SEED_SAVED"
        | "P_BACKEND_FAILOVER_SWITCH" => 1,
        "R_SWARM_MULTI_AGENT_ACTIVE" if eff_ram_mb >= 65_536 => 8,
        "R_SWARM_MULTI_AGENT_ACTIVE" if eff_ram_mb >= 16_384 => 4,
        "R_SWARM_MULTI_AGENT_ACTIVE" => 2,
        _ if compute_tier == CascadeTier::Deep && eff_ram_mb >= 32_768 => 4,
        _ if compute_tier == CascadeTier::Fast => 2,
        _ => 1,
    };

    let memory_action = if !ram_measured {
        "Memory unmeasured: default to 520 MiB Reflex footprint or verified remote endpoint; probe hardware before allocating local weights.".to_string()
    } else if eff_ram_mb < memory_min_mb {
        format!(
            "Available memory ({eff_ram_mb} MiB) is below {memory_min_mb} MiB target for `{recommended_model_id}`; shed KV slots (`-np 1`), enable `RotatedQ4_0` KV, or fail over to remote/Reflex."
        )
    } else {
        format!(
            "Measured/budgeted memory ({eff_ram_mb} MiB) covers `{recommended_model_id}` ({memory_target_mb} MiB target at {context_length} ctx)."
        )
    };

    let disk_action = if !eff_disk_measured {
        format!(
            "Free disk unmeasured: block uncached model downloads until >= {disk_reserve_mb} MiB reserve is verified."
        )
    } else if let Some(avail) = eff_disk_mb {
        if avail < disk_reserve_mb {
            format!(
                "Disk low ({avail} MiB < {disk_reserve_mb} MiB reserve): run `selfware guide --clean unused` and halt uncached downloads."
            )
        } else {
            format!(
                "Disk OK ({avail} MiB free >= {disk_reserve_mb} MiB reserve): safe for checkpointing and local ops."
            )
        }
    } else {
        format!("Verify >= {disk_reserve_mb} MiB disk reserve before model operations.")
    };

    let compute_action = format!(
        "Run `{}` tier (`{recommended_model_id}`, max_parallel_agents={max_parallel_agents}) for state `{state_id}`.",
        compute_tier.as_str()
    );

    let network_mode = infer_network_posture(state_id, simulated_override);
    let network_action = match network_mode {
        NetworkPosture::SovereignOffline => {
            "Enforce 0 outbound network bytes; use local FunctionGemma 270M NativeGemma3Engine fallback and local git/cargo checks."
                .to_string()
        }
        NetworkPosture::LocalLoopback => {
            "Bind strictly to 127.0.0.1 loopback with NO_PROXY=127.0.0.1,localhost; avoid external credential leaks."
                .to_string()
        }
        NetworkPosture::LanTunnel => {
            "Validate private LAN/Tailscale/tunnel TLS and block SSRF/IMDS endpoints before /v1/models probe."
                .to_string()
        }
        NetworkPosture::CloudKeyed => {
            "Use HTTPS with SELFWARE_API_KEY env var (never plaintext TOML or URL userinfo) and keep local Reflex standby ready."
                .to_string()
        }
    };

    let guidance_text = format!(
        "state={state_id} model={recommended_model_id} ctx={context_length} mem={memory_action} disk={disk_action} compute={compute_action} net={network_action}"
    );
    let prompt_token_estimate = estimate_content_tokens(&guidance_text);

    ResourceRecommendation {
        state_id: state_id.to_string(),
        memory_target_mb,
        memory_min_mb,
        memory_action,
        disk_reserve_mb,
        disk_measured: eff_disk_measured,
        disk_action,
        compute_tier,
        max_parallel_agents,
        compute_action,
        network_mode,
        network_action,
        recommended_model_id,
        context_length,
        simulated,
        measurement_source: measurement_source.to_string(),
        prompt_token_estimate,
    }
}

/// Verify structural completeness and full reachability of the 50-state / 124-transition graph:
/// - Exact counts (`50` states, `124` transitions `T01`..`T124`, `50` solutions)
/// - All 4 planes (`user`, `harness`, `engine`, `coupled`) and 4 garden statuses (`GROW`, `BLOOM`, `WILT`, `FROST`) present
/// - Every transition `from`/`to` resolves to a valid state
/// - Every non-terminal state has `>= 1` outbound transition and terminal states have `0`
/// - All 50 states are reachable from `U_START`
/// - Every state has a matching `StateSolution` whose `next_transitions` match outbound transitions
pub fn transition_graph_reachability_check() -> Result<()> {
    if STATES.len() != 51 {
        bail!(
            "Expected 51 states matching canonical JSON, found {}",
            STATES.len()
        );
    }
    if TRANSITIONS.len() != 124 {
        bail!("Expected 124 transitions, found {}", TRANSITIONS.len());
    }
    if SOLUTIONS.len() != STATES.len() {
        bail!(
            "Expected {} state solutions, found {}",
            STATES.len(),
            SOLUTIONS.len()
        );
    }

    let mut state_ids = BTreeSet::new();
    let mut planes = BTreeSet::new();
    let mut statuses = BTreeSet::new();
    let mut terminals = Vec::new();
    for s in STATES {
        if !state_ids.insert(s.id) {
            bail!("Duplicate state id `{}`", s.id);
        }
        planes.insert(s.plane);
        statuses.insert(s.garden_status);
        if s.terminal {
            terminals.push(s.id);
        }
    }
    if planes.len() != 4 {
        bail!("Expected all 4 planes, found {}", planes.len());
    }
    if statuses.len() != 4 {
        bail!("Expected all 4 garden statuses, found {}", statuses.len());
    }
    if terminals != vec!["T_TASK_BLOOM_COMPLETE", "T_ABORTED_OR_ESCALATED"] {
        bail!("Unexpected terminal states: {terminals:?}");
    }

    let mut trans_ids = BTreeSet::new();
    for (idx, t) in TRANSITIONS.iter().enumerate() {
        let expected_id = format!("T{:02}", idx + 1);
        if t.id != expected_id {
            bail!("Expected transition `{expected_id}`, found `{}`", t.id);
        }
        if !trans_ids.insert(t.id) {
            bail!("Duplicate transition id `{}`", t.id);
        }
        if !state_ids.contains(t.from) {
            bail!(
                "Transition `{}` references unknown `from` state `{}`",
                t.id,
                t.from
            );
        }
        if !state_ids.contains(t.to) {
            bail!(
                "Transition `{}` references unknown `to` state `{}`",
                t.id,
                t.to
            );
        }
    }

    for s in STATES {
        let outbound = transitions_from(s.id);
        if s.terminal && !outbound.is_empty() {
            bail!("Terminal state `{}` must have 0 outbound transitions", s.id);
        }
        if !s.terminal && outbound.is_empty() {
            bail!("Non-terminal state `{}` has 0 outbound transitions", s.id);
        }
    }

    // BFS from U_START
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert("U_START");
    queue.push_back("U_START");
    while let Some(cur) = queue.pop_front() {
        for tr in transitions_from(cur) {
            if visited.insert(tr.to) {
                queue.push_back(tr.to);
            }
        }
    }
    if visited.len() != STATES.len() {
        let missing: Vec<&str> = state_ids.difference(&visited).copied().collect();
        bail!("Unreachable states from U_START: {missing:?}");
    }

    // Total solution coverage check
    let mut sol_ids = BTreeSet::new();
    for sol in SOLUTIONS {
        if !state_ids.contains(sol.state_id) {
            bail!("StateSolution references unknown state `{}`", sol.state_id);
        }
        if !sol_ids.insert(sol.state_id) {
            bail!("Duplicate StateSolution for `{}`", sol.state_id);
        }
        if sol.find_good_model_strategy.is_empty()
            || sol.test_model_strategy.is_empty()
            || sol.keep_user_active_strategy.is_empty()
            || sol.self_heal_offline_strategy.is_empty()
            || sol.phi_time_policy_hook.is_empty()
        {
            bail!(
                "Incomplete strategy text in StateSolution `{}`",
                sol.state_id
            );
        }
        let expected_outbound: BTreeSet<&str> = transitions_from(sol.state_id)
            .into_iter()
            .map(|t| t.id)
            .collect();
        let actual_outbound: BTreeSet<&str> = sol.next_transitions.iter().copied().collect();
        if expected_outbound != actual_outbound {
            bail!(
                "StateSolution `{}` next_transitions {actual_outbound:?} != graph outbound {expected_outbound:?}",
                sol.state_id
            );
        }
    }
    if sol_ids.len() != STATES.len() {
        bail!(
            "Expected {} unique solutions, found {}",
            STATES.len(),
            sol_ids.len()
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_m2_max_measured() -> HardwareProfile {
        let mut hw = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M2 Max","cpu_cores":12,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":98304,"ram_available_mb":72000,"ram_available_measured":true,"metal_working_set_mb":65536,"gpus":[{"vendor":"Apple","name":"Apple M2 Max","vram_total_mb":98304,"vram_free_mb":65536,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m2-max"}]}"#,
        )
        .unwrap();
        hw.simulated = false;
        hw.disk_available_mb = Some(232_857);
        hw
    }

    #[test]
    fn state_machine_has_exact_canonical_states_124_transitions_and_enums() {
        // Canonical `selfware_harness_inference_state_machine.json` has 51 states (`U_START` + 50 lifecycle states)
        // and 124 transitions (`T01`..`T124`).
        assert_eq!(all_states().len(), 51);
        assert_eq!(all_transitions().len(), 124);
        assert_eq!(all_solutions().len(), 51);
        assert_eq!(all_states().first().unwrap().id, "U_START");
        assert_eq!(all_states().last().unwrap().id, "T_ABORTED_OR_ESCALATED");
        assert_eq!(all_transitions().first().unwrap().id, "T01");
        assert_eq!(all_transitions().last().unwrap().id, "T124");
    }

    #[test]
    fn transition_graph_reachability_check_succeeds() {
        transition_graph_reachability_check().expect("50-state/124-transition graph must be valid");
    }

    #[test]
    fn all_50_states_have_complete_solutions_and_valid_next_transitions() {
        for state in all_states() {
            let sol = solution_for_state(state.id)
                .unwrap_or_else(|| panic!("missing solution for {}", state.id));
            assert!(!sol.recommended_tools.is_empty());
            for &tr_id in sol.next_transitions {
                let tr = find_transition(tr_id)
                    .unwrap_or_else(|| panic!("missing transition {tr_id} in {}", state.id));
                assert_eq!(tr.from, state.id);
            }
        }
    }

    #[test]
    fn resource_recommendation_separates_simulated_true_from_measured_probes() {
        // Deserialized JSON HardwareProfile with `simulated = false` and bare caller `Some(232_857)`
        // was NOT probed in-process and ran no OS disk probe: must report `"caller_supplied_profile"`
        // and `disk_measured == false`.
        let caller_supplied = sample_m2_max_measured();
        assert!(!caller_supplied.probed_in_process);
        let rec_caller = recommend_resources_for_state(
            "R_SESSION_INTERACTIVE_TUI",
            Some(&caller_supplied),
            Some(232_857),
            None,
        );
        assert!(!rec_caller.simulated);
        assert_eq!(rec_caller.measurement_source, "caller_supplied_profile");
        assert!(!rec_caller.disk_measured);
        assert!(rec_caller.disk_action.contains("unmeasured"));
        assert_eq!(rec_caller.compute_tier, CascadeTier::Deep);
        assert_eq!(rec_caller.recommended_model_id, INKLING_2_MINI_MODEL_ID);
        assert!(rec_caller.prompt_token_estimate > 0);

        // Omitted `ram_measured` and `disk_measured` in SimScenarioState MUST default to `false`!
        let sim_omitted_flags = SimScenarioState {
            ram_available_mb: Some(16_384),
            ram_measured: None,
            disk_available_mb: Some(50_000),
            disk_measured: None,
            ..Default::default()
        };
        let rec_omitted = recommend_resources_for_state(
            "R_SESSION_INTERACTIVE_TUI",
            Some(&caller_supplied),
            Some(232_857),
            Some(&sim_omitted_flags),
        );
        assert!(rec_omitted.simulated);
        assert!(!rec_omitted.disk_measured);
        assert!(rec_omitted.memory_action.contains("unmeasured"));
        assert!(rec_omitted.disk_action.contains("unmeasured"));

        // Live in-process `probe_hardware()` + real OS disk probe reports `"measured_hardware_probe"`
        // when host memory is measured.
        let live_hw = crate::engine::hardware_probe::probe_hardware();
        let tmp = tempfile::tempdir().unwrap();
        let probed_disk = ProbedDiskSpace::probe(tmp.path());
        let rec_live = recommend_resources_for_state_with_probed_disk(
            "R_SESSION_INTERACTIVE_TUI",
            Some(&live_hw),
            probed_disk,
            None,
        );
        if !live_hw.simulated && usable_memory_bytes_for_profile(&live_hw).is_some() {
            assert!(live_hw.probed_in_process);
            assert_eq!(rec_live.measurement_source, "measured_hardware_probe");
        }
        assert_eq!(rec_live.disk_measured, probed_disk.is_some());

        let sim_override = SimScenarioState {
            ram_available_mb: Some(1_024),
            ram_measured: Some(true),
            disk_available_mb: Some(3_000),
            disk_measured: Some(true),
            state_machine_id: Some("F_ENGINE_MIDTASK_CRASH_FROST".to_string()),
            simulated_network_online: Some(false),
            ..Default::default()
        };
        let rec_sim = recommend_resources_for_state(
            "F_ENGINE_MIDTASK_CRASH_FROST",
            Some(&caller_supplied),
            Some(232_857),
            Some(&sim_override),
        );
        assert!(rec_sim.simulated);
        assert_eq!(rec_sim.measurement_source, "simulated_scenario");
        assert_eq!(rec_sim.network_mode, NetworkPosture::SovereignOffline);
        assert_eq!(rec_sim.compute_tier, CascadeTier::Reflex);
        assert_eq!(rec_sim.max_parallel_agents, 1);
        assert!(rec_sim.disk_measured);
        assert!(rec_sim.disk_action.contains("Disk low"));

        let unmeasured = recommend_resources_for_state("U_START", None, None, None);
        assert!(!unmeasured.simulated);
        assert!(!unmeasured.disk_measured);
        assert_eq!(unmeasured.measurement_source, "unmeasured_fallback");
        assert!(unmeasured.memory_action.contains("unmeasured"));
    }

    #[test]
    fn host_upgrade_scorecard_uses_exact_byte_budget_math_and_reserves() {
        let measured = sample_m2_max_measured();
        // Without an explicit disk_measured == true probe, hw.disk_available_mb never makes disk_measured true.
        let unprobed_disk_sc = build_host_upgrade_scorecard(&measured, None, false, true);
        assert!(!unprobed_disk_sc.disk_measured);
        assert_eq!(
            unprobed_disk_sc.measurement_source,
            "caller_supplied_profile"
        );

        let scorecard = build_host_upgrade_scorecard(&measured, Some(232_857), true, true);
        assert!(!scorecard.simulated);
        assert_eq!(scorecard.measurement_source, "caller_supplied_profile");
        assert_eq!(scorecard.standard_disk_reserve_mb, 4_096);
        assert_eq!(scorecard.dev_ci_disk_reserve_mb, 204_800);

        let live_hw = crate::engine::hardware_probe::probe_hardware();
        let tmp = tempfile::tempdir().unwrap();
        let live_sc = build_host_upgrade_scorecard_with_probed_disk(
            &live_hw,
            ProbedDiskSpace::probe(tmp.path()),
            false,
        );
        if !live_hw.simulated && usable_memory_bytes_for_profile(&live_hw).is_some() {
            assert_eq!(live_sc.measurement_source, "measured_hardware_probe");
        }

        let fg = scorecard
            .candidates
            .iter()
            .find(|c| c.model_id == "boot-assistant")
            .unwrap();
        assert!(fg.fits_memory);
        assert!(fg.fits_standard_disk);
        assert!(fg.fits_dev_ci_disk);
        assert_eq!(fg.max_safe_context, Some(262_144));

        let qwen32 = scorecard
            .candidates
            .iter()
            .find(|c| c.model_id == "qwen2.5-coder-32b-q4_k_m")
            .unwrap();
        assert!(qwen32.fits_memory);
        // 232,857 - 18,944 = 213,913 >= 204,800
        assert!(qwen32.fits_dev_ci_disk);

        // Tight disk fails dev CI floor
        let tight = build_host_upgrade_scorecard(&measured, Some(210_000), true, true);
        let qwen_tight = tight
            .candidates
            .iter()
            .find(|c| c.model_id == "qwen2.5-coder-32b-q4_k_m")
            .unwrap();
        assert!(!qwen_tight.fits_dev_ci_disk);
        assert!(qwen_tight.verdict.contains("DISK_GUARD_BLOCKED"));
    }

    #[test]
    fn discrete_gpu_unmeasured_vram_does_not_fallback_to_host_ram() {
        let mut discrete_unmeasured = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":32768,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":20000,"vram_free_measured":false,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .unwrap();
        discrete_unmeasured.simulated = false;

        assert_eq!(usable_memory_bytes_for_profile(&discrete_unmeasured), None);

        let scorecard =
            build_host_upgrade_scorecard(&discrete_unmeasured, Some(100_000), true, false);
        assert_eq!(scorecard.usable_memory_mb, None);
        assert_eq!(scorecard.measurement_source, "unmeasured_fallback");
        assert!(scorecard
            .candidates
            .iter()
            .all(|c| c.verdict.starts_with("UNMEASURED") && !c.fits_memory));

        let rec = recommend_resources_for_state(
            "R_SESSION_INTERACTIVE_TUI",
            Some(&discrete_unmeasured),
            Some(100_000),
            None,
        );
        assert_eq!(rec.measurement_source, "unmeasured_fallback");
        assert!(rec.memory_action.contains("unmeasured"));

        // Discrete GPU with measured free VRAM succeeds even when host ram_available_measured is false
        let mut discrete_measured_vram = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":false,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":12000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .unwrap();
        discrete_measured_vram.simulated = false;
        assert_eq!(
            usable_memory_bytes_for_profile(&discrete_measured_vram),
            Some(12_000 * 1024 * 1024)
        );
        let rec_vram = recommend_resources_for_state(
            "R_SESSION_INTERACTIVE_TUI",
            Some(&discrete_measured_vram),
            Some(100_000),
            None,
        );
        assert_eq!(rec_vram.measurement_source, "caller_supplied_profile");
        assert!(!rec_vram.disk_measured);
        assert_eq!(rec_vram.compute_tier, CascadeTier::Deep);
    }

    #[test]
    fn readiness_evidence_level_enforces_five_stage_rank_and_coding_ready_gate() {
        assert_eq!(ReadinessEvidenceLevel::Unmeasured.as_str(), "unmeasured");
        assert_eq!(ReadinessEvidenceLevel::Unmeasured.badge_str(), "UNMEASURED");
        assert_eq!(ReadinessEvidenceLevel::Unmeasured.rank(), None);
        assert!(!ReadinessEvidenceLevel::Unmeasured.is_coding_ready());
        assert_eq!(GardenStatus::Unmeasured.as_str(), "UNMEASURED");

        let ladder = [
            (ReadinessEvidenceLevel::Unconfigured, "unconfigured", 0u8),
            (
                ReadinessEvidenceLevel::ConfigWrittenUnverified,
                "config_written_unverified",
                1u8,
            ),
            (
                ReadinessEvidenceLevel::EndpointVerified,
                "endpoint_verified",
                2u8,
            ),
            (
                ReadinessEvidenceLevel::ToolUseVerified,
                "tool_use_verified",
                3u8,
            ),
            (
                ReadinessEvidenceLevel::FirstTaskVerified,
                "first_task_verified",
                4u8,
            ),
        ];

        let mut prev_rank: Option<u8> = None;
        for (level, expected_str, expected_rank) in ladder {
            assert_eq!(level.as_str(), expected_str);
            assert_eq!(level.rank(), Some(expected_rank));
            if let Some(prev) = prev_rank {
                assert!(level.rank().unwrap() > prev);
            }
            prev_rank = level.rank();
            assert_eq!(
                level.is_coding_ready(),
                level == ReadinessEvidenceLevel::FirstTaskVerified,
                "only FirstTaskVerified may report is_coding_ready() == true"
            );
        }
    }
}
