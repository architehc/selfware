//! 1-Turn Proactive Endpoint & Local Inference Stack Enablement Orchestrator (`selfware boot`).
//!
//! Provides deterministic, privacy-preserving discovery, hardware-fitted local
//! inference stack planning, zero-plaintext-secret `selfware.toml` registration
//! with 1-call atomic rollback, and role-based workload routing with acyclic
//! offline-loopback failover verification:
//!
//! 1. **Proactive Multi-Tier Endpoint Discovery Radar** ([`build_enablement_radar_plan`]
//!    & [`probe_enablement_candidates_async`]):
//!    - Prioritizes sovereign loopback stacks (`InProcessRust` / bundled
//!      `FunctionGemma` `:8787`, `Ollama` `:11434`, `LM Studio` `:1234`,
//!      `llama-server` / `MLX` `:8080`, `vLLM` `:8000`, `SGLang` `:30000`),
//!      explicit RFC1918 / Tailscale LAN peers (`SELFWARE_SCOUT_ENDPOINTS` &
//!      `[models.*]`), and consented cloud gateways (`https://openrouter.ai/api/v1`
//!      with ZDR `provider: { data_collection: "deny" }` and
//!      `https://router.huggingface.co/v1`).
//!    - Enforces strict **per-origin API-key isolation** ([`resolve_isolated_api_key_for_origin`])
//!      and blocks cloud metadata / link-local SSRF targets (`169.254.169.254`,
//!      `100.100.100.200`, `[fd00:ec2::254]`, `metadata.google.internal`) and
//!      embedded `user:pass@` userinfo URLs.
//! 2. **Hardware-Fitted Local Inference Stack Spawner Plan**
//!    ([`plan_local_inference_stack_spawn`]):
//!    - Evaluates formula-measured memory admission
//!      (`model_mb + kv_mb + headroom_mb <= available_ram_mb`), enforces 4-bit KV
//!      cache flags on `<= 8 GiB` hosts, binds strictly to `127.0.0.1:<port>`,
//!      supports optional `--ple` n-gram mmap and `--mmproj` multimodal projector
//!      paths, and emits `/health` + `/v1/models` readiness URLs.
//! 3. **Zero-Plaintext-Secret TOML Profile Builder & Atomic Rollback**
//!    ([`register_enabled_endpoint_toml`] & [`rollback_enabled_endpoint_toml`]):
//!    - Atomically merges `[models.<alias>]` and optional `[workloads.<kind>]`
//!      sections into `selfware.toml`, writing `api_key_env` / OS keyring
//!      references instead of raw secrets, failing closed if any `sk-or-` /
//!      `hf_` / bearer secret token is detected, validating through
//!      [`crate::config::Config::validate_generated_toml`], and saving a
//!      timestamped `.bak` snapshot for 1-call atomic rollback.
//! 4. **Role-Based Workload Routing Matrix & Ordered Failover Verifier**
//!    ([`build_workload_routing_matrix`] & [`verify_failover_chain`]):
//!    - Assigns [`TurnWorkload`] (`Planning`, `Mechanical`, `Edit`, `Synthesis`)
//!      plus local airlock roles ([`LocalPrivacyRole::PrivateVault`],
//!      [`LocalPrivacyRole::WardenGuardrail`]) and proves that every failover
//!      chain is acyclic, neural-only, policy-compliant, and terminates in an
//!      offline `SovereignLoopback` endpoint.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::chat::InstalledLocalRuntimes;
use super::endpoint_scout::{classify_endpoint_privacy_tier, PrivacyTier, ScoutedEndpoint};
use super::model::{
    find_boot_model_spec, has_llama_health_proof, has_llama_model_entry_proof,
    is_boot_server_endpoint, is_llama_health_json, is_stub_health_json, is_stub_json_value,
    resolve_boot_model_context, BootMemorySnapshot, BootModelSpec, BONSAI_27B_MODEL_ID,
    FUNCTIONGEMMA_CTX_32K, INKLING_2_MINI_MODEL_ID, LFM3_CTX_128K, LFM3_CTX_64K, SERVER_PORT,
    SHIPPED_BOOT_MODEL_ID,
};
use crate::config::auto_config::BackendType;
use crate::config::model_profiles::{TurnWorkload, WorkloadQuota, WorkloadQuotas};
use crate::config::{endpoint_has_userinfo, redact_endpoint, Config};
use crate::engine::native_server::{
    NativeServerConfig, DEFAULT_PREFIX_CACHE_IDLE_SECS, NATIVE_ENGINE_LABEL,
};
use crate::engine::EngineKind;
use crate::session::checkpoint::write_bytes_atomically;

/// Canonical OpenRouter OpenAI-compatible base endpoint.
pub const OPENROUTER_API_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// Canonical HuggingFace Router OpenAI-compatible base endpoint.
pub const HUGGINGFACE_ROUTER_BASE_URL: &str = "https://router.huggingface.co/v1";

/// Default model slug used when enabling OpenRouter with Zero Data Retention.
pub const DEFAULT_OPENROUTER_ENABLEMENT_MODEL: &str = "nvidia/nemotron-3-ultra-550b-a55b:free";

/// Default model slug used when enabling HuggingFace Router without an explicit override.
pub const DEFAULT_HF_ROUTER_ENABLEMENT_MODEL: &str = "Qwen/Qwen3-Coder-30B-A3B-Instruct";

/// Default allocator/OS memory headroom reserved during local stack admission (`256 MiB`).
pub const DEFAULT_LOCAL_HEADROOM_MB: u64 = 256;

/// Host RAM threshold (`8,192 MiB` = `8 GiB`) at or below which 4-bit KV-cache
/// quantization flags are automatically enforced.
pub const LOW_RAM_4BIT_KV_HOST_THRESHOLD_MB: u64 = 8_192;

/// Sentinel stored in a `.bak` snapshot when the target `selfware.toml` did not
/// exist prior to [`register_enabled_endpoint_toml`], allowing
/// [`rollback_enabled_endpoint_toml`] to delete the newly created file cleanly.
const ABSENT_CONFIG_BACKUP_SENTINEL: &[u8] =
    b"# __SELFWARE_ENABLEMENT_ABSENT_CONFIG_SNAPSHOT_V1__\n";

static BACKUP_SEQUENCE_COUNTER: AtomicU64 = AtomicU64::new(1);

// ============================================================================
// Structured Error Taxonomy (`AGENTS.md` Rule 3: typed outcomes, honest status)
// ============================================================================

/// Specific failure class for [`EnablementError::InvalidFailoverChain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailoverValidationFailureKind {
    /// Failover chain contains zero hops.
    EmptyChain,
    /// Duplicate profile alias or normalized endpoint URL creates a cycle.
    CycleDetected,
    /// Hop uses a non-neural engine (`StubHarness` or `StandbyNoServer`).
    NonNeuralEngine,
    /// Hop targets a malformed, userinfo-bearing, or IMDS/link-local URL.
    UnsafeEndpointUrl,
    /// Airgap or private-role policy violated by a cloud/tunneled hop.
    PrivacyAirlockViolation,
    /// OpenRouter hop lacks enforced Zero Data Retention (`zdr_enforced == false`).
    MissingOpenRouterZdr,
    /// Terminal hop is not an offline `SovereignLoopback` endpoint.
    TerminalNotOfflineLoopback,
}

/// Typed error outcomes returned by the endpoint & local-stack enablement engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnablementError {
    /// Endpoint URL is malformed, uses a non-HTTP(S) scheme, embeds `user:pass@`,
    /// or targets a blocked cloud metadata / link-local address (`169.254.169.254`, etc.).
    UnsafeEndpoint { endpoint: String, reason: String },
    /// Host RAM was not genuinely measured (`BootMemorySnapshot.measured == false` or `0`).
    UnmeasuredMemory { detail: String },
    /// Local stack failed the memory admission check (`model_mb + kv_mb + headroom_mb > available_ram_mb`).
    MemoryAdmissionFailed(MemoryAdmissionCheck),
    /// Requested local runtime binary is not installed or incompatible with the target OS/arch.
    RuntimeUnavailable { runtime: String, reason: String },
    /// Raw API key or bearer secret was passed into a TOML field (fail-closed zero-plaintext gate).
    PlaintextSecretDetected { field: String, detail: String },
    /// Profile alias or env-var identifier is syntactically invalid.
    InvalidIdentifier { kind: &'static str, value: String },
    /// Target or backup TOML failed schema validation or filesystem I/O.
    TomlPersistenceFailed { path: PathBuf, reason: String },
    /// Rollback requested without a valid `.bak` snapshot.
    RollbackBackupMissing { config_path: PathBuf },
    /// Workload routing could not satisfy airgap or private vault/warden locality constraints.
    RoutingPolicyUnsatisfied { role: String, reason: String },
    /// Failover chain failed structural, privacy, or offline-loopback termination verification.
    InvalidFailoverChain {
        kind: FailoverValidationFailureKind,
        detail: String,
    },
}

impl fmt::Display for EnablementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeEndpoint { endpoint, reason } => write!(
                f,
                "unsafe endpoint '{}': {}",
                redact_endpoint(endpoint),
                reason
            ),
            Self::UnmeasuredMemory { detail } => {
                write!(
                    f,
                    "cannot admit local inference stack without measured RAM: {detail}"
                )
            }
            Self::MemoryAdmissionFailed(adm) => write!(
                f,
                "local stack memory admission failed: model {} MiB + kv {} MiB + headroom {} MiB = {} MiB > {} MiB available RAM",
                adm.model_mb, adm.kv_mb, adm.headroom_mb, adm.total_required_mb, adm.available_ram_mb
            ),
            Self::RuntimeUnavailable { runtime, reason } => {
                write!(f, "local runtime '{runtime}' unavailable: {reason}")
            }
            Self::PlaintextSecretDetected { field, detail } => write!(
                f,
                "refusing to write plaintext secret in '{field}': {detail}"
            ),
            Self::InvalidIdentifier { kind, value } => {
                write!(f, "invalid {kind} identifier '{value}'")
            }
            Self::TomlPersistenceFailed { path, reason } => {
                write!(f, "TOML persistence failed for {}: {reason}", path.display())
            }
            Self::RollbackBackupMissing { config_path } => write!(
                f,
                "no rollback .bak snapshot found for {}",
                config_path.display()
            ),
            Self::RoutingPolicyUnsatisfied { role, reason } => {
                write!(f, "workload routing policy unsatisfied for '{role}': {reason}")
            }
            Self::InvalidFailoverChain { kind, detail } => {
                write!(f, "invalid failover chain ({kind:?}): {detail}")
            }
        }
    }
}

impl std::error::Error for EnablementError {}

// ============================================================================
// 1. Proactive Multi-Tier Endpoint Discovery Radar & Origin Key Isolation
// ============================================================================

/// Origin-scoped credentials held in memory (zeroized on drop, never printed in `Debug`).
#[derive(Clone, Default)]
pub struct EnablementCredentials {
    /// Sent **ONLY** to exact `https://openrouter.ai`.
    pub openrouter_api_key: Option<Zeroizing<String>>,
    /// Sent **ONLY** to exact `https://router.huggingface.co`.
    pub hf_token: Option<Zeroizing<String>>,
    /// Sent **ONLY** to [`PrivacyTier::SovereignLoopback`] and [`PrivacyTier::PrivateLanCompute`].
    pub local_api_key: Option<Zeroizing<String>>,
}

impl fmt::Debug for EnablementCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnablementCredentials")
            .field(
                "openrouter_api_key",
                &self.openrouter_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .field("hf_token", &self.hf_token.as_ref().map(|_| "[REDACTED]"))
            .field(
                "local_api_key",
                &self.local_api_key.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl EnablementCredentials {
    /// Capture [`EnablementCredentials`] from the current process environment
    /// (`OPENROUTER_API_KEY`, `HF_TOKEN` / `HUGGINGFACE_API_KEY`, `SELFWARE_LOCAL_API_KEY`).
    pub fn from_host_env() -> Self {
        let non_empty = |key: &str| {
            std::env::var(key)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(Zeroizing::new)
        };
        Self {
            openrouter_api_key: non_empty("OPENROUTER_API_KEY"),
            hf_token: non_empty("HF_TOKEN").or_else(|| non_empty("HUGGINGFACE_API_KEY")),
            local_api_key: non_empty("SELFWARE_LOCAL_API_KEY"),
        }
    }
}

/// Which isolated credential slot (if any) is authorized for a specific endpoint origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolatedCredentialSlot {
    /// No credential may be attached.
    None,
    /// `SELFWARE_LOCAL_API_KEY` (loopback & private LAN physical compute only).
    LocalComputeKey,
    /// `OPENROUTER_API_KEY` (exact `https://openrouter.ai` only).
    OpenRouterKey,
    /// `HF_TOKEN` (exact `https://router.huggingface.co` only).
    HuggingFaceRouterToken,
}

impl IsolatedCredentialSlot {
    /// Canonical environment variable name backing this credential slot, if any.
    pub const fn env_var_name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::LocalComputeKey => Some("SELFWARE_LOCAL_API_KEY"),
            Self::OpenRouterKey => Some("OPENROUTER_API_KEY"),
            Self::HuggingFaceRouterToken => Some("HF_TOKEN"),
        }
    }
}

/// Discovery tier bucket in the proactive radar scan order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryTier {
    /// On-device loopback server (`127.0.0.1` / `[::1]` / `localhost`).
    LoopbackLocalStack,
    /// Explicit RFC1918 / Tailscale CGNAT / `.ts.net` / `.lan` / `.local` peer.
    PrivateLanPeer,
    /// Consented external cloud router (`OpenRouter` with ZDR or `HuggingFace Router`).
    ConsentedCloudProvider,
}

/// Reason a candidate endpoint was excluded from the discovery radar plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedRadarTarget {
    /// Redacted target label or endpoint URL.
    pub target: String,
    /// Machine-readable reason code (e.g. `"airgap_locked"`, `"missing_cloud_consent"`,
    /// `"missing_api_key"`, `"blocked_imds_or_unsafe_url"`).
    pub reason_code: &'static str,
    /// Human-readable explanation.
    pub detail: String,
}

/// A single prioritized discovery target produced by [`build_enablement_radar_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnablementRadarCandidate {
    /// Recommended `[models.<alias>]` identifier.
    pub alias: String,
    /// Human-readable stack/provider name.
    pub provider: String,
    /// OpenAI-compatible `/v1` base URL.
    pub endpoint: String,
    /// Discovery tier bucket (`LoopbackLocalStack`, `PrivateLanPeer`, `ConsentedCloudProvider`).
    pub discovery_tier: DiscoveryTier,
    /// Physical privacy classification from [`classify_endpoint_privacy_tier`].
    pub privacy_tier: PrivacyTier,
    /// Expected backend family hint prior to live probing.
    pub expected_backend: BackendType,
    /// Optional preferred model slug to verify in `/v1/models`.
    pub preferred_model: Option<String>,
    /// Optional context length hint in tokens.
    pub context_hint: Option<usize>,
    /// Isolated credential slot authorized for this origin.
    pub credential_slot: IsolatedCredentialSlot,
    /// Extra HTTP headers required on requests to this candidate (never holding secrets).
    pub required_headers: BTreeMap<String, String>,
    /// Extra JSON request body fields enforced on completions (e.g. OpenRouter ZDR).
    pub required_extra_body: Option<serde_json::Map<String, Value>>,
    /// Whether OpenRouter Zero Data Retention (`provider.data_collection = "deny"`) is enforced.
    pub zdr_enforced: bool,
}

/// Hermetic input specification for [`build_enablement_radar_plan`].
#[derive(Debug, Clone)]
pub struct EnablementRadarInput {
    /// Include the 6 standard local loopback stacks (`:8787`, `:11434`, `:1234`, `:8080`, `:8000`, `:30000`).
    /// Defaults to `true`.
    pub include_default_loopback_stacks: bool,
    /// Existing `Config` (inspected for `[models.*]` LAN/local profiles).
    pub config: Option<Config>,
    /// Raw `SELFWARE_SCOUT_ENDPOINTS` comma-separated peer list.
    pub scout_endpoints_env: Option<String>,
    /// Optional explicit additional endpoints to evaluate (e.g. dynamic local ports).
    pub extra_endpoints: Vec<(String, String)>,
    /// Hard airgap lock: when `true`, cloud and tunnel endpoints are strictly excluded.
    pub airgap_lock: bool,
    /// Explicit user opt-in for external cloud providers (`OpenRouter`, `HuggingFace Router`).
    pub cloud_consent_granted: bool,
    /// Origin-scoped credentials available in the environment.
    pub credentials: EnablementCredentials,
    /// Optional preferred OpenRouter model override.
    pub openrouter_model: Option<String>,
    /// Optional preferred HuggingFace Router model override (`SELFWARE_HF_MODEL`).
    pub hf_router_model: Option<String>,
}

impl Default for EnablementRadarInput {
    fn default() -> Self {
        Self {
            include_default_loopback_stacks: true,
            config: None,
            scout_endpoints_env: None,
            extra_endpoints: Vec::new(),
            airgap_lock: false,
            cloud_consent_granted: false,
            credentials: EnablementCredentials::default(),
            openrouter_model: None,
            hf_router_model: None,
        }
    }
}

impl EnablementRadarInput {
    /// Build an [`EnablementRadarInput`] from the live host environment and an optional [`Config`].
    pub fn from_host(
        config: Option<Config>,
        airgap_lock: bool,
        cloud_consent_granted: bool,
    ) -> Self {
        Self {
            include_default_loopback_stacks: true,
            config,
            scout_endpoints_env: std::env::var("SELFWARE_SCOUT_ENDPOINTS").ok(),
            extra_endpoints: Vec::new(),
            airgap_lock,
            cloud_consent_granted,
            credentials: EnablementCredentials::from_host_env(),
            openrouter_model: std::env::var("SELFWARE_OPENROUTER_MODEL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            hf_router_model: std::env::var("SELFWARE_HF_MODEL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }
}

/// Complete multi-tier discovery radar plan produced by [`build_enablement_radar_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnablementRadarPlan {
    /// Whether airgap mode was active when this plan was constructed.
    pub airgap_lock: bool,
    /// Whether explicit cloud consent was active when this plan was constructed.
    pub cloud_consent_granted: bool,
    /// Ordered list of safe candidate endpoints to probe.
    pub candidates: Vec<EnablementRadarCandidate>,
    /// Audit log of targets skipped or blocked by policy/security gates.
    pub skipped: Vec<SkippedRadarTarget>,
}

/// A live-verified endpoint returned by [`probe_enablement_candidates_async`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbedEnablementEndpoint {
    /// Recommended `[models.<alias>]` profile alias.
    pub alias: String,
    /// Base [`ScoutedEndpoint`] compatibility record (`provider`, `endpoint`, `model`, `context_length`, `latency_ms`).
    pub scouted: ScoutedEndpoint,
    /// Physical control & privacy tier.
    pub privacy_tier: PrivacyTier,
    /// Detected serving backend family (`vLLM`, `SGLang`, `Ollama`, `llama.cpp`, `OpenAI`, `Unknown`).
    pub backend_type: BackendType,
    /// Honest neural engine classification ([`EngineKind`]).
    pub engine_kind: EngineKind,
    /// Isolated credential slot used during verification.
    pub credential_slot: IsolatedCredentialSlot,
    /// Required request headers (non-secret, e.g. ZDR policy metadata).
    pub required_headers: BTreeMap<String, String>,
    /// Required extra JSON body fields (e.g. `provider: { data_collection: "deny" }`).
    pub required_extra_body: Option<serde_json::Map<String, Value>>,
    /// Whether OpenRouter Zero Data Retention routing is active on this endpoint.
    pub zdr_enforced: bool,
    /// Whether `/health` additionally confirmed engine liveness.
    pub health_endpoint_verified: bool,
}

fn is_imds_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    // Link-local 169.254.0.0/16 (AWS/GCP/Azure/DigitalOcean IMDS 169.254.169.254, ECS 169.254.170.2)
    // plus Alibaba Cloud IMDS 100.100.100.200 (sits inside CGNAT 100.64.0.0/10!)
    // plus 0.0.0.0/8 unspecified & broadcast.
    (a == 169 && b == 254)
        || (a == 100 && b == 100 && c == 100 && d == 200)
        || a == 0
        || ip.is_broadcast()
        || ip.is_multicast()
}

fn is_imds_ipv6(ip: std::net::Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_imds_ipv4(v4);
    }
    let segs = ip.segments();
    // AWS IPv6 IMDS [fd00:ec2::254]
    let is_aws_ec2_imds = segs[0] == 0xfd00
        && segs[1] == 0x0ec2
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
        && segs[6] == 0
        && segs[7] == 0x0254;
    // IPv6 link-local fe80::/10, unspecified ::, multicast ff00::/8
    let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
    is_aws_ec2_imds || is_link_local || ip.is_unspecified() || ip.is_multicast()
}

fn is_imds_domain(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    lower == "metadata"
        || lower == "metadata.google.internal"
        || lower.ends_with(".metadata.google.internal")
        || lower == "metadata.azure.internal"
        || lower.ends_with(".metadata.azure.internal")
        || lower == "instance-data"
        || lower == "instance-data.ec2.internal"
}

