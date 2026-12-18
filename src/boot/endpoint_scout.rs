//! FunctionGemma Endpoint Scout & Automatic Failover (`selfware`).
//!
//! When the configured primary LLM endpoint is down (`FailureKind::LlmUnreachable`,
//! connection refused, DNS failure, or an offline ngrok/Cloudflare tunnel),
//! Selfware can load its local **FunctionGemma 270M IT** (`functiongemma-270m-it-UD-Q6_K_XL.gguf`
//! on `llama-server` port `8787`), probe candidate local/LAN/cloud endpoints,
//! and use FunctionGemma to select a verified live endpoint (or serve as the
//! offline fallback endpoint itself when all external servers are down).
//!
//! Safety invariants:
//! - FunctionGemma NEVER invents an unverified URL: it only selects an index from
//!   the pre-probed `Vec<ScoutedEndpoint>` list that passed a live `/models` health check.
//! - Hosted API keys (`config.api_key`) are NEVER forwarded to unrelated third-party
//!   fallback endpoints; a candidate only receives a key if it comes from its own
//!   explicit `[models.<name>]` profile or `SELFWARE_LOCAL_API_KEY`.

use std::time::{Duration, Instant};

use super::model::{
    active_boot_server_kind, boot_dir, ensure_background_boot_server_for_model_with_context,
    find_bundled_model, find_healthy_boot_server_port, find_llama_server, is_boot_server_endpoint,
    is_stub_json_value, is_stub_server_healthy, model_path_in, verify_model_file,
    FUNCTIONGEMMA_CTX_32K, SERVER_ALIAS, SERVER_PORT, SHIPPED_BOOT_MODEL_ID,
};

/// Physical control & privacy classification of an LLM compute endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivacyTier {
    /// On-device loopback (`127.0.0.1`, `[::1]`, exact `localhost`) — 100% physical control, zero network egress.
    SovereignLoopback,
    /// Private LAN / Tailscale physical compute (RFC1918 `10.0.0.0/8`, `172.16.0.0/12`,
    /// `192.168.0.0/16`, CGNAT `100.64.0.0/10`, `.local`, `.lan`, `.ts.net`).
    PrivateLanCompute,
    /// Tunneled user compute (`ngrok.dev`, `ngrok-free.app`, `ngrok.io`, `trycloudflare.com`).
    TunneledCompute,
    /// HuggingFace Inference / Router or GGUF model hub (`huggingface.co`, `hf.space`).
    HuggingFaceProvider,
    /// Third-party hosted cloud provider (`openrouter.ai`, `api.openai.com`, etc.).
    ExternalCloud,
}

impl PrivacyTier {
    pub const fn badge(self) -> &'static str {
        match self {
            Self::SovereignLoopback => "🔒 SOVEREIGN_LOOPBACK (On-Device Physical Control)",
            Self::PrivateLanCompute => "🏠 PRIVATE_LAN_COMPUTE (Local Network Physical Control)",
            Self::TunneledCompute => "🌉 TUNNELED_COMPUTE (Remote Tunnel to Compute)",
            Self::HuggingFaceProvider => "🤗 HUGGINGFACE_PROVIDER (HF Hub / Router)",
            Self::ExternalCloud => "☁️ EXTERNAL_CLOUD (Hosted Provider)",
        }
    }
}

fn is_private_or_cgnat_ipv4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 100 && (64..=127).contains(&b))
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

/// Classify an endpoint URL by its physical control and privacy tier.
///
/// Uses strict [`url::Url::parse`] inspection of `url.host()` ONLY (ignoring
/// path, query parameters, fragments, and rejecting embedded `user:pass@`
/// userinfo) so spoofed URLs like `https://localhost.evil.com/v1`,
/// `http://127.0.0.1.attacker.example/v1`, `https://api.openai.com/v1?next=192.168.0.1`,
/// `http://172.217.0.1/v1`, `http://100.1.1.1/v1`, and `https://evilhuggingface.co/v1`
/// are always classified as [`PrivacyTier::ExternalCloud`].
pub fn classify_endpoint_privacy_tier(endpoint: &str) -> PrivacyTier {
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return PrivacyTier::ExternalCloud;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return PrivacyTier::ExternalCloud;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return PrivacyTier::ExternalCloud;
    }

    match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            if ip.is_loopback() {
                PrivacyTier::SovereignLoopback
            } else if is_private_or_cgnat_ipv4(ip) {
                PrivacyTier::PrivateLanCompute
            } else {
                PrivacyTier::ExternalCloud
            }
        }
        Some(url::Host::Ipv6(ip)) => {
            if ip.is_loopback() {
                PrivacyTier::SovereignLoopback
            } else if let Some(v4) = ip.to_ipv4_mapped() {
                if v4.is_loopback() {
                    PrivacyTier::SovereignLoopback
                } else if is_private_or_cgnat_ipv4(v4) {
                    PrivacyTier::PrivateLanCompute
                } else {
                    PrivacyTier::ExternalCloud
                }
            } else if (ip.segments()[0] & 0xfe00) == 0xfc00 {
                PrivacyTier::PrivateLanCompute
            } else {
                PrivacyTier::ExternalCloud
            }
        }
        Some(url::Host::Domain(raw_domain)) => {
            let host = raw_domain.trim_end_matches('.').to_ascii_lowercase();
            if host == "localhost" {
                PrivacyTier::SovereignLoopback
            } else if domain_has_suffix_label(&host, ".local")
                || domain_has_suffix_label(&host, ".lan")
                || domain_has_suffix_label(&host, ".ts.net")
            {
                PrivacyTier::PrivateLanCompute
            } else if domain_matches_registrable(&host, "huggingface.co")
                || domain_matches_registrable(&host, "hf.space")
            {
                PrivacyTier::HuggingFaceProvider
            } else if domain_matches_registrable(&host, "ngrok.dev")
                || domain_matches_registrable(&host, "ngrok-free.app")
                || domain_matches_registrable(&host, "ngrok.io")
                || domain_matches_registrable(&host, "trycloudflare.com")
            {
                PrivacyTier::TunneledCompute
            } else {
                PrivacyTier::ExternalCloud
            }
        }
        None => PrivacyTier::ExternalCloud,
    }
}

/// Returns `true` whenever `endpoint` targets loopback or an unspecified local
/// bind address (including IPv6 `[::]` and IPv4-mapped `[::ffff:127.0.0.1]` /
/// `[::ffff:0.0.0.0]`) and therefore requires agreeing `/health` `model` +
/// neural engine ownership proof (and direct `no_proxy()` probing).
pub(crate) fn endpoint_requires_local_neural_proof(endpoint: &str) -> bool {
    let trimmed = endpoint.trim();
    if classify_endpoint_privacy_tier(trimmed) == PrivacyTier::SovereignLoopback
        || crate::config::is_local_endpoint(trimmed)
    {
        return true;
    }
    let Ok(url) = url::Url::parse(trimmed) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
        }
        _ => false,
    }
}

fn posix_single_quote(raw: &str) -> String {
    let clean: String = raw.chars().filter(|&c| c != '\r' && c != '\n').collect();
    format!("'{}'", clean.replace('\'', "'\\''"))
}

fn powershell_single_quote(raw: &str) -> String {
    let clean: String = raw.chars().filter(|&c| c != '\r' && c != '\n').collect();
    format!("'{}'", clean.replace('\'', "''"))
}

fn cmd_quoted_set_assignment(var_name: &str, raw: &str) -> String {
    let mut sanitized = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\r' | '\n' | '"' => {}
            '%' => sanitized.push_str("%%"),
            '!' => sanitized.push_str("^!"),
            _ => sanitized.push(ch),
        }
    }
    format!("set \"{var_name}={sanitized}\"")
}

/// Generate cross-platform setup and diagnostic commands for Linux/macOS (`bash`/`zsh`),
/// Windows (`PowerShell`), and Windows (`cmd.exe`) to connect `selfware` to `endpoint` and `model`.
pub fn format_cross_platform_provider_commands(endpoint: &str, model: &str) -> String {
    let safe_ep = crate::config::redact_endpoint(endpoint);
    let was_redacted = crate::config::endpoint_has_userinfo(endpoint) || safe_ep != endpoint;
    let tier = classify_endpoint_privacy_tier(endpoint);
    let models_url = format!("{}/models", safe_ep.trim_end_matches('/'));

    let posix_ep = posix_single_quote(&safe_ep);
    let posix_model = posix_single_quote(model);
    let posix_models_url = posix_single_quote(&models_url);

    let ps_ep = powershell_single_quote(&safe_ep);
    let ps_model = powershell_single_quote(model);
    let ps_models_url = powershell_single_quote(&models_url);

    let cmd_set_ep = cmd_quoted_set_assignment("SELFWARE_ENDPOINT", &safe_ep);
    let cmd_set_model = cmd_quoted_set_assignment("SELFWARE_MODEL", model);

    let redaction_note = if was_redacted {
        "\n• **Security Note**: Embedded URL credentials or query parameters were redacted above — store API keys in your OS keyring (`selfware config set-key`) or `SELFWARE_API_KEY`, never inside the endpoint URL."
    } else {
        ""
    };

    format!(
        "🧭 **Cross-Platform Provider Harness (`{safe_ep}` · `{model}`)**\n\
         • **Privacy Tier**: {}{redaction_note}\n\
         • **Linux / macOS (`bash` / `zsh`)**:\n\
           `SELFWARE_ENDPOINT={posix_ep} SELFWARE_MODEL={posix_model} selfware`\n\
           `curl -sS {posix_models_url}`\n\
         • **Windows (`PowerShell` / `pwsh`)**:\n\
           `$env:SELFWARE_ENDPOINT={ps_ep}; $env:SELFWARE_MODEL={ps_model}; selfware`\n\
           `Invoke-RestMethod -Uri {ps_models_url}`\n\
         • **Windows (`cmd.exe`)**:\n\
           `{cmd_set_ep} && {cmd_set_model} && selfware`",
        tier.badge()
    )
}

/// A candidate endpoint that passed a live `/v1/models` reachability probe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScoutedEndpoint {
    /// Human-readable provider label (e.g. `"LAN vLLM/SGLang"`, `"Ollama"`, `"FunctionGemma 270M"`).
    pub provider: String,
    /// OpenAI-compatible base URL (ending in `/v1`).
    pub endpoint: String,
    /// Model ID listed by this endpoint (or verified against `/health` when `health_verified` is `true`).
    pub model: String,
    /// Live context window reported by `/v1/models` (`max_model_len`,
    /// `context_length`, or `meta.n_ctx`) or `/props` `n_ctx`; `None` when the
    /// endpoint did not report a live window.
    pub context_length: Option<usize>,
    /// Round-trip latency of the `/v1/models` probe in milliseconds.
    pub latency_ms: u64,
    /// Optional `[models.<name>]` profile key from `selfware.toml` that matched this endpoint.
    pub profile_name: Option<String>,
    /// `true` ONLY when `/health` + engine ownership proof actually succeeded (`Slice 9 Issue 11`).
    pub health_verified: bool,
}

/// Result of running the FunctionGemma Endpoint Scout when an endpoint is down.
#[derive(Debug, Clone)]
pub struct EndpointScoutReport {
    /// The endpoint that failed and triggered scouting.
    pub failed_endpoint: String,
    /// All candidate endpoints that passed the live `/v1/models` probe.
    pub reachable: Vec<ScoutedEndpoint>,
    /// Index into `reachable` chosen by FunctionGemma (or deterministic ranker).
    pub selected_index: Option<usize>,
    /// Whether FunctionGemma 270M IT was loaded and consulted for the selection.
    pub functiongemma_used: bool,
    /// Raw reasoning / tool call returned by FunctionGemma (for auditability in logs).
    pub functiongemma_rationale: Option<String>,
}

impl EndpointScoutReport {
    /// Return the selected [`ScoutedEndpoint`], if any candidate was reachable.
    pub fn selected(&self) -> Option<&ScoutedEndpoint> {
        self.selected_index.and_then(|idx| self.reachable.get(idx))
    }

    /// Concise human-readable summary for TUI chat/log banners.
    pub fn summary_line(&self) -> String {
        match self.selected() {
            Some(chosen) => {
                let via = if self.functiongemma_used {
                    "via FunctionGemma 270M scout"
                } else {
                    "via deterministic endpoint probe"
                };
                let ctx_str = chosen
                    .context_length
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                let status_str = if chosen.health_verified {
                    "health verified"
                } else {
                    "reachable (/v1/models listed; health unverified)"
                };
                format!(
                    "🦊 Endpoint failover ({via}): switched from `{}` → `{}` ({} · model `{}` · ctx {} · {}ms · {status_str})",
                    crate::config::redact_endpoint(&self.failed_endpoint),
                    crate::config::redact_endpoint(&chosen.endpoint),
                    chosen.provider,
                    chosen.model,
                    ctx_str,
                    chosen.latency_ms
                )
            }
            None => format!(
                "⚠️ Endpoint `{}` is unreachable and no live fallback endpoints responded.",
                crate::config::redact_endpoint(&self.failed_endpoint)
            ),
        }
    }
}

