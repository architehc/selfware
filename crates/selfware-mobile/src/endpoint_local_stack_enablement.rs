//! Mobile Endpoint Discovery, Local-Stack Spawner, OpenRouter ZDR Airlock, `[models.<alias>]`
//! Registry, 7-Slot Workload Routing Matrix & `llm-doctor` Failover Verifier (`EE1`–`EE6`).
//!
//! Provides a pure-Rust, zero-dependency-bloat, fail-closed endpoint and local inference stack
//! enablement engine for `selfware-mobile`:
//!
//! 1. **`EE1` — [`evaluate_discover_and_probe_endpoints`]:**
//!    Classifies candidate endpoints (`Ollama :11434`, `LM Studio :1234`, `llama.cpp / MLX :8080`,
//!    `vLLM :8000`, `SGLang :30000`, `Bundled FunctionGemma :8787`, mTLS RFC1918 / Tailscale LAN
//!    peers, `https://openrouter.ai/api/v1`, `https://router.huggingface.co/v1`) into
//!    [`EnablementEndpointTier::SovereignLoopback`], [`EnablementEndpointTier::PrivateLanCompute`],
//!    [`EnablementEndpointTier::HuggingFaceProvider`], or [`EnablementEndpointTier::ExternalCloud`],
//!    blocking spoofed subdomains (`localhost.evil.com`), embedded `user:pass@` userinfo, and
//!    cloud IMDS (`169.254.169.254`, `169.254.0.0/16`, `fd00:ec2::254`, `100.100.100.200`),
//!    enforcing per-origin API-key isolation, and scoring capability readiness.
//! 2. **`EE3` — [`evaluate_spawn_local_inference_stack`]:**
//!    Hardware-aware local inference stack planner and command/config builder across
//!    `in_process_rust` (`selfware-rust-native`), `llama_server`, `mlx_lm_server`, `ollama_serve`,
//!    and `strata_engine`, enforcing `127.0.0.1:<port>` loopback bind, strict RAM budgeting
//!    (`model_ram_mb + kv_ram_mb + safety_margin_mb <= available_ram_mb`, failing closed with
//!    [`EndpointEnablementError::LocalStackRamExceeded`]), 4-bit KV (`gsq_q4_0` / `rotated_q4_0` /
//!    `turboquant_k3v2`) when `total_ram_mb <= 8192`, optional `--ple` n-gram SSD mmap &
//!    `--mmproj`, and thermal downshift/refusal when `thermal_level >= 3`.
//! 3. **`EE2` — [`evaluate_connect_openrouter_catalog`]:**
//!    Fails closed with [`EndpointEnablementError::OpenRouterAirgapBlocked`] when
//!    `airgap_hard_lock == true` or `user_airlock_consented == false`, requires
//!    `data_collection == "deny"` (Zero-Data-Retention provider filter), holds key material inside
//!    `Zeroizing<String>` (`persisted_plaintext_key_bytes == 0`,
//!    `key_storage: "os_keychain_or_strongbox"`), filters models for `tool_calling == true` and
//!    budget/context constraints, and attaches a mandatory L3 PII redaction policy.
//! 4. **`EE4` — [`evaluate_configure_and_register_endpoint`]:**
//!    Generates a validated `` `[models.<alias>]` `` TOML snippet and mobile vault endpoint
//!    profile with family-tuned sampling defaults (`Qwen`, `FunctionGemma`, `Ouro`, `Nanbeige`,
//!    `Llama`), fails closed if any raw secret/API key appears in TOML
//!    (`plaintext_secret_bytes == 0`), and emits a deterministic `swcfg_undo_<hash>` rollback
//!    token plus prior snapshot hash.
//! 5. **`EE5` — [`evaluate_bind_workload_routing_matrix`]:**
//!    Binds verified endpoints across `router_270m`, `mechanical`, `edit`, `planning`,
//!    `synthesis`, `private_vault_l3`, and `warden_verify`, rejecting `ExternalCloud` (or public
//!    WAN inference) on `private_vault_l3` or `warden_verify` with
//!    [`EndpointEnablementError::WorkloadPrivacyViolation`].
//! 6. **`EE6` — [`evaluate_verify_endpoint_doctor_and_failover`]:**
//!    Validates `llm-doctor` smoke checks (`health_ok`, `models_ok`, `tool_call_ok`,
//!    `sse_stream_ok`, `measured_tok_per_s`), detects cycle-free ordered failover chains
//!    (`Local Stack -> LAN Workstation -> Consented OpenRouter ZDR -> Bundled 270M Offline`), and
//!    guarantees non-empty offline loopback termination.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

use crate::markdown_context::contains_bidi_or_smuggling_chars;

/// Maximum number of candidate endpoints accepted in one discovery sweep (`128`).
pub const MAX_ENABLEMENT_CANDIDATES: usize = 128;

/// Maximum URL byte length accepted across endpoint enablement evaluators (`2,048` B).
pub const MAX_ENABLEMENT_URL_BYTES: usize = 2_048;

/// Maximum OpenRouter catalog entries accepted in one filter evaluation (`1,024`).
pub const MAX_OPENROUTER_CATALOG_ENTRIES: usize = 1_024;

/// RAM threshold in MiB at or below which 4-bit KV quantization is mandatory (`8,192` MiB).
pub const LOW_RAM_4BIT_KV_THRESHOLD_MB: u64 = 8_192;

/// Default safety margin in MiB reserved for the mobile OS and UI compositor (`512` MiB).
pub const DEFAULT_LOCAL_STACK_SAFETY_MARGIN_MB: u64 = 512;

/// Thermal level threshold at or above which local stack thermal downshift/refusal triggers (`3`).
pub const LOCAL_STACK_THERMAL_GATE_LEVEL: u8 = 3;

/// Canonical OS keychain / hardware StrongBox key-storage identifier (`EE2` / `EE4`).
pub const KEY_STORAGE_OS_KEYCHAIN_OR_STRONGBOX: &str = "os_keychain_or_strongbox";

/// Canonical OpenRouter v1 base URL (`EE1` / `EE2`).
pub const CANONICAL_OPENROUTER_API_BASE: &str = "https://openrouter.ai/api/v1";

/// Canonical HuggingFace Inference Router v1 base URL (`EE1`).
pub const CANONICAL_HF_ROUTER_API_BASE: &str = "https://router.huggingface.co/v1";

/// Canonical bundled FunctionGemma 270M loopback base URL (`EE1` / `EE3` / `EE6`).
pub const CANONICAL_BUNDLED_270M_LOOPBACK_URL: &str = "http://127.0.0.1:8787/v1";

/// Canonical cross-platform default mobile router model identifier (`FunctionGemma 270M IT`).
pub const DEFAULT_MOBILE_MODEL_ID: &str = "functiongemma-270m-it";

/// Canonical GSQ-RCO 4-bit + FP16 salient KV-cache precision fallback identifier (`"gsq_q4_0"`).
pub const DEFAULT_GSQ_RCO_KV_FALLBACK: &str = "gsq_q4_0";

/// Canonical engine identifier for the built-in pure-Rust mobile inference stack (`EE3`).
pub const SELFWARE_RUST_NATIVE_ENGINE_ID: &str = "selfware-rust-native";

/// Number of canonical workload routing slots enforced by `EE5` (`7`).
pub const CANONICAL_WORKLOAD_SLOT_COUNT: usize = 7;

/// Typed fail-closed errors returned by the `EE1`–`EE6` endpoint and local-stack enablement engine.
#[derive(Debug, Error, Clone, PartialEq)]
pub enum EndpointEnablementError {
    /// Blocked malformed, spoofed, credential-bearing, or SSRF/IMDS endpoint URL (`EE1`).
    #[error("REFUSED[endpoint_url_blocked]: EndpointUrlBlocked (url='{url}', reason='{reason}')")]
    EndpointUrlBlocked {
        /// Sanitized rejected URL or host representation.
        url: String,
        /// Specific SSRF, spoofing, or syntax rejection reason.
        reason: String,
    },
    /// Attempted cross-origin API key forwarding across mismatched origins (`EE1`).
    #[error(
        "REFUSED[cross_origin_api_key_leak]: CrossOriginApiKeyLeakBlocked (key_origin='{key_origin}', target_origin='{target_origin}')"
    )]
    CrossOriginApiKeyLeakBlocked {
        /// Origin to which the secret credential belongs.
        key_origin: String,
        /// Mismatched target origin that was denied credential forwarding.
        target_origin: String,
    },
    /// Attempted to bind a local inference server to a non-loopback interface (`EE3`).
    #[error(
        "REFUSED[non_loopback_bind_forbidden]: LocalStackNonLoopbackBindForbidden (requested_bind='{requested_bind}'; must bind 127.0.0.1:<port>)"
    )]
    LocalStackNonLoopbackBindForbidden {
        /// Non-loopback host/address requested by the caller.
        requested_bind: String,
    },
    /// Requested model + KV + safety margin exceeds available device RAM (`EE3`).
    #[error(
        "REFUSED[local_stack_ram_exceeded]: LocalStackRamExceeded (model_ram_mb={model_ram_mb} + kv_ram_mb={kv_ram_mb} + safety_margin_mb={safety_margin_mb} = {required_ram_mb} MiB > available_ram_mb={available_ram_mb} MiB)"
    )]
    LocalStackRamExceeded {
        /// Model weights RAM footprint in MiB.
        model_ram_mb: u64,
        /// KV cache RAM footprint in MiB.
        kv_ram_mb: u64,
        /// Reserved OS/compositor safety margin in MiB.
        safety_margin_mb: u64,
        /// Sum of `model_ram_mb + kv_ram_mb + safety_margin_mb` in MiB.
        required_ram_mb: u64,
        /// Available device RAM budget in MiB.
        available_ram_mb: u64,
    },
    /// Wide KV cache precision (`f16`, `bf16`, `q8_0`) requested on a `<= 8,192 MiB` device (`EE3`).
    #[error(
        "REFUSED[low_ram_4bit_kv_required]: LowRam4BitKvRequired (total_ram_mb={total_ram_mb} <= 8192 requires gsq_q4_0, rotated_q4_0, or turboquant_k3v2; got '{requested_kv}')"
    )]
    LowRam4BitKvRequired {
        /// Total device RAM in MiB (`<= 8,192`).
        total_ram_mb: u64,
        /// Disallowed wide KV precision requested by caller.
        requested_kv: String,
    },
    /// Thermal posture refused spawning a local inference stack (`thermal_level >= 3`, `EE3`).
    #[error(
        "REFUSED[local_stack_thermal_refused]: LocalStackThermalRefused (thermal_level={thermal_level}: {reason})"
    )]
    LocalStackThermalRefused {
        /// Reported OS thermal level (`>= 3`).
        thermal_level: u8,
        /// Explanation of why thermal protection refused local stack launch.
        reason: String,
    },
    /// OpenRouter cloud connection blocked by hard air-gap lock or missing user consent (`EE2`).
    #[error(
        "REFUSED[openrouter_airgap_blocked]: OpenRouterAirgapBlocked (airgap_hard_lock={airgap_hard_lock}, user_airlock_consented={user_airlock_consented})"
    )]
    OpenRouterAirgapBlocked {
        /// Whether sovereign air-gap hard lock is active.
        airgap_hard_lock: bool,
        /// Whether explicit user airlock consent was granted.
        user_airlock_consented: bool,
    },
    /// OpenRouter request did not enforce Zero-Data-Retention (`data_collection == "deny"`, `EE2`).
    #[error(
        "REFUSED[openrouter_zdr_required]: OpenRouterZdrRequired (expected data_collection='deny', got '{data_collection}')"
    )]
    OpenRouterZdrRequired {
        /// Non-ZDR `data_collection` policy supplied by caller.
        data_collection: String,
    },
    /// Zero catalog models satisfied `tool_calling == true`, ZDR, context, and budget filters (`EE2`).
    #[error("REFUSED[no_eligible_openrouter_models]: NoEligibleOpenRouterModels ({reason})")]
    NoEligibleOpenRouterModels {
        /// Filter exhaustion summary.
        reason: String,
    },
    /// Raw API key, bearer token, or secret value detected in TOML or disk config (`EE2` / `EE4`).
    #[error(
        "REFUSED[plaintext_secret_in_toml_forbidden]: PlaintextSecretInTomlForbidden ({reason})"
    )]
    PlaintextSecretInTomlForbidden {
        /// Non-secret description of where a raw credential was rejected.
        reason: String,
    },
    /// Privacy violation when binding an `ExternalCloud` (or public WAN) endpoint to a restricted slot (`EE5`).
    #[error(
        "REFUSED[workload_privacy_violation]: WorkloadPrivacyViolation (slot='{slot}' forbids tier='{tier}' for alias='{alias}')"
    )]
    WorkloadPrivacyViolation {
        /// Restricted workload slot (`private_vault_l3` or `warden_verify`, or any slot under airgap).
        slot: String,
        /// Endpoint alias that violated the privacy boundary.
        alias: String,
        /// Classified privacy tier of the rejected endpoint.
        tier: String,
    },
    /// Cycle detected in the endpoint failover graph (`EE6`).
    #[error(
        "REFUSED[failover_chain_cycle_detected]: FailoverChainCycleDetected (cycle='{cycle_path}')"
    )]
    FailoverChainCycleDetected {
        /// Human-readable cycle trace (e.g. `local_stack -> lan_workstation -> local_stack`).
        cycle_path: String,
    },
    /// Failover ordering or terminal offline loopback requirement violated (`EE6`).
    #[error(
        "REFUSED[failover_offline_terminal_violation]: FailoverOfflineTerminalViolation ({reason})"
    )]
    FailoverOfflineTerminalViolation {
        /// Detailed explanation of the failover ordering or terminal loopback failure.
        reason: String,
    },
    /// Input list or payload exceeded its bounded safety cap.
    #[error("REFUSED[input_cap_exceeded]: InputCapExceeded (field='{field}', count={count} > max={max})")]
    InputCapExceeded {
        /// Bounded field name.
        field: &'static str,
        /// Observed count or byte length.
        count: usize,
        /// Maximum permitted count or byte length.
        max: usize,
    },
    /// Structural or parameter validation failure.
    #[error("REFUSED[invalid_enablement_input]: InvalidInput ({reason})")]
    InvalidInput {
        /// Validation failure explanation.
        reason: String,
    },
}

impl EndpointEnablementError {
    /// Stable `snake_case` machine error code for FFI JSON envelopes.
    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::EndpointUrlBlocked { .. } => "endpoint_url_blocked",
            Self::CrossOriginApiKeyLeakBlocked { .. } => "cross_origin_api_key_leak",
            Self::LocalStackNonLoopbackBindForbidden { .. } => "non_loopback_bind_forbidden",
            Self::LocalStackRamExceeded { .. } => "local_stack_ram_exceeded",
            Self::LowRam4BitKvRequired { .. } => "low_ram_4bit_kv_required",
            Self::LocalStackThermalRefused { .. } => "local_stack_thermal_refused",
            Self::OpenRouterAirgapBlocked { .. } => "openrouter_airgap_blocked",
            Self::OpenRouterZdrRequired { .. } => "openrouter_zdr_required",
            Self::NoEligibleOpenRouterModels { .. } => "no_eligible_openrouter_models",
            Self::PlaintextSecretInTomlForbidden { .. } => "plaintext_secret_in_toml_forbidden",
            Self::WorkloadPrivacyViolation { .. } => "workload_privacy_violation",
            Self::FailoverChainCycleDetected { .. } => "failover_chain_cycle_detected",
            Self::FailoverOfflineTerminalViolation { .. } => "failover_offline_terminal_violation",
            Self::InputCapExceeded { .. } => "input_cap_exceeded",
            Self::InvalidInput { .. } => "invalid_enablement_input",
        }
    }

    /// Canonical `PascalCase` variant identifier (`LocalStackRamExceeded`, `OpenRouterAirgapBlocked`, etc.).
    pub const fn variant_name(&self) -> &'static str {
        match self {
            Self::EndpointUrlBlocked { .. } => "EndpointUrlBlocked",
            Self::CrossOriginApiKeyLeakBlocked { .. } => "CrossOriginApiKeyLeakBlocked",
            Self::LocalStackNonLoopbackBindForbidden { .. } => "LocalStackNonLoopbackBindForbidden",
            Self::LocalStackRamExceeded { .. } => "LocalStackRamExceeded",
            Self::LowRam4BitKvRequired { .. } => "LowRam4BitKvRequired",
            Self::LocalStackThermalRefused { .. } => "LocalStackThermalRefused",
            Self::OpenRouterAirgapBlocked { .. } => "OpenRouterAirgapBlocked",
            Self::OpenRouterZdrRequired { .. } => "OpenRouterZdrRequired",
            Self::NoEligibleOpenRouterModels { .. } => "NoEligibleOpenRouterModels",
            Self::PlaintextSecretInTomlForbidden { .. } => "PlaintextSecretInTomlForbidden",
            Self::WorkloadPrivacyViolation { .. } => "WorkloadPrivacyViolation",
            Self::FailoverChainCycleDetected { .. } => "FailoverChainCycleDetected",
            Self::FailoverOfflineTerminalViolation { .. } => "FailoverOfflineTerminalViolation",
            Self::InputCapExceeded { .. } => "InputCapExceeded",
            Self::InvalidInput { .. } => "InvalidInput",
        }
    }
}

// ============================================================================
// Shared Endpoint Origin Classifier & URL Security Hardening (EE1..EE6)
// ============================================================================

/// Physical control and trust-zone classification of a candidate LLM endpoint (`EE1`–`EE6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnablementEndpointTier {
    /// On-device loopback (`127.0.0.1`, `` `[::1]` ``, exact `localhost`; `0 B` network egress).
    #[serde(alias = "SovereignLoopback", alias = "loopback")]
    SovereignLoopback,
    /// User-controlled RFC1918, IPv6 ULA (`fc00::/7`), `.local`/`.lan`, or Tailscale
    /// (`100.64.0.0/10` excluding `100.100.100.200`, `*.ts.net`) LAN compute peer.
    #[serde(alias = "PrivateLanCompute", alias = "private_lan")]
    PrivateLanCompute,
    /// Official HuggingFace Router / Hub (`router.huggingface.co`, `huggingface.co`).
    #[serde(
        alias = "HuggingFaceProvider",
        alias = "huggingface_provider",
        alias = "HuggingFaceHub",
        alias = "hugging_face_hub"
    )]
    HuggingFaceProvider,
    /// External cloud inference provider (e.g. `openrouter.ai` or public HTTPS OpenAI-compatible API).
    #[serde(alias = "ExternalCloud", alias = "cloud")]
    ExternalCloud,
}

impl EnablementEndpointTier {
    /// Canonical `PascalCase` label (`"SovereignLoopback"`, `"PrivateLanCompute"`, etc.).
    pub const fn pascal_label(self) -> &'static str {
        match self {
            Self::SovereignLoopback => "SovereignLoopback",
            Self::PrivateLanCompute => "PrivateLanCompute",
            Self::HuggingFaceProvider => "HuggingFaceProvider",
            Self::ExternalCloud => "ExternalCloud",
        }
    }

    /// Canonical `snake_case` label.
    pub const fn snake_label(self) -> &'static str {
        match self {
            Self::SovereignLoopback => "sovereign_loopback",
            Self::PrivateLanCompute => "private_lan_compute",
            Self::HuggingFaceProvider => "hugging_face_provider",
            Self::ExternalCloud => "external_cloud",
        }
    }

    /// Privacy badge surfaced in mobile UI endpoint cards (`EE1`).
    pub const fn privacy_badge(self) -> &'static str {
        match self {
            Self::SovereignLoopback => "sovereign_loopback_zero_egress",
            Self::PrivateLanCompute => "private_lan_zero_wan_egress",
            Self::HuggingFaceProvider => "huggingface_verified_provider",
            Self::ExternalCloud => "external_cloud_airlock_gated",
        }
    }
}

/// Recognized local, LAN, or cloud inference server family (`EE1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectedEndpointBackend {
    /// Bundled or in-process pure-Rust FunctionGemma / LFM3 runtime (`:8787`).
    BundledFunctionGemma,
    /// Local or LAN Ollama daemon (`:11434`).
    Ollama,
    /// Local or LAN LM Studio server (`:1234`).
    LmStudio,
    /// Local or LAN `llama-server` (`llama.cpp`) or Apple Silicon `mlx_lm.server` (`:8080`).
    LlamaCppOrMlx,
    /// Local or LAN `vLLM` OpenAI-compatible server (`:8000`).
    Vllm,
    /// Local or LAN `SGLang` server (`:30000`).
    Sglang,
    /// Paired mTLS RFC1918 or Tailscale LAN workstation peer.
    MtlsLanOrTailscalePeer,
    /// OpenRouter cloud aggregator (`https://openrouter.ai/api/v1`).
    OpenRouter,
    /// HuggingFace Inference Router (`https://router.huggingface.co/v1`).
    HuggingFaceRouter,
    /// Generic HTTPS OpenAI-compatible cloud endpoint.
    ExternalOpenAiCompatible,
}