/// Validate an endpoint URL against SSRF / cloud-metadata (`169.254.169.254`,
/// `100.100.100.200`, `[fd00:ec2::254]`, `metadata.google.internal`), embedded
/// `user:pass@` userinfo spoofing, query/fragment credential leakage, and non-HTTP(S) schemes.
///
/// Returns the canonical normalized endpoint URL (stripped of trailing `/`) on success.
pub fn validate_safe_enablement_endpoint(endpoint: &str) -> Result<String, EnablementError> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return Err(EnablementError::UnsafeEndpoint {
            endpoint: endpoint.to_string(),
            reason: "endpoint URL is empty".to_string(),
        });
    }
    if endpoint_has_userinfo(trimmed) {
        return Err(EnablementError::UnsafeEndpoint {
            endpoint: redact_endpoint(trimmed),
            reason: "embedded URL userinfo (user:pass@host) is forbidden".to_string(),
        });
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| EnablementError::UnsafeEndpoint {
        endpoint: redact_endpoint(trimmed),
        reason: format!("invalid URL syntax: {e}"),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(EnablementError::UnsafeEndpoint {
            endpoint: redact_endpoint(trimmed),
            reason: format!(
                "unsupported URL scheme '{}' (only http/https allowed)",
                parsed.scheme()
            ),
        });
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(EnablementError::UnsafeEndpoint {
            endpoint: redact_endpoint(trimmed),
            reason: "embedded URL userinfo is forbidden".to_string(),
        });
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(EnablementError::UnsafeEndpoint {
            endpoint: redact_endpoint(trimmed),
            reason: "query parameters and URL fragments are forbidden in LLM base endpoints"
                .to_string(),
        });
    }
    match parsed.host() {
        Some(url::Host::Ipv4(ip)) => {
            if is_imds_ipv4(ip) {
                return Err(EnablementError::UnsafeEndpoint {
                    endpoint: redact_endpoint(trimmed),
                    reason: format!(
                        "blocked cloud metadata / link-local / non-unicast IPv4 target ({ip})"
                    ),
                });
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            if is_imds_ipv6(ip) {
                return Err(EnablementError::UnsafeEndpoint {
                    endpoint: redact_endpoint(trimmed),
                    reason: format!(
                        "blocked cloud metadata / link-local / non-unicast IPv6 target ({ip})"
                    ),
                });
            }
        }
        Some(url::Host::Domain(domain)) => {
            if is_imds_domain(domain) {
                return Err(EnablementError::UnsafeEndpoint {
                    endpoint: redact_endpoint(trimmed),
                    reason: format!("blocked cloud metadata hostname '{domain}'"),
                });
            }
        }
        None => {
            return Err(EnablementError::UnsafeEndpoint {
                endpoint: redact_endpoint(trimmed),
                reason: "endpoint URL has no host".to_string(),
            });
        }
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

/// Exact HTTPS origin check for OpenRouter (`https://openrouter.ai` on port `443`).
pub fn is_exact_https_openrouter_origin(endpoint: &str) -> bool {
    if validate_safe_enablement_endpoint(endpoint).is_err() {
        return false;
    }
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.host_str().is_some_and(|h| {
            h.trim_end_matches('.')
                .eq_ignore_ascii_case("openrouter.ai")
        })
}

/// Exact HTTPS origin check for HuggingFace Router (`https://router.huggingface.co` on port `443`).
pub fn is_exact_https_hf_router_origin(endpoint: &str) -> bool {
    if validate_safe_enablement_endpoint(endpoint).is_err() {
        return false;
    }
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.host_str().is_some_and(|h| {
            h.trim_end_matches('.')
                .eq_ignore_ascii_case("router.huggingface.co")
        })
}

/// Determine which isolated credential slot is permitted for `endpoint`, and
/// return the matching key from `creds` if present.
///
/// Isolation rules:
/// - `OPENROUTER_API_KEY` -> **ONLY** exact `https://openrouter.ai` (`:443`).
/// - `HF_TOKEN` -> **ONLY** exact `https://router.huggingface.co` (`:443`).
/// - `SELFWARE_LOCAL_API_KEY` -> **ONLY** [`PrivacyTier::SovereignLoopback`] or
///   [`PrivacyTier::PrivateLanCompute`] (after rejecting IMDS `169.254.169.254`,
///   `100.100.100.200`, `[fd00:ec2::254]`, and userinfo URLs).
/// - All other origins -> `(IsolatedCredentialSlot::None, None)`.
pub fn resolve_isolated_api_key_for_origin(
    endpoint: &str,
    creds: &EnablementCredentials,
) -> Result<(IsolatedCredentialSlot, Option<Zeroizing<String>>), EnablementError> {
    let clean = validate_safe_enablement_endpoint(endpoint)?;
    if is_exact_https_openrouter_origin(&clean) {
        return Ok((
            IsolatedCredentialSlot::OpenRouterKey,
            creds.openrouter_api_key.clone(),
        ));
    }
    if is_exact_https_hf_router_origin(&clean) {
        return Ok((
            IsolatedCredentialSlot::HuggingFaceRouterToken,
            creds.hf_token.clone(),
        ));
    }
    match classify_endpoint_privacy_tier(&clean) {
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute => Ok((
            IsolatedCredentialSlot::LocalComputeKey,
            creds.local_api_key.clone(),
        )),
        PrivacyTier::TunneledCompute
        | PrivacyTier::HuggingFaceProvider
        | PrivacyTier::ExternalCloud => Ok((IsolatedCredentialSlot::None, None)),
    }
}

/// Build the OpenRouter Zero Data Retention (ZDR) headers and `extra_body` payload
/// (`provider: { data_collection: "deny" }`).
pub fn openrouter_zdr_routing_policy() -> (BTreeMap<String, String>, serde_json::Map<String, Value>)
{
    let mut headers = BTreeMap::new();
    headers.insert("X-Title".to_string(), "selfware".to_string());
    headers.insert(
        "X-OpenRouter-Data-Collection".to_string(),
        "deny".to_string(),
    );

    let mut extra_body = serde_json::Map::new();
    extra_body.insert(
        "provider".to_string(),
        json!({
            "data_collection": "deny"
        }),
    );
    (headers, extra_body)
}

fn normalize_dedup_key(endpoint: &str) -> String {
    if let Ok(mut u) = url::Url::parse(endpoint.trim()) {
        if matches!(u.host_str(), Some("localhost")) {
            let _ = u.set_host(Some("127.0.0.1"));
        }
        return u.as_str().trim_end_matches('/').to_ascii_lowercase();
    }
    endpoint.trim().trim_end_matches('/').to_ascii_lowercase()
}

fn sanitize_alias(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '.' | ' ' | ':' | '/') && !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() || trimmed == "default" {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Build Selfware's prioritized multi-tier endpoint discovery radar plan across
/// loopback local stacks, RFC1918 / Tailscale LAN peers, and consented cloud providers.
pub fn build_enablement_radar_plan(input: &EnablementRadarInput) -> EnablementRadarPlan {
    let mut candidates: Vec<EnablementRadarCandidate> = Vec::new();
    let mut skipped: Vec<SkippedRadarTarget> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    let mut try_push = |alias: String,
                        provider: String,
                        raw_endpoint: &str,
                        expected_backend: BackendType,
                        preferred_model: Option<String>,
                        context_hint: Option<usize>,
                        allow_only_local_or_lan: bool| {
        let clean = match validate_safe_enablement_endpoint(raw_endpoint) {
            Ok(url) => url,
            Err(err) => {
                skipped.push(SkippedRadarTarget {
                    target: redact_endpoint(raw_endpoint),
                    reason_code: "blocked_imds_or_unsafe_url",
                    detail: err.to_string(),
                });
                return;
            }
        };

        let privacy_tier = classify_endpoint_privacy_tier(&clean);
        if input.airgap_lock
            && !matches!(
                privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )
        {
            skipped.push(SkippedRadarTarget {
                target: redact_endpoint(&clean),
                reason_code: "airgap_locked",
                detail: format!("airgap_lock=true forbids non-local tier {:?}", privacy_tier),
            });
            return;
        }

        if allow_only_local_or_lan
            && !matches!(
                privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )
        {
            skipped.push(SkippedRadarTarget {
                target: redact_endpoint(&clean),
                reason_code: "non_lan_peer_excluded",
                detail: format!(
                    "peer endpoint classified as {:?}; only SovereignLoopback and PrivateLanCompute are admitted in LAN/local slots",
                    privacy_tier
                ),
            });
            return;
        }

        let dedup_key = normalize_dedup_key(&clean);
        if !seen_keys.insert(dedup_key) {
            return;
        }

        let discovery_tier = match privacy_tier {
            PrivacyTier::SovereignLoopback => DiscoveryTier::LoopbackLocalStack,
            PrivacyTier::PrivateLanCompute => DiscoveryTier::PrivateLanPeer,
            PrivacyTier::TunneledCompute
            | PrivacyTier::HuggingFaceProvider
            | PrivacyTier::ExternalCloud => DiscoveryTier::ConsentedCloudProvider,
        };

        let credential_slot = resolve_isolated_api_key_for_origin(&clean, &input.credentials)
            .map(|(slot, _)| slot)
            .unwrap_or(IsolatedCredentialSlot::None);

        candidates.push(EnablementRadarCandidate {
            alias,
            provider,
            endpoint: clean,
            discovery_tier,
            privacy_tier,
            expected_backend,
            preferred_model,
            context_hint,
            credential_slot,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: false,
        });
    };

    // Tier 1: Loopback local stacks in strict priority order:
    // (:8787 FunctionGemma / InProcessRust, :11434 Ollama, :1234 LM Studio,
    //  :8080 llama-server / MLX, :8000 vLLM, :30000 SGLang)
    let loopback_stacks: &[(&str, &str, String, BackendType, Option<&str>, Option<usize>)] = &[
        (
            "local_inprocess_8787",
            "InProcessRust / Bundled FunctionGemma (:8787)",
            format!("http://127.0.0.1:{SERVER_PORT}/v1"),
            BackendType::LlamaServer,
            Some(SHIPPED_BOOT_MODEL_ID),
            Some(FUNCTIONGEMMA_CTX_32K),
        ),
        (
            "local_ollama",
            "Local Ollama (:11434)",
            "http://127.0.0.1:11434/v1".to_string(),
            BackendType::Ollama,
            None,
            None,
        ),
        (
            "local_lmstudio",
            "Local LM Studio (:1234)",
            "http://127.0.0.1:1234/v1".to_string(),
            BackendType::OpenAI,
            None,
            None,
        ),
        (
            "local_llama_mlx",
            "Local llama-server / MLX (:8080)",
            "http://127.0.0.1:8080/v1".to_string(),
            BackendType::LlamaServer,
            None,
            None,
        ),
        (
            "local_vllm",
            "Local vLLM (:8000)",
            "http://127.0.0.1:8000/v1".to_string(),
            BackendType::Vllm,
            None,
            None,
        ),
        (
            "local_sglang",
            "Local SGLang (:30000)",
            "http://127.0.0.1:30000/v1".to_string(),
            BackendType::Sglang,
            None,
            None,
        ),
    ];

    if input.include_default_loopback_stacks {
        for (alias, label, url, backend, pref_model, ctx_hint) in loopback_stacks {
            try_push(
                (*alias).to_string(),
                (*label).to_string(),
                url,
                *backend,
                pref_model.map(str::to_string),
                *ctx_hint,
                true,
            );
        }
    }

    // Explicit extra local/LAN endpoints (e.g. dynamically bound local test servers).
    for (idx, (label, url)) in input.extra_endpoints.iter().enumerate() {
        let alias = sanitize_alias(label, &format!("extra_local_{idx}"));
        try_push(
            alias,
            label.clone(),
            url,
            BackendType::Unknown,
            None,
            None,
            true,
        );
    }

    // Tier 2a: Explicit `[models.*]` local / RFC1918 / Tailscale LAN peers from `Config`.
    if let Some(ref cfg) = input.config {
        let mut sorted_profiles: Vec<_> = cfg.models.iter().collect();
        sorted_profiles.sort_by_key(|(name, _)| *name);
        for (name, profile) in sorted_profiles {
            if name == "default" {
                continue;
            }
            let alias = sanitize_alias(name, "lan_profile");
            let model_opt = (!profile.model.trim().is_empty()).then(|| profile.model.clone());
            let ctx_opt = (profile.context_length > 0).then_some(profile.context_length);
            try_push(
                alias,
                format!("Profile [{name}]"),
                &profile.endpoint,
                BackendType::Unknown,
                model_opt,
                ctx_opt,
                true,
            );
        }
    }

    // Tier 2b: Explicit RFC1918 / Tailscale LAN peers from `SELFWARE_SCOUT_ENDPOINTS`.
    if let Some(ref raw_list) = input.scout_endpoints_env {
        for (idx, item) in raw_list.split(',').enumerate() {
            let trimmed = item.trim();
            if trimmed.is_empty() {
                continue;
            }
            try_push(
                format!("lan_peer_{idx}"),
                format!("LAN / Tailscale Peer #{}", idx + 1),
                trimmed,
                BackendType::Unknown,
                None,
                None,
                true,
            );
        }
    }

    // Tier 3a: Consented OpenRouter (`https://openrouter.ai/api/v1`) with strict ZDR enforcement.
    if input.airgap_lock {
        skipped.push(SkippedRadarTarget {
            target: OPENROUTER_API_BASE_URL.to_string(),
            reason_code: "airgap_locked",
            detail: "OpenRouter disabled because airgap_lock=true".to_string(),
        });
    } else if !input.cloud_consent_granted {
        skipped.push(SkippedRadarTarget {
            target: OPENROUTER_API_BASE_URL.to_string(),
            reason_code: "missing_cloud_consent",
            detail: "OpenRouter disabled until explicit user cloud consent is granted".to_string(),
        });
    } else if input.credentials.openrouter_api_key.is_none() {
        skipped.push(SkippedRadarTarget {
            target: OPENROUTER_API_BASE_URL.to_string(),
            reason_code: "missing_api_key",
            detail: "OpenRouter disabled because OPENROUTER_API_KEY is not present".to_string(),
        });
    } else if seen_keys.insert(normalize_dedup_key(OPENROUTER_API_BASE_URL)) {
        let (zdr_headers, zdr_extra_body) = openrouter_zdr_routing_policy();
        let model = input
            .openrouter_model
            .clone()
            .unwrap_or_else(|| DEFAULT_OPENROUTER_ENABLEMENT_MODEL.to_string());
        candidates.push(EnablementRadarCandidate {
            alias: "openrouter_zdr".to_string(),
            provider: "OpenRouter Cloud (ZDR Enforced)".to_string(),
            endpoint: OPENROUTER_API_BASE_URL.to_string(),
            discovery_tier: DiscoveryTier::ConsentedCloudProvider,
            privacy_tier: PrivacyTier::ExternalCloud,
            expected_backend: BackendType::OpenAI,
            preferred_model: Some(model),
            context_hint: Some(131_072),
            credential_slot: IsolatedCredentialSlot::OpenRouterKey,
            required_headers: zdr_headers,
            required_extra_body: Some(zdr_extra_body),
            zdr_enforced: true,
        });
    }

    // Tier 3b: Consented HuggingFace Router (`https://router.huggingface.co/v1`).
    if input.airgap_lock {
        skipped.push(SkippedRadarTarget {
            target: HUGGINGFACE_ROUTER_BASE_URL.to_string(),
            reason_code: "airgap_locked",
            detail: "HuggingFace Router disabled because airgap_lock=true".to_string(),
        });
    } else if !input.cloud_consent_granted {
        skipped.push(SkippedRadarTarget {
            target: HUGGINGFACE_ROUTER_BASE_URL.to_string(),
            reason_code: "missing_cloud_consent",
            detail: "HuggingFace Router disabled until explicit user cloud consent is granted"
                .to_string(),
        });
    } else if input.credentials.hf_token.is_none() {
        skipped.push(SkippedRadarTarget {
            target: HUGGINGFACE_ROUTER_BASE_URL.to_string(),
            reason_code: "missing_api_key",
            detail: "HuggingFace Router disabled because HF_TOKEN is not present".to_string(),
        });
    } else if seen_keys.insert(normalize_dedup_key(HUGGINGFACE_ROUTER_BASE_URL)) {
        let hf_model = input
            .hf_router_model
            .clone()
            .unwrap_or_else(|| DEFAULT_HF_ROUTER_ENABLEMENT_MODEL.to_string());
        candidates.push(EnablementRadarCandidate {
            alias: "huggingface_router".to_string(),
            provider: "HuggingFace Router".to_string(),
            endpoint: HUGGINGFACE_ROUTER_BASE_URL.to_string(),
            discovery_tier: DiscoveryTier::ConsentedCloudProvider,
            privacy_tier: PrivacyTier::HuggingFaceProvider,
            expected_backend: BackendType::OpenAI,
            preferred_model: Some(hf_model),
            context_hint: None,
            credential_slot: IsolatedCredentialSlot::HuggingFaceRouterToken,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: false,
        });
    }

    // Preserve deterministic discovery tier ordering (`LoopbackLocalStack` -> `PrivateLanPeer` -> `ConsentedCloudProvider`).
    candidates.sort_by_key(|c| c.discovery_tier);

    EnablementRadarPlan {
        airgap_lock: input.airgap_lock,
        cloud_consent_granted: input.cloud_consent_granted,
        candidates,
        skipped,
    }
}

fn infer_backend_type(
    owned_by: Option<&str>,
    health_json: Option<&Value>,
    fallback: BackendType,
    port: Option<u16>,
) -> BackendType {
    if let Some(h) = health_json {
        if h.get("engine")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(NATIVE_ENGINE_LABEL))
        {
            return BackendType::LlamaServer;
        }
        if h.get("slots_idle").is_some() || h.get("slots_processing").is_some() {
            return BackendType::LlamaServer;
        }
    }
    if let Some(owner) = owned_by {
        let lower = owner.to_ascii_lowercase();
        if lower.contains("vllm") {
            return BackendType::Vllm;
        }
        if lower.contains("sglang") {
            return BackendType::Sglang;
        }
        if lower.contains("ollama") || lower == "library" {
            return BackendType::Ollama;
        }
        if lower.contains("llama") || lower.eq_ignore_ascii_case(NATIVE_ENGINE_LABEL) {
            return BackendType::LlamaServer;
        }
        if lower.contains("openai") || lower.contains("openrouter") {
            return BackendType::OpenAI;
        }
    }
    if fallback != BackendType::Unknown {
        return fallback;
    }
    match port {
        Some(8000) => BackendType::Vllm,
        Some(30000) => BackendType::Sglang,
        Some(11434) => BackendType::Ollama,
        Some(8080) | Some(8787) => BackendType::LlamaServer,
        Some(1234) => BackendType::OpenAI,
        _ => BackendType::Unknown,
    }
}

fn infer_engine_kind(
    privacy_tier: PrivacyTier,
    owned_by: Option<&str>,
    health_json: Option<&Value>,
    health_verified: bool,
) -> EngineKind {
    if health_verified {
        if let Some(h) = health_json {
            if crate::boot::model::is_native_engine_health(h) {
                return EngineKind::InProcessRust;
            }
            if has_llama_health_proof(h) {
                return EngineKind::ManagedLlamaUpstream;
            }
        }
        if let Some(owner) = owned_by {
            if (owner.eq_ignore_ascii_case("llamacpp") || owner.eq_ignore_ascii_case("llama.cpp"))
                && privacy_tier == PrivacyTier::SovereignLoopback
            {
                return EngineKind::ManagedLlamaUpstream;
            }
        }
    }
    EngineKind::RemoteOpenAi
}

async fn probe_single_candidate(
    candidate: &EnablementRadarCandidate,
    airgap_lock: bool,
    creds: &EnablementCredentials,
    timeout: Duration,
) -> Option<ProbedEnablementEndpoint> {
    // Re-verify URL safety, airgap policy, and strict per-origin API-key isolation
    // immediately before opening any socket so mutated plans can never leak keys.
    let clean_endpoint = validate_safe_enablement_endpoint(&candidate.endpoint).ok()?;
    let actual_privacy_tier = classify_endpoint_privacy_tier(&clean_endpoint);
    if airgap_lock
        && !matches!(
            actual_privacy_tier,
            PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
        )
    {
        return None;
    }

    let (actual_slot, isolated_secret) =
        resolve_isolated_api_key_for_origin(&clean_endpoint, creds).ok()?;

    // OpenRouter candidate requires ZDR enforcement + active OpenRouter key.
    if is_exact_https_openrouter_origin(&clean_endpoint)
        && (!candidate.zdr_enforced || isolated_secret.is_none())
    {
        return None;
    }

    let parsed_base = url::Url::parse(&clean_endpoint).ok()?;
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .connect_timeout(timeout);
    if parsed_base.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if matches!(
        actual_privacy_tier,
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
    ) {
        builder = builder.no_proxy();
    }
    let client = builder.build().ok()?;

    let mut models_url = parsed_base.clone();
    let base_path = models_url.path().trim_end_matches('/').to_string();
    models_url.set_path(&format!("{base_path}/models"));

    let mut req = client.get(models_url.as_str());
    for (hk, hv) in &candidate.required_headers {
        // Never allow caller-supplied auth headers to bypass per-origin key isolation.
        if crate::config::model::is_secret_key_name(hk) {
            return None;
        }
        req = req.header(hk.as_str(), hv.as_str());
    }

    if let Some(ref secret) = isolated_secret {
        let allow_lan_http = actual_privacy_tier == PrivacyTier::PrivateLanCompute
            && actual_slot == IsolatedCredentialSlot::LocalComputeKey;
        if allow_lan_http {
            req = req.bearer_auth(secret.as_str());
        } else {
            req = crate::config::authorize_request(req, &clean_endpoint, Some(secret.as_str()))
                .ok()?;
        }
    }

    let start = Instant::now();
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp.url().scheme() != parsed_base.scheme()
        || resp.url().host_str() != parsed_base.host_str()
        || resp.url().port_or_known_default() != parsed_base.port_or_known_default()
    {
        return None;
    }

    let body: Value = resp.json().await.ok()?;
    if is_stub_json_value(&body) {
        return None;
    }
    let latency_ms = start.elapsed().as_millis() as u64;

    let models = body.get("data").and_then(|d| d.as_array())?;
    let valid_models: Vec<&Value> = models
        .iter()
        .filter(|m| !is_stub_json_value(m))
        .filter(|m| {
            m.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty())
        })
        .collect();
    if valid_models.is_empty() {
        return None;
    }

    let chosen_entry = if is_exact_https_hf_router_origin(&clean_endpoint) {
        let pref = candidate.preferred_model.as_deref()?;
        valid_models.iter().copied().find(|m| {
            m.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.eq_ignore_ascii_case(pref))
        })?
    } else {
        candidate
            .preferred_model
            .as_deref()
            .and_then(|pref| {
                valid_models.iter().copied().find(|m| {
                    m.get("id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| id.eq_ignore_ascii_case(pref))
                })
            })
            .or_else(|| {
                valid_models.iter().copied().find(|m| {
                    m.get("id").and_then(|v| v.as_str()).is_some_and(|id| {
                        !crate::config::unpack::is_non_chat_model_entry(id, Some(m))
                    })
                })
            })?
    };

    let model_id = chosen_entry.get("id")?.as_str()?.trim().to_string();
    let owned_by = chosen_entry
        .get("owned_by")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut reported_ctx = chosen_entry
        .get("max_model_len")
        .and_then(|v| v.as_u64())
        .or_else(|| chosen_entry.get("context_length").and_then(|v| v.as_u64()))
        .or_else(|| {
            chosen_entry
                .get("meta")
                .and_then(|m| m.get("n_ctx"))
                .and_then(|v| v.as_u64())
        })
        .filter(|&n| n > 0)
        .map(|n| n as usize);

    // Optional `/health` probe on local/LAN stacks to detect StubHarness and confirm engine telemetry.
    // Never mark `health_verified = true` or accept a local llama/native boot endpoint merely because
    // `/health` returned HTTP 200 (`{"status":"ok"}`) and `/v1/models` carried `owned_by` (`AGENTS.md` Rule 3).
    let mut health_verified = false;
    let mut health_json_opt: Option<Value> = None;
    if matches!(
        actual_privacy_tier,
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
    ) {
        let entry_proof = has_llama_model_entry_proof(chosen_entry);
        let mut health_claimed_llama_or_native = false;
        let mut health_url = parsed_base.clone();
        health_url.set_path("/health");
        if let Ok(h_resp) = client
            .get(health_url.as_str())
            .timeout(timeout.min(Duration::from_millis(400)))
            .send()
            .await
        {
            if h_resp.status().is_success() {
                if let Ok(h_text) = h_resp.text().await {
                    if is_stub_health_json(&h_text) {
                        return None;
                    }
                    if let Ok(parsed_h) = serde_json::from_str::<Value>(&h_text) {
                        if is_stub_json_value(&parsed_h) {
                            return None;
                        }
                        if parsed_h.get("slots_idle").is_some()
                            || parsed_h.get("slots_processing").is_some()
                            || parsed_h.get("engine").is_some()
                            || parsed_h.get("model").is_some()
                        {
                            health_claimed_llama_or_native = true;
                        }
                        if is_llama_health_json(&h_text) {
                            if let Some(hm) = parsed_h
                                .get("model")
                                .and_then(|s| s.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                if !crate::boot::endpoint_scout::boot_model_ids_agree(hm, &model_id)
                                {
                                    return None;
                                }
                            }
                            if has_llama_health_proof(&parsed_h) {
                                health_verified = true;
                            }
                            health_json_opt = Some(parsed_h);
                        }
                    }
                }
            }
        }

        if !health_verified
            && entry_proof
            && !health_json_opt
                .as_ref()
                .is_some_and(crate::boot::model::is_native_engine_health)
        {
            let mut props_url = parsed_base.clone();
            props_url.set_path("/props");
            if let Some(props_id) = crate::boot::model::query_llama_server_props_identity(
                &client,
                props_url.as_str(),
                Some(timeout.min(Duration::from_millis(250))),
            )
            .await
            {
                if !crate::boot::endpoint_scout::boot_model_ids_agree(&props_id.model, &model_id) {
                    return None;
                }
                health_verified = true;
                if reported_ctx.is_none() {
                    reported_ctx = Some(props_id.n_ctx);
                }
            }
        } else if health_verified && reported_ctx.is_none() && entry_proof {
            if let Some(ctx) = crate::boot::model::query_llama_server_props_n_ctx_for_endpoint(
                &client,
                &clean_endpoint,
            )
            .await
            {
                reported_ctx = Some(ctx);
            }
        }

        if (is_boot_server_endpoint(&clean_endpoint)
            || entry_proof
            || health_claimed_llama_or_native)
            && !health_verified
        {
            return None;
        }
    }

    // Never fabricate `Some(32_768)` from `candidate.context_hint` or static profile defaults
    // when the live server omitted context metadata (`AGENTS.md` Rule 4).
    let context_length = reported_ctx;

    let backend_type = infer_backend_type(
        owned_by,
        health_json_opt.as_ref(),
        candidate.expected_backend,
        parsed_base.port_or_known_default(),
    );
    let engine_kind = infer_engine_kind(
        actual_privacy_tier,
        owned_by,
        health_json_opt.as_ref(),
        health_verified,
    );
    if !engine_kind.is_neural() {
        return None;
    }

    Some(ProbedEnablementEndpoint {
        alias: candidate.alias.clone(),
        scouted: ScoutedEndpoint {
            provider: candidate.provider.clone(),
            endpoint: clean_endpoint,
            model: model_id,
            context_length,
            latency_ms,
            profile_name: Some(candidate.alias.clone()),
            health_verified,
        },
        privacy_tier: actual_privacy_tier,
        backend_type,
        engine_kind,
        credential_slot: actual_slot,
        required_headers: candidate.required_headers.clone(),
        required_extra_body: candidate.required_extra_body.clone(),
        zdr_enforced: candidate.zdr_enforced,
        health_endpoint_verified: health_verified,
    })
}

/// Concurrently probe all discovery candidates in `plan` with bounded per-target
/// `timeout`, enforcing origin-isolated credential attachment and rejecting
/// `StubHarness` (`is_stub: true` / `neural_inference: false`) listeners.
///
/// Returned endpoints preserve `plan.candidates` priority order.
pub async fn probe_enablement_candidates_async(
    plan: &EnablementRadarPlan,
    creds: &EnablementCredentials,
    timeout: Duration,
) -> Vec<ProbedEnablementEndpoint> {
    let futs: Vec<_> = plan
        .candidates
        .iter()
        .map(|cand| probe_single_candidate(cand, plan.airgap_lock, creds, timeout))
        .collect();
    futures::future::join_all(futs)
        .await
        .into_iter()
        .flatten()
        .collect()
}

// ============================================================================
// 2. Hardware-Fitted Local Inference Stack Spawner Plan
// ============================================================================

/// Preferred local inference runtime family for [`plan_local_inference_stack_spawn`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalRuntimePreference {
    /// Zero-binary in-process pure-Rust engine (`EngineKind::InProcessRust`).
    InProcessRust,
    /// External `llama-server` subprocess (`b12859+` or `PrismML`).
    LlamaServer,
    /// Apple Silicon `mlx_lm.server` subprocess (`macos` + `aarch64` only).
    MlxLmServer,
    /// Local `ollama serve` daemon subprocess.
    Ollama,
}

/// Formula-measured memory admission breakdown (`model_mb + kv_mb + headroom_mb <= available_ram_mb`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryAdmissionCheck {
    /// Model weights (+ optional `--mmproj` projector) footprint in MiB.
    pub model_mb: u64,
    /// KV-cache (+ recurrent state) footprint in MiB at the planned context and KV bit-width.
    pub kv_mb: u64,
    /// Reserved allocator / OS safety headroom in MiB.
    pub headroom_mb: u64,
    /// Sum `model_mb + kv_mb + headroom_mb` in MiB.
    pub total_required_mb: u64,
    /// Measured available host RAM (crediting any replaceable `llama-server` child RSS) in MiB.
    pub available_ram_mb: u64,
    /// Optional measured free discrete/unified GPU VRAM in MiB.
    pub available_vram_mb: Option<u64>,
    /// True iff `total_required_mb <= available_ram_mb`.
    pub admitted: bool,
}

