use std::path::{Path, PathBuf};

use crate::boot::env_doctor::check_tmpdir_writable;
use crate::cli::mobile_cmd::{
    probe_android_device_via_adb, SystemAdbRunner, ALL_PERIPHERAL_INTERFACES,
    FOREGROUND_ONLY_INTERFACES, SENSITIVE_INTERFACES,
};

use super::{
    AccessCheckRequest, AccessConfigContext, AccessKind, AccessReport, AccessSetRequest,
    AccessStatus, AccessSubCheck,
};

fn default_boot_dir(home: Option<&Path>) -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("SELFWARE_BOOT_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    home.map(|h| h.join(".cache").join("selfware").join("boot"))
}

fn check_mode_entry(
    id: &str,
    path: &Path,
    expected_mask_max: u32,
    expect_dir: bool,
    checks: &mut Vec<AccessSubCheck>,
    guardrails: &mut Vec<String>,
    remediation: &mut Vec<String>,
) {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: true,
                status: AccessStatus::Ok,
                summary: format!(
                    "Path `{}` does not exist yet (nothing exposed).",
                    path.display()
                ),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
            return;
        }
        Err(e) => {
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: false,
                status: AccessStatus::Misconfigured,
                summary: format!("Cannot inspect `{}`: {e}", path.display()),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
            return;
        }
    };

    if meta.file_type().is_symlink() {
        let code = "symlink_permission_target_blocked".to_string();
        if !guardrails.contains(&code) {
            guardrails.push(code.clone());
        }
        let rem = format!(
            "Replace symlink `{}` with a regular {}.",
            path.display(),
            if expect_dir { "directory" } else { "file" }
        );
        remediation.push(rem.clone());
        checks.push(AccessSubCheck {
            id: id.to_string(),
            kind: AccessKind::Device,
            ok: false,
            status: AccessStatus::BlockedByGuardrail,
            summary: format!("Refused symlinked path `{}`.", path.display()),
            guardrails_triggered: vec![code],
            remediation: vec![rem],
        });
        return;
    }

    if expect_dir && !meta.is_dir() || !expect_dir && !meta.is_file() {
        checks.push(AccessSubCheck {
            id: id.to_string(),
            kind: AccessKind::Device,
            ok: false,
            status: AccessStatus::Misconfigured,
            summary: format!(
                "`{}` has unexpected file type (expected {}).",
                path.display(),
                if expect_dir {
                    "directory"
                } else {
                    "regular file"
                }
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        });
        return;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 && (mode & !expected_mask_max) != 0 {
            let rem = format!(
                "Tighten permissions on `{}` (`chmod {:o} \"{}\"` or `selfware access set device \"{}\" --apply`).",
                path.display(),
                expected_mask_max,
                path.display(),
                path.display()
            );
            remediation.push(rem.clone());
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: false,
                status: AccessStatus::Misconfigured,
                summary: format!(
                    "`{}` has overly permissive mode {:04o} (expected <= {:04o}).",
                    path.display(),
                    mode,
                    expected_mask_max
                ),
                guardrails_triggered: vec!["insecure_file_permissions".to_string()],
                remediation: vec![rem],
            });
            if !guardrails.iter().any(|g| g == "insecure_file_permissions") {
                guardrails.push("insecure_file_permissions".to_string());
            }
        } else {
            let summary = if mode <= expected_mask_max {
                format!(
                    "`{}` permissions {:04o} satisfy <= {:04o}.",
                    path.display(),
                    mode,
                    expected_mask_max
                )
            } else {
                format!(
                    "`{}` permissions {:04o} satisfy group/other restriction (no group/other bits, target <= {:04o}).",
                    path.display(),
                    mode,
                    expected_mask_max
                )
            };
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: true,
                status: AccessStatus::Ok,
                summary,
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
        }
    }

    #[cfg(not(unix))]
    {
        let _ = expected_mask_max;
        checks.push(AccessSubCheck {
            id: id.to_string(),
            kind: AccessKind::Device,
            ok: true,
            status: AccessStatus::Ok,
            summary: format!(
                "POSIX mode check for `{}`: mode_check_not_applicable_on_platform.",
                path.display()
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        });
    }
}

