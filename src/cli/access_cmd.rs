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

fn emit_human_report(report: &AccessReport) {
    let icon = if report.ok { "✓" } else { "✗" };
    println!(
        "{icon} access [{}] ({:?}): {}",
        report.kind.as_str(),
        report.status,
        report.action_taken
    );
    for c in &report.checks {
        let c_icon = if c.ok { "  ✓" } else { "  ✗" };
        println!("{c_icon} [{}] {}", c.id, c.summary);
    }
    if !report.guardrails_triggered.is_empty() {
        eprintln!("  guardrails: {}", report.guardrails_triggered.join(", "));
    }
    for rem in &report.remediation {
        println!("  remediation: {rem}");
    }
}

fn finish_report(report: AccessReport, as_json: bool, is_check: bool) -> Result<()> {
    let report = report.redacted();
    if as_json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        emit_human_report(&report);
    }

    if report.ok {
        return Ok(());
    }

    if report.is_safety_refusal() {
        return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
            command: format!("access {}", report.kind.as_str()),
            reason: report.action_taken,
        })
        .into());
    }
    if is_check
        && as_json
        && matches!(
            report.status,
            AccessStatus::NeedsSetup | AccessStatus::Untrusted | AccessStatus::StaleTrust
        )
    {
        return Ok(());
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

pub(crate) async fn run_access_command(
    command: &AccessCommands,
    config_path: Option<&Path>,
    json_global: bool,
) -> Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let as_json = json_global || access_command_wants_json(command);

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
            finish_report(report, as_json, true)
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
            finish_report(report, as_json, false)
        }
    }
}
