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
    active_boot_server_kind, boot_dir, ensure_background_boot_server_for_model, find_bundled_model,
    find_llama_server, is_boot_server_endpoint, is_boot_server_healthy, is_stub_json_value,
    is_stub_server_healthy, model_path_in, verify_model_file, FUNCTIONGEMMA_CTX_32K, SERVER_ALIAS,
    SERVER_PORT, SHIPPED_BOOT_MODEL_ID,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoutedEndpoint {
    /// Human-readable provider label (e.g. `"LAN vLLM/SGLang"`, `"Ollama"`, `"FunctionGemma 270M"`).
    pub provider: String,
    /// OpenAI-compatible base URL (ending in `/v1`).
    pub endpoint: String,
    /// Verified model ID served by this endpoint.
    pub model: String,
    /// Context window reported by `/v1/models` or inferred from model profile.
    pub context_length: usize,
    /// Round-trip latency of the `/v1/models` probe in milliseconds.
    pub latency_ms: u64,
    /// Optional `[models.<name>]` profile key from `selfware.toml` that matched this endpoint.
    pub profile_name: Option<String>,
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
                format!(
                    "🦊 Endpoint failover ({via}): switched from `{}` → `{}` ({} · model `{}` · ctx {} · {}ms)",
                    crate::config::redact_endpoint(&self.failed_endpoint),
                    crate::config::redact_endpoint(&chosen.endpoint),
                    chosen.provider,
                    chosen.model,
                    chosen.context_length,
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
    let trimmed = endpoint.trim();
    if crate::config::endpoint_has_userinfo(trimmed) {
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
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout);
    if expected_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if crate::config::is_local_endpoint(&normalized_endpoint) {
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
        let pref = preferred_model?;
        models.iter().find(|m| {
            m.get("id")
                .and_then(|v| v.as_str())
                .is_some_and(|id| id.eq_ignore_ascii_case(pref))
        })?
    } else {
        preferred_model
            .and_then(|pref| {
                models.iter().find(|m| {
                    m.get("id")
                        .and_then(|v| v.as_str())
                        .is_some_and(|id| id.eq_ignore_ascii_case(pref))
                })
            })
            .or_else(|| models.first())?
    };

    let model_id = chosen_entry.get("id")?.as_str()?.to_string();
    let reported_ctx = chosen_entry
        .get("max_model_len")
        .and_then(|v| v.as_u64())
        .or_else(|| chosen_entry.get("context_length").and_then(|v| v.as_u64()))
        .or_else(|| {
            chosen_entry
                .get("meta")
                .and_then(|m| m.get("n_ctx").or_else(|| m.get("n_ctx_train")))
                .and_then(|v| v.as_u64())
        })
        .filter(|&n| n > 0)
        .map(|n| n as usize);

    let context_length = reported_ctx
        .or(context_hint)
        .or_else(|| crate::config::match_profile(&model_id).and_then(|p| p.context_length))
        .unwrap_or(crate::config::UNKNOWN_MODEL_CONTEXT_LENGTH);

    Some(ScoutedEndpoint {
        provider: provider.to_string(),
        endpoint: endpoint.to_string(),
        model: model_id,
        context_length,
        latency_ms,
        profile_name,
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
        listing.push_str(&format!(
            "[{}] provider={} | endpoint={} | model={} | context_length={} | latency_ms={}\n",
            idx,
            c.provider,
            crate::config::redact_endpoint(&c.endpoint),
            c.model,
            c.context_length,
            c.latency_ms
        ));
    }

    let system = "You are FunctionGemma 270M, Selfware's local endpoint recovery assistant.\n\
        The primary LLM endpoint is down. You must choose the best verified reachable fallback endpoint from the numbered candidate list.\n\
        Selection rules:\n\
        1. Prefer a local/LAN server or configured profile with a coding model (e.g. qwen, deepseek, llama, lfm3, bonsai, inkling) over the tiny boot-assistant model.\n\
        2. Among equals, prefer larger context_length and lower latency_ms.\n\
        3. Respond ONLY with `SELECT [<index>]` followed by a one-sentence reason.";

    let user = format!(
        "Failed endpoint: {}\nPreferred model: {}\n\nVerified live candidates:\n{}\nWhich candidate index `[0..{}]` should Selfware switch to?",
        crate::config::redact_endpoint(failed_endpoint),
        preferred_model,
        listing.trim_end(),
        candidates.len().saturating_sub(1)
    );

    let mut body = serde_json::json!({
        "model": SERVER_ALIAS,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ],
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
        .max_by_key(|(_, c)| {
            let is_boot = is_boot_server_endpoint(&c.endpoint)
                && (c.model.eq_ignore_ascii_case(SERVER_ALIAS)
                    || c.model.to_ascii_lowercase().contains("functiongemma"));
            let exact_model_match = c.model.eq_ignore_ascii_case(preferred_model);
            let has_profile = c.profile_name.is_some();
            let locality_rank = endpoint_locality_rank(&c.endpoint);
            (
                !is_boot as u8,
                exact_model_match as u8,
                has_profile as u8,
                locality_rank,
                c.context_length,
                std::cmp::Reverse(c.latency_ms),
            )
        })
        .map(|(idx, _)| idx)
}

/// Try to ensure a REAL neural FunctionGemma 270M (`boot-assistant`) `llama-server`
/// is running on `127.0.0.1:8787..=8797`.
///
/// Honest status (`AGENTS.md` Rule 3): NEVER spawns `StubHarness` — returns `None`
/// when no neural FunctionGemma server can be started so callers fall back cleanly
/// to [`rank_best_candidate_index`] with `functiongemma_used = false`.
pub async fn ensure_functiongemma_scout_server(allow_download: bool) -> Option<String> {
    if is_boot_server_healthy(SERVER_PORT).await {
        return Some(format!("http://127.0.0.1:{}/v1", SERVER_PORT));
    }
    if !allow_download {
        let has_bin = find_llama_server().is_some();
        let has_model = verify_model_file(&model_path_in(&boot_dir())).unwrap_or(false)
            || find_bundled_model().is_some();
        if !has_bin || !has_model {
            return None;
        }
    }
    let url = ensure_background_boot_server_for_model(Some(SHIPPED_BOOT_MODEL_ID))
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
    if crate::config::endpoint_has_userinfo(trimmed) {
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
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10));
    if expected_url.scheme() == "https" {
        builder = builder.https_only(true);
    }
    if crate::config::is_local_endpoint(&normalized_base) {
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
    let reply = json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|c| c.as_str())
        .map(|s| s.trim().to_string())?;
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
    } else if is_boot_server_healthy(SERVER_PORT).await {
        Some(format!("http://127.0.0.1:{}/v1", SERVER_PORT))
    } else {
        None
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
                    probe_openai_endpoint(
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

    // Consult neural FunctionGemma 270M IT when online!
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
            functiongemma_used = true;
            functiongemma_rationale = Some(reply);
            selected_index = Some(idx);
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
                context_length: 32768,
                latency_ms: 2,
                profile_name: None,
            },
            ScoutedEndpoint {
                provider: "External Catalog".to_string(),
                endpoint: "https://router.huggingface.co/v1".to_string(),
                model: "some-random-catalog-model".to_string(),
                context_length: 1_000_000,
                latency_ms: 80,
                profile_name: None,
            },
            ScoutedEndpoint {
                provider: "Local Ollama".to_string(),
                endpoint: "http://localhost:11434/v1".to_string(),
                model: "qwen3:8b".to_string(),
                context_length: 32768,
                latency_ms: 8,
                profile_name: None,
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
                    let _ = stream.read(&mut buf).await;
                    let body = r#"{"data":[{"id":"qwen3.8-27b","max_model_len":524288}]}"#;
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
        assert_eq!(chosen.context_length, 524288);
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
            context_length: 65536,
            latency_ms: 5,
            profile_name: None,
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
}
