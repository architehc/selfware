//! `selfware boot --check`: self-test for the boot assistant and the current
//! config. Every line is PASS / FAIL / SKIP; the command never hard-fails —
//! callers inspect the results and decide the exit code.

use std::path::{Path, PathBuf};

use crate::config::Config;

use super::chat;
use super::env_doctor;
use super::model;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootCheckStatus {
    Pass,
    Fail,
    Skip,
}

impl BootCheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            BootCheckStatus::Pass => "PASS",
            BootCheckStatus::Fail => "FAIL",
            BootCheckStatus::Skip => "SKIP",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BootCheck {
    pub name: String,
    pub status: BootCheckStatus,
    pub detail: String,
}

impl BootCheck {
    pub fn pass(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: BootCheckStatus::Pass,
            detail: detail.into(),
        }
    }

    pub fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: BootCheckStatus::Fail,
            detail: detail.into(),
        }
    }

    pub fn skip(name: &str, detail: impl Into<String>) -> Self {
        Self {
            name: name.to_string(),
            status: BootCheckStatus::Skip,
            detail: detail.into(),
        }
    }

    pub fn render(&self) -> String {
        format!("[{}] {} — {}", self.status.label(), self.name, self.detail)
    }
}

/// Check 1: model file present and sha256-verified. SKIP (with a note) when
/// the model was never downloaded — it's optional.
pub fn check_model_file(dir: &Path) -> BootCheck {
    let default_path = model::model_path_in(dir);
    let candidate = if default_path.is_file() {
        Some(default_path)
    } else {
        model::BOOT_MODELS
            .iter()
            .map(|spec| dir.join(spec.file_name))
            .find(|p| p.is_file())
    };
    let Some(path) = candidate else {
        if dir == model::boot_dir() {
            if let Some(bundled) = model::find_bundled_model() {
                return BootCheck::pass(
                    "boot model file",
                    format!("{} (sha256 ok)", bundled.display()),
                );
            }
        }
        return BootCheck::skip(
            "boot model file",
            "not downloaded (optional — fetched on first `selfware boot --chat`)",
        );
    };
    match model::verify_model_file(&path) {
        Ok(true) => BootCheck::pass("boot model file", format!("{} (sha256 ok)", path.display())),
        Ok(false) => BootCheck::fail(
            "boot model file",
            format!(
                "{} sha256/size mismatch — delete it and re-run `selfware boot --chat`",
                path.display()
            ),
        ),
        Err(e) => BootCheck::fail("boot model file", format!("cannot verify: {:#}", e)),
    }
}

/// Windows NTSTATUS `STATUS_DLL_NOT_FOUND` (`0xC0000135` = `-1073741515i32`).
const WINDOWS_STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135u32 as i32;

/// Return an actionable hint when a child process (such as `llama-server.exe`)
/// exits with Windows `STATUS_DLL_NOT_FOUND` (`0xC0000135` / `-1073741515`),
/// which indicates missing Microsoft Visual C++ 2015-2022 Redistributable
/// runtime DLLs (`VCRUNTIME140.dll` / `MSVCP140.dll`).
///
/// The returned hint directs the user to the official Microsoft Visual C++
/// 2015-2022 Redistributable installer
/// (`https://aka.ms/vs/17/release/vc_redist.x64.exe`).
pub fn windows_missing_dll_hint(exit_code: Option<i32>) -> Option<&'static str> {
    match exit_code {
        Some(code) if code == WINDOWS_STATUS_DLL_NOT_FOUND => Some(
            "Windows STATUS_DLL_NOT_FOUND (0xC0000135): missing VCRUNTIME140.dll / MSVCP140.dll. Install the Microsoft Visual C++ 2015-2022 Redistributable (x64): https://aka.ms/vs/17/release/vc_redist.x64.exe (or keep the bundled vcruntime140.dll, vcruntime140_1.dll, and msvcp140.dll beside llama-server.exe).",
        ),
        _ => None,
    }
}