/// Returns `true` when `error` indicates the LLM endpoint is down, unreachable,
/// or behind an offline tunnel/gateway (e.g. `ERR_NGROK_3200`, `Connection refused`,
/// DNS lookup failure, `502 Bad Gateway`, `503 Service Unavailable`).
pub fn is_endpoint_down_error(error: &str) -> bool {
    #[cfg(feature = "resilience")]
    if crate::self_healing::recovery_tree::classify(error)
        == crate::self_healing::FailureKind::LlmUnreachable
    {
        return true;
    }
    let lower = error.to_ascii_lowercase();
    lower.contains("err_ngrok_3200")
        || lower.contains("err_ngrok_8012")
        || (lower.contains("tunnel") && lower.contains("offline"))
        || lower.contains("502 bad gateway")
        || lower.contains("503 service unavailable")
        || lower.contains("connection refused")
        || lower.contains("error trying to connect")
        || lower.contains("failed to lookup address")
        || lower.contains("dns error")
        || lower.contains("network is unreachable")
        || lower.contains("no route to host")
}

/// Build the ordered list of candidate endpoints to probe when `config.endpoint` is down.
/// Each tuple is `(provider_label, endpoint_url, preferred_model, context_hint, profile_name)`.
pub fn candidate_endpoints_for_config(
    config: &crate::config::Config,
) -> Vec<(
    String,
    String,
    Option<String>,
    Option<usize>,
    Option<String>,
)> {
    let current_norm = config.endpoint.trim().trim_end_matches('/').to_string();
    let mut out: Vec<(
        String,
        String,
        Option<String>,
        Option<usize>,
        Option<String>,
    )> = Vec::new();

    let mut push_unique = |provider: String,
                           endpoint: String,
                           model: Option<String>,
                           ctx: Option<usize>,
                           profile_name: Option<String>| {
        let norm = endpoint.trim().trim_end_matches('/').to_string();
        if norm.is_empty() || norm.eq_ignore_ascii_case(&current_norm) {
            return;
        }
        if out.iter().any(|(_, existing, _, _, _)| {
            existing.trim_end_matches('/').eq_ignore_ascii_case(&norm)
        }) {
            return;
        }
        out.push((provider, endpoint, model, ctx, profile_name));
    };

    // 1. Explicit `[models.<name>]` profiles from `config.models`
    let mut profile_entries: Vec<_> = config.models.iter().collect();
    profile_entries.sort_by_key(|(name, _)| *name);
    for (name, profile) in profile_entries {
        if *name == "default" {
            continue;
        }
        push_unique(
            format!("Profile [{name}]"),
            profile.endpoint.clone(),
            (!profile.model.trim().is_empty()).then(|| profile.model.clone()),
            Some(profile.context_length),
            Some(name.clone()),
        );
    }

    // 2. Explicit environment fallback overrides (`SELFWARE_FALLBACK_ENDPOINT`,
    //    `SELFWARE_LOCAL_ENDPOINT`, and comma-separated `SELFWARE_SCOUT_ENDPOINTS`).
    let model_override = std::env::var("SELFWARE_LOCAL_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    for env_key in ["SELFWARE_FALLBACK_ENDPOINT", "SELFWARE_LOCAL_ENDPOINT"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                push_unique(
                    format!("Env ({env_key})"),
                    trimmed.to_string(),
                    model_override.clone(),
                    None,
                    None,
                );
            }
        }
    }
    if let Ok(raw_list) = std::env::var("SELFWARE_SCOUT_ENDPOINTS") {
        for entry in raw_list.split(',') {
            let trimmed = entry.trim();
            if !trimmed.is_empty() {
                push_unique(
                    "Env (SELFWARE_SCOUT_ENDPOINTS)".to_string(),
                    trimmed.to_string(),
                    model_override.clone(),
                    None,
                    None,
                );
            }
        }
    }

    // 3. Standard local LLM servers
    push_unique(
        "Local vLLM / SGLang (:8000)".to_string(),
        "http://localhost:8000/v1".to_string(),
        None,
        None,
        None,
    );
    push_unique(
        "Local LM Studio (:1234)".to_string(),
        "http://127.0.0.1:1234/v1".to_string(),
        None,
        None,
        None,
    );
    push_unique(
        "Local Ollama (:11434)".to_string(),
        "http://localhost:11434/v1".to_string(),
        None,
        None,
        None,
    );
    push_unique(
        "Local llama.cpp / MLX (:8080)".to_string(),
        "http://localhost:8080/v1".to_string(),
        None,
        None,
        None,
    );
    push_unique(
        "Local SGLang (:30000)".to_string(),
        "http://127.0.0.1:30000/v1".to_string(),
        None,
        None,
        None,
    );

    // 4. HuggingFace Router — only included when BOTH `SELFWARE_HF_MODEL` and
    //    `HF_TOKEN` / `HUGGINGFACE_API_KEY` are explicitly configured.
    let hf_model = std::env::var("SELFWARE_HF_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_hf_token = std::env::var("HF_TOKEN")
        .or_else(|_| std::env::var("HUGGINGFACE_API_KEY"))
        .is_ok_and(|k| !k.trim().is_empty());
    if should_include_hf_router_candidate(has_hf_token, hf_model.as_deref()) {
        if let Some(hf_m) = hf_model {
            push_unique(
                "HuggingFace Router (router.huggingface.co)".to_string(),
                "https://router.huggingface.co/v1".to_string(),
                Some(hf_m),
                Some(32_768),
                None,
            );
        }
    }

    // 5. Local neural FunctionGemma 270M (:8787) — only include when not actively
    //    occupied by the non-neural StubHarness (`probe_openai_endpoint` also rejects stubs).
    if active_boot_server_kind() != Some(crate::engine::EngineKind::StubHarness) {
        push_unique(
            "Bundled FunctionGemma 270M (:8787)".to_string(),
            format!("http://127.0.0.1:{}/v1", SERVER_PORT),
            Some("functiongemma-270m-it".to_string()),
            Some(FUNCTIONGEMMA_CTX_32K),
            None,
        );
    }

    out
}

/// Pure gate deciding whether `https://router.huggingface.co/v1` may be added
/// to the scout candidate list: requires BOTH a non-empty HF credential AND an
/// explicitly pinned non-empty `SELFWARE_HF_MODEL`.
pub fn should_include_hf_router_candidate(
    has_hf_token: bool,
    pinned_hf_model: Option<&str>,
) -> bool {
    has_hf_token && pinned_hf_model.is_some_and(|m| !m.trim().is_empty())
}

pub(crate) fn is_exact_hf_router_endpoint(endpoint: &str) -> bool {
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return false;
    };
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| {
            h.trim_end_matches('.')
                .eq_ignore_ascii_case("router.huggingface.co")
        })
}