fn check_dir_writable_safe(
    id: &str,
    dir: &Path,
    checks: &mut Vec<AccessSubCheck>,
    guardrails: &mut Vec<String>,
    remediation: &mut Vec<String>,
) {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                let code = "symlink_dir_blocked".to_string();
                if !guardrails.contains(&code) {
                    guardrails.push(code.clone());
                }
                let rem = format!(
                    "Replace symlinked directory `{}` with a real directory.",
                    dir.display()
                );
                remediation.push(rem.clone());
                checks.push(AccessSubCheck {
                    id: id.to_string(),
                    kind: AccessKind::Device,
                    ok: false,
                    status: AccessStatus::BlockedByGuardrail,
                    summary: format!("Directory `{}` is a symlink.", dir.display()),
                    guardrails_triggered: vec![code],
                    remediation: vec![rem],
                });
                return;
            }
            if !meta.is_dir() {
                let rem = format!("Ensure `{}` is a writable directory.", dir.display());
                remediation.push(rem.clone());
                checks.push(AccessSubCheck {
                    id: id.to_string(),
                    kind: AccessKind::Device,
                    ok: false,
                    status: AccessStatus::Misconfigured,
                    summary: format!("Path `{}` exists but is not a directory.", dir.display()),
                    guardrails_triggered: Vec::new(),
                    remediation: vec![rem],
                });
                return;
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: true,
                status: AccessStatus::Ok,
                summary: format!("Directory `{}` not created yet.", dir.display()),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
            return;
        }
        Err(e) => {
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: false,
                status: AccessStatus::Misconfigured,
                summary: format!("Cannot inspect `{}`: {e}", dir.display()),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
            return;
        }
    }

    match tempfile::NamedTempFile::new_in(dir) {
        Ok(probe) => {
            drop(probe);
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: true,
                status: AccessStatus::Ok,
                summary: format!("Directory `{}` is regular and writable.", dir.display()),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
            });
        }
        Err(e) => {
            let rem = format!("Grant write permissions to `{}`.", dir.display());
            remediation.push(rem.clone());
            checks.push(AccessSubCheck {
                id: id.to_string(),
                kind: AccessKind::Device,
                ok: false,
                status: AccessStatus::Misconfigured,
                summary: format!("Directory `{}` is not writable ({e}).", dir.display()),
                guardrails_triggered: Vec::new(),
                remediation: vec![rem],
            });
        }
    }
}