/// Check 2: verified pinned llama-server discoverable via bundled bin/, boot_dir, PATH, or LLAMA_SERVER.
pub fn check_llama_server() -> BootCheck {
    match model::find_llama_server() {
        Some(path) => BootCheck::pass("llama-server", path.display().to_string()),
        None => {
            if let Ok(raw) = std::env::var("LLAMA_SERVER") {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    return BootCheck::fail(
                        "llama-server",
                        format!(
                            "LLAMA_SERVER override `{trimmed}` is missing, symlinked, or lacks verified pinned runtime digest ({})",
                            model::LLAMA_INSTALL_HINT
                        ),
                    );
                }
            }
            BootCheck::fail("llama-server", model::LLAMA_INSTALL_HINT)
        }
    }
}

/// Check 2b: host RAM and disk-space readiness for the configured or shipped
/// local model (`LFM3-1.7B-GSQ` 64k/128k/256k or `FunctionGemma 270M` 32k),
/// plus an actionable optimization tip.
pub fn check_resource_readiness(dir: &Path, config: Option<&Config>) -> BootCheck {
    let (model_id, ctx_size) = match config {
        Some(cfg) if model::find_boot_model_spec(&cfg.model).is_some() => {
            (Some(cfg.model.as_str()), Some(cfg.context_length))
        }
        _ => (Some(model::SHIPPED_BOOT_MODEL_ID), None),
    };
    let readiness = model::check_model_resource_readiness(model_id, ctx_size, dir);
    let mut detail = readiness.summary_line();
    if let Some(tip) = readiness.tips.first() {
        detail.push_str(" | ");
        detail.push_str(tip);
    }
    if readiness.is_ready() {
        BootCheck::pass("host RAM & disk readiness", detail)
    } else {
        BootCheck::fail("host RAM & disk readiness", detail)
    }
}

/// What the round-trip check should do, decided from the earlier results so
/// the planner is testable without touching the machine.
pub enum RoundTripPlan {
    Skip(&'static str),
    Run { server: PathBuf, model: PathBuf },
}

pub fn plan_round_trip(model_check: &BootCheck, server_check: &BootCheck) -> RoundTripPlan {
    if model_check.status != BootCheckStatus::Pass {
        return RoundTripPlan::Skip("no verified model");
    }
    if server_check.status != BootCheckStatus::Pass {
        return RoundTripPlan::Skip("no llama-server");
    }
    let boot = model::boot_dir();
    let default_model = model::model_path_in(&boot);
    let model = if default_model.is_file() {
        default_model
    } else {
        model::BOOT_MODELS
            .iter()
            .map(|spec| boot.join(spec.file_name))
            .find(|p| p.is_file())
            .or_else(model::find_bundled_model)
            .unwrap_or(default_model)
    };
    RoundTripPlan::Run {
        server: PathBuf::from(&server_check.detail),
        model,
    }
}

pub(crate) fn build_round_trip_probe_body() -> serde_json::Value {
    serde_json::json!({
        "model": model::SERVER_ALIAS,
        "messages": [
            {
                "role": "user",
                "content": "Call report_boot_status with token set to boot-ok.",
            }
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": "report_boot_status",
                    "description": "Report the exact boot health-check token.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "token": {
                                "type": "string",
                                "description": "Exact health-check token to report.",
                            }
                        },
                        "required": ["token"],
                    },
                },
            }
        ],
        "temperature": 0.0,
        "max_tokens": 48,
        "stop": ["<end_of_turn>"],
        "stream": false,
    })
}

