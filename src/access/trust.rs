use std::path::PathBuf;

use crate::config::trust::{
    add_trusted_config, add_trusted_config_to, inspect_config_trust, inspect_config_trust_in,
    remove_trusted_config, remove_trusted_config_from, TrustState,
};

use super::{
    AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport, AccessSetRequest,
    AccessStatus,
};

fn resolve_trust_target(raw: Option<&str>, ctx: &AccessConfigContext) -> PathBuf {
    let candidate = match raw
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "trust")
    {
        Some(p) => {
            let pb = PathBuf::from(p);
            if pb.is_relative() {
                ctx.cwd.join(pb)
            } else {
                pb
            }
        }
        None => ctx.config_path.clone(),
    };
    if candidate.is_dir() {
        let joined = candidate.join("selfware.toml");
        if std::fs::symlink_metadata(&joined).is_ok() {
            return joined;
        }
    }
    candidate
}

pub fn check_trust(req: &AccessCheckRequest, ctx: &AccessConfigContext) -> AccessReport {
    let target = resolve_trust_target(req.path.as_deref(), ctx);
    let trust_file = req
        .trust_file_override
        .as_deref()
        .or(ctx.trust_file_path.as_deref());
    let state = match trust_file {
        Some(tf) => inspect_config_trust_in(tf, &target),
        None => inspect_config_trust(&target),
    };

    let (ok, status, guardrails, action_taken, remediation) = match state {
        TrustState::Trusted => (
            true,
            AccessStatus::Ok,
            Vec::new(),
            format!("Config `{}` is trusted (SHA-256 digest matches).", target.display()),
            Vec::new(),
        ),
        TrustState::Untrusted => (
            false,
            AccessStatus::Untrusted,
            Vec::new(),
            format!("Config `{}` is not trusted in `trusted_repos`.", target.display()),
            vec![format!(
                "Review `{}` and run `selfware access set trust \"{}\" --apply`.",
                target.display(),
                target.display()
            )],
        ),
        TrustState::StaleDigest => (
            false,
            AccessStatus::StaleTrust,
            Vec::new(),
            format!(
                "Config `{}` changed since trust was recorded (stale SHA-256 digest).",
                target.display()
            ),
            vec![format!(
                "Review `{}` and re-trust with `selfware access set trust \"{}\" --apply`.",
                target.display(),
                target.display()
            )],
        ),
        TrustState::MissingConfig => (
            false,
            AccessStatus::NeedsSetup,
            Vec::new(),
            format!("No config file at `{}` to trust.", target.display()),
            vec![format!(
                "Create `{}` first (e.g. via `selfware boot --auto`), then run `selfware access set trust`.",
                target.display()
            )],
        ),
        TrustState::IsDirectory => (
            false,
            AccessStatus::BlockedByGuardrail,
            vec!["trust_directory_blocked".to_string()],
            format!(
                "Refused directory `{}`: trust targets a specific `selfware.toml` file, never a directory.",
                target.display()
            ),
            vec![format!(
                "Pass `{}` instead.",
                target.join("selfware.toml").display()
            )],
        ),
        TrustState::SymlinkBlocked => (
            false,
            AccessStatus::BlockedByGuardrail,
            vec!["config_symlink_trap".to_string()],
            format!(
                "Refused symlinked config `{}`: symlinked config paths cannot be trusted.",
                target.display()
            ),
            vec!["Replace the symlink with a regular `selfware.toml` file.".to_string()],
        ),
        TrustState::TrustFileInvalid => (
            false,
            AccessStatus::Misconfigured,
            vec!["trust_file_invalid".to_string()],
            "`~/.selfware/trusted_repos` (or `~/.selfware`) is a symlink, oversized, or invalid UTF-8."
                .to_string(),
            vec![
                "Inspect `~/.selfware` and `~/.selfware/trusted_repos` to ensure neither is a symlink or corrupted."
                    .to_string(),
            ],
        ),
    };

    AccessReport {
        ok,
        kind: AccessKind::Trust,
        status,
        action_taken,
        guardrails_triggered: guardrails,
        remediation,
        checks: Vec::new(),
        details: serde_json::json!({
            "config_path": target.display().to_string(),
            "trust_state": state,
        }),
    }
}

