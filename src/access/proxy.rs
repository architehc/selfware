use std::collections::BTreeMap;
use std::path::Path;

use crate::boot::env_doctor::{
    check_proxy_localhost_trap_for_endpoint, check_tls_ca_bundle, has_proxy_localhost_trap,
    sanitize_url_for_display, url_has_embedded_credentials, EnvCheckSeverity, EnvFinding,
    EnvironmentPreflightInput,
};
use crate::safety::functiongemma_guardrail::check_ssrf_metadata_url;

use super::{
    AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport, AccessSetRequest,
    AccessStatus, AccessSubCheck,
};

const PROXY_KEYS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
];

const TLS_KEYS: &[(&str, bool)] = &[
    ("SSL_CERT_FILE", false),
    ("SSL_CERT_DIR", true),
    ("REQUESTS_CA_BUNDLE", false),
];

fn current_proxy_tls_env(
    env_override: Option<&BTreeMap<String, String>>,
    ctx: &AccessConfigContext,
) -> BTreeMap<String, String> {
    if let Some(map) = env_override {
        return map.clone();
    }
    EnvironmentPreflightInput::from_host(
        std::env::temp_dir(),
        Some(ctx.config_path.clone()),
        ctx.endpoint.clone(),
        ctx.model.clone(),
        None,
    )
    .env_vars
}

fn raw_env_proxy_value(
    env_override: Option<&BTreeMap<String, String>>,
    key: &str,
) -> Option<String> {
    match env_override {
        Some(map) => map.get(key).cloned(),
        None => std::env::var(key).ok(),
    }
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

pub fn check_proxy(req: &AccessCheckRequest, ctx: &AccessConfigContext) -> AccessReport {
    let env_vars = current_proxy_tls_env(req.env_override.as_ref(), ctx);
    let effective_endpoint = req
        .endpoint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| ctx.endpoint.clone());
    let mut findings: Vec<EnvFinding> = Vec::new();
    check_proxy_localhost_trap_for_endpoint(
        &env_vars,
        effective_endpoint.as_deref(),
        &mut findings,
    );
    check_tls_ca_bundle(&env_vars, &mut findings);

    let mut guardrails = Vec::new();
    let mut remediation = Vec::new();
    let mut checks = Vec::new();

    for &key in PROXY_KEYS {
        if let Some(raw_val) = raw_env_proxy_value(req.env_override.as_ref(), key) {
            if url_has_embedded_credentials(&raw_val) {
                guardrails.push("embedded_url_credentials".to_string());
                remediation.push(format!(
                    "Remove embedded `user:pass@` credentials from `{key}`."
                ));
            }
            if check_ssrf_metadata_url(&raw_val).is_some() {
                guardrails.push("ssrf_metadata_blocked".to_string());
                remediation.push(format!(
                    "Remove link-local/metadata SSRF host from `{key}`."
                ));
            }
        }
    }

    for (var, _) in TLS_KEYS {
        if let Some(raw_path) = env_vars
            .get(*var)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if let Ok(meta) = std::fs::symlink_metadata(Path::new(raw_path)) {
                if meta.file_type().is_symlink() {
                    guardrails.push("symlink_ca_cert_blocked".to_string());
                    remediation.push(format!(
                        "Point `{var}` to a regular non-symlink CA bundle path instead of `{raw_path}`."
                    ));
                }
            }
        }
    }

    for f in &findings {
        let is_ok = f.severity != EnvCheckSeverity::Fail;
        if !is_ok {
            if f.id == "proxy_localhost_trap"
                && !guardrails.iter().any(|g| g == "proxy_localhost_trap")
            {
                guardrails.push("proxy_localhost_trap".to_string());
            }
            if f.id == "broken_ssl_cert_path"
                && !guardrails.iter().any(|g| g == "broken_ssl_cert_path")
            {
                guardrails.push("broken_ssl_cert_path".to_string());
            }
            if !f.remediation.is_empty() {
                remediation.push(f.remediation.clone());
            }
        }
        checks.push(AccessSubCheck {
            id: f.id.clone(),
            kind: AccessKind::Proxy,
            ok: is_ok,
            status: if is_ok {
                AccessStatus::Ok
            } else {
                AccessStatus::Misconfigured
            },
            summary: f.summary.clone(),
            guardrails_triggered: Vec::new(),
            remediation: if f.remediation.is_empty() {
                Vec::new()
            } else {
                vec![f.remediation.clone()]
            },
        });
    }

    let ok = guardrails.is_empty() && checks.iter().all(|c| c.ok);
    let status = if ok {
        AccessStatus::Ok
    } else if guardrails.iter().any(|g| {
        matches!(
            g.as_str(),
            "embedded_url_credentials" | "ssrf_metadata_blocked" | "symlink_ca_cert_blocked"
        )
    }) {
        AccessStatus::BlockedByGuardrail
    } else {
        AccessStatus::Misconfigured
    };

    let sanitized_proxies: BTreeMap<&str, String> = PROXY_KEYS
        .iter()
        .filter_map(|&k| env_vars.get(k).map(|v| (k, sanitize_url_for_display(v))))
        .collect();

    let action_taken = if ok {
        "Proxy and TLS CA bundle configuration verified cleanly.".to_string()
    } else {
        format!(
            "Proxy/TLS check detected configuration issues ({}).",
            guardrails.join(", ")
        )
    };

    AccessReport {
        ok,
        kind: AccessKind::Proxy,
        status,
        action_taken,
        guardrails_triggered: guardrails,
        remediation,
        checks,
        details: serde_json::json!({
            "proxies": sanitized_proxies,
            "no_proxy": env_vars.get("NO_PROXY").or_else(|| env_vars.get("no_proxy")),
            "ssl_cert_file": env_vars.get("SSL_CERT_FILE"),
            "ssl_cert_dir": env_vars.get("SSL_CERT_DIR"),
            "requests_ca_bundle": env_vars.get("REQUESTS_CA_BUNDLE"),
        }),
    }
}