fn is_exact_boot_ok_tool_call(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("<start_function_call>call:report_boot_status") else {
        return false;
    };
    let Some((args_raw, _)) = rest.split_once("<end_function_call>") else {
        return false;
    };
    let args = args_raw.trim();
    if args == "{token:<escape>boot-ok<escape>}" || args == "{token:\"boot-ok\"}" {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(args)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .is_some_and(|obj| {
            obj.len() == 1 && obj.get("token").and_then(|v| v.as_str()) == Some("boot-ok")
        })
}

pub(crate) fn evaluate_round_trip_reply(result: anyhow::Result<String>) -> BootCheck {
    match result {
        Ok(reply) if reply.trim() == "boot-ok" || is_exact_boot_ok_tool_call(reply.trim()) => {
            BootCheck::pass(
                "canned round-trip",
                "assistant replied with exact token `boot-ok`",
            )
        }
        Ok(reply) if reply.trim().is_empty() => {
            BootCheck::fail("canned round-trip", "assistant returned an empty reply")
        }
        Ok(reply) => {
            let preview: String = reply.trim().chars().take(64).collect();
            BootCheck::fail(
                "canned round-trip",
                format!(
                    "expected exact reply `boot-ok`, got `{}`",
                    crate::safety::redact::redact_secrets(&preview)
                ),
            )
        }
        Err(e) => BootCheck::fail("canned round-trip", format!("{:#}", e)),
    }
}

#[cfg(test)]
pub(crate) async fn check_round_trip_against_url(base_url: &str) -> BootCheck {
    check_round_trip_against_url_with_offline(base_url, false).await
}

pub(crate) async fn check_round_trip_against_url_with_offline(
    base_url: &str,
    config_offline: bool,
) -> BootCheck {
    let result = async {
        crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
            base_url,
            config_offline,
        )?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(120))
            .build()?;
        let body = build_round_trip_probe_body();
        chat::ask_once(&client, base_url, &body).await
    }
    .await;
    evaluate_round_trip_reply(result)
}

/// Check 3: boot the server and ask a canned question; PASS only when the
/// trimmed reply equals `boot-ok`. Skipped unless checks 1+2 passed.
async fn check_round_trip(plan: RoundTripPlan, config_offline: bool) -> BootCheck {
    let (server, model) = match plan {
        RoundTripPlan::Skip(reason) => return BootCheck::skip("canned round-trip", reason),
        RoundTripPlan::Run { server, model } => (server, model),
    };
    if model::is_boot_server_healthy(model::SERVER_PORT).await {
        let base_url = format!("http://127.0.0.1:{}/v1", model::SERVER_PORT);
        return check_round_trip_against_url_with_offline(&base_url, config_offline).await;
    }
    match model::spawn_server(&server, &model, model::SERVER_PORT).await {
        Ok(guard) => {
            check_round_trip_against_url_with_offline(&guard.base_url(), config_offline).await
        }
        Err(e) => BootCheck::fail("canned round-trip", format!("{:#}", e)),
    }
}

/// Retarget an unconfigured default config (e.g. `deepseek-v4.1-flash`) cleanly
/// onto the local `boot-assistant` FunctionGemma endpoint, clearing prior
/// profile overrides (`max_tokens = 65_536`, `temperature = 0.6`, `extra_body`).
pub(crate) fn retarget_default_config_to_boot_assistant(effective_config: &mut Config) {
    effective_config.endpoint = format!("http://127.0.0.1:{}/v1", model::SERVER_PORT);
    effective_config.apply_cli_model_override(model::SHIPPED_BOOT_MODEL_ID.to_string());
    if !crate::config::unpack::provenance_is_user_set(effective_config, "context_length") {
        effective_config.context_length = model::FUNCTIONGEMMA_CTX_32K;
    }
    effective_config.sync_default_model_profile();
}