/// Verified, canonicalized origin metadata produced by [`classify_candidate_endpoint_url`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedEndpointOrigin {
    /// Normalized lowercase scheme (`"http"`, `"https"`, or `"mtls"`).
    pub scheme: String,
    /// Canonical lowercase host or bracketed IPv6 literal (`"127.0.0.1"`, `"[::1]"`, `"openrouter.ai"`).
    pub normalized_host: String,
    /// Effective TCP port (`80` for `http`, `443` for `https`, `8443` for `mtls`, or explicit `:port`).
    pub effective_port: u16,
    /// Canonical origin key `<scheme>://<normalized_host>:<effective_port>` used for `EE1` key isolation.
    pub canonical_origin: String,
    /// Normalized path portion (defaults to `"/v1"` when empty or `"/"`).
    pub normalized_path: String,
    /// Verified endpoint privacy tier.
    pub tier: EnablementEndpointTier,
    /// Detected server family based on port, host, and optional hint.
    pub backend: DetectedEndpointBackend,
    /// Whether transport is encrypted (`mtls://`, `https://`, or Tailscale `100.64.0.0/10` / `.ts.net`).
    pub encrypted_transport: bool,
}

fn domain_matches_registrable(host: &str, registrable: &str) -> bool {
    host == registrable
        || (host.len() > registrable.len()
            && host.ends_with(registrable)
            && host.as_bytes()[host.len() - registrable.len() - 1] == b'.')
}

fn domain_has_suffix_label(host: &str, suffix_with_dot: &str) -> bool {
    host.len() > suffix_with_dot.len() && host.ends_with(suffix_with_dot)
}

fn is_non_canonical_numeric_ip_label(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(rest) = label.strip_prefix("0x") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

fn parse_strict_port(port_str: &str) -> Result<u16, String> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid port syntax".to_string());
    }
    let port = port_str
        .parse::<u16>()
        .map_err(|_| "port out of range".to_string())?;
    if port == 0 {
        return Err("port 0 is forbidden".to_string());
    }
    Ok(port)
}

fn is_tailscale_cgnat_ipv4(ip: Ipv4Addr) -> bool {
    let oct = ip.octets();
    // 100.64.0.0/10 = 100.64.0.0 ..= 100.127.255.255, explicitly excluding Alibaba IMDS 100.100.100.200.
    oct[0] == 100 && (64..=127).contains(&oct[1]) && oct != [100, 100, 100, 200]
}

fn is_rfc5737_testnet_ipv4(ip: Ipv4Addr) -> bool {
    let oct = ip.octets();
    (oct[0] == 192 && oct[1] == 0 && oct[2] == 2)
        || (oct[0] == 198 && oct[1] == 51 && oct[2] == 100)
        || (oct[0] == 203 && oct[1] == 0 && oct[2] == 113)
}

fn classify_ipv4_address(
    ip: Ipv4Addr,
    raw_for_err: &str,
) -> Result<EnablementEndpointTier, EndpointEnablementError> {
    let oct = ip.octets();
    if oct[0] == 169 && oct[1] == 254 {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: raw_for_err.to_string(),
            reason: format!("cloud_imds_link_local_blocked ({ip} in 169.254.0.0/16)"),
        });
    }
    if oct == [100, 100, 100, 200] {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: raw_for_err.to_string(),
            reason: "cloud_imds_alibaba_100_100_100_200_blocked".to_string(),
        });
    }
    if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() || oct[0] >= 240 {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: raw_for_err.to_string(),
            reason: format!("unspecified_multicast_or_reserved_ipv4_blocked ({ip})"),
        });
    }
    if is_rfc5737_testnet_ipv4(ip) {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: raw_for_err.to_string(),
            reason: format!("rfc5737_testnet_ipv4_blocked ({ip})"),
        });
    }
    if ip.is_loopback() {
        Ok(EnablementEndpointTier::SovereignLoopback)
    } else if ip.is_private() || is_tailscale_cgnat_ipv4(ip) {
        Ok(EnablementEndpointTier::PrivateLanCompute)
    } else {
        Ok(EnablementEndpointTier::ExternalCloud)
    }
}

fn unwrap_embedded_ipv4_from_ipv6(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return Some(v4);
    }
    let segs = ip.segments();
    // NAT64 well-known prefix 64:ff9b::/96
    if segs[0] == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0
    {
        return Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        ));
    }
    // IPv4-compatible ::a.b.c.d (excluding :: and ::1)
    if segs[0..6] == [0, 0, 0, 0, 0, 0] && (segs[6] != 0 || segs[7] > 1) {
        return Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        ));
    }
    None
}

fn sanitize_url_for_error(raw: &str) -> String {
    // Strip any userinfo before `@` and query/fragment so error logs can never echo secrets.
    let truncated: String = raw.chars().take(160).collect();
    let without_query = truncated
        .find(['?', '#'])
        .map(|idx| &truncated[..idx])
        .unwrap_or(&truncated);
    if let Some((scheme, rest)) = without_query.split_once("://") {
        if let Some((_userinfo, after_at)) = rest.split_once('@') {
            return format!("{scheme}://<redacted_userinfo>@{after_at}");
        }
    }
    without_query.to_string()
}

fn detect_backend_kind(
    tier: EnablementEndpointTier,
    host: &str,
    port: u16,
    hint: Option<&str>,
) -> DetectedEndpointBackend {
    if let Some(h) = hint.map(|s| s.trim().to_ascii_lowercase()) {
        match h.as_str() {
            "bundled_functiongemma"
            | "functiongemma"
            | "selfware-rust-native"
            | "in_process_rust" => {
                return DetectedEndpointBackend::BundledFunctionGemma;
            }
            "ollama" | "ollama_serve" => return DetectedEndpointBackend::Ollama,
            "lm_studio" | "lmstudio" => return DetectedEndpointBackend::LmStudio,
            "llama_cpp" | "llama.cpp" | "llama_server" | "mlx" | "mlx_lm_server" => {
                return DetectedEndpointBackend::LlamaCppOrMlx;
            }
            "vllm" => return DetectedEndpointBackend::Vllm,
            "sglang" => return DetectedEndpointBackend::Sglang,
            "openrouter" if domain_matches_registrable(host, "openrouter.ai") => {
                return DetectedEndpointBackend::OpenRouter;
            }
            "huggingface" | "huggingface_router" | "hf"
                if tier == EnablementEndpointTier::HuggingFaceProvider =>
            {
                return DetectedEndpointBackend::HuggingFaceRouter;
            }
            _ => {}
        }
    }

    match tier {
        EnablementEndpointTier::HuggingFaceProvider => DetectedEndpointBackend::HuggingFaceRouter,
        EnablementEndpointTier::ExternalCloud => {
            if domain_matches_registrable(host, "openrouter.ai") {
                DetectedEndpointBackend::OpenRouter
            } else {
                DetectedEndpointBackend::ExternalOpenAiCompatible
            }
        }
        EnablementEndpointTier::SovereignLoopback => match port {
            8787 => DetectedEndpointBackend::BundledFunctionGemma,
            11434 => DetectedEndpointBackend::Ollama,
            1234 => DetectedEndpointBackend::LmStudio,
            8080 => DetectedEndpointBackend::LlamaCppOrMlx,
            8000 => DetectedEndpointBackend::Vllm,
            30000 => DetectedEndpointBackend::Sglang,
            _ => DetectedEndpointBackend::LlamaCppOrMlx,
        },
        EnablementEndpointTier::PrivateLanCompute => match port {
            11434 => DetectedEndpointBackend::Ollama,
            1234 => DetectedEndpointBackend::LmStudio,
            8080 => DetectedEndpointBackend::LlamaCppOrMlx,
            8000 => DetectedEndpointBackend::Vllm,
            30000 => DetectedEndpointBackend::Sglang,
            8787 => DetectedEndpointBackend::BundledFunctionGemma,
            _ => DetectedEndpointBackend::MtlsLanOrTailscalePeer,
        },
    }
}

/// Strictly parse, validate, and classify a candidate LLM endpoint URL (`EE1`–`EE6`).
///
/// Unconditionally blocks:
/// - Spoofed subdomains (`localhost.evil.com`, `evil.localhost`, `127.0.0.1.evil.com`,
///   `openrouter.ai.evil.com`, `huggingface.co.evil.com`)
/// - Embedded URL userinfo credentials (`http://user:pass@host/...`)
/// - Cloud IMDS & link-local ranges (`169.254.0.0/16`, `169.254.169.254`, `::ffff:169.254.169.254`,
///   `fd00:ec2::254`, `fe80::/10`, Alibaba IMDS `100.100.100.200`)
/// - Non-canonical numeric/hex/octal IP obfuscations (`0x7f000001`, `2130706433`, `0177.0.0.1`)
/// - Cleartext `http://` to `HuggingFaceProvider` or `ExternalCloud` WAN hosts
pub fn classify_candidate_endpoint_url(
    raw_url: &str,
    backend_hint: Option<&str>,
) -> Result<ClassifiedEndpointOrigin, EndpointEnablementError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: String::new(),
            reason: "empty_endpoint_url".to_string(),
        });
    }
    if trimmed.len() > MAX_ENABLEMENT_URL_BYTES {
        return Err(EndpointEnablementError::InputCapExceeded {
            field: "endpoint_url",
            count: trimmed.len(),
            max: MAX_ENABLEMENT_URL_BYTES,
        });
    }
    let safe_err_url = sanitize_url_for_error(trimmed);
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || contains_bidi_or_smuggling_chars(trimmed)
    {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "whitespace_control_backslash_or_bidi_smuggling_forbidden".to_string(),
        });
    }

    let Some((scheme_raw, remainder)) = trimmed.split_once("://") else {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "missing_url_scheme_separator".to_string(),
        });
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "mtls") {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: format!("unsupported_url_scheme ('{scheme}')"),
        });
    }

    if remainder.contains(['?', '#']) {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "query_or_fragment_in_endpoint_base_url_forbidden".to_string(),
        });
    }

    let (authority, path_raw) = match remainder.find('/') {
        Some(idx) => (&remainder[..idx], &remainder[idx..]),
        None => (remainder, "/v1"),
    };
    if authority.is_empty() {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "empty_url_authority".to_string(),
        });
    }
    if authority.contains('@') {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "embedded_userinfo_credentials_forbidden".to_string(),
        });
    }
    if authority.contains('%') {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: "percent_encoded_authority_forbidden".to_string(),
        });
    }

    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        "mtls" => 8443,
        _ => 443,
    };

    let (normalized_host, explicit_port, tier, is_tailscale_transport) = if let Some(after_open) =
        authority.strip_prefix('[')
    {
        let Some((ip_str, rest)) = after_open.split_once(']') else {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "unclosed_ipv6_bracket".to_string(),
            });
        };
        if ip_str.contains('%') {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "ipv6_zone_id_forbidden".to_string(),
            });
        }
        let port = if rest.is_empty() {
            None
        } else if let Some(port_str) = rest.strip_prefix(':') {
            Some(parse_strict_port(port_str).map_err(|e| {
                EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url.clone(),
                    reason: e,
                }
            })?)
        } else {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "unexpected_trailing_chars_after_ipv6".to_string(),
            });
        };

        let ipv6 = Ipv6Addr::from_str(ip_str).map_err(|_| {
            EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url.clone(),
                reason: "invalid_ipv6_literal".to_string(),
            }
        })?;
        // Block AWS IPv6 IMDS fd00:ec2::254, link-local fe80::/10, unspecified ::, multicast ff00::/8
        let segs = ipv6.segments();
        if segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254] {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "cloud_imds_aws_ipv6_fd00_ec2_254_blocked".to_string(),
            });
        }
        if (segs[0] & 0xffc0) == 0xfe80 {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "ipv6_link_local_fe80_blocked".to_string(),
            });
        }
        if ipv6.is_unspecified() || ipv6.is_multicast() {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "ipv6_unspecified_or_multicast_blocked".to_string(),
            });
        }
        if let Some(embedded_v4) = unwrap_embedded_ipv4_from_ipv6(ipv6) {
            // Evaluate embedded IPv4 first so ::ffff:169.254.169.254 reports IMDS block, and reject IPv4-mapped IPv6 smuggling.
            let _ = classify_ipv4_address(embedded_v4, &safe_err_url)?;
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: format!("ipv4_mapped_ipv6_smuggling_blocked (mapped={embedded_v4})"),
            });
        }
        let ipv6_tier = if ipv6.is_loopback() {
            EnablementEndpointTier::SovereignLoopback
        } else if (segs[0] & 0xfe00) == 0xfc00 {
            // Tailscale IPv6 ULA fd7a:115c:a1e0::/48 lives inside fc00::/7
            EnablementEndpointTier::PrivateLanCompute
        } else {
            EnablementEndpointTier::ExternalCloud
        };
        let is_ts6 = segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0;
        (format!("[{ipv6}]"), port, ipv6_tier, is_ts6)
    } else {
        if authority.contains('[') || authority.contains(']') {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "unexpected_bracket_in_authority".to_string(),
            });
        }
        let (host_raw, port) = if let Some((h, p)) = authority.split_once(':') {
            if p.contains(':') {
                return Err(EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url,
                    reason: "unbracketed_ipv6_or_multiple_colons".to_string(),
                });
            }
            let parsed_p =
                parse_strict_port(p).map_err(|e| EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url.clone(),
                    reason: e,
                })?;
            (h, Some(parsed_p))
        } else {
            (authority, None)
        };

        if host_raw.is_empty() {
            return Err(EndpointEnablementError::EndpointUrlBlocked {
                url: safe_err_url,
                reason: "empty_host".to_string(),
            });
        }

        if let Ok(ipv4) = Ipv4Addr::from_str(host_raw) {
            let v4_tier = classify_ipv4_address(ipv4, &safe_err_url)?;
            let is_ts4 = is_tailscale_cgnat_ipv4(ipv4);
            (ipv4.to_string(), port, v4_tier, is_ts4)
        } else {
            let lowered = host_raw.to_ascii_lowercase();
            let host = lowered.strip_suffix('.').unwrap_or(&lowered);
            if host.is_empty() || host.len() > 253 {
                return Err(EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url,
                    reason: "invalid_dns_host_length".to_string(),
                });
            }
            let labels: Vec<&str> = host.split('.').collect();
            for label in &labels {
                if label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                {
                    return Err(EndpointEnablementError::EndpointUrlBlocked {
                        url: safe_err_url,
                        reason: "invalid_dns_label_in_host".to_string(),
                    });
                }
            }
            if labels.iter().all(|l| is_non_canonical_numeric_ip_label(l)) {
                return Err(EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url,
                    reason: "non_canonical_numeric_or_hex_ip_forbidden".to_string(),
                });
            }

            // Spoofed subdomain blocking:
            // - `localhost.evil.com` (starts with `localhost.`)
            // - `evil.localhost` (ends with `.localhost`, only exact `localhost` is allowed)
            // - `127.0.0.1.evil.com`
            // - `openrouter.ai.evil.com`, `huggingface.co.evil.com`
            if (host != "localhost"
                && (host.starts_with("localhost.") || host.ends_with(".localhost")))
                || host.starts_with("127.0.0.1.")
                || host.contains(".openrouter.ai.")
                || host.starts_with("openrouter.ai.")
                || host.contains(".huggingface.co.")
                || host.starts_with("huggingface.co.")
            {
                return Err(EndpointEnablementError::EndpointUrlBlocked {
                    url: safe_err_url,
                    reason: format!("spoofed_subdomain_blocked ('{host}')"),
                });
            }

            let dns_tier = if host == "localhost" {
                EnablementEndpointTier::SovereignLoopback
            } else if domain_has_suffix_label(host, ".local")
                || domain_has_suffix_label(host, ".lan")
                || domain_has_suffix_label(host, ".home.arpa")
                || domain_has_suffix_label(host, ".ts.net")
            {
                EnablementEndpointTier::PrivateLanCompute
            } else if domain_matches_registrable(host, "huggingface.co") {
                EnablementEndpointTier::HuggingFaceProvider
            } else {
                if labels.len() < 2 {
                    return Err(EndpointEnablementError::EndpointUrlBlocked {
                        url: safe_err_url,
                        reason: format!("unqualified_single_label_host_blocked ('{host}')"),
                    });
                }
                EnablementEndpointTier::ExternalCloud
            };
            let is_ts_dns = domain_has_suffix_label(host, ".ts.net");
            (host.to_string(), port, dns_tier, is_ts_dns)
        }
    };

    // Enforce HTTPS on WAN tiers (HuggingFaceProvider and ExternalCloud).
    if matches!(
        tier,
        EnablementEndpointTier::HuggingFaceProvider | EnablementEndpointTier::ExternalCloud
    ) && scheme != "https"
    {
        return Err(EndpointEnablementError::EndpointUrlBlocked {
            url: safe_err_url,
            reason: format!(
                "cleartext_or_non_https_wan_scheme_forbidden (scheme='{scheme}', tier='{}')",
                tier.pascal_label()
            ),
        });
    }

    let effective_port = explicit_port.unwrap_or(default_port);
    let canonical_origin = format!("{scheme}://{normalized_host}:{effective_port}");
    let normalized_path = if path_raw.is_empty() || path_raw == "/" {
        "/v1".to_string()
    } else {
        path_raw.trim_end_matches('/').to_string()
    };
    let backend = detect_backend_kind(tier, &normalized_host, effective_port, backend_hint);
    let encrypted_transport = scheme == "https"
        || scheme == "mtls"
        || tier == EnablementEndpointTier::SovereignLoopback
        || is_tailscale_transport;

    Ok(ClassifiedEndpointOrigin {
        scheme,
        normalized_host,
        effective_port,
        canonical_origin,
        normalized_path,
        tier,
        backend,
        encrypted_transport,
    })
}

// ============================================================================
// 1. EE1 — Endpoint Discovery, Probing, Per-Origin Key Isolation & Scoring
// ============================================================================

/// Candidate endpoint descriptor supplied to [`evaluate_discover_and_probe_endpoints`] (`EE1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndpointProbeCandidate {
    /// Candidate OpenAI-compatible base URL (e.g. `"http://127.0.0.1:11434/v1"`).
    #[serde(alias = "endpoint", alias = "endpoint_url")]
    pub url: String,
    /// Optional human-readable label or server hint (`"ollama"`, `"lm_studio"`, `"vllm"`, etc.).
    #[serde(default)]
    pub backend_hint: Option<String>,
    /// Reported or advertised context window length in tokens (defaults by server family).
    #[serde(default)]
    pub context_length: Option<u32>,
    /// Whether native OpenAI tool/function calling is supported (`None` uses backend default).
    #[serde(default)]
    pub function_calling: Option<bool>,
    /// Whether SSE token streaming is supported (`None` defaults to `true`).
    #[serde(default)]
    pub streaming: Option<bool>,
    /// Whether structured thinking / reasoning traces are supported (`None` uses backend default).
    #[serde(default)]
    pub thinking_supported: Option<bool>,
    /// Measured health/models round-trip latency in milliseconds (`None` uses tier baseline).
    #[serde(default)]
    pub latency_ms: Option<u32>,
    /// Whether mTLS leaf certificate pinning is verified for a private LAN peer.
    #[serde(default)]
    pub mtls_verified: bool,
    /// Optional explicit origin override attempted by caller; mismatched origins fail closed (`EE1`).
    #[serde(default)]
    pub attempted_key_origin_override: Option<String>,
}

/// Request payload for [`evaluate_discover_and_probe_endpoints`] (`EE1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoverAndProbeEndpointsRequest {
    /// Candidate endpoints to classify, isolate, and score (`None` probes canonical preset cohort).
    #[serde(default)]
    pub candidates: Option<Vec<EndpointProbeCandidate>>,
    /// Optional OpenRouter API key held only in `Zeroizing` RAM and bound strictly to `https://openrouter.ai:443`.
    #[serde(default)]
    pub openrouter_api_key: Option<String>,
    /// Optional HuggingFace token held only in `Zeroizing` RAM and bound strictly to `https://router.huggingface.co:443`.
    #[serde(default, alias = "hf_api_key")]
    pub huggingface_api_key: Option<String>,
    /// Optional origin-keyed credential map (`"<scheme>://<host>[:<port>]"` -> raw token).
    #[serde(default)]
    pub origin_api_keys: BTreeMap<String, String>,
    /// Whether private LAN pairing is user-enabled (`true` by default during LAN discovery sweeps).
    #[serde(default = "default_true")]
    pub allow_private_lan: bool,
    /// Require mTLS or Tailscale WireGuard encryption on `PrivateLanCompute` candidates.
    #[serde(default)]
    pub require_lan_mtls: bool,
    /// Fail the entire call closed with [`EndpointEnablementError::EndpointUrlBlocked`] if any candidate is blocked.
    #[serde(default)]
    pub fail_closed_on_blocked_candidate: bool,
}

impl Drop for DiscoverAndProbeEndpointsRequest {
    fn drop(&mut self) {
        if let Some(ref mut k) = self.openrouter_api_key {
            k.zeroize();
        }
        if let Some(ref mut k) = self.huggingface_api_key {
            k.zeroize();
        }
        for val in self.origin_api_keys.values_mut() {
            val.zeroize();
        }
        self.origin_api_keys.clear();
    }
}

