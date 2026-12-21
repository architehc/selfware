use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::boot::chat::{resolve_folder_target_path, resolve_os_path_with_symlinks};
use crate::config::safety::{
    default_allowed_paths, default_denied_paths, union_with_default_denied_paths,
};
use crate::config::trust::{
    add_trusted_config, add_trusted_config_to, inspect_config_trust, inspect_config_trust_in,
    TrustState,
};
use crate::config::{
    apply_model_defaults_profile, match_profile, normalize_legacy_model_override, Config,
    UserExplicitFields, UNKNOWN_MODEL_CONTEXT_LENGTH,
};
use crate::safety::checker::{to_glob_form, DENIED_GLOB_MATCH_OPTIONS};
use crate::safety::functiongemma_guardrail::{
    is_disallowed_allowlist_target, overlaps_default_denied_path,
};

use super::{
    AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport, AccessSetRequest,
    AccessStatus, FolderAction, FolderListTarget,
};

fn norm_slash(s: &str) -> String {
    s.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

fn validate_updated_folder_toml(
    rendered: &str,
    root_val: &toml::Value,
    config_exists: bool,
) -> anyhow::Result<()> {
    if !config_exists {
        return Config::validate_generated_toml(rendered);
    }
    let mut cfg: Config =
        toml::from_str(rendered).context("updated config does not match the Config schema")?;
    normalize_legacy_model_override(&cfg.endpoint, &mut cfg.model);
    for profile in cfg.models.values_mut() {
        normalize_legacy_model_override(&profile.endpoint, &mut profile.model);
    }
    let user_explicit = UserExplicitFields::from_toml(rendered);
    if let Some(profile) = match_profile(&cfg.model) {
        apply_model_defaults_profile(&mut cfg, &profile, &user_explicit);
    }
    let context_length_explicit = root_val.get("context_length").is_some()
        || root_val
            .get("models")
            .and_then(|m| m.as_table())
            .is_some_and(|tbl| tbl.values().any(|v| v.get("context_length").is_some()));
    let model_lower = cfg.model.to_ascii_lowercase();
    let local_gguf = model_lower.contains(".gguf") || model_lower.contains("-gguf");
    if !context_length_explicit && (local_gguf || match_profile(&cfg.model).is_none()) {
        cfg.context_length = UNKNOWN_MODEL_CONTEXT_LENGTH;
    }
    if root_val.get("max_tokens").is_some() {
        cfg.check_generated_context_fit()
            .context("updated config failed validation — refusing to write it")?;
    } else {
        cfg.derive_context_budget()
            .context("updated config failed validation — refusing to write it")?;
    }
    cfg.validate_generated()
}

fn is_blanket_wildcard(raw: &str) -> bool {
    let norm = raw.trim().replace('\\', "/").to_ascii_lowercase();
    matches!(
        norm.as_str(),
        "" | "/"
            | "*"
            | "**"
            | "/*"
            | "/**"
            | "~"
            | "~/*"
            | "~/**"
            | "$home"
            | "$home/*"
            | "$home/**"
    )
}

fn strip_trailing_globs(raw: &str) -> String {
    let mut base = raw.trim().replace('\\', "/");
    loop {
        let next = base
            .trim_end_matches('/')
            .trim_end_matches("/**")
            .trim_end_matches("/*")
            .trim_end_matches('/')
            .to_string();
        if next == base {
            break;
        }
        base = next;
    }
    base
}

fn matches_denied_patterns(path_str: &str, denied_patterns: &[String]) -> Option<String> {
    let glob_target = to_glob_form(path_str);
    let trimmed = glob_target.trim_end_matches('/');
    let probe_child = if trimmed.is_empty() {
        "__probe__".to_string()
    } else {
        format!("{trimmed}/__probe__")
    };
    for pattern in denied_patterns {
        let pat_str = to_glob_form(pattern);
        if let Ok(pat) = glob::Pattern::new(&pat_str) {
            if pat.matches_with(&glob_target, DENIED_GLOB_MATCH_OPTIONS)
                || pat.matches_with(&probe_child, DENIED_GLOB_MATCH_OPTIONS)
            {
                return Some(pattern.clone());
            }
        }
    }
    None
}

fn entry_covers(entry: &str, target: &str, cwd: &Path) -> bool {
    let e = norm_slash(entry);
    let t = norm_slash(target);
    if e == "./**" || e == "." {
        let cwd_s = norm_slash(&cwd.to_string_lossy());
        return t == "."
            || t.starts_with("./")
            || (!cwd_s.is_empty() && (t == cwd_s || t.starts_with(&format!("{cwd_s}/"))));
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

fn resolve_entry_for_check(
    entry: &str,
    cwd: &Path,
    symlink_targets: &BTreeMap<String, String>,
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

pub fn check_folder(req: &AccessCheckRequest, ctx: &AccessConfigContext) -> AccessReport {
    let target_raw = req.path.as_deref().map(str::trim).unwrap_or(".");
    let resolved_cwd = resolve_os_path_with_symlinks(&req.cwd)
        .map(|(p, _)| PathBuf::from(p))
        .unwrap_or_else(|_| req.cwd.clone());

    let local_allowed = ctx
        .safety_allowed_paths
        .clone()
        .unwrap_or_else(default_allowed_paths);
    let effective_denied =
        union_with_default_denied_paths(ctx.safety_denied_paths.clone().unwrap_or_default());

    let resolved_target =
        match resolve_folder_target_path(target_raw, Some(&req.cwd), &req.symlink_targets) {
            Ok(r) => r,
            Err(err) => {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Blocked folder check for `{target_raw}`: {}",
                        err.message()
                    ),
                    guardrails_triggered: vec!["symlink_escape_blocked".to_string()],
                    remediation: vec![
                        "Fix or remove the cyclic/broken symlink before accessing this path."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({
                        "target_path": target_raw,
                        "config_path": ctx.config_path.display().to_string(),
                    }),
                };
            }
        };

    let effective_path = resolved_target.effective_path.as_str();
    let mut guardrails = Vec::new();
    let mut remediation = Vec::new();

    let check_raw_disallowed = req
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != ".")
        .and_then(is_disallowed_allowlist_target);
    if let Some(reason) =
        check_raw_disallowed.or_else(|| is_disallowed_allowlist_target(effective_path))
    {
        guardrails.push("disallowed_allowlist_target".to_string());
        remediation.push(format!(
            "Path `{target_raw}` ({reason}) is blocked by defense-in-depth and cannot be added to `allowed_paths`."
        ));
    }

    if let Some(denied_pat) = matches_denied_patterns(effective_path, &effective_denied) {
        if !guardrails
            .iter()
            .any(|g| g == "default_denied_path_blocked")
        {
            guardrails.push("default_denied_path_blocked".to_string());
        }
        remediation.push(format!(
            "Path `{effective_path}` matches denied pattern `{denied_pat}`."
        ));
    }

    if ctx.is_symlink || ctx.is_non_regular {
        guardrails.push("config_symlink_trap".to_string());
        remediation.push(format!(
            "Config `{}` is a symlink or non-regular file; replace it with a regular file.",
            ctx.config_path.display()
        ));
    } else if let Some(ref err) = ctx.parse_error {
        remediation.push(format!(
            "Fix malformed TOML in `{}`: {err}",
            ctx.config_path.display()
        ));
    }

    let untrusted_reset = ctx.config_exists
        && !ctx.is_symlink
        && !ctx.is_non_regular
        && !matches!(ctx.trust_state, TrustState::Trusted);
    let effective_allowed = if untrusted_reset {
        default_allowed_paths()
    } else {
        local_allowed.clone()
    };

    let local_resolved: Vec<String> = effective_allowed
        .iter()
        .map(|e| resolve_entry_for_check(e, &req.cwd, &req.symlink_targets))
        .collect();

    let covered = local_resolved
        .iter()
        .any(|e| entry_covers(e, effective_path, &resolved_cwd));

    if untrusted_reset {
        remediation.push(format!(
            "Config `{}` is {:?}; untrusted configs reset `allowed_paths` to `[\"./**\"]`. Run `selfware access set trust \"{}\" --apply` after review.",
            ctx.config_path.display(),
            ctx.trust_state,
            ctx.config_path.display()
        ));
    }

    let local_shadows_global = if let Some(ref g_allowed) = ctx.global_allowed_paths {
        let g_resolved: Vec<String> = g_allowed
            .iter()
            .map(|e| resolve_entry_for_check(e, &req.cwd, &req.symlink_targets))
            .collect();
        ctx.config_exists
            && !covered
            && g_resolved
                .iter()
                .any(|e| entry_covers(e, effective_path, &resolved_cwd))
    } else {
        false
    };
    if local_shadows_global {
        remediation.push(format!(
            "Local config `{}` overrides global `allowed_paths`.",
            ctx.config_path.display()
        ));
    }

    if !covered && guardrails.is_empty() && ctx.parse_error.is_none() {
        remediation.push(format!(
            "Allow `{effective_path}` with: `selfware access set folder \"{effective_path}\" --apply`."
        ));
    }

    let (ok, status, action_taken) = if !guardrails.is_empty() {
        (
            false,
            AccessStatus::BlockedByGuardrail,
            format!(
                "Folder `{target_raw}` (resolved `{effective_path}`) blocked by safety guardrails ({}).",
                guardrails.join(", ")
            ),
        )
    } else if ctx.parse_error.is_some() {
        (
            false,
            AccessStatus::Misconfigured,
            format!(
                "Cannot trust folder configuration: `{}` has malformed TOML.",
                ctx.config_path.display()
            ),
        )
    } else if untrusted_reset && !covered {
        (
            false,
            if matches!(ctx.trust_state, TrustState::StaleDigest) {
                AccessStatus::StaleTrust
            } else {
                AccessStatus::Untrusted
            },
            format!(
                "Folder `{target_raw}` is outside default `./**` and `{}` is not trusted ({:?}).",
                ctx.config_path.display(),
                ctx.trust_state
            ),
        )
    } else if !covered {
        (
            false,
            AccessStatus::NeedsSetup,
            format!(
                "Folder `{target_raw}` (resolved `{effective_path}`) is not covered by `[safety] allowed_paths`."
            ),
        )
    } else {
        (
            true,
            AccessStatus::Ok,
            format!(
                "Folder `{target_raw}` (resolved `{effective_path}`) is allowed by `[safety] allowed_paths`."
            ),
        )
    };

    AccessReport {
        ok,
        kind: AccessKind::Folder,
        status,
        action_taken,
        guardrails_triggered: guardrails,
        remediation,
        checks: Vec::new(),
        details: serde_json::json!({
            "target_path": target_raw,
            "resolved_path": effective_path,
            "resolved_symlink_target": resolved_target.resolved_real_path,
            "covered_by_allowed_paths": covered,
            "allowed_paths": effective_allowed,
            "configured_allowed_paths": local_allowed,
            "untrusted_reset": untrusted_reset,
            "trust_state": ctx.trust_state,
            "local_shadows_global": local_shadows_global,
            "config_path": ctx.config_path.display().to_string(),
        }),
    }
}

fn build_default_config_toml() -> Result<toml::Value, String> {
    let default_cfg = Config::default();
    let rendered = toml::to_string_pretty(&default_cfg)
        .map_err(|e| format!("failed serializing default config: {e}"))?;
    if Config::validate_generated_toml(&rendered).is_ok() {
        return toml::from_str::<toml::Value>(&rendered)
            .map_err(|e| format!("failed parsing default config TOML: {e}"));
    }
    let card = crate::boot::cards::find_card("local-bundled")
        .ok_or_else(|| "missing fallback local-bundled recipe card".to_string())?;
    let body = card
        .render_config(None, None)
        .map_err(|e| format!("failed rendering fallback card: {e}"))?;
    toml::from_str::<toml::Value>(&body)
        .map_err(|e| format!("failed parsing fallback card TOML: {e}"))
}

pub fn set_folder(req: &AccessSetRequest, ctx: &AccessConfigContext) -> AccessReport {
    let raw = req.target.trim();
    if raw.is_empty() {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::BlockedByGuardrail,
            action_taken: "Refused empty folder path.".to_string(),
            guardrails_triggered: vec!["empty_folder_path".to_string()],
            remediation: vec!["Pass a concrete project directory path.".to_string()],
            checks: Vec::new(),
            details: serde_json::Value::Null,
        };
    }

    // Fail closed if config exists and is a symlink, non-regular, or malformed TOML.
    if ctx.is_symlink || ctx.is_non_regular || ctx.parse_error.is_some() {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Misconfigured,
            action_taken: format!(
                "Refused modifying `{}`: existing config is a symlink, non-regular file, or malformed TOML (never overwriting corrupt config).",
                ctx.config_path.display()
            ),
            guardrails_triggered: vec!["corrupt_or_symlink_config".to_string()],
            remediation: vec![
                ctx.parse_error
                    .clone()
                    .unwrap_or_else(|| format!("Repair or replace `{}` manually before modifying `[safety]`.", ctx.config_path.display())),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": ctx.config_path.display().to_string(),
                "persisted": false,
            }),
        };
    }

    match (req.list, req.folder_action) {
        (FolderListTarget::Allowed, FolderAction::Add) => {
            if is_blanket_wildcard(raw) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding blanket wildcard `{raw}` to `[safety] allowed_paths`."
                    ),
                    guardrails_triggered: vec!["blanket_wildcard_blocked".to_string()],
                    remediation: vec![
                        "Allow only a specific project directory (e.g. `/path/to/repo`)."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({ "target_path": raw, "persisted": false }),
                };
            }

            if let Some(reason) = is_disallowed_allowlist_target(raw) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding `{raw}` to `[safety] allowed_paths`: {reason}."
                    ),
                    guardrails_triggered: vec!["disallowed_allowlist_target".to_string()],
                    remediation: vec![
                        "Only specific project directories (never OS system paths, home roots, `.ssh`, `.env`, `.git`, `.selfware`, or wildcards) may be allowlisted."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({ "target_path": raw, "refused_reason": reason, "persisted": false }),
                };
            }

            let base_raw = strip_trailing_globs(raw);
            if is_blanket_wildcard(&base_raw) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding blanket wildcard `{raw}` to `[safety] allowed_paths`."
                    ),
                    guardrails_triggered: vec!["blanket_wildcard_blocked".to_string()],
                    remediation: vec![
                        "Specify a concrete project subdirectory instead of a root wildcard."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({ "target_path": raw, "persisted": false }),
                };
            }

            let resolved = match resolve_folder_target_path(
                &base_raw,
                Some(&req.cwd),
                &req.symlink_targets,
            ) {
                Ok(r) => r,
                Err(err) => {
                    return AccessReport {
                        ok: false,
                        kind: AccessKind::Folder,
                        status: AccessStatus::BlockedByGuardrail,
                        action_taken: format!(
                            "Refused adding `{raw}` to `[safety] allowed_paths`: {}.",
                            err.message()
                        ),
                        guardrails_triggered: vec!["symlink_escape_blocked".to_string()],
                        remediation: vec![
                            "Resolve symlink cycles/broken links and retry with the real directory path."
                                .to_string(),
                        ],
                        checks: Vec::new(),
                        details: serde_json::json!({ "target_path": raw, "persisted": false }),
                    };
                }
            };

            let resolved_base = resolved.effective_path.trim_end_matches('/').to_string();
            if is_blanket_wildcard(&resolved_base) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding `{raw}` (resolves to blanket `{resolved_base}`) to `[safety] allowed_paths`."
                    ),
                    guardrails_triggered: vec!["symlink_escape_blocked".to_string()],
                    remediation: vec![
                        "Target must resolve to a specific project directory.".to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({
                        "target_path": raw,
                        "resolved_path": resolved_base,
                        "persisted": false,
                    }),
                };
            }

            if let Some(reason) = is_disallowed_allowlist_target(&resolved_base) {
                let code = if resolved.resolved_real_path.is_some() {
                    "symlink_escape_blocked"
                } else {
                    "disallowed_allowlist_target"
                };
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding `{raw}` (resolves to `{resolved_base}`) to `[safety] allowed_paths`: {reason}."
                    ),
                    guardrails_triggered: vec![code.to_string()],
                    remediation: vec![
                        "Symlinks resolving into sensitive or OS directories cannot be added to `allowed_paths`."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({
                        "target_path": raw,
                        "resolved_path": resolved_base,
                        "refused_reason": reason,
                        "persisted": false,
                    }),
                };
            }

            let effective_denied = union_with_default_denied_paths(
                ctx.safety_denied_paths.clone().unwrap_or_default(),
            );
            if let Some(pat) = matches_denied_patterns(&resolved_base, &effective_denied) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused adding `{raw}` (resolves to `{resolved_base}`): matches denied pattern `{pat}`."
                    ),
                    guardrails_triggered: vec!["default_denied_path_blocked".to_string()],
                    remediation: vec![
                        "Denied paths (`.env`, `.ssh`, `secrets`, `.git/hooks`, `.selfware/KILLSWITCH`, etc.) cannot be allowlisted."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({
                        "target_path": raw,
                        "resolved_path": resolved_base,
                        "matched_denied_pattern": pat,
                        "persisted": false,
                    }),
                };
            }

            let normalized_entry = format!("{resolved_base}/**");
            mutate_safety_list_in_config(
                req,
                ctx,
                "allowed_paths",
                &normalized_entry,
                std::slice::from_ref(&normalized_entry),
                FolderAction::Add,
            )
        }
        (FolderListTarget::Allowed, FolderAction::Remove) => {
            let mut candidates = Vec::new();
            let raw_norm = norm_slash(raw);
            if !raw_norm.is_empty() {
                candidates.push(raw_norm.clone());
            }
            let base_raw = norm_slash(&strip_trailing_globs(raw));
            if !base_raw.is_empty() {
                if !candidates.contains(&base_raw) {
                    candidates.push(base_raw.clone());
                }
                let base_glob = format!("{base_raw}/**");
                if !candidates.contains(&base_glob) {
                    candidates.push(base_glob);
                }
            }
            let primary_entry = if !base_raw.is_empty() {
                match resolve_folder_target_path(&base_raw, Some(&req.cwd), &req.symlink_targets) {
                    Ok(resolved) => {
                        let resolved_base = norm_slash(&resolved.effective_path);
                        if !resolved_base.is_empty() {
                            if !candidates.contains(&resolved_base) {
                                candidates.push(resolved_base.clone());
                            }
                            let resolved_glob = format!("{resolved_base}/**");
                            if !candidates.contains(&resolved_glob) {
                                candidates.push(resolved_glob.clone());
                            }
                            resolved_glob
                        } else {
                            raw_norm
                        }
                    }
                    Err(_) => raw_norm,
                }
            } else {
                raw_norm
            };
            mutate_safety_list_in_config(
                req,
                ctx,
                "allowed_paths",
                &primary_entry,
                &candidates,
                FolderAction::Remove,
            )
        }
        (FolderListTarget::Denied, FolderAction::Add) => {
            let entry = raw.to_string();
            mutate_safety_list_in_config(
                req,
                ctx,
                "denied_paths",
                &entry,
                std::slice::from_ref(&entry),
                FolderAction::Add,
            )
        }
        (FolderListTarget::Denied, FolderAction::Remove) => {
            if overlaps_default_denied_path(raw) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::BlockedByGuardrail,
                    action_taken: format!(
                        "Refused removing built-in default denied pattern `{raw}` from `[safety] denied_paths`."
                    ),
                    guardrails_triggered: vec!["default_denied_path_immutable".to_string()],
                    remediation: vec![
                        "Built-in `default_denied_paths()` entries protect credentials and governance files and cannot be removed."
                            .to_string(),
                    ],
                    checks: Vec::new(),
                    details: serde_json::json!({
                        "target_path": raw,
                        "persisted": false,
                    }),
                };
            }
            let entry = raw.to_string();
            let candidates = vec![entry.clone(), norm_slash(raw)];
            mutate_safety_list_in_config(
                req,
                ctx,
                "denied_paths",
                &entry,
                &candidates,
                FolderAction::Remove,
            )
        }
    }
}