pub fn set_trust(req: &AccessSetRequest, ctx: &AccessConfigContext) -> AccessReport {
    let target = resolve_trust_target(Some(&req.target), ctx);

    // Explicitly refuse directories and symlinks up front (even in dry-run).
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return AccessReport {
                ok: false,
                kind: AccessKind::Trust,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!("Refused trust operation on symlink `{}`.", target.display()),
                guardrails_triggered: vec!["config_symlink_trap".to_string()],
                remediation: vec!["Pass a regular non-symlink `selfware.toml` file.".to_string()],
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "persisted": false,
                }),
            };
        }
        Ok(meta) if meta.is_dir() => {
            return AccessReport {
                ok: false,
                kind: AccessKind::Trust,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!(
                    "Refused trust operation on directory `{}`: trust targets one config file.",
                    target.display()
                ),
                guardrails_triggered: vec!["trust_directory_blocked".to_string()],
                remediation: vec![format!(
                    "Create and target `{}`.",
                    target.join("selfware.toml").display()
                )],
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "persisted": false,
                }),
            };
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !req.revoke_trust => {
            return AccessReport {
                ok: false,
                kind: AccessKind::Trust,
                status: AccessStatus::NeedsSetup,
                action_taken: format!("Cannot trust missing config file `{}`.", target.display()),
                guardrails_triggered: Vec::new(),
                remediation: vec![format!(
                    "Create `{}` first before trusting it.",
                    target.display()
                )],
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "persisted": false,
                }),
            };
        }
        _ => {}
    }

    let action_word = if req.revoke_trust {
        "revoke trust for"
    } else {
        "trust"
    };

    if !req.apply {
        return AccessReport {
            ok: true,
            kind: AccessKind::Trust,
            status: AccessStatus::DryRunPlanned,
            action_taken: format!(
                "Dry-run: would {action_word} `{}` in `trusted_repos`.",
                target.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec!["Re-run with `--apply` to persist the trust change.".to_string()],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": target.display().to_string(),
                "revoke": req.revoke_trust,
                "applied": false,
                "persisted": false,
                "dry_run": true,
            }),
        };
    }

    if req.simulated {
        return AccessReport {
            ok: false,
            kind: AccessKind::Trust,
            status: AccessStatus::SimulatedNoOp,
            action_taken: format!(
                "Simulated mode no-op: validated request to {action_word} `{}`, but nothing was written to `trusted_repos`.",
                target.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Disable simulated mode and re-run with `--apply` to persist trust changes."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "config_path": target.display().to_string(),
                "revoke": req.revoke_trust,
                "applied": false,
                "persisted": false,
                "simulated": true,
            }),
        };
    }

    let trust_file = req
        .trust_file_override
        .as_deref()
        .or(ctx.trust_file_path.as_deref());

    if req.revoke_trust {
        let res = match trust_file {
            Some(tf) => remove_trusted_config_from(tf, &target),
            None => remove_trusted_config(&target),
        };
        match res {
            Ok(removed) => AccessReport {
                ok: true,
                kind: AccessKind::Trust,
                status: if removed {
                    AccessStatus::Applied
                } else {
                    AccessStatus::Ok
                },
                action_taken: if removed {
                    format!("Removed trust entry for `{}`.", target.display())
                } else {
                    format!(
                        "No trust entry existed for `{}` (already untrusted).",
                        target.display()
                    )
                },
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "removed": removed,
                    "applied": removed,
                    "persisted": removed,
                }),
            },
            Err(e) => AccessReport {
                ok: false,
                kind: AccessKind::Trust,
                status: AccessStatus::Error,
                action_taken: format!("Failed revoking trust for `{}`: {e}", target.display()),
                guardrails_triggered: vec!["trust_file_invalid".to_string()],
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "persisted": false,
                }),
            },
        }
    } else {
        let res = match trust_file {
            Some(tf) => add_trusted_config_to(tf, &target),
            None => add_trusted_config(&target),
        };
        match res {
            Ok(()) => AccessReport {
                ok: true,
                kind: AccessKind::Trust,
                status: AccessStatus::Applied,
                action_taken: format!("Recorded SHA-256 trust digest for `{}`.", target.display()),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "trust_state": TrustState::Trusted,
                    "persisted": true,
                }),
            },
            Err(e) => AccessReport {
                ok: false,
                kind: AccessKind::Trust,
                status: AccessStatus::Error,
                action_taken: format!("Failed trusting `{}`: {e}", target.display()),
                guardrails_triggered: vec!["trust_file_invalid".to_string()],
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "config_path": target.display().to_string(),
                    "persisted": false,
                }),
            },
        }
    }
}