const fn default_true() -> bool {
    true
}

/// Per-candidate classification, `EE1` key-isolation audit, and capability readiness score.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbedEndpointEntry {
    /// Original sanitized URL (userinfo always stripped/blocked).
    pub url: String,
    /// Whether this candidate was blocked by URL/IMDS/spoofing/transport hardening.
    pub blocked: bool,
    /// Rejection reason when `blocked == true`.
    pub block_reason: Option<String>,
    /// Classified privacy tier (`None` when `blocked == true`).
    pub tier: Option<EnablementEndpointTier>,
    /// `PascalCase` tier label (`"SovereignLoopback"`, `"PrivateLanCompute"`, `"HuggingFaceProvider"`, `"ExternalCloud"`, or `"Blocked"`).
    pub tier_label: String,
    /// Detected server family (`None` when `blocked == true`).
    pub backend: Option<DetectedEndpointBackend>,
    /// Canonical origin (`"<scheme>://<host>:<port>"`) when valid.
    pub canonical_origin: Option<String>,
    /// Effective context window length in tokens.
    pub context_length: u32,
    /// Whether native function/tool calling is supported.
    pub function_calling: bool,
    /// Whether SSE token streaming is supported.
    pub streaming: bool,
    /// Whether reasoning/thinking budget traces are supported.
    pub thinking_supported: bool,
    /// Measured or baseline round-trip probe latency in milliseconds.
    pub latency_ms: u32,
    /// UI privacy badge string.
    pub privacy_badge: String,
    /// Whether an origin-matched API key is authorized for attachment (`false` on all loopback/LAN/unrelated hosts).
    pub api_key_attached: bool,
    /// Verified key origin bound to this endpoint (`None` whenever `api_key_attached == false`).
    pub bound_key_origin: Option<String>,
    /// Non-secret 8-hex SHA-256 fingerprint prefix of the origin-matched key (`None` when unauthenticated).
    pub key_fingerprint_prefix8: Option<String>,
    /// Normalized capability readiness score in `` `[0.0, 1.0]` ``.
    pub readiness_score: f64,
}

/// Discovery, classification, `EE1` per-origin key-isolation, and readiness report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscoverAndProbeEndpointsReport {
    /// Always `true` when discovery evaluation completed without a fatal policy breach.
    pub ok: bool,
    /// Per-candidate classification and readiness results.
    pub endpoints: Vec<ProbedEndpointEntry>,
    /// Count of valid, unblocked endpoints ready for registration.
    pub usable_count: usize,
    /// Count of spoofed, IMDS, credential-embedded, or transport-blocked candidates rejected.
    pub blocked_count: usize,
    /// Highest-scoring unblocked endpoint URL (`None` if all candidates were blocked).
    pub recommended_primary_url: Option<String>,
    /// Confirms `EE1` per-origin API-key isolation was enforced across all candidates (`true`).
    pub ee1_per_origin_key_isolation_enforced: bool,
    /// Count of cross-origin API-key forwarding leaks (`0`).
    pub cross_origin_key_leaks: usize,
    /// Plaintext API-key bytes persisted to disk (`0`).
    pub persisted_plaintext_key_bytes: usize,
    /// Ambient cloud egress bytes incurred by pure-Rust classification (`0`).
    pub cloud_egress_bytes: u64,
}

fn default_discovery_candidates() -> Vec<EndpointProbeCandidate> {
    vec![
        EndpointProbeCandidate {
            url: CANONICAL_BUNDLED_270M_LOOPBACK_URL.to_string(),
            backend_hint: Some("bundled_functiongemma".to_string()),
            context_length: Some(8_192),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(false),
            latency_ms: Some(4),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
        EndpointProbeCandidate {
            url: "http://127.0.0.1:11434/v1".to_string(),
            backend_hint: Some("ollama".to_string()),
            context_length: Some(32_768),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(true),
            latency_ms: Some(12),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
        EndpointProbeCandidate {
            url: "http://127.0.0.1:1234/v1".to_string(),
            backend_hint: Some("lm_studio".to_string()),
            context_length: Some(32_768),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(true),
            latency_ms: Some(14),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
        EndpointProbeCandidate {
            url: "http://127.0.0.1:8080/v1".to_string(),
            backend_hint: Some("llama_cpp".to_string()),
            context_length: Some(32_768),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(true),
            latency_ms: Some(9),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
        EndpointProbeCandidate {
            url: "http://127.0.0.1:8000/v1".to_string(),
            backend_hint: Some("vllm".to_string()),
            context_length: Some(65_536),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(true),
            latency_ms: Some(15),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
        EndpointProbeCandidate {
            url: "http://127.0.0.1:30000/v1".to_string(),
            backend_hint: Some("sglang".to_string()),
            context_length: Some(65_536),
            function_calling: Some(true),
            streaming: Some(true),
            thinking_supported: Some(true),
            latency_ms: Some(15),
            mtls_verified: false,
            attempted_key_origin_override: None,
        },
    ]
}

fn key_fingerprint8(secret: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"selfware-mobile:v1:ee1-key-fp:");
    h.update(secret.as_bytes());
    hex::encode(&h.finalize()[..4])
}

fn compute_endpoint_readiness_score(
    tier: EnablementEndpointTier,
    context_length: u32,
    function_calling: bool,
    streaming: bool,
    thinking_supported: bool,
    latency_ms: u32,
    encrypted_transport: bool,
) -> f64 {
    let tier_weight = match tier {
        EnablementEndpointTier::SovereignLoopback => 0.34,
        EnablementEndpointTier::PrivateLanCompute => {
            if encrypted_transport {
                0.29
            } else {
                0.20
            }
        }
        EnablementEndpointTier::HuggingFaceProvider => 0.22,
        EnablementEndpointTier::ExternalCloud => 0.20,
    };
    let fc_weight = if function_calling { 0.26 } else { 0.04 };
    let stream_weight = if streaming { 0.10 } else { 0.0 };
    let think_weight = if thinking_supported { 0.06 } else { 0.02 };
    let ctx_norm = ((context_length.min(131_072) as f64) / 131_072.0).sqrt() * 0.14;
    let lat_norm = (1.0 / (1.0 + (latency_ms as f64) / 120.0)) * 0.10;
    let raw = (tier_weight + fc_weight + stream_weight + think_weight + ctx_norm + lat_norm)
        .clamp(0.0, 1.0);
    (raw * 10_000.0).round() / 10_000.0
}

/// Classify candidate endpoints, enforce `EE1` per-origin API-key isolation, block spoofed/IMDS
/// URLs, and score capability readiness (`0 B` cloud egress).
pub fn evaluate_discover_and_probe_endpoints(
    req: &DiscoverAndProbeEndpointsRequest,
) -> Result<DiscoverAndProbeEndpointsReport, EndpointEnablementError> {
    let candidates = match &req.candidates {
        Some(list) => {
            if list.is_empty() {
                return Err(EndpointEnablementError::InvalidInput {
                    reason: "candidates list must not be empty when explicitly supplied"
                        .to_string(),
                });
            }
            if list.len() > MAX_ENABLEMENT_CANDIDATES {
                return Err(EndpointEnablementError::InputCapExceeded {
                    field: "candidates",
                    count: list.len(),
                    max: MAX_ENABLEMENT_CANDIDATES,
                });
            }
            list.clone()
        }
        None => default_discovery_candidates(),
    };

    // Build Zeroizing origin-scoped keyring: canonical_origin -> Zeroizing<String>.
    let mut origin_keyring: BTreeMap<String, Zeroizing<String>> = BTreeMap::new();
    if let Some(ref or_key) = req.openrouter_api_key {
        let trimmed = or_key.trim();
        if !trimmed.is_empty() {
            origin_keyring.insert(
                "https://openrouter.ai:443".to_string(),
                Zeroizing::new(trimmed.to_string()),
            );
        }
    }
    if let Some(ref hf_key) = req.huggingface_api_key {
        let trimmed = hf_key.trim();
        if !trimmed.is_empty() {
            origin_keyring.insert(
                "https://router.huggingface.co:443".to_string(),
                Zeroizing::new(trimmed.to_string()),
            );
        }
    }
    for (origin_url, raw_secret) in &req.origin_api_keys {
        let trimmed = raw_secret.trim();
        if trimmed.is_empty() {
            continue;
        }
        let classified_key_origin = classify_candidate_endpoint_url(origin_url, None)?;
        // Never allow binding cloud API keys to blocked/loopback origins if mismatched; store exact canonical origin.
        origin_keyring.insert(
            classified_key_origin.canonical_origin,
            Zeroizing::new(trimmed.to_string()),
        );
    }

    let mut entries = Vec::with_capacity(candidates.len());
    let mut usable_count = 0usize;
    let mut blocked_count = 0usize;
    let mut best_url: Option<(f64, String)> = None;

    for cand in &candidates {
        let safe_url = sanitize_url_for_error(cand.url.trim());
        let classified =
            match classify_candidate_endpoint_url(&cand.url, cand.backend_hint.as_deref()) {
                Ok(c) => c,
                Err(err) => {
                    if req.fail_closed_on_blocked_candidate {
                        return Err(err);
                    }
                    blocked_count += 1;
                    entries.push(ProbedEndpointEntry {
                        url: safe_url,
                        blocked: true,
                        block_reason: Some(err.to_string()),
                        tier: None,
                        tier_label: "Blocked".to_string(),
                        backend: None,
                        canonical_origin: None,
                        context_length: 0,
                        function_calling: false,
                        streaming: false,
                        thinking_supported: false,
                        latency_ms: 0,
                        privacy_badge: "blocked_unsafe_endpoint".to_string(),
                        api_key_attached: false,
                        bound_key_origin: None,
                        key_fingerprint_prefix8: None,
                        readiness_score: 0.0,
                    });
                    continue;
                }
            };

        // Check LAN policy gates when tier == PrivateLanCompute.
        if classified.tier == EnablementEndpointTier::PrivateLanCompute {
            if !req.allow_private_lan {
                let reason = "private_lan_pairing_disabled".to_string();
                if req.fail_closed_on_blocked_candidate {
                    return Err(EndpointEnablementError::EndpointUrlBlocked {
                        url: safe_url,
                        reason,
                    });
                }
                blocked_count += 1;
                entries.push(ProbedEndpointEntry {
                    url: safe_url,
                    blocked: true,
                    block_reason: Some(reason),
                    tier: Some(classified.tier),
                    tier_label: classified.tier.pascal_label().to_string(),
                    backend: Some(classified.backend),
                    canonical_origin: Some(classified.canonical_origin),
                    context_length: 0,
                    function_calling: false,
                    streaming: false,
                    thinking_supported: false,
                    latency_ms: 0,
                    privacy_badge: "blocked_lan_disabled".to_string(),
                    api_key_attached: false,
                    bound_key_origin: None,
                    key_fingerprint_prefix8: None,
                    readiness_score: 0.0,
                });
                continue;
            }
            let lan_encrypted = classified.encrypted_transport || cand.mtls_verified;
            if req.require_lan_mtls && !lan_encrypted {
                let reason = "lan_mtls_or_tailscale_encryption_required".to_string();
                if req.fail_closed_on_blocked_candidate {
                    return Err(EndpointEnablementError::EndpointUrlBlocked {
                        url: safe_url,
                        reason,
                    });
                }
                blocked_count += 1;
                entries.push(ProbedEndpointEntry {
                    url: safe_url,
                    blocked: true,
                    block_reason: Some(reason),
                    tier: Some(classified.tier),
                    tier_label: classified.tier.pascal_label().to_string(),
                    backend: Some(classified.backend),
                    canonical_origin: Some(classified.canonical_origin),
                    context_length: 0,
                    function_calling: false,
                    streaming: false,
                    thinking_supported: false,
                    latency_ms: 0,
                    privacy_badge: "blocked_unencrypted_lan".to_string(),
                    api_key_attached: false,
                    bound_key_origin: None,
                    key_fingerprint_prefix8: None,
                    readiness_score: 0.0,
                });
                continue;
            }
        }

        // EE1 strict cross-origin key override check:
        if let Some(ref override_origin_raw) = cand.attempted_key_origin_override {
            let override_classified = classify_candidate_endpoint_url(override_origin_raw, None)?;
            if override_classified.canonical_origin != classified.canonical_origin {
                return Err(EndpointEnablementError::CrossOriginApiKeyLeakBlocked {
                    key_origin: override_classified.canonical_origin,
                    target_origin: classified.canonical_origin,
                });
            }
        }

        // EE1 per-origin API-key lookup:
        // Never forward OpenRouter/HF/cloud keys to SovereignLoopback, PrivateLanCompute, or any non-matching origin.
        let (api_key_attached, bound_key_origin, key_fp) = match classified.tier {
            EnablementEndpointTier::SovereignLoopback
            | EnablementEndpointTier::PrivateLanCompute => (false, None, None),
            EnablementEndpointTier::HuggingFaceProvider | EnablementEndpointTier::ExternalCloud => {
                if let Some(secret_buf) = origin_keyring.get(&classified.canonical_origin) {
                    (
                        true,
                        Some(classified.canonical_origin.clone()),
                        Some(key_fingerprint8(secret_buf.as_str())),
                    )
                } else {
                    (false, None, None)
                }
            }
        };

        let default_ctx = match classified.backend {
            DetectedEndpointBackend::BundledFunctionGemma => 8_192,
            DetectedEndpointBackend::Ollama
            | DetectedEndpointBackend::LmStudio
            | DetectedEndpointBackend::LlamaCppOrMlx => 32_768,
            DetectedEndpointBackend::Vllm
            | DetectedEndpointBackend::Sglang
            | DetectedEndpointBackend::MtlsLanOrTailscalePeer => 65_536,
            DetectedEndpointBackend::OpenRouter | DetectedEndpointBackend::HuggingFaceRouter => {
                131_072
            }
            DetectedEndpointBackend::ExternalOpenAiCompatible => 32_768,
        };
        let context_length = cand.context_length.unwrap_or(default_ctx).max(512);
        let function_calling = cand.function_calling.unwrap_or(true);
        let streaming = cand.streaming.unwrap_or(true);
        let thinking_supported = cand.thinking_supported.unwrap_or(!matches!(
            classified.backend,
            DetectedEndpointBackend::BundledFunctionGemma
        ));
        let default_latency = match classified.tier {
            EnablementEndpointTier::SovereignLoopback => 8,
            EnablementEndpointTier::PrivateLanCompute => 22,
            EnablementEndpointTier::HuggingFaceProvider => 140,
            EnablementEndpointTier::ExternalCloud => 160,
        };
        let latency_ms = cand.latency_ms.unwrap_or(default_latency);
        let encrypted_transport = classified.encrypted_transport || cand.mtls_verified;

        let readiness_score = compute_endpoint_readiness_score(
            classified.tier,
            context_length,
            function_calling,
            streaming,
            thinking_supported,
            latency_ms,
            encrypted_transport,
        );

        let canonical_url = format!(
            "{}://{}:{}{}",
            classified.scheme,
            classified.normalized_host,
            classified.effective_port,
            classified.normalized_path
        );

        usable_count += 1;
        match &best_url {
            Some((best_score, _)) if *best_score >= readiness_score => {}
            _ => best_url = Some((readiness_score, canonical_url.clone())),
        }

        entries.push(ProbedEndpointEntry {
            url: canonical_url,
            blocked: false,
            block_reason: None,
            tier: Some(classified.tier),
            tier_label: classified.tier.pascal_label().to_string(),
            backend: Some(classified.backend),
            canonical_origin: Some(classified.canonical_origin),
            context_length,
            function_calling,
            streaming,
            thinking_supported,
            latency_ms,
            privacy_badge: classified.tier.privacy_badge().to_string(),
            api_key_attached,
            bound_key_origin,
            key_fingerprint_prefix8: key_fp,
            readiness_score,
        });
    }

    Ok(DiscoverAndProbeEndpointsReport {
        ok: true,
        endpoints: entries,
        usable_count,
        blocked_count,
        recommended_primary_url: best_url.map(|(_, u)| u),
        ee1_per_origin_key_isolation_enforced: true,
        cross_origin_key_leaks: 0,
        persisted_plaintext_key_bytes: 0,
        cloud_egress_bytes: 0,
    })
}

// ============================================================================
// 2. EE3 — Hardware-Aware Local Inference Stack Planner & Command Builder
// ============================================================================

/// Supported local inference stack runtime engines (`EE3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalInferenceEngineKind {
    /// Built-in pure-Rust mobile/desktop inference runtime (`selfware-rust-native`).
    #[serde(
        alias = "selfware-rust-native",
        alias = "selfware_rust_native",
        alias = "rust_native"
    )]
    InProcessRust,
    /// `llama.cpp` HTTP server (`llama-server`).
    #[serde(alias = "llama-server", alias = "llama.cpp", alias = "llama_cpp")]
    LlamaServer,
    /// Apple Silicon MLX LM server (`mlx_lm.server`).
    #[serde(alias = "mlx", alias = "mlx_lm.server")]
    MlxLmServer,
    /// Local Ollama daemon (`ollama serve`).
    #[serde(alias = "ollama")]
    OllamaServe,
    /// Local Strata tensor/inference engine (`strata_engine`).
    #[serde(alias = "strata", alias = "strata-engine")]
    StrataEngine,
}

impl LocalInferenceEngineKind {
    /// Canonical runtime binary or engine identifier string.
    pub const fn canonical_engine_id(self) -> &'static str {
        match self {
            Self::InProcessRust => SELFWARE_RUST_NATIVE_ENGINE_ID,
            Self::LlamaServer => "llama-server",
            Self::MlxLmServer => "mlx_lm.server",
            Self::OllamaServe => "ollama",
            Self::StrataEngine => "strata-engine",
        }
    }

    /// Canonical default loopback port for this local runtime.
    pub const fn default_port(self) -> u16 {
        match self {
            Self::InProcessRust => 8787,
            Self::LlamaServer | Self::MlxLmServer => 8080,
            Self::OllamaServe => 11434,
            Self::StrataEngine => 8088,
        }
    }
}

const fn default_local_engine() -> LocalInferenceEngineKind {
    LocalInferenceEngineKind::InProcessRust
}

fn default_bind_host() -> String {
    "127.0.0.1".to_string()
}

fn default_local_model_id() -> String {
    "functiongemma-270m-it-UD-Q6_K_XL.gguf".to_string()
}

const fn default_total_ram_mb() -> u64 {
    8_192
}

const fn default_available_ram_mb() -> u64 {
    4_096
}

const fn default_model_ram_mb() -> u64 {
    320
}

const fn default_safety_margin_mb() -> u64 {
    DEFAULT_LOCAL_STACK_SAFETY_MARGIN_MB
}

const fn default_local_context_length() -> u32 {
    8_192
}

const fn default_local_threads() -> u16 {
    4
}

/// Request payload for [`evaluate_spawn_local_inference_stack`] (`EE3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnLocalInferenceStackRequest {
    /// Target local inference runtime (`in_process_rust`, `llama_server`, `mlx_lm_server`, `ollama_serve`, `strata_engine`).
    #[serde(default = "default_local_engine", alias = "engine", alias = "backend")]
    pub engine_kind: LocalInferenceEngineKind,
    /// Requested bind host (must be `"127.0.0.1"` or `"localhost"`; `"0.0.0.0"` / LAN / WAN fails closed).
    #[serde(default = "default_bind_host")]
    pub bind_host: String,
    /// Optional loopback TCP port (`1024..=65535`; defaults to the engine's canonical port).
    #[serde(default, alias = "port")]
    pub bind_port: Option<u16>,
    /// Local GGUF/MLX model path or verified model tag.
    #[serde(
        default = "default_local_model_id",
        alias = "model",
        alias = "model_id"
    )]
    pub model_path: String,
    /// Total physical device RAM in MiB (`<= 8,192` locks 4-bit KV quantization).
    #[serde(default = "default_total_ram_mb")]
    pub total_ram_mb: u64,
    /// Currently available device RAM budget in MiB.
    #[serde(default = "default_available_ram_mb")]
    pub available_ram_mb: u64,
    /// Model weights RAM requirement in MiB.
    #[serde(default = "default_model_ram_mb")]
    pub model_ram_mb: u64,
    /// Optional explicit KV-cache RAM requirement in MiB (`None` estimates from `context_length` and KV bits).
    #[serde(default)]
    pub kv_ram_mb: Option<u64>,
    /// Reserved OS / UI safety margin in MiB (defaults to `512`).
    #[serde(default = "default_safety_margin_mb")]
    pub safety_margin_mb: u64,
    /// Requested KV-cache precision (`gsq_q4_0`, `rotated_q4_0`, `turboquant_k3v2`, `q8_0`, `f16`).
    #[serde(default, alias = "requested_kv_precision", alias = "kv_cache_quant")]
    pub kv_precision: Option<String>,
    /// Requested context window length in tokens (default `8,192`).
    #[serde(default = "default_local_context_length")]
    pub context_length: u32,
    /// Requested CPU worker thread count (default `4`).
    #[serde(default = "default_local_threads")]
    pub threads: u16,
    /// Enable `--ple` per-layer-embedding / n-gram SSD mmap offload (`EE3`).
    #[serde(default, alias = "ple_enabled")]
    pub enable_ple_ngram_ssd_mmap: bool,
    /// Optional local file path for `--ple` n-gram SSD mmap cache.
    #[serde(default)]
    pub ple_mmap_path: Option<String>,
    /// Optional local file path for vision multimodal projector (`--mmproj`).
    #[serde(default)]
    pub mmproj_path: Option<String>,
    /// Current OS thermal posture (`0 = nominal`, `1 = fair`, `2 = serious`, `3 = critical_downshift`, `>= 4 = emergency_refuse`).
    #[serde(default)]
    pub thermal_level: u8,
    /// When `true`, `thermal_level >= 3` refuses immediately instead of downshifting at level `3`.
    #[serde(default)]
    pub refuse_on_thermal_level_3: bool,
}

