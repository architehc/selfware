//! CLI handler for `selfware access {check, set}`.

use std::path::Path;

use anyhow::Result;

use crate::access::{
    check_access, set_access, AccessCheckRequest, AccessKind, AccessReport, AccessSetRequest,
    AccessStatus, FolderAction, FolderListTarget,
};
use crate::errors::{SafetyError, SelfwareError};

use super::args::{AccessCheckKindArg, AccessCommands, AccessFolderListArg, AccessSetCommands};

fn map_check_kind(kind: AccessCheckKindArg) -> AccessKind {
    match kind {
        AccessCheckKindArg::All => AccessKind::All,
        AccessCheckKindArg::Api => AccessKind::Api,
        AccessCheckKindArg::Endpoint => AccessKind::Endpoint,
        AccessCheckKindArg::Proxy => AccessKind::Proxy,
        AccessCheckKindArg::Folder => AccessKind::Folder,
        AccessCheckKindArg::Trust => AccessKind::Trust,
        AccessCheckKindArg::Device => AccessKind::Device,
    }
}

pub(crate) fn access_command_wants_json(cmd: &AccessCommands) -> bool {
    match cmd {
        AccessCommands::Check { json, .. } => *json,
        AccessCommands::Set { target } => match target {
            AccessSetCommands::ApiKey { json, .. }
            | AccessSetCommands::Folder { json, .. }
            | AccessSetCommands::Trust { json, .. }
            | AccessSetCommands::Proxy { json, .. }
            | AccessSetCommands::Device { json, .. } => *json,
        },
    }
}

fn emit_human_report_to(
    report: &AccessReport,
    stdout: &mut dyn std::io::Write,
    stderr: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    let icon = if report.ok { "✓" } else { "✗" };
    writeln!(
        stdout,
        "{icon} access [{}] ({:?}): {}",
        report.kind.as_str(),
        report.status,
        report.action_taken
    )?;
    for c in &report.checks {
        let c_icon = if c.ok { "  ✓" } else { "  ✗" };
        writeln!(stdout, "{c_icon} [{}] {}", c.id, c.summary)?;
    }
    if !report.guardrails_triggered.is_empty() {
        writeln!(
            stderr,
            "  guardrails: {}",
            report.guardrails_triggered.join(", ")
        )?;
    }
    for rem in &report.remediation {
        writeln!(stdout, "  remediation: {rem}")?;
    }
    Ok(())
}

fn evaluate_report_outcome(report: &AccessReport) -> Result<()> {
    if report.ok
        && matches!(
            report.status,
            AccessStatus::Ok | AccessStatus::DryRunPlanned | AccessStatus::Applied
        )
    {
        return Ok(());
    }

    if report.is_safety_refusal() {
        return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
            command: format!("access {}", report.kind.as_str()),
            reason: report.action_taken.clone(),
        })
        .into());
    }
    if report.status == AccessStatus::Misconfigured {
        return Err(SelfwareError::Config(format!(
            "access.{}: {}",
            report.kind.as_str(),
            report.action_taken
        ))
        .into());
    }
    anyhow::bail!("{}", report.action_taken)
}

fn finish_report_with_io(
    report: AccessReport,
    as_json: bool,
    stream_json: bool,
    stdout: &mut dyn std::io::Write,
    stderr: &mut dyn std::io::Write,
) -> Result<()> {
    let report = report.redacted();
    if as_json {
        let serialized = super::format_cli_json_payload(&report, stream_json)?;
        writeln!(stdout, "{serialized}").map_err(crate::errors::map_output_io_error)?;
    } else {
        emit_human_report_to(&report, stdout, stderr)
            .map_err(crate::errors::map_output_io_error)?;
    }

    let outcome = evaluate_report_outcome(&report);
    if as_json && outcome.is_err() {
        crate::mark_failure_reported();
    }
    outcome
}

