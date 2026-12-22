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

pub fn set_proxy(req: &AccessSetRequest, ctx: &super::AccessConfigContext) -> AccessReport {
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

    let tls_source = if applied_updates.is_empty() {
        &env_vars
    } else {
        &applied_updates
    };
    for &(key, expect_dir) in TLS_KEYS {
        if let Some(val) = tls_source.get(key) {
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

    let sanitized_updates: BTreeMap<String, String> = applied_updates
        .iter()
        .map(|(k, v)| {
            let sv = if is_proxy_key(k) {
                sanitize_url_for_display(v)
            } else {
                v.clone()
            };
            (k.clone(), sv)
        })
        .collect();

    let mut persisted_path: Option<String> = None;
    let (ok, status, action_taken, applied, persisted) = if !req.apply {
        (
            true,
            AccessStatus::DryRunPlanned,
            format!(
                "Dry-run: validated proxy/TLS configuration ({} setting(s)).",
                applied_updates.len()
            ),
            false,
            false,
        )
    } else if req.simulated {
        (
            false,
            AccessStatus::SimulatedNoOp,
            format!(
                "Simulated mode no-op: validated proxy/TLS configuration ({} setting(s)), nothing persisted.",
                applied_updates.len()
            ),
            false,
            false,
        )
    } else {
        let backing_cfg = req
            .config_path
            .clone()
            .unwrap_or_else(|| ctx.cwd.join("selfware.toml"));
        let backing_valid = std::fs::symlink_metadata(&backing_cfg)
            .map(|m| m.is_file() && !m.file_type().is_symlink())
            .unwrap_or(false);
        if !backing_valid {
            (
                false,
                AccessStatus::Unapplied,
                format!(
                    "Validated proxy/TLS configuration ({} setting(s)), but no regular workspace `selfware.toml` exists at `{}` to back a persisted proxy profile (and a subprocess cannot mutate parent shell env); export the returned variables in your shell or initialize `selfware.toml` first.",
                    applied_updates.len(),
                    backing_cfg.display()
                ),
                false,
                false,
            )
        } else {
            let base_dir = backing_cfg
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(&ctx.cwd);
            match persist_proxy_profile_atomically(
                base_dir,
                &sanitized_updates,
                req.allow_plaintext_remote,
            ) {
                Ok(saved_path) => {
                    let disp = saved_path.display().to_string();
                    persisted_path = Some(disp.clone());
                    (
                        true,
                        AccessStatus::Applied,
                        format!(
                            "Persisted validated proxy/TLS configuration ({} setting(s)) to `{disp}`.",
                            applied_updates.len()
                        ),
                        true,
                        true,
                    )
                }
                Err(err) => (
                    false,
                    AccessStatus::Unapplied,
                    format!(
                        "Validated proxy/TLS configuration ({} setting(s)), but failed to persist proxy profile: {err}",
                        applied_updates.len()
                    ),
                    false,
                    false,
                ),
            }
        }
    };

    AccessReport {
        ok,
        kind: AccessKind::Proxy,
        status,
        action_taken,
        guardrails_triggered: Vec::new(),
        remediation: export_lines.clone(),
        checks: Vec::new(),
        details: serde_json::json!({
            "updates": sanitized_updates,
            "shell_exports": export_lines,
            "allow_plaintext_remote": req.allow_plaintext_remote,
            "applied": applied,
            "persisted": persisted,
            "persisted_path": persisted_path,
            "simulated": req.simulated,
            "dry_run": !req.apply,
            "note": "Persisted to `.selfware/proxy_env.json`; also run the returned export lines to apply immediately in an active parent shell.",
        }),
    }
}

fn persist_proxy_profile_atomically(
    base_dir: &std::path::Path,
    sanitized_updates: &BTreeMap<String, String>,
    allow_plaintext_remote: bool,
) -> std::result::Result<std::path::PathBuf, String> {
    use std::io::Write as _;

    let base_meta = std::fs::symlink_metadata(base_dir)
        .map_err(|e| format!("base directory `{}` unavailable ({e})", base_dir.display()))?;
    if base_meta.file_type().is_symlink() || !base_meta.is_dir() {
        return Err(format!(
            "base directory `{}` must be a real non-symlink directory",
            base_dir.display()
        ));
    }

    let sw_dir = base_dir.join(".selfware");
    if let Ok(meta) = std::fs::symlink_metadata(&sw_dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!(
                "`{}` must be a real non-symlink directory",
                sw_dir.display()
            ));
        }
    } else {
        std::fs::create_dir(&sw_dir)
            .map_err(|e| format!("could not create `{}` ({e})", sw_dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&sw_dir, std::fs::Permissions::from_mode(0o700));
        }
    }

    let target = sw_dir.join("proxy_env.json");
    let mut merged_env: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(meta) = std::fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "`{}` must be a regular non-symlink file",
                target.display()
            ));
        }
        if let Ok(raw) = std::fs::read_to_string(&target) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(obj) = val.get("env").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            merged_env.insert(k.clone(), s.to_string());
                        }
                    }
                }
            }
        }
    }

    for (k, v) in sanitized_updates {
        if v.is_empty() {
            merged_env.remove(k);
        } else {
            merged_env.insert(k.clone(), v.clone());
        }
    }

    let payload = serde_json::json!({
        "schema_version": 1,
        "env": merged_env,
        "allow_plaintext_remote": allow_plaintext_remote,
    });
    let bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("failed to serialize proxy profile ({e})"))?;

    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = sw_dir.join(format!(
        ".proxy_env.json.tmp.{}.{}",
        std::process::id(),
        nonce
    ));

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to open temp file `{}` ({e})", tmp_path.display()))?;
    if let Err(e) = file
        .write_all(&bytes)
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to write `{}` ({e})", tmp_path.display()));
    }
    drop(file);

    if let Err(e) = std::fs::rename(&tmp_path, &target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to promote `{}` -> `{}` ({e})",
            tmp_path.display(),
            target.display()
        ));
    }
    Ok(target)
}

fn is_proxy_key(k: &str) -> bool {
    PROXY_KEYS.iter().any(|p| p.eq_ignore_ascii_case(k))
}