/// Hardware-verified local inference stack plan and command specification (`EE3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnLocalInferenceStackReport {
    /// Always `true` when `EE3` hardware, loopback, KV, and thermal checks passed.
    pub ok: bool,
    /// Selected local inference engine kind.
    pub engine_kind: LocalInferenceEngineKind,
    /// Canonical runtime/binary identifier (`"selfware-rust-native"`, `"llama-server"`, etc.).
    pub canonical_engine_id: String,
    /// Verified loopback bind socket address (`"127.0.0.1:<port>"`).
    pub bind_addr: String,
    /// Verified loopback OpenAI-compatible v1 endpoint (`"http://127.0.0.1:<port>/v1"`).
    pub endpoint_url: String,
    /// Effective KV cache quantization selected/enforced (`"gsq_q4_0"`, `"rotated_q4_0"`, `"turboquant_k3v2"`, etc.).
    pub kv_precision: String,
    /// Whether 4-bit KV quantization was locked due to `total_ram_mb <= 8192` or thermal downshift.
    pub low_ram_4bit_kv_enforced: bool,
    /// Model RAM budget in MiB.
    pub model_ram_mb: u64,
    /// Effective KV cache RAM budget in MiB.
    pub kv_ram_mb: u64,
    /// Safety margin RAM in MiB.
    pub safety_margin_mb: u64,
    /// Total required RAM (`model_ram_mb + kv_ram_mb + safety_margin_mb`) in MiB.
    pub total_required_ram_mb: u64,
    /// Available RAM budget in MiB (`total_required_ram_mb <= available_ram_mb`).
    pub available_ram_mb: u64,
    /// Remaining headroom (`available_ram_mb - total_required_ram_mb`) in MiB.
    pub headroom_ram_mb: u64,
    /// Effective context window length in tokens (after any thermal downshift).
    pub effective_context_length: u32,
    /// Effective worker thread count (after any thermal downshift).
    pub effective_threads: u16,
    /// Whether `--ple` n-gram SSD mmap offload is active.
    pub ple_ngram_ssd_mmap_enabled: bool,
    /// Whether `--mmproj` vision projector is active.
    pub mmproj_enabled: bool,
    /// Supported modalities (`["text"]` or `["text", "vision"]`).
    pub modalities: Vec<String>,
    /// Whether `thermal_level == 3` triggered an automatic low-power downshift.
    pub thermal_downshifted: bool,
    /// Reported thermal action (`"nominal"`, `"downshifted_level3_low_power"`).
    pub thermal_policy_action: String,
    /// Argument vector ready for direct `Command::new(&argv[0]).args(&argv[1..])` execution (zero shell).
    pub argv: Vec<String>,
    /// Environment variables bound exclusively to the local server process (e.g. `OLLAMA_HOST=127.0.0.1:11434`).
    pub env: BTreeMap<String, String>,
    /// Ambient cloud network egress bytes (`0`).
    pub cloud_egress_bytes: u64,
}

fn validate_local_artifact_path(field: &str, raw: &str) -> Result<String, EndpointEnablementError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!("'{field}' must not be empty"),
        });
    }
    if trimmed.len() > 1024 {
        return Err(EndpointEnablementError::InputCapExceeded {
            field: "local_artifact_path",
            count: trimmed.len(),
            max: 1024,
        });
    }
    if trimmed.chars().any(|c| c.is_control())
        || contains_bidi_or_smuggling_chars(trimmed)
        || trimmed.contains([';', '|', '&', '$', '`', '\0', '\n', '\r'])
    {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!("'{field}' contains forbidden control, shell, or BiDi characters"),
        });
    }
    if trimmed.starts_with('-') {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!("'{field}' must not start with '-' option prefix"),
        });
    }
    if trimmed.split(['/', '\\']).any(|seg| seg == "..") {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!("'{field}' must not contain '..' path traversal segments"),
        });
    }
    Ok(trimmed.to_string())
}

fn is_4bit_or_sub4bit_kv(kv: &str) -> bool {
    matches!(kv, "gsq_q4_0" | "rotated_q4_0" | "turboquant_k3v2" | "q4_0")
}

fn normalize_kv_precision_name(raw: &str) -> Result<&'static str, EndpointEnablementError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gsq_q4_0" | "gsq-q4_0" | "gsq-q4-0" | "gsq4" | "gsq" | "gsq_rco" | "gsq-rco"
        | "gsqrco" | "gsqq4_0" | "rco_gsq" => Ok("gsq_q4_0"),
        "rotated_q4_0" | "rotated-q4_0" | "rotatedq4_0" => Ok("rotated_q4_0"),
        "turboquant_k3v2" | "turboquant-k3v2" | "k3v2" => Ok("turboquant_k3v2"),
        "q4_0" => Ok("gsq_q4_0"),
        "q8_0" => Ok("q8_0"),
        "f16" | "fp16" => Ok("f16"),
        "bf16" => Ok("bf16"),
        "f32" | "fp32" => Ok("f32"),
        other => Err(EndpointEnablementError::InvalidInput {
            reason: format!("unsupported kv_precision '{other}'"),
        }),
    }
}

/// Normalize a requested KV-cache precision name or fall back to [`DEFAULT_GSQ_RCO_KV_FALLBACK`]
/// (`"gsq_q4_0"`) when `None`, blank, or unrecognized.
pub fn resolve_kv_precision_or_gsq_rco_fallback(raw: Option<&str>) -> &'static str {
    raw.and_then(|s| normalize_kv_precision_name(s).ok())
        .unwrap_or(DEFAULT_GSQ_RCO_KV_FALLBACK)
}

fn estimate_kv_ram_mb(context_length: u32, kv_precision: &str) -> u64 {
    let tokens = u64::from(context_length.max(512));
    match kv_precision {
        "turboquant_k3v2" => (tokens / 96).max(24),
        "gsq_q4_0" | "rotated_q4_0" => (tokens / 64).max(32),
        "q8_0" => (tokens / 32).max(64),
        _ => (tokens / 16).max(128),
    }
}

/// Plan and validate a hardware-aware local inference stack command/config (`EE3`, `0 B` egress).
pub fn evaluate_spawn_local_inference_stack(
    req: &SpawnLocalInferenceStackRequest,
) -> Result<SpawnLocalInferenceStackReport, EndpointEnablementError> {
    // 1. Strict 127.0.0.1:<port> loopback bind enforcement.
    let bind_trimmed = req.bind_host.trim();
    if !bind_trimmed.eq_ignore_ascii_case("127.0.0.1")
        && !bind_trimmed.eq_ignore_ascii_case("localhost")
    {
        return Err(
            EndpointEnablementError::LocalStackNonLoopbackBindForbidden {
                requested_bind: bind_trimmed.to_string(),
            },
        );
    }
    let port = req
        .bind_port
        .unwrap_or_else(|| req.engine_kind.default_port());
    if port < 1024 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!("local stack port {port} must be unprivileged (1024..=65535)"),
        });
    }
    let bind_addr = format!("127.0.0.1:{port}");
    let endpoint_url = format!("http://127.0.0.1:{port}/v1");

    // 2. Thermal gate (`thermal_level >= 3`).
    if req.thermal_level >= 4
        || (req.thermal_level >= LOCAL_STACK_THERMAL_GATE_LEVEL && req.refuse_on_thermal_level_3)
    {
        return Err(EndpointEnablementError::LocalStackThermalRefused {
            thermal_level: req.thermal_level,
            reason: "device thermal posture critical; refusing local stack spawn to prevent OS thermal shutdown".to_string(),
        });
    }
    let thermal_downshifted = req.thermal_level == LOCAL_STACK_THERMAL_GATE_LEVEL;
    let thermal_policy_action = if thermal_downshifted {
        "downshifted_level3_low_power".to_string()
    } else {
        "nominal".to_string()
    };

    // 3. Validate local paths.
    let clean_model = validate_local_artifact_path("model_path", &req.model_path)?;
    let clean_ple_path = match &req.ple_mmap_path {
        Some(p) if !p.trim().is_empty() => Some(validate_local_artifact_path("ple_mmap_path", p)?),
        _ => None,
    };
    let ple_enabled = req.enable_ple_ngram_ssd_mmap || clean_ple_path.is_some();
    let clean_mmproj_path = match &req.mmproj_path {
        Some(p) if !p.trim().is_empty() => Some(validate_local_artifact_path("mmproj_path", p)?),
        _ => None,
    };
    let mmproj_enabled = clean_mmproj_path.is_some();

    // 4. 4-bit KV enforcement when `total_ram_mb <= 8192` (or thermal downshift).
    let low_ram_device = req.total_ram_mb <= LOW_RAM_4BIT_KV_THRESHOLD_MB;
    let mut kv_precision = match &req.kv_precision {
        Some(raw) if !raw.trim().is_empty() => {
            let norm = normalize_kv_precision_name(raw)?;
            if low_ram_device && !is_4bit_or_sub4bit_kv(norm) {
                return Err(EndpointEnablementError::LowRam4BitKvRequired {
                    total_ram_mb: req.total_ram_mb,
                    requested_kv: norm.to_string(),
                });
            }
            norm.to_string()
        }
        _ => {
            if req.total_ram_mb <= 4_096 || thermal_downshifted {
                "turboquant_k3v2".to_string()
            } else if low_ram_device {
                "gsq_q4_0".to_string()
            } else {
                "rotated_q4_0".to_string()
            }
        }
    };
    if thermal_downshifted && !is_4bit_or_sub4bit_kv(&kv_precision) {
        kv_precision = "turboquant_k3v2".to_string();
    }

    // 5. Effective context & threads (applying thermal downshift when thermal_level == 3).
    if req.context_length < 512 || req.context_length > 262_144 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!(
                "context_length {} out of supported local bounds (512..=262144)",
                req.context_length
            ),
        });
    }
    let effective_context_length = if thermal_downshifted {
        req.context_length.min(2_048)
    } else {
        req.context_length
    };
    let effective_threads = if thermal_downshifted {
        req.threads.clamp(1, 2)
    } else {
        req.threads.clamp(1, 32)
    };

    // 6. Strict RAM budget check: model_ram_mb + kv_ram_mb + safety_margin_mb <= available_ram_mb.
    if req.model_ram_mb == 0 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "model_ram_mb must be > 0".to_string(),
        });
    }
    let kv_ram_mb = req
        .kv_ram_mb
        .unwrap_or_else(|| estimate_kv_ram_mb(effective_context_length, &kv_precision));
    let total_required_ram_mb = req
        .model_ram_mb
        .saturating_add(kv_ram_mb)
        .saturating_add(req.safety_margin_mb);
    if total_required_ram_mb > req.available_ram_mb {
        return Err(EndpointEnablementError::LocalStackRamExceeded {
            model_ram_mb: req.model_ram_mb,
            kv_ram_mb,
            safety_margin_mb: req.safety_margin_mb,
            required_ram_mb: total_required_ram_mb,
            available_ram_mb: req.available_ram_mb,
        });
    }
    let headroom_ram_mb = req.available_ram_mb - total_required_ram_mb;

    // 7. Build deterministic argv + env without shell interpolation.
    let mut env = BTreeMap::new();
    let argv = match req.engine_kind {
        LocalInferenceEngineKind::InProcessRust => {
            let mut a = vec![
                SELFWARE_RUST_NATIVE_ENGINE_ID.to_string(),
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                port.to_string(),
                "--model".to_string(),
                clean_model,
                "--ctx-size".to_string(),
                effective_context_length.to_string(),
                "--kv-quant".to_string(),
                kv_precision.clone(),
                "--threads".to_string(),
                effective_threads.to_string(),
            ];
            if ple_enabled {
                a.push("--ple".to_string());
                if let Some(ref ple_p) = clean_ple_path {
                    a.push("--ple-mmap".to_string());
                    a.push(ple_p.clone());
                }
            }
            if let Some(ref mm_p) = clean_mmproj_path {
                a.push("--mmproj".to_string());
                a.push(mm_p.clone());
            }
            a
        }
        LocalInferenceEngineKind::LlamaServer | LocalInferenceEngineKind::StrataEngine => {
            let bin = req.engine_kind.canonical_engine_id().to_string();
            let llama_kv = match kv_precision.as_str() {
                "gsq_q4_0" | "rotated_q4_0" | "turboquant_k3v2" => "q4_0",
                other => other,
            };
            let mut a = vec![
                bin,
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                port.to_string(),
                "-m".to_string(),
                clean_model,
                "-c".to_string(),
                effective_context_length.to_string(),
                "-t".to_string(),
                effective_threads.to_string(),
                "--cache-type-k".to_string(),
                llama_kv.to_string(),
                "--cache-type-v".to_string(),
                llama_kv.to_string(),
                "--jinja".to_string(),
            ];
            if ple_enabled {
                a.push("--ple".to_string());
                if let Some(ref ple_p) = clean_ple_path {
                    a.push("--ple-mmap".to_string());
                    a.push(ple_p.clone());
                }
            }
            if let Some(ref mm_p) = clean_mmproj_path {
                a.push("--mmproj".to_string());
                a.push(mm_p.clone());
            }
            a
        }
        LocalInferenceEngineKind::MlxLmServer => {
            let mut a = vec![
                "mlx_lm.server".to_string(),
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                port.to_string(),
                "--model".to_string(),
                clean_model,
                "--max-kv-size".to_string(),
                effective_context_length.to_string(),
            ];
            if is_4bit_or_sub4bit_kv(&kv_precision) {
                a.push("--kv-bits".to_string());
                a.push("4".to_string());
            }
            if ple_enabled {
                a.push("--ple".to_string());
            }
            if let Some(ref mm_p) = clean_mmproj_path {
                a.push("--mmproj".to_string());
                a.push(mm_p.clone());
            }
            a
        }
        LocalInferenceEngineKind::OllamaServe => {
            env.insert("OLLAMA_HOST".to_string(), bind_addr.clone());
            env.insert(
                "OLLAMA_CONTEXT_LENGTH".to_string(),
                effective_context_length.to_string(),
            );
            if is_4bit_or_sub4bit_kv(&kv_precision) {
                env.insert("OLLAMA_KV_CACHE_TYPE".to_string(), "q4_0".to_string());
            }
            let mut a = vec!["ollama".to_string(), "serve".to_string()];
            if ple_enabled {
                env.insert("SELFWARE_OLLAMA_PLE_MMAP".to_string(), "1".to_string());
            }
            if let Some(ref mm_p) = clean_mmproj_path {
                env.insert("SELFWARE_OLLAMA_MMPROJ".to_string(), mm_p.clone());
            }
            let _ = clean_model;
            a.shrink_to_fit();
            a
        }
    };

    let modalities = if mmproj_enabled {
        vec!["text".to_string(), "vision".to_string()]
    } else {
        vec!["text".to_string()]
    };

    Ok(SpawnLocalInferenceStackReport {
        ok: true,
        engine_kind: req.engine_kind,
        canonical_engine_id: req.engine_kind.canonical_engine_id().to_string(),
        bind_addr,
        endpoint_url,
        kv_precision,
        low_ram_4bit_kv_enforced: low_ram_device || thermal_downshifted,
        model_ram_mb: req.model_ram_mb,
        kv_ram_mb,
        safety_margin_mb: req.safety_margin_mb,
        total_required_ram_mb,
        available_ram_mb: req.available_ram_mb,
        headroom_ram_mb,
        effective_context_length,
        effective_threads,
        ple_ngram_ssd_mmap_enabled: ple_enabled,
        mmproj_enabled,
        modalities,
        thermal_downshifted,
        thermal_policy_action,
        argv,
        env,
        cloud_egress_bytes: 0,
    })
}

// ============================================================================
// 3. EE2 — OpenRouter Zero-Data-Retention Airlock & Tool-Calling Catalog Filter
// ============================================================================

/// Candidate OpenRouter catalog model entry evaluated by [`evaluate_connect_openrouter_catalog`] (`EE2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenRouterCatalogModelEntry {
    /// OpenRouter canonical model slug (e.g. `"qwen/qwen3-coder-30b-a3b-instruct"`).
    #[serde(alias = "id")]
    pub model_id: String,
    /// Human-readable display title.
    #[serde(default)]
    pub display_name: String,
    /// Maximum context window in tokens.
    #[serde(default = "default_or_ctx")]
    pub context_length: u32,
    /// Whether native OpenAI tool/function calling is supported (`EE2` requires `true`).
    #[serde(default)]
    pub tool_calling: bool,
    /// Whether Zero-Data-Retention (`data_collection == "deny"`) endpoints exist for this model.
    #[serde(default = "default_true")]
    pub zdr_compatible: bool,
    /// Prompt cost in USD per 1M input tokens (`0.0` for free ZDR models).
    #[serde(default)]
    pub prompt_price_per_1m_usd: f64,
    /// Completion cost in USD per 1M output tokens (`0.0` for free ZDR models).
    #[serde(default)]
    pub completion_price_per_1m_usd: f64,
    /// Whether vision input is supported.
    #[serde(default)]
    pub supports_vision: bool,
}

const fn default_or_ctx() -> u32 {
    32_768
}

fn default_data_collection_deny() -> String {
    "deny".to_string()
}

const fn default_min_or_context() -> u32 {
    16_384
}

const fn default_max_price_per_1m_usd() -> f64 {
    15.0
}

/// Request payload for [`evaluate_connect_openrouter_catalog`] (`EE2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectOpenRouterCatalogRequest {
    /// When `true`, sovereign hard air-gap lock is engaged and OpenRouter MUST fail closed (`EE2`).
    #[serde(default)]
    pub airgap_hard_lock: bool,
    /// Explicit per-user opt-in consent to open the external cloud ZDR airlock (`false` fails closed).
    #[serde(default)]
    pub user_airlock_consented: bool,
    /// OpenRouter provider data-collection policy (`EE2` requires `"deny"`).
    #[serde(default = "default_data_collection_deny")]
    pub data_collection: String,
    /// OpenRouter API key held exclusively inside `Zeroizing<String>` (`0 B` plaintext persisted).
    #[serde(default)]
    pub api_key: String,
    /// Forbidden request to persist plaintext API key bytes to disk/TOML (`true` fails closed).
    #[serde(default)]
    pub persist_plaintext_key_to_disk: bool,
    /// Minimum required context window length in tokens (default `16,384`).
    #[serde(default = "default_min_or_context")]
    pub min_context_length: u32,
    /// Maximum allowed prompt + completion blended or per-side price per 1M tokens in USD (default `15.0`).
    #[serde(default = "default_max_price_per_1m_usd")]
    pub max_price_per_1m_usd: f64,
    /// Optional live/cached catalog models to filter (`None` uses curated ZDR baseline snapshot).
    #[serde(default, alias = "models")]
    pub catalog_models: Option<Vec<OpenRouterCatalogModelEntry>>,
}

impl Drop for ConnectOpenRouterCatalogRequest {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

/// Provider routing filter attached to every OpenRouter ZDR request (`EE2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRouterZdrProviderRouting {
    /// Locked `"deny"` data-collection directive enforcing Zero-Data-Retention providers only.
    pub data_collection: String,
    /// Enforces ZDR-only provider endpoints (`true`).
    pub zdr_only: bool,
    /// Prevents falling back to non-ZDR providers (`false`).
    pub allow_non_zdr_fallbacks: bool,
}

/// Mandatory L3 PII redaction policy attached to consented OpenRouter airlock traffic (`EE2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct L3PiiRedactionPolicy {
    /// Always `true` on external cloud endpoints.
    pub enabled: bool,
    /// Hard-blocks L3 / `L3_BURNABLE` vault records from ever entering cloud prompts (`true`).
    pub block_l3_vault_records: bool,
    /// Fails closed rather than sending unredacted text if the PII scrubber detects high-risk tokens (`true`).
    pub fail_closed_on_unredacted_secret: bool,
    /// Active redaction categories scrubbed prior to airlock egress.
    pub redacted_categories: Vec<String>,
}