fn validate_proxy_url(key: &str, raw: &str) -> Result<(), (String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if url_has_embedded_credentials(trimmed) {
        return Err((
            "embedded_url_credentials".to_string(),
            format!("Refused `{key}` with embedded `user:pass@` credentials."),
        ));
    }
    if check_ssrf_metadata_url(trimmed).is_some() {
        return Err((
            "ssrf_metadata_blocked".to_string(),
            format!("Refused `{key}` targeting link-local/metadata SSRF address."),
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        (
            "invalid_proxy_url".to_string(),
            format!(
                "Invalid URL `{}` for `{key}`.",
                sanitize_url_for_display(trimmed)
            ),
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https" | "socks5" | "socks5h")
        || parsed.host_str().is_none()
    {
        return Err((
            "invalid_proxy_url".to_string(),
            format!(
                "Proxy `{key}` must use `http://`, `https://`, `socks5://`, or `socks5h://` with a host."
            ),
        ));
    }
    Ok(())
}

fn validate_ca_path(key: &str, raw: &str, expect_dir: bool) -> Result<(), (String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let path = Path::new(trimmed);
    let meta = std::fs::symlink_metadata(path).map_err(|e| {
        (
            "broken_ssl_cert_path".to_string(),
            format!("`{key}` path `{trimmed}` does not exist or cannot be inspected ({e})."),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err((
            "symlink_ca_cert_blocked".to_string(),
            format!("Refused symlinked TLS CA path `{trimmed}` for `{key}`."),
        ));
    }
    if expect_dir {
        if !meta.is_dir() {
            return Err((
                "broken_ssl_cert_path".to_string(),
                format!("`{key}` path `{trimmed}` is not a directory."),
            ));
        }
        std::fs::read_dir(path).map_err(|e| {
            (
                "broken_ssl_cert_path".to_string(),
                format!("`{key}` directory `{trimmed}` is not readable ({e})."),
            )
        })?;
    } else {
        if !meta.is_file() {
            return Err((
                "broken_ssl_cert_path".to_string(),
                format!("`{key}` path `{trimmed}` is not a regular file."),
            ));
        }
        std::fs::File::open(path).map_err(|e| {
            (
                "broken_ssl_cert_path".to_string(),
                format!("`{key}` file `{trimmed}` is not readable ({e})."),
            )
        })?;
    }
    Ok(())
}

pub fn set_proxy(req: &AccessSetRequest) -> AccessReport {
    let mut env_vars = req.env_override.clone().unwrap_or_default();
    if req.env_override.is_none() {
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "REQUESTS_CA_BUNDLE",
        ] {
            if let Ok(v) = std::env::var(key) {
                if !v.trim().is_empty() {
                    env_vars.insert(key.to_string(), v);
                }
            }
        }
    }

    let mut applied_updates: BTreeMap<String, String> = BTreeMap::new();
    let mut apply_pair = |k: &str, v: Option<&String>| {
        if let Some(val) = v {
            let trimmed = val.trim().to_string();
            if trimmed.is_empty() {
                env_vars.remove(k);
            } else {
                env_vars.insert(k.to_string(), trimmed.clone());
            }
            applied_updates.insert(k.to_string(), trimmed);
        }
    };

    apply_pair("HTTP_PROXY", req.http_proxy.as_ref());
    apply_pair("HTTPS_PROXY", req.https_proxy.as_ref());
    apply_pair("ALL_PROXY", req.all_proxy.as_ref());
    apply_pair("NO_PROXY", req.no_proxy.as_ref());
    apply_pair("SSL_CERT_FILE", req.ssl_cert_file.as_ref());
    apply_pair("SSL_CERT_DIR", req.ssl_cert_dir.as_ref());
    apply_pair("REQUESTS_CA_BUNDLE", req.requests_ca_bundle.as_ref());

    // Also support tool-style `target` + `value` invocation (e.g. target="HTTPS_PROXY", value="...").
    let target_trim = req.target.trim();
    if !target_trim.is_empty() && !target_trim.eq_ignore_ascii_case("proxy") {
        let upper = target_trim.to_ascii_uppercase();
        if let Some(ref val) = req.value {
            let trimmed = val.trim().to_string();
            match upper.as_str() {
                "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY" | "SSL_CERT_FILE"
                | "SSL_CERT_DIR" | "REQUESTS_CA_BUNDLE" => {
                    if trimmed.is_empty() {
                        env_vars.remove(&upper);
                    } else {
                        env_vars.insert(upper.clone(), trimmed.clone());
                    }
                    applied_updates.insert(upper, trimmed);
                }
                _ => {
                    // Treat target as HTTPS_PROXY URL if it looks like a URL
                    if target_trim.contains("://") {
                        env_vars.insert("HTTPS_PROXY".to_string(), target_trim.to_string());
                        applied_updates.insert("HTTPS_PROXY".to_string(), target_trim.to_string());
                    } else {
                        return AccessReport {
                            ok: false,
                            kind: AccessKind::Proxy,
                            status: AccessStatus::Misconfigured,
                            action_taken: format!(
                                "Unknown proxy/TLS target `{target_trim}`; expected `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, or `REQUESTS_CA_BUNDLE`."
                            ),
                            guardrails_triggered: vec!["invalid_proxy_target".to_string()],
                            remediation: vec![
                                "Pass `--http-proxy`, `--https-proxy`, `--no-proxy`, or target `HTTPS_PROXY`/`NO_PROXY`/`SSL_CERT_FILE`."
                                    .to_string(),
                            ],
                            checks: Vec::new(),
                            details: serde_json::Value::Null,
                        };
                    }
                }
            }
        } else if target_trim.contains("://") {
            env_vars.insert("HTTPS_PROXY".to_string(), target_trim.to_string());
            applied_updates.insert("HTTPS_PROXY".to_string(), target_trim.to_string());
        } else if target_trim.eq_ignore_ascii_case("clear")
            || target_trim.eq_ignore_ascii_case("unset")
        {
            for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
                env_vars.remove(k);
                applied_updates.insert(k.to_string(), String::new());
            }
        } else if target_trim.contains("127.0.0.1")
            || target_trim.contains("localhost")
            || target_trim.contains("::1")
        {
            env_vars.insert("NO_PROXY".to_string(), target_trim.to_string());
            applied_updates.insert("NO_PROXY".to_string(), target_trim.to_string());
        }
    }

    let mut guardrails = Vec::new();
    let mut errors = Vec::new();

    for key in PROXY_KEYS {
        if let Some(val) = env_vars.get(*key) {
            if let Err((code, msg)) = validate_proxy_url(key, val) {
                if !guardrails.contains(&code) {
                    guardrails.push(code);
                }
                errors.push(msg);
            }
        }
    }

    for &(key, expect_dir) in TLS_KEYS {
        if let Some(val) = env_vars.get(key) {
            if let Err((code, msg)) = validate_ca_path(key, val, expect_dir) {
                if !guardrails.contains(&code) {
                    guardrails.push(code);
                }
                errors.push(msg);
            }
        }
    }

    if !guardrails.is_empty() {
        return AccessReport {
            ok: false,
            kind: AccessKind::Proxy,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: errors.join(" "),
            guardrails_triggered: guardrails,
            remediation: vec![
                "Fix the invalid/unsafe proxy URL or CA bundle path and re-run without embedded credentials or symlinks."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "persisted": false,
            }),
        };
    }

    if has_proxy_localhost_trap(&env_vars) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Proxy,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: "Refused proxy configuration without loopback bypass in `NO_PROXY` (would route `127.0.0.1`/`localhost` through proxy).".to_string(),
            guardrails_triggered: vec!["proxy_localhost_trap".to_string()],
            remediation: vec![
                "export NO_PROXY=\"127.0.0.1,localhost,::1\"".to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "persisted": false,
                "recommended_no_proxy": "127.0.0.1,localhost,::1",
            }),
        };
    }

    let mut export_lines = Vec::new();
    for (k, v) in &applied_updates {
        if v.is_empty() {
            export_lines.push(format!("unset {k}"));
        } else {
            let safe_v = if is_proxy_key(k) {
                sanitize_url_for_display(v)
            } else {
                v.clone()
            };
            export_lines.push(format!("export {k}=\"{safe_v}\""));
        }
    }
    if req.allow_plaintext_remote {
        export_lines.push("export SELFWARE_ALLOW_PLAINTEXT_REMOTE=\"1\"".to_string());
    }
    if export_lines.is_empty() {
        export_lines.push("export NO_PROXY=\"127.0.0.1,localhost,::1\"".to_string());
    }

    let status = if req.apply {
        AccessStatus::Applied
    } else {
        AccessStatus::DryRunPlanned
    };
    let action_taken = if req.apply {
        format!(
            "Validated proxy/TLS configuration ({} setting(s)); apply shell exports in your environment.",
            applied_updates.len()
        )
    } else {
        format!(
            "Dry-run: validated proxy/TLS configuration ({} setting(s)).",
            applied_updates.len()
        )
    };

    let sanitized_updates: BTreeMap<String, String> = applied_updates
        .into_iter()
        .map(|(k, v)| {
            let sv = if is_proxy_key(&k) {
                sanitize_url_for_display(&v)
            } else {
                v
            };
            (k, sv)
        })
        .collect();

    AccessReport {
        ok: true,
        kind: AccessKind::Proxy,
        status,
        action_taken,
        guardrails_triggered: Vec::new(),
        remediation: export_lines,
        checks: Vec::new(),
        details: serde_json::json!({
            "updates": sanitized_updates,
            "allow_plaintext_remote": req.allow_plaintext_remote,
            "persisted": false,
            "note": "Subprocess cannot mutate parent shell environment; run the returned export lines in your shell.",
        }),
    }
}

fn is_proxy_key(k: &str) -> bool {
    PROXY_KEYS.iter().any(|p| p.eq_ignore_ascii_case(k))
}