/// Input parameters for [`plan_local_inference_stack_spawn`].
#[derive(Debug, Clone)]
pub struct LocalStackSpawnInput {
    /// Measured host and process RSS snapshot (`BootMemorySnapshot`).
    pub memory: BootMemorySnapshot,
    /// Optional available GPU VRAM in MiB.
    pub vram_available_mb: Option<u64>,
    /// Whether the host uses unified CPU/GPU memory (e.g. Apple Silicon / AMD Strix Halo).
    pub unified_memory: bool,
    /// Target OS identifier (`"macos"`, `"linux"`, `"windows"`).
    pub platform_os: String,
    /// Target CPU architecture (`"aarch64"`, `"x86_64"`).
    pub platform_arch: String,
    /// Installed external runtime binaries discovered on the host.
    pub installed_runtimes: InstalledLocalRuntimes,
    /// Optional explicit runtime selection; defaults to `InProcessRust` (or `llama-server` when GGUF external flags require it).
    pub preferred_runtime: Option<LocalRuntimePreference>,
    /// Optional model ID (`"boot-assistant"`, `"lfm3-1.7b-gsq-1gb"`, `"ternary-bonsai-2.5-27b-ptq1"`, etc.) or GGUF/MLX model path.
    /// When `None`, selects the highest cohort model fitting `available_ram_mb`.
    pub model_id_or_path: Option<String>,
    /// Directory holding cached local GGUF models (`boot_dir()`).
    pub model_dir: PathBuf,
    /// Optional explicit weight footprint in MiB (for custom non-catalog models).
    pub model_weights_mb_override: Option<u64>,
    /// Optional explicit KV-cache footprint in MiB (e.g. from `gguf_preflight`).
    pub kv_mb_override: Option<u64>,
    /// Optional context window override in tokens.
    pub requested_context_length: Option<usize>,
    /// Reserved OS / process headroom in MiB (defaults to [`DEFAULT_LOCAL_HEADROOM_MB`] = `256`).
    pub headroom_mb: u64,
    /// Loopback port override (`127.0.0.1:<port>`). Defaults to `8787` (`InProcessRust` / `llama-server`),
    /// `8080` (`mlx_lm.server`), or `11434` (`ollama`).
    pub bind_port: Option<u16>,
    /// Force 4-bit KV cache quantization even on `> 8 GiB` hosts.
    pub force_4bit_kv_cache: bool,
    /// Enable multi-turn KV prefix cache reuse on `InProcessRust`.
    pub enable_prefix_cache: bool,
    /// Optional Per-Layer Embedding (`--ple`) n-gram mmap file path.
    pub ple_ngram_mmap_path: Option<PathBuf>,
    /// Optional multimodal vision/audio projector (`--mmproj`) file path.
    pub mmproj_path: Option<PathBuf>,
    /// Optional `--mmproj` weight size in MiB when `mmproj_path` is not yet on disk.
    pub mmproj_weights_mb: Option<u64>,
}

impl LocalStackSpawnInput {
    /// Create a sensible default [`LocalStackSpawnInput`] from a [`BootMemorySnapshot`]
    /// and [`InstalledLocalRuntimes`] for the current host platform.
    pub fn from_snapshot(
        memory: BootMemorySnapshot,
        installed_runtimes: InstalledLocalRuntimes,
        model_dir: PathBuf,
    ) -> Self {
        Self {
            memory,
            vram_available_mb: None,
            unified_memory: cfg!(all(target_os = "macos", target_arch = "aarch64")),
            platform_os: std::env::consts::OS.to_string(),
            platform_arch: std::env::consts::ARCH.to_string(),
            installed_runtimes,
            preferred_runtime: None,
            model_id_or_path: None,
            model_dir,
            model_weights_mb_override: None,
            kv_mb_override: None,
            requested_context_length: None,
            headroom_mb: DEFAULT_LOCAL_HEADROOM_MB,
            bind_port: None,
            force_4bit_kv_cache: false,
            enable_prefix_cache: true,
            ple_ngram_mmap_path: None,
            mmproj_path: None,
            mmproj_weights_mb: None,
        }
    }
}

/// Deterministic, hardware-admitted local inference stack launch specification
/// produced by [`plan_local_inference_stack_spawn`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalStackSpawnPlan {
    /// Selected runtime preference family.
    pub runtime: LocalRuntimePreference,
    /// Neural [`EngineKind`] backing this local stack.
    pub engine_kind: EngineKind,
    /// OpenAI-compatible [`BackendType`] served by this stack.
    pub backend_type: BackendType,
    /// Exact subprocess executable path (`None` for zero-binary `EngineKind::InProcessRust`).
    pub executable: Option<PathBuf>,
    /// Exact subprocess argument vector (empty for `InProcessRust`).
    pub argv: Vec<String>,
    /// Sanitized environment variables to pass when launching.
    pub env: BTreeMap<String, String>,
    /// In-process pure-Rust HTTP server configuration (`Some` when `engine_kind == EngineKind::InProcessRust`).
    pub native_server_config: Option<NativeServerConfig>,
    /// Canonical model ID or alias served.
    pub model_id: String,
    /// Resolved model weight file path (or model repo slug for MLX/Ollama).
    pub model_path: PathBuf,
    /// Effective context window in tokens.
    pub context_length: usize,
    /// Whether 4-bit KV-cache quantization is active (`true` on `<= 8 GiB` hosts).
    pub use_4bit_kv_cache: bool,
    /// Optional `--ple` n-gram mmap path attached to the launch plan.
    pub ple_ngram_mmap_path: Option<PathBuf>,
    /// Optional `--mmproj` multimodal projector path attached to the launch plan.
    pub mmproj_path: Option<PathBuf>,
    /// Strict loopback bind host (`"127.0.0.1"`).
    pub bind_host: String,
    /// Loopback TCP port (`127.0.0.1:<bind_port>`).
    pub bind_port: u16,
    /// OpenAI-compatible `/v1` base URL (`http://127.0.0.1:<port>/v1`).
    pub endpoint_url: String,
    /// Readiness health check URL (`http://127.0.0.1:<port>/health`).
    pub health_url: String,
    /// Readiness models catalog URL (`http://127.0.0.1:<port>/v1/models`).
    pub models_url: String,
    /// Verified memory admission breakdown (`model_mb + kv_mb + headroom_mb <= available_ram_mb`).
    pub admission: MemoryAdmissionCheck,
}

fn measure_kv_cache_mb(spec_opt: Option<&BootModelSpec>, ctx_tokens: usize, kv_4bit: bool) -> u64 {
    let ctx = ctx_tokens.max(2048) as u64;
    let base_8bit_mb = match spec_opt.map(|s| s.id) {
        // Gemma 3 270M: 15 SWA-512 layers + 3 global GQA layers (1 KV head, dim 256)
        Some("boot-assistant") => ((ctx * 3).div_ceil(1024)).max(64),
        // LFM3 1.7B: 13 ShortConv + 5 SWA-512 + 6 global GQA layers
        Some("lfm3-1.7b-gsq-1gb") | Some("lfm3-1.7b-gsq-slq") => {
            ((ctx * 5).div_ceil(1024)).max(128)
        }
        // Bonsai 27B: 48 GatedDeltaNet recurrent (~154 MiB fixed) + 16 Full Attn layers
        Some(BONSAI_27B_MODEL_ID) => 154 + ((ctx * 31).div_ceil(1024)).max(256),
        // Inkling-2-Mini: 40 bounded SWA + 8 global layers (`LLAMA_ARG_SWA_FULL=0`)
        Some(INKLING_2_MINI_MODEL_ID) => 120 + ((ctx * 25).div_ceil(1024)).max(256),
        // Conservative generic transformer KV estimate (~32 KiB/token at 8-bit)
        _ => ((ctx * 32).div_ceil(1024)).max(128),
    };

    if kv_4bit {
        // 4-bit KV quantization (`q4_0` / `RotatedQ4_0`) halves KV tensor bytes plus small scale overhead.
        (base_8bit_mb * 55).div_ceil(100).max(36)
    } else {
        base_8bit_mb
    }
}

fn mmproj_overhead_mb(input: &LocalStackSpawnInput) -> u64 {
    if let Some(explicit_mb) = input.mmproj_weights_mb {
        return explicit_mb;
    }
    if let Some(ref path) = input.mmproj_path {
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.is_file() {
                return meta.len().div_ceil(1024 * 1024);
            }
        }
        // Conservative default projector reservation when file is not yet staged on disk.
        return 192;
    }
    0
}

fn select_runtime(
    input: &LocalStackSpawnInput,
) -> Result<(LocalRuntimePreference, Option<PathBuf>), EnablementError> {
    let os_lower = input.platform_os.trim().to_ascii_lowercase();
    let arch_lower = input.platform_arch.trim().to_ascii_lowercase();

    match input.preferred_runtime {
        Some(LocalRuntimePreference::InProcessRust) | None => {
            Ok((LocalRuntimePreference::InProcessRust, None))
        }
        Some(LocalRuntimePreference::LlamaServer) => {
            let Some(ref bin) = input.installed_runtimes.llama_server else {
                return Err(EnablementError::RuntimeUnavailable {
                    runtime: "llama-server".to_string(),
                    reason: "llama-server binary not found in installed_runtimes".to_string(),
                });
            };
            Ok((LocalRuntimePreference::LlamaServer, Some(bin.clone())))
        }
        Some(LocalRuntimePreference::MlxLmServer) => {
            if !(os_lower == "macos" && arch_lower == "aarch64") {
                return Err(EnablementError::RuntimeUnavailable {
                    runtime: "mlx_lm.server".to_string(),
                    reason: format!(
                        "mlx_lm.server requires Apple Silicon (macos/aarch64), got {}/{}",
                        input.platform_os, input.platform_arch
                    ),
                });
            }
            let Some(ref bin) = input.installed_runtimes.mlx_lm_server else {
                return Err(EnablementError::RuntimeUnavailable {
                    runtime: "mlx_lm.server".to_string(),
                    reason: "mlx_lm.server binary not found in installed_runtimes".to_string(),
                });
            };
            Ok((LocalRuntimePreference::MlxLmServer, Some(bin.clone())))
        }
        Some(LocalRuntimePreference::Ollama) => {
            let Some(ref bin) = input.installed_runtimes.ollama else {
                return Err(EnablementError::RuntimeUnavailable {
                    runtime: "ollama".to_string(),
                    reason: "ollama binary not found in installed_runtimes".to_string(),
                });
            };
            Ok((LocalRuntimePreference::Ollama, Some(bin.clone())))
        }
    }
}