/// Verified OpenRouter ZDR airlock connection and filtered tool-calling catalog report (`EE2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConnectOpenRouterCatalogReport {
    /// Always `true` when `EE2` airgap, consent, ZDR, key-zeroization, and catalog filters passed.
    pub ok: bool,
    /// Canonical HTTPS endpoint (`"https://openrouter.ai/api/v1"`).
    pub canonical_endpoint: String,
    /// Classified endpoint tier (`ExternalCloud`).
    pub tier: EnablementEndpointTier,
    /// Enforced Zero-Data-Retention provider preferences (`data_collection: "deny"`).
    pub provider_routing: OpenRouterZdrProviderRouting,
    /// Hardware-backed OS secret storage target (`"os_keychain_or_strongbox"`).
    pub key_storage: String,
    /// Non-secret 8-hex SHA-256 key fingerprint prefix (raw API key is zeroized in RAM).
    pub key_fingerprint_prefix8: String,
    /// Bytes of plaintext API key persisted to disk or TOML (`0`).
    pub persisted_plaintext_key_bytes: usize,
    /// Filtered models satisfying `tool_calling == true`, `zdr_compatible == true`, context, and budget bounds.
    pub eligible_models: Vec<OpenRouterCatalogModelEntry>,
    /// Recommended primary model slug from `eligible_models`.
    pub recommended_model_id: String,
    /// Number of candidate models rejected for lacking `tool_calling == true`.
    pub rejected_missing_tool_calling: usize,
    /// Number of candidate models rejected for lacking ZDR compatibility.
    pub rejected_non_zdr: usize,
    /// Number of candidate models rejected due to context or budget constraints.
    pub rejected_budget_or_context: usize,
    /// Mandatory L3 PII redaction policy attached to all outbound turns.
    pub l3_pii_redaction_policy: L3PiiRedactionPolicy,
}

fn default_openrouter_catalog_snapshot() -> Vec<OpenRouterCatalogModelEntry> {
    vec![
        OpenRouterCatalogModelEntry {
            model_id: "qwen/qwen3-coder-30b-a3b-instruct".to_string(),
            display_name: "Qwen3 Coder 30B A3B Instruct (ZDR)".to_string(),
            context_length: 131_072,
            tool_calling: true,
            zdr_compatible: true,
            prompt_price_per_1m_usd: 0.20,
            completion_price_per_1m_usd: 0.80,
            supports_vision: false,
        },
        OpenRouterCatalogModelEntry {
            model_id: "meta-llama/llama-3.3-70b-instruct".to_string(),
            display_name: "Llama 3.3 70B Instruct (ZDR)".to_string(),
            context_length: 131_072,
            tool_calling: true,
            zdr_compatible: true,
            prompt_price_per_1m_usd: 0.25,
            completion_price_per_1m_usd: 0.75,
            supports_vision: false,
        },
        OpenRouterCatalogModelEntry {
            model_id: "deepseek/deepseek-chat-v3-0324".to_string(),
            display_name: "DeepSeek V3 0324 (ZDR)".to_string(),
            context_length: 131_072,
            tool_calling: true,
            zdr_compatible: true,
            prompt_price_per_1m_usd: 0.27,
            completion_price_per_1m_usd: 1.10,
            supports_vision: false,
        },
    ]
}

/// Connect and filter the OpenRouter ZDR catalog under `EE2` air-gap, consent, `Zeroizing` key
/// isolation, `tool_calling == true`, and mandatory L3 PII redaction rules.
pub fn evaluate_connect_openrouter_catalog(
    req: &ConnectOpenRouterCatalogRequest,
) -> Result<ConnectOpenRouterCatalogReport, EndpointEnablementError> {
    // 1. Fail closed on airgap_hard_lock or missing user_airlock_consented.
    if req.airgap_hard_lock || !req.user_airlock_consented {
        return Err(EndpointEnablementError::OpenRouterAirgapBlocked {
            airgap_hard_lock: req.airgap_hard_lock,
            user_airlock_consented: req.user_airlock_consented,
        });
    }

    // 2. Require Zero-Data-Retention (`data_collection == "deny"`).
    let dc = req.data_collection.trim();
    if dc != "deny" {
        return Err(EndpointEnablementError::OpenRouterZdrRequired {
            data_collection: dc.to_string(),
        });
    }

    // 3. Reject any request to persist plaintext key material to disk.
    if req.persist_plaintext_key_to_disk {
        return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
            reason: "OpenRouter API keys must live exclusively in OS Keychain / Android StrongBox (0 B plaintext on disk)".to_string(),
        });
    }

    // 4. Move/copy API key into Zeroizing<String>, validate non-empty & clean, derive 8-hex fingerprint.
    let key_buf = Zeroizing::new(req.api_key.trim().to_string());
    if key_buf.is_empty() {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "OpenRouter api_key must not be empty".to_string(),
        });
    }
    if key_buf.len() < 12
        || key_buf.chars().any(|c| c.is_control() || c.is_whitespace())
        || contains_bidi_or_smuggling_chars(key_buf.as_str())
    {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "OpenRouter api_key has invalid length or control/whitespace characters"
                .to_string(),
        });
    }
    let key_fp = key_fingerprint8(key_buf.as_str());
    drop(key_buf); // Explicitly zeroize temporary key buffer immediately after fingerprinting.

    if !req.max_price_per_1m_usd.is_finite() || req.max_price_per_1m_usd < 0.0 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "max_price_per_1m_usd must be a finite non-negative number".to_string(),
        });
    }

    let source_models = match &req.catalog_models {
        Some(list) => {
            if list.len() > MAX_OPENROUTER_CATALOG_ENTRIES {
                return Err(EndpointEnablementError::InputCapExceeded {
                    field: "catalog_models",
                    count: list.len(),
                    max: MAX_OPENROUTER_CATALOG_ENTRIES,
                });
            }
            list.clone()
        }
        None => default_openrouter_catalog_snapshot(),
    };

    let mut eligible_models = Vec::new();
    let mut rejected_missing_tool_calling = 0usize;
    let mut rejected_non_zdr = 0usize;
    let mut rejected_budget_or_context = 0usize;

    for m in source_models {
        if !m.tool_calling {
            rejected_missing_tool_calling += 1;
            continue;
        }
        if !m.zdr_compatible {
            rejected_non_zdr += 1;
            continue;
        }
        if m.context_length < req.min_context_length
            || !m.prompt_price_per_1m_usd.is_finite()
            || !m.completion_price_per_1m_usd.is_finite()
            || m.prompt_price_per_1m_usd < 0.0
            || m.completion_price_per_1m_usd < 0.0
            || m.prompt_price_per_1m_usd > req.max_price_per_1m_usd
            || m.completion_price_per_1m_usd > req.max_price_per_1m_usd
        {
            rejected_budget_or_context += 1;
            continue;
        }
        eligible_models.push(m);
    }

    eligible_models.sort_by(|a, b| {
        let cost_a = a.prompt_price_per_1m_usd + a.completion_price_per_1m_usd;
        let cost_b = b.prompt_price_per_1m_usd + b.completion_price_per_1m_usd;
        b.context_length
            .cmp(&a.context_length)
            .then_with(|| cost_a.total_cmp(&cost_b))
            .then_with(|| a.model_id.cmp(&b.model_id))
    });

    let Some(primary) = eligible_models.first() else {
        return Err(EndpointEnablementError::NoEligibleOpenRouterModels {
            reason: format!(
                "0 models matched tool_calling=true, zdr_compatible=true, context_length>={}, max_price_per_1m_usd<={:.2}",
                req.min_context_length, req.max_price_per_1m_usd
            ),
        });
    };
    let recommended_model_id = primary.model_id.clone();

    Ok(ConnectOpenRouterCatalogReport {
        ok: true,
        canonical_endpoint: CANONICAL_OPENROUTER_API_BASE.to_string(),
        tier: EnablementEndpointTier::ExternalCloud,
        provider_routing: OpenRouterZdrProviderRouting {
            data_collection: "deny".to_string(),
            zdr_only: true,
            allow_non_zdr_fallbacks: false,
        },
        key_storage: KEY_STORAGE_OS_KEYCHAIN_OR_STRONGBOX.to_string(),
        key_fingerprint_prefix8: key_fp,
        persisted_plaintext_key_bytes: 0,
        eligible_models,
        recommended_model_id,
        rejected_missing_tool_calling,
        rejected_non_zdr,
        rejected_budget_or_context,
        l3_pii_redaction_policy: L3PiiRedactionPolicy {
            enabled: true,
            block_l3_vault_records: true,
            fail_closed_on_unredacted_secret: true,
            redacted_categories: vec![
                "l3_burnable_vault_records".to_string(),
                "api_keys_and_bearer_tokens".to_string(),
                "private_keys_and_seed_phrases".to_string(),
                "biometric_and_clinical_l3_identifiers".to_string(),
                "exact_gnss_coordinates".to_string(),
                "financial_account_and_tax_identifiers".to_string(),
                "email_and_phone_contact_pii".to_string(),
            ],
        },
    })
}

// ============================================================================
// 4. EE4 — [models.<alias>] TOML + Vault Endpoint Profile & Rollback Token
// ============================================================================

/// Model family classification driving tuned sampling defaults (`EE4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointModelFamily {
    /// Qwen2.5 / Qwen3 / QwQ family (`temperature = 0.6`, `top_p = 0.95`, `top_k = 20`).
    #[serde(alias = "Qwen")]
    Qwen,
    /// FunctionGemma 270M deterministic tool router (`temperature = 0.0`, `top_p = 1.0`, `top_k = 1`).
    #[serde(alias = "FunctionGemma", alias = "functiongemma")]
    FunctionGemma,
    /// Ouro looped latent-reasoning family (`temperature = 0.35`, `top_p = 0.90`, `top_k = 32`).
    #[serde(alias = "Ouro")]
    Ouro,
    /// Nanbeige structured reasoning family (`temperature = 0.55`, `top_p = 0.92`, `top_k = 30`).
    #[serde(alias = "Nanbeige")]
    Nanbeige,
    /// Llama 3.x / general instruction family (`temperature = 0.40`, `top_p = 0.90`, `top_k = 40`).
    #[serde(alias = "Llama")]
    Llama,
}

/// Family-tuned generation and tool-calling defaults resolved for `` `[models.<alias>]` `` (`EE4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FamilySamplingDefaults {
    /// Resolved model family.
    pub family: EndpointModelFamily,
    /// Default sampling temperature.
    pub temperature: f64,
    /// Nucleus sampling `top_p`.
    pub top_p: f64,
    /// Top-K candidate token cap.
    pub top_k: u32,
    /// Minimum probability threshold `min_p`.
    pub min_p: f64,
    /// Repetition penalty multiplier.
    pub repetition_penalty: f64,
    /// Whether native OpenAI-style function calling is enabled.
    pub native_function_calling: bool,
    /// Family-specific reasoning/thinking budget strategy label.
    pub thinking_mode: String,
}

impl EndpointModelFamily {
    /// Auto-detect [`EndpointModelFamily`] from a model identifier or filename.
    pub fn detect_from_model_id(model_id: &str) -> Self {
        let lower = model_id.to_ascii_lowercase();
        if lower.contains("functiongemma") || lower.contains("gemma-3-270m") {
            Self::FunctionGemma
        } else if lower.contains("ouro") {
            Self::Ouro
        } else if lower.contains("nanbeige") {
            Self::Nanbeige
        } else if lower.contains("qwen") || lower.contains("qwq") {
            Self::Qwen
        } else {
            Self::Llama
        }
    }

    /// Return the canonical family-tuned sampling defaults (`EE4`).
    pub fn sampling_defaults(self) -> FamilySamplingDefaults {
        match self {
            Self::Qwen => FamilySamplingDefaults {
                family: Self::Qwen,
                temperature: 0.60,
                top_p: 0.95,
                top_k: 20,
                min_p: 0.0,
                repetition_penalty: 1.05,
                native_function_calling: true,
                thinking_mode: "qwen_budgeted_thinking".to_string(),
            },
            Self::FunctionGemma => FamilySamplingDefaults {
                family: Self::FunctionGemma,
                temperature: 0.0,
                top_p: 1.0,
                top_k: 1,
                min_p: 0.0,
                repetition_penalty: 1.0,
                native_function_calling: true,
                thinking_mode: "disabled_deterministic_router".to_string(),
            },
            Self::Ouro => FamilySamplingDefaults {
                family: Self::Ouro,
                temperature: 0.35,
                top_p: 0.90,
                top_k: 32,
                min_p: 0.05,
                repetition_penalty: 1.03,
                native_function_calling: true,
                thinking_mode: "ouro_looped_latent_4step".to_string(),
            },
            Self::Nanbeige => FamilySamplingDefaults {
                family: Self::Nanbeige,
                temperature: 0.55,
                top_p: 0.92,
                top_k: 30,
                min_p: 0.02,
                repetition_penalty: 1.04,
                native_function_calling: true,
                thinking_mode: "nanbeige_structured_cot".to_string(),
            },
            Self::Llama => FamilySamplingDefaults {
                family: Self::Llama,
                temperature: 0.40,
                top_p: 0.90,
                top_k: 40,
                min_p: 0.05,
                repetition_penalty: 1.05,
                native_function_calling: true,
                thinking_mode: "standard_instruct".to_string(),
            },
        }
    }
}

/// Request payload for [`evaluate_configure_and_register_endpoint`] (`EE4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigureAndRegisterEndpointRequest {
    /// Profile alias under `` `[models.<alias>]` `` (`[a-zA-Z0-9_-]{1,64}`).
    pub alias: String,
    /// OpenAI-compatible base URL for this profile.
    #[serde(alias = "endpoint")]
    pub endpoint_url: String,
    /// Model identifier served at `endpoint_url`.
    #[serde(alias = "model")]
    pub model_id: String,
    /// Optional explicit model family override (`None` auto-detects from `model_id`).
    #[serde(default)]
    pub model_family: Option<EndpointModelFamily>,
    /// Optional context window length in tokens (`None` defaults by family/tier).
    #[serde(default)]
    pub context_length: Option<u32>,
    /// Optional max output tokens (`None` defaults to `4,096`, or `512` for `FunctionGemma`).
    #[serde(default)]
    pub max_tokens: Option<u32>,
    /// Optional temperature override in `` `[0.0, 2.0]` ``.
    #[serde(default)]
    pub temperature_override: Option<f64>,
    /// Whether vision modality is enabled (`["text", "vision"]`).
    #[serde(default)]
    pub supports_vision: bool,
    /// Optional OS Keychain / StrongBox credential reference ID (never a raw secret!).
    #[serde(default)]
    pub keychain_account_ref: Option<String>,
    /// Forbidden raw secret/API key field if a caller tries to inline an API key into TOML (`EE4` fails closed).
    #[serde(default, alias = "api_key", alias = "raw_api_key_in_toml")]
    pub forbidden_inline_api_key: Option<String>,
    /// Optional extra TOML lines or custom TOML snippet to audit for zero plaintext secrets (`EE4`).
    #[serde(default)]
    pub custom_toml_lines: Vec<String>,
    /// Optional previous TOML/vault registry snapshot content for deterministic rollback hashing.
    #[serde(default)]
    pub prior_config_snapshot: Option<String>,
    /// Monotonic sequence number mixed into the deterministic `swcfg_undo_<hash>` rollback token.
    #[serde(default)]
    pub revision_seq: u64,
}

impl Drop for ConfigureAndRegisterEndpointRequest {
    fn drop(&mut self) {
        if let Some(ref mut s) = self.forbidden_inline_api_key {
            s.zeroize();
        }
    }
}

/// Mobile vault endpoint profile record paired with the `` `[models.<alias>]` `` TOML snippet (`EE4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MobileVaultEndpointProfile {
    /// Validated profile alias.
    pub alias: String,
    /// Canonicalized endpoint base URL.
    pub endpoint_url: String,
    /// Canonical origin (`"<scheme>://<host>:<port>"`).
    pub canonical_origin: String,
    /// Verified endpoint privacy tier.
    pub tier: EnablementEndpointTier,
    /// Validated model identifier.
    pub model_id: String,
    /// Resolved sampling defaults and overrides.
    pub sampling: FamilySamplingDefaults,
    /// Configured context length in tokens.
    pub context_length: u32,
    /// Configured max response tokens.
    pub max_tokens: u32,
    /// Supported modalities (`["text"]` or `["text", "vision"]`).
    pub modalities: Vec<String>,
    /// Key storage backend (`"os_keychain_or_strongbox"` when authenticated, `"none_local_trust"` when local).
    pub key_storage: String,
    /// Non-secret OS Keychain / StrongBox lookup key (`None` for unauthenticated local loopback).
    pub keychain_service_ref: Option<String>,
}

/// Validated `` `[models.<alias>]` `` TOML snippet, vault profile, and rollback receipt (`EE4`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigureAndRegisterEndpointReport {
    /// Always `true` when `EE4` TOML secret scanning and profile validation succeeded.
    pub ok: bool,
    /// Validated `` `[models.<alias>]` `` TOML configuration block (`0` plaintext secret bytes).
    pub toml_snippet: String,
    /// Structured mobile vault endpoint profile ready for encrypted vault persistence.
    pub vault_profile: MobileVaultEndpointProfile,
    /// Bytes of plaintext API keys/secrets inside `toml_snippet` (`0`).
    pub plaintext_secret_bytes: usize,
    /// Lowercase 64-hex SHA-256 hash of the prior configuration snapshot.
    pub prior_snapshot_sha256: String,
    /// Lowercase 64-hex SHA-256 hash of the newly generated TOML + vault profile.
    pub new_snapshot_sha256: String,
    /// Deterministic rollback token (`swcfg_undo_<16hex>`).
    pub rollback_token: String,
    /// Ambient cloud network egress bytes (`0`).
    pub cloud_egress_bytes: u64,
}

fn validate_profile_alias(raw: &str) -> Result<String, EndpointEnablementError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "endpoint alias must be 1..=64 ASCII `[a-zA-Z0-9_-]` characters".to_string(),
        });
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(EndpointEnablementError::InvalidInput {
            reason: format!(
                "endpoint alias '{trimmed}' contains characters outside `[a-zA-Z0-9_-]`"
            ),
        });
    }
    Ok(trimmed.to_string())
}