pub async fn check_device(req: &AccessCheckRequest, ctx: &AccessConfigContext) -> AccessReport {
    let mut checks = Vec::new();
    let mut guardrails = Vec::new();
    let mut remediation = Vec::new();

    // 1. Check explicit target path or config + ~/.selfware modes
    if let Some(ref raw_path) = req.path {
        let p = PathBuf::from(raw_path.trim());
        let p = if p.is_relative() { ctx.cwd.join(p) } else { p };
        let is_dir = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
        check_mode_entry(
            "target_mode",
            &p,
            if is_dir { 0o700 } else { 0o600 },
            is_dir,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    }

    if ctx.config_exists && (ctx.has_plaintext_api_key || ctx.strict_permissions) {
        check_mode_entry(
            "config_mode",
            &ctx.config_path,
            0o600,
            false,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    }

    if let Some(ref trust_file) = ctx.trust_file_path {
        if let Some(parent) = trust_file.parent() {
            check_mode_entry(
                "selfware_home_dir_mode",
                parent,
                0o700,
                true,
                &mut checks,
                &mut guardrails,
                &mut remediation,
            );
        }
        check_mode_entry(
            "trusted_repos_mode",
            trust_file,
            0o600,
            false,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    }

    if let Some(ref home) = ctx.home_dir {
        let cfg_dir = home.join(".config").join("selfware");
        check_mode_entry(
            "config_dir_mode",
            &cfg_dir,
            0o700,
            true,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    }

    // 2. Check writable tmp_dir, boot_dir, ~/.selfware
    let tmp_dir = req
        .tmp_dir_override
        .clone()
        .unwrap_or_else(std::env::temp_dir);
    let mut tmp_findings = Vec::new();
    if std::fs::symlink_metadata(&tmp_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        // On macOS, /var/folders temp paths are fine, while a direct symlink TMPDIR is flagged.
        check_dir_writable_safe(
            "tmp_dir",
            &tmp_dir,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    } else {
        check_tmpdir_writable(&tmp_dir, &mut tmp_findings);
        for f in tmp_findings {
            let ok = f.severity != crate::boot::env_doctor::EnvCheckSeverity::Fail;
            if !ok && !f.remediation.is_empty() {
                remediation.push(f.remediation.clone());
            }
            checks.push(AccessSubCheck {
                id: f.id,
                kind: AccessKind::Device,
                ok,
                status: if ok {
                    AccessStatus::Ok
                } else {
                    AccessStatus::Misconfigured
                },
                summary: f.summary,
                guardrails_triggered: Vec::new(),
                remediation: if f.remediation.is_empty() {
                    Vec::new()
                } else {
                    vec![f.remediation]
                },
            });
        }
    }

    if let Some(boot_dir) = req
        .boot_dir_override
        .clone()
        .or_else(|| default_boot_dir(ctx.home_dir.as_deref()))
    {
        check_dir_writable_safe(
            "boot_dir",
            &boot_dir,
            &mut checks,
            &mut guardrails,
            &mut remediation,
        );
    }

    if let Some(ref trust_file) = ctx.trust_file_path {
        if let Some(parent) = trust_file.parent() {
            check_dir_writable_safe(
                "selfware_dir_writable",
                parent,
                &mut checks,
                &mut guardrails,
                &mut remediation,
            );
        }
    }

    // 3. Passive OS TCC / Accessibility / Screen Recording reporting (never mutates OS TCC DBs!)
    let os_tcc_status = inspect_os_tcc_passively(req.live_os_probe && !req.simulated).await;
    checks.push(os_tcc_status.clone());

    // 4. ADB & Mobile peripheral readiness
    let adb_detail = if req.skip_adb || req.simulated {
        serde_json::json!({
            "skipped": true,
            "reason": if req.simulated { "simulated" } else { "skip_adb" },
        })
    } else {
        let outcome = probe_android_device_via_adb(req.serial.as_deref(), &SystemAdbRunner).await;
        let explicit_serial = req.serial.is_some();
        let adb_ok = outcome.ok
            || (!explicit_serial && outcome.measurement_source != "invalid_serial_operand");
        let summary = if outcome.ok {
            format!(
                "ADB device `{}` connected (seeker={}).",
                outcome.serial.as_deref().unwrap_or("unknown"),
                outcome.is_solana_seeker
            )
        } else {
            format!(
                "ADB probe ({}): {}",
                outcome.measurement_source,
                outcome.error.as_deref().unwrap_or("no device")
            )
        };
        let mut adb_rem = Vec::new();
        if let Some(ref r) = outcome.remediation {
            adb_rem.push(r.clone());
            if !adb_ok {
                remediation.push(r.clone());
            }
        }
        let mut adb_guards = Vec::new();
        if outcome.measurement_source == "invalid_serial_operand" {
            adb_guards.push("invalid_adb_serial".to_string());
            guardrails.push("invalid_adb_serial".to_string());
        }
        checks.push(AccessSubCheck {
            id: "adb_device".to_string(),
            kind: AccessKind::Device,
            ok: adb_ok,
            status: if adb_ok {
                AccessStatus::Ok
            } else if !adb_guards.is_empty() {
                AccessStatus::BlockedByGuardrail
            } else {
                AccessStatus::NeedsSetup
            },
            summary,
            guardrails_triggered: adb_guards,
            remediation: adb_rem,
        });
        serde_json::to_value(&outcome).unwrap_or(serde_json::Value::Null)
    };

    let all_ok = checks.iter().all(|c| c.ok) && guardrails.is_empty();
    let status = if all_ok {
        AccessStatus::Ok
    } else if !guardrails.is_empty()
        && guardrails.iter().any(|g| {
            matches!(
                g.as_str(),
                "symlink_permission_target_blocked" | "symlink_dir_blocked" | "invalid_adb_serial"
            )
        })
    {
        AccessStatus::BlockedByGuardrail
    } else {
        AccessStatus::Misconfigured
    };

    let action_taken = if all_ok {
        "Device-level filesystem permissions, writable directories, OS TCC status, and peripheral readiness checked cleanly."
            .to_string()
    } else {
        format!(
            "Device permission check found issues ({}).",
            checks
                .iter()
                .filter(|c| !c.ok)
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    AccessReport {
        ok: all_ok,
        kind: AccessKind::Device,
        status,
        action_taken,
        guardrails_triggered: guardrails,
        remediation,
        checks,
        details: serde_json::json!({
            "platform": std::env::consts::OS,
            "posix_modes_applicable": cfg!(unix),
            "os_tcc_mutable": false,
            "peripheral_interfaces": {
                "all": ALL_PERIPHERAL_INTERFACES,
                "sensitive": SENSITIVE_INTERFACES,
                "foreground_only": FOREGROUND_ONLY_INTERFACES,
            },
            "adb": adb_detail,
        }),
    }
}

async fn inspect_os_tcc_passively(live_os_probe: bool) -> AccessSubCheck {
    #[cfg(target_os = "macos")]
    {
        if live_os_probe {
            let mut cmd = tokio::process::Command::new("osascript");
            crate::safety::process_env::sanitize_command_env(&mut cmd);
            cmd.args([
                "-e",
                "tell application \"System Events\" to return name of first process",
            ]);
            let accessible = crate::tools::process_guard::run_command_bounded(
                cmd,
                std::time::Duration::from_secs(3),
                4096,
            )
            .await
            .is_ok_and(|out| out.success());

            if accessible {
                return AccessSubCheck {
                    id: "os_tcc_passive".to_string(),
                    kind: AccessKind::Device,
                    ok: true,
                    status: AccessStatus::Ok,
                    summary: "macOS Accessibility permission appears granted (passive check; TCC DB never mutated).".to_string(),
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                };
            }
            return AccessSubCheck {
                id: "os_tcc_passive".to_string(),
                kind: AccessKind::Device,
                ok: true,
                status: AccessStatus::OsLocked,
                summary: "macOS Accessibility permission not granted; OS TCC database is OS-managed and cannot be mutated by selfware.".to_string(),
                guardrails_triggered: Vec::new(),
                remediation: vec![
                    "System Settings -> Privacy & Security -> Accessibility -> enable your terminal/IDE."
                        .to_string(),
                    "System Settings -> Privacy & Security -> Screen Recording -> enable your terminal/IDE."
                        .to_string(),
                ],
            };
        }
        AccessSubCheck {
            id: "os_tcc_passive".to_string(),
            kind: AccessKind::Device,
            ok: true,
            status: AccessStatus::Ok,
            summary: "macOS TCC/Accessibility & Screen Recording are OS-protected (passive inspection only; never mutates TCC.db or runs tccutil).".to_string(),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "If GUI control is needed, grant permissions manually in System Settings -> Privacy & Security -> Accessibility / Screen Recording."
                    .to_string(),
            ],
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = live_os_probe;
        let msg = if cfg!(target_os = "linux") {
            "Linux desktop/USB permissions are OS-managed (X11/Wayland display & udev rules); passive check only."
        } else {
            "OS privacy permissions are OS-managed; passive check only."
        };
        AccessSubCheck {
            id: "os_tcc_passive".to_string(),
            kind: AccessKind::Device,
            ok: true,
            status: AccessStatus::Ok,
            summary: msg.to_string(),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
        }
    }
}

fn is_os_tcc_mutation_target(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("tcc")
        || lower.contains("tccutil")
        || lower.contains("accessibility")
        || lower.contains("screen_recording")
        || lower.contains("screen-recording")
        || lower.contains("privacy_db")
        || lower.contains("com.apple.tcc")
}

pub fn set_device(req: &AccessSetRequest, ctx: &AccessConfigContext) -> AccessReport {
    let target = req.target.trim();
    let val = req.value.as_deref().map(str::trim).unwrap_or("");

    if is_os_tcc_mutation_target(target) || is_os_tcc_mutation_target(val) {
        return AccessReport {
            ok: false,
            kind: AccessKind::Device,
            status: AccessStatus::OsLocked,
            action_taken: format!(
                "Refused mutating OS TCC / system privacy database for `{target}`: OS TCC databases are SIP/OS-protected and `tccutil` is never invoked."
            ),
            guardrails_triggered: vec!["os_tcc_immutable".to_string()],
            remediation: vec![
                "Grant permissions manually in System Settings -> Privacy & Security -> Accessibility or Screen Recording."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "target": target,
                "os_tcc_mutable": false,
                "persisted": false,
            }),
        };
    }

    // Check if target is a peripheral interface consent request.
    let peripheral_iface = if ALL_PERIPHERAL_INTERFACES.contains(&target) {
        Some(target)
    } else if matches!(
        target.to_ascii_lowercase().as_str(),
        "foreground_consent" | "peripheral" | "consent"
    ) && ALL_PERIPHERAL_INTERFACES.contains(&val)
    {
        Some(val)
    } else {
        None
    };

    if let Some(iface) = peripheral_iface {
        if !req.app_in_foreground && FOREGROUND_ONLY_INTERFACES.contains(&iface) {
            return AccessReport {
                ok: false,
                kind: AccessKind::Device,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!(
                    "Refused foreground-only peripheral `{iface}` while app is in background."
                ),
                guardrails_triggered: vec!["foreground_consent_violation".to_string()],
                remediation: vec![format!(
                    "Bring the app to the foreground before requesting `{iface}`."
                )],
                checks: Vec::new(),
                details: serde_json::json!({
                    "interface_name": iface,
                    "app_in_foreground": false,
                    "granted": false,
                }),
            };
        }
        if SENSITIVE_INTERFACES.contains(&iface) && !req.user_confirmed {
            return AccessReport {
                ok: false,
                kind: AccessKind::Device,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!(
                    "Refused sensitive peripheral `{iface}` without explicit `user_confirmed` consent."
                ),
                guardrails_triggered: vec!["sensitive_consent_unconfirmed".to_string()],
                remediation: vec![format!(
                    "Re-run with explicit user confirmation (`--user-confirmed`) for `{iface}`."
                )],
                checks: Vec::new(),
                details: serde_json::json!({
                    "interface_name": iface,
                    "user_confirmed": false,
                    "granted": false,
                }),
            };
        }
        if !req.apply {
            return AccessReport {
                ok: true,
                kind: AccessKind::Device,
                status: AccessStatus::DryRunPlanned,
                action_taken: format!("Dry-run: foreground user consent validated for `{iface}`."),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "interface_name": iface,
                    "app_in_foreground": req.app_in_foreground,
                    "user_confirmed": req.user_confirmed,
                    "granted": false,
                    "applied": false,
                    "persisted": false,
                    "dry_run": true,
                }),
            };
        }
        if req.simulated {
            return AccessReport {
                ok: false,
                kind: AccessKind::Device,
                status: AccessStatus::SimulatedNoOp,
                action_taken: format!(
                    "Simulated mode no-op: validated foreground user consent for `{iface}`, nothing persisted."
                ),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "interface_name": iface,
                    "app_in_foreground": req.app_in_foreground,
                    "user_confirmed": req.user_confirmed,
                    "granted": false,
                    "applied": false,
                    "persisted": false,
                    "simulated": true,
                }),
            };
        }
        return AccessReport {
            ok: true,
            kind: AccessKind::Device,
            status: AccessStatus::Ok,
            action_taken: format!(
                "Verified ephemeral foreground user consent for `{iface}` (session-scoped; not durably persisted)."
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({
                "interface_name": iface,
                "app_in_foreground": req.app_in_foreground,
                "user_confirmed": req.user_confirmed,
                "granted": true,
                "applied": false,
                "persisted": false,
                "ephemeral": true,
            }),
        };
    }

    // Local file/directory permission tightening (`0o600` / `0o700`)
    let mut targets_to_tighten: Vec<(PathBuf, u32, bool)> = Vec::new();
    if matches!(
        target.to_ascii_lowercase().as_str(),
        "modes" | "permissions" | "file_modes" | "selfware" | "default" | ""
    ) {
        if ctx.config_exists {
            targets_to_tighten.push((ctx.config_path.clone(), 0o600, false));
        }
        if let Some(ref tf) = ctx.trust_file_path {
            if let Some(parent) = tf.parent() {
                targets_to_tighten.push((parent.to_path_buf(), 0o700, true));
            }
            targets_to_tighten.push((tf.clone(), 0o600, false));
        }
        if let Some(ref home) = ctx.home_dir {
            targets_to_tighten.push((home.join(".config").join("selfware"), 0o700, true));
        }
    } else {
        let pb = PathBuf::from(target);
        let p = if pb.is_relative() {
            ctx.cwd.join(pb)
        } else {
            pb
        };
        let meta = match std::fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) => {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Device,
                    status: AccessStatus::NeedsSetup,
                    action_taken: format!(
                        "Cannot inspect device permission target `{}`: {e}",
                        p.display()
                    ),
                    guardrails_triggered: Vec::new(),
                    remediation: vec![format!(
                        "Verify `{}` exists before tightening permissions.",
                        p.display()
                    )],
                    checks: Vec::new(),
                    details: serde_json::json!({ "target": p.display().to_string(), "persisted": false }),
                };
            }
        };
        if meta.file_type().is_symlink() {
            return AccessReport {
                ok: false,
                kind: AccessKind::Device,
                status: AccessStatus::BlockedByGuardrail,
                action_taken: format!("Refused changing permissions on symlink `{}`.", p.display()),
                guardrails_triggered: vec!["symlink_permission_target_blocked".to_string()],
                remediation: vec![
                    "Target the regular file or directory directly, never a symlink.".to_string(),
                ],
                checks: Vec::new(),
                details: serde_json::json!({ "target": p.display().to_string(), "persisted": false }),
            };
        }
        let is_dir = meta.is_dir();
        let mode = if !val.is_empty() {
            match u32::from_str_radix(val.trim_start_matches("0o"), 8) {
                Ok(m) if (m & 0o077) == 0 && m <= 0o777 => m,
                _ => {
                    return AccessReport {
                        ok: false,
                        kind: AccessKind::Device,
                        status: AccessStatus::BlockedByGuardrail,
                        action_taken: format!(
                            "Refused unsafe or invalid mode `{val}`: only restrictive modes with zero group/other bits (e.g. `0600` or `0700`) are permitted."
                        ),
                        guardrails_triggered: vec!["unsafe_mode_requested".to_string()],
                        remediation: vec!["Use `0600` for files or `0700` for directories.".to_string()],
                        checks: Vec::new(),
                        details: serde_json::json!({ "target": p.display().to_string(), "persisted": false }),
                    };
                }
            }
        } else if is_dir {
            0o700
        } else {
            0o600
        };
        targets_to_tighten.push((p, mode, is_dir));
    }

    let mut planned = Vec::new();
    for (p, mode, expect_dir) in &targets_to_tighten {
        match std::fs::symlink_metadata(p) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return AccessReport {
                        ok: false,
                        kind: AccessKind::Device,
                        status: AccessStatus::BlockedByGuardrail,
                        action_taken: format!(
                            "Refused changing permissions on symlink `{}`.",
                            p.display()
                        ),
                        guardrails_triggered: vec!["symlink_permission_target_blocked".to_string()],
                        remediation: vec![
                            "Replace symlink with a regular file/directory.".to_string()
                        ],
                        checks: Vec::new(),
                        details: serde_json::json!({ "target": p.display().to_string(), "persisted": false }),
                    };
                }
                if *expect_dir && !meta.is_dir() || !*expect_dir && !meta.is_file() {
                    continue;
                }
                planned.push((p.clone(), *mode));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Device,
                    status: AccessStatus::Error,
                    action_taken: format!("Failed inspecting `{}`: {e}", p.display()),
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                    checks: Vec::new(),
                    details: serde_json::json!({ "persisted": false }),
                };
            }
        }
    }

    if !req.apply {
        let items: Vec<serde_json::Value> = planned
            .iter()
            .map(|(p, m)| {
                serde_json::json!({
                    "path": p.display().to_string(),
                    "target_mode": format!("{:04o}", m),
                })
            })
            .collect();
        return AccessReport {
            ok: true,
            kind: AccessKind::Device,
            status: AccessStatus::DryRunPlanned,
            action_taken: format!(
                "Dry-run: would tighten permissions on {} local path(s).",
                planned.len()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec!["Re-run with `--apply` to apply file/directory modes.".to_string()],
            checks: Vec::new(),
            details: serde_json::json!({
                "planned_modes": items,
                "posix_modes_applicable": cfg!(unix),
                "persisted": false,
                "dry_run": true,
            }),
        };
    }

    if req.simulated {
        return AccessReport {
            ok: false,
            kind: AccessKind::Device,
            status: AccessStatus::SimulatedNoOp,
            action_taken: format!(
                "Simulated mode no-op: validated permissions on {} local path(s), nothing modified on disk.",
                planned.len()
            ),
            guardrails_triggered: Vec::new(),
            remediation: vec![
                "Disable simulated mode and re-run with `--apply` to tighten file/directory permissions."
                    .to_string(),
            ],
            checks: Vec::new(),
            details: serde_json::json!({
                "posix_modes_applicable": cfg!(unix),
                "applied": false,
                "persisted": false,
                "simulated": true,
            }),
        };
    }

    #[cfg(not(unix))]
    {
        return AccessReport {
            ok: false,
            kind: AccessKind::Device,
            status: AccessStatus::Unapplied,
            action_taken: "POSIX file mode changes are mode_check_not_applicable_on_platform; nothing persisted."
                .to_string(),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({
                "posix_modes_applicable": false,
                "applied": false,
                "persisted": false,
            }),
        };
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if planned.is_empty() {
            return AccessReport {
                ok: false,
                kind: AccessKind::Device,
                status: AccessStatus::NeedsSetup,
                action_taken:
                    "No existing local config or state paths found to tighten permissions on."
                        .to_string(),
                guardrails_triggered: Vec::new(),
                remediation: Vec::new(),
                checks: Vec::new(),
                details: serde_json::json!({
                    "applied_modes": [],
                    "posix_modes_applicable": true,
                    "applied": false,
                    "persisted": false,
                }),
            };
        }
        let mut applied_items = Vec::new();
        for (p, mode) in &planned {
            if let Err(e) = std::fs::set_permissions(p, std::fs::Permissions::from_mode(*mode)) {
                return AccessReport {
                    ok: false,
                    kind: AccessKind::Device,
                    status: AccessStatus::Error,
                    action_taken: format!(
                        "Failed setting mode {:04o} on `{}`: {e}",
                        mode,
                        p.display()
                    ),
                    guardrails_triggered: Vec::new(),
                    remediation: Vec::new(),
                    checks: Vec::new(),
                    details: serde_json::json!({ "applied": false, "persisted": false }),
                };
            }
            applied_items.push(serde_json::json!({
                "path": p.display().to_string(),
                "mode": format!("{:04o}", mode),
            }));
        }
        AccessReport {
            ok: true,
            kind: AccessKind::Device,
            status: AccessStatus::Applied,
            action_taken: format!(
                "Applied restrictive permissions on {} local path(s).",
                applied_items.len()
            ),
            guardrails_triggered: Vec::new(),
            remediation: Vec::new(),
            checks: Vec::new(),
            details: serde_json::json!({
                "applied_modes": applied_items,
                "posix_modes_applicable": true,
                "applied": true,
                "persisted": true,
            }),
        }
    }
}