/// Compute a hardware-fitted, memory-admitted [`LocalStackSpawnPlan`] for launching
/// or configuring a sovereign local inference server on `127.0.0.1:<port>`.
pub fn plan_local_inference_stack_spawn(
    input: &LocalStackSpawnInput,
) -> Result<LocalStackSpawnPlan, EnablementError> {
    let available_ram_mb = input
        .memory
        .system_available_mb
        .saturating_add(input.memory.llama_server_rss_mb.unwrap_or(0));
    if !input.memory.measured || available_ram_mb == 0 {
        return Err(EnablementError::UnmeasuredMemory {
            detail: format!(
                "measured={}, system_available_mb={}",
                input.memory.measured, input.memory.system_available_mb
            ),
        });
    }

    let (runtime, executable) = select_runtime(input)?;

    let is_8gib_or_smaller_host = (input.memory.system_total_mb > 0
        && input.memory.system_total_mb <= LOW_RAM_4BIT_KV_HOST_THRESHOLD_MB)
        || (input.memory.system_total_mb == 0
            && available_ram_mb <= LOW_RAM_4BIT_KV_HOST_THRESHOLD_MB);

    let extra_mmproj_mb = mmproj_overhead_mb(input);

    // Resolve model + context + admission check (auto-stepping down through the 4-tier
    // local cohort when `model_id_or_path` is `None`).
    let (model_id, model_path, context_length, use_4bit_kv_cache, admission, matched_spec) =
        if let Some(ref requested) = input.model_id_or_path {
            let trimmed = requested.trim();
            if trimmed.is_empty() {
                return Err(EnablementError::InvalidIdentifier {
                    kind: "model_id_or_path",
                    value: requested.clone(),
                });
            }
            let spec_opt = find_boot_model_spec(trimmed);
            let ctx =
                resolve_boot_model_context(Some(trimmed), input.requested_context_length).max(2048);
            let kv_4bit =
                input.force_4bit_kv_cache || is_8gib_or_smaller_host || ctx > LFM3_CTX_128K;
            let base_weights_mb = input
                .model_weights_mb_override
                .or_else(|| spec_opt.map(|s| s.size_bytes.div_ceil(1024 * 1024)))
                .unwrap_or(1024);
            let model_mb = base_weights_mb.saturating_add(extra_mmproj_mb);
            let kv_mb = input
                .kv_mb_override
                .unwrap_or_else(|| measure_kv_cache_mb(spec_opt, ctx, kv_4bit));
            let total_required_mb = model_mb
                .saturating_add(kv_mb)
                .saturating_add(input.headroom_mb);
            let admitted = total_required_mb <= available_ram_mb;
            let adm = MemoryAdmissionCheck {
                model_mb,
                kv_mb,
                headroom_mb: input.headroom_mb,
                total_required_mb,
                available_ram_mb,
                available_vram_mb: input.vram_available_mb,
                admitted,
            };
            if !admitted {
                return Err(EnablementError::MemoryAdmissionFailed(adm));
            }
            let resolved_id = spec_opt
                .map(|s| s.id.to_string())
                .unwrap_or_else(|| trimmed.to_string());
            let resolved_path = match spec_opt {
                Some(s) => input.model_dir.join(s.file_name),
                None => PathBuf::from(trimmed),
            };
            (resolved_id, resolved_path, ctx, kv_4bit, adm, spec_opt)
        } else {
            let cohort_order = [
                INKLING_2_MINI_MODEL_ID,
                BONSAI_27B_MODEL_ID,
                "lfm3-1.7b-gsq-slq",
                "lfm3-1.7b-gsq-1gb",
                SHIPPED_BOOT_MODEL_ID,
            ];
            let mut chosen = None;
            let mut smallest_failure = None;
            for candidate_id in cohort_order {
                let Some(spec) = find_boot_model_spec(candidate_id) else {
                    continue;
                };
                let default_ctx = if is_8gib_or_smaller_host && spec.id.starts_with("lfm3") {
                    LFM3_CTX_64K
                } else {
                    resolve_boot_model_context(Some(spec.id), None)
                };
                let ctx = input
                    .requested_context_length
                    .filter(|&c| c > 0)
                    .unwrap_or(default_ctx)
                    .max(2048);
                let kv_4bit =
                    input.force_4bit_kv_cache || is_8gib_or_smaller_host || ctx > LFM3_CTX_128K;
                let base_weights_mb = input
                    .model_weights_mb_override
                    .unwrap_or_else(|| spec.size_bytes.div_ceil(1024 * 1024));
                let model_mb = base_weights_mb.saturating_add(extra_mmproj_mb);
                let kv_mb = input
                    .kv_mb_override
                    .unwrap_or_else(|| measure_kv_cache_mb(Some(spec), ctx, kv_4bit));
                let total_required_mb = model_mb
                    .saturating_add(kv_mb)
                    .saturating_add(input.headroom_mb);
                let admitted = total_required_mb <= available_ram_mb;
                let adm = MemoryAdmissionCheck {
                    model_mb,
                    kv_mb,
                    headroom_mb: input.headroom_mb,
                    total_required_mb,
                    available_ram_mb,
                    available_vram_mb: input.vram_available_mb,
                    admitted,
                };
                if admitted {
                    chosen = Some((
                        spec.id.to_string(),
                        input.model_dir.join(spec.file_name),
                        ctx,
                        kv_4bit,
                        adm,
                        Some(spec),
                    ));
                    break;
                }
                smallest_failure = Some(adm);
            }
            match chosen {
                Some(hit) => hit,
                None => {
                    return Err(EnablementError::MemoryAdmissionFailed(
                        smallest_failure.expect("cohort_order is non-empty"),
                    ));
                }
            }
        };

    let default_port = match runtime {
        LocalRuntimePreference::InProcessRust | LocalRuntimePreference::LlamaServer => SERVER_PORT,
        LocalRuntimePreference::MlxLmServer => 8080,
        LocalRuntimePreference::Ollama => 11434,
    };
    let bind_port = input.bind_port.filter(|&p| p > 0).unwrap_or(default_port);
    let bind_host = "127.0.0.1".to_string();
    let endpoint_url = format!("http://{bind_host}:{bind_port}/v1");
    let health_url = format!("http://{bind_host}:{bind_port}/health");
    let models_url = format!("http://{bind_host}:{bind_port}/v1/models");

    let kv_flag_str = if use_4bit_kv_cache { "q4_0" } else { "q8_0" };
    let mut argv = Vec::new();
    let mut env = BTreeMap::new();
    let mut native_server_config = None;

    let (engine_kind, backend_type) = match runtime {
        LocalRuntimePreference::InProcessRust => {
            env.insert("SELFWARE_KV_PRECISION".to_string(), kv_flag_str.to_string());
            if let Some(ref ple) = input.ple_ngram_mmap_path {
                env.insert(
                    "SELFWARE_PLE_NGRAM_MMAP".to_string(),
                    ple.to_string_lossy().into_owned(),
                );
            }
            if let Some(ref mmproj) = input.mmproj_path {
                env.insert(
                    "SELFWARE_MMPROJ_PATH".to_string(),
                    mmproj.to_string_lossy().into_owned(),
                );
            }
            native_server_config = Some(NativeServerConfig {
                prefix_cache: input.enable_prefix_cache,
                prefix_cache_idle_timeout: Duration::from_secs(DEFAULT_PREFIX_CACHE_IDLE_SECS),
            });
            (EngineKind::InProcessRust, BackendType::LlamaServer)
        }
        LocalRuntimePreference::LlamaServer => {
            let is_bonsai = matched_spec.is_some_and(|s| s.id == BONSAI_27B_MODEL_ID)
                || model_id.to_ascii_lowercase().contains("bonsai");
            let is_inkling = matched_spec.is_some_and(|s| s.id == INKLING_2_MINI_MODEL_ID)
                || model_id.to_ascii_lowercase().contains("inkling");
            argv = vec![
                "-m".into(),
                model_path.to_string_lossy().into_owned(),
                "--alias".into(),
                model_id.clone(),
                "--host".into(),
                bind_host.clone(),
                "--port".into(),
                bind_port.to_string(),
                "-np".into(),
                "1".into(),
                "--no-repack".into(),
                "-fa".into(),
                "on".into(),
                "-c".into(),
                context_length.to_string(),
                "-ctk".into(),
                kv_flag_str.into(),
                "-ctv".into(),
                kv_flag_str.into(),
                "-b".into(),
                "256".into(),
                "-ub".into(),
                "128".into(),
                "--jinja".into(),
            ];
            if is_bonsai || is_inkling {
                argv.push("--cache-ram".into());
                argv.push("0".into());
            }
            if is_bonsai {
                argv.push("--min-p".into());
                argv.push("0".into());
            }
            if is_inkling {
                env.insert("LLAMA_ARG_SWA_FULL".to_string(), "0".to_string());
            }
            if let Some(vram_mb) = input.vram_available_mb {
                if vram_mb >= admission.model_mb {
                    argv.push("-ngl".into());
                    argv.push("99".into());
                }
            }
            if let Some(ref ple) = input.ple_ngram_mmap_path {
                argv.push("--ple".into());
                argv.push(ple.to_string_lossy().into_owned());
            }
            if let Some(ref mmproj) = input.mmproj_path {
                argv.push("--mmproj".into());
                argv.push(mmproj.to_string_lossy().into_owned());
            }
            let kind = if is_bonsai {
                EngineKind::ManagedLlamaPrism
            } else {
                EngineKind::ManagedLlamaUpstream
            };
            (kind, BackendType::LlamaServer)
        }
        LocalRuntimePreference::MlxLmServer => {
            argv = vec![
                "--model".into(),
                model_id.clone(),
                "--host".into(),
                bind_host.clone(),
                "--port".into(),
                bind_port.to_string(),
                "--max-kv-size".into(),
                context_length.to_string(),
            ];
            if use_4bit_kv_cache {
                argv.push("--kv-bits".into());
                argv.push("4".into());
            }
            if let Some(ref ple) = input.ple_ngram_mmap_path {
                argv.push("--ple".into());
                argv.push(ple.to_string_lossy().into_owned());
            }
            if let Some(ref mmproj) = input.mmproj_path {
                argv.push("--mmproj".into());
                argv.push(mmproj.to_string_lossy().into_owned());
            }
            (EngineKind::RemoteOpenAi, BackendType::OpenAI)
        }
        LocalRuntimePreference::Ollama => {
            argv = vec!["serve".into()];
            env.insert(
                "OLLAMA_HOST".to_string(),
                format!("{bind_host}:{bind_port}"),
            );
            env.insert("OLLAMA_FLASH_ATTENTION".to_string(), "1".to_string());
            env.insert("OLLAMA_KV_CACHE_TYPE".to_string(), kv_flag_str.to_string());
            (EngineKind::RemoteOpenAi, BackendType::Ollama)
        }
    };

    Ok(LocalStackSpawnPlan {
        runtime,
        engine_kind,
        backend_type,
        executable,
        argv,
        env,
        native_server_config,
        model_id,
        model_path,
        context_length,
        use_4bit_kv_cache,
        ple_ngram_mmap_path: input.ple_ngram_mmap_path.clone(),
        mmproj_path: input.mmproj_path.clone(),
        bind_host,
        bind_port,
        endpoint_url,
        health_url,
        models_url,
        admission,
    })
}

// ============================================================================
// 3. Zero-Plaintext-Secret TOML Profile Builder & Atomic Rollback
// ============================================================================

/// Zero-plaintext credential pointer written to `[models.<alias>]` in `selfware.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialReference {
    /// Keyless sovereign loopback or keyless endpoint (no credential field written).
    None,
    /// Reference an environment variable name (`api_key_env = "OPENROUTER_API_KEY"`).
    EnvVar(String),
    /// Reference an OS system keyring entry (`api_key_keyring = "keyring://selfware-api-key/<account>"`).
    OsKeyring { account: String },
}

/// Specification for registering an enabled endpoint profile into `selfware.toml`.
#[derive(Debug, Clone)]
pub struct EndpointTomlRegistration {
    /// Profile key under `[models.<alias>]` (must match `[A-Za-z0-9_-]+` and not contain secrets).
    pub alias: String,
    /// Also promote this endpoint/model to the top-level `endpoint` and `model` keys.
    pub set_as_primary: bool,
    /// Verified OpenAI-compatible base URL (`http://127.0.0.1:8787/v1`, `https://openrouter.ai/api/v1`, etc.).
    pub endpoint: String,
    /// Verified model slug.
    pub model: String,
    /// Context window in tokens (`>= 4096`).
    pub context_length: usize,
    /// Maximum completion tokens per turn (automatically validated against `context_length`).
    pub max_tokens: usize,
    /// Sampling temperature.
    pub temperature: f32,
    /// Supported modalities (defaults to `["text"]`).
    pub modalities: Vec<String>,
    /// Optional explicit native tool-calling capability flag.
    pub native_function_calling: Option<bool>,
    /// Zero-plaintext credential pointer (`None`, `EnvVar`, or `OsKeyring`).
    pub credential_ref: CredentialReference,
    /// Enforce OpenRouter Zero Data Retention (`provider = { data_collection = "deny" }`) in `extra_body`.
    pub enforce_openrouter_zdr: bool,
    /// Optional additional non-secret `extra_body` parameters.
    pub extra_body: Option<serde_json::Map<String, Value>>,
    /// Optional top-level `[workloads.<kind>]` turn quotas (`enable_thinking`, `max_tokens`).
    pub workload_quotas: Option<WorkloadQuotas>,
    /// Optional [`TurnWorkload`] roles assigned to this profile (`assigned_workloads = [...]`).
    pub assigned_workloads: Vec<TurnWorkload>,
}

impl EndpointTomlRegistration {
    /// Construct an [`EndpointTomlRegistration`] directly from a live [`ProbedEnablementEndpoint`].
    pub fn from_probed(probed: &ProbedEnablementEndpoint, set_as_primary: bool) -> Self {
        let context_length = probed
            .scouted
            .context_length
            .unwrap_or(crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH)
            .max(4096);
        let max_tokens = fit_max_tokens_for_context(8_192, context_length);
        let credential_ref = match probed.credential_slot.env_var_name() {
            Some(env_name) => CredentialReference::EnvVar(env_name.to_string()),
            None => CredentialReference::None,
        };
        Self {
            alias: probed.alias.clone(),
            set_as_primary,
            endpoint: probed.scouted.endpoint.clone(),
            model: probed.scouted.model.clone(),
            context_length,
            max_tokens,
            temperature: 0.7,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref,
            enforce_openrouter_zdr: probed.zdr_enforced
                || is_exact_https_openrouter_origin(&probed.scouted.endpoint),
            extra_body: probed.required_extra_body.clone(),
            workload_quotas: None,
            assigned_workloads: Vec::new(),
        }
    }
}

/// Receipt returned by [`register_enabled_endpoint_toml`], carrying the `.bak`
/// snapshot path for 1-call [`rollback_enabled_endpoint_toml`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlRegistrationReceipt {
    /// Target `selfware.toml` path written atomically.
    pub config_path: PathBuf,
    /// Timestamped `.bak` snapshot saved before modifying `config_path`.
    pub backup_path: PathBuf,
    /// Whether `config_path` existed on disk prior to this registration.
    pub existed_before: bool,
    /// Registered `[models.<alias>]` profile name.
    pub alias: String,
    /// Final validated TOML persisted to disk (guaranteed zero plaintext secrets).
    pub rendered_toml: String,
}

/// Outcome returned by [`rollback_enabled_endpoint_toml`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlRollbackReceipt {
    /// Target `selfware.toml` path rolled back.
    pub config_path: PathBuf,
    /// `.bak` snapshot consumed during rollback.
    pub backup_path: PathBuf,
    /// `true` if previous file bytes were restored; `false` if a newly created file was removed.
    pub restored_existing_file: bool,
}

fn fit_max_tokens_for_context(preferred_max_tokens: usize, context_length: usize) -> usize {
    let safety_margin = context_length / 5;
    let max_allowed = context_length
        .saturating_sub(safety_margin)
        .saturating_sub(crate::config::MIN_CONVERSATION_TOKENS);
    preferred_max_tokens.min(max_allowed.max(512))
}

/// Detect whether `raw` contains a raw API key, token prefix, or bearer credential
/// (`sk-or-`, `hf_`, `sk-proj-`, `sk-ant-`, `ghp_`, `github_pat_`, `AKIA`, `AIza`, `Bearer ...`).
pub fn contains_plaintext_secret_token(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("sk-or-") {
        return Some("detected raw OpenRouter secret prefix 'sk-or-'");
    }
    if lower.contains("sk-proj-") || lower.contains("sk-ant-") || lower.contains("sk-live-") {
        return Some("detected raw provider API secret prefix 'sk-*'");
    }
    // Check exact `hf_` token prefix at a word/delimiter boundary followed by a base62 token body
    // (real HuggingFace tokens are `hf_` + 34 base62 chars; avoids false positives on `HF_TOKEN`
    // env var names or snake_case aliases like `hf_coder` / `hf_router`).
    for (idx, _) in trimmed.match_indices("hf_") {
        let prev_ok = idx == 0
            || trimmed[..idx]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
        if !prev_ok {
            continue;
        }
        let suffix = &trimmed[idx + 3..];
        let token_body: String = suffix
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let next_after = suffix[token_body.len()..].chars().next();
        if next_after == Some('_') {
            continue;
        }
        let has_upper_or_digit = token_body
            .chars()
            .any(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        if token_body.len() >= 10 || (token_body.len() >= 6 && has_upper_or_digit) {
            return Some("detected raw HuggingFace token prefix 'hf_'");
        }
    }
    // Generic `sk-` followed by >= 12 alphanumeric/dash/underscore chars
    for (idx, _) in lower.match_indices("sk-") {
        let suffix = &trimmed[idx + 3..];
        let token_chars = suffix
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .count();
        if token_chars >= 12 {
            return Some("detected raw 'sk-' API secret");
        }
    }
    if lower.contains("ghp_") || lower.contains("github_pat_") || lower.contains("xoxb-") {
        return Some("detected raw VCS/chat token prefix");
    }
    if trimmed.contains("AKIA") || trimmed.contains("AIza") {
        return Some("detected raw cloud API key prefix");
    }
    if lower.contains("bearer ") {
        return Some("detected raw Authorization Bearer credential");
    }
    None
}

fn scan_json_for_secrets(field_prefix: &str, value: &Value) -> Result<(), EnablementError> {
    match value {
        Value::String(s) => {
            if let Some(reason) = contains_plaintext_secret_token(s) {
                return Err(EnablementError::PlaintextSecretDetected {
                    field: field_prefix.to_string(),
                    detail: reason.to_string(),
                });
            }
            Ok(())
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                scan_json_for_secrets(&format!("{field_prefix}[{idx}]"), item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                let child = format!("{field_prefix}.{k}");
                if crate::config::model::is_secret_key_name(k)
                    || crate::config::model::is_secret_map_name(k)
                {
                    return Err(EnablementError::PlaintextSecretDetected {
                        field: child,
                        detail: "secret-bearing key or headers/env map is forbidden in persisted TOML extra_body".to_string(),
                    });
                }
                scan_json_for_secrets(&child, v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn is_safe_placeholder_value(raw: &str) -> bool {
    let v = raw.trim();
    if v.is_empty() || contains_plaintext_secret_token(v).is_some() {
        return false;
    }
    matches!(v.to_ascii_lowercase().as_str(), "empty" | "none" | "null")
}

fn is_valid_profile_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 64
        && alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_valid_env_var_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_uppercase() || first == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn json_to_toml_value(val: &Value) -> Result<toml::Value, String> {
    match val {
        Value::Null => Err("TOML does not support null values in extra_body".to_string()),
        Value::Bool(b) => Ok(toml::Value::Boolean(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(toml::Value::Integer(i))
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map(toml::Value::Integer)
                    .map_err(|_| format!("integer {u} overflows TOML i64"))
            } else if let Some(f) = n.as_f64() {
                Ok(toml::Value::Float(f))
            } else {
                Err("unsupported JSON number".to_string())
            }
        }
        Value::String(s) => Ok(toml::Value::String(s.clone())),
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(json_to_toml_value(item)?);
            }
            Ok(toml::Value::Array(out))
        }
        Value::Object(map) => {
            let mut tbl = toml::value::Table::new();
            for (k, v) in map {
                if !v.is_null() {
                    tbl.insert(k.clone(), json_to_toml_value(v)?);
                }
            }
            Ok(toml::Value::Table(tbl))
        }
    }
}

fn build_backup_path(config_path: &Path) -> PathBuf {
    let ts = Utc::now().format("%Y%m%dT%H%M%SZ");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let seq = BACKUP_SEQUENCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = config_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("selfware.toml");
    let bak_name = format!("{file_name}.{ts}-{nanos:09}-{seq}.bak");
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(bak_name),
        _ => PathBuf::from(bak_name),
    }
}

fn ensure_not_symlink(path: &Path) -> Result<(), EnablementError> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(EnablementError::TomlPersistenceFailed {
                path: path.to_path_buf(),
                reason: "refusing to read or write config through a symbolic link".to_string(),
            });
        }
    }
    Ok(())
}