fn contains_raw_secret_token_pattern(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    for (prefix, label) in [
        ("sk-or-v1-", "openrouter_sk_or_v1_token"),
        ("sk-or-", "openrouter_sk_or_token"),
        ("sk-proj-", "openai_sk_proj_token"),
        ("sk-ant-", "anthropic_sk_ant_token"),
        ("sk-live-", "live_secret_key_token"),
        ("hf_", "huggingface_hf_token"),
        ("ghp_", "github_pat_token"),
        ("github_pat_", "github_fine_grained_pat"),
        ("glpat-", "gitlab_pat_token"),
        ("AKIA", "aws_access_key_id"),
        ("xoxb-", "slack_bot_token"),
    ] {
        if trimmed.contains(prefix) {
            return Some(label);
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("bearer ") || lower.contains("-----begin private key") {
        return Some("bearer_or_private_key_material");
    }
    None
}

fn audit_toml_text_for_plaintext_secrets(toml_text: &str) -> Result<(), EndpointEnablementError> {
    if let Some(kind) = contains_raw_secret_token_pattern(toml_text) {
        return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
            reason: format!("detected raw secret token pattern ({kind}) in TOML content"),
        });
    }
    for line in toml_text.lines() {
        let code = line.split('#').next().unwrap_or("").trim();
        if code.is_empty() {
            continue;
        }
        if let Some((k_raw, v_raw)) = code.split_once('=') {
            let k = k_raw.trim().to_ascii_lowercase().replace('-', "_");
            let v = v_raw.trim().trim_matches('"').trim_matches('\'').trim();
            let is_secret_key = matches!(
                k.as_str(),
                "api_key"
                    | "apikey"
                    | "token"
                    | "secret"
                    | "password"
                    | "passwd"
                    | "authorization"
                    | "bearer"
            ) || k.contains("api_key")
                || k.ends_with("_token")
                || k.ends_with("_secret")
                || k.ends_with("_password");
            // Note: `max_tokens` is a token count, NOT `*_token` singular, so it is safely excluded!
            if is_secret_key && !v.is_empty() {
                return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
                    reason: format!(
                        "TOML key '{}' must never store a raw credential; use OS Keychain / StrongBox reference",
                        k_raw.trim()
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Generate a validated `` `[models.<alias>]` `` TOML block + mobile vault endpoint profile with
/// family-tuned sampling defaults, zero plaintext secrets, and a deterministic `swcfg_undo_<hash>`
/// rollback token (`EE4`).
pub fn evaluate_configure_and_register_endpoint(
    req: &ConfigureAndRegisterEndpointRequest,
) -> Result<ConfigureAndRegisterEndpointReport, EndpointEnablementError> {
    // 1. Fail closed immediately if caller attempted to inline an API key into TOML.
    if let Some(ref inline_secret) = req.forbidden_inline_api_key {
        if !inline_secret.trim().is_empty() {
            return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
                reason: "inline api_key in TOML registration is forbidden; store credentials in OS Keychain / StrongBox".to_string(),
            });
        }
    }

    let alias = validate_profile_alias(&req.alias)?;
    let classified = classify_candidate_endpoint_url(&req.endpoint_url, None)?;

    let model_trimmed = req.model_id.trim();
    if model_trimmed.is_empty() || model_trimmed.len() > 256 {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "model_id must be 1..=256 characters".to_string(),
        });
    }
    if model_trimmed
        .chars()
        .any(|c| c.is_control() || c == '"' || c == '\\' || c == '\n' || c == '\r')
        || contains_bidi_or_smuggling_chars(model_trimmed)
    {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "model_id contains forbidden quote, backslash, control, or BiDi characters"
                .to_string(),
        });
    }
    if let Some(secret_kind) = contains_raw_secret_token_pattern(model_trimmed) {
        return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
            reason: format!("model_id appears to contain pasted secret material ({secret_kind})"),
        });
    }

    if let Some(ref kc_ref) = req.keychain_account_ref {
        if let Some(secret_kind) = contains_raw_secret_token_pattern(kc_ref) {
            return Err(EndpointEnablementError::PlaintextSecretInTomlForbidden {
                reason: format!(
                    "keychain_account_ref must be a keychain slot identifier, not a raw secret ({secret_kind})"
                ),
            });
        }
        if kc_ref
            .chars()
            .any(|c| c.is_control() || c == '"' || c == '\\')
            || contains_bidi_or_smuggling_chars(kc_ref)
        {
            return Err(EndpointEnablementError::InvalidInput {
                reason: "keychain_account_ref contains invalid characters".to_string(),
            });
        }
    }

    // Audit any custom TOML lines supplied by caller.
    for line in &req.custom_toml_lines {
        if line.contains('\n') || line.contains('\r') || contains_bidi_or_smuggling_chars(line) {
            return Err(EndpointEnablementError::InvalidInput {
                reason: "custom_toml_lines entry contains newline or BiDi smuggling characters"
                    .to_string(),
            });
        }
        audit_toml_text_for_plaintext_secrets(line)?;
    }

    let family = req
        .model_family
        .unwrap_or_else(|| EndpointModelFamily::detect_from_model_id(model_trimmed));
    let mut sampling = family.sampling_defaults();
    if let Some(temp_ov) = req.temperature_override {
        if !temp_ov.is_finite() || !(0.0..=2.0).contains(&temp_ov) {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!("temperature_override {temp_ov} must be within [0.0, 2.0]"),
            });
        }
        sampling.temperature = temp_ov;
    }

    let default_ctx = match family {
        EndpointModelFamily::FunctionGemma => 8_192,
        EndpointModelFamily::Ouro => 16_384,
        EndpointModelFamily::Qwen | EndpointModelFamily::Nanbeige | EndpointModelFamily::Llama => {
            32_768
        }
    };
    let context_length = req
        .context_length
        .unwrap_or(default_ctx)
        .clamp(512, 1_048_576);
    let default_max_tok = match family {
        EndpointModelFamily::FunctionGemma => 512,
        _ => 4_096,
    };
    let max_tokens = req
        .max_tokens
        .unwrap_or(default_max_tok)
        .clamp(64, context_length);

    let modalities = if req.supports_vision {
        vec!["text".to_string(), "vision".to_string()]
    } else {
        vec!["text".to_string()]
    };
    let modalities_toml = if req.supports_vision {
        "[\"text\", \"vision\"]"
    } else {
        "[\"text\"]"
    };

    let canonical_endpoint = format!(
        "{}://{}:{}{}",
        classified.scheme,
        classified.normalized_host,
        classified.effective_port,
        classified.normalized_path
    );

    let needs_keychain = matches!(
        classified.tier,
        EnablementEndpointTier::HuggingFaceProvider | EnablementEndpointTier::ExternalCloud
    ) || req.keychain_account_ref.is_some();

    let (key_storage, keychain_service_ref) = if needs_keychain {
        let slot = req
            .keychain_account_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("selfware.mobile.keychain.{alias}"));
        (KEY_STORAGE_OS_KEYCHAIN_OR_STRONGBOX.to_string(), Some(slot))
    } else {
        ("none_local_trust".to_string(), None)
    };

    let mut toml_snippet = format!(
        "# Generated by selfware-mobile EE4 (0 B plaintext secrets; key_storage = {key_storage})\n\
         [models.{alias}]\n\
         endpoint = \"{canonical_endpoint}\"\n\
         model = \"{model_trimmed}\"\n\
         max_tokens = {max_tokens}\n\
         temperature = {:.2}\n\
         context_length = {context_length}\n\
         modalities = {modalities_toml}\n\
         native_function_calling = {}\n\
         extra_body = {{ top_p = {:.2}, top_k = {}, min_p = {:.2}, repetition_penalty = {:.2} }}\n",
        sampling.temperature,
        sampling.native_function_calling,
        sampling.top_p,
        sampling.top_k,
        sampling.min_p,
        sampling.repetition_penalty,
    );
    for extra_line in &req.custom_toml_lines {
        let trimmed = extra_line.trim();
        if !trimmed.is_empty() {
            toml_snippet.push_str(trimmed);
            toml_snippet.push('\n');
        }
    }

    // Final invariant verification on the rendered TOML snippet: 0 plaintext secret bytes!
    audit_toml_text_for_plaintext_secrets(&toml_snippet)?;

    let prior_bytes = req
        .prior_config_snapshot
        .as_deref()
        .unwrap_or("selfware-mobile:v1:ee4:empty-prior-snapshot")
        .as_bytes();
    let prior_snapshot_sha256 = hex::encode(Sha256::digest(prior_bytes));

    let vault_profile = MobileVaultEndpointProfile {
        alias: alias.clone(),
        endpoint_url: canonical_endpoint,
        canonical_origin: classified.canonical_origin,
        tier: classified.tier,
        model_id: model_trimmed.to_string(),
        sampling,
        context_length,
        max_tokens,
        modalities,
        key_storage,
        keychain_service_ref,
    };

    let mut new_hasher = Sha256::new();
    new_hasher.update(b"selfware-mobile:v1:ee4:new-snapshot:");
    new_hasher.update(toml_snippet.as_bytes());
    let new_snapshot_sha256 = hex::encode(new_hasher.finalize());

    let mut undo_hasher = Sha256::new();
    undo_hasher.update(b"selfware-mobile:v1:ee4:rollback-token:");
    undo_hasher.update(alias.as_bytes());
    undo_hasher.update(b":");
    undo_hasher.update(prior_snapshot_sha256.as_bytes());
    undo_hasher.update(b":");
    undo_hasher.update(req.revision_seq.to_le_bytes());
    let rollback_token = format!("swcfg_undo_{}", hex::encode(&undo_hasher.finalize()[..8]));

    Ok(ConfigureAndRegisterEndpointReport {
        ok: true,
        toml_snippet,
        vault_profile,
        plaintext_secret_bytes: 0,
        prior_snapshot_sha256,
        new_snapshot_sha256,
        rollback_token,
        cloud_egress_bytes: 0,
    })
}

// ============================================================================
// 5. EE5 — 7-Slot Workload Routing Matrix & Privacy Boundary Enforcement
// ============================================================================

/// Canonical 7-slot workload routing categories (`EE5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadRoutingSlot {
    /// Ultra-low-latency intent & tool-call router (`FunctionGemma-270M`).
    #[serde(alias = "router270m")]
    Router270m,
    /// Mechanical schema normalization, formatting, and unit canonicalization.
    Mechanical,
    /// Structured UI / SWL / code patch editing.
    Edit,
    /// Multi-step decomposition and architectural planning.
    Planning,
    /// Full Micro-App synthesis and generative drafting.
    Synthesis,
    /// L3 confidential / private vault analysis (STRICTLY forbids `ExternalCloud` / public WAN!).
    PrivateVaultL3,
    /// Sovereign safety & guardrail verification (STRICTLY forbids `ExternalCloud` / public WAN!).
    WardenVerify,
}

impl WorkloadRoutingSlot {
    /// All 7 canonical workload slots in deterministic evaluation order.
    pub const ALL: [Self; CANONICAL_WORKLOAD_SLOT_COUNT] = [
        Self::Router270m,
        Self::Mechanical,
        Self::Edit,
        Self::Planning,
        Self::Synthesis,
        Self::PrivateVaultL3,
        Self::WardenVerify,
    ];

    /// Canonical `snake_case` slot key.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Router270m => "router_270m",
            Self::Mechanical => "mechanical",
            Self::Edit => "edit",
            Self::Planning => "planning",
            Self::Synthesis => "synthesis",
            Self::PrivateVaultL3 => "private_vault_l3",
            Self::WardenVerify => "warden_verify",
        }
    }

    /// Whether this workload slot is strictly sovereign/private and forbids `ExternalCloud` / public WAN.
    pub const fn forbids_external_cloud(self) -> bool {
        matches!(self, Self::PrivateVaultL3 | Self::WardenVerify)
    }

    /// Parse a workload slot name from string.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "router_270m" | "router270m" => Some(Self::Router270m),
            "mechanical" => Some(Self::Mechanical),
            "edit" => Some(Self::Edit),
            "planning" => Some(Self::Planning),
            "synthesis" => Some(Self::Synthesis),
            "private_vault_l3" | "private_vault" | "l3_private_vault" => Some(Self::PrivateVaultL3),
            "warden_verify" | "warden" => Some(Self::WardenVerify),
            _ => None,
        }
    }
}

/// Verified endpoint entry available for `EE5` workload slot binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedRoutingEndpoint {
    /// Registered `` `[models.<alias>]` `` profile alias.
    pub alias: String,
    /// Endpoint URL (re-classified by `EE5` so caller-supplied `tier` can never spoof trust!).
    #[serde(alias = "endpoint")]
    pub endpoint_url: String,
    /// Model identifier served by this endpoint.
    #[serde(default = "default_local_model_id", alias = "model")]
    pub model_id: String,
    /// Optional caller-declared tier (checked against URL-derived tier; upgrades/spoofs rejected).
    #[serde(default)]
    pub declared_tier: Option<EnablementEndpointTier>,
    /// Context length in tokens.
    #[serde(default = "default_or_ctx")]
    pub context_length: u32,
    /// Whether `llm-doctor` verified this endpoint (`default = true`; `false` rejected when bound).
    #[serde(default = "default_true")]
    pub doctor_verified: bool,
}

/// Request payload for [`evaluate_bind_workload_routing_matrix`] (`EE5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindWorkloadRoutingMatrixRequest {
    /// Verified endpoints available for routing across the 7 workload slots.
    #[serde(default, alias = "endpoints")]
    pub verified_endpoints: Vec<VerifiedRoutingEndpoint>,
    /// Explicit slot-to-alias assignments (`"private_vault_l3" -> "bundled_270m"`, etc.).
    /// Any unassigned slot among the 7 canonical slots is auto-bound from `verified_endpoints`
    /// respecting sovereignty constraints.
    #[serde(default, alias = "bindings")]
    pub slot_assignments: BTreeMap<String, String>,
    /// When `true`, sovereign hard air-gap lock forbids `ExternalCloud` across ALL 7 slots.
    #[serde(default)]
    pub airgap_hard_lock: bool,
}

/// Single validated workload-slot binding entry in the `EE5` routing matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadSlotBinding {
    /// Canonical workload slot.
    pub slot: WorkloadRoutingSlot,
    /// Bound endpoint profile alias.
    pub bound_alias: String,
    /// Canonicalized endpoint URL.
    pub endpoint_url: String,
    /// Model identifier.
    pub model_id: String,
    /// URL-verified endpoint privacy tier.
    pub tier: EnablementEndpointTier,
    /// Whether outbound L3 PII redaction is mandatory on this slot binding.
    pub l3_redaction_required: bool,
    /// Whether this slot stays 100% off public WAN (`SovereignLoopback` or `PrivateLanCompute`).
    pub zero_wan_egress: bool,
}

/// Validated 7-slot workload routing matrix report (`EE5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindWorkloadRoutingMatrixReport {
    /// Always `true` when all 7 workload slots are bound without any privacy violation.
    pub ok: bool,
    /// Ordered bindings across all 7 canonical workload slots.
    pub bindings: Vec<WorkloadSlotBinding>,
    /// Map view from slot name (`"router_270m"`, ..., `"warden_verify"`) to bound alias.
    pub slot_to_alias: BTreeMap<String, String>,
    /// Number of bound canonical slots (`7`).
    pub bound_slot_count: usize,
    /// Confirms `private_vault_l3` and `warden_verify` are bound strictly to non-cloud tiers (`true`).
    pub ee5_sovereign_slots_isolated: bool,
    /// Ambient cloud network egress bytes (`0`).
    pub cloud_egress_bytes: u64,
}

/// Bind verified endpoints across all 7 canonical workload slots, failing closed with
/// [`EndpointEnablementError::WorkloadPrivacyViolation`] if `ExternalCloud` (or public WAN) is
/// assigned to `private_vault_l3` or `warden_verify` (`EE5`).
pub fn evaluate_bind_workload_routing_matrix(
    req: &BindWorkloadRoutingMatrixRequest,
) -> Result<BindWorkloadRoutingMatrixReport, EndpointEnablementError> {
    if req.verified_endpoints.is_empty() {
        return Err(EndpointEnablementError::InvalidInput {
            reason: "verified_endpoints must contain at least one sovereign/local endpoint"
                .to_string(),
        });
    }
    if req.verified_endpoints.len() > MAX_ENABLEMENT_CANDIDATES {
        return Err(EndpointEnablementError::InputCapExceeded {
            field: "verified_endpoints",
            count: req.verified_endpoints.len(),
            max: MAX_ENABLEMENT_CANDIDATES,
        });
    }

    // Index and strictly re-classify every supplied endpoint by URL.
    let mut by_alias: BTreeMap<String, (VerifiedRoutingEndpoint, ClassifiedEndpointOrigin)> =
        BTreeMap::new();
    for ep in &req.verified_endpoints {
        let alias = validate_profile_alias(&ep.alias)?;
        let classified = classify_candidate_endpoint_url(&ep.endpoint_url, None)?;
        // Reject tier spoofing if caller claimed SovereignLoopback/PrivateLanCompute for a WAN URL!
        if let Some(declared) = ep.declared_tier {
            if declared != classified.tier
                && matches!(
                    classified.tier,
                    EnablementEndpointTier::ExternalCloud
                        | EnablementEndpointTier::HuggingFaceProvider
                )
                && matches!(
                    declared,
                    EnablementEndpointTier::SovereignLoopback
                        | EnablementEndpointTier::PrivateLanCompute
                )
            {
                return Err(EndpointEnablementError::WorkloadPrivacyViolation {
                    slot: "endpoint_tier_spoof_check".to_string(),
                    alias,
                    tier: classified.tier.pascal_label().to_string(),
                });
            }
        }
        if by_alias.contains_key(&alias) {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!("duplicate endpoint alias '{alias}' in verified_endpoints"),
            });
        }
        let mut clean_ep = ep.clone();
        clean_ep.alias = alias.clone();
        by_alias.insert(alias, (clean_ep, classified));
    }

    // Validate all explicit slot names up front.
    let mut explicit_map: BTreeMap<WorkloadRoutingSlot, String> = BTreeMap::new();
    for (slot_key, alias_raw) in &req.slot_assignments {
        let Some(slot) = WorkloadRoutingSlot::parse(slot_key) else {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!("unknown workload routing slot '{slot_key}'"),
            });
        };
        let alias = alias_raw.trim().to_string();
        if !by_alias.contains_key(&alias) {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!(
                    "slot '{}' references unknown endpoint alias '{alias}'",
                    slot.as_str()
                ),
            });
        }
        explicit_map.insert(slot, alias);
    }

    // Helper to auto-select best verified endpoint for unassigned slots.
    let pick_auto_alias = |slot: WorkloadRoutingSlot| -> Result<String, EndpointEnablementError> {
        let mut candidates: Vec<&(VerifiedRoutingEndpoint, ClassifiedEndpointOrigin)> = by_alias
            .values()
            .filter(|(ep, c)| {
                if !ep.doctor_verified {
                    return false;
                }
                let is_wan = matches!(
                    c.tier,
                    EnablementEndpointTier::ExternalCloud
                        | EnablementEndpointTier::HuggingFaceProvider
                );
                !((slot.forbids_external_cloud() || req.airgap_hard_lock) && is_wan)
            })
            .collect();

        if candidates.is_empty() {
            return Err(EndpointEnablementError::WorkloadPrivacyViolation {
                slot: slot.as_str().to_string(),
                alias: "<none_available>".to_string(),
                tier: "ExternalCloud".to_string(),
            });
        }

        candidates.sort_by(|(ep_a, c_a), (ep_b, c_b)| {
            match slot {
                WorkloadRoutingSlot::Router270m
                | WorkloadRoutingSlot::PrivateVaultL3
                | WorkloadRoutingSlot::WardenVerify => {
                    // Prefer SovereignLoopback first, then PrivateLanCompute, then higher context.
                    c_a.tier
                        .cmp(&c_b.tier)
                        .then_with(|| {
                            let a_fg = ep_a.model_id.to_ascii_lowercase().contains("270m")
                                && slot == WorkloadRoutingSlot::Router270m;
                            let b_fg = ep_b.model_id.to_ascii_lowercase().contains("270m")
                                && slot == WorkloadRoutingSlot::Router270m;
                            b_fg.cmp(&a_fg)
                        })
                        .then_with(|| ep_b.context_length.cmp(&ep_a.context_length))
                }
                WorkloadRoutingSlot::Mechanical
                | WorkloadRoutingSlot::Edit
                | WorkloadRoutingSlot::Planning
                | WorkloadRoutingSlot::Synthesis => {
                    // Prefer highest context capability while favoring local/LAN on ties.
                    ep_b.context_length
                        .cmp(&ep_a.context_length)
                        .then_with(|| c_a.tier.cmp(&c_b.tier))
                }
            }
        });

        Ok(candidates[0].0.alias.clone())
    };

    let mut bindings = Vec::with_capacity(CANONICAL_WORKLOAD_SLOT_COUNT);
    let mut slot_to_alias = BTreeMap::new();

    for slot in WorkloadRoutingSlot::ALL {
        let chosen_alias = match explicit_map.get(&slot) {
            Some(a) => a.clone(),
            None => pick_auto_alias(slot)?,
        };
        let (ep, classified) = by_alias
            .get(&chosen_alias)
            .expect("chosen alias exists in by_alias");

        if !ep.doctor_verified {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!(
                    "cannot bind unverified endpoint '{}' (doctor_verified=false) to slot '{}'",
                    ep.alias,
                    slot.as_str()
                ),
            });
        }

        let is_public_wan = matches!(
            classified.tier,
            EnablementEndpointTier::ExternalCloud | EnablementEndpointTier::HuggingFaceProvider
        );

        // EE5 hard privacy invariant: private_vault_l3 and warden_verify NEVER allow ExternalCloud / WAN!
        if (slot.forbids_external_cloud() || req.airgap_hard_lock) && is_public_wan {
            return Err(EndpointEnablementError::WorkloadPrivacyViolation {
                slot: slot.as_str().to_string(),
                alias: ep.alias.clone(),
                tier: classified.tier.pascal_label().to_string(),
            });
        }

        let canonical_url = format!(
            "{}://{}:{}{}",
            classified.scheme,
            classified.normalized_host,
            classified.effective_port,
            classified.normalized_path
        );

        slot_to_alias.insert(slot.as_str().to_string(), ep.alias.clone());
        bindings.push(WorkloadSlotBinding {
            slot,
            bound_alias: ep.alias.clone(),
            endpoint_url: canonical_url,
            model_id: ep.model_id.clone(),
            tier: classified.tier,
            l3_redaction_required: is_public_wan,
            zero_wan_egress: !is_public_wan,
        });
    }

    Ok(BindWorkloadRoutingMatrixReport {
        ok: true,
        bindings,
        slot_to_alias,
        bound_slot_count: CANONICAL_WORKLOAD_SLOT_COUNT,
        ee5_sovereign_slots_isolated: true,
        cloud_egress_bytes: 0,
    })
}

// ============================================================================
// 6. EE6 — llm-doctor Smoke Validator & Cycle-Free Ordered Failover Verifier
// ============================================================================

/// Canonical failover tier ordering (`Local Stack -> LAN Workstation -> Consented OpenRouter ZDR -> Bundled 270M Offline`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailoverStageKind {
    /// Stage 0 — Primary on-device / loopback local inference stack (`Ollama`, `MLX`, `llama-server`, `in_process_rust`).
    #[serde(alias = "LocalStack", alias = "local")]
    LocalStack,
    /// Stage 1 — Paired mTLS RFC1918 / Tailscale LAN workstation.
    #[serde(alias = "LanWorkstation", alias = "lan")]
    LanWorkstation,
    /// Stage 2 — User-consented OpenRouter Zero-Data-Retention airlock (`data_collection == "deny"`).
    #[serde(alias = "ConsentedOpenRouterZdr", alias = "openrouter_zdr")]
    ConsentedOpenRouterZdr,
    /// Stage 3 — Guaranteed always-available bundled FunctionGemma 270M offline loopback survival tier.
    #[serde(alias = "Bundled270mOffline", alias = "bundled_offline")]
    Bundled270mOffline,
}

