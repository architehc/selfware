use std::collections::BTreeMap;
use std::time::Duration;

use crate::boot::env_doctor::{
    diagnose_endpoint_live, has_proxy_localhost_trap_for_endpoint, sanitize_url_for_display,
    url_has_embedded_credentials, EndpointFailureClass, EnvironmentPreflightInput,
};
use crate::config::api_key::{
    assert_credential_endpoint_safe, is_insecure_remote_endpoint, is_keyless_endpoint,
    is_local_endpoint, is_openrouter_endpoint, keyring_account_for_endpoint,
    load_api_key_from_keyring, plaintext_remote_allowed, redact_endpoint, save_api_key_to_keyring,
    ApiKeySource, KEYRING_SERVICE,
};
use crate::safety::functiongemma_guardrail::check_ssrf_metadata_url;

use super::{
    is_placeholder_key, AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport,
    AccessSetRequest, AccessStatus, AccessSubCheck,
};

fn env_var_non_placeholder(env_override: Option<&BTreeMap<String, String>>, key: &str) -> bool {
    let raw = match env_override {
        Some(map) => map.get(key).cloned(),
        None => std::env::var(key).ok(),
    };
    raw.is_some_and(|v| !is_placeholder_key(&v))
}

fn env_var_value(env_override: Option<&BTreeMap<String, String>>, key: &str) -> Option<String> {
    match env_override {
        Some(map) => map.get(key).cloned(),
        None => std::env::var(key).ok(),
    }
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

fn plaintext_remote_allowed_in_env(env_override: Option<&BTreeMap<String, String>>) -> bool {
    match env_override {
        Some(map) => map
            .get("SELFWARE_ALLOW_PLAINTEXT_REMOTE")
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes")),
        None => plaintext_remote_allowed(),
    }
}

fn api_key_source_label(source: ApiKeySource) -> &'static str {
    match source {
        ApiKeySource::None => "none",
        ApiKeySource::EnvVar => "env_var",
        ApiKeySource::Keyring => "keyring",
        ApiKeySource::ConfigFile => "config_file",
    }
}