/// Atomically render, validate, backup, and write/merge `[models.<alias>]` (and
/// optional `[workloads.<kind>]` quotas) into `config_path` while **guaranteeing
/// zero plaintext secrets on disk**.
///
/// Fails closed before touching `config_path` if any field contains a raw secret
/// (`sk-or-`, `hf_`, `sk-*`, `Bearer ...`, URL `user:pass@`, or secret `extra_body` key).
pub fn register_enabled_endpoint_toml(
    config_path: &Path,
    reg: &EndpointTomlRegistration,
) -> Result<TomlRegistrationReceipt, EnablementError> {
    ensure_not_symlink(config_path)?;

    if !is_valid_profile_alias(&reg.alias) {
        return Err(EnablementError::InvalidIdentifier {
            kind: "profile alias",
            value: reg.alias.clone(),
        });
    }
    if let Some(reason) = contains_plaintext_secret_token(&reg.alias) {
        return Err(EnablementError::PlaintextSecretDetected {
            field: "alias".to_string(),
            detail: reason.to_string(),
        });
    }
    if let Some(reason) = contains_plaintext_secret_token(&reg.model) {
        return Err(EnablementError::PlaintextSecretDetected {
            field: "model".to_string(),
            detail: reason.to_string(),
        });
    }
    if reg.model.trim().is_empty() {
        return Err(EnablementError::InvalidIdentifier {
            kind: "model",
            value: reg.model.clone(),
        });
    }

    // Check raw endpoint string for leaked secrets BEFORE URL validation redacts userinfo/query!
    if let Some(reason) = contains_plaintext_secret_token(&reg.endpoint) {
        return Err(EnablementError::PlaintextSecretDetected {
            field: "endpoint".to_string(),
            detail: reason.to_string(),
        });
    }
    let clean_endpoint = validate_safe_enablement_endpoint(&reg.endpoint)?;

    // Validate zero-plaintext credential reference.
    match &reg.credential_ref {
        CredentialReference::None => {}
        CredentialReference::EnvVar(var_name) => {
            if let Some(reason) = contains_plaintext_secret_token(var_name) {
                return Err(EnablementError::PlaintextSecretDetected {
                    field: "credential_ref.env_var".to_string(),
                    detail: reason.to_string(),
                });
            }
            if !is_valid_env_var_identifier(var_name) {
                return Err(EnablementError::InvalidIdentifier {
                    kind: "api_key_env",
                    value: var_name.clone(),
                });
            }
        }
        CredentialReference::OsKeyring { account } => {
            if let Some(reason) = contains_plaintext_secret_token(account) {
                return Err(EnablementError::PlaintextSecretDetected {
                    field: "credential_ref.os_keyring".to_string(),
                    detail: reason.to_string(),
                });
            }
            if account.trim().is_empty() {
                return Err(EnablementError::InvalidIdentifier {
                    kind: "api_key_keyring",
                    value: account.clone(),
                });
            }
        }
    }

    // Build and secret-scan `extra_body`, enforcing OpenRouter ZDR when applicable.
    let mut merged_extra = reg.extra_body.clone().unwrap_or_default();
    if reg.enforce_openrouter_zdr || is_exact_https_openrouter_origin(&clean_endpoint) {
        let (_, zdr_body) = openrouter_zdr_routing_policy();
        for (k, v) in zdr_body {
            merged_extra.insert(k, v);
        }
    }
    if !merged_extra.is_empty() {
        scan_json_for_secrets("extra_body", &Value::Object(merged_extra.clone()))?;
    }

    // Read existing TOML (if present) so unrelated tables and profiles are preserved.
    let existing_bytes_opt = match std::fs::read(config_path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(EnablementError::TomlPersistenceFailed {
                path: config_path.to_path_buf(),
                reason: format!("failed reading existing config: {e}"),
            });
        }
    };
    let existed_before = existing_bytes_opt.is_some();

    let mut root_table: toml::value::Table = match existing_bytes_opt {
        Some(ref bytes) => {
            let text =
                std::str::from_utf8(bytes).map_err(|e| EnablementError::TomlPersistenceFailed {
                    path: config_path.to_path_buf(),
                    reason: format!("existing config is not valid UTF-8: {e}"),
                })?;
            toml::from_str(text).map_err(|e| EnablementError::TomlPersistenceFailed {
                path: config_path.to_path_buf(),
                reason: format!("existing config is not valid TOML: {e}"),
            })?
        }
        None => toml::value::Table::new(),
    };

    // Never persist or carry forward any top-level plaintext `api_key`.
    if !existed_before || reg.set_as_primary {
        root_table.remove("api_key");
        root_table.insert(
            "endpoint".to_string(),
            toml::Value::String(clean_endpoint.clone()),
        );
        root_table.insert(
            "model".to_string(),
            toml::Value::String(reg.model.trim().to_string()),
        );
        root_table.insert(
            "context_length".to_string(),
            toml::Value::Integer(i64::try_from(reg.context_length).unwrap_or(32_768)),
        );
        root_table.insert(
            "max_tokens".to_string(),
            toml::Value::Integer(i64::try_from(reg.max_tokens).unwrap_or(8_192)),
        );
        root_table.insert(
            "temperature".to_string(),
            toml::Value::Float(f64::from(reg.temperature)),
        );
        if !merged_extra.is_empty() {
            let extra_toml =
                json_to_toml_value(&Value::Object(merged_extra.clone())).map_err(|reason| {
                    EnablementError::TomlPersistenceFailed {
                        path: config_path.to_path_buf(),
                        reason,
                    }
                })?;
            root_table.insert("extra_body".to_string(), extra_toml);
        }
    }

    // Build `[models.<alias>]` table.
    let mut profile_table = toml::value::Table::new();
    profile_table.insert("endpoint".to_string(), toml::Value::String(clean_endpoint));
    profile_table.insert(
        "model".to_string(),
        toml::Value::String(reg.model.trim().to_string()),
    );
    profile_table.insert(
        "context_length".to_string(),
        toml::Value::Integer(i64::try_from(reg.context_length).unwrap_or(32_768)),
    );
    profile_table.insert(
        "max_tokens".to_string(),
        toml::Value::Integer(i64::try_from(reg.max_tokens).unwrap_or(8_192)),
    );
    profile_table.insert(
        "temperature".to_string(),
        toml::Value::Float(f64::from(reg.temperature)),
    );
    let modalities = if reg.modalities.is_empty() {
        vec![toml::Value::String("text".to_string())]
    } else {
        reg.modalities
            .iter()
            .map(|m| toml::Value::String(m.clone()))
            .collect()
    };
    profile_table.insert("modalities".to_string(), toml::Value::Array(modalities));
    if let Some(nfc) = reg.native_function_calling {
        profile_table.insert(
            "native_function_calling".to_string(),
            toml::Value::Boolean(nfc),
        );
    }
    match &reg.credential_ref {
        CredentialReference::None => {}
        CredentialReference::EnvVar(var_name) => {
            profile_table.insert(
                "api_key_env".to_string(),
                toml::Value::String(var_name.clone()),
            );
        }
        CredentialReference::OsKeyring { account } => {
            let formatted = if account.starts_with("keyring://") {
                account.clone()
            } else {
                format!("keyring://selfware-api-key/{}", account.trim())
            };
            profile_table.insert(
                "api_key_keyring".to_string(),
                toml::Value::String(formatted),
            );
        }
    }
    if !reg.assigned_workloads.is_empty() {
        let roles = reg
            .assigned_workloads
            .iter()
            .map(|w| toml::Value::String(w.as_str().to_string()))
            .collect();
        profile_table.insert("assigned_workloads".to_string(), toml::Value::Array(roles));
    }
    if !merged_extra.is_empty() {
        let extra_toml = json_to_toml_value(&Value::Object(merged_extra)).map_err(|reason| {
            EnablementError::TomlPersistenceFailed {
                path: config_path.to_path_buf(),
                reason,
            }
        })?;
        profile_table.insert("extra_body".to_string(), extra_toml);
    }

    let models_entry = root_table
        .entry("models")
        .or_insert_with(|| toml::Value::Table(toml::value::Table::new()));
    let Some(models_table) = models_entry.as_table_mut() else {
        return Err(EnablementError::TomlPersistenceFailed {
            path: config_path.to_path_buf(),
            reason: "existing 'models' key in TOML is not a table".to_string(),
        });
    };
    models_table.insert(reg.alias.clone(), toml::Value::Table(profile_table));

    // Optional `[workloads.<kind>]` bindings (strictly `enable_thinking` & `max_tokens`
    // to satisfy `WorkloadQuotas`'s `#[serde(deny_unknown_fields)]` invariant).
    if let Some(ref quotas) = reg.workload_quotas {
        if !quotas.is_empty() {
            let workloads_entry = root_table
                .entry("workloads")
                .or_insert_with(|| toml::Value::Table(toml::value::Table::new()));
            let Some(workloads_table) = workloads_entry.as_table_mut() else {
                return Err(EnablementError::TomlPersistenceFailed {
                    path: config_path.to_path_buf(),
                    reason: "existing 'workloads' key in TOML is not a table".to_string(),
                });
            };
            for kind in TurnWorkload::ALL {
                let q = quotas.get(kind);
                if q.is_empty() {
                    continue;
                }
                let mut kind_tbl = workloads_table
                    .remove(kind.as_str())
                    .and_then(|v| match v {
                        toml::Value::Table(t) => Some(t),
                        _ => None,
                    })
                    .unwrap_or_default();
                if let Some(think) = q.enable_thinking {
                    kind_tbl.insert("enable_thinking".to_string(), toml::Value::Boolean(think));
                }
                if let Some(mt) = q.max_tokens {
                    kind_tbl.insert(
                        "max_tokens".to_string(),
                        toml::Value::Integer(i64::try_from(mt).unwrap_or(8_192)),
                    );
                }
                workloads_table.insert(kind.as_str().to_string(), toml::Value::Table(kind_tbl));
            }
        }
    }

    // Full-tree zero-plaintext-secret audit BEFORE touching the filesystem.
    let root_value = toml::Value::Table(root_table);
    scan_toml_for_plaintext_secrets_strict("", &root_value)?;

    let rendered_toml = toml::to_string_pretty(&root_value).map_err(|e| {
        EnablementError::TomlPersistenceFailed {
            path: config_path.to_path_buf(),
            reason: format!("failed serializing merged TOML: {e}"),
        }
    })?;

    if let Some(reason) = contains_plaintext_secret_token(&rendered_toml) {
        return Err(EnablementError::PlaintextSecretDetected {
            field: "rendered_toml".to_string(),
            detail: reason.to_string(),
        });
    }

    // Validate against Selfware's canonical config loader rules BEFORE writing to disk.
    Config::validate_generated_toml(&rendered_toml).map_err(|e| {
        EnablementError::TomlPersistenceFailed {
            path: config_path.to_path_buf(),
            reason: format!("{e:#}"),
        }
    })?;

    if let Some(parent) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| EnablementError::TomlPersistenceFailed {
            path: parent.to_path_buf(),
            reason: format!("failed creating parent directory: {e}"),
        })?;
    }

    // Save timestamped `.bak` snapshot atomically first, then atomically swap `config_path`.
    let backup_path = build_backup_path(config_path);
    let backup_payload: &[u8] = match existing_bytes_opt {
        Some(ref bytes) => bytes.as_slice(),
        None => ABSENT_CONFIG_BACKUP_SENTINEL,
    };
    write_bytes_atomically(&backup_path, backup_payload, 0o600).map_err(|e| {
        EnablementError::TomlPersistenceFailed {
            path: backup_path.clone(),
            reason: format!("failed writing rollback backup snapshot: {e:#}"),
        }
    })?;

    if let Err(e) = write_bytes_atomically(config_path, rendered_toml.as_bytes(), 0o600) {
        let _ = std::fs::remove_file(&backup_path);
        return Err(EnablementError::TomlPersistenceFailed {
            path: config_path.to_path_buf(),
            reason: format!("failed atomically writing config: {e:#}"),
        });
    }

    Ok(TomlRegistrationReceipt {
        config_path: config_path.to_path_buf(),
        backup_path,
        existed_before,
        alias: reg.alias.clone(),
        rendered_toml,
    })
}

fn scan_toml_for_plaintext_secrets_strict(
    prefix: &str,
    value: &toml::Value,
) -> Result<(), EnablementError> {
    match value {
        toml::Value::String(s) => {
            if let Some(reason) = contains_plaintext_secret_token(s) {
                return Err(EnablementError::PlaintextSecretDetected {
                    field: prefix.to_string(),
                    detail: reason.to_string(),
                });
            }
            Ok(())
        }
        toml::Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                scan_toml_for_plaintext_secrets_strict(&format!("{prefix}[{idx}]"), item)?;
            }
            Ok(())
        }
        toml::Value::Table(table) => {
            for (k, v) in table {
                let dotted = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                let is_allowed_reference_key = k == "api_key_env" || k == "api_key_keyring";
                if !is_allowed_reference_key && crate::config::model::is_secret_key_name(k) {
                    match v {
                        toml::Value::String(s) if is_safe_placeholder_value(s) => {}
                        _ => {
                            return Err(EnablementError::PlaintextSecretDetected {
                                field: dotted,
                                detail: "raw credential value under secret key is forbidden on disk; use api_key_env or OS keyring".to_string(),
                            });
                        }
                    }
                }
                scan_toml_for_plaintext_secrets_strict(&dotted, v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn find_latest_backup_for_config(config_path: &Path) -> Option<PathBuf> {
    let parent = match config_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let base_name = config_path.file_name()?.to_str()?;
    let prefix = format!("{base_name}.");
    let entries = std::fs::read_dir(parent).ok()?;
    let mut matches: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".bak"))
        })
        .collect();
    matches.sort();
    matches.pop()
}

/// Atomically restore `config_path` from an explicit `backup_path` (or the most
/// recent timestamped `<config>.<ts>.bak` snapshot when `backup_path` is `None`).
pub fn rollback_enabled_endpoint_toml(
    config_path: &Path,
    backup_path: Option<&Path>,
) -> Result<TomlRollbackReceipt, EnablementError> {
    ensure_not_symlink(config_path)?;
    let resolved_bak = match backup_path {
        Some(p) => p.to_path_buf(),
        None => find_latest_backup_for_config(config_path).ok_or_else(|| {
            EnablementError::RollbackBackupMissing {
                config_path: config_path.to_path_buf(),
            }
        })?,
    };
    ensure_not_symlink(&resolved_bak)?;
    let bak_bytes =
        std::fs::read(&resolved_bak).map_err(|_| EnablementError::RollbackBackupMissing {
            config_path: config_path.to_path_buf(),
        })?;

    let restored_existing_file = if bak_bytes.as_slice() == ABSENT_CONFIG_BACKUP_SENTINEL {
        match std::fs::remove_file(config_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(EnablementError::TomlPersistenceFailed {
                    path: config_path.to_path_buf(),
                    reason: format!("failed removing newly created config during rollback: {e}"),
                });
            }
        }
        false
    } else {
        write_bytes_atomically(config_path, &bak_bytes, 0o600).map_err(|e| {
            EnablementError::TomlPersistenceFailed {
                path: config_path.to_path_buf(),
                reason: format!("failed atomically restoring config from backup: {e:#}"),
            }
        })?;
        true
    };

    let _ = std::fs::remove_file(&resolved_bak);

    Ok(TomlRollbackReceipt {
        config_path: config_path.to_path_buf(),
        backup_path: resolved_bak,
        restored_existing_file,
    })
}

// ============================================================================
// 4. Role-Based Workload Routing Matrix & Ordered Failover Verifier
// ============================================================================

/// Local privacy / airlock roles paired alongside [`TurnWorkload`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalPrivacyRole {
    /// Sensitive user vault, credentials, and private repository memory turns.
    PrivateVault,
    /// Local policy guardrail / security warden evaluation turns (e.g. FunctionGemma 270M).
    WardenGuardrail,
}

impl LocalPrivacyRole {
    /// All local privacy roles in canonical order.
    pub const ALL: [Self; 2] = [Self::PrivateVault, Self::WardenGuardrail];

    /// Canonical snake_case role identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrivateVault => "private_vault",
            Self::WardenGuardrail => "warden_guardrail",
        }
    }
}

/// Airlock & locality policy governing [`build_workload_routing_matrix`] and
/// [`verify_failover_chain`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadRoutingPolicy {
    /// Global airgap lock: when `true`, ALL workloads and failover hops must stay
    /// within `SovereignLoopback` or `PrivateLanCompute`.
    pub airgap_lock: bool,
    /// Require `SovereignLoopback` or `PrivateLanCompute` for [`LocalPrivacyRole`]
    /// (`PrivateVault` & `WardenGuardrail`) turns even when cloud is allowed for general coding.
    pub require_local_for_private_roles: bool,
    /// Prefer local/LAN coding stacks over external cloud when a non-boot coding model is available locally.
    pub prefer_sovereign_compute: bool,
}

impl Default for WorkloadRoutingPolicy {
    fn default() -> Self {
        Self {
            airgap_lock: false,
            require_local_for_private_roles: true,
            prefer_sovereign_compute: true,
        }
    }
}

/// A single hop in an ordered endpoint failover chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverHop {
    /// Profile alias (`[models.<alias>]`).
    pub alias: String,
    /// OpenAI-compatible base URL.
    pub endpoint: String,
    /// Served model ID.
    pub model: String,
    /// Physical privacy classification of this hop.
    pub privacy_tier: PrivacyTier,
    /// Neural engine classification (`StubHarness` and `StandbyNoServer` are rejected).
    pub engine_kind: EngineKind,
    /// Whether OpenRouter Zero Data Retention is enforced on this hop.
    pub zdr_enforced: bool,
    /// Whether this hop can operate completely offline without WAN internet access.
    pub offline_capable: bool,
}

impl FailoverHop {
    /// Build a [`FailoverHop`] from a live [`ProbedEnablementEndpoint`].
    pub fn from_probed(p: &ProbedEnablementEndpoint) -> Self {
        let offline_capable = p.privacy_tier == PrivacyTier::SovereignLoopback;
        Self {
            alias: p.alias.clone(),
            endpoint: p.scouted.endpoint.clone(),
            model: p.scouted.model.clone(),
            privacy_tier: p.privacy_tier,
            engine_kind: p.engine_kind,
            zdr_enforced: p.zdr_enforced,
            offline_capable,
        }
    }

    /// Build a [`FailoverHop`] from a hardware-admitted [`LocalStackSpawnPlan`].
    pub fn from_spawn_plan(alias: impl Into<String>, plan: &LocalStackSpawnPlan) -> Self {
        Self {
            alias: alias.into(),
            endpoint: plan.endpoint_url.clone(),
            model: plan.model_id.clone(),
            privacy_tier: PrivacyTier::SovereignLoopback,
            engine_kind: plan.engine_kind,
            zdr_enforced: false,
            offline_capable: true,
        }
    }
}

/// One routed binding (primary endpoint + ordered failover chain) for a workload or privacy role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkloadRouteBinding {
    /// Selected primary profile alias (`[models.<alias>]`).
    pub primary_alias: String,
    /// Selected primary endpoint URL.
    pub primary_endpoint: String,
    /// Selected primary model ID.
    pub primary_model: String,
    /// Privacy tier of the primary endpoint.
    pub primary_privacy_tier: PrivacyTier,
    /// Recommended per-turn [`WorkloadQuota`] (`enable_thinking`, `max_tokens`).
    pub recommended_quota: WorkloadQuota,
    /// Verified ordered acyclic failover chain (starting with primary and ending in offline `SovereignLoopback`).
    pub failover_chain: Vec<FailoverHop>,
}

/// Complete role-based routing table across all 4 [`TurnWorkload`]s and [`LocalPrivacyRole`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkloadRoutingMatrix {
    /// Policy under which this matrix was computed and verified.
    pub policy: WorkloadRoutingPolicy,
    /// Per-[`TurnWorkload`] bindings (`Planning`, `Mechanical`, `Edit`, `Synthesis`).
    pub workloads: BTreeMap<TurnWorkload, WorkloadRouteBinding>,
    /// Per-[`LocalPrivacyRole`] bindings (`PrivateVault`, `WardenGuardrail`).
    pub privacy_roles: BTreeMap<LocalPrivacyRole, WorkloadRouteBinding>,
    /// Consolidated [`WorkloadQuotas`] suitable for writing to `[workloads.<kind>]`.
    pub quotas: WorkloadQuotas,
}

/// Structured proof returned by [`verify_failover_chain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverVerificationReport {
    /// Total verified hops in the failover chain.
    pub hop_count: usize,
    /// Alias of the final offline loopback fallback hop.
    pub terminal_alias: String,
    /// Endpoint URL of the final offline loopback fallback hop.
    pub terminal_endpoint: String,
    /// Privacy tier of the terminal hop (always [`PrivacyTier::SovereignLoopback`]).
    pub terminal_privacy_tier: PrivacyTier,
    /// Confirmed free of alias or endpoint cycles.
    pub acyclic: bool,
    /// Confirmed terminating in an offline-capable sovereign loopback engine.
    pub ends_in_offline_loopback: bool,
}

fn is_tiny_boot_helper_model(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    lower == "boot-assistant" || lower.contains("functiongemma") || lower.contains("270m")
}

fn score_candidate_for_turn_workload(
    hop: &FailoverHop,
    context_length: usize,
    latency_ms: u64,
    workload: TurnWorkload,
    prefer_sovereign: bool,
) -> i64 {
    let is_tiny = is_tiny_boot_helper_model(&hop.model);
    let locality_bonus: i64 = match hop.privacy_tier {
        PrivacyTier::SovereignLoopback => {
            if prefer_sovereign {
                350
            } else {
                120
            }
        }
        PrivacyTier::PrivateLanCompute => {
            if prefer_sovereign {
                300
            } else {
                110
            }
        }
        PrivacyTier::TunneledCompute => 60,
        PrivacyTier::HuggingFaceProvider => 80,
        PrivacyTier::ExternalCloud => {
            if hop.zdr_enforced {
                220
            } else {
                40
            }
        }
    };

    let coding_depth_score: i64 = if is_tiny {
        // Tiny 270M FunctionGemma is great as terminal failover / warden, not primary Edit/Planning when a larger coder exists.
        -500
    } else {
        let lower = hop.model.to_ascii_lowercase();
        if lower.contains("inkling")
            || lower.contains("bonsai")
            || lower.contains("qwen")
            || lower.contains("deepseek")
            || lower.contains("nemotron")
            || lower.contains("claude")
            || lower.contains("coder")
        {
            450
        } else if lower.contains("lfm3") || lower.contains("llama") || lower.contains("gemma") {
            280
        } else {
            200
        }
    };

    let ctx_score = (context_length.min(262_144) / 1024) as i64;
    let latency_penalty = (latency_ms.min(5_000) / 25) as i64;

    match workload {
        TurnWorkload::Planning | TurnWorkload::Synthesis => {
            coding_depth_score + (ctx_score * 2) + locality_bonus - (latency_penalty / 2)
        }
        TurnWorkload::Edit => coding_depth_score + ctx_score + locality_bonus - latency_penalty,
        TurnWorkload::Mechanical => {
            // Fast tool-read turns favor low latency + sovereign locality while still preferring real coders over 270M.
            (coding_depth_score / 2) + (locality_bonus * 2) + (ctx_score / 2)
                - (latency_penalty * 3)
        }
    }
}

fn score_candidate_for_privacy_role(
    hop: &FailoverHop,
    context_length: usize,
    latency_ms: u64,
    role: LocalPrivacyRole,
) -> i64 {
    let tier_score: i64 = match hop.privacy_tier {
        PrivacyTier::SovereignLoopback => 1_000,
        PrivacyTier::PrivateLanCompute => 650,
        _ => -10_000,
    };
    let is_tiny = is_tiny_boot_helper_model(&hop.model);
    let latency_penalty = (latency_ms.min(5_000) / 20) as i64;
    let ctx_score = (context_length.min(131_072) / 1024) as i64;
    match role {
        LocalPrivacyRole::WardenGuardrail => {
            // FunctionGemma 270M or fast local models excel at deterministic guardrail tool-call classification.
            let model_fit = if is_tiny { 250 } else { 200 };
            tier_score + model_fit + (ctx_score / 2) - (latency_penalty * 2)
        }
        LocalPrivacyRole::PrivateVault => {
            let model_fit = if is_tiny { 50 } else { 350 };
            tier_score + model_fit + ctx_score - latency_penalty
        }
    }
}

fn recommended_quota_for_workload(workload: TurnWorkload, context_length: usize) -> WorkloadQuota {
    let cap = |target: usize| Some(fit_max_tokens_for_context(target, context_length.max(4096)));
    match workload {
        TurnWorkload::Planning => WorkloadQuota {
            enable_thinking: Some(true),
            max_tokens: cap(12_288),
        },
        TurnWorkload::Mechanical => WorkloadQuota {
            enable_thinking: Some(false),
            max_tokens: cap(4_096),
        },
        TurnWorkload::Edit => WorkloadQuota {
            enable_thinking: Some(true),
            max_tokens: cap(16_384),
        },
        TurnWorkload::Synthesis => WorkloadQuota {
            enable_thinking: Some(true),
            max_tokens: cap(16_384),
        },
    }
}