impl FailoverStageKind {
    /// Monotonic failover order rank (`0..=3`).
    pub const fn stage_rank(self) -> u8 {
        match self {
            Self::LocalStack => 0,
            Self::LanWorkstation => 1,
            Self::ConsentedOpenRouterZdr => 2,
            Self::Bundled270mOffline => 3,
        }
    }
}

/// Measured `llm-doctor` smoke-test telemetry and optional graph pointer for one failover node (`EE6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EndpointDoctorNodeCheck {
    /// Unique endpoint profile alias (e.g. `"local_stack"`, `"lan_workstation"`, `"openrouter_zdr"`, `"bundled_270m"`).
    pub alias: String,
    /// Endpoint URL verified against URL/IMDS/spoofing hardening.
    #[serde(alias = "endpoint")]
    pub endpoint_url: String,
    /// Canonical failover stage role.
    pub stage: FailoverStageKind,
    /// `llm-doctor` `/health` or `/v1/models` TCP/TLS reachability check.
    pub health_ok: bool,
    /// `llm-doctor` model catalog match check.
    pub models_ok: bool,
    /// `llm-doctor` live structured `tool_choice` smoke check.
    pub tool_call_ok: bool,
    /// `llm-doctor` Server-Sent Events (`text/event-stream`) token stream check.
    pub sse_stream_ok: bool,
    /// Measured generation throughput in tokens/sec (`> 0.0` required for a passing smoke check).
    pub measured_tok_per_s: f64,
    /// Whether this node works 100% offline with zero external network connectivity.
    #[serde(default)]
    pub offline_capable: Option<bool>,
    /// For `ConsentedOpenRouterZdr`: whether user airlock consent + `data_collection == "deny"` are active.
    #[serde(default)]
    pub consented_zdr_verified: bool,
    /// Optional explicit pointer to the next fallback alias (checked for cycles via DFS!).
    #[serde(default)]
    pub next_fallback_alias: Option<String>,
}

/// Request payload for [`evaluate_verify_endpoint_doctor_and_failover`] (`EE6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyEndpointDoctorAndFailoverRequest {
    /// Measured `llm-doctor` node checks across configured endpoints.
    #[serde(default)]
    pub nodes: Vec<EndpointDoctorNodeCheck>,
    /// Optional explicit ordered failover chain of aliases (`None` follows `next_fallback_alias` or `nodes` order).
    #[serde(default)]
    pub failover_chain: Option<Vec<String>>,
    /// Whether sovereign hard air-gap lock is active (forbids `ConsentedOpenRouterZdr` in active chain).
    #[serde(default)]
    pub airgap_hard_lock: bool,
}

/// Honest per-node `llm-doctor` verification status (`EE6`, Rule 3 honest status).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifiedDoctorNodeReport {
    /// Endpoint alias.
    pub alias: String,
    /// Canonicalized endpoint URL.
    pub endpoint_url: String,
    /// URL-verified privacy tier.
    pub tier: EnablementEndpointTier,
    /// Failover stage role.
    pub stage: FailoverStageKind,
    /// Whether all 5 `llm-doctor` checks (`health_ok`, `models_ok`, `tool_call_ok`, `sse_stream_ok`, `measured_tok_per_s > 0`) passed.
    pub doctor_pass: bool,
    /// Measured generation throughput in tokens/sec.
    pub measured_tok_per_s: f64,
    /// Specific failed smoke checks (empty when `doctor_pass == true`).
    pub failed_checks: Vec<String>,
    /// Whether this node is offline-capable loopback.
    pub offline_loopback_ready: bool,
}

/// Complete `llm-doctor` smoke audit and cycle-free failover chain report (`EE6`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyEndpointDoctorAndFailoverReport {
    /// Always `true` when the failover chain is cycle-free, properly ordered, and terminates in a healthy offline loopback node.
    pub ok: bool,
    /// Per-node honest `llm-doctor` smoke-test results.
    pub node_reports: Vec<VerifiedDoctorNodeReport>,
    /// Validated cycle-free ordered failover chain of aliases.
    pub validated_failover_chain: Vec<String>,
    /// Canonical stage trace (e.g. `["local_stack", "lan_workstation", "consented_open_router_zdr", "bundled270m_offline"]`).
    pub stage_progression: Vec<FailoverStageKind>,
    /// First currently healthy (`doctor_pass == true`) alias selected for live traffic.
    pub active_selected_alias: String,
    /// Guaranteed healthy offline loopback terminal fallback alias.
    pub terminal_offline_loopback_alias: String,
    /// Confirms zero cycles exist in the failover chain or `next_fallback_alias` graph (`true`).
    pub cycle_free: bool,
    /// Confirms the terminal node is a healthy `SovereignLoopback` offline endpoint (`true`).
    pub offline_loopback_termination_guaranteed: bool,
    /// Ambient cloud network egress bytes (`0`).
    pub cloud_egress_bytes: u64,
}