pub async fn check_api(req: &AccessCheckRequest, ctx: &AccessConfigContext) -> AccessReport {
    let kind = if req.kind == AccessKind::Endpoint {
        AccessKind::Endpoint
    } else {
        AccessKind::Api
    };

    let endpoint = req
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| ctx.endpoint.clone())
        .or_else(|| env_var_value(req.env_override.as_ref(), "SELFWARE_ENDPOINT"))
        .unwrap_or_else(crate::config::default_endpoint);

    let safe_endpoint = redact_endpoint(&sanitize_url_for_display(&endpoint));
    let mut guardrails = Vec::new();
    let mut remediation = Vec::new();

    if url_has_embedded_credentials(&endpoint) {
        guardrails.push("embedded_url_credentials".to_string());
        remediation.push(
            "Remove embedded `user:pass@` credentials from the endpoint URL and store keys via `selfware access set api-key --apply` or `SELFWARE_API_KEY`."
                .to_string(),
        );
    }

    if check_ssrf_metadata_url(&endpoint).is_some() {
        guardrails.push("ssrf_metadata_blocked".to_string());
        remediation.push(
            "Target only legitimate local loopback, private LAN inference, or HTTPS endpoints (link-local/metadata/zone-ID URLs are blocked)."
                .to_string(),
        );
    }

    let allow_plaintext = plaintext_remote_allowed_in_env(req.env_override.as_ref());
    let insecure_remote = is_insecure_remote_endpoint(&endpoint) && !allow_plaintext;
    if insecure_remote {
        guardrails.push("insecure_remote_plaintext_http".to_string());
        remediation.push(
            "Switch endpoint to `https://`, use a local endpoint (`http://127.0.0.1:...`), or set `SELFWARE_ALLOW_PLAINTEXT_REMOTE=1` for a trusted LAN server."
                .to_string(),
        );
    }

    let has_selfware_env = env_var_non_placeholder(req.env_override.as_ref(), "SELFWARE_API_KEY");
    let has_openrouter_env = is_openrouter_endpoint(&endpoint)
        && env_var_non_placeholder(req.env_override.as_ref(), "OPENROUTER_API_KEY");

    let (source, keyring_error) = if has_selfware_env || has_openrouter_env {
        (ApiKeySource::EnvVar, None)
    } else if !req.simulated && !req.skip_keyring {
        match load_api_key_from_keyring(&endpoint) {
            Ok(Some(k)) if !is_placeholder_key(&k) => (ApiKeySource::Keyring, None),
            Ok(_) if ctx.has_plaintext_api_key => (ApiKeySource::ConfigFile, None),
            Ok(_) => (ApiKeySource::None, None),
            Err(e) => {
                let fallback = if ctx.has_plaintext_api_key {
                    ApiKeySource::ConfigFile
                } else {
                    ApiKeySource::None
                };
                (fallback, Some(e.to_string()))
            }
        }
    } else if ctx.has_plaintext_api_key {
        (ApiKeySource::ConfigFile, None)
    } else {
        (ApiKeySource::None, None)
    };

    let is_local = is_local_endpoint(&endpoint);
    let is_keyless = is_keyless_endpoint(&endpoint);
    let has_credential = source != ApiKeySource::None;

    if has_credential
        && assert_credential_endpoint_safe(&endpoint, true).is_err()
        && !allow_plaintext
        && !guardrails
            .iter()
            .any(|g| g == "insecure_remote_plaintext_http")
        && is_insecure_remote_endpoint(&endpoint)
    {
        guardrails.push("insecure_remote_plaintext_http".to_string());
    }

    if ctx.strict_permissions && source == ApiKeySource::ConfigFile {
        guardrails.push("plaintext_api_key_in_strict_mode".to_string());
        remediation.push(
            "Move plaintext `api_key` out of `selfware.toml` into OS keyring (`selfware access set api-key --apply`) or `SELFWARE_API_KEY`."
                .to_string(),
        );
    }

    let endpoint_syntax_valid = url::Url::parse(&endpoint).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.trim().is_empty())
    });
    if !endpoint_syntax_valid {
        remediation.push(
            "Configure a valid `http://` or `https://` endpoint URL with a non-empty host (for example `http://127.0.0.1:8787/v1`)."
                .to_string(),
        );
    }

    let mut live_diag = None;
    if guardrails.is_empty() && endpoint_syntax_valid && req.allow_network && !req.simulated {
        let env_map = req.env_override.clone().unwrap_or_else(|| {
            EnvironmentPreflightInput::from_host(
                std::env::temp_dir(),
                Some(ctx.config_path.clone()),
                Some(endpoint.clone()),
                ctx.model.clone(),
                None,
            )
            .env_vars
        });
        let proxy_trap = has_proxy_localhost_trap_for_endpoint(&env_map, Some(&endpoint));
        let key_for_probe = if has_selfware_env {
            env_var_value(req.env_override.as_ref(), "SELFWARE_API_KEY")
        } else if has_openrouter_env {
            env_var_value(req.env_override.as_ref(), "OPENROUTER_API_KEY")
        } else if source == ApiKeySource::Keyring && !req.skip_keyring {
            load_api_key_from_keyring(&endpoint).ok().flatten()
        } else {
            None
        };
        let diag = diagnose_endpoint_live(
            &endpoint,
            ctx.model.as_deref(),
            key_for_probe.as_deref(),
            proxy_trap,
            Duration::from_secs(4),
        )
        .await;
        if diag.failure_class != EndpointFailureClass::Healthy {
            if let Some(ref rem) = diag.remediation {
                if !remediation.contains(rem) {
                    remediation.push(rem.clone());
                }
            }
        }
        live_diag = Some(diag);
    }

    let missing_key = !is_local && !is_keyless && !has_credential;
    if missing_key {
        remediation.push(format!(
            "Store a key for `{safe_endpoint}` via `selfware access set api-key --endpoint \"{safe_endpoint}\" --value <KEY> --apply` or export `SELFWARE_API_KEY`."
        ));
    }

    let config_issue = ctx.is_symlink || ctx.is_non_regular || ctx.parse_error.is_some();
    if ctx.is_symlink {
        guardrails.push("config_symlink_trap".to_string());
        remediation.push(format!(
            "Replace symlinked config `{}` with a regular file.",
            ctx.config_path.display()
        ));
    } else if ctx.is_non_regular {
        remediation.push(format!(
            "Replace non-regular config path `{}` with a regular TOML file.",
            ctx.config_path.display()
        ));
    } else if let Some(ref err) = ctx.parse_error {
        remediation.push(format!("Fix TOML syntax error in config: {err}"));
    }

    let mut checks = Vec::with_capacity(4);

    // Sub-check 1: config file integrity
    let api_config_check = if ctx.is_symlink {
        AccessSubCheck {
            id: "api_config".to_string(),
            kind,
            ok: false,
            status: AccessStatus::BlockedByGuardrail,
            summary: format!("Config path `{}` is a symlink.", ctx.config_path.display()),
            guardrails_triggered: vec!["config_symlink_trap".to_string()],
            remediation: vec![format!(
                "Replace symlinked config `{}` with a regular file.",
                ctx.config_path.display()
            )],
        }
    } else if ctx.is_non_regular {
        AccessSubCheck {
            id: "api_config".to_string(),
            kind,
            ok: false,
            status: AccessStatus::Misconfigured,
            summary: format!(
                "Config path `{}` is not a regular file.",
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Replace non-regular config path `{}` with a regular TOML file.",
                ctx.config_path.display()
            )],
        }
    } else if let Some(ref err) = ctx.parse_error {
        AccessSubCheck {
            id: "api_config".to_string(),
            kind,
            ok: false,
            status: AccessStatus::Misconfigured,
            summary: format!(
                "Config `{}` contains malformed TOML ({err}).",
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!("Fix TOML syntax error in config: {err}")],
        }
    } else if ctx.config_exists {
        AccessSubCheck {
            id: "api_config".to_string(),
            kind,
            ok: true,
            status: AccessStatus::Ok,
            summary: format!("Config `{}` parsed cleanly.", ctx.config_path.display()),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    } else {
        AccessSubCheck {
            id: "api_config".to_string(),
            kind,
            ok: true,
            status: AccessStatus::Ok,
            summary: format!(
                "No config file at `{}` (using explicit, environment, or default endpoint).",
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    };
    checks.push(api_config_check);

    // Sub-check 2: endpoint URL syntax & transport guardrails
    let url_guardrails: Vec<String> = guardrails
        .iter()
        .filter(|g| {
            matches!(
                g.as_str(),
                "embedded_url_credentials"
                    | "ssrf_metadata_blocked"
                    | "insecure_remote_plaintext_http"
            )
        })
        .cloned()
        .collect();
    let endpoint_url_check = if !url_guardrails.is_empty() {
        AccessSubCheck {
            id: "endpoint_url".to_string(),
            kind,
            ok: false,
            status: AccessStatus::BlockedByGuardrail,
            summary: format!(
                "Endpoint URL `{safe_endpoint}` triggered transport guardrails ({}).",
                url_guardrails.join(", ")
            ),
            guardrails_triggered: url_guardrails,
            remediation: Vec::new(),
        }
    } else if !endpoint_syntax_valid {
        AccessSubCheck {
            id: "endpoint_url".to_string(),
            kind,
            ok: false,
            status: AccessStatus::Misconfigured,
            summary: format!(
                "Invalid endpoint URL `{safe_endpoint}` (expected `http://` or `https://` with a host)."
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Configure a valid `http://` or `https://` endpoint URL with a non-empty host."
                    .to_string(),
            ],
        }
    } else {
        AccessSubCheck {
            id: "endpoint_url".to_string(),
            kind,
            ok: true,
            status: AccessStatus::Ok,
            summary: format!(
                "Endpoint URL `{safe_endpoint}` passes syntax and transport checks (local={is_local}, keyless={is_keyless})."
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    };
    checks.push(endpoint_url_check);

    // Sub-check 3: API credential source
    let strict_key_blocked = guardrails
        .iter()
        .any(|g| g == "plaintext_api_key_in_strict_mode");
    let api_credentials_check = if strict_key_blocked {
        AccessSubCheck {
            id: "api_credentials".to_string(),
            kind,
            ok: false,
            status: AccessStatus::BlockedByGuardrail,
            summary: "Plaintext `api_key` in `selfware.toml` is blocked when `strict_permissions` is enabled."
                .to_string(),
            guardrails_triggered: vec!["plaintext_api_key_in_strict_mode".to_string()],
            remediation: vec![
                "Move plaintext `api_key` out of `selfware.toml` into OS keyring (`selfware access set api-key --apply`) or `SELFWARE_API_KEY`."
                    .to_string(),
            ],
        }
    } else if missing_key {
        AccessSubCheck {
            id: "api_credentials".to_string(),
            kind,
            ok: false,
            status: AccessStatus::NeedsSetup,
            summary: format!(
                "No API key configured for remote endpoint `{safe_endpoint}` (source=none)."
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Store a key for `{safe_endpoint}` via `selfware access set api-key --endpoint \"{safe_endpoint}\" --value <KEY> --apply` or export `SELFWARE_API_KEY`."
            )],
        }
    } else {
        AccessSubCheck {
            id: "api_credentials".to_string(),
            kind,
            ok: true,
            status: AccessStatus::Ok,
            summary: format!(
                "Credential source `{}` satisfies `{safe_endpoint}` (local={is_local}, keyless={is_keyless}).",
                api_key_source_label(source)
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    };
    checks.push(api_credentials_check);

    // Sub-check 4: live endpoint HTTP/model probe
    let endpoint_live_probe_check = if let Some(ref diag) = live_diag {
        if diag.reachable && diag.failure_class == EndpointFailureClass::Healthy {
            AccessSubCheck {
                id: "endpoint_live_probe".to_string(),
                kind,
                ok: true,
                status: AccessStatus::Ok,
                summary: format!(
                    "Live endpoint probe to `{safe_endpoint}` succeeded (status={:?}, models={}).",
                    diag.http_status,
                    diag.served_models.len()
                ),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            }
        } else {
            let probe_status =
                if diag.reachable && diag.failure_class == EndpointFailureClass::AuthUnauthorized {
                    AccessStatus::NeedsSetup
                } else {
                    AccessStatus::Misconfigured
                };
            AccessSubCheck {
                id: "endpoint_live_probe".to_string(),
                kind,
                ok: false,
                status: probe_status,
                summary: format!(
                    "Live endpoint probe to `{safe_endpoint}` failed ({}: {}).",
                    diag.failure_class.as_str(),
                    diag.detail
                ),
                guardrails_triggered: Vec::new(),
                remediation: diag.remediation.clone().into_iter().collect(),
            }
        }
    } else if !guardrails.is_empty() || !endpoint_syntax_valid {
        AccessSubCheck {
            id: "endpoint_live_probe".to_string(),
            kind,
            ok: false,
            status: AccessStatus::Unverified,
            summary: format!(
                "Live endpoint probe skipped for `{safe_endpoint}` due to failed URL or guardrail prerequisite."
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    } else {
        let live_rem = format!(
            "Re-run `selfware access check --kind {} --live` to verify live endpoint reachability and served models.",
            kind.as_str()
        );
        if !remediation.contains(&live_rem) {
            remediation.push(live_rem.clone());
        }
        AccessSubCheck {
            id: "endpoint_live_probe".to_string(),
            kind,
            ok: false,
            status: AccessStatus::Unverified,
            summary: format!(
                "Live endpoint probe not performed for `{safe_endpoint}` ({}; re-run with `--live` to verify).",
                if req.simulated {
                    "simulated mode"
                } else {
                    "`--live` not enabled"
                }
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![live_rem],
        }
    };
    checks.push(endpoint_live_probe_check);

    let (ok, status, action_taken) = if !guardrails.is_empty()
        && guardrails.iter().any(|g| {
            matches!(
                g.as_str(),
                "embedded_url_credentials"
                    | "ssrf_metadata_blocked"
                    | "insecure_remote_plaintext_http"
                    | "plaintext_api_key_in_strict_mode"
                    | "config_symlink_trap"
            )
        }) {
        (
            false,
            AccessStatus::BlockedByGuardrail,
            format!(
                "Endpoint/API check blocked for `{safe_endpoint}` (source={}, guardrails={}).",
                api_key_source_label(source),
                guardrails.join(", ")
            ),
        )
    } else if !endpoint_syntax_valid {
        (
            false,
            AccessStatus::Misconfigured,
            format!(
                "Invalid endpoint URL `{safe_endpoint}`: expected `http://` or `https://` with a non-empty host."
            ),
        )
    } else if config_issue {
        (
            false,
            AccessStatus::Misconfigured,
            format!(
                "API/endpoint check using fallback `{safe_endpoint}` (source={}), but config file at `{}` is invalid.",
                api_key_source_label(source),
                ctx.config_path.display()
            ),
        )
    } else if missing_key {
        (
            false,
            AccessStatus::NeedsSetup,
            format!("No API key present for remote endpoint `{safe_endpoint}` (source=none)."),
        )
    } else if let Some(ref diag) = live_diag {
        if diag.reachable && diag.failure_class == EndpointFailureClass::Healthy {
            (
                true,
                AccessStatus::Ok,
                format!(
                    "Endpoint `{safe_endpoint}` reachable and healthy (source={}, status={:?}, models={}).",
                    api_key_source_label(source),
                    diag.http_status,
                    diag.served_models.len()
                ),
            )
        } else if diag.reachable {
            let status = match diag.failure_class {
                EndpointFailureClass::AuthUnauthorized => AccessStatus::NeedsSetup,
                EndpointFailureClass::MissingV1Path404
                | EndpointFailureClass::RateLimited429
                | EndpointFailureClass::TunnelBadGateway5xx
                | EndpointFailureClass::HtmlInterstitial
                | EndpointFailureClass::ModelMismatch
                | EndpointFailureClass::StubNotNeural
                | EndpointFailureClass::ProxyLocalhostTrap
                | EndpointFailureClass::TlsOrCertError
                | EndpointFailureClass::ConnectionRefused
                | EndpointFailureClass::DnsOrNetworkUnreachable
                | EndpointFailureClass::Unknown
                | EndpointFailureClass::Healthy => AccessStatus::Misconfigured,
            };
            (
                false,
                status,
                format!(
                    "Endpoint `{safe_endpoint}` unhealthy ({}: {}).",
                    diag.failure_class.as_str(),
                    diag.detail
                ),
            )
        } else {
            (
                false,
                AccessStatus::Misconfigured,
                format!(
                    "Endpoint `{safe_endpoint}` unreachable ({}: {}).",
                    diag.failure_class.as_str(),
                    diag.detail
                ),
            )
        }
    } else {
        (
            false,
            AccessStatus::Unverified,
            format!(
                "API/endpoint URL syntax and credential source checked for `{safe_endpoint}` (source={}, local={is_local}, keyless={is_keyless}); live endpoint reachability unverified (re-run with `--live` to verify).",
                api_key_source_label(source)
            ),
        )
    };

    AccessReport {
        ok,
        kind,
        status,
        action_taken,
        guardrails_triggered: guardrails,
        remediation,
        checks,
        details: serde_json::json!({
            "endpoint": safe_endpoint,
            "source": api_key_source_label(source),
            "is_local_endpoint": is_local,
            "is_keyless_endpoint": is_keyless,
            "plaintext_remote_allowed": allow_plaintext,
            "store_service": KEYRING_SERVICE,
            "store_account": redact_endpoint(&keyring_account_for_endpoint(&endpoint)),
            "store_error": keyring_error,
            "config_path": ctx.config_path.display().to_string(),
            "config_exists": ctx.config_exists,
            "config_parse_error": ctx.parse_error,
            "live_diagnostic": live_diag,
        }),
    }
}

pub fn set_api_key(req: &AccessSetRequest, ctx: &AccessConfigContext) -> AccessReport {
    let target_trimmed = req.target.trim();
    let endpoint = if !target_trimmed.is_empty()
        && !matches!(
            target_trimmed.to_ascii_lowercase().as_str(),
            "api-key" | "api_key" | "api" | "endpoint" | "default"
        ) {
        target_trimmed.to_string()
    } else {
        ctx.endpoint
            .clone()
            .or_else(|| env_var_value(req.env_override.as_ref(), "SELFWARE_ENDPOINT"))
            .unwrap_or_else(crate::config::default_endpoint)
    };

    let safe_endpoint = redact_endpoint(&sanitize_url_for_display(&endpoint));
    let raw_key = req.value.as_deref().unwrap_or("").trim();

    if raw_key.is_empty() || is_placeholder_key(raw_key) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: "Refused setting empty or placeholder API key.".to_string(),
            guardrails_triggered: vec!["empty_api_key".to_string()],
            remediation: vec![
                "Supply a non-empty API key via `--value <KEY>` (or `value` tool parameter)."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    if raw_key
        .chars()
        .any(|c| c.is_control() || matches!(c, '\n' | '\r'))
    {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: "Refused API key containing control or newline characters.".to_string(),
            guardrails_triggered: vec!["invalid_api_key_format".to_string()],
            remediation: vec![
                "Provide a single-line API key without control characters.".to_string()
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    if url_has_embedded_credentials(&endpoint) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: format!(
                "Refused storing API key for `{safe_endpoint}`: embedded `user:pass@` userinfo in URL is never permitted."
            ),
            guardrails_triggered: vec!["embedded_url_credentials".to_string()],
            remediation: vec![
                "Strip `user:pass@` from the endpoint URL before storing the API key in the OS keyring."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    if check_ssrf_metadata_url(&endpoint).is_some() {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: format!(
                "Refused storing API key for `{safe_endpoint}`: link-local/metadata SSRF target blocked."
            ),
            guardrails_triggered: vec!["ssrf_metadata_blocked".to_string()],
            remediation: vec![
                "Use an `https://` remote endpoint or a local loopback (`127.0.0.1` / `localhost`) endpoint."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    let parsed = url::Url::parse(&endpoint);
    if !parsed
        .as_ref()
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
    {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::Misconfigured,
            action_taken: format!(
                "Invalid endpoint URL `{safe_endpoint}`: expected `http://` or `https://` with a host."
            ),
            guardrails_triggered: vec!["invalid_endpoint_url".to_string()],
            remediation: vec![
                "Pass a valid `--endpoint` URL such as `https://api.example.com/v1` or `http://127.0.0.1:8787/v1`."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    let allow_plaintext =
        req.allow_plaintext_remote || plaintext_remote_allowed_in_env(req.env_override.as_ref());
    if is_insecure_remote_endpoint(&endpoint) && !allow_plaintext {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: format!(
                "Refused sending/storing API key for remote plaintext HTTP endpoint `{safe_endpoint}` without explicit opt-in."
            ),
            guardrails_triggered: vec!["insecure_remote_plaintext_http".to_string()],
            remediation: vec![
                "Use `https://`, a local endpoint (`localhost`/`127.0.0.1`), or pass `--allow-plaintext-remote` / `SELFWARE_ALLOW_PLAINTEXT_REMOTE=1` for a trusted LAN server."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "persisted": false,
            }),
        };
    }

    let account = keyring_account_for_endpoint(&endpoint);
    let safe_account = redact_endpoint(&account);

    if !req.apply {
        return AccessReport {
            ok: true,
            kind: AccessKind::Api,
            status: AccessStatus::DryRunPlanned,
            action_taken: format!(
                "Dry-run: validated API key storage for `{safe_endpoint}` into OS keyring (`{KEYRING_SERVICE}` / `{safe_account}`); never writes plaintext `api_key` to `selfware.toml`."
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Re-run with `--apply` to store the API key in the OS keyring.".to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "store_service": KEYRING_SERVICE,
                "store_account": safe_account,
                "applied": false,
                "persisted": false,
                "plaintext_config_written": false,
                "dry_run": true,
            }),
        };
    }

    if req.simulated {
        return AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::SimulatedNoOp,
            action_taken: format!(
                "Simulated mode no-op: validated API key for `{safe_endpoint}` (`{KEYRING_SERVICE}` / `{safe_account}`), but nothing was stored in the OS keyring."
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Disable simulated mode and re-run with `--apply` against a live OS keyring, or export `SELFWARE_API_KEY`."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "store_service": KEYRING_SERVICE,
                "store_account": safe_account,
                "applied": false,
                "persisted": false,
                "simulated": true,
                "plaintext_config_written": false,
            }),
        };
    }

    match save_api_key_to_keyring(&endpoint, raw_key) {
        Ok(()) => AccessReport {
            ok: true,
            kind: AccessKind::Api,
            status: AccessStatus::Applied,
            action_taken: format!(
                "Stored API key in OS keyring for `{safe_endpoint}` (`{KEYRING_SERVICE}` / `{safe_account}`) with durable read-back verified."
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "store_service": KEYRING_SERVICE,
                "store_account": safe_account,
                "applied": true,
                "persisted": true,
                "plaintext_config_written": false,
            }),
        },
        Err(e) => AccessReport {
            ok: false,
            kind: AccessKind::Api,
            status: AccessStatus::Error,
            action_taken: format!(
                "Failed persisting API key to OS keyring for `{safe_endpoint}`: {e}"
            ),
            guardrails_triggered: vec!["keyring_persistence_failed".to_string()],
            remediation: vec![
                "Export `SELFWARE_API_KEY` in your shell, or store `api_key` in a `chmod 600` `selfware.toml`."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "endpoint": safe_endpoint,
                "store_service": KEYRING_SERVICE,
                "store_account": safe_account,
                "persisted": false,
                "plaintext_config_written": false,
            }),
        },
    }
}

#[cfg(test)]
mod api_unit_tests {
    use super::*;
    use crate::access::check_access;

    #[tokio::test]
    async fn check_api_without_live_probe_populates_checks_and_reports_unverified() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("selfware.toml");
        std::fs::write(
            &cfg,
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n",
        )
        .unwrap();

        let mut req = AccessCheckRequest::for_cwd(AccessKind::Api, dir.path().to_path_buf());
        req.config_path = Some(cfg);
        req.allow_network = false;
        req.skip_keyring = true;

        let rep = check_access(&req).await;
        assert!(
            !rep.ok,
            "non-live `access check --kind api` must NOT report ok=true: {rep:?}"
        );
        assert_eq!(rep.status, AccessStatus::Unverified);
        assert!(
            !rep.action_taken.contains("API/endpoint access verified"),
            "must never claim access verified without --live: {}",
            rep.action_taken
        );
        assert!(
            rep.action_taken.contains("unverified") && rep.action_taken.contains("--live"),
            "action_taken must explain live reachability is unverified: {}",
            rep.action_taken
        );
        assert_eq!(
            rep.checks.len(),
            4,
            "expected 4 concrete sub-checks: {rep:?}"
        );
        for expected_ok_id in ["api_config", "endpoint_url", "api_credentials"] {
            let sub = rep
                .checks
                .iter()
                .find(|c| c.id == expected_ok_id)
                .unwrap_or_else(|| panic!("missing `{expected_ok_id}` sub-check"));
            assert!(sub.ok, "expected `{expected_ok_id}` ok=true: {sub:?}");
            assert_eq!(sub.status, AccessStatus::Ok);
        }
        let live_sub = rep
            .checks
            .iter()
            .find(|c| c.id == "endpoint_live_probe")
            .expect("endpoint_live_probe sub-check present");
        assert!(!live_sub.ok);
        assert_eq!(live_sub.status, AccessStatus::Unverified);
        assert!(!live_sub.remediation.is_empty());
    }
}