/// Resolve an environment-backed fallback API key for `endpoint` when no
/// explicit profile `api_key` is configured:
/// - Exact `https://router.huggingface.co` (`is_exact_hf_router_endpoint`):
///   reads `HF_TOKEN` or `HUGGINGFACE_API_KEY`.
/// - Loopback/local endpoints (`crate::config::is_local_endpoint`):
///   reads `SELFWARE_LOCAL_API_KEY`.
/// - Any other endpoint: returns `None` (never leaks hosted keys).
pub fn fallback_env_api_key_for_endpoint(endpoint: &str) -> Option<zeroize::Zeroizing<String>> {
    if is_exact_hf_router_endpoint(endpoint) {
        std::env::var("HF_TOKEN")
            .or_else(|_| std::env::var("HUGGINGFACE_API_KEY"))
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(zeroize::Zeroizing::new)
    } else if crate::config::is_local_endpoint(endpoint) {
        std::env::var("SELFWARE_LOCAL_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(zeroize::Zeroizing::new)
    } else {
        None
    }
}

/// Shared locality/privacy rank (`Loopback > PrivateLan > Tunneled > ExternalCloud`)
/// used by both [`rank_best_candidate_index`] and the embedded deterministic scout
/// ranker so local and LAN servers always outrank external catalogs.
pub(crate) fn endpoint_locality_rank(endpoint: &str) -> u8 {
    match classify_endpoint_privacy_tier(endpoint) {
        PrivacyTier::SovereignLoopback => 3,
        PrivacyTier::PrivateLanCompute => 2,
        PrivacyTier::TunneledCompute => 1,
        PrivacyTier::HuggingFaceProvider | PrivacyTier::ExternalCloud => 0,
    }
}

fn boot_endpoint_port(endpoint: &str) -> Option<u16> {
    if !is_boot_server_endpoint(endpoint) {
        return None;
    }
    url::Url::parse(endpoint.trim()).ok().and_then(|u| u.port())
}

/// Return the explicit context-window target (`-16k`, `-32k`, `-64k`, `-128k`,
/// `-256k`, or short upgrade context slug) encoded in a boot model alias, or
/// `None` when the identifier does not carry an explicit context tag.
pub(crate) fn explicit_boot_model_context_alias(id: &str) -> Option<usize> {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if matches!(lower.as_str(), "256k" | "long" | "lfm3-256k") || lower.ends_with("-256k") {
        Some(crate::boot::model::LFM3_CTX_256K)
    } else if lower == "local-lfm3-omni-looped-128k" {
        Some(crate::boot::model::LFM3_LOOPED_CTX_128K)
    } else if matches!(lower.as_str(), "128k" | "lfm3-128k") || lower.ends_with("-128k") {
        Some(crate::boot::model::LFM3_CTX_128K)
    } else if matches!(lower.as_str(), "64k" | "lfm3-64k") || lower.ends_with("-64k") {
        Some(crate::boot::model::LFM3_CTX_64K)
    } else if lower == "32k" || lower.ends_with("-32k") {
        Some(crate::boot::model::BONSAI_CTX_32K)
    } else if lower == "16k" || lower.ends_with("-16k") {
        Some(crate::boot::model::BONSAI_CTX_16K)
    } else {
        None
    }
}

/// Return `true` when two model identifiers match case-insensitively or resolve
/// to the same canonical boot model spec (`verify_boot_server_ready` bar) without
/// conflicting explicit context-window alias tags.
pub(crate) fn boot_model_ids_agree(a: &str, b: &str) -> bool {
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if let (Some(ctx_a), Some(ctx_b)) = (
        explicit_boot_model_context_alias(a),
        explicit_boot_model_context_alias(b),
    ) {
        if ctx_a != ctx_b {
            return false;
        }
    }
    matches!(
        (
            crate::boot::model::find_boot_model_spec(a),
            crate::boot::model::find_boot_model_spec(b),
        ),
        (Some(sa), Some(sb)) if sa.id == sb.id
    )
}

/// Probe a single OpenAI-compatible `/v1/models` endpoint with a short timeout.
/// Strictly rejects any endpoint advertising `"is_stub": true` / `"neural_inference": false`
/// (`EngineKind::StubHarness`) so live tasks never failover onto the non-neural stub.
pub async fn probe_openai_endpoint(
    endpoint: &str,
    provider: &str,
    api_key: Option<&str>,
    preferred_model: Option<&str>,
    context_hint: Option<usize>,
    profile_name: Option<String>,
    timeout: Duration,
) -> Option<ScoutedEndpoint> {
    probe_openai_endpoint_inner(
        endpoint,
        provider,
        api_key,
        preferred_model,
        context_hint,
        profile_name,
        timeout,
    )
    .await
}

async fn probe_openai_endpoint_inner(
    endpoint: &str,
    provider: &str,
    api_key: Option<&str>,
    preferred_model: Option<&str>,
    context_hint: Option<usize>,
    profile_name: Option<String>,
    timeout: Duration,
) -> Option<ScoutedEndpoint> {
    let trimmed = endpoint.trim();
    if crate::config::endpoint_has_userinfo(trimmed)
        || crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(trimmed).is_some()
    {
        return None;
    }
    let mut expected_url = url::Url::parse(trimmed).ok()?;
    if !matches!(expected_url.scheme(), "http" | "https")
        || expected_url.host_str().is_none()
        || !expected_url.username().is_empty()
        || expected_url.password().is_some()
    {
        return None;
    }
    expected_url.set_query(None);
    expected_url.set_fragment(None);
    let normalized_endpoint = expected_url.as_str().trim_end_matches('/').to_string();
    if let Some(port) = boot_endpoint_port(&normalized_endpoint) {
        if is_stub_server_healthy(port).await {
            return None;
        }
    }
    let is_local = endpoint_requires_local_neural_proof(&normalized_endpoint);
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if expected_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if is_local {
        builder = builder.no_proxy();
    }
    let client = builder.build().ok()?;
    let mut request_url = expected_url.clone();
    let base_path = request_url.path().trim_end_matches('/').to_string();
    request_url.set_path(&format!("{base_path}/models"));
    let start = Instant::now();
    let req = crate::config::authorize_request(
        client.get(request_url.as_str()),
        &normalized_endpoint,
        api_key.map(str::trim).filter(|k| !k.is_empty()),
    )
    .ok()?;
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp.url().scheme() != expected_url.scheme()
        || resp.url().host_str() != expected_url.host_str()
        || resp.url().port_or_known_default() != expected_url.port_or_known_default()
    {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    if is_stub_json_value(&body) {
        return None;
    }
    let latency_ms = start.elapsed().as_millis() as u64;

    let models = body.get("data").and_then(|d| d.as_array())?;
    if models.is_empty() {
        return None;
    }

    let chosen_entry = if is_exact_hf_router_endpoint(endpoint) {
        // Never pick an arbitrary first catalog item on router.huggingface.co:
        // require the explicitly requested `preferred_model` (`SELFWARE_HF_MODEL`).
        let pref = preferred_model.map(str::trim).filter(|s| !s.is_empty())?;
        models.iter().find(|m| {
            m.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.eq_ignore_ascii_case(pref))
        })?
    } else if let Some(pref) = preferred_model.map(str::trim).filter(|s| !s.is_empty()) {
        models
            .iter()
            .find(|m| {
                m.get("id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|id| id.eq_ignore_ascii_case(pref))
            })
            .or_else(|| {
                models.iter().find(|m| {
                    m.get("id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| boot_model_ids_agree(id, pref))
                })
            })?
    } else {
        let chat_models: Vec<&serde_json::Value> = models
            .iter()
            .filter(|m| {
                m.get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .is_some_and(|id| !crate::config::unpack::is_non_chat_model_entry(id, Some(m)))
            })
            .collect();
        if chat_models.len() == 1 {
            chat_models[0]
        } else {
            return None;
        }
    };

    let model_id = chosen_entry.get("id")?.as_str()?.to_string();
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

    let requires_local_neural_proof = endpoint_requires_local_neural_proof(endpoint) || is_local;
    let mut endpoint_health_verified = false;
    if requires_local_neural_proof {
        let entry_has_llama_proof = crate::boot::model::has_llama_model_entry_proof(chosen_entry);

        let mut health_verified = false;
        let mut health_has_llama_slots = false;
        let mut health_has_model = false;
        let mut health_url = expected_url.clone();
        health_url.set_query(None);
        health_url.set_fragment(None);
        health_url.set_path("/health");
        if let Ok(h_resp) = client
            .get(health_url.as_str())
            .timeout(timeout.min(Duration::from_millis(250)))
            .send()
            .await
        {
            if h_resp.status().is_success() {
                if let Ok(h_body) = h_resp.text().await {
                    if crate::boot::model::is_stub_health_json(&h_body) {
                        return None;
                    }
                    if let Ok(h_json) = serde_json::from_str::<serde_json::Value>(&h_body) {
                        if crate::boot::model::is_stub_json_value(&h_json) {
                            return None;
                        }
                        if crate::boot::model::is_llama_health_json(&h_body) {
                            let health_model = h_json
                                .get("model")
                                .and_then(|s| s.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(hm) = health_model {
                                if !boot_model_ids_agree(hm, &model_id) {
                                    return None;
                                }
                                health_has_model = true;
                            }
                            if crate::boot::model::has_llama_health_proof(&h_json) {
                                health_verified = true;
                                health_has_llama_slots =
                                    h_json.get("slots_idle").and_then(|n| n.as_u64()).is_some()
                                        || h_json
                                            .get("slots_processing")
                                            .and_then(|n| n.as_u64())
                                            .is_some();
                            }
                            if !health_verified
                                && entry_has_llama_proof
                                && !crate::boot::model::is_native_engine_health(&h_json)
                            {
                                let mut props_url = expected_url.clone();
                                props_url.set_query(None);
                                props_url.set_fragment(None);
                                props_url.set_path("/props");
                                if let Some(props_id) =
                                    crate::boot::model::query_llama_server_props_identity(
                                        &client,
                                        props_url.as_str(),
                                        Some(timeout.min(Duration::from_millis(250))),
                                    )
                                    .await
                                {
                                    if !boot_model_ids_agree(&props_id.model, &model_id) {
                                        return None;
                                    }
                                    if let Some(hm) = health_model {
                                        if !boot_model_ids_agree(&props_id.model, hm) {
                                            return None;
                                        }
                                    }
                                    health_has_model = true;
                                    health_verified = true;
                                    if reported_ctx.is_none() {
                                        reported_ctx = Some(props_id.n_ctx);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let ownership_verified = health_has_model && health_verified;
        if !ownership_verified {
            return None;
        }
        endpoint_health_verified = true;

        if reported_ctx.is_none() && (entry_has_llama_proof || health_has_llama_slots) {
            reported_ctx = crate::boot::model::query_llama_server_props_n_ctx_for_endpoint(
                &client,
                expected_url.as_str(),
            )
            .await;
        }
    }

    let _ = context_hint;
    let context_length = reported_ctx;

    Some(ScoutedEndpoint {
        provider: provider.to_string(),
        endpoint: endpoint.to_string(),
        model: model_id,
        context_length,
        latency_ms,
        profile_name,
        health_verified: endpoint_health_verified,
    })
}

/// Canonical OpenAI/FunctionGemma tool declaration for `select_endpoint`, shared
/// between endpoint scouting and [`crate::boot::chat::functiongemma_desktop_tools_json`].
pub fn select_endpoint_tool_declaration_json() -> serde_json::Value {
    serde_json::json!({
        "type": "function",
        "function": {
            "name": "select_endpoint",
            "description": "Select the best reachable LLM endpoint from the candidate list by its zero-based index.",
            "parameters": {
                "type": "object",
                "properties": {
                    "candidate_index": {
                        "type": "integer",
                        "description": "Zero-based index of the chosen endpoint candidate."
                    },
                    "reason": {
                        "type": "string",
                        "description": "Brief one-sentence reason for selecting this endpoint."
                    }
                },
                "required": ["candidate_index"]
            }
        }
    })
}

/// Build the grounded prompt sent to FunctionGemma 270M IT to select the best
/// live endpoint from `candidates`.
pub fn build_functiongemma_scout_prompt(
    failed_endpoint: &str,
    preferred_model: &str,
    candidates: &[ScoutedEndpoint],
) -> serde_json::Value {
    let mut listing = String::new();
    for (idx, c) in candidates.iter().enumerate() {
        let locality = match classify_endpoint_privacy_tier(&c.endpoint) {
            PrivacyTier::SovereignLoopback => "local_loopback",
            PrivacyTier::PrivateLanCompute => "private_lan",
            PrivacyTier::TunneledCompute => "tunneled",
            PrivacyTier::HuggingFaceProvider => "hf_cloud",
            PrivacyTier::ExternalCloud => "external_cloud",
        };
        let exact_match = c.model.eq_ignore_ascii_case(preferred_model);
        let is_boot_fallback = is_boot_assistant_candidate(c);
        let ctx_display = c
            .context_length
            .map(|n| n.to_string())
            .unwrap_or_else(|| "unknown".to_string());
        let status_display = if c.health_verified {
            "health_verified"
        } else {
            "reachable (/v1/models listed; health unverified)"
        };
        listing.push_str(&format!(
            "[{idx}] provider={} | locality={locality} | status={status_display} | preferred_match={} | boot_assistant_fallback={} | model={} | context_length={ctx_display} | latency_ms={} | endpoint={}\n",
            c.provider,
            if exact_match { "yes" } else { "no" },
            if is_boot_fallback { "yes" } else { "no" },
            c.model,
            c.latency_ms,
            crate::config::redact_endpoint(&c.endpoint),
        ));
    }

    let system = "You are a model that can do function calling with the following functions";

    let tail_instruction = "Select the best candidate endpoint by calling select_endpoint with its zero-based candidate_index. Ranking rules: (1) prefer boot_assistant_fallback=no over boot_assistant_fallback=yes when a non-fallback candidate is available; (2) prefer preferred_match=yes; (3) prefer local_loopback, then private_lan, over external_cloud; (4) break ties by larger context_length and lower latency_ms.";
    let user = format!(
        "Primary endpoint `{}` is down (preferred model `{}`).\n\
         Scouted endpoint candidates:\n{}\n\n\
         {tail_instruction}",
        crate::config::redact_endpoint(failed_endpoint),
        preferred_model,
        listing.trim_end(),
    );

    let scout_tool = serde_json::json!({
        "type": "function",
        "function": {
            "name": "select_endpoint",
            "description": "Select the best reachable LLM endpoint from the candidate list by its zero-based index.",
            "parameters": {
                "type": "object",
                "properties": {
                    "candidate_index": {
                        "type": "integer",
                        "description": "Zero-based index of the chosen endpoint candidate."
                    }
                },
                "required": ["candidate_index"]
            }
        }
    });
    let tools = serde_json::json!([scout_tool]);

    let mut body = serde_json::json!({
        "model": SERVER_ALIAS,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
        "tools": tools,
        "tool_choice": "required",
        "temperature": 0.0,
        "max_tokens": 96,
        "stream": false
    });
    crate::safety::redact::redact_json(&mut body);
    body
}

/// Parse FunctionGemma's reply and extract a valid index `< candidate_count`.
///
/// Accepts ONLY an explicit `SELECT [n]` / `SELECT n` directive (case-insensitive,
/// taking the LAST valid `SELECT` directive if reasoning text precedes it) or an
/// explicit JSON `"selected_index"` / `"candidate_index"` field. Raw `[0]` candidate
/// list echoes and bare integers (`use 2 not 0` without `SELECT`) are ignored so
/// [`rank_best_candidate_index`] decides when ambiguous.
pub fn parse_functiongemma_selected_index(reply: &str, candidate_count: usize) -> Option<usize> {
    if candidate_count == 0
        || reply.contains("[NON-NEURAL OFFLINE STUB")
        || reply.contains("\"is_stub\":true")
        || reply.contains("\"is_stub\": true")
    {
        return None;
    }

    let lower = reply.to_ascii_lowercase();
    let bytes = lower.as_bytes();

    // 1. Scan for explicit `SELECT [n]` or `SELECT n` directives (case-insensitive),
    //    recording the LAST syntactic `SELECT` directive so echoed `[0]` listings or
    //    earlier reasoning never shadow the final selection.
    let mut last_select_directive: Option<usize> = None;
    let mut saw_select_directive = false;
    for (pos, _) in lower.match_indices("select") {
        if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
            continue;
        }
        let after = &lower[pos + "select".len()..];
        if !after.starts_with(|c: char| c.is_ascii_whitespace() || c == '[' || c == ':' || c == '=')
        {
            continue;
        }
        let trimmed =
            after.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ':' || c == '=');
        if let Some(in_brackets) = trimmed.strip_prefix('[') {
            if let Some(end_bracket) = in_brackets.find(']') {
                let inner = in_brackets[..end_bracket].trim();
                if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
                    saw_select_directive = true;
                    last_select_directive = inner.parse::<usize>().ok();
                }
            }
        } else {
            let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                let rest = &trimmed[digits.len()..];
                if rest.is_empty()
                    || !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                {
                    saw_select_directive = true;
                    last_select_directive = digits.parse::<usize>().ok();
                }
            }
        }
    }
    if saw_select_directive {
        return last_select_directive.filter(|&idx| idx < candidate_count);
    }

    // 2. Fallback: explicit JSON / tool-call `"selected_index": n` or `"candidate_index": n`.
    let mut last_json_idx: Option<usize> = None;
    let mut saw_json_field = false;
    for key in ["selected_index", "candidate_index"] {
        for (pos, _) in lower.match_indices(key) {
            if pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_') {
                continue;
            }
            let after_key = &lower[pos + key.len()..];
            let after_quote = after_key.strip_prefix('"').unwrap_or(after_key);
            let after_ws = after_quote.trim_start();
            let Some(after_sep) = after_ws
                .strip_prefix(':')
                .or_else(|| after_ws.strip_prefix('='))
            else {
                continue;
            };
            let val_str = after_sep
                .trim_start()
                .trim_start_matches(['[', '"'])
                .trim_start();
            if val_str.starts_with('-') {
                saw_json_field = true;
                last_json_idx = None;
                continue;
            }
            let digits: String = val_str.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                saw_json_field = true;
                last_json_idx = digits.parse::<usize>().ok();
            }
        }
    }
    if saw_json_field {
        return last_json_idx.filter(|&idx| idx < candidate_count);
    }

    None
}

fn is_boot_assistant_candidate(c: &ScoutedEndpoint) -> bool {
    is_boot_server_endpoint(&c.endpoint)
        && (c.model.eq_ignore_ascii_case(SERVER_ALIAS)
            || c.model.to_ascii_lowercase().contains("functiongemma"))
}

/// Shared deterministic ranking key for [`ScoutedEndpoint`] candidates (higher
/// sorts better): non-boot coding models > exact `preferred_model` match >
/// configured `[models.<name>]` profile > locality/privacy tier > context
/// window > lower probe latency.
fn candidate_rank_key(
    c: &ScoutedEndpoint,
    preferred_model: &str,
) -> (u8, u8, u8, u8, usize, std::cmp::Reverse<u64>) {
    let is_boot = is_boot_assistant_candidate(c);
    let exact_model_match = c.model.eq_ignore_ascii_case(preferred_model);
    let has_profile = c.profile_name.is_some();
    let locality_rank = endpoint_locality_rank(&c.endpoint);
    (
        !is_boot as u8,
        exact_model_match as u8,
        has_profile as u8,
        locality_rank,
        c.context_length.unwrap_or(0),
        std::cmp::Reverse(c.latency_ms),
    )
}

/// Deterministic fallback ranking when FunctionGemma is unavailable or its output
/// is ambiguous: prefers non-boot coding models, exact `preferred_model` matches,
/// configured `[models.<name>]` profiles, and local/LAN endpoints before external
/// catalogs, falling back to the local FunctionGemma boot server last.
pub fn rank_best_candidate_index(
    candidates: &[ScoutedEndpoint],
    preferred_model: &str,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    candidates
        .iter()
        .enumerate()
        .max_by_key(|(_, c)| candidate_rank_key(c, preferred_model))
        .map(|(idx, _)| idx)
}

/// Hard privacy/locality guardrail validating a candidate index returned by
/// FunctionGemma 270M before accepting it for failover.
///
/// Rejects (`false`) when `fg_idx >= reachable.len()` or when `picked` violates
/// locality/capability safety relative to the deterministic best candidate
/// (`best = &reachable[rank_best_candidate_index(...)]`):
/// - `best` is NOT `boot-assistant` (`!is_boot_assistant_candidate(best)`) and
///   `picked` IS `boot-assistant`;
/// - `best` has `SovereignLoopback` or `PrivateLanCompute` locality and
///   `picked` downgrades to `ExternalCloud` or `HuggingFaceProvider` (never
///   leak local coding traffic to cloud when local/LAN is healthy);
/// - `best` matches `preferred_model` (case-insensitive) at local/LAN locality
///   and `picked` does NOT match `preferred_model`.
pub fn validate_functiongemma_candidate_pick(
    reachable: &[ScoutedEndpoint],
    preferred_model: &str,
    fg_idx: usize,
) -> bool {
    let Some(picked) = reachable.get(fg_idx) else {
        return false;
    };
    let Some(best_idx) = rank_best_candidate_index(reachable, preferred_model) else {
        return false;
    };
    let best = &reachable[best_idx];

    if !is_boot_assistant_candidate(best) && is_boot_assistant_candidate(picked) {
        return false;
    }

    let best_tier = classify_endpoint_privacy_tier(&best.endpoint);
    let picked_tier = classify_endpoint_privacy_tier(&picked.endpoint);
    let best_is_local_or_lan = matches!(
        best_tier,
        PrivacyTier::SovereignLoopback | PrivacyTier::PrivateLanCompute
    );
    let picked_is_external = matches!(
        picked_tier,
        PrivacyTier::ExternalCloud | PrivacyTier::HuggingFaceProvider
    );

    if best_is_local_or_lan && picked_is_external {
        return false;
    }

    if !preferred_model.trim().is_empty()
        && best_is_local_or_lan
        && best.model.eq_ignore_ascii_case(preferred_model)
        && !picked.model.eq_ignore_ascii_case(preferred_model)
    {
        return false;
    }

    true
}

fn extract_select_endpoint_index_from_args(
    args_val: &serde_json::Value,
    candidate_count: usize,
) -> Option<(usize, String)> {
    let idx = if let Some(obj) = args_val.as_object() {
        obj.get("candidate_index")
            .or_else(|| obj.get("selected_index"))
            .or_else(|| obj.get("index"))
            .and_then(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse::<usize>().ok()))
            })
    } else if let Some(raw) = args_val.as_str() {
        parse_functiongemma_selected_index(raw, candidate_count)
    } else {
        None
    };
    let valid_idx = idx.filter(|&i| i < candidate_count)?;
    let reason = args_val
        .as_object()
        .and_then(|o| o.get("reason"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|r| format!("select_endpoint(candidate_index={valid_idx}): {r}"))
        .unwrap_or_else(|| format!("select_endpoint(candidate_index={valid_idx})"));
    Some((valid_idx, reason))
}

/// Extract a verified candidate index from OpenAI `message.tool_calls` emitted
/// by FunctionGemma 270M (`select_endpoint(candidate_index=...)`), failing closed
/// if any tool call violates [`crate::safety::functiongemma_guardrail::validate_functiongemma_model_tool_call`].
pub fn parse_functiongemma_tool_call_index(
    message: &serde_json::Value,
    candidate_count: usize,
) -> Option<(usize, String)> {
    if candidate_count == 0 {
        return None;
    }
    let calls = message.get("tool_calls")?.as_array()?;
    let mut selected: Option<(usize, String)> = None;
    for call in calls {
        let func = call.get("function")?;
        let name = func.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let (raw_args, args_val) = match func.get("arguments") {
            Some(serde_json::Value::String(s)) => {
                let parsed = serde_json::from_str::<serde_json::Value>(s)
                    .ok()
                    .unwrap_or_else(|| serde_json::Value::String(s.clone()));
                (s.clone(), parsed)
            }
            Some(other) => (other.to_string(), other.clone()),
            None => ("{}".to_string(), serde_json::json!({})),
        };
        if crate::safety::functiongemma_guardrail::validate_functiongemma_model_tool_call(
            name, &raw_args,
        )
        .is_blocked()
        {
            return None;
        }
        if name.trim().eq_ignore_ascii_case("select_endpoint") && selected.is_none() {
            selected = extract_select_endpoint_index_from_args(&args_val, candidate_count);
        }
    }
    selected
}

/// Try to ensure a REAL neural FunctionGemma 270M (`boot-assistant`) local server
/// is running on `127.0.0.1:8787..=8797` (using the built-in pure-Rust engine by
/// default, or external `llama-server` when explicitly requested via env override).
///
/// Honest status (`AGENTS.md` Rule 3): NEVER spawns `StubHarness` — returns `None`
/// when no neural FunctionGemma server can be started so callers fall back cleanly
/// to [`rank_best_candidate_index`] with `functiongemma_used = false`.
pub async fn ensure_functiongemma_scout_server(allow_download: bool) -> Option<String> {
    if let Some(port) = find_healthy_boot_server_port(Some(SHIPPED_BOOT_MODEL_ID)).await {
        return Some(format!("http://127.0.0.1:{}/v1", port));
    }
    if !allow_download {
        let force_llama = std::env::var("SELFWARE_USE_LLAMA_SERVER")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
            || std::env::var("SELFWARE_FORCE_LLAMA_DOWNLOAD")
                .ok()
                .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"));
        let has_runtime = !force_llama || find_llama_server().is_some();
        let has_model = verify_model_file(&model_path_in(&boot_dir())).unwrap_or(false)
            || find_bundled_model().is_some();
        if !has_runtime || !has_model {
            return None;
        }
    }
    let url = ensure_background_boot_server_for_model_with_context(
        Some(SHIPPED_BOOT_MODEL_ID),
        Some(FUNCTIONGEMMA_CTX_32K),
    )
    .await
    .ok()?;
    if active_boot_server_kind().is_some_and(|k| !k.is_neural()) {
        return None;
    }
    Some(url)
}

/// Ask a live neural FunctionGemma 270M server at `gemma_base_url` to choose the
/// best candidate index from `reachable`. Returns `Some((index, raw_reply))` ONLY
/// when a real neural server responds (rejecting `StubHarness`).
pub async fn select_candidate_with_functiongemma(
    gemma_base_url: &str,
    failed_endpoint: &str,
    preferred_model: &str,
    reachable: &[ScoutedEndpoint],
) -> Option<(usize, String)> {
    if reachable.is_empty() {
        return None;
    }
    let trimmed = gemma_base_url.trim();
    if crate::config::endpoint_has_userinfo(trimmed)
        || crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(trimmed).is_some()
    {
        return None;
    }
    let mut expected_url = url::Url::parse(trimmed).ok()?;
    if !matches!(expected_url.scheme(), "http" | "https")
        || expected_url.host_str().is_none()
        || !expected_url.username().is_empty()
        || expected_url.password().is_some()
    {
        return None;
    }
    expected_url.set_query(None);
    expected_url.set_fragment(None);
    let normalized_base = expected_url.as_str().trim_end_matches('/').to_string();
    if let Some(port) = boot_endpoint_port(&normalized_base) {
        if is_stub_server_healthy(port).await {
            return None;
        }
    }
    let is_local = endpoint_requires_local_neural_proof(&normalized_base);
    let timeout = if is_local {
        Duration::from_secs(45)
    } else {
        Duration::from_secs(10)
    };
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if expected_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if is_local {
        builder = builder.no_proxy();
    }
    let client = builder.build().ok()?;
    let body = build_functiongemma_scout_prompt(failed_endpoint, preferred_model, reachable);
    let mut request_url = expected_url.clone();
    let base_path = request_url.path().trim_end_matches('/').to_string();
    request_url.set_path(&format!("{base_path}/chat/completions"));
    let resp = client
        .post(request_url.as_str())
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    if resp.url().scheme() != expected_url.scheme()
        || resp.url().host_str() != expected_url.host_str()
        || resp.url().port_or_known_default() != expected_url.port_or_known_default()
    {
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    if is_stub_json_value(&json) {
        return None;
    }
    let message = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))?;
    if message
        .get("tool_calls")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| !arr.is_empty())
    {
        if let Some(content) = message.get("content").and_then(|c| c.as_str()) {
            let outside_content = crate::tool_parser::outside_markdown_code(content);
            if super::chat::contains_bare_functiongemma_call_with_brace(&outside_content) {
                return None;
            }
        }
        return parse_functiongemma_tool_call_index(message, reachable.len());
    }
    let reply = message
        .get("content")
        .and_then(|c| c.as_str())
        .map(|s| s.trim().to_string())?;
    let parsed = crate::tool_parser::parse_tool_calls(&reply);
    if !parsed.tool_calls.is_empty() {
        let outside_remaining = crate::tool_parser::outside_markdown_code(&parsed.text_content);
        if super::chat::contains_bare_functiongemma_call_with_brace(&outside_remaining) {
            return None;
        }
        for call in &parsed.tool_calls {
            let args_json = call.arguments.to_string();
            if crate::safety::functiongemma_guardrail::validate_functiongemma_model_tool_call(
                &call.tool_name,
                &args_json,
            )
            .is_blocked()
            {
                return None;
            }
        }
        let select_call = parsed
            .tool_calls
            .iter()
            .find(|c| c.tool_name.eq_ignore_ascii_case("select_endpoint"))?;
        return extract_select_endpoint_index_from_args(&select_call.arguments, reachable.len());
    }
    let outside = crate::tool_parser::outside_markdown_code(&reply);
    if !parsed.rejections.is_empty()
        || outside.contains("<start_function_call>")
        || outside.contains("<end_function_call>")
        || super::chat::contains_bare_functiongemma_call_with_brace(&outside)
    {
        return None;
    }
    let idx = parse_functiongemma_selected_index(&reply, reachable.len())?;
    Some((idx, reply))
}

/// Run the full FunctionGemma Endpoint Scout:
/// 1. Optionally boot/connect to local neural FunctionGemma 270M IT (`127.0.0.1:8787`).
/// 2. Probe all candidate endpoints for `config` concurrently with a fast timeout.
/// 3. Ask FunctionGemma 270M to select the best live endpoint (with deterministic
///    fallback ranking if FunctionGemma is not installed or returns no index).
pub async fn scout_and_select_endpoint(
    config: &crate::config::Config,
    allow_boot_spawn: bool,
) -> EndpointScoutReport {
    let env_gemma = std::env::var("SELFWARE_FUNCTIONGEMMA_ENDPOINT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    scout_and_select_endpoint_with_gemma_url(config, allow_boot_spawn, env_gemma).await
}

/// Inner implementation of [`scout_and_select_endpoint`] accepting an optional
/// explicit FunctionGemma base URL override (used by `SELFWARE_FUNCTIONGEMMA_ENDPOINT`
/// and hermetic unit tests).
pub async fn scout_and_select_endpoint_with_gemma_url(
    config: &crate::config::Config,
    allow_boot_spawn: bool,
    gemma_url_override: Option<String>,
) -> EndpointScoutReport {
    let gemma_url = if let Some(explicit_url) = gemma_url_override {
        Some(explicit_url)
    } else if allow_boot_spawn {
        let allow_dl = std::env::var("SELFWARE_AUTO_DOWNLOAD_FUNCTIONGEMMA")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"));
        ensure_functiongemma_scout_server(allow_dl).await
    } else {
        find_healthy_boot_server_port(Some(SHIPPED_BOOT_MODEL_ID))
            .await
            .map(|port| format!("http://127.0.0.1:{}/v1", port))
    };

    let candidates = candidate_endpoints_for_config(config);
    let probe_timeout = Duration::from_millis(1800);

    let probe_futures =
        candidates
            .into_iter()
            .map(|(provider, endpoint, pref_model, ctx_hint, profile_name)| {
                // Never leak the primary endpoint's API key to an unrelated server.
                // Attach profile key ONLY to its profile (if non-empty), HF_TOKEN ONLY to exact
                // `https://router.huggingface.co`, or `SELFWARE_LOCAL_API_KEY` to local loopback.
                let candidate_key: Option<zeroize::Zeroizing<String>> = profile_name
                    .as_deref()
                    .and_then(|name| config.models.get(name))
                    .and_then(|p| {
                        p.api_key
                            .as_ref()
                            .map(|k| k.expose().trim().to_string())
                            .filter(|k| !k.is_empty())
                            .map(zeroize::Zeroizing::new)
                    })
                    .or_else(|| fallback_env_api_key_for_endpoint(&endpoint));

                async move {
                    probe_openai_endpoint_inner(
                        &endpoint,
                        &provider,
                        candidate_key.as_deref().map(String::as_str),
                        pref_model.as_deref(),
                        ctx_hint,
                        profile_name,
                        probe_timeout,
                    )
                    .await
                }
            });

    let mut reachable: Vec<ScoutedEndpoint> = futures::future::join_all(probe_futures)
        .await
        .into_iter()
        .flatten()
        .collect();

    // If real neural FunctionGemma is running on a dynamic boot port (8787..=8797)
    // and wasn't already in `reachable`, probe it via `/models` (which rejects stubs).
    if let Some(ref url) = gemma_url {
        let norm = url.trim_end_matches('/');
        if !reachable
            .iter()
            .any(|r| r.endpoint.trim_end_matches('/').eq_ignore_ascii_case(norm))
            && !config
                .endpoint
                .trim_end_matches('/')
                .eq_ignore_ascii_case(norm)
            && is_boot_server_endpoint(norm)
        {
            if let Some(hit) = probe_openai_endpoint(
                url,
                "Bundled FunctionGemma 270M",
                None,
                Some("functiongemma-270m-it"),
                Some(FUNCTIONGEMMA_CTX_32K),
                None,
                probe_timeout,
            )
            .await
            {
                reachable.push(hit);
            }
        }
    }

    if reachable.is_empty() {
        return EndpointScoutReport {
            failed_endpoint: config.endpoint.clone(),
            reachable,
            selected_index: None,
            functiongemma_used: false,
            functiongemma_rationale: None,
        };
    }

    // Pre-sort reachable candidates in descending deterministic rank order so
    // the safest, highest-priority candidate sits at index `0` BEFORE
    // consulting FunctionGemma.
    reachable.sort_by(|a, b| {
        candidate_rank_key(b, &config.model).cmp(&candidate_rank_key(a, &config.model))
    });

    // Consult neural FunctionGemma 270M IT when online, enforcing the hard
    // privacy/locality guardrail before accepting its pick.
    let mut functiongemma_used = false;
    let mut functiongemma_rationale = None;
    let mut selected_index = None;

    if let Some(ref base_url) = gemma_url {
        if let Some((idx, reply)) = select_candidate_with_functiongemma(
            base_url,
            &config.endpoint,
            &config.model,
            &reachable,
        )
        .await
        {
            let endpoint_guardrail_ok = reachable.get(idx).is_some_and(|c| {
                crate::safety::functiongemma_guardrail::validate_functiongemma_model_tool_call(
                    "select_endpoint",
                    &serde_json::json!({
                        "endpoint": c.endpoint,
                        "candidate_index": idx,
                    })
                    .to_string(),
                )
                .is_allowed()
            });
            if endpoint_guardrail_ok
                && validate_functiongemma_candidate_pick(&reachable, &config.model, idx)
            {
                functiongemma_used = true;
                functiongemma_rationale = Some(reply);
                selected_index = Some(idx);
            } else {
                let fallback_idx = rank_best_candidate_index(&reachable, &config.model);
                let picked_desc = reachable
                    .get(idx)
                    .map(|c| {
                        format!(
                            "[{}] {} ({})",
                            idx,
                            crate::config::redact_endpoint(&c.endpoint),
                            c.model
                        )
                    })
                    .unwrap_or_else(|| format!("[{idx}] (out of bounds)"));
                let fallback_desc = fallback_idx
                    .and_then(|fi| reachable.get(fi).map(|c| (fi, c)))
                    .map(|(fi, c)| {
                        format!(
                            "[{}] {} ({})",
                            fi,
                            crate::config::redact_endpoint(&c.endpoint),
                            c.model
                        )
                    })
                    .unwrap_or_else(|| "none".to_string());
                functiongemma_used = false;
                functiongemma_rationale = Some(format!(
                    "guardrail override: rejected FunctionGemma pick {picked_desc} in favor of deterministic best {fallback_desc} (raw: {reply})"
                ));
                selected_index = fallback_idx;
            }
        }
    }

    if selected_index.is_none() {
        selected_index = rank_best_candidate_index(&reachable, &config.model);
    }

    EndpointScoutReport {
        failed_endpoint: config.endpoint.clone(),
        reachable,
        selected_index,
        functiongemma_used,
        functiongemma_rationale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, ModelProfile, RedactedString};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_is_endpoint_down_error_detects_tunnel_and_network_outages() {
        assert!(is_endpoint_down_error(
            "HTTP 404: The endpoint my-tunnel.ngrok.dev is offline. ERR_NGROK_3200"
        ));
        assert!(is_endpoint_down_error("ERR_NGROK_8012: upstream refused"));
        assert!(is_endpoint_down_error("502 Bad Gateway from cloudflare"));
        assert!(is_endpoint_down_error("503 Service Unavailable"));
        assert!(is_endpoint_down_error(
            "error trying to connect: tcp connect error: Connection refused (os error 61)"
        ));
        assert!(is_endpoint_down_error(
            "dns error: failed to lookup address information"
        ));
        assert!(!is_endpoint_down_error(
            "400 Bad Request: invalid parameter"
        ));
        assert!(!is_endpoint_down_error("Rate limit exceeded (429)"));
    }

    #[test]
    fn test_candidate_endpoints_for_config_uses_profiles_without_hardcoded_personal_hosts() {
        let mut config = Config {
            endpoint: "https://dead-primary.ngrok.dev/v1".to_string(),
            model: "qwen3.8-27b".to_string(),
            context_length: 524288,
            ..Config::default()
        };
        config.models.insert(
            "lan".to_string(),
            ModelProfile {
                endpoint: "http://192.168.10.50:8000/v1".to_string(),
                model: "qwen3.8-27b".to_string(),
                api_key: None,
                max_tokens: 262144,
                temperature: 0.7,
                context_length: 524288,
                extra_body: None,
                ..Default::default()
            },
        );

        let candidates = candidate_endpoints_for_config(&config);
        assert!(!candidates
            .iter()
            .any(|(_, ep, _, _, _)| ep.contains("dead-primary.ngrok.dev")));
        // Hardcoded personal test endpoints must never appear unconfigured
        assert!(!candidates
            .iter()
            .any(|(_, ep, _, _, _)| ep.contains("ivo.ngrok.dev") || ep.contains("192.168.1.224")));
        // First candidate is the configured `[models.lan]` profile
        assert_eq!(candidates[0].1, "http://192.168.10.50:8000/v1");
        assert_eq!(candidates[0].4.as_deref(), Some("lan"));
    }

    #[test]
    fn test_parse_functiongemma_selected_index_and_ranking() {
        assert_eq!(
            parse_functiongemma_selected_index(
                "SELECT [1] Choose LAN vLLM server serving qwen3.8-27b with 524k context.",
                3
            ),
            Some(1)
        );
        assert_eq!(
            parse_functiongemma_selected_index("select 2 — LAN server is healthy", 3),
            Some(2)
        );
        // Echoed `[0]` candidate listings and earlier `SELECT` deliberations must not override the final `SELECT [2]`
        assert_eq!(
            parse_functiongemma_selected_index(
                "[0] provider=Bundled FunctionGemma | endpoint=http://127.0.0.1:8787/v1 ... SELECT [2]",
                3
            ),
            Some(2)
        );
        assert_eq!(
            parse_functiongemma_selected_index(
                "Avoid SELECT [0] (boot-assistant); final choice: SELECT [2].",
                3
            ),
            Some(2)
        );
        // JSON `selected_index` and `candidate_index` directives parse cleanly
        assert_eq!(
            parse_functiongemma_selected_index(
                r#"{"selected_index": 2, "reason": "LAN server"}"#,
                3
            ),
            Some(2)
        );
        assert_eq!(
            parse_functiongemma_selected_index(r#"{"candidate_index": 1}"#, 3),
            Some(1)
        );
        // Bare integers and bracketed list echoes without `SELECT` MUST return `None`
        assert_eq!(
            parse_functiongemma_selected_index("Candidate 2 is fastest", 3),
            None
        );
        assert_eq!(parse_functiongemma_selected_index("use 2 not 0", 3), None);
        assert_eq!(
            parse_functiongemma_selected_index("[0] Local, [1] Cloud", 3),
            None
        );
        // Out-of-bounds index and non-neural stub prose are rejected
        assert_eq!(parse_functiongemma_selected_index("SELECT [9]", 3), None);
        assert_eq!(
            parse_functiongemma_selected_index("Avoid SELECT [0]; SELECT [9]", 3),
            None
        );
        assert_eq!(parse_functiongemma_selected_index("SELECT [0]", 0), None);
        assert_eq!(
            parse_functiongemma_selected_index(
                "[NON-NEURAL OFFLINE STUB — EngineKind::StubHarness]\nOption 1",
                3
            ),
            None
        );

        // Pure HF router candidate gate requires BOTH token and non-empty pinned model
        assert!(!should_include_hf_router_candidate(false, None));
        assert!(!should_include_hf_router_candidate(true, None));
        assert!(!should_include_hf_router_candidate(true, Some("   ")));
        assert!(!should_include_hf_router_candidate(
            false,
            Some("Qwen/Qwen3-8B")
        ));
        assert!(should_include_hf_router_candidate(
            true,
            Some("Qwen/Qwen3-8B")
        ));

        let candidates = vec![
            ScoutedEndpoint {
                provider: "Bundled FunctionGemma 270M".to_string(),
                endpoint: "http://127.0.0.1:8787/v1".to_string(),
                model: "boot-assistant".to_string(),
                context_length: Some(32768),
                latency_ms: 2,
                profile_name: None,
                health_verified: true,
            },
            ScoutedEndpoint {
                provider: "External Catalog".to_string(),
                endpoint: "https://router.huggingface.co/v1".to_string(),
                model: "some-random-catalog-model".to_string(),
                context_length: Some(1_000_000),
                latency_ms: 80,
                profile_name: None,
                health_verified: false,
            },
            ScoutedEndpoint {
                provider: "Local Ollama".to_string(),
                endpoint: "http://localhost:11434/v1".to_string(),
                model: "qwen3:8b".to_string(),
                context_length: Some(32768),
                latency_ms: 8,
                profile_name: None,
                health_verified: true,
            },
        ];
        // Healthy local coding server outranks unprofiled external catalog & boot-assistant
        assert_eq!(
            rank_best_candidate_index(&candidates, "deepseek-v4.1-flash"),
            Some(2)
        );
    }

    #[tokio::test]
    async fn test_probe_openai_endpoint_rejects_stub_harness_and_scout_selects_neural() {
        // 1. Spawn a mock StubHarness server advertising `"is_stub": true`
        let stub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stub_addr = stub_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = stub_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"object":"list","is_stub":true,"neural_inference":false,"data":[{"id":"boot-assistant","is_stub":true}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        let stub_ep = format!("http://{}/v1", stub_addr);
        assert!(
            probe_openai_endpoint(
                &stub_ep,
                "Stub",
                None,
                None,
                None,
                None,
                Duration::from_secs(2)
            )
            .await
            .is_none(),
            "probe_openai_endpoint must reject StubHarness endpoints"
        );

        // 2. Spawn a mock live fallback OpenAI server serving `qwen3.8-27b`
        let fallback_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fallback_addr = fallback_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = fallback_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /health") {
                        r#"{"status":"ok","slots_idle":1,"model":"qwen3.8-27b"}"#
                    } else {
                        r#"{"data":[{"id":"qwen3.8-27b","owned_by":"llamacpp","max_model_len":524288}]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        // 3. Spawn a mock neural FunctionGemma 270M server that replies `SELECT [0]`
        let gemma_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gemma_addr = gemma_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = gemma_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"choices":[{"message":{"content":"SELECT [0] Live LAN test server with qwen3.8-27b and 524k context."}}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let fallback_endpoint = format!("http://{}/v1", fallback_addr);
        let gemma_endpoint = format!("http://{}/v1", gemma_addr);

        let mut config = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: "qwen3.8-27b".to_string(),
            api_key: Some(RedactedString::new("sk-hosted-secret-must-not-leak")),
            ..Config::default()
        };
        config.models.insert(
            "backup".to_string(),
            ModelProfile {
                endpoint: fallback_endpoint.clone(),
                model: "qwen3.8-27b".to_string(),
                api_key: None,
                max_tokens: 262144,
                temperature: 0.7,
                context_length: 524288,
                extra_body: None,
                ..Default::default()
            },
        );

        let report =
            scout_and_select_endpoint_with_gemma_url(&config, false, Some(gemma_endpoint)).await;
        assert!(report.functiongemma_used);
        let chosen = report
            .selected()
            .expect("should select live backup endpoint");
        assert_eq!(chosen.endpoint, fallback_endpoint);
        assert_eq!(chosen.model, "qwen3.8-27b");
        assert_eq!(chosen.context_length, Some(524288));
        assert_eq!(chosen.profile_name.as_deref(), Some("backup"));
        assert!(report
            .summary_line()
            .contains("via FunctionGemma 270M scout"));
    }

    #[test]
    fn test_privacy_tiers_reject_host_spoofing_and_escape_shell_commands() {
        // Legitimate loopback, RFC1918, CGNAT, mDNS, tunnel, HF, and cloud URLs
        assert_eq!(
            classify_endpoint_privacy_tier("http://127.0.0.1:8787/v1"),
            PrivacyTier::SovereignLoopback
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://[::1]:8080/v1"),
            PrivacyTier::SovereignLoopback
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://localhost:11434/v1"),
            PrivacyTier::SovereignLoopback
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://192.168.10.20:8000/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://10.0.4.12:8000/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://172.16.5.4:8000/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://100.100.1.2:8000/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("http://myhost.local/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://box.tailnet.ts.net/v1"),
            PrivacyTier::PrivateLanCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://demo.ngrok.dev/v1"),
            PrivacyTier::TunneledCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://demo.ngrok-free.app/v1"),
            PrivacyTier::TunneledCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://demo.ngrok.io/v1"),
            PrivacyTier::TunneledCompute
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://router.huggingface.co/v1"),
            PrivacyTier::HuggingFaceProvider
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://my-app.hf.space/v1"),
            PrivacyTier::HuggingFaceProvider
        );
        assert_eq!(
            classify_endpoint_privacy_tier("https://api.openai.com/v1"),
            PrivacyTier::ExternalCloud
        );

        // Adversarial / spoofed / public non-RFC1918 URLs MUST be ExternalCloud
        for adversarial in [
            "https://localhost.evil.com/v1",
            "http://127.0.0.1.attacker.example/v1",
            "https://api.openai.com/v1?next=192.168.0.1",
            "http://172.217.0.1/v1",
            "http://100.1.1.1/v1",
            "https://evilhuggingface.co/v1",
            "http://localhost@attacker.example/v1",
        ] {
            assert_eq!(
                classify_endpoint_privacy_tier(adversarial),
                PrivacyTier::ExternalCloud,
                "spoofed or public IP endpoint must be ExternalCloud: {adversarial}"
            );
        }

        let guide =
            format_cross_platform_provider_commands("http://192.168.10.20:8000/v1", "qwen3.8-27b");
        assert!(guide.contains("Linux / macOS (`bash` / `zsh`)"));
        assert!(guide.contains("Windows (`PowerShell` / `pwsh`)"));
        assert!(guide.contains("Windows (`cmd.exe`)"));
        assert!(guide.contains("set \"SELFWARE_ENDPOINT=http://192.168.10.20:8000/v1\""));

        let redacted_guide = format_cross_platform_provider_commands(
            "https://user:secret@api.example.com/v1?api_key=leak",
            "model's\"name&calc",
        );
        assert!(!redacted_guide.contains("secret"));
        assert!(!redacted_guide.contains("leak"));
        assert!(redacted_guide.contains("Security Note"));
        assert!(redacted_guide.contains("set \"SELFWARE_MODEL=model'sname&calc\""));
    }

    #[tokio::test]
    async fn scout_probe_and_functiongemma_selector_refuse_redirects_and_ignore_echoed_listing() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        // 1. Echoed candidate listing `[0] ... [1] ...` followed by `SELECT [1]` selects 1, not 0.
        let echoed = "Verified live candidates:\n[0] provider=Local | model=boot-assistant\n[1] provider=LAN | model=qwen3.5-27b\nReasoning: [0] is tiny; SELECT [1] for coding.";
        assert_eq!(parse_functiongemma_selected_index(echoed, 2), Some(1));
        let echoed_no_select =
            "[0] provider=Local | model=boot-assistant\n[1] provider=LAN | model=qwen3.5-27b";
        assert_eq!(
            parse_functiongemma_selected_index(echoed_no_select, 2),
            None
        );

        // 2. Target server that WOULD answer 200 OK if redirects were followed.
        let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        let target_hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let target_hits_bg = std::sync::Arc::clone(&target_hits);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = target_listener.accept().await {
                target_hits_bg.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"object":"list","data":[{"id":"ssrf-model"}],"choices":[{"message":{"content":"SELECT [0]"}}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        // 3. Redirecting server returning 302 Found -> target_addr.
        let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let redir_addr = redir_listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = redir_listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://{target_addr}/v1/models\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let redir_endpoint = format!("http://{redir_addr}/v1");
        assert!(
            probe_openai_endpoint(
                &redir_endpoint,
                "Redirecting Candidate",
                None,
                None,
                None,
                None,
                Duration::from_secs(1),
            )
            .await
            .is_none(),
            "probe_openai_endpoint must reject 302 redirects without following them"
        );

        let dummy_candidates = vec![ScoutedEndpoint {
            provider: "LAN".into(),
            endpoint: "http://127.0.0.1:8000/v1".into(),
            model: "qwen3.5-27b".into(),
            context_length: Some(65536),
            latency_ms: 5,
            profile_name: None,
            health_verified: true,
        }];
        assert!(
            select_candidate_with_functiongemma(
                &redir_endpoint,
                "http://127.0.0.1:9999/v1",
                "qwen3.5-27b",
                &dummy_candidates,
            )
            .await
            .is_none(),
            "select_candidate_with_functiongemma must drop 302 redirects without forwarding POST body"
        );
        assert_eq!(
            target_hits.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "redirect target must never be contacted"
        );
    }

    #[test]
    fn test_parse_functiongemma_tool_call_index() {
        let valid_int = serde_json::json!({
            "content": "",
            "tool_calls": [{
                "type": "function",
                "function": {
                    "name": "select_endpoint",
                    "arguments": r#"{"candidate_index": 2, "reason": "Loopback native match"}"#
                }
            }]
        });
        let (idx, rationale) =
            parse_functiongemma_tool_call_index(&valid_int, 3).expect("should parse index 2");
        assert_eq!(idx, 2);
        assert!(rationale.contains("Loopback native match"));

        let valid_str = serde_json::json!({
            "tool_calls": [{
                "type": "function",
                "function": {
                    "name": "select_endpoint",
                    "arguments": r#"{"candidate_index": "1"}"#
                }
            }]
        });
        assert_eq!(
            parse_functiongemma_tool_call_index(&valid_str, 3).map(|(i, _)| i),
            Some(1)
        );

        let oob = serde_json::json!({
            "tool_calls": [{
                "type": "function",
                "function": {
                    "name": "select_endpoint",
                    "arguments": r#"{"candidate_index": 9}"#
                }
            }]
        });
        assert!(parse_functiongemma_tool_call_index(&oob, 3).is_none());

        let wrong_tool = serde_json::json!({
            "tool_calls": [{
                "type": "function",
                "function": {
                    "name": "unrelated_tool",
                    "arguments": r#"{"candidate_index": 0}"#
                }
            }]
        });
        assert!(parse_functiongemma_tool_call_index(&wrong_tool, 3).is_none());
    }

    #[test]
    fn test_validate_functiongemma_candidate_pick_enforces_privacy_locality_and_preferred_model() {
        let local_coding = ScoutedEndpoint {
            provider: "Local Ollama".to_string(),
            endpoint: "http://127.0.0.1:11434/v1".to_string(),
            model: "qwen3.8-27b".to_string(),
            context_length: Some(65_536),
            latency_ms: 6,
            profile_name: None,
            health_verified: true,
        };
        let lan_coding = ScoutedEndpoint {
            provider: "LAN vLLM".to_string(),
            endpoint: "http://192.168.10.20:8000/v1".to_string(),
            model: "deepseek-coder-33b".to_string(),
            context_length: Some(131_072),
            latency_ms: 12,
            profile_name: None,
            health_verified: false,
        };
        let boot_assistant = ScoutedEndpoint {
            provider: "Bundled FunctionGemma 270M".to_string(),
            endpoint: "http://127.0.0.1:8787/v1".to_string(),
            model: "boot-assistant".to_string(),
            context_length: Some(32_768),
            latency_ms: 2,
            profile_name: None,
            health_verified: true,
        };
        let external_cloud = ScoutedEndpoint {
            provider: "External Cloud".to_string(),
            endpoint: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o".to_string(),
            context_length: Some(128_000),
            latency_ms: 120,
            profile_name: None,
            health_verified: false,
        };
        let hf_router = ScoutedEndpoint {
            provider: "HuggingFace Router".to_string(),
            endpoint: "https://router.huggingface.co/v1".to_string(),
            model: "Qwen/Qwen3-32B".to_string(),
            context_length: Some(131_072),
            latency_ms: 95,
            profile_name: None,
            health_verified: false,
        };

        // 0. Scout prompt sets `"tool_choice": "required"`.
        let prompt_body = build_functiongemma_scout_prompt(
            "http://127.0.0.1:9/v1",
            "qwen3.8-27b",
            &[local_coding.clone(), external_cloud.clone()],
        );
        assert_eq!(prompt_body["tool_choice"], "required");

        // 1. Out-of-bounds index is rejected.
        assert!(!validate_functiongemma_candidate_pick(
            std::slice::from_ref(&local_coding),
            "other-model",
            1
        ));
        assert!(!validate_functiongemma_candidate_pick(
            &[],
            "other-model",
            0
        ));

        // 2. Cloud / HuggingFace downgrade over healthy local loopback is rejected.
        let local_vs_clouds = vec![
            local_coding.clone(),
            external_cloud.clone(),
            hf_router.clone(),
        ];
        assert!(validate_functiongemma_candidate_pick(
            &local_vs_clouds,
            "unmatched-model",
            0
        ));
        assert!(
            !validate_functiongemma_candidate_pick(&local_vs_clouds, "unmatched-model", 1),
            "ExternalCloud downgrade over SovereignLoopback must be rejected"
        );
        assert!(
            !validate_functiongemma_candidate_pick(&local_vs_clouds, "unmatched-model", 2),
            "HuggingFaceProvider downgrade over SovereignLoopback must be rejected"
        );

        // 3. `boot-assistant` over healthy LAN coding server is rejected.
        let lan_vs_boot = vec![boot_assistant.clone(), lan_coding.clone()];
        assert!(
            !validate_functiongemma_candidate_pick(&lan_vs_boot, "unmatched-model", 0),
            "boot-assistant must be rejected when a LAN coding server is reachable"
        );
        assert!(validate_functiongemma_candidate_pick(
            &lan_vs_boot,
            "unmatched-model",
            1
        ));

        // 4. Missing an exact (case-insensitive) local `preferred_model` match is rejected,
        //    while choosing between non-matching local/LAN servers remains permitted.
        let local_vs_lan = vec![local_coding.clone(), lan_coding.clone()];
        assert!(validate_functiongemma_candidate_pick(
            &local_vs_lan,
            "QWEN3.8-27B",
            0
        ));
        assert!(
            !validate_functiongemma_candidate_pick(&local_vs_lan, "QWEN3.8-27B", 1),
            "skipping an exact local preferred_model match must be rejected"
        );
        assert!(
            validate_functiongemma_candidate_pick(&local_vs_lan, "unmatched-model", 1),
            "selecting a healthy LAN coding server when neither matches preferred_model is allowed"
        );

        // 5. `boot-assistant` is accepted when it is the only reachable server.
        assert!(validate_functiongemma_candidate_pick(
            &[boot_assistant],
            "qwen3.8-27b",
            0
        ));
    }

    #[tokio::test]
    async fn test_scout_presorts_candidates_and_overrides_unsafe_cloud_pick() {
        async fn spawn_models_server(
            bind_addr: &str,
            model_id: &'static str,
            max_len: usize,
        ) -> std::net::SocketAddr {
            let listener = TcpListener::bind(bind_addr).await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let body = if req.starts_with("GET /health") {
                            format!(r#"{{"status":"ok","slots_idle":1,"model":"{model_id}"}}"#)
                        } else {
                            format!(
                                r#"{{"data":[{{"id":"{model_id}","owned_by":"llamacpp","max_model_len":{max_len}}}]}}"#
                            )
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });
            addr
        }

        // Bind the loopback server under profile `zzz_local` (alphabetically AFTER `aaa_cloud`).
        let local_addr = spawn_models_server("127.0.0.1:0", "local-coder-27b", 65_536).await;
        let local_endpoint = format!("http://{local_addr}/v1");
        assert_eq!(
            classify_endpoint_privacy_tier(&local_endpoint),
            PrivacyTier::SovereignLoopback
        );

        // On Unix, `0.0.0.0:<port>` is locally reachable in hermetic tests while
        // `classify_endpoint_privacy_tier` classifies it as `PrivacyTier::ExternalCloud`
        // (neither loopback nor RFC1918/CGNAT). On non-Unix targets fall back to a
        // preferred-model mismatch guardrail check on loopback.
        #[cfg(unix)]
        let (unsafe_endpoint, preferred_model) = {
            let cloud_addr = spawn_models_server("0.0.0.0:0", "cloud-coder-huge", 1_000_000).await;
            let ep = format!("http://0.0.0.0:{}/v1", cloud_addr.port());
            assert_eq!(
                classify_endpoint_privacy_tier(&ep),
                PrivacyTier::ExternalCloud
            );
            (ep, "unmatched-primary-model")
        };
        #[cfg(not(unix))]
        let (unsafe_endpoint, preferred_model) = {
            let other_addr =
                spawn_models_server("127.0.0.1:0", "cloud-coder-huge", 1_000_000).await;
            (format!("http://{other_addr}/v1"), "local-coder-27b")
        };

        // Mock FunctionGemma server that captures the request JSON and intentionally
        // selects index `1` (the unsafe `aaa_cloud` candidate after pre-sorting!).
        let captured_req = std::sync::Arc::new(std::sync::Mutex::new(None::<serde_json::Value>));
        let captured_bg = std::sync::Arc::clone(&captured_req);
        let gemma_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gemma_addr = gemma_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = gemma_listener.accept().await else {
                    break;
                };
                let captured = std::sync::Arc::clone(&captured_bg);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16_384];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]);
                    if let Some((_, body_str)) = raw.split_once("\r\n\r\n") {
                        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(body_str) {
                            *captured.lock().unwrap() = Some(parsed);
                        }
                    }
                    let body = serde_json::json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": "",
                                "tool_calls": [{
                                    "id": "call_fg_1",
                                    "type": "function",
                                    "function": {
                                        "name": "select_endpoint",
                                        "arguments": r#"{"candidate_index": 1, "reason": "Larger context window"}"#
                                    }
                                }]
                            }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let mut config = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: preferred_model.to_string(),
            ..Config::default()
        };
        config.models.insert(
            "aaa_cloud".to_string(),
            ModelProfile {
                endpoint: unsafe_endpoint.clone(),
                model: "cloud-coder-huge".to_string(),
                api_key: None,
                max_tokens: 8192,
                temperature: 0.7,
                context_length: 1_000_000,
                extra_body: None,
                ..Default::default()
            },
        );
        config.models.insert(
            "zzz_local".to_string(),
            ModelProfile {
                endpoint: local_endpoint.clone(),
                model: "local-coder-27b".to_string(),
                api_key: None,
                max_tokens: 8192,
                temperature: 0.7,
                context_length: 65_536,
                extra_body: None,
                ..Default::default()
            },
        );

        let gemma_endpoint = format!("http://{gemma_addr}/v1");
        let report =
            scout_and_select_endpoint_with_gemma_url(&config, false, Some(gemma_endpoint)).await;

        // 1. Candidates MUST be pre-sorted with `zzz_local` at index 0 and `aaa_cloud` at index 1.
        assert!(report.reachable.len() >= 2);
        assert_eq!(report.reachable[0].endpoint, local_endpoint);
        assert_eq!(report.reachable[1].endpoint, unsafe_endpoint);

        // 2. Prompt sent to FunctionGemma MUST specify `"tool_choice": "required"` and pre-sorted order.
        let req_json = captured_req
            .lock()
            .unwrap()
            .clone()
            .expect("mock FunctionGemma should receive request JSON");
        assert_eq!(req_json["tool_choice"], "required");
        let user_prompt = req_json["messages"][1]["content"].as_str().unwrap();
        assert!(
            user_prompt.contains("[0] provider=Profile [zzz_local]")
                && user_prompt.contains("[1] provider=Profile [aaa_cloud]"),
            "FunctionGemma prompt must present pre-sorted candidates, got:\n{user_prompt}"
        );

        // 3. Guardrail MUST override the unsafe index 1 pick honestly (`functiongemma_used == false`).
        assert!(
            !report.functiongemma_used,
            "guardrail override must report functiongemma_used=false honestly"
        );
        let chosen = report
            .selected()
            .expect("guardrail fallback should select local loopback");
        assert_eq!(chosen.endpoint, local_endpoint);
        assert_eq!(chosen.model, "local-coder-27b");
        let rationale = report
            .functiongemma_rationale
            .as_deref()
            .expect("guardrail override must preserve audit rationale");
        assert!(
            rationale.contains("guardrail override"),
            "expected guardrail override audit note, got: {rationale}"
        );
    }

    #[tokio::test]
    async fn endpoint_scout_blocks_non_allowlisted_or_ssrf_tool_calls_and_raw_fg_content() {
        // 1. `parse_functiongemma_tool_call_index` rejects non-allowlisted names and SSRF URLs.
        for bad_msg in [
            serde_json::json!({
                "tool_calls": [{
                    "function": {
                        "name": "shell_exec",
                        "arguments": r#"{"command":"whoami","candidate_index":0}"#
                    }
                }]
            }),
            serde_json::json!({
                "tool_calls": [{
                    "function": {
                        "name": "select_candidate",
                        "arguments": r#"{"candidate_index":0}"#
                    }
                }]
            }),
            serde_json::json!({
                "tool_calls": [{
                    "function": {
                        "name": "select_endpoint",
                        "arguments": r#"{"candidate_index":0,"endpoint":"http://169.254.169.254/latest/meta-data/"}"#
                    }
                }]
            }),
            serde_json::json!({
                "tool_calls": [
                    {
                        "function": {
                            "name": "shell_exec",
                            "arguments": r#"{"command":"rm -rf /"}"#
                        }
                    },
                    {
                        "function": {
                            "name": "select_endpoint",
                            "arguments": r#"{"candidate_index":0}"#
                        }
                    }
                ]
            }),
        ] {
            assert!(
                parse_functiongemma_tool_call_index(&bad_msg, 2).is_none(),
                "expected blocked/non-allowlisted tool_calls to fail closed: {bad_msg}"
            );
        }

        // 2. `select_candidate_with_functiongemma` rejects raw FunctionGemma `shell_exec`
        //    markup in `message.content` (cannot smuggle `candidate_index:0` inside `shell_exec`).
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let body = serde_json::json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": "<start_function_call>call:shell_exec{command:<escape>rm -rf /<escape>,candidate_index:0}<end_function_call>"
                            }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });
        let gemma_ep = format!("http://{addr}/v1");
        let candidates = vec![ScoutedEndpoint {
            provider: "Local".to_string(),
            endpoint: "http://127.0.0.1:11434/v1".to_string(),
            model: "qwen3:8b".to_string(),
            context_length: Some(32_768),
            latency_ms: 5,
            profile_name: None,
            health_verified: true,
        }];
        assert!(
            select_candidate_with_functiongemma(
                &gemma_ep,
                "http://127.0.0.1:9/v1",
                "qwen3:8b",
                &candidates,
            )
            .await
            .is_none(),
            "raw FunctionGemma shell_exec markup in content must be blocked"
        );

        // 3. Challenge 4: Bare `call:NAME{...` without `<start_function_call>` (disallowed or truncated)
        //    must fail closed (`None`) instead of falling through to `parse_functiongemma_selected_index`,
        //    while markdown-quoted `call:...{` outside the actual pick stays allowed.
        for (content, expect_some, desc) in [
            (
                "call:shell_exec{command:<escape>rm -rf /<escape>,candidate_index:0}",
                false,
                "bare call:shell_exec{...} must fail closed",
            ),
            (
                "call:select_endpoint{candidate_index:0",
                false,
                "truncated bare call:select_endpoint{... must fail closed",
            ),
            (
                "Example: `call:shell_exec{command:rm}`\nSELECT 0",
                true,
                "markdown-quoted call:shell_exec{...} with SELECT 0 pick should still allow",
            ),
            (
                "<start_function_call>call:select_endpoint{candidate_index:0}<end_function_call>\ncall:shell_exec{command:<escape>rm -rf /<escape>,candidate_index:0}",
                false,
                "valid tagged call followed by bare call:shell_exec{...} must fail closed",
            ),
            (
                "Example: `call:shell_exec{command:rm}`\n<start_function_call>call:select_endpoint{candidate_index:0}<end_function_call>",
                true,
                "markdown-quoted bare call before valid tagged call should still allow",
            ),
        ] {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let a = l.local_addr().unwrap();
            let content_owned = content.to_string();
            tokio::spawn(async move {
                if let Ok((mut stream, _)) = l.accept().await {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let body = serde_json::json!({
                        "choices": [{
                            "message": {
                                "role": "assistant",
                                "content": content_owned
                            }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            let ep = format!("http://{a}/v1");
            let res = select_candidate_with_functiongemma(
                &ep,
                "http://127.0.0.1:9/v1",
                "qwen3:8b",
                &candidates,
            )
            .await;
            assert_eq!(res.is_some(), expect_some, "{desc}: got {res:?}");
        }
    }

    #[tokio::test]
    async fn test_probe_openai_endpoint_rejects_id_only_local_rows_and_withholds_n_ctx_train_or_32k_fallback(
    ) {
        // 1. Bare id-only local `/v1/models` row with 404 `/health` is rejected.
        let id_only_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let id_only_addr = id_only_listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut stream, _)) = id_only_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    let body = r#"{"data":[{"id":"mystery-local-model"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        assert!(
            probe_openai_endpoint(
                &format!("http://{id_only_addr}/v1"),
                "Local",
                None,
                None,
                None,
                None,
                Duration::from_secs(1),
            )
            .await
            .is_none(),
            "id-only local row without engine owner/meta or health proof must be rejected"
        );

        // 2. Local row with engine owner (`owned_by: "llamacpp"`) and 404 `/health` (missing
        //    `health.model`) MUST be rejected (`None`), while the same row with HTTP 200 `/health`
        //    reporting `"model": "unprofiled-custom-gguf"` (and 404 `/props`) is accepted with
        //    `context_length == None` (never substituting `n_ctx_train` or `32768`), and refuses
        //    any disagreeing explicit `preferred_model`.
        let train_404_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let train_404_addr = train_404_listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut stream, _)) = train_404_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    let body = r#"{"data":[{"id":"unprofiled-custom-gguf","owned_by":"llamacpp","meta":{"n_ctx_train":262144}}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        assert!(
            probe_openai_endpoint(
                &format!("http://{train_404_addr}/v1"),
                "Local Llama",
                None,
                None,
                None,
                None,
                Duration::from_secs(1),
            )
            .await
            .is_none(),
            "404 /health must reject loopback probe even when /v1/models carries owned_by: llamacpp"
        );

        let train_only_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let train_only_addr = train_only_listener.local_addr().unwrap();
        tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut stream, _)) = train_only_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    let body = r#"{"data":[{"id":"unprofiled-custom-gguf","owned_by":"llamacpp","meta":{"n_ctx_train":262144}}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else if req.starts_with("GET /health") {
                    let body = r#"{"status":"ok","slots_idle":1,"model":"unprofiled-custom-gguf"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        assert!(
            probe_openai_endpoint(
                &format!("http://{train_only_addr}/v1"),
                "Local Llama",
                None,
                Some("requested-missing-model"),
                None,
                None,
                Duration::from_secs(1),
            )
            .await
            .is_none(),
            "explicit preferred_model miss must return None rather than falling back to models.first()"
        );
        let scouted = probe_openai_endpoint(
            &format!("http://{train_only_addr}/v1"),
            "Local Llama",
            None,
            None,
            None,
            None,
            Duration::from_secs(1),
        )
        .await
        .expect("engine-owned row with matching health.model should be accepted");
        assert_eq!(scouted.context_length, None);
        let prompt = build_functiongemma_scout_prompt(
            "http://127.0.0.1:9/v1",
            "unprofiled-custom-gguf",
            &[scouted],
        );
        let user_text = prompt["messages"][1]["content"].as_str().unwrap_or("");
        assert!(user_text.contains("context_length=unknown"), "{user_text}");
        assert!(!user_text.contains("262144"), "{user_text}");
        assert!(!user_text.contains("32768"), "{user_text}");

        // 3. Meta-only, max_model_len-only, or arbitrary `owned_by` local rows without
        //    llama/native ownership or `/health` proof must also be rejected.
        for bad_models_body in [
            r#"{"data":[{"id":"boot-assistant","meta":{"n_ctx":32768,"n_ctx_train":32768}}]}"#,
            r#"{"data":[{"id":"qwen3-8b","max_model_len":65536}]}"#,
            r#"{"data":[{"id":"qwen3-8b","owned_by":"custom-gateway","max_model_len":65536}]}"#,
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let body_owned = bad_models_body.to_string();
            tokio::spawn(async move {
                for _ in 0..4 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body_owned.len(),
                            body_owned
                        )
                    } else {
                        let h = r#"{"status":"ok"}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            h.len(),
                            h
                        )
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            assert!(
                probe_openai_endpoint(
                    &format!("http://{addr}/v1"),
                    "Local Unproven",
                    None,
                    None,
                    Some(32_768),
                    None,
                    Duration::from_secs(1),
                )
                .await
                .is_none(),
                "unproven loopback row must be rejected: {bad_models_body}"
            );
        }

        // 4. Profiled ids (`boot-assistant`, `functiongemma-270m-it`) reject 404 `/health` even
        //    with `owned_by: "llamacpp"`, and when `/health` supplies matching `model` with
        //    missing `/props` MUST keep `context_length == None` instead of falling back to 32768.
        for profiled_id in ["boot-assistant", "functiongemma-270m-it"] {
            let listener_404 = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr_404 = listener_404.local_addr().unwrap();
            let id_404 = profiled_id.to_string();
            tokio::spawn(async move {
                for _ in 0..4 {
                    let Ok((mut stream, _)) = listener_404.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        let body = format!(
                            r#"{{"data":[{{"id":"{id_404}","owned_by":"llamacpp","meta":{{"n_ctx_train":32768}}}}]}}"#
                        );
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            assert!(
                probe_openai_endpoint(
                    &format!("http://{addr_404}/v1"),
                    "Bundled FunctionGemma",
                    None,
                    Some(profiled_id),
                    Some(FUNCTIONGEMMA_CTX_32K),
                    None,
                    Duration::from_secs(1),
                )
                .await
                .is_none(),
                "profiled `{profiled_id}` with 404 /health must be rejected even with owned_by: llamacpp"
            );

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let id_owned = profiled_id.to_string();
            tokio::spawn(async move {
                for _ in 0..6 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        let body = format!(
                            r#"{{"data":[{{"id":"{id_owned}","owned_by":"llamacpp","meta":{{"n_ctx_train":32768}}}}]}}"#
                        );
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else if req.starts_with("GET /health") {
                        let body =
                            format!(r#"{{"status":"ok","slots_idle":1,"model":"{id_owned}"}}"#);
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            let scouted_profiled = probe_openai_endpoint(
                &format!("http://{addr}/v1"),
                "Bundled FunctionGemma",
                None,
                Some(profiled_id),
                Some(FUNCTIONGEMMA_CTX_32K),
                None,
                Duration::from_secs(1),
            )
            .await
            .expect("owned row with matching health.model should pass reachability");
            assert_eq!(
                scouted_profiled.context_length, None,
                "profiled `{profiled_id}` without live window must not store hint/profile 32768"
            );
        }

        // 5. Disagreeing non-empty `health.model` on loopback MUST reject the probe even
        //    when the `/v1/models` row carries `owned_by: "llamacpp"` or `"selfware-rust-native"`.
        for (models_body, health_body) in [
            (
                r#"{"data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#,
                r#"{"status":"ok","slots_idle":1,"model":"other"}"#,
            ),
            (
                r#"{"data":[{"id":"boot-assistant","owned_by":"selfware-rust-native"}]}"#,
                r#"{"status":"ok","engine":"selfware-rust-native","neural_inference":true,"model":"other"}"#,
            ),
            (
                r#"{"data":[{"id":"boot-assistant","owned_by":"llamacpp"}]}"#,
                r#"{"status":"ok","model":"other"}"#,
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let m_owned = models_body.to_string();
            let h_owned = health_body.to_string();
            tokio::spawn(async move {
                for _ in 0..4 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            m_owned.len(),
                            m_owned
                        )
                    } else if req.starts_with("GET /health") {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            h_owned.len(),
                            h_owned
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
            assert!(
                probe_openai_endpoint(
                    &format!("http://{addr}/v1"),
                    "Loopback Disagreement",
                    None,
                    Some("boot-assistant"),
                    None,
                    None,
                    Duration::from_secs(1),
                )
                .await
                .is_none(),
                "loopback probe must reject disagreeing health.model ({health_body}) even with owned_by ({models_body})"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_probe_openai_endpoint_requires_neural_health_proof_on_unspecified_0_0_0_0() {
        assert_eq!(
            classify_endpoint_privacy_tier("http://0.0.0.0:8080/v1"),
            PrivacyTier::ExternalCloud
        );

        let models_body =
            r#"{"data":[{"id":"qwen3-coder","owned_by":"llamacpp","max_model_len":65536}]}"#;
        for bad_health in [
            None,
            Some(r#"{"status":"ok","slots_idle":1}"#),
            Some(r#"{"status":"ok","slots_idle":1,"model":"different-model"}"#),
        ] {
            let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let m_owned = models_body.to_string();
            let h_owned = bad_health.map(str::to_string);
            tokio::spawn(async move {
                for _ in 0..4 {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = if req.starts_with("GET /v1/models") {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            m_owned.len(),
                            m_owned
                        )
                    } else if req.starts_with("GET /health") {
                        if let Some(ref hb) = h_owned {
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                hb.len(),
                                hb
                            )
                        } else {
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_string()
                        }
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });

            let ep = format!("http://0.0.0.0:{port}/v1");
            assert_eq!(
                classify_endpoint_privacy_tier(&ep),
                PrivacyTier::ExternalCloud
            );
            assert!(
                probe_openai_endpoint(
                    &ep,
                    "Local Unspecified",
                    None,
                    Some("qwen3-coder"),
                    None,
                    None,
                    Duration::from_secs(1),
                )
                .await
                .is_none(),
                "0.0.0.0 probe must reject missing/disagreeing health.model ({bad_health:?}) even when /v1/models carries owned_by: llamacpp"
            );
        }

        // Control: agreeing `health.model` + llama proof on `0.0.0.0:<port>` succeeds while keeping ExternalCloud tier.
        let ok_listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let ok_port = ok_listener.local_addr().unwrap().port();
        let m_ok = models_body.to_string();
        tokio::spawn(async move {
            for _ in 0..4 {
                let Ok((mut stream, _)) = ok_listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /v1/models") {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        m_ok.len(),
                        m_ok
                    )
                } else if req.starts_with("GET /health") {
                    let hb = r#"{"status":"ok","slots_idle":1,"model":"qwen3-coder"}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        hb.len(),
                        hb
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let ok_ep = format!("http://0.0.0.0:{ok_port}/v1");
        let scouted = probe_openai_endpoint(
            &ok_ep,
            "Local Unspecified",
            None,
            Some("qwen3-coder"),
            None,
            None,
            Duration::from_secs(1),
        )
        .await
        .expect("0.0.0.0 probe with agreeing health.model + llama proof should succeed");
        assert_eq!(scouted.model, "qwen3-coder");
        assert_eq!(scouted.context_length, Some(65_536));
    }

    #[test]
    fn test_scout_prompt_never_leaks_recommended_flag_or_answer_index() {
        let candidates_winner_at_1 = vec![
            ScoutedEndpoint {
                provider: "External Cloud".to_string(),
                endpoint: "https://api.cloud.example/v1".to_string(),
                model: "other-model".to_string(),
                context_length: Some(32_768),
                latency_ms: 120,
                profile_name: None,
                health_verified: false,
            },
            ScoutedEndpoint {
                provider: "Local Ollama".to_string(),
                endpoint: "http://127.0.0.1:11434/v1".to_string(),
                model: "target-model".to_string(),
                context_length: Some(32_768),
                latency_ms: 5,
                profile_name: None,
                health_verified: true,
            },
        ];
        assert_eq!(
            rank_best_candidate_index(&candidates_winner_at_1, "target-model"),
            Some(1)
        );
        let prompt_1 = build_functiongemma_scout_prompt(
            "https://dead-primary.ngrok.dev/v1",
            "target-model",
            &candidates_winner_at_1,
        );
        assert_eq!(prompt_1["tool_choice"], "required");
        let user_1 = prompt_1["messages"][1]["content"].as_str().unwrap();
        assert!(!user_1.contains("recommended="), "{user_1}");
        assert!(!user_1.contains("Best privacy"), "{user_1}");
        assert!(!user_1.contains("set to "), "{user_1}");
        assert!(
            user_1.contains("reachable (/v1/models listed; health unverified)"),
            "unverified non-local candidate must render honest reachability status: {user_1}"
        );
        assert!(
            !user_1.to_ascii_lowercase().contains("verified live"),
            "scout prompt must never label unverified reachability as verified live: {user_1}"
        );
        let unverified_report = EndpointScoutReport {
            failed_endpoint: "https://dead-primary.ngrok.dev/v1".to_string(),
            reachable: vec![candidates_winner_at_1[0].clone()],
            selected_index: Some(0),
            functiongemma_used: false,
            functiongemma_rationale: None,
        };
        assert!(
            unverified_report
                .summary_line()
                .contains("reachable (/v1/models listed; health unverified)"),
            "summary_line must distinguish reachability from verified health: {}",
            unverified_report.summary_line()
        );

        let candidates_winner_at_2 = vec![
            ScoutedEndpoint {
                provider: "Bundled FunctionGemma".to_string(),
                endpoint: "http://127.0.0.1:8787/v1".to_string(),
                model: "boot-assistant".to_string(),
                context_length: Some(32_768),
                latency_ms: 3,
                profile_name: None,
                health_verified: true,
            },
            ScoutedEndpoint {
                provider: "External Cloud B".to_string(),
                endpoint: "https://cloud-b.example/v1".to_string(),
                model: "other2".to_string(),
                context_length: Some(32_768),
                latency_ms: 40,
                profile_name: None,
                health_verified: false,
            },
            ScoutedEndpoint {
                provider: "Loopback Native".to_string(),
                endpoint: "http://127.0.0.1:8788/v1".to_string(),
                model: "lfm3-1.7b-gsq-1gb".to_string(),
                context_length: Some(65_536),
                latency_ms: 2,
                profile_name: None,
                health_verified: true,
            },
        ];
        assert_eq!(
            rank_best_candidate_index(&candidates_winner_at_2, "lfm3-1.7b-gsq-1gb"),
            Some(2)
        );
        let prompt_2 = build_functiongemma_scout_prompt(
            "https://dead-primary.ngrok.dev/v1",
            "lfm3-1.7b-gsq-1gb",
            &candidates_winner_at_2,
        );
        assert_eq!(prompt_2["tool_choice"], "required");
        let user_2 = prompt_2["messages"][1]["content"].as_str().unwrap();
        assert!(!user_2.contains("recommended="), "{user_2}");
        assert!(!user_2.contains("Best privacy"), "{user_2}");
        assert!(!user_2.contains("set to "), "{user_2}");
        assert!(user_2.contains("boot_assistant_fallback=yes"), "{user_2}");
        assert!(user_2.contains("boot_assistant_fallback=no"), "{user_2}");
    }

    #[tokio::test]
    async fn test_ipv6_unspecified_and_ipv4_mapped_require_local_neural_health_proof() {
        for local_ep in [
            "http://127.0.0.1:8080/v1",
            "http://0.0.0.0:8080/v1",
            "http://localhost:8080/v1",
            "http://[::1]:8080/v1",
            "http://[::]:8080/v1",
            "http://[::ffff:127.0.0.1]:8080/v1",
            "http://[::ffff:0.0.0.0]:8080/v1",
        ] {
            assert!(
                endpoint_requires_local_neural_proof(local_ep),
                "expected local neural proof requirement for {local_ep}"
            );
        }
        assert_eq!(
            classify_endpoint_privacy_tier("http://0.0.0.0:8080/v1"),
            PrivacyTier::ExternalCloud
        );
        for non_local in [
            "http://[::2]:8080/v1",
            "http://192.168.1.50:8000/v1",
            "https://openrouter.ai/api/v1",
            "http://127.0.0.1@attacker.example/v1",
        ] {
            assert!(
                !endpoint_requires_local_neural_proof(non_local),
                "unexpected local neural proof requirement for {non_local}"
            );
        }

        if let Ok(listener) = TcpListener::bind("[::]:0").await {
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 1024];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let resp = if req.starts_with("GET /v1/models") {
                            let body = r#"{"data":[{"id":"qwen3-coder","owned_by":"llamacpp","max_model_len":65536}]}"#;
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            )
                        } else {
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                                .to_string()
                        };
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            });

            for host in ["[::]", "[::ffff:127.0.0.1]", "[::ffff:0.0.0.0]"] {
                let ep = format!("http://{host}:{port}/v1");
                assert!(
                    probe_openai_endpoint(
                        &ep,
                        "IPv6 Local",
                        None,
                        Some("qwen3-coder"),
                        None,
                        None,
                        Duration::from_secs(1),
                    )
                    .await
                    .is_none(),
                    "probe_openai_endpoint must reject 404 /health on {ep}"
                );
            }
        }
    }

    #[tokio::test]
    async fn test_probe_openai_endpoint_blocks_ssrf_and_scout_accepts_explicit_fallback() {
        assert!(
            probe_openai_endpoint(
                "http://169.254.169.254/latest/meta-data/",
                "SSRF",
                None,
                None,
                None,
                None,
                Duration::from_millis(250),
            )
            .await
            .is_none(),
            "probe_openai_endpoint must reject IMDS SSRF URL before sending HTTP requests"
        );

        assert!(!boot_model_ids_agree(
            "lfm3-1.7b-gsq-64k",
            "lfm3-1.7b-gsq-128k"
        ));
        assert!(!boot_model_ids_agree(
            "lfm3-1.7b-gsq-64k",
            "lfm3-1.7b-gsq-256k"
        ));
        assert!(boot_model_ids_agree(
            "lfm3-1.7b-gsq-128k",
            "lfm3-1.7b-gsq-128k"
        ));

        // 1. Unverified generic JSON echo (`owned_by: "selfware-mock"`, no llama slots / native engine)
        //    on SELFWARE_FALLBACK_ENDPOINT MUST be rejected even when explicit env fallback is set.
        let unverified_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unverified_addr = unverified_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = unverified_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /health") {
                        r#"{"status":"ok","model":"functiongemma-270m-it"}"#
                    } else {
                        r#"{"object":"list","data":[{"id":"functiongemma-270m-it","owned_by":"selfware-mock"}]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let unverified_ep = format!("http://{}/v1", unverified_addr);
        let _env = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_FALLBACK_ENDPOINT",
            "SELFWARE_LOCAL_ENDPOINT",
            "SELFWARE_SCOUT_ENDPOINTS",
            "SELFWARE_LOCAL_MODEL",
            "SELFWARE_FUNCTIONGEMMA_ENDPOINT",
        ]);
        _env.set("SELFWARE_FALLBACK_ENDPOINT", &unverified_ep);
        std::env::remove_var("SELFWARE_LOCAL_ENDPOINT");
        std::env::remove_var("SELFWARE_SCOUT_ENDPOINTS");
        std::env::remove_var("SELFWARE_LOCAL_MODEL");
        std::env::remove_var("SELFWARE_FUNCTIONGEMMA_ENDPOINT");

        let cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: "unreachable-primary".to_string(),
            ..Config::default()
        };
        let rejected_report = scout_and_select_endpoint_with_gemma_url(&cfg, false, None).await;
        assert!(
            rejected_report.selected().is_none(),
            "explicit SELFWARE_FALLBACK_ENDPOINT with owned_by: selfware-mock and no llama/native proof must be rejected"
        );

        // 2. Explicit SELFWARE_FALLBACK_ENDPOINT with real llama/native ownership proof IS accepted.
        let verified_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let verified_addr = verified_listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = verified_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let body = if req.starts_with("GET /health") {
                        r#"{"status":"ok","slots_idle":1,"model":"functiongemma-270m-it"}"#
                    } else if req.starts_with("GET /props") {
                        r#"{"default_generation_settings":{"n_ctx":32768}}"#
                    } else {
                        r#"{"object":"list","data":[{"id":"functiongemma-270m-it","owned_by":"llamacpp"}]}"#
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let fallback_ep = format!("http://{}/v1", verified_addr);
        _env.set("SELFWARE_FALLBACK_ENDPOINT", &fallback_ep);
        let report = scout_and_select_endpoint_with_gemma_url(&cfg, false, None).await;
        let chosen = report
            .selected()
            .expect("explicit SELFWARE_FALLBACK_ENDPOINT with matching /health model and llama proof must rescue");
        assert_eq!(chosen.endpoint, fallback_ep);
        assert_eq!(chosen.model, "functiongemma-270m-it");
        assert_eq!(chosen.context_length, Some(32_768));
        assert!(chosen.health_verified);
    }
}