/// Check 4: the CURRENT config (the one this invocation loaded) passes
/// llm-doctor.
async fn check_current_config(config: &Config) -> BootCheck {
    let offline_forced = crate::boot::offline_fallback::is_offline_forced(config);
    let mut effective_config = config.clone();
    if effective_config.loaded_config_path().is_none()
        && effective_config.source_of("endpoint") == crate::config::ConfigSource::Default
        && effective_config.source_of("model") == crate::config::ConfigSource::Default
        && model::find_llama_server().is_some()
    {
        retarget_default_config_to_boot_assistant(&mut effective_config);
    }
    if let Err(e) = crate::boot::offline_fallback::ensure_endpoint_allowed_for_offline_state(
        &effective_config.endpoint,
        offline_forced,
    ) {
        return BootCheck::fail("current config llm-doctor", format!("{:#}", e));
    }
    if crate::config::requires_explicit_unattended_provider_decision(
        &effective_config,
        offline_forced,
    ) {
        return BootCheck::fail(
            "current config llm-doctor",
            format!(
                "unconfigured: skipped contacting compiled hosted default `{}` without explicit provider configuration — run `selfware guide --use lfm3 --yes` or `selfware boot`",
                crate::config::redact_endpoint(&effective_config.endpoint)
            ),
        );
    }
    if model::is_boot_server_endpoint(&effective_config.endpoint) {
        let already_running =
            model::find_healthy_boot_server_port(Some(&effective_config.model)).await;
        if already_running.is_none()
            && !model::has_verified_cached_boot_model(&effective_config.model, &model::boot_dir())
        {
            return BootCheck::fail(
                "current config llm-doctor",
                format!(
                    "configured local model `{}` is not cached in `{}` (`boot --check` is read-only and skips unprompted downloads — run `selfware guide --use lfm3 --yes` or `selfware models download <slug> --yes`)",
                    effective_config.model,
                    model::boot_dir().display()
                ),
            );
        }
        let context_explicit =
            crate::config::unpack::provenance_is_user_set(&effective_config, "context_length");
        match model::ensure_background_boot_server_for_model_with_context_provenance(
            Some(&effective_config.model),
            Some(effective_config.context_length),
            context_explicit,
        )
        .await
        {
            Ok(base_url) => {
                if !context_explicit {
                    if let Some(actual_ctx) = model::active_native_boot_server_context() {
                        effective_config.context_length = actual_ctx;
                    }
                }
                if model::active_boot_server_kind() == Some(crate::engine::EngineKind::StubHarness)
                {
                    return BootCheck::fail(
                        "current config llm-doctor",
                        format!(
                            "local endpoint {base_url} fell back to non-neural StubHarness — install llama-server or verify model integrity"
                        ),
                    );
                }
                effective_config.endpoint = base_url;
                effective_config.sync_default_model_profile();
            }
            Err(e) => {
                return BootCheck::fail("current config llm-doctor", format!("{:#}", e));
            }
        }
    }
    match crate::llm_doctor::run_llm_doctor_report(&effective_config).await {
        Ok(report) if !report.had_failures => {
            BootCheck::pass("current config llm-doctor", "no failures")
        }
        Ok(_) => BootCheck::fail(
            "current config llm-doctor",
            "one or more FAIL checks above — run `selfware boot` to repair",
        ),
        Err(e) => BootCheck::fail("current config llm-doctor", format!("{:#}", e)),
    }
}

/// Convert an [`env_doctor::EnvironmentPreflightReport`] into [`BootCheck`] rows
/// so `selfware boot --check` surfaces environment hazards (`proxy_localhost_trap`,
/// `broken_ssl_cert_path`, `unwritable_tmpdir`, `low_fd_limit`, etc.) honestly.
///
/// `Fail` findings become [`BootCheckStatus::Fail`]; advisory `Warn` findings
/// (such as `low_fd_limit`) render as [`BootCheckStatus::Skip`] with a `WARN:`
/// prefix so they remain clearly visible without falsely failing healthy hosts.
pub fn checks_from_env_report(report: &env_doctor::EnvironmentPreflightReport) -> Vec<BootCheck> {
    if report.fail_count == 0 && report.warn_count == 0 {
        return vec![BootCheck::pass(
            "environment preflight",
            format!(
                "{} checks passed (no environment hazards detected)",
                report.pass_count
            ),
        )];
    }

    let mut out = Vec::new();
    if report.fail_count == 0 {
        out.push(BootCheck::pass(
            "environment preflight",
            format!(
                "{} checks passed, {} warning(s)",
                report.pass_count, report.warn_count
            ),
        ));
    }

    for finding in &report.findings {
        let detail = if finding.remediation.is_empty() {
            finding.summary.clone()
        } else {
            format!("{} | fix: {}", finding.summary, finding.remediation)
        };
        match finding.severity {
            env_doctor::EnvCheckSeverity::Fail => {
                out.push(BootCheck::fail(&format!("env: {}", finding.id), detail));
            }
            env_doctor::EnvCheckSeverity::Warn => {
                out.push(BootCheck::skip(
                    &format!("env: {}", finding.id),
                    format!("WARN: {detail}"),
                ));
            }
            env_doctor::EnvCheckSeverity::Pass => {}
        }
    }

    out
}