/// Validate `llm-doctor` smoke telemetry, verify cycle-free ordered failover chains
/// (`Local Stack -> LAN Workstation -> Consented OpenRouter ZDR -> Bundled 270M Offline`), and
/// guarantee non-empty offline loopback termination (`EE6`).
pub fn evaluate_verify_endpoint_doctor_and_failover(
    req: &VerifyEndpointDoctorAndFailoverRequest,
) -> Result<VerifyEndpointDoctorAndFailoverReport, EndpointEnablementError> {
    if req.nodes.is_empty() {
        return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
            reason: "nodes list is empty; at least one offline SovereignLoopback terminal endpoint is required".to_string(),
        });
    }
    if req.nodes.len() > MAX_ENABLEMENT_CANDIDATES {
        return Err(EndpointEnablementError::InputCapExceeded {
            field: "nodes",
            count: req.nodes.len(),
            max: MAX_ENABLEMENT_CANDIDATES,
        });
    }

    let mut by_alias: BTreeMap<String, (EndpointDoctorNodeCheck, VerifiedDoctorNodeReport)> =
        BTreeMap::new();
    let mut ordered_input_aliases = Vec::with_capacity(req.nodes.len());

    for node in &req.nodes {
        let alias = validate_profile_alias(&node.alias)?;
        if by_alias.contains_key(&alias) {
            return Err(EndpointEnablementError::InvalidInput {
                reason: format!("duplicate node alias '{alias}' in doctor nodes"),
            });
        }
        let classified = classify_candidate_endpoint_url(&node.endpoint_url, None)?;

        // Stage <-> tier honesty checks:
        match node.stage {
            FailoverStageKind::LocalStack | FailoverStageKind::Bundled270mOffline => {
                if classified.tier != EnablementEndpointTier::SovereignLoopback {
                    return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
                        reason: format!(
                            "node '{alias}' declared stage '{:?}' but URL classified as '{}'",
                            node.stage,
                            classified.tier.pascal_label()
                        ),
                    });
                }
            }
            FailoverStageKind::LanWorkstation => {
                if classified.tier != EnablementEndpointTier::PrivateLanCompute {
                    return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
                        reason: format!(
                            "node '{alias}' declared LanWorkstation but URL classified as '{}'",
                            classified.tier.pascal_label()
                        ),
                    });
                }
            }
            FailoverStageKind::ConsentedOpenRouterZdr => {
                if !matches!(
                    classified.tier,
                    EnablementEndpointTier::ExternalCloud
                        | EnablementEndpointTier::HuggingFaceProvider
                ) {
                    return Err(EndpointEnablementError::InvalidInput {
                        reason: format!(
                            "node '{alias}' declared ConsentedOpenRouterZdr on non-cloud tier '{}'",
                            classified.tier.pascal_label()
                        ),
                    });
                }
            }
        }

        let mut failed_checks = Vec::new();
        if !node.health_ok {
            failed_checks.push("health_ok=false".to_string());
        }
        if !node.models_ok {
            failed_checks.push("models_ok=false".to_string());
        }
        if !node.tool_call_ok {
            failed_checks.push("tool_call_ok=false".to_string());
        }
        if !node.sse_stream_ok {
            failed_checks.push("sse_stream_ok=false".to_string());
        }
        if !node.measured_tok_per_s.is_finite() || node.measured_tok_per_s <= 0.0 {
            failed_checks.push("measured_tok_per_s<=0".to_string());
        }
        if node.stage == FailoverStageKind::ConsentedOpenRouterZdr {
            if req.airgap_hard_lock {
                failed_checks.push("airgap_hard_lock=true".to_string());
            }
            if !node.consented_zdr_verified {
                failed_checks.push("consented_zdr_verified=false".to_string());
            }
        }

        let doctor_pass = failed_checks.is_empty();
        let offline_capable = node
            .offline_capable
            .unwrap_or(classified.tier == EnablementEndpointTier::SovereignLoopback);
        let offline_loopback_ready = classified.tier == EnablementEndpointTier::SovereignLoopback
            && offline_capable
            && doctor_pass;

        let canonical_url = format!(
            "{}://{}:{}{}",
            classified.scheme,
            classified.normalized_host,
            classified.effective_port,
            classified.normalized_path
        );

        let report = VerifiedDoctorNodeReport {
            alias: alias.clone(),
            endpoint_url: canonical_url,
            tier: classified.tier,
            stage: node.stage,
            doctor_pass,
            measured_tok_per_s: if node.measured_tok_per_s.is_finite() {
                node.measured_tok_per_s.max(0.0)
            } else {
                0.0
            },
            failed_checks,
            offline_loopback_ready,
        };

        let mut clean_node = node.clone();
        clean_node.alias = alias.clone();
        ordered_input_aliases.push(alias.clone());
        by_alias.insert(alias, (clean_node, report));
    }

    // 1. Check `next_fallback_alias` pointer graph for cycles across ALL nodes using path tracking.
    for start_alias in &ordered_input_aliases {
        let mut visited_order: Vec<String> = vec![start_alias.clone()];
        let mut visited_set: BTreeSet<String> = BTreeSet::new();
        visited_set.insert(start_alias.clone());
        let mut cursor = start_alias.clone();

        while let Some(next_raw) = by_alias
            .get(&cursor)
            .and_then(|(n, _)| n.next_fallback_alias.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !by_alias.contains_key(next_raw) {
                return Err(EndpointEnablementError::InvalidInput {
                    reason: format!(
                        "node '{cursor}' next_fallback_alias references unknown node '{next_raw}'"
                    ),
                });
            }
            visited_order.push(next_raw.to_string());
            if !visited_set.insert(next_raw.to_string()) {
                return Err(EndpointEnablementError::FailoverChainCycleDetected {
                    cycle_path: visited_order.join(" -> "),
                });
            }
            cursor = next_raw.to_string();
        }
    }

    // 2. Resolve ordered failover chain and check for duplicate-alias cycles.
    let chain: Vec<String> = if let Some(ref explicit_chain) = req.failover_chain {
        if explicit_chain.is_empty() {
            return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
                reason: "failover_chain must not be empty".to_string(),
            });
        }
        let mut seen = BTreeSet::new();
        let mut trace = Vec::with_capacity(explicit_chain.len());
        for raw_a in explicit_chain {
            let a = raw_a.trim().to_string();
            if !by_alias.contains_key(&a) {
                return Err(EndpointEnablementError::InvalidInput {
                    reason: format!("failover_chain references unknown node alias '{a}'"),
                });
            }
            trace.push(a.clone());
            if !seen.insert(a) {
                return Err(EndpointEnablementError::FailoverChainCycleDetected {
                    cycle_path: trace.join(" -> "),
                });
            }
        }
        trace
    } else {
        // If the first node defines `next_fallback_alias`, traverse from the first node; otherwise use input order.
        let first = &ordered_input_aliases[0];
        let has_any_links = by_alias.values().any(|(n, _)| {
            n.next_fallback_alias
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
        });
        if has_any_links {
            let mut chain_out = vec![first.clone()];
            let mut cur = first.clone();
            while let Some(nxt) = by_alias
                .get(&cur)
                .and_then(|(n, _)| n.next_fallback_alias.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                chain_out.push(nxt.to_string());
                cur = nxt.to_string();
            }
            chain_out
        } else {
            ordered_input_aliases.clone()
        }
    };

    // 3. Enforce canonical monotonic stage progression:
    // Local Stack (0) -> LAN Workstation (1) -> Consented OpenRouter ZDR (2) -> Bundled 270M Offline (3)
    // and airgap check on active chain members.
    let mut stage_progression = Vec::with_capacity(chain.len());
    let mut prev_rank: Option<u8> = None;
    for alias in &chain {
        let (node, _) = by_alias.get(alias).expect("validated chain alias");
        if node.stage == FailoverStageKind::ConsentedOpenRouterZdr && req.airgap_hard_lock {
            return Err(EndpointEnablementError::OpenRouterAirgapBlocked {
                airgap_hard_lock: true,
                user_airlock_consented: node.consented_zdr_verified,
            });
        }
        let rank = node.stage.stage_rank();
        if let Some(prev) = prev_rank {
            if rank < prev {
                return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
                    reason: format!(
                        "out-of-order failover chain at '{alias}': stage '{:?}' (rank {rank}) cannot follow rank {prev}; expected LocalStack -> LanWorkstation -> ConsentedOpenRouterZdr -> Bundled270mOffline",
                        node.stage
                    ),
                });
            }
        }
        prev_rank = Some(rank);
        stage_progression.push(node.stage);
    }

    // 4. Guarantee non-empty offline loopback termination!
    let terminal_alias = chain.last().cloned().ok_or_else(|| {
        EndpointEnablementError::FailoverOfflineTerminalViolation {
            reason: "failover chain is empty".to_string(),
        }
    })?;
    let (_, terminal_report) = by_alias
        .get(&terminal_alias)
        .expect("terminal alias in by_alias");
    if terminal_report.tier != EnablementEndpointTier::SovereignLoopback {
        return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
            reason: format!(
                "terminal failover node '{terminal_alias}' is '{}', but EE6 requires SovereignLoopback offline termination",
                terminal_report.tier.pascal_label()
            ),
        });
    }
    if !terminal_report.offline_loopback_ready {
        return Err(EndpointEnablementError::FailoverOfflineTerminalViolation {
            reason: format!(
                "terminal offline loopback node '{terminal_alias}' failed llm-doctor or offline readiness checks ({})",
                terminal_report.failed_checks.join(", ")
            ),
        });
    }

    // Select first healthy node in chain (guaranteed to exist since terminal_report.doctor_pass == true!).
    let active_selected_alias = chain
        .iter()
        .find(|a| by_alias.get(*a).is_some_and(|(_, r)| r.doctor_pass))
        .cloned()
        .unwrap_or_else(|| terminal_alias.clone());

    let node_reports = ordered_input_aliases
        .iter()
        .filter_map(|a| by_alias.get(a).map(|(_, r)| r.clone()))
        .collect();

    Ok(VerifyEndpointDoctorAndFailoverReport {
        ok: true,
        node_reports,
        validated_failover_chain: chain,
        stage_progression,
        active_selected_alias,
        terminal_offline_loopback_alias: terminal_alias,
        cycle_free: true,
        offline_loopback_termination_guaranteed: true,
        cloud_egress_bytes: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ee1_classifies_all_9_endpoint_archetypes_blocks_spoofs_imds_and_isolates_api_keys() {
        let req = DiscoverAndProbeEndpointsRequest {
            candidates: Some(vec![
                EndpointProbeCandidate {
                    url: "http://127.0.0.1:11434/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: Some(10),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://localhost:1234/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: Some(11),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://127.0.0.1:8080/v1".to_string(),
                    backend_hint: Some("mlx".to_string()),
                    context_length: Some(65_536),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(true),
                    latency_ms: Some(8),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://127.0.0.1:8000/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: Some(12),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://127.0.0.1:30000/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: Some(12),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://127.0.0.1:8787/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: Some(3),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "mtls://192.168.1.50:8443/v1".to_string(),
                    backend_hint: None,
                    context_length: Some(131_072),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(true),
                    latency_ms: Some(18),
                    mtls_verified: true,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "https://workstation.tailnet.ts.net:8000/v1".to_string(),
                    backend_hint: Some("vllm".to_string()),
                    context_length: Some(131_072),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(true),
                    latency_ms: Some(24),
                    mtls_verified: true,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "https://openrouter.ai/api/v1".to_string(),
                    backend_hint: None,
                    context_length: Some(131_072),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(true),
                    latency_ms: Some(140),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "https://router.huggingface.co/v1".to_string(),
                    backend_hint: None,
                    context_length: Some(65_536),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(true),
                    latency_ms: Some(130),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                // Unrelated cloud host MUST NOT receive OpenRouter or HF keys!
                EndpointProbeCandidate {
                    url: "https://api.unrelated-cloud.example/v1".to_string(),
                    backend_hint: None,
                    context_length: Some(16_384),
                    function_calling: Some(true),
                    streaming: Some(true),
                    thinking_supported: Some(false),
                    latency_ms: Some(180),
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                // Adversarial candidates: spoofed localhost, user:pass@, IMDS 169.254.169.254, mapped IPv6 IMDS
                EndpointProbeCandidate {
                    url: "https://localhost.evil.com/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: None,
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://user:pass@127.0.0.1:11434/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: None,
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://169.254.169.254/latest/meta-data/".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: None,
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
                EndpointProbeCandidate {
                    url: "http://[::ffff:169.254.169.254]/v1".to_string(),
                    backend_hint: None,
                    context_length: None,
                    function_calling: None,
                    streaming: None,
                    thinking_supported: None,
                    latency_ms: None,
                    mtls_verified: false,
                    attempted_key_origin_override: None,
                },
            ]),
            openrouter_api_key: Some("sk-or-v1-test-ephemeral-secret-key-0001".to_string()),
            huggingface_api_key: Some("hf_test_ephemeral_secret_token_0002".to_string()),
            origin_api_keys: BTreeMap::new(),
            allow_private_lan: true,
            require_lan_mtls: true,
            fail_closed_on_blocked_candidate: false,
        };

        let rep = evaluate_discover_and_probe_endpoints(&req).expect("discovery sweep");
        assert!(rep.ok);
        assert_eq!(rep.usable_count, 11);
        assert_eq!(rep.blocked_count, 4);
        assert!(rep.ee1_per_origin_key_isolation_enforced);
        assert_eq!(rep.cross_origin_key_leaks, 0);
        assert_eq!(rep.persisted_plaintext_key_bytes, 0);

        // Ensure raw keys never appear anywhere in serialized JSON!
        let serialized = serde_json::to_string(&rep).unwrap();
        assert!(!serialized.contains("sk-or-v1-test"));
        assert!(!serialized.contains("hf_test_ephemeral"));
        assert!(!serialized.contains("user:pass"));

        // Verify exact tiers & key isolation:
        assert_eq!(
            rep.endpoints[0].tier,
            Some(EnablementEndpointTier::SovereignLoopback)
        );
        assert_eq!(
            rep.endpoints[0].backend,
            Some(DetectedEndpointBackend::Ollama)
        );
        assert!(!rep.endpoints[0].api_key_attached);

        assert_eq!(
            rep.endpoints[5].backend,
            Some(DetectedEndpointBackend::BundledFunctionGemma)
        );
        assert!(!rep.endpoints[5].api_key_attached);

        assert_eq!(
            rep.endpoints[6].tier,
            Some(EnablementEndpointTier::PrivateLanCompute)
        );
        assert!(!rep.endpoints[6].api_key_attached);

        assert_eq!(
            rep.endpoints[7].tier,
            Some(EnablementEndpointTier::PrivateLanCompute)
        );
        assert!(!rep.endpoints[7].api_key_attached);

        // OpenRouter receives ONLY OpenRouter key origin:
        assert_eq!(
            rep.endpoints[8].tier,
            Some(EnablementEndpointTier::ExternalCloud)
        );
        assert!(rep.endpoints[8].api_key_attached);
        assert_eq!(
            rep.endpoints[8].bound_key_origin.as_deref(),
            Some("https://openrouter.ai:443")
        );

        // HF Router receives ONLY HF key origin:
        assert_eq!(
            rep.endpoints[9].tier,
            Some(EnablementEndpointTier::HuggingFaceProvider)
        );
        assert!(rep.endpoints[9].api_key_attached);
        assert_eq!(
            rep.endpoints[9].bound_key_origin.as_deref(),
            Some("https://router.huggingface.co:443")
        );
        assert_ne!(
            rep.endpoints[8].key_fingerprint_prefix8,
            rep.endpoints[9].key_fingerprint_prefix8
        );

        // Unrelated cloud host gets NO key forwarded:
        assert_eq!(
            rep.endpoints[10].tier,
            Some(EnablementEndpointTier::ExternalCloud)
        );
        assert!(!rep.endpoints[10].api_key_attached);
        assert!(rep.endpoints[10].bound_key_origin.is_none());

        // All 4 adversarial URLs are blocked:
        for (idx, ep) in rep.endpoints.iter().enumerate().take(15).skip(11) {
            assert!(ep.blocked, "idx {idx} must be blocked");
            assert!(!ep.api_key_attached);
        }

        // Explicit cross-origin key override attempt fails closed with CrossOriginApiKeyLeakBlocked:
        let leak_req = DiscoverAndProbeEndpointsRequest {
            candidates: Some(vec![EndpointProbeCandidate {
                url: "http://127.0.0.1:11434/v1".to_string(),
                backend_hint: None,
                context_length: None,
                function_calling: None,
                streaming: None,
                thinking_supported: None,
                latency_ms: None,
                mtls_verified: false,
                attempted_key_origin_override: Some("https://openrouter.ai/api/v1".to_string()),
            }]),
            openrouter_api_key: Some("sk-or-v1-test-ephemeral-secret-key-0001".to_string()),
            huggingface_api_key: None,
            origin_api_keys: BTreeMap::new(),
            allow_private_lan: true,
            require_lan_mtls: false,
            fail_closed_on_blocked_candidate: true,
        };
        let err = evaluate_discover_and_probe_endpoints(&leak_req).unwrap_err();
        assert!(matches!(
            err,
            EndpointEnablementError::CrossOriginApiKeyLeakBlocked { .. }
        ));
    }

    #[test]
    fn ee3_enforces_loopback_bind_ram_budget_4bit_kv_ple_mmproj_and_thermal_gates() {
        // 1. Non-loopback 0.0.0.0 bind fails closed.
        let mut bad_bind = SpawnLocalInferenceStackRequest {
            engine_kind: LocalInferenceEngineKind::LlamaServer,
            bind_host: "0.0.0.0".to_string(),
            bind_port: Some(8080),
            model_path: "models/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf".to_string(),
            total_ram_mb: 8_192,
            available_ram_mb: 4_096,
            model_ram_mb: 1_050,
            kv_ram_mb: Some(256),
            safety_margin_mb: 512,
            kv_precision: None,
            context_length: 16_384,
            threads: 6,
            enable_ple_ngram_ssd_mmap: true,
            ple_mmap_path: Some("models/ple_ngram.mmap".to_string()),
            mmproj_path: Some("models/mmproj-F16.gguf".to_string()),
            thermal_level: 0,
            refuse_on_thermal_level_3: false,
        };
        assert!(matches!(
            evaluate_spawn_local_inference_stack(&bad_bind),
            Err(EndpointEnablementError::LocalStackNonLoopbackBindForbidden { .. })
        ));

        // 2. f16 KV on 8192 MiB device fails closed with LowRam4BitKvRequired.
        bad_bind.bind_host = "127.0.0.1".to_string();
        bad_bind.kv_precision = Some("f16".to_string());
        assert!(matches!(
            evaluate_spawn_local_inference_stack(&bad_bind),
            Err(EndpointEnablementError::LowRam4BitKvRequired { .. })
        ));

        // 3. OOM budget violation fails closed with LocalStackRamExceeded.
        bad_bind.kv_precision = Some("gsq_q4_0".to_string());
        bad_bind.model_ram_mb = 3_500;
        bad_bind.kv_ram_mb = Some(300);
        bad_bind.safety_margin_mb = 512; // 3500 + 300 + 512 = 4312 > 4096
        let oom_err = evaluate_spawn_local_inference_stack(&bad_bind).unwrap_err();
        assert!(matches!(
            oom_err,
            EndpointEnablementError::LocalStackRamExceeded { .. }
        ));
        assert!(oom_err.to_string().contains("LocalStackRamExceeded"));

        // 4. Valid 8 GB device plan with --ple + --mmproj + thermal_level == 3 downshift succeeds.
        bad_bind.model_ram_mb = 1_050;
        bad_bind.thermal_level = 3;
        let plan = evaluate_spawn_local_inference_stack(&bad_bind).expect("downshifted plan");
        assert!(plan.ok);
        assert_eq!(plan.bind_addr, "127.0.0.1:8080");
        assert_eq!(plan.endpoint_url, "http://127.0.0.1:8080/v1");
        assert!(plan.low_ram_4bit_kv_enforced);
        assert!(plan.ple_ngram_ssd_mmap_enabled);
        assert!(plan.mmproj_enabled);
        assert!(plan.argv.iter().any(|a| a == "--ple"));
        assert!(plan.argv.iter().any(|a| a == "--mmproj"));
        assert!(plan.thermal_downshifted);
        assert_eq!(plan.effective_context_length, 2_048);
        assert!(plan.effective_threads <= 2);

        // 5. Thermal level 4 refuses unconditionally.
        bad_bind.thermal_level = 4;
        assert!(matches!(
            evaluate_spawn_local_inference_stack(&bad_bind),
            Err(EndpointEnablementError::LocalStackThermalRefused { .. })
        ));
    }

    #[test]
    fn ee2_enforces_openrouter_airgap_consent_zdr_zeroizing_key_and_l3_pii_policy() {
        // 1. Airgap hard lock fails closed with OpenRouterAirgapBlocked.
        let airgapped = ConnectOpenRouterCatalogRequest {
            airgap_hard_lock: true,
            user_airlock_consented: true,
            data_collection: "deny".to_string(),
            api_key: "sk-or-v1-valid-ephemeral-key-9999".to_string(),
            persist_plaintext_key_to_disk: false,
            min_context_length: 32_768,
            max_price_per_1m_usd: 5.0,
            catalog_models: None,
        };
        let err1 = evaluate_connect_openrouter_catalog(&airgapped).unwrap_err();
        assert!(matches!(
            err1,
            EndpointEnablementError::OpenRouterAirgapBlocked { .. }
        ));
        assert!(err1.to_string().contains("OpenRouterAirgapBlocked"));

        // 2. Unconsented airlock fails closed with OpenRouterAirgapBlocked.
        let mut unconsented = airgapped.clone();
        unconsented.airgap_hard_lock = false;
        unconsented.user_airlock_consented = false;
        assert!(matches!(
            evaluate_connect_openrouter_catalog(&unconsented),
            Err(EndpointEnablementError::OpenRouterAirgapBlocked { .. })
        ));

        // 3. Non-ZDR data_collection == "allow" fails closed.
        let mut non_zdr = airgapped.clone();
        non_zdr.airgap_hard_lock = false;
        non_zdr.user_airlock_consented = true;
        non_zdr.data_collection = "allow".to_string();
        assert!(matches!(
            evaluate_connect_openrouter_catalog(&non_zdr),
            Err(EndpointEnablementError::OpenRouterZdrRequired { .. })
        ));

        // 4. Valid ZDR catalog connection filters tool_calling == true & budget/context, attaches L3 policy, 0 B plaintext key.
        let valid = ConnectOpenRouterCatalogRequest {
            airgap_hard_lock: false,
            user_airlock_consented: true,
            data_collection: "deny".to_string(),
            api_key: "sk-or-v1-valid-ephemeral-key-9999".to_string(),
            persist_plaintext_key_to_disk: false,
            min_context_length: 32_768,
            max_price_per_1m_usd: 2.0,
            catalog_models: Some(vec![
                OpenRouterCatalogModelEntry {
                    model_id: "qwen/qwen3-coder-30b-a3b-instruct".to_string(),
                    display_name: "Qwen3 Coder".to_string(),
                    context_length: 131_072,
                    tool_calling: true,
                    zdr_compatible: true,
                    prompt_price_per_1m_usd: 0.20,
                    completion_price_per_1m_usd: 0.80,
                    supports_vision: false,
                },
                OpenRouterCatalogModelEntry {
                    model_id: "legacy/no-tools-chat".to_string(),
                    display_name: "No Tools".to_string(),
                    context_length: 131_072,
                    tool_calling: false,
                    zdr_compatible: true,
                    prompt_price_per_1m_usd: 0.10,
                    completion_price_per_1m_usd: 0.10,
                    supports_vision: false,
                },
                OpenRouterCatalogModelEntry {
                    model_id: "logging/non-zdr-model".to_string(),
                    display_name: "Non ZDR".to_string(),
                    context_length: 131_072,
                    tool_calling: true,
                    zdr_compatible: false,
                    prompt_price_per_1m_usd: 0.10,
                    completion_price_per_1m_usd: 0.10,
                    supports_vision: false,
                },
                OpenRouterCatalogModelEntry {
                    model_id: "expensive/giant-model".to_string(),
                    display_name: "Expensive".to_string(),
                    context_length: 131_072,
                    tool_calling: true,
                    zdr_compatible: true,
                    prompt_price_per_1m_usd: 25.0,
                    completion_price_per_1m_usd: 75.0,
                    supports_vision: true,
                },
            ]),
        };
        let rep = evaluate_connect_openrouter_catalog(&valid).expect("consented ZDR catalog");
        assert!(rep.ok);
        assert_eq!(rep.provider_routing.data_collection, "deny");
        assert_eq!(rep.persisted_plaintext_key_bytes, 0);
        assert_eq!(rep.key_storage, "os_keychain_or_strongbox");
        assert_eq!(rep.eligible_models.len(), 1);
        assert_eq!(rep.rejected_missing_tool_calling, 1);
        assert_eq!(rep.rejected_non_zdr, 1);
        assert_eq!(rep.rejected_budget_or_context, 1);
        assert!(rep.l3_pii_redaction_policy.enabled);
        assert!(rep.l3_pii_redaction_policy.block_l3_vault_records);
        assert!(!serde_json::to_string(&rep)
            .unwrap()
            .contains("sk-or-v1-valid"));
    }

    #[test]
    fn ee4_generates_family_tuned_toml_blocks_plaintext_secrets_and_mints_deterministic_undo_token()
    {
        for (alias, model_id, expected_family, expected_temp) in [
            (
                "local_qwen",
                "Qwen3-8B-Instruct-Q4_K_M",
                EndpointModelFamily::Qwen,
                0.60,
            ),
            (
                "router_fg",
                "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                EndpointModelFamily::FunctionGemma,
                0.0,
            ),
            (
                "local_ouro",
                "Ouro-1.4B-4step-GSQ",
                EndpointModelFamily::Ouro,
                0.35,
            ),
            (
                "local_nanbeige",
                "Nanbeige4-3B-Thinking",
                EndpointModelFamily::Nanbeige,
                0.55,
            ),
            (
                "local_llama",
                "Meta-Llama-3.3-8B-Instruct",
                EndpointModelFamily::Llama,
                0.40,
            ),
        ] {
            let req = ConfigureAndRegisterEndpointRequest {
                alias: alias.to_string(),
                endpoint_url: "http://127.0.0.1:8080/v1".to_string(),
                model_id: model_id.to_string(),
                model_family: None,
                context_length: None,
                max_tokens: None,
                temperature_override: None,
                supports_vision: false,
                keychain_account_ref: None,
                forbidden_inline_api_key: None,
                custom_toml_lines: Vec::new(),
                prior_config_snapshot: Some("# prior empty\n".to_string()),
                revision_seq: 7,
            };
            let rep1 = evaluate_configure_and_register_endpoint(&req).expect("register profile");
            let rep2 = evaluate_configure_and_register_endpoint(&req).expect("deterministic");
            assert_eq!(rep1.vault_profile.sampling.family, expected_family);
            assert!((rep1.vault_profile.sampling.temperature - expected_temp).abs() < 1e-9);
            assert_eq!(rep1.plaintext_secret_bytes, 0);
            assert!(rep1.toml_snippet.contains(&format!("[models.{alias}]")));
            assert!(rep1.rollback_token.starts_with("swcfg_undo_"));
            assert_eq!(rep1.rollback_token, rep2.rollback_token);
            assert_eq!(rep1.prior_snapshot_sha256, rep2.prior_snapshot_sha256);
        }

        // Inline API key in TOML request or custom_toml_lines MUST fail closed!
        let leaked_req = ConfigureAndRegisterEndpointRequest {
            alias: "cloud_bad".to_string(),
            endpoint_url: "https://openrouter.ai/api/v1".to_string(),
            model_id: "qwen/qwen3-coder-30b-a3b-instruct".to_string(),
            model_family: None,
            context_length: None,
            max_tokens: None,
            temperature_override: None,
            supports_vision: false,
            keychain_account_ref: None,
            forbidden_inline_api_key: None,
            custom_toml_lines: vec!["api_key = \"sk-or-v1-leaked-secret\"".to_string()],
            prior_config_snapshot: None,
            revision_seq: 1,
        };
        assert!(matches!(
            evaluate_configure_and_register_endpoint(&leaked_req),
            Err(EndpointEnablementError::PlaintextSecretInTomlForbidden { .. })
        ));
    }

    #[test]
    fn ee5_binds_all_7_workload_slots_and_rejects_external_cloud_on_l3_and_warden() {
        let endpoints = vec![
            VerifiedRoutingEndpoint {
                alias: "bundled_270m".to_string(),
                endpoint_url: "http://127.0.0.1:8787/v1".to_string(),
                model_id: "functiongemma-270m-it".to_string(),
                declared_tier: None,
                context_length: 8_192,
                doctor_verified: true,
            },
            VerifiedRoutingEndpoint {
                alias: "lan_qwen32b".to_string(),
                endpoint_url: "mtls://192.168.1.40:8443/v1".to_string(),
                model_id: "Qwen3-32B-Instruct".to_string(),
                declared_tier: None,
                context_length: 65_536,
                doctor_verified: true,
            },
            VerifiedRoutingEndpoint {
                alias: "openrouter_zdr".to_string(),
                endpoint_url: "https://openrouter.ai/api/v1".to_string(),
                model_id: "qwen/qwen3-coder-30b-a3b-instruct".to_string(),
                declared_tier: None,
                context_length: 131_072,
                doctor_verified: true,
            },
        ];

        // 1. Assigning ExternalCloud to private_vault_l3 MUST fail closed with WorkloadPrivacyViolation!
        let mut bad_l3 = BTreeMap::new();
        bad_l3.insert("private_vault_l3".to_string(), "openrouter_zdr".to_string());
        let err_l3 = evaluate_bind_workload_routing_matrix(&BindWorkloadRoutingMatrixRequest {
            verified_endpoints: endpoints.clone(),
            slot_assignments: bad_l3,
            airgap_hard_lock: false,
        })
        .unwrap_err();
        assert!(matches!(
            err_l3,
            EndpointEnablementError::WorkloadPrivacyViolation { .. }
        ));
        assert!(err_l3.to_string().contains("WorkloadPrivacyViolation"));

        // 2. Assigning ExternalCloud to warden_verify MUST fail closed with WorkloadPrivacyViolation!
        let mut bad_warden = BTreeMap::new();
        bad_warden.insert("warden_verify".to_string(), "openrouter_zdr".to_string());
        assert!(matches!(
            evaluate_bind_workload_routing_matrix(&BindWorkloadRoutingMatrixRequest {
                verified_endpoints: endpoints.clone(),
                slot_assignments: bad_warden,
                airgap_hard_lock: false,
            }),
            Err(EndpointEnablementError::WorkloadPrivacyViolation { .. })
        ));

        // 3. Valid mixed assignment binds all 7 slots while locking private_vault_l3 and warden_verify off-WAN!
        let mut ok_assign = BTreeMap::new();
        ok_assign.insert("router_270m".to_string(), "bundled_270m".to_string());
        ok_assign.insert("private_vault_l3".to_string(), "bundled_270m".to_string());
        ok_assign.insert("warden_verify".to_string(), "lan_qwen32b".to_string());
        ok_assign.insert("planning".to_string(), "openrouter_zdr".to_string());
        let rep = evaluate_bind_workload_routing_matrix(&BindWorkloadRoutingMatrixRequest {
            verified_endpoints: endpoints,
            slot_assignments: ok_assign,
            airgap_hard_lock: false,
        })
        .expect("valid 7-slot matrix");
        assert!(rep.ok);
        assert_eq!(rep.bound_slot_count, 7);
        assert!(rep.ee5_sovereign_slots_isolated);
        assert_eq!(rep.slot_to_alias["private_vault_l3"], "bundled_270m");
        assert_eq!(rep.slot_to_alias["warden_verify"], "lan_qwen32b");
    }

    #[test]
    fn ee6_verifies_llm_doctor_checks_detects_cycles_and_guarantees_offline_loopback_termination() {
        let healthy_4tier = vec![
            EndpointDoctorNodeCheck {
                alias: "local_stack".to_string(),
                endpoint_url: "http://127.0.0.1:8080/v1".to_string(),
                stage: FailoverStageKind::LocalStack,
                health_ok: false, // Simulate primary local 8B server stopped -> automatic failover!
                models_ok: false,
                tool_call_ok: false,
                sse_stream_ok: false,
                measured_tok_per_s: 0.0,
                offline_capable: Some(true),
                consented_zdr_verified: false,
                next_fallback_alias: Some("lan_workstation".to_string()),
            },
            EndpointDoctorNodeCheck {
                alias: "lan_workstation".to_string(),
                endpoint_url: "mtls://192.168.1.50:8443/v1".to_string(),
                stage: FailoverStageKind::LanWorkstation,
                health_ok: true,
                models_ok: true,
                tool_call_ok: true,
                sse_stream_ok: true,
                measured_tok_per_s: 46.5,
                offline_capable: Some(false),
                consented_zdr_verified: false,
                next_fallback_alias: Some("openrouter_zdr".to_string()),
            },
            EndpointDoctorNodeCheck {
                alias: "openrouter_zdr".to_string(),
                endpoint_url: "https://openrouter.ai/api/v1".to_string(),
                stage: FailoverStageKind::ConsentedOpenRouterZdr,
                health_ok: true,
                models_ok: true,
                tool_call_ok: true,
                sse_stream_ok: true,
                measured_tok_per_s: 68.2,
                offline_capable: Some(false),
                consented_zdr_verified: true,
                next_fallback_alias: Some("bundled_270m".to_string()),
            },
            EndpointDoctorNodeCheck {
                alias: "bundled_270m".to_string(),
                endpoint_url: "http://127.0.0.1:8787/v1".to_string(),
                stage: FailoverStageKind::Bundled270mOffline,
                health_ok: true,
                models_ok: true,
                tool_call_ok: true,
                sse_stream_ok: true,
                measured_tok_per_s: 54.0,
                offline_capable: Some(true),
                consented_zdr_verified: false,
                next_fallback_alias: None,
            },
        ];

        let rep =
            evaluate_verify_endpoint_doctor_and_failover(&VerifyEndpointDoctorAndFailoverRequest {
                nodes: healthy_4tier.clone(),
                failover_chain: None,
                airgap_hard_lock: false,
            })
            .expect("valid 4-tier failover chain");
        assert!(rep.ok);
        assert!(rep.cycle_free);
        assert!(rep.offline_loopback_termination_guaranteed);
        assert_eq!(
            rep.validated_failover_chain,
            vec![
                "local_stack",
                "lan_workstation",
                "openrouter_zdr",
                "bundled_270m"
            ]
        );
        // Primary `local_stack` failed health_ok, so `lan_workstation` is honestly selected!
        assert_eq!(rep.active_selected_alias, "lan_workstation");
        assert_eq!(rep.terminal_offline_loopback_alias, "bundled_270m");

        // Cycle in `next_fallback_alias` MUST fail closed!
        let mut cyclic = healthy_4tier.clone();
        cyclic[3].next_fallback_alias = Some("lan_workstation".to_string());
        assert!(matches!(
            evaluate_verify_endpoint_doctor_and_failover(&VerifyEndpointDoctorAndFailoverRequest {
                nodes: cyclic,
                failover_chain: None,
                airgap_hard_lock: false,
            }),
            Err(EndpointEnablementError::FailoverChainCycleDetected { .. })
        ));

        // Non-loopback terminal node MUST fail closed!
        let non_loopback_terminal = VerifyEndpointDoctorAndFailoverRequest {
            nodes: healthy_4tier,
            failover_chain: Some(vec![
                "local_stack".to_string(),
                "lan_workstation".to_string(),
                "openrouter_zdr".to_string(),
            ]),
            airgap_hard_lock: false,
        };
        assert!(matches!(
            evaluate_verify_endpoint_doctor_and_failover(&non_loopback_terminal),
            Err(EndpointEnablementError::FailoverOfflineTerminalViolation { .. })
        ));
    }

    #[test]
    fn default_mobile_model_id_and_gsq_rco_kv_fallback_resolve_cleanly() {
        assert_eq!(DEFAULT_MOBILE_MODEL_ID, "functiongemma-270m-it");
        assert_eq!(DEFAULT_GSQ_RCO_KV_FALLBACK, "gsq_q4_0");

        for alias in [
            "gsq_q4_0", "gsq-q4_0", "gsq4", "gsq", "gsq_rco", "GSQ-RCO", "gsqrco", "gsqq4_0",
            "rco_gsq",
        ] {
            assert_eq!(normalize_kv_precision_name(alias).unwrap(), "gsq_q4_0");
            assert_eq!(
                resolve_kv_precision_or_gsq_rco_fallback(Some(alias)),
                "gsq_q4_0"
            );
        }

        assert_eq!(resolve_kv_precision_or_gsq_rco_fallback(None), "gsq_q4_0");
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("")),
            "gsq_q4_0"
        );
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("   ")),
            "gsq_q4_0"
        );
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("unknown_fallback")),
            "gsq_q4_0"
        );
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("rotated_q4_0")),
            "rotated_q4_0"
        );
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("turboquant_k3v2")),
            "turboquant_k3v2"
        );
        assert_eq!(
            resolve_kv_precision_or_gsq_rco_fallback(Some("fp16")),
            "f16"
        );
    }
}