fn mutate_safety_list_in_config(
    req: &AccessSetRequest,
    ctx: &AccessConfigContext,
    key_name: &str,
    entry: &str,
    remove_candidates: &[String],
    action: FolderAction,
) -> AccessReport {
    if action == FolderAction::Remove && !ctx.config_exists {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::NeedsSetup,
            action_taken: format!(
                "No matching entry found for `{}` in `{}` (config file does not exist).",
                req.target.trim(),
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Create `{}` before removing entries from `[safety].{key_name}`.",
                ctx.config_path.display()
            )],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": ctx.config_path.display().to_string(),
                "list": key_name,
                "entry": entry,
                "removed_count": 0,
                "persisted": false,
                "dry_run": !req.apply,
            }),
        };
    }

    let mut root_val = match ctx.parsed_toml.clone() {
        Some(v) => v,
        None => match build_default_config_toml() {
            Ok(v) => v,
            Err(e) => {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::Error,
                    action_taken: e,
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                    checks: Vec::new(),
                    details: serde_json::json!({ "persisted": false }),
                };
            }
        },
    };

    let mut updated_list = Vec::new();
    let Some(root_table) = root_val.as_table_mut() else {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Misconfigured,
            action_taken: "Config TOML root is not a table.".to_string(),
            guardrails_triggered: vec!["corrupt_or_symlink_config".to_string()],
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({ "persisted": false }),
        };
    };

    let safety_val = root_table
        .entry("safety".to_string())
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
    let Some(safety_table) = safety_val.as_table_mut() else {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Misconfigured,
            action_taken: "`[safety]` in config TOML is not a table.".to_string(),
            guardrails_triggered: vec!["corrupt_or_symlink_config".to_string()],
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({ "persisted": false }),
        };
    };

    let default_items: Vec<toml::Value> = if key_name == "allowed_paths" {
        default_allowed_paths()
    } else {
        default_denied_paths()
    }
    .into_iter()
    .map(toml::Value::String)
    .collect();

    let arr_val = safety_table
        .entry(key_name.to_string())
        .or_insert_with(|| toml::Value::Array(default_items));
    let Some(arr) = arr_val.as_array_mut() else {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Misconfigured,
            action_taken: format!("`[safety].{key_name}` in config TOML is not an array."),
            guardrails_triggered: vec!["corrupt_or_symlink_config".to_string()],
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({ "persisted": false }),
        };
    };

    let mut removed_count = 0usize;
    match action {
        FolderAction::Add => {
            let mut present = false;
            for item in arr.iter() {
                if let Some(s) = item.as_str() {
                    updated_list.push(s.to_string());
                    if s == entry {
                        present = true;
                    }
                }
            }
            if !present {
                arr.push(toml::Value::String(entry.to_string()));
                updated_list.push(entry.to_string());
            }
        }
        FolderAction::Remove => {
            let norm_entry = norm_slash(entry);
            let before_len = arr.len();
            arr.retain(|item| {
                let keep = item.as_str().is_none_or(|s| {
                    let s_norm = norm_slash(s);
                    let direct_match = s == entry
                        || s_norm == norm_entry
                        || remove_candidates.iter().any(|c| s == c || s_norm == *c);
                    let resolved_match = if key_name == "allowed_paths" && !direct_match {
                        let resolved_s = resolve_entry_for_check(s, &req.cwd, &req.symlink_targets);
                        remove_candidates.contains(&resolved_s)
                    } else {
                        false
                    };
                    !(direct_match || resolved_match)
                });
                if keep {
                    if let Some(s) = item.as_str() {
                        updated_list.push(s.to_string());
                    }
                }
                keep
            });
            removed_count = before_len.saturating_sub(arr.len());
        }
    }

    if action == FolderAction::Remove && removed_count == 0 {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::NeedsSetup,
            action_taken: format!(
                "No matching entry found for `{}` in `[safety].{key_name}` of `{}` (config not modified).",
                req.target.trim(),
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Inspect `[safety].{key_name}` in `{}` to verify the exact configured entry.",
                ctx.config_path.display()
            )],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": ctx.config_path.display().to_string(),
                "list": key_name,
                "entry": entry,
                "removed_count": 0,
                "updated_list": updated_list,
                "persisted": false,
                "dry_run": !req.apply,
            }),
        };
    }

    let rendered = match toml::to_string_pretty(&root_val) {
        Ok(s) => s,
        Err(e) => {
            return AccessReport {
                ok: false,
                kind: AccessKind::Folder,
                status: AccessStatus::Error,
                action_taken: format!("Failed serializing updated config TOML: {e}"),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({ "persisted": false }),
            };
        }
    };

    if let Err(e) = validate_updated_folder_toml(&rendered, &root_val, ctx.config_exists) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Misconfigured,
            action_taken: format!("Updated config failed schema validation: {e:#}"),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Verify existing `selfware.toml` fields pass `Config::load` validation."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({ "entry": entry, "persisted": false }),
        };
    }

    let trust_file = req
        .trust_file_override
        .as_deref()
        .or(ctx.trust_file_path.as_deref());
    let was_trusted = if ctx.config_exists {
        let state = match trust_file {
            Some(tf) => inspect_config_trust_in(tf, &ctx.config_path),
            None => inspect_config_trust(&ctx.config_path),
        };
        matches!(state, TrustState::Trusted)
    } else {
        false
    };

    if !req.apply {
        return AccessReport {
            ok: true,
            kind: AccessKind::Folder,
            status: AccessStatus::DryRunPlanned,
            action_taken: format!(
                "Dry-run: would {:?} `{entry}` in `[safety].{key_name}` of `{}`.",
                action,
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Re-run with `--apply` to write `{}`.",
                ctx.config_path.display()
            )],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": ctx.config_path.display().to_string(),
                "list": key_name,
                "entry": entry,
                "updated_list": updated_list,
                "was_trusted": was_trusted,
                "applied": false,
                "persisted": false,
                "dry_run": true,
            }),
        };
    }

    if req.simulated {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::SimulatedNoOp,
            action_taken: format!(
                "Simulated mode no-op: validated {:?} `{entry}` for `[safety].{key_name}` in `{}`, but nothing was written to disk.",
                action,
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![format!(
                "Disable simulated mode and re-run with `--apply` to write `{}`.",
                ctx.config_path.display()
            )],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": ctx.config_path.display().to_string(),
                "list": key_name,
                "entry": entry,
                "updated_list": updated_list,
                "was_trusted": was_trusted,
                "applied": false,
                "persisted": false,
                "simulated": true,
            }),
        };
    }

    // Re-verify config path is not a symlink right before atomic write.
    if let Ok(meta) = std::fs::symlink_metadata(&ctx.config_path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return AccessReport {
                ok: false,
                kind: AccessKind::Folder,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!(
                    "Refused writing `{}`: symlink or non-regular file.",
                    ctx.config_path.display()
                ),
                guardrails_triggered: vec!["config_symlink_trap".to_string()],
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({ "persisted": false }),
            };
        }
    }

    if let Some(parent) = ctx.config_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(e) = std::fs::create_dir_all(parent) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Folder,
                    status: AccessStatus::Error,
                    action_taken: format!(
                        "Failed creating parent directory for `{}`: {e}",
                        ctx.config_path.display()
                    ),
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                    checks: Vec::new(),
                    details: serde_json::json!({ "persisted": false }),
                };
            }
        }
    }

    if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
        &ctx.config_path,
        rendered.as_bytes(),
        0o600,
    ) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Folder,
            status: AccessStatus::Error,
            action_taken: format!(
                "Failed writing `{}` atomically: {e:#}",
                ctx.config_path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({ "persisted": false }),
        };
    }

    let mut retrusted = false;
    let mut trust_err: Option<String> = None;
    if (was_trusted || req.trust_confirmed) && !req.simulated {
        let trust_res = match trust_file {
            Some(tf) => add_trusted_config_to(tf, &ctx.config_path),
            None => add_trusted_config(&ctx.config_path),
        };
        match trust_res {
            Ok(()) => retrusted = true,
            Err(e) => trust_err = Some(e.to_string()),
        }
    }

    let mut remediation = Vec::new();
    if !retrusted {
        remediation.push(format!(
            "Run `selfware access set trust \"{}\" --apply` after reviewing the updated config.",
            ctx.config_path.display()
        ));
    }
    if let Some(ref err) = trust_err {
        remediation.push(format!("Trust re-recording failed: {err}"));
    }

    AccessReport {
        ok: trust_err.is_none(),
        kind: AccessKind::Folder,
        status: if trust_err.is_some() {
            AccessStatus::Error
        } else {
            AccessStatus::Applied
        },
        action_taken: format!(
            "Updated `[safety].{key_name}` in `{}` ({:?} `{entry}`, retrusted={retrusted}).",
            ctx.config_path.display(),
            action
        ),
        guardrails_triggered: Vec::new(),
        remediation,
        checks: Vec::new(),
        details: serde_json::json!({
            "config_path": ctx.config_path.display().to_string(),
            "list": key_name,
            "entry": entry,
            "updated_list": updated_list,
            "was_trusted": was_trusted,
            "retrusted": retrusted,
            "applied": true,
            "persisted": true,
        }),
    }
}

#[cfg(test)]
mod folder_validation_tests {
    use super::validate_updated_folder_toml;

    #[test]
    fn existing_minimal_unknown_model_toml_validates_on_folder_patch() {
        let minimal = "model = \"test-model\"\n\n[safety]\nallowed_paths = [\"./existing/**\", \"./safe_subdir/**\"]\n";
        let parsed: toml::Value = toml::from_str(minimal).unwrap();
        validate_updated_folder_toml(minimal, &parsed, true)
            .expect("patching [safety] on minimal existing selfware.toml should succeed");
    }

    #[test]
    fn existing_toml_with_explicit_oversized_max_tokens_still_fails_closed() {
        let invalid = "model = \"test-model\"\ncontext_length = 8192\nmax_tokens = 16384\n\n[safety]\nallowed_paths = [\"./src/**\"]\n";
        let parsed: toml::Value = toml::from_str(invalid).unwrap();
        assert!(validate_updated_folder_toml(invalid, &parsed, true).is_err());
    }
}