fn assemble_ordered_failover_chain(
    primary_idx: usize,
    ordered_pool_indices: &[usize],
    pool: &[(FailoverHop, usize, u64)],
    require_local_only: bool,
) -> Vec<FailoverHop> {
    let mut chain: Vec<FailoverHop> = Vec::new();
    let mut seen_aliases: HashSet<String> = HashSet::new();
    let mut seen_endpoints: HashSet<String> = HashSet::new();

    let mut try_append = |hop: &FailoverHop| {
        if require_local_only
            && !matches!(
                hop.privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )
        {
            return;
        }
        let ep_key = normalize_dedup_key(&hop.endpoint);
        if seen_aliases.contains(&hop.alias) || seen_endpoints.contains(&ep_key) {
            return;
        }
        seen_aliases.insert(hop.alias.clone());
        seen_endpoints.insert(ep_key);
        chain.push(hop.clone());
    };

    try_append(&pool[primary_idx].0);

    // Append non-loopback fallbacks in score order first, then offline loopback fallbacks so
    // the terminal hop is guaranteed to be an offline SovereignLoopback stack!
    for &idx in ordered_pool_indices {
        let hop = &pool[idx].0;
        if hop.privacy_tier != PrivacyTier::SovereignLoopback {
            try_append(hop);
        }
    }
    for &idx in ordered_pool_indices {
        let hop = &pool[idx].0;
        if hop.privacy_tier == PrivacyTier::SovereignLoopback && hop.offline_capable {
            try_append(hop);
        }
    }

    // Ensure the chain's final element is strictly offline SovereignLoopback:
    // if primary itself was SovereignLoopback and later non-loopback hops were added,
    // prune trailing non-loopback hops so a sovereign primary never degrades outward
    // to external cloud as its terminal fallback, or ensure terminal is loopback.
    while chain.len() > 1
        && chain.last().is_some_and(|last| {
            !(last.privacy_tier == PrivacyTier::SovereignLoopback && last.offline_capable)
        })
    {
        chain.pop();
    }

    chain
}

/// Validate an ordered failover chain, enforcing:
/// 1. Non-empty chain with zero alias or normalized-endpoint cycles.
/// 2. Every hop runs a neural inference engine (`!StubHarness`, `!StandbyNoServer`).
/// 3. Every hop URL passes SSRF/IMDS/userinfo checks.
/// 4. Airgap and private-role chains contain zero cloud/tunneled hops, and any
///    OpenRouter hop enforces Zero Data Retention (`zdr_enforced == true`).
/// 5. The terminal hop is strictly an offline-capable [`PrivacyTier::SovereignLoopback`] endpoint.
pub fn verify_failover_chain(
    chain: &[FailoverHop],
    require_local_only: bool,
) -> Result<FailoverVerificationReport, EnablementError> {
    if chain.is_empty() {
        return Err(EnablementError::InvalidFailoverChain {
            kind: FailoverValidationFailureKind::EmptyChain,
            detail: "failover chain cannot be empty".to_string(),
        });
    }

    let mut seen_aliases: HashSet<String> = HashSet::with_capacity(chain.len());
    let mut seen_endpoints: HashSet<String> = HashSet::with_capacity(chain.len());

    for (idx, hop) in chain.iter().enumerate() {
        let clean_ep = validate_safe_enablement_endpoint(&hop.endpoint).map_err(|e| {
            EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::UnsafeEndpointUrl,
                detail: format!("hop #{idx} ('{}'): {e}", hop.alias),
            }
        })?;

        if !hop.engine_kind.is_neural() {
            return Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::NonNeuralEngine,
                detail: format!(
                    "hop #{idx} ('{}') uses non-neural engine {:?}",
                    hop.alias, hop.engine_kind
                ),
            });
        }

        if !seen_aliases.insert(hop.alias.to_ascii_lowercase()) {
            return Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::CycleDetected,
                detail: format!("duplicate profile alias '{}' at hop #{idx}", hop.alias),
            });
        }

        let norm_ep = normalize_dedup_key(&clean_ep);
        if !seen_endpoints.insert(norm_ep) {
            return Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::CycleDetected,
                detail: format!(
                    "duplicate endpoint '{}' at hop #{idx} ('{}')",
                    redact_endpoint(&clean_ep),
                    hop.alias
                ),
            });
        }

        let actual_tier = classify_endpoint_privacy_tier(&clean_ep);
        if require_local_only
            && !matches!(
                actual_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )
        {
            return Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::PrivacyAirlockViolation,
                detail: format!(
                    "hop #{idx} ('{}', tier {:?}) violates local/LAN airlock policy",
                    hop.alias, actual_tier
                ),
            });
        }

        if is_exact_https_openrouter_origin(&clean_ep) && !hop.zdr_enforced {
            return Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::MissingOpenRouterZdr,
                detail: format!(
                    "OpenRouter hop #{idx} ('{}') must enforce Zero Data Retention (zdr_enforced=true)",
                    hop.alias
                ),
            });
        }
    }

    let last = chain.last().expect("chain is non-empty");
    let last_clean = validate_safe_enablement_endpoint(&last.endpoint)?;
    let last_tier = classify_endpoint_privacy_tier(&last_clean);
    if last_tier != PrivacyTier::SovereignLoopback || !last.offline_capable {
        return Err(EnablementError::InvalidFailoverChain {
            kind: FailoverValidationFailureKind::TerminalNotOfflineLoopback,
            detail: format!(
                "terminal failover hop '{}' ({}, tier {:?}, offline_capable={}) must be an offline SovereignLoopback endpoint",
                last.alias,
                redact_endpoint(&last_clean),
                last_tier,
                last.offline_capable
            ),
        });
    }

    Ok(FailoverVerificationReport {
        hop_count: chain.len(),
        terminal_alias: last.alias.clone(),
        terminal_endpoint: last_clean,
        terminal_privacy_tier: last_tier,
        acyclic: true,
        ends_in_offline_loopback: true,
    })
}

/// Build a verified [`WorkloadRoutingMatrix`] mapping discovered endpoints and an
/// optional planned local stack onto all 4 [`TurnWorkload`]s (`Planning`,
/// `Mechanical`, `Edit`, `Synthesis`) plus [`LocalPrivacyRole`]s (`PrivateVault`,
/// `WardenGuardrail`), verifying every generated failover chain with
/// [`verify_failover_chain`].
pub fn build_workload_routing_matrix(
    probed_endpoints: &[ProbedEnablementEndpoint],
    spawned_local_stack: Option<&LocalStackSpawnPlan>,
    policy: WorkloadRoutingPolicy,
) -> Result<WorkloadRoutingMatrix, EnablementError> {
    let mut pool: Vec<(FailoverHop, usize, u64)> = Vec::new();
    let mut seen_ep: HashSet<String> = HashSet::new();

    for p in probed_endpoints {
        if policy.airgap_lock
            && !matches!(
                p.privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )
        {
            continue;
        }
        let key = normalize_dedup_key(&p.scouted.endpoint);
        if seen_ep.insert(key) {
            pool.push((
                FailoverHop::from_probed(p),
                p.scouted
                    .context_length
                    .unwrap_or(crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH),
                p.scouted.latency_ms,
            ));
        }
    }

    if let Some(local_plan) = spawned_local_stack {
        let key = normalize_dedup_key(&local_plan.endpoint_url);
        if seen_ep.insert(key) {
            let alias = sanitize_alias(
                &format!("local_{}", local_plan.model_id),
                "local_spawned_stack",
            );
            pool.push((
                FailoverHop::from_spawn_plan(alias, local_plan),
                local_plan.context_length,
                5,
            ));
        }
    }

    if pool.is_empty() {
        return Err(EnablementError::RoutingPolicyUnsatisfied {
            role: "all_workloads".to_string(),
            reason: "no eligible discovered or spawned endpoints available under current policy"
                .to_string(),
        });
    }

    let has_offline_loopback = pool
        .iter()
        .any(|(h, _, _)| h.privacy_tier == PrivacyTier::SovereignLoopback && h.offline_capable);
    if !has_offline_loopback {
        return Err(EnablementError::RoutingPolicyUnsatisfied {
            role: "terminal_offline_loopback".to_string(),
            reason: "at least one offline SovereignLoopback endpoint (discovered or planned spawn) is required to anchor failover"
                .to_string(),
        });
    }

    let mut workloads = BTreeMap::new();
    let mut quotas = WorkloadQuotas::default();

    for kind in TurnWorkload::ALL {
        let mut indices: Vec<usize> = (0..pool.len()).collect();
        indices.sort_by(|&a, &b| {
            let score_a = score_candidate_for_turn_workload(
                &pool[a].0,
                pool[a].1,
                pool[a].2,
                kind,
                policy.prefer_sovereign_compute,
            );
            let score_b = score_candidate_for_turn_workload(
                &pool[b].0,
                pool[b].1,
                pool[b].2,
                kind,
                policy.prefer_sovereign_compute,
            );
            score_b.cmp(&score_a)
        });

        let primary_idx = indices[0];
        let chain =
            assemble_ordered_failover_chain(primary_idx, &indices, &pool, policy.airgap_lock);
        verify_failover_chain(&chain, policy.airgap_lock)?;

        let (ref primary_hop, primary_ctx, _) = pool[primary_idx];
        let quota = recommended_quota_for_workload(kind, primary_ctx);
        *quotas.get_mut(kind) = quota;

        workloads.insert(
            kind,
            WorkloadRouteBinding {
                primary_alias: primary_hop.alias.clone(),
                primary_endpoint: primary_hop.endpoint.clone(),
                primary_model: primary_hop.model.clone(),
                primary_privacy_tier: primary_hop.privacy_tier,
                recommended_quota: quota,
                failover_chain: chain,
            },
        );
    }

    let mut privacy_roles = BTreeMap::new();
    let enforce_local_private = policy.airgap_lock || policy.require_local_for_private_roles;

    for role in LocalPrivacyRole::ALL {
        let mut eligible_indices: Vec<usize> = (0..pool.len())
            .filter(|&idx| {
                !enforce_local_private
                    || matches!(
                        pool[idx].0.privacy_tier,
                        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
                    )
            })
            .collect();

        if eligible_indices.is_empty() {
            return Err(EnablementError::RoutingPolicyUnsatisfied {
                role: role.as_str().to_string(),
                reason: "airlock policy requires SovereignLoopback or PrivateLanCompute for private roles, but none were available"
                    .to_string(),
            });
        }

        eligible_indices.sort_by(|&a, &b| {
            let score_a = score_candidate_for_privacy_role(&pool[a].0, pool[a].1, pool[a].2, role);
            let score_b = score_candidate_for_privacy_role(&pool[b].0, pool[b].1, pool[b].2, role);
            score_b.cmp(&score_a)
        });

        let primary_idx = eligible_indices[0];
        let chain = assemble_ordered_failover_chain(
            primary_idx,
            &eligible_indices,
            &pool,
            enforce_local_private,
        );
        verify_failover_chain(&chain, enforce_local_private)?;

        let (ref primary_hop, primary_ctx, _) = pool[primary_idx];
        let role_quota = WorkloadQuota {
            enable_thinking: Some(role == LocalPrivacyRole::PrivateVault),
            max_tokens: Some(fit_max_tokens_for_context(
                if role == LocalPrivacyRole::WardenGuardrail {
                    2_048
                } else {
                    8_192
                },
                primary_ctx,
            )),
        };

        privacy_roles.insert(
            role,
            WorkloadRouteBinding {
                primary_alias: primary_hop.alias.clone(),
                primary_endpoint: primary_hop.endpoint.clone(),
                primary_model: primary_hop.model.clone(),
                primary_privacy_tier: primary_hop.privacy_tier,
                recommended_quota: role_quota,
                failover_chain: chain,
            },
        );
    }

    Ok(WorkloadRoutingMatrix {
        policy,
        workloads,
        privacy_roles,
        quotas,
    })
}

// ============================================================================
// 5. Unified 1-Turn Enablement Orchestrator Entry Point
// ============================================================================

/// Complete 1-turn orchestration report combining discovery, local stack planning,
/// verified workload routing, and optional atomic zero-secret `selfware.toml` registration.
#[derive(Debug, Clone)]
pub struct OneTurnEnablementOutcome {
    /// Discovery radar plan (including skipped/blocked audit entries).
    pub radar_plan: EnablementRadarPlan,
    /// Live-verified reachable endpoints.
    pub probed_endpoints: Vec<ProbedEnablementEndpoint>,
    /// Hardware-fitted local inference stack spawn plan (when computed as sovereign anchor).
    pub local_spawn_plan: Option<LocalStackSpawnPlan>,
    /// Verified workload & privacy routing matrix with acyclic offline-loopback failover.
    pub routing_matrix: WorkloadRoutingMatrix,
    /// Optional `selfware.toml` registration receipt (with `.bak` snapshot path for 1-call rollback).
    pub toml_receipt: Option<TomlRegistrationReceipt>,
}

/// Execute the full 1-Turn Endpoint & Local-Stack Enablement pipeline:
/// 1. Build multi-tier discovery radar plan ([`build_enablement_radar_plan`]).
/// 2. Probe live endpoints with strict per-origin API-key isolation ([`probe_enablement_candidates_async`]).
/// 3. Ensure an offline sovereign loopback anchor via [`plan_local_inference_stack_spawn`] when no loopback server is already live.
/// 4. Build and verify the workload routing matrix and failover chains ([`build_workload_routing_matrix`]).
/// 5. Optionally persist the primary selected profile + workload quotas atomically to `persist_toml_path` with zero plaintext secrets ([`register_enabled_endpoint_toml`]).
pub async fn orchestrate_one_turn_enablement_async(
    radar_input: &EnablementRadarInput,
    local_spawn_input: Option<&LocalStackSpawnInput>,
    routing_policy: WorkloadRoutingPolicy,
    probe_timeout: Duration,
    persist_toml_path: Option<&Path>,
) -> Result<OneTurnEnablementOutcome, EnablementError> {
    let radar_plan = build_enablement_radar_plan(radar_input);
    let probed_endpoints =
        probe_enablement_candidates_async(&radar_plan, &radar_input.credentials, probe_timeout)
            .await;

    let already_has_loopback = probed_endpoints
        .iter()
        .any(|e| e.privacy_tier == PrivacyTier::SovereignLoopback);

    let local_spawn_plan = match local_spawn_input {
        Some(spawn_in) if !already_has_loopback => {
            Some(plan_local_inference_stack_spawn(spawn_in)?)
        }
        Some(spawn_in) => plan_local_inference_stack_spawn(spawn_in).ok(),
        None => None,
    };

    let routing_matrix = build_workload_routing_matrix(
        &probed_endpoints,
        local_spawn_plan.as_ref(),
        routing_policy,
    )?;

    let toml_receipt = if let Some(cfg_path) = persist_toml_path {
        let planning_route = routing_matrix
            .workloads
            .get(&TurnWorkload::Planning)
            .expect("all 4 TurnWorkloads populated");

        let mut assigned_for_primary = Vec::new();
        for kind in TurnWorkload::ALL {
            if let Some(route) = routing_matrix.workloads.get(&kind) {
                if route.primary_alias == planning_route.primary_alias {
                    assigned_for_primary.push(kind);
                }
            }
        }

        let reg = if let Some(probed) = probed_endpoints
            .iter()
            .find(|p| p.alias == planning_route.primary_alias)
        {
            let mut r = EndpointTomlRegistration::from_probed(probed, true);
            r.workload_quotas = Some(routing_matrix.quotas);
            r.assigned_workloads = assigned_for_primary;
            r
        } else if let Some(ref spawn_plan) = local_spawn_plan {
            EndpointTomlRegistration {
                alias: planning_route.primary_alias.clone(),
                set_as_primary: true,
                endpoint: spawn_plan.endpoint_url.clone(),
                model: spawn_plan.model_id.clone(),
                context_length: spawn_plan.context_length.max(4096),
                max_tokens: fit_max_tokens_for_context(8_192, spawn_plan.context_length.max(4096)),
                temperature: 0.2,
                modalities: vec!["text".to_string()],
                native_function_calling: Some(true),
                credential_ref: CredentialReference::None,
                enforce_openrouter_zdr: false,
                extra_body: None,
                workload_quotas: Some(routing_matrix.quotas),
                assigned_workloads: assigned_for_primary,
            }
        } else {
            return Err(EnablementError::RoutingPolicyUnsatisfied {
                role: "toml_registration".to_string(),
                reason: "selected primary route did not match any probed or planned endpoint"
                    .to_string(),
            });
        };

        Some(register_enabled_endpoint_toml(cfg_path, &reg)?)
    } else {
        None
    };

    Ok(OneTurnEnablementOutcome {
        radar_plan,
        probed_endpoints,
        local_spawn_plan,
        routing_matrix,
        toml_receipt,
    })
}