fn finish_report(report: AccessReport, as_json: bool, stream_json: bool) -> Result<()> {
    finish_report_with_io(
        report,
        as_json,
        stream_json,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}

pub(crate) async fn run_access_command(
    command: &AccessCommands,
    config_path: Option<&Path>,
    json_global: bool,
) -> Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let as_json =
        json_global || access_command_wants_json(command) || crate::output::is_json_mode();
    let stream_json = super::raw_args_request_stream_json(std::env::args_os());

    match command {
        AccessCommands::Check {
            kind,
            path,
            endpoint,
            serial,
            live,
            skip_adb,
            ..
        } => {
            let mut req = AccessCheckRequest::for_cwd(map_check_kind(*kind), cwd);
            req.path = path.clone();
            req.endpoint = endpoint.clone();
            req.config_path = config_path.map(Path::to_path_buf);
            req.serial = serial.clone();
            req.allow_network = *live;
            req.skip_adb = *skip_adb;
            req.live_os_probe = *live;
            let report = check_access(&req).await;
            finish_report(report, as_json, stream_json)
        }
        AccessCommands::Set { target } => {
            let req = match target {
                AccessSetCommands::ApiKey {
                    endpoint,
                    value,
                    api_key_stdin,
                    allow_plaintext_remote,
                    apply,
                    dry_run,
                    json,
                } => {
                    if !*api_key_stdin && value.is_some() && !*json && !as_json {
                        eprintln!(
                            "Warning: passing an API key on the command line exposes it in process listings (`ps`); prefer `--api-key-stdin`."
                        );
                    }
                    let mut r = AccessSetRequest::dry_run(
                        AccessKind::Api,
                        endpoint.clone().unwrap_or_else(|| "api-key".to_string()),
                        cwd,
                    );
                    r.value = value.clone();
                    r.allow_plaintext_remote = *allow_plaintext_remote;
                    r.apply = *apply && !*dry_run;
                    r.config_path = config_path.map(Path::to_path_buf);
                    r
                }
                AccessSetCommands::Folder {
                    path,
                    remove,
                    list,
                    trust,
                    apply,
                    dry_run,
                    ..
                } => {
                    let mut r = AccessSetRequest::dry_run(AccessKind::Folder, path, cwd);
                    r.list = match list {
                        AccessFolderListArg::Allowed => FolderListTarget::Allowed,
                        AccessFolderListArg::Denied => FolderListTarget::Denied,
                    };
                    r.folder_action = if *remove {
                        FolderAction::Remove
                    } else {
                        FolderAction::Add
                    };
                    r.trust_confirmed = *trust;
                    r.apply = *apply && !*dry_run;
                    r.config_path = config_path.map(Path::to_path_buf);
                    r
                }
                AccessSetCommands::Trust {
                    path,
                    revoke,
                    apply,
                    dry_run,
                    ..
                } => {
                    let mut r = AccessSetRequest::dry_run(AccessKind::Trust, path, cwd);
                    r.revoke_trust = *revoke;
                    r.apply = *apply && !*dry_run;
                    r.config_path = config_path.map(Path::to_path_buf);
                    r
                }
                AccessSetCommands::Proxy {
                    http_proxy,
                    https_proxy,
                    all_proxy,
                    no_proxy,
                    ssl_cert_file,
                    ssl_cert_dir,
                    requests_ca_bundle,
                    allow_plaintext_remote,
                    apply,
                    dry_run,
                    ..
                } => {
                    let mut r = AccessSetRequest::dry_run(AccessKind::Proxy, "proxy", cwd);
                    r.http_proxy = http_proxy.clone();
                    r.https_proxy = https_proxy.clone();
                    r.all_proxy = all_proxy.clone();
                    r.no_proxy = no_proxy.clone();
                    r.ssl_cert_file = ssl_cert_file.clone();
                    r.ssl_cert_dir = ssl_cert_dir.clone();
                    r.requests_ca_bundle = requests_ca_bundle.clone();
                    r.allow_plaintext_remote = *allow_plaintext_remote;
                    r.apply = *apply && !*dry_run;
                    r.config_path = config_path.map(Path::to_path_buf);
                    r
                }
                AccessSetCommands::Device {
                    target,
                    value,
                    background,
                    user_confirmed,
                    apply,
                    dry_run,
                    ..
                } => {
                    let mut r = AccessSetRequest::dry_run(AccessKind::Device, target, cwd);
                    r.value = value.clone();
                    r.app_in_foreground = !*background;
                    r.user_confirmed = *user_confirmed;
                    r.apply = *apply && !*dry_run;
                    r.config_path = config_path.map(Path::to_path_buf);
                    r
                }
            };
            let report = set_access(&req).await;
            finish_report(report, as_json, stream_json)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report(ok: bool, status: AccessStatus, guardrails: Vec<&str>) -> AccessReport {
        AccessReport {
            ok,
            kind: AccessKind::Trust,
            status,
            action_taken: format!("status is {status:?}"),
            guardrails_triggered: guardrails.into_iter().map(str::to_string).collect(),
            remediation: vec!["run `selfware access set trust ./selfware.toml --apply`".into()],
            checks: Vec::new(),
            details: serde_json::json!({"probe": true}),
        }
    }

    #[test]
    fn access_finish_report_enforces_human_json_and_stream_json_exit_parity_across_all_statuses() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let passing_cases = [
            (AccessStatus::Ok, 0u8),
            (AccessStatus::DryRunPlanned, 0u8),
            (AccessStatus::Applied, 0u8),
        ];
        for (status, expected_code) in passing_cases {
            let rep = sample_report(true, status, Vec::new());
            for (as_json, stream_json) in [(false, false), (true, false), (true, true)] {
                let mut out = Vec::new();
                let mut err = Vec::new();
                let res =
                    finish_report_with_io(rep.clone(), as_json, stream_json, &mut out, &mut err);
                assert!(res.is_ok(), "expected Ok for {status:?} (json={as_json})");
                assert_eq!(crate::errors::process_exit_code(&res, None), expected_code);
                if as_json {
                    let out_str = String::from_utf8(out).unwrap();
                    if stream_json {
                        assert_eq!(out_str.trim().lines().count(), 1);
                    }
                    let parsed: serde_json::Value = serde_json::from_str(&out_str).unwrap();
                    assert_eq!(parsed["ok"], serde_json::Value::Bool(true));
                    assert!(err.is_empty());
                }
            }
        }

        let failing_cases = [
            (
                AccessStatus::NeedsSetup,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (
                AccessStatus::Unverified,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (
                AccessStatus::Untrusted,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (
                AccessStatus::StaleTrust,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (
                AccessStatus::Misconfigured,
                Vec::new(),
                crate::errors::EXIT_CONFIG_ERROR,
            ),
            (
                AccessStatus::BlockedByGuardrail,
                vec!["disallowed_path"],
                crate::errors::EXIT_SAFETY_ERROR,
            ),
            (
                AccessStatus::OsLocked,
                Vec::new(),
                crate::errors::EXIT_SAFETY_ERROR,
            ),
            (
                AccessStatus::SimulatedNoOp,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (
                AccessStatus::Unapplied,
                Vec::new(),
                crate::errors::EXIT_ERROR,
            ),
            (AccessStatus::Error, Vec::new(), crate::errors::EXIT_ERROR),
        ];

        for (status, guardrails, expected_code) in failing_cases {
            let rep = sample_report(false, status, guardrails);

            let mut human_out = Vec::new();
            let mut human_err = Vec::new();
            let human_res =
                finish_report_with_io(rep.clone(), false, false, &mut human_out, &mut human_err);
            assert!(
                human_res.is_err(),
                "human mode must fail closed for {status:?}"
            );
            let human_code = crate::errors::process_exit_code(&human_res, None);
            assert_eq!(
                human_code, expected_code,
                "unexpected human exit code for {status:?}"
            );

            for stream_json in [false, true] {
                let mut json_out = Vec::new();
                let mut json_err = Vec::new();
                let json_res = finish_report_with_io(
                    rep.clone(),
                    true,
                    stream_json,
                    &mut json_out,
                    &mut json_err,
                );
                assert!(
                    json_res.is_err(),
                    "JSON mode (stream={stream_json}) must fail closed for {status:?}"
                );
                let json_code = crate::errors::process_exit_code(&json_res, None);
                assert_eq!(
                    json_code, human_code,
                    "JSON vs human exit code mismatch for {status:?}"
                );
                let out_str = String::from_utf8(json_out).unwrap();
                if stream_json {
                    assert_eq!(out_str.trim().lines().count(), 1);
                }
                let parsed: serde_json::Value = serde_json::from_str(&out_str).unwrap();
                assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
                assert!(
                    json_err.is_empty(),
                    "JSON mode must not emit raw stderr noise"
                );
            }
        }

        // Synthetic defensive check: ok=true paired with NeedsSetup or Unverified still fails closed
        for bad_status in [AccessStatus::NeedsSetup, AccessStatus::Unverified] {
            let inconsistent = sample_report(true, bad_status, Vec::new());
            let mut out = Vec::new();
            let mut err = Vec::new();
            assert!(finish_report_with_io(inconsistent, true, false, &mut out, &mut err).is_err());
        }
    }

    #[tokio::test]
    async fn run_access_command_check_and_set_match_exit_codes_between_human_and_json() {
        let _out = crate::test_support::OutputStateGuard::hold();
        let tmp = tempfile::tempdir().unwrap();
        let untrusted_cfg = tmp.path().join("selfware.toml");
        std::fs::write(
            &untrusted_cfg,
            "endpoint = \"http://127.0.0.1:8787/v1\"\nmodel = \"boot-assistant\"\n",
        )
        .unwrap();

        // 1. `access check --kind trust` on an untrusted config fails with identical exit code in human and --json
        let check_human = AccessCommands::Check {
            kind: AccessCheckKindArg::Trust,
            path: Some(untrusted_cfg.to_string_lossy().to_string()),
            endpoint: None,
            serial: None,
            live: false,
            skip_adb: true,
            json: false,
        };
        let check_json = AccessCommands::Check {
            kind: AccessCheckKindArg::Trust,
            path: Some(untrusted_cfg.to_string_lossy().to_string()),
            endpoint: None,
            serial: None,
            live: false,
            skip_adb: true,
            json: true,
        };
        let res_h = run_access_command(&check_human, Some(&untrusted_cfg), false).await;
        let res_j = run_access_command(&check_json, Some(&untrusted_cfg), false).await;
        assert!(res_h.is_err() && res_j.is_err());
        assert_eq!(
            crate::errors::process_exit_code(&res_h, None),
            crate::errors::process_exit_code(&res_j, None)
        );
        assert_ne!(crate::errors::process_exit_code(&res_j, None), 0);

        // 2. `access set folder /` guardrail refusal fails with EXIT_SAFETY_ERROR (5) in both human and --json
        for json in [false, true] {
            let set_blocked = AccessCommands::Set {
                target: AccessSetCommands::Folder {
                    path: "/".to_string(),
                    remove: false,
                    list: AccessFolderListArg::Allowed,
                    trust: false,
                    apply: false,
                    dry_run: true,
                    json,
                },
            };
            let set_res = run_access_command(&set_blocked, Some(&untrusted_cfg), false).await;
            assert!(set_res.is_err());
            assert_eq!(
                crate::errors::process_exit_code(&set_res, None),
                crate::errors::EXIT_SAFETY_ERROR
            );
        }
    }
}