/// Check 2c: deterministic environment preflight hazards (`proxy_localhost_trap`,
/// `broken_ssl_cert_path`, `unwritable_tmpdir`, `low_fd_limit`, config/auth sanity).
pub fn check_environment_preflight(dir: &Path, config: Option<&Config>) -> Vec<BootCheck> {
    let mut input = env_doctor::EnvironmentPreflightInput::from_host(
        dir.to_path_buf(),
        config.and_then(|c| c.loaded_config_path().map(Path::to_path_buf)),
        config.map(|c| c.endpoint.clone()),
        config.map(|c| c.model.clone()),
        config.and_then(|c| c.api_key.as_ref().map(|k| k.expose().to_string())),
    );
    if let Some(cfg) = config {
        input.context_length = Some(cfg.context_length);
        input.max_tokens = Some(cfg.max_tokens);
    }
    let report = env_doctor::run_environment_preflight(&input);
    checks_from_env_report(&report)
}

/// Run all checks; never returns Err. `true` when nothing failed (SKIP is
/// fine — the model is optional).
pub async fn run_boot_check(config: &Config) -> (Vec<BootCheck>, bool) {
    run_boot_check_with_config(Ok(config)).await
}

/// Configuration load errors are diagnostic results, so the remaining
/// recovery checks are still available when the current TOML is broken.
pub async fn run_boot_check_with_config(config: Result<&Config, &str>) -> (Vec<BootCheck>, bool) {
    let boot_dir = model::boot_dir();
    let config_offline = config
        .ok()
        .is_some_and(crate::boot::offline_fallback::is_offline_forced);
    let model_check = check_model_file(&boot_dir);
    let server_check = check_llama_server();
    let resource_check = check_resource_readiness(&boot_dir, config.ok());
    let env_checks = check_environment_preflight(&boot_dir, config.ok());
    let round_trip =
        check_round_trip(plan_round_trip(&model_check, &server_check), config_offline).await;
    let doctor = match config {
        Ok(config) => check_current_config(config).await,
        Err(error) => BootCheck::fail(
            "current config",
            crate::safety::redact::redact_secrets(error).into_owned(),
        ),
    };

    let mut checks = vec![model_check, server_check, resource_check];
    checks.extend(env_checks);
    checks.push(round_trip);
    checks.push(doctor);
    let ok = checks.iter().all(|c| c.status != BootCheckStatus::Fail);
    (checks, ok)
}

#[cfg(test)]
#[path = "../../tests/unit/boot/check_test.rs"]
mod tests;

#[cfg(test)]
mod a_p2_21_offline_boot_check_tests {
    use super::*;

    #[tokio::test]
    async fn boot_check_refuses_non_loopback_urls_under_process_and_config_offline_mode() {
        // 1. Process-wide `--offline` latch blocks non-loopback round-trip URL before network I/O.
        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(true);
            let blocked = check_round_trip_against_url("https://llm.selfware.design/v1").await;
            assert_eq!(blocked.status, BootCheckStatus::Fail);
            assert!(
                blocked.detail.contains("offline_egress_blocked"),
                "detail={}",
                blocked.detail
            );
        }

        // 2. Config `agent.offline_mode = true` blocks non-loopback round-trip AND `check_current_config`
        //    even when the process-wide offline latch is false.
        {
            let _offline = crate::boot::offline_fallback::ScopedProcessOfflineMode::enter(false);
            let blocked_cfg_rt =
                check_round_trip_against_url_with_offline("https://api.example.com/v1", true).await;
            assert_eq!(blocked_cfg_rt.status, BootCheckStatus::Fail);
            assert!(
                blocked_cfg_rt.detail.contains("offline_egress_blocked"),
                "detail={}",
                blocked_cfg_rt.detail
            );

            let mut cfg = Config {
                endpoint: "https://api.example.com/v1".to_string(),
                model: "remote-model".to_string(),
                ..Config::default()
            };
            cfg.agent.offline_mode = true;
            cfg.sources.set(
                "endpoint",
                crate::config::ConfigSource::ConfigFile(std::path::PathBuf::from("selfware.toml")),
            );
            cfg.sources.set(
                "model",
                crate::config::ConfigSource::ConfigFile(std::path::PathBuf::from("selfware.toml")),
            );

            let doctor_check = check_current_config(&cfg).await;
            assert_eq!(doctor_check.status, BootCheckStatus::Fail);
            assert!(
                doctor_check.detail.contains("offline_egress_blocked"),
                "detail={}",
                doctor_check.detail
            );
        }
    }
}