// ============================================================================
// Hermetic Unit Test Suite (>= 24 tests, local `127.0.0.1:0` mocks + `TempDir`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ModelProfile;
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sample_memory_snapshot(
        available_mb: u64,
        total_mb: u64,
        measured: bool,
    ) -> BootMemorySnapshot {
        BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: available_mb,
            system_total_mb: total_mb,
            measured,
        }
    }

    fn sample_credentials() -> EnablementCredentials {
        EnablementCredentials {
            openrouter_api_key: Some(Zeroizing::new(
                "sk-or-v1-test-openrouter-secret-9999".into(),
            )),
            hf_token: Some(Zeroizing::new("hf_TestHuggingFaceToken9999".into())),
            local_api_key: Some(Zeroizing::new("local-lan-key-42".into())),
        }
    }

    /// Spawn a local single- or multi-request mock HTTP server bound strictly to `127.0.0.1:0`,
    /// recording received request headers for per-origin credential isolation assertions.
    async fn spawn_mock_openai_server(
        models_body: Value,
        health_body: Value,
        status_line: &'static str,
    ) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback ephemeral port");
        let port = listener.local_addr().unwrap().port();
        let captured_requests = Arc::new(Mutex::new(Vec::new()));
        let captured_clone = Arc::clone(&captured_requests);

        let handle = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(0) | Err(_) => continue,
                    Ok(n) => n,
                };
                let req_text = String::from_utf8_lossy(&buf[..n]).to_string();
                captured_clone.lock().unwrap().push(req_text.clone());

                let first_line = req_text.lines().next().unwrap_or("");
                let payload = if first_line.contains("/health") {
                    health_body.to_string()
                } else {
                    models_body.to_string()
                };
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });

        (
            format!("http://127.0.0.1:{port}/v1"),
            captured_requests,
            handle,
        )
    }

    #[test]
    fn test_01_radar_plan_includes_all_six_loopback_local_stacks_in_priority_order() {
        let plan = build_enablement_radar_plan(&EnablementRadarInput::default());
        let endpoints: Vec<&str> = plan
            .candidates
            .iter()
            .map(|c| c.endpoint.as_str())
            .collect();
        assert_eq!(
            endpoints,
            vec![
                "http://127.0.0.1:8787/v1",
                "http://127.0.0.1:11434/v1",
                "http://127.0.0.1:1234/v1",
                "http://127.0.0.1:8080/v1",
                "http://127.0.0.1:8000/v1",
                "http://127.0.0.1:30000/v1",
            ]
        );
        assert!(plan
            .candidates
            .iter()
            .all(|c| c.privacy_tier == PrivacyTier::SovereignLoopback
                && c.discovery_tier == DiscoveryTier::LoopbackLocalStack
                && c.credential_slot == IsolatedCredentialSlot::LocalComputeKey));
    }

    #[test]
    fn test_02_radar_plan_discovers_rfc1918_and_tailscale_lan_peers() {
        let mut cfg = Config::default();
        cfg.models.insert(
            "dgx_spark".to_string(),
            ModelProfile {
                endpoint: "http://192.168.50.10:8000/v1".to_string(),
                model: "Qwen/Qwen3-32B".to_string(),
                context_length: 65_536,
                ..Default::default()
            },
        );
        let input = EnablementRadarInput {
            config: Some(cfg),
            scout_endpoints_env: Some(
                "http://10.42.0.15:30000/v1, https://mac-studio.tailnet.ts.net/v1, http://100.88.12.4:11434/v1"
                    .to_string(),
            ),
            ..Default::default()
        };
        let plan = build_enablement_radar_plan(&input);
        let lan_peers: Vec<&EnablementRadarCandidate> = plan
            .candidates
            .iter()
            .filter(|c| c.discovery_tier == DiscoveryTier::PrivateLanPeer)
            .collect();
        assert_eq!(lan_peers.len(), 4);
        assert!(lan_peers
            .iter()
            .all(|c| c.privacy_tier == PrivacyTier::PrivateLanCompute));
    }

    #[test]
    fn test_03_radar_plan_gates_openrouter_on_airgap_consent_and_key() {
        // 1. Consent + Key + No Airgap => OpenRouter included
        let enabled = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: false,
            cloud_consent_granted: true,
            credentials: sample_credentials(),
            ..Default::default()
        });
        assert!(enabled
            .candidates
            .iter()
            .any(|c| c.endpoint == OPENROUTER_API_BASE_URL));

        // 2. Airgap lock => OpenRouter excluded
        let airgapped = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: true,
            cloud_consent_granted: true,
            credentials: sample_credentials(),
            ..Default::default()
        });
        assert!(!airgapped
            .candidates
            .iter()
            .any(|c| c.endpoint == OPENROUTER_API_BASE_URL));
        assert!(airgapped
            .skipped
            .iter()
            .any(|s| s.target == OPENROUTER_API_BASE_URL && s.reason_code == "airgap_locked"));

        // 3. No consent => OpenRouter excluded
        let unconsented = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: false,
            cloud_consent_granted: false,
            credentials: sample_credentials(),
            ..Default::default()
        });
        assert!(!unconsented
            .candidates
            .iter()
            .any(|c| c.endpoint == OPENROUTER_API_BASE_URL));
        assert!(unconsented.skipped.iter().any(|s| {
            s.target == OPENROUTER_API_BASE_URL && s.reason_code == "missing_cloud_consent"
        }));

        // 4. Missing OPENROUTER_API_KEY => OpenRouter excluded
        let keyless = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: false,
            cloud_consent_granted: true,
            credentials: EnablementCredentials::default(),
            ..Default::default()
        });
        assert!(!keyless
            .candidates
            .iter()
            .any(|c| c.endpoint == OPENROUTER_API_BASE_URL));
        assert!(keyless
            .skipped
            .iter()
            .any(|s| s.target == OPENROUTER_API_BASE_URL && s.reason_code == "missing_api_key"));
    }

    #[test]
    fn test_04_radar_plan_enforces_openrouter_zdr_headers_and_provider_deny_body() {
        let plan = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: false,
            cloud_consent_granted: true,
            credentials: sample_credentials(),
            ..Default::default()
        });
        let or_cand = plan
            .candidates
            .iter()
            .find(|c| c.endpoint == OPENROUTER_API_BASE_URL)
            .expect("OpenRouter candidate present");
        assert!(or_cand.zdr_enforced);
        assert_eq!(
            or_cand
                .required_headers
                .get("X-OpenRouter-Data-Collection")
                .map(String::as_str),
            Some("deny")
        );
        let extra = or_cand
            .required_extra_body
            .as_ref()
            .expect("extra_body set");
        assert_eq!(
            extra.get("provider"),
            Some(&json!({"data_collection": "deny"}))
        );
    }

    #[test]
    fn test_05_radar_plan_gates_huggingface_router_on_consent_airgap_and_token() {
        let plan = build_enablement_radar_plan(&EnablementRadarInput {
            airgap_lock: false,
            cloud_consent_granted: true,
            credentials: sample_credentials(),
            hf_router_model: Some("Qwen/Qwen3-32B".to_string()),
            ..Default::default()
        });
        let hf = plan
            .candidates
            .iter()
            .find(|c| c.endpoint == HUGGINGFACE_ROUTER_BASE_URL)
            .expect("HuggingFace Router candidate present");
        assert_eq!(
            hf.credential_slot,
            IsolatedCredentialSlot::HuggingFaceRouterToken
        );
        assert_eq!(hf.preferred_model.as_deref(), Some("Qwen/Qwen3-32B"));
    }

    #[test]
    fn test_06_radar_plan_blocks_imds_link_local_and_userinfo_endpoints() {
        let hostile_inputs = [
            "http://169.254.169.254/latest/meta-data",
            "http://169.254.170.2/v1",
            "http://100.100.100.200/latest/meta-data",
            "http://[fd00:ec2::254]/latest/meta-data",
            "http://[::ffff:169.254.169.254]/v1",
            "http://metadata.google.internal/computeMetadata/v1",
            "http://admin:secret@127.0.0.1:8000/v1",
            "https://openrouter.ai/api/v1?api_key=leak",
            "ftp://127.0.0.1:8000/v1",
        ];
        for url in hostile_inputs {
            assert!(
                validate_safe_enablement_endpoint(url).is_err(),
                "expected hostile endpoint to be blocked: {url}"
            );
        }

        let plan = build_enablement_radar_plan(&EnablementRadarInput {
            scout_endpoints_env: Some(hostile_inputs.join(",")),
            ..Default::default()
        });
        assert_eq!(
            plan.skipped
                .iter()
                .filter(|s| s.reason_code == "blocked_imds_or_unsafe_url")
                .count(),
            hostile_inputs.len()
        );
    }

    #[test]
    fn test_07_per_origin_api_key_isolation_openrouter_exact_https_host_only() {
        let creds = sample_credentials();
        let (slot, key) =
            resolve_isolated_api_key_for_origin("https://openrouter.ai/api/v1", &creds).unwrap();
        assert_eq!(slot, IsolatedCredentialSlot::OpenRouterKey);
        assert_eq!(
            key.unwrap().as_str(),
            "sk-or-v1-test-openrouter-secret-9999"
        );

        // Downgrade HTTP, lookalike domains, subdomains, and localhost MUST NOT receive OPENROUTER_API_KEY.
        for forbidden in [
            "http://openrouter.ai/api/v1",
            "https://openrouter.ai:8443/api/v1",
            "https://openrouter.ai.evil.example/api/v1",
            "https://api.openrouter.ai/api/v1",
            "https://evilopenrouter.ai/api/v1",
            "https://router.huggingface.co/v1",
            "http://127.0.0.1:8000/v1",
        ] {
            let (f_slot, f_key) = resolve_isolated_api_key_for_origin(forbidden, &creds).unwrap();
            assert_ne!(
                f_slot,
                IsolatedCredentialSlot::OpenRouterKey,
                "OPENROUTER_API_KEY leaked to {forbidden}"
            );
            if let Some(k) = f_key {
                assert_ne!(k.as_str(), "sk-or-v1-test-openrouter-secret-9999");
            }
        }
    }

    #[test]
    fn test_08_per_origin_api_key_isolation_hf_token_exact_router_only() {
        let creds = sample_credentials();
        let (slot, key) =
            resolve_isolated_api_key_for_origin("https://router.huggingface.co/v1", &creds)
                .unwrap();
        assert_eq!(slot, IsolatedCredentialSlot::HuggingFaceRouterToken);
        assert_eq!(key.unwrap().as_str(), "hf_TestHuggingFaceToken9999");

        for forbidden in [
            "http://router.huggingface.co/v1",
            "https://router.huggingface.co:8443/v1",
            "https://huggingface.co/v1",
            "https://router.huggingface.co.attacker.io/v1",
            "https://openrouter.ai/api/v1",
            "http://192.168.1.25:8000/v1",
        ] {
            let (f_slot, f_key) = resolve_isolated_api_key_for_origin(forbidden, &creds).unwrap();
            assert_ne!(
                f_slot,
                IsolatedCredentialSlot::HuggingFaceRouterToken,
                "HF_TOKEN leaked to {forbidden}"
            );
            if let Some(k) = f_key {
                assert_ne!(k.as_str(), "hf_TestHuggingFaceToken9999");
            }
        }
    }

    #[test]
    fn test_09_per_origin_api_key_isolation_local_key_restricted_to_loopback_and_lan() {
        let creds = sample_credentials();
        for allowed in [
            "http://127.0.0.1:8000/v1",
            "http://localhost:11434/v1",
            "http://192.168.1.50:8000/v1",
            "http://100.90.1.2:30000/v1",
            "https://rig.tailnet.ts.net/v1",
        ] {
            let (slot, key) = resolve_isolated_api_key_for_origin(allowed, &creds).unwrap();
            assert_eq!(slot, IsolatedCredentialSlot::LocalComputeKey);
            assert_eq!(key.unwrap().as_str(), "local-lan-key-42");
        }

        // Tunneled and external cloud endpoints NEVER receive SELFWARE_LOCAL_API_KEY.
        for external in [
            "https://demo.ngrok-free.app/v1",
            "https://tunnel.trycloudflare.com/v1",
            "https://api.openai.com/v1",
        ] {
            let (slot, key) = resolve_isolated_api_key_for_origin(external, &creds).unwrap();
            assert_eq!(slot, IsolatedCredentialSlot::None);
            assert!(key.is_none());
        }

        // Alibaba Cloud IMDS (100.100.100.200 inside CGNAT) and AWS IMDS (169.254.169.254) fail closed!
        assert!(resolve_isolated_api_key_for_origin("http://100.100.100.200/v1", &creds).is_err());
        assert!(resolve_isolated_api_key_for_origin("http://169.254.169.254/v1", &creds).is_err());
    }

    #[test]
    fn test_10_credentials_debug_redacts_all_secret_values() {
        let creds = sample_credentials();
        let dbg_str = format!("{creds:?}");
        assert!(!dbg_str.contains("sk-or-v1"));
        assert!(!dbg_str.contains("hf_Test"));
        assert!(!dbg_str.contains("local-lan-key-42"));
        assert!(dbg_str.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn test_11_async_probe_discovers_live_mock_server_and_enforces_header_isolation() {
        let (mock_url, captured, handle) = spawn_mock_openai_server(
            json!({
                "object": "list",
                "data": [{
                    "id": "Qwen/Qwen3-Coder-32B",
                    "owned_by": "vllm",
                    "max_model_len": 65536
                }]
            }),
            json!({"status": "ok"}),
            "200 OK",
        )
        .await;

        let creds = sample_credentials();
        let plan = EnablementRadarPlan {
            airgap_lock: false,
            cloud_consent_granted: true,
            candidates: vec![EnablementRadarCandidate {
                alias: "mock_local_vllm".to_string(),
                provider: "Mock Local vLLM".to_string(),
                endpoint: mock_url.clone(),
                discovery_tier: DiscoveryTier::LoopbackLocalStack,
                privacy_tier: PrivacyTier::SovereignLoopback,
                expected_backend: BackendType::Unknown,
                preferred_model: None,
                context_hint: None,
                // Deliberately mislabel slot as OpenRouterKey to verify probe re-derives origin isolation!
                credential_slot: IsolatedCredentialSlot::OpenRouterKey,
                required_headers: BTreeMap::new(),
                required_extra_body: None,
                zdr_enforced: false,
            }],
            skipped: Vec::new(),
        };

        let found = probe_enablement_candidates_async(&plan, &creds, Duration::from_secs(2)).await;
        handle.abort();

        assert_eq!(found.len(), 1);
        let ep = &found[0];
        assert_eq!(ep.scouted.model, "Qwen/Qwen3-Coder-32B");
        assert_eq!(ep.scouted.context_length, Some(65_536));
        assert_eq!(ep.backend_type, BackendType::Vllm);
        assert_eq!(ep.privacy_tier, PrivacyTier::SovereignLoopback);
        assert_eq!(ep.credential_slot, IsolatedCredentialSlot::LocalComputeKey);

        let raw_reqs = captured.lock().unwrap().join("\n");
        assert!(raw_reqs.contains("Bearer local-lan-key-42"));
        assert!(!raw_reqs.contains("sk-or-v1"));
        assert!(!raw_reqs.contains("hf_Test"));
    }

    #[tokio::test]
    async fn test_12_async_probe_rejects_stub_harness_and_503_endpoints() {
        let (stub_url, _, stub_handle) = spawn_mock_openai_server(
            json!({
                "object": "list",
                "is_stub": true,
                "neural_inference": false,
                "data": [{"id": "boot-assistant", "is_stub": true}]
            }),
            json!({"status": "ok", "is_stub": true, "neural_inference": false}),
            "200 OK",
        )
        .await;

        let (err_url, _, err_handle) = spawn_mock_openai_server(
            json!({"error": "unavailable"}),
            json!({"status": "error"}),
            "503 Service Unavailable",
        )
        .await;

        let plan = EnablementRadarPlan {
            airgap_lock: false,
            cloud_consent_granted: false,
            candidates: vec![
                EnablementRadarCandidate {
                    alias: "stub_srv".to_string(),
                    provider: "Stub".to_string(),
                    endpoint: stub_url,
                    discovery_tier: DiscoveryTier::LoopbackLocalStack,
                    privacy_tier: PrivacyTier::SovereignLoopback,
                    expected_backend: BackendType::LlamaServer,
                    preferred_model: None,
                    context_hint: None,
                    credential_slot: IsolatedCredentialSlot::None,
                    required_headers: BTreeMap::new(),
                    required_extra_body: None,
                    zdr_enforced: false,
                },
                EnablementRadarCandidate {
                    alias: "err_srv".to_string(),
                    provider: "Err503".to_string(),
                    endpoint: err_url,
                    discovery_tier: DiscoveryTier::LoopbackLocalStack,
                    privacy_tier: PrivacyTier::SovereignLoopback,
                    expected_backend: BackendType::Vllm,
                    preferred_model: None,
                    context_hint: None,
                    credential_slot: IsolatedCredentialSlot::None,
                    required_headers: BTreeMap::new(),
                    required_extra_body: None,
                    zdr_enforced: false,
                },
            ],
            skipped: Vec::new(),
        };

        let found = probe_enablement_candidates_async(
            &plan,
            &EnablementCredentials::default(),
            Duration::from_secs(2),
        )
        .await;
        stub_handle.abort();
        err_handle.abort();

        assert!(
            found.is_empty(),
            "StubHarness and HTTP 503 endpoints must never be reported as live neural endpoints"
        );
    }

    #[tokio::test]
    async fn test_13_async_probe_detects_inprocess_rust_native_server_telemetry() {
        let (native_url, _, handle) = spawn_mock_openai_server(
            json!({
                "object": "list",
                "data": [{
                    "id": "functiongemma-270m-it",
                    "owned_by": NATIVE_ENGINE_LABEL,
                    "context_length": 32768
                }]
            }),
            json!({
                "status": "ok",
                "engine": NATIVE_ENGINE_LABEL,
                "neural_inference": true,
                "is_stub": false,
                "model": "functiongemma-270m-it"
            }),
            "200 OK",
        )
        .await;

        let plan = EnablementRadarPlan {
            airgap_lock: true,
            cloud_consent_granted: false,
            candidates: vec![EnablementRadarCandidate {
                alias: "native_fg".to_string(),
                provider: "InProcessRust".to_string(),
                endpoint: native_url,
                discovery_tier: DiscoveryTier::LoopbackLocalStack,
                privacy_tier: PrivacyTier::SovereignLoopback,
                expected_backend: BackendType::LlamaServer,
                preferred_model: None,
                context_hint: None,
                credential_slot: IsolatedCredentialSlot::None,
                required_headers: BTreeMap::new(),
                required_extra_body: None,
                zdr_enforced: false,
            }],
            skipped: Vec::new(),
        };

        let found = probe_enablement_candidates_async(
            &plan,
            &EnablementCredentials::default(),
            Duration::from_secs(2),
        )
        .await;
        handle.abort();

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].engine_kind, EngineKind::InProcessRust);
        assert!(found[0].health_endpoint_verified);
    }

    #[test]
    fn test_14_spawn_plan_in_process_rust_zero_binary_with_4bit_kv_on_8gib_host() {
        let tmp = TempDir::new().unwrap();
        let mem = sample_memory_snapshot(5_200, 8_192, true);
        let input = LocalStackSpawnInput::from_snapshot(
            mem,
            InstalledLocalRuntimes::default(),
            tmp.path().to_path_buf(),
        );

        let plan = plan_local_inference_stack_spawn(&input).expect("8 GiB host admits local stack");
        assert_eq!(plan.engine_kind, EngineKind::InProcessRust);
        assert!(plan.executable.is_none());
        assert!(plan.native_server_config.as_ref().unwrap().prefix_cache);
        assert!(
            plan.use_4bit_kv_cache,
            "<= 8 GiB host must enforce 4-bit KV cache"
        );
        assert_eq!(
            plan.env.get("SELFWARE_KV_PRECISION").map(String::as_str),
            Some("q4_0")
        );
        assert_eq!(plan.bind_host, "127.0.0.1");
        assert_eq!(plan.bind_port, 8787);
        assert_eq!(plan.endpoint_url, "http://127.0.0.1:8787/v1");
        assert_eq!(plan.health_url, "http://127.0.0.1:8787/health");
        assert_eq!(plan.models_url, "http://127.0.0.1:8787/v1/models");
        assert!(plan.admission.admitted);
        assert!(
            plan.admission.model_mb + plan.admission.kv_mb + plan.admission.headroom_mb
                <= plan.admission.available_ram_mb
        );
    }

    #[test]
    fn test_15_spawn_plan_llama_server_argv_4bit_kv_ple_mmap_and_mmproj() {
        let tmp = TempDir::new().unwrap();
        let ple_path = tmp.path().join("gemma4_ple_ngram.mmap");
        let mmproj_path = tmp.path().join("mmproj-f16.gguf");
        std::fs::write(&mmproj_path, vec![0u8; 4 * 1024 * 1024]).unwrap();

        let runtimes = InstalledLocalRuntimes {
            llama_server: Some(PathBuf::from("/usr/local/bin/llama-server")),
            ..Default::default()
        };
        let mut input = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(6_800, 8_192, true),
            runtimes,
            tmp.path().to_path_buf(),
        );
        input.preferred_runtime = Some(LocalRuntimePreference::LlamaServer);
        input.model_id_or_path = Some("lfm3-1.7b-gsq-1gb".to_string());
        input.bind_port = Some(8090);
        input.ple_ngram_mmap_path = Some(ple_path.clone());
        input.mmproj_path = Some(mmproj_path.clone());

        let plan = plan_local_inference_stack_spawn(&input).expect("llama-server spawn plan");
        assert_eq!(plan.engine_kind, EngineKind::ManagedLlamaUpstream);
        assert_eq!(
            plan.executable.as_deref(),
            Some(Path::new("/usr/local/bin/llama-server"))
        );
        assert!(plan.use_4bit_kv_cache);
        assert_eq!(plan.health_url, "http://127.0.0.1:8090/health");
        assert_eq!(plan.models_url, "http://127.0.0.1:8090/v1/models");

        let args = &plan.argv;
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
        assert!(args.windows(2).any(|w| w == ["--port", "8090"]));
        assert!(args.windows(2).any(|w| w == ["-ctk", "q4_0"]));
        assert!(args.windows(2).any(|w| w == ["-ctv", "q4_0"]));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--ple" && w[1] == ple_path.to_string_lossy()));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--mmproj" && w[1] == mmproj_path.to_string_lossy()));
    }

    #[test]
    fn test_16_spawn_plan_high_ram_host_uses_8bit_kv_and_tier4_inkling() {
        let tmp = TempDir::new().unwrap();
        let runtimes = InstalledLocalRuntimes {
            llama_server: Some(PathBuf::from("/opt/bin/llama-server")),
            ..Default::default()
        };
        let mut input = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(24_576, 32_768, true),
            runtimes,
            tmp.path().to_path_buf(),
        );
        input.preferred_runtime = Some(LocalRuntimePreference::LlamaServer);

        let plan = plan_local_inference_stack_spawn(&input).expect("32 GiB host plan");
        assert_eq!(plan.model_id, INKLING_2_MINI_MODEL_ID);
        assert!(
            !plan.use_4bit_kv_cache,
            "> 8 GiB host at 32k ctx uses q8_0 KV"
        );
        assert!(plan.argv.windows(2).any(|w| w == ["-ctk", "q8_0"]));
        assert_eq!(
            plan.env.get("LLAMA_ARG_SWA_FULL").map(String::as_str),
            Some("0")
        );
    }

    #[test]
    fn test_17_spawn_plan_apple_silicon_mlx_and_ollama_runtime_variants() {
        let tmp = TempDir::new().unwrap();
        let runtimes = InstalledLocalRuntimes {
            mlx_lm_server: Some(PathBuf::from("/opt/homebrew/bin/mlx_lm.server")),
            ollama: Some(PathBuf::from("/usr/local/bin/ollama")),
            ..Default::default()
        };

        // MLX on macOS arm64 (8 GiB host => --kv-bits 4)
        let mut mlx_in = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(6_144, 8_192, true),
            runtimes.clone(),
            tmp.path().to_path_buf(),
        );
        mlx_in.platform_os = "macos".to_string();
        mlx_in.platform_arch = "aarch64".to_string();
        mlx_in.preferred_runtime = Some(LocalRuntimePreference::MlxLmServer);
        mlx_in.model_id_or_path = Some("mlx-community/Qwen3-4B-4bit".to_string());
        mlx_in.model_weights_mb_override = Some(2_400);

        let mlx_plan = plan_local_inference_stack_spawn(&mlx_in).expect("MLX plan");
        assert!(mlx_plan
            .argv
            .windows(2)
            .any(|w| w == ["--host", "127.0.0.1"]));
        assert!(mlx_plan.argv.windows(2).any(|w| w == ["--kv-bits", "4"]));
        assert_eq!(mlx_plan.endpoint_url, "http://127.0.0.1:8080/v1");

        // MLX on Linux x86_64 => rejected with RuntimeUnavailable
        let mut bad_mlx = mlx_in.clone();
        bad_mlx.platform_os = "linux".to_string();
        bad_mlx.platform_arch = "x86_64".to_string();
        assert!(matches!(
            plan_local_inference_stack_spawn(&bad_mlx),
            Err(EnablementError::RuntimeUnavailable { .. })
        ));

        // Ollama on 8 GiB host => OLLAMA_HOST=127.0.0.1:11434 and OLLAMA_KV_CACHE_TYPE=q4_0
        let mut ollama_in = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(6_144, 8_192, true),
            runtimes,
            tmp.path().to_path_buf(),
        );
        ollama_in.preferred_runtime = Some(LocalRuntimePreference::Ollama);
        ollama_in.model_id_or_path = Some("qwen3:4b".to_string());
        ollama_in.model_weights_mb_override = Some(2_500);
        let ollama_plan = plan_local_inference_stack_spawn(&ollama_in).expect("Ollama plan");
        assert_eq!(ollama_plan.argv, vec!["serve"]);
        assert_eq!(
            ollama_plan.env.get("OLLAMA_HOST").map(String::as_str),
            Some("127.0.0.1:11434")
        );
        assert_eq!(
            ollama_plan
                .env
                .get("OLLAMA_KV_CACHE_TYPE")
                .map(String::as_str),
            Some("q4_0")
        );
    }

    #[test]
    fn test_18_spawn_plan_rejects_memory_overcommit_and_unmeasured_memory() {
        let tmp = TempDir::new().unwrap();

        // 1. Unmeasured memory fails closed
        let unmeasured_in = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(16_384, 32_768, false),
            InstalledLocalRuntimes::default(),
            tmp.path().to_path_buf(),
        );
        assert!(matches!(
            plan_local_inference_stack_spawn(&unmeasured_in),
            Err(EnablementError::UnmeasuredMemory { .. })
        ));

        // 2. Overcommit fails closed (`model_mb + kv_mb + headroom_mb > available_ram_mb`)
        let mut overcommit_in = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(4_096, 8_192, true),
            InstalledLocalRuntimes::default(),
            tmp.path().to_path_buf(),
        );
        overcommit_in.model_id_or_path = Some(BONSAI_27B_MODEL_ID.to_string());
        match plan_local_inference_stack_spawn(&overcommit_in) {
            Err(EnablementError::MemoryAdmissionFailed(adm)) => {
                assert!(!adm.admitted);
                assert!(adm.total_required_mb > adm.available_ram_mb);
            }
            other => panic!("expected MemoryAdmissionFailed, got {other:?}"),
        }
    }

    #[test]
    fn test_19_toml_register_creates_valid_selfware_toml_with_zero_plaintext_secrets() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");

        let reg = EndpointTomlRegistration {
            alias: "openrouter_zdr".to_string(),
            set_as_primary: true,
            endpoint: OPENROUTER_API_BASE_URL.to_string(),
            model: DEFAULT_OPENROUTER_ENABLEMENT_MODEL.to_string(),
            context_length: 131_072,
            max_tokens: 16_384,
            temperature: 0.7,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::EnvVar("OPENROUTER_API_KEY".to_string()),
            enforce_openrouter_zdr: true,
            extra_body: None,
            workload_quotas: None,
            assigned_workloads: vec![TurnWorkload::Planning, TurnWorkload::Synthesis],
        };

        let receipt = register_enabled_endpoint_toml(&cfg_path, &reg).expect("TOML registered");
        assert!(!receipt.existed_before);
        assert!(receipt.backup_path.is_file());

        let disk_toml = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(disk_toml.contains("[models.openrouter_zdr]"));
        assert!(disk_toml.contains("api_key_env = \"OPENROUTER_API_KEY\""));
        assert!(disk_toml.contains("data_collection = \"deny\""));
        assert!(!disk_toml.contains("sk-or-"));
        assert!(!disk_toml.contains("\napi_key ="));
        Config::validate_generated_toml(&disk_toml).expect("valid Config TOML");
    }

    #[test]
    fn test_20_toml_register_supports_os_keyring_reference_and_workload_quotas() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");

        let quotas = WorkloadQuotas {
            planning: WorkloadQuota {
                enable_thinking: Some(true),
                max_tokens: Some(8_192),
            },
            mechanical: WorkloadQuota {
                enable_thinking: Some(false),
                max_tokens: Some(4_096),
            },
            edit: WorkloadQuota {
                enable_thinking: Some(true),
                max_tokens: Some(12_288),
            },
            synthesis: WorkloadQuota {
                enable_thinking: Some(true),
                max_tokens: Some(12_288),
            },
        };

        let reg = EndpointTomlRegistration {
            alias: "hf_coder".to_string(),
            set_as_primary: true,
            endpoint: HUGGINGFACE_ROUTER_BASE_URL.to_string(),
            model: "Qwen/Qwen3-Coder-30B-A3B-Instruct".to_string(),
            context_length: 65_536,
            max_tokens: 16_384,
            temperature: 0.6,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::OsKeyring {
                account: "https://router.huggingface.co:443".to_string(),
            },
            enforce_openrouter_zdr: false,
            extra_body: None,
            workload_quotas: Some(quotas),
            assigned_workloads: vec![TurnWorkload::Edit],
        };

        let receipt = register_enabled_endpoint_toml(&cfg_path, &reg).expect("keyring + workloads");
        assert!(receipt.rendered_toml.contains(
            "api_key_keyring = \"keyring://selfware-api-key/https://router.huggingface.co:443\""
        ));
        assert!(receipt.rendered_toml.contains("[workloads.planning]"));
        assert!(receipt.rendered_toml.contains("[workloads.mechanical]"));
        Config::validate_generated_toml(&receipt.rendered_toml)
            .expect("WorkloadQuotas deny_unknown_fields satisfied");
    }

    #[test]
    fn test_21_toml_register_merges_into_existing_toml_preserving_unrelated_sections() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");
        let initial = r#"endpoint = "http://127.0.0.1:8787/v1"
model = "boot-assistant"
context_length = 32768
max_tokens = 4096
temperature = 0.2

[ui]
theme = "ocean"

[models.existing_lan]
endpoint = "http://192.168.1.99:8000/v1"
model = "Qwen/Qwen3-8B"
context_length = 32768
max_tokens = 8192
"#;
        std::fs::write(&cfg_path, initial).unwrap();

        let reg = EndpointTomlRegistration {
            alias: "local_lfm3".to_string(),
            set_as_primary: false,
            endpoint: "http://127.0.0.1:8080/v1".to_string(),
            model: "lfm3-1.7b-gsq-1gb".to_string(),
            context_length: 65_536,
            max_tokens: 8_192,
            temperature: 0.1,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::None,
            enforce_openrouter_zdr: false,
            extra_body: None,
            workload_quotas: None,
            assigned_workloads: vec![TurnWorkload::Mechanical],
        };

        let receipt = register_enabled_endpoint_toml(&cfg_path, &reg).expect("merged TOML");
        assert!(receipt.existed_before);
        let merged = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(merged.contains("theme = \"ocean\""));
        assert!(merged.contains("[models.existing_lan]"));
        assert!(merged.contains("[models.local_lfm3]"));
        assert!(merged.contains("model = \"boot-assistant\""));
    }

    #[test]
    fn test_22_toml_register_fails_closed_on_raw_sk_or_and_hf_secrets() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");
        let original = "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\ncontext_length = 32768\nmax_tokens = 4096\n";
        std::fs::write(&cfg_path, original).unwrap();

        let base_reg = EndpointTomlRegistration {
            alias: "bad_profile".to_string(),
            set_as_primary: false,
            endpoint: OPENROUTER_API_BASE_URL.to_string(),
            model: DEFAULT_OPENROUTER_ENABLEMENT_MODEL.to_string(),
            context_length: 131_072,
            max_tokens: 16_384,
            temperature: 0.7,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::None,
            enforce_openrouter_zdr: true,
            extra_body: None,
            workload_quotas: None,
            assigned_workloads: Vec::new(),
        };

        // Case 1: Raw `sk-or-` passed inside `CredentialReference::EnvVar`
        let mut bad_env = base_reg.clone();
        bad_env.credential_ref =
            CredentialReference::EnvVar("sk-or-v1-leaked-secret-key-123456".to_string());
        assert!(matches!(
            register_enabled_endpoint_toml(&cfg_path, &bad_env),
            Err(EnablementError::PlaintextSecretDetected { .. })
        ));

        // Case 2: Raw `hf_` token passed inside `OsKeyring`
        let mut bad_keyring = base_reg.clone();
        bad_keyring.credential_ref = CredentialReference::OsKeyring {
            account: "hf_SuperSecretTokenValue987654".to_string(),
        };
        assert!(matches!(
            register_enabled_endpoint_toml(&cfg_path, &bad_keyring),
            Err(EnablementError::PlaintextSecretDetected { .. })
        ));

        // Case 3: Raw `Bearer ...` or `api_key` inside `extra_body`
        let mut bad_extra = base_reg.clone();
        let mut extra_map = serde_json::Map::new();
        extra_map.insert(
            "authorization_hint".to_string(),
            json!("Bearer sk-or-v1-9999999999"),
        );
        bad_extra.extra_body = Some(extra_map);
        assert!(matches!(
            register_enabled_endpoint_toml(&cfg_path, &bad_extra),
            Err(EnablementError::PlaintextSecretDetected { .. })
        ));

        // Case 4: Raw secret embedded in endpoint URL
        let mut bad_ep = base_reg;
        bad_ep.endpoint = "https://user:hf_Secret123456@router.huggingface.co/v1".to_string();
        assert!(matches!(
            register_enabled_endpoint_toml(&cfg_path, &bad_ep),
            Err(EnablementError::PlaintextSecretDetected { .. })
        ));

        // Verify disk file was NEVER modified by any failed attempt!
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), original);
    }

    #[test]
    fn test_23_toml_rollback_restores_exact_previous_file_bytes_in_one_call() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("selfware.toml");
        let original = "# Custom operator header\nendpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\ncontext_length = 32768\nmax_tokens = 4096\n";
        std::fs::write(&cfg_path, original).unwrap();

        let reg = EndpointTomlRegistration {
            alias: "temp_cloud".to_string(),
            set_as_primary: true,
            endpoint: OPENROUTER_API_BASE_URL.to_string(),
            model: DEFAULT_OPENROUTER_ENABLEMENT_MODEL.to_string(),
            context_length: 131_072,
            max_tokens: 16_384,
            temperature: 0.7,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::EnvVar("OPENROUTER_API_KEY".to_string()),
            enforce_openrouter_zdr: true,
            extra_body: None,
            workload_quotas: None,
            assigned_workloads: Vec::new(),
        };

        let receipt = register_enabled_endpoint_toml(&cfg_path, &reg).unwrap();
        assert_ne!(std::fs::read_to_string(&cfg_path).unwrap(), original);

        let rb = rollback_enabled_endpoint_toml(&cfg_path, Some(&receipt.backup_path))
            .expect("1-call atomic rollback");
        assert!(rb.restored_existing_file);
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), original);
        assert!(!receipt.backup_path.exists());
    }

    #[test]
    fn test_24_toml_rollback_removes_newly_created_file_when_absent_before() {
        let tmp = TempDir::new().unwrap();
        let cfg_path = tmp.path().join("brand_new_selfware.toml");
        assert!(!cfg_path.exists());

        let reg = EndpointTomlRegistration {
            alias: "local_fg".to_string(),
            set_as_primary: true,
            endpoint: "http://127.0.0.1:8787/v1".to_string(),
            model: "boot-assistant".to_string(),
            context_length: 32_768,
            max_tokens: 4_096,
            temperature: 0.1,
            modalities: vec!["text".to_string()],
            native_function_calling: Some(true),
            credential_ref: CredentialReference::None,
            enforce_openrouter_zdr: false,
            extra_body: None,
            workload_quotas: None,
            assigned_workloads: Vec::new(),
        };

        let _receipt = register_enabled_endpoint_toml(&cfg_path, &reg).unwrap();
        assert!(cfg_path.is_file());

        // Test auto-discovery rollback (`backup_path = None`).
        let rb = rollback_enabled_endpoint_toml(&cfg_path, None).expect("auto-discovered rollback");
        assert!(!rb.restored_existing_file);
        assert!(!cfg_path.exists());
    }

    #[test]
    fn test_25_routing_matrix_maps_turn_workloads_and_enforces_local_private_roles() {
        let cloud_probed = ProbedEnablementEndpoint {
            alias: "openrouter_zdr".to_string(),
            scouted: ScoutedEndpoint {
                provider: "OpenRouter ZDR".to_string(),
                endpoint: OPENROUTER_API_BASE_URL.to_string(),
                model: "deepseek/deepseek-v3.2".to_string(),
                context_length: Some(163_840),
                latency_ms: 180,
                profile_name: Some("openrouter_zdr".to_string()),
                health_verified: false,
            },
            privacy_tier: PrivacyTier::ExternalCloud,
            backend_type: BackendType::OpenAI,
            engine_kind: EngineKind::RemoteOpenAi,
            credential_slot: IsolatedCredentialSlot::OpenRouterKey,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: true,
            health_endpoint_verified: false,
        };
        let lan_probed = ProbedEnablementEndpoint {
            alias: "lan_sglang".to_string(),
            scouted: ScoutedEndpoint {
                provider: "LAN SGLang".to_string(),
                endpoint: "http://192.168.10.50:30000/v1".to_string(),
                model: "Qwen/Qwen3-Coder-30B".to_string(),
                context_length: Some(131_072),
                latency_ms: 18,
                profile_name: Some("lan_sglang".to_string()),
                health_verified: true,
            },
            privacy_tier: PrivacyTier::PrivateLanCompute,
            backend_type: BackendType::Sglang,
            engine_kind: EngineKind::RemoteOpenAi,
            credential_slot: IsolatedCredentialSlot::LocalComputeKey,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: false,
            health_endpoint_verified: true,
        };
        let loopback_probed = ProbedEnablementEndpoint {
            alias: "local_fg_8787".to_string(),
            scouted: ScoutedEndpoint {
                provider: "InProcessRust FunctionGemma".to_string(),
                endpoint: "http://127.0.0.1:8787/v1".to_string(),
                model: "boot-assistant".to_string(),
                context_length: Some(32_768),
                latency_ms: 4,
                profile_name: Some("local_fg_8787".to_string()),
                health_verified: true,
            },
            privacy_tier: PrivacyTier::SovereignLoopback,
            backend_type: BackendType::LlamaServer,
            engine_kind: EngineKind::InProcessRust,
            credential_slot: IsolatedCredentialSlot::None,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: false,
            health_endpoint_verified: true,
        };

        let policy = WorkloadRoutingPolicy {
            airgap_lock: false,
            require_local_for_private_roles: true,
            prefer_sovereign_compute: false,
        };
        let matrix = build_workload_routing_matrix(
            &[cloud_probed, lan_probed, loopback_probed],
            None,
            policy,
        )
        .expect("routing matrix succeeds");

        assert_eq!(matrix.workloads.len(), 4);
        for kind in TurnWorkload::ALL {
            let binding = matrix.workloads.get(&kind).expect("workload bound");
            // Non-boot coding models beat 270M boot-assistant for coding workloads.
            assert_ne!(binding.primary_alias, "local_fg_8787");
            // Every workload's failover chain ends in offline loopback!
            assert_eq!(
                binding.failover_chain.last().unwrap().privacy_tier,
                PrivacyTier::SovereignLoopback
            );
        }

        // Private vault & warden roles strictly use SovereignLoopback / PrivateLanCompute
        // and their failover chains NEVER include OpenRouter cloud!
        for role in LocalPrivacyRole::ALL {
            let p_bind = matrix.privacy_roles.get(&role).expect("privacy role bound");
            assert!(matches!(
                p_bind.primary_privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            ));
            assert!(p_bind.failover_chain.iter().all(|hop| matches!(
                hop.privacy_tier,
                PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
            )));
            assert_eq!(
                p_bind.failover_chain.last().unwrap().privacy_tier,
                PrivacyTier::SovereignLoopback
            );
        }
    }

    #[test]
    fn test_26_routing_matrix_airgap_lock_excludes_cloud_and_fails_closed_without_local() {
        let cloud_only = ProbedEnablementEndpoint {
            alias: "openrouter_zdr".to_string(),
            scouted: ScoutedEndpoint {
                provider: "OpenRouter ZDR".to_string(),
                endpoint: OPENROUTER_API_BASE_URL.to_string(),
                model: "deepseek/deepseek-v3.2".to_string(),
                context_length: Some(131_072),
                latency_ms: 120,
                profile_name: None,
                health_verified: false,
            },
            privacy_tier: PrivacyTier::ExternalCloud,
            backend_type: BackendType::OpenAI,
            engine_kind: EngineKind::RemoteOpenAi,
            credential_slot: IsolatedCredentialSlot::OpenRouterKey,
            required_headers: BTreeMap::new(),
            required_extra_body: None,
            zdr_enforced: true,
            health_endpoint_verified: false,
        };

        // Fails closed when no offline loopback anchor exists
        assert!(matches!(
            build_workload_routing_matrix(
                std::slice::from_ref(&cloud_only),
                None,
                WorkloadRoutingPolicy::default()
            ),
            Err(EnablementError::RoutingPolicyUnsatisfied { .. })
        ));

        // Succeeds under airgap_lock=true when a planned local stack provides sovereign loopback!
        let tmp = TempDir::new().unwrap();
        let spawn_plan = plan_local_inference_stack_spawn(&LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(4_096, 8_192, true),
            InstalledLocalRuntimes::default(),
            tmp.path().to_path_buf(),
        ))
        .unwrap();

        let airgap_matrix = build_workload_routing_matrix(
            &[cloud_only],
            Some(&spawn_plan),
            WorkloadRoutingPolicy {
                airgap_lock: true,
                require_local_for_private_roles: true,
                prefer_sovereign_compute: true,
            },
        )
        .expect("airgap matrix anchored on local spawn plan");

        for binding in airgap_matrix.workloads.values() {
            assert_eq!(binding.primary_privacy_tier, PrivacyTier::SovereignLoopback);
            assert_eq!(binding.failover_chain.len(), 1);
        }
    }

    #[test]
    fn test_27_failover_verifier_accepts_valid_chain_and_rejects_cycles_stubs_and_bad_terminals() {
        let or_hop = FailoverHop {
            alias: "openrouter_zdr".to_string(),
            endpoint: OPENROUTER_API_BASE_URL.to_string(),
            model: "deepseek/deepseek-v3.2".to_string(),
            privacy_tier: PrivacyTier::ExternalCloud,
            engine_kind: EngineKind::RemoteOpenAi,
            zdr_enforced: true,
            offline_capable: false,
        };
        let lan_hop = FailoverHop {
            alias: "lan_vllm".to_string(),
            endpoint: "http://192.168.1.40:8000/v1".to_string(),
            model: "Qwen/Qwen3-32B".to_string(),
            privacy_tier: PrivacyTier::PrivateLanCompute,
            engine_kind: EngineKind::RemoteOpenAi,
            zdr_enforced: false,
            offline_capable: false,
        };
        let local_hop = FailoverHop {
            alias: "local_inprocess".to_string(),
            endpoint: "http://127.0.0.1:8787/v1".to_string(),
            model: "boot-assistant".to_string(),
            privacy_tier: PrivacyTier::SovereignLoopback,
            engine_kind: EngineKind::InProcessRust,
            zdr_enforced: false,
            offline_capable: true,
        };

        // 1. Valid 3-tier chain passes
        let report =
            verify_failover_chain(&[or_hop.clone(), lan_hop.clone(), local_hop.clone()], false)
                .expect("valid chain");
        assert_eq!(report.hop_count, 3);
        assert!(report.acyclic);
        assert!(report.ends_in_offline_loopback);
        assert_eq!(report.terminal_privacy_tier, PrivacyTier::SovereignLoopback);

        // 2. Empty chain rejected
        assert!(matches!(
            verify_failover_chain(&[], false),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::EmptyChain,
                ..
            })
        ));

        // 3. Duplicate endpoint cycle (`localhost:8787` vs `127.0.0.1:8787`) rejected
        let mut dup_ep = local_hop.clone();
        dup_ep.alias = "local_dup_alias".to_string();
        dup_ep.endpoint = "http://localhost:8787/v1/".to_string();
        assert!(matches!(
            verify_failover_chain(&[local_hop.clone(), dup_ep], false),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::CycleDetected,
                ..
            })
        ));

        // 4. Non-loopback terminal hop rejected
        assert!(matches!(
            verify_failover_chain(&[or_hop.clone(), lan_hop.clone()], false),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::TerminalNotOfflineLoopback,
                ..
            })
        ));

        // 5. StubHarness hop rejected
        let mut stub_hop = local_hop.clone();
        stub_hop.engine_kind = EngineKind::StubHarness;
        assert!(matches!(
            verify_failover_chain(&[lan_hop, stub_hop], false),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::NonNeuralEngine,
                ..
            })
        ));

        // 6. OpenRouter without ZDR rejected
        let mut non_zdr_or = or_hop.clone();
        non_zdr_or.zdr_enforced = false;
        assert!(matches!(
            verify_failover_chain(&[non_zdr_or, local_hop.clone()], false),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::MissingOpenRouterZdr,
                ..
            })
        ));

        // 7. Cloud hop inside local-only airlock chain rejected
        assert!(matches!(
            verify_failover_chain(&[or_hop, local_hop], true),
            Err(EnablementError::InvalidFailoverChain {
                kind: FailoverValidationFailureKind::PrivacyAirlockViolation,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn test_28_one_turn_orchestrator_end_to_end_hermetic_flow_and_rollback() {
        let (mock_url, _, server_handle) = spawn_mock_openai_server(
            json!({
                "object": "list",
                "data": [{
                    "id": "Qwen/Qwen3-Coder-14B",
                    "owned_by": "llamacpp",
                    "context_length": 65536
                }]
            }),
            json!({"status": "ok", "slots_idle": 1}),
            "200 OK",
        )
        .await;

        let tmp = TempDir::new().unwrap();
        let toml_path = tmp.path().join("selfware.toml");

        let radar_in = EnablementRadarInput {
            include_default_loopback_stacks: false,
            extra_endpoints: vec![("local_coder_mock".to_string(), mock_url.clone())],
            airgap_lock: true,
            cloud_consent_granted: false,
            credentials: EnablementCredentials::default(),
            ..Default::default()
        };
        let spawn_in = LocalStackSpawnInput::from_snapshot(
            sample_memory_snapshot(4_096, 8_192, true),
            InstalledLocalRuntimes::default(),
            tmp.path().to_path_buf(),
        );

        let outcome = orchestrate_one_turn_enablement_async(
            &radar_in,
            Some(&spawn_in),
            WorkloadRoutingPolicy {
                airgap_lock: true,
                require_local_for_private_roles: true,
                prefer_sovereign_compute: true,
            },
            Duration::from_millis(250),
            Some(&toml_path),
        )
        .await
        .expect("end-to-end 1-turn enablement");

        server_handle.abort();

        assert!(outcome
            .probed_endpoints
            .iter()
            .any(|p| p.scouted.endpoint == mock_url && p.scouted.model == "Qwen/Qwen3-Coder-14B"));
        assert!(outcome.local_spawn_plan.is_some());
        assert_eq!(outcome.routing_matrix.workloads.len(), 4);

        let receipt = outcome.toml_receipt.expect("TOML written");
        assert!(toml_path.is_file());
        let written = std::fs::read_to_string(&toml_path).unwrap();
        assert!(written.contains("Qwen/Qwen3-Coder-14B"));
        assert!(written.contains("[workloads.planning]"));
        Config::validate_generated_toml(&written).expect("valid persisted TOML");

        // 1-call rollback returns directory to clean pre-orchestration state.
        let rb = rollback_enabled_endpoint_toml(&toml_path, Some(&receipt.backup_path)).unwrap();
        assert!(!rb.restored_existing_file);
        assert!(!toml_path.exists());
    }
}
