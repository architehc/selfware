//! Process Management Tools
//!
//! Tools for managing background processes like dev servers, file watchers,
//! and database connections. Essential for web/mobile development workflows.

use super::Tool;
use crate::process_manager::{
    find_available_port, is_port_available, port_info, ProcessConfig, ProcessInventory,
    ProcessManager, ProcessReconcileReport,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use tokio::sync::RwLock;

/// Global process manager instance
static PROCESS_MANAGER: LazyLock<Arc<RwLock<ProcessManager>>> =
    LazyLock::new(|| Arc::new(RwLock::new(ProcessManager::new())));

/// Test builds only: pruning inactive entries from the global manager (every
/// `Agent::new` does it) waits while a test that inspects an inactive entry
/// holds this, so a parallel agent test cannot prune the entry mid-test.
#[cfg(test)]
pub(crate) static PRUNE_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub struct ProcessStart;
pub struct ProcessStop;
pub struct ProcessList;
pub struct ProcessLogs;
pub struct ProcessRestart;
pub struct PortCheck;

pub(crate) fn sanitize_process_summary(
    mut summary: crate::process_manager::ProcessSummary,
) -> crate::process_manager::ProcessSummary {
    summary.command = crate::api::usage::redact_and_bound_preview(&summary.command, 200);
    summary.args = crate::api::usage::redact_command_args_for_log(&summary.args);
    crate::safety::redact::redact_multiline_pem_log_lines(&mut summary.recent_logs);
    for line in &mut summary.recent_logs {
        line.content = crate::api::usage::redact_and_bound_preview(&line.content, 1024);
    }
    summary
}

pub(crate) fn sanitize_process_env_for_diagnostics(
    env: &HashMap<String, String>,
) -> HashMap<String, String> {
    let env_val = serde_json::json!({ "env": env });
    let redacted = crate::api::usage::redact_json_value_secrets(&env_val);
    redacted
        .get("env")
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or("[REDACTED]").to_string()))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn sanitize_process_inventory(mut inv: ProcessInventory) -> ProcessInventory {
    inv.processes = inv
        .processes
        .into_iter()
        .map(sanitize_process_summary)
        .collect();
    inv
}

#[async_trait]
impl Tool for ProcessStart {
    fn name(&self) -> &str {
        "process_start"
    }

    fn description(&self) -> &str {
        "Start a background process (e.g., dev server, file watcher). The process persists across agent steps \
         and is stopped when the current task ends, unless keep=true (use keep for a server the user \
         wants left running; it stays listed in `selfware resources`). \
         If the same id is already running with the same configuration, the existing process is reused. \
         Use health_check_pattern to wait for readiness (e.g., 'Ready on http' for Next.js, 'Compiled successfully' for webpack). \
         When expected_port is provided, selfware automatically reserves that port until the child is spawned."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Unique identifier for this process (e.g., 'dev-server', 'db-watcher')"
                },
                "command": {
                    "type": "string",
                    "description": "Command to execute (e.g., 'npm', 'cargo', 'python')"
                },
                "args": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Command arguments (e.g., ['run', 'dev'] for npm)"
                },
                "cwd": {
                    "type": "string",
                    "description": "Working directory (defaults to current)"
                },
                "env": {
                    "type": "object",
                    "additionalProperties": {"type": "string"},
                    "description": "Environment variables to set"
                },
                "health_check_pattern": {
                    "type": "string",
                    "description": "Regex pattern that indicates the process is ready (e.g., 'Ready|Compiled|Listening')"
                },
                "health_check_timeout_secs": {
                    "type": "integer",
                    "description": "Timeout for health check in seconds (default: 60)"
                },
                "expected_port": {
                    "type": "integer",
                    "description": "Port the process will listen on (used for conflict detection)"
                },
                "auto_restart": {
                    "type": "boolean",
                    "default": false,
                    "description": "Automatically restart if the process crashes"
                },
                "max_restart_attempts": {
                    "type": "integer",
                    "default": 3,
                    "description": "Maximum restart attempts (0 = unlimited)"
                },
                "keep": {
                    "type": "boolean",
                    "default": false,
                    "description": "Keep the process running after the current task ends (default: stopped at task end)"
                }
            },
            "required": ["id", "command"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .context("Missing required parameter: id")?
            .to_string();

        let command = args
            .get("command")
            .and_then(|v| v.as_str())
            .context("Missing required parameter: command")?
            .to_string();

        const FORBIDDEN_CHARS: &[char] = &[';', '&', '|', '`', '$', '(', ')', '<', '>'];
        if command.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
            anyhow::bail!("Blocked forbidden metacharacter in process command.");
        }

        let args_list: Vec<String> = match args.get("args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(arr)) => {
                let mut out = Vec::with_capacity(arr.len());
                for (idx, item) in arr.iter().enumerate() {
                    let Some(s) = item.as_str() else {
                        anyhow::bail!(
                            "Invalid parameter `args[{}]` for process_start: expected string, got {}",
                            idx,
                            super::json_value_type_label(item)
                        );
                    };
                    out.push(s.to_string());
                }
                out
            }
            Some(other) => {
                anyhow::bail!(
                    "Invalid parameter `args` for process_start: expected array of strings, got {}",
                    super::json_value_type_label(other)
                );
            }
        };

        // Defense-in-depth: validate each argument for shell metacharacters.
        // Although args are passed via Command::args() (not through a shell),
        // which is inherently safe against shell injection, we still reject
        // suspicious characters to prevent abuse when the command itself is a
        // shell (e.g. "sh" with args ["-c", "rm -rf /"]).
        for (i, arg) in args_list.iter().enumerate() {
            if arg.chars().any(|c| FORBIDDEN_CHARS.contains(&c)) {
                anyhow::bail!(
                    "Blocked forbidden shell metacharacter in argument {}: {:?}",
                    i,
                    crate::api::usage::redact_and_bound_preview(arg, 200)
                );
            }
        }

        // A relative `cwd` (and the default) resolve against the agent's
        // workspace root, not the process cwd. Reject `..` traversal
        // consistently with `shell_exec`.
        let cwd = match args.get("cwd").and_then(|v| v.as_str()) {
            Some(s) => {
                let cwd_path = std::path::Path::new(s);
                for component in cwd_path.components() {
                    if let std::path::Component::ParentDir = component {
                        anyhow::bail!(
                            "cwd must not contain path traversal (..): {}",
                            crate::api::usage::redact_and_bound_preview(s, 200)
                        );
                    }
                }
                Some(crate::tools::workspace_root::anchor_path(cwd_path))
            }
            None => crate::tools::workspace_root::current().command_dir(),
        };

        let mut env: HashMap<String, String> = match args.get("env") {
            None | Some(Value::Null) => HashMap::new(),
            Some(Value::Object(obj)) => {
                let mut out = HashMap::with_capacity(obj.len());
                for (k, v) in obj {
                    let Some(s) = v.as_str() else {
                        anyhow::bail!(
                            "Invalid parameter `env.{}` for process_start: expected string, got {}",
                            crate::api::usage::redact_and_bound_preview(k, 120),
                            super::json_value_type_label(v)
                        );
                    };
                    out.insert(k.clone(), s.to_string());
                }
                out
            }
            Some(other) => {
                anyhow::bail!(
                    "Invalid parameter `env` for process_start: expected JSON object of strings, got {}",
                    super::json_value_type_label(other)
                );
            }
        };

        for (name, value) in &env {
            let safe_name = crate::api::usage::redact_and_bound_preview(name, 120);
            if name.is_empty() || name.contains('=') {
                anyhow::bail!(
                    "Environment variable name must not be empty or contain '=': {}",
                    safe_name
                );
            }
            if name.contains('\0') {
                anyhow::bail!(
                    "Environment variable name must not contain null bytes: {}",
                    safe_name
                );
            }
            if value.contains('\0') {
                anyhow::bail!(
                    "Environment variable value must not contain null bytes (var: {})",
                    safe_name
                );
            }
            if crate::safety::git_exec::is_git_config_env(name) {
                anyhow::bail!(
                    "Environment variable '{}' is not allowed in process_start env (git config override)",
                    safe_name
                );
            }
            if crate::safety::checker::validation::is_denied_process_env_var(name, Some(value)) {
                anyhow::bail!(
                    "Environment variable '{}' is not allowed in process_start env (injection risk)",
                    safe_name
                );
            }
        }

        let health_check_pattern = args
            .get("health_check_pattern")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let health_check_timeout_secs = args
            .get("health_check_timeout_secs")
            .and_then(|v| v.as_u64());

        let expected_port = args
            .get("expected_port")
            .and_then(|v| v.as_u64())
            .map(|p| p as u16);

        let auto_restart = args
            .get("auto_restart")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let max_restart_attempts = args
            .get("max_restart_attempts")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as u32;

        super::enforce_offline_process_command(
            &command,
            &args_list,
            &env,
            cwd.as_deref(),
            "process_start",
        )?;
        super::apply_offline_env_map(&mut env);

        let config = ProcessConfig {
            id,
            command,
            args: args_list,
            cwd,
            env,
            health_check_pattern,
            health_check_timeout_secs,
            expected_port,
            auto_restart,
            max_restart_attempts,
        };

        let keep = args.get("keep").and_then(|v| v.as_bool()).unwrap_or(false);

        tracing::debug!(
            id = %config.id,
            command = %crate::api::usage::redact_and_bound_preview(&config.command, 200),
            args = ?crate::api::usage::redact_command_args_for_log(&config.args),
            env = ?sanitize_process_env_for_diagnostics(&config.env),
            "Starting managed background process"
        );
        let manager = PROCESS_MANAGER.read().await;
        let summary = manager.start_tracked(config, keep).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
            )
        })?;

        // Double-check: the process manager should now return Err for failure
        // states, but guard against future regressions by checking status here.
        use crate::process_manager::ProcessStatus;
        let summary = sanitize_process_summary(summary);
        match &summary.status {
            ProcessStatus::Running => Ok(serde_json::to_value(summary)?),
            ProcessStatus::HealthCheckFailed => {
                anyhow::bail!(
                    "Process '{}' started but health check failed. Check logs with process_logs.",
                    summary.id
                );
            }
            ProcessStatus::Crashed { exit_code } => {
                anyhow::bail!(
                    "Process '{}' exited immediately with code {}. Check logs with process_logs.",
                    summary.id,
                    exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "unknown".to_string()),
                );
            }
            other => {
                // Starting, Restarting, Stopped -- none should happen here
                // but surface it clearly rather than silently succeeding
                anyhow::bail!(
                    "Process '{}' is in unexpected state {:?} after start. Check logs with process_logs.",
                    summary.id,
                    other,
                );
            }
        }
    }
}

#[async_trait]
impl Tool for ProcessStop {
    fn name(&self) -> &str {
        "process_stop"
    }

    fn description(&self) -> &str {
        "Stop a managed background process. Use force=true for immediate termination."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Process identifier"
                },
                "force": {
                    "type": "boolean",
                    "default": false,
                    "description": "Force kill (SIGKILL) instead of graceful shutdown (SIGTERM)"
                }
            },
            "required": ["id"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .context("Missing required parameter: id")?;

        let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);

        let manager = PROCESS_MANAGER.read().await;
        let summary = manager.stop(id, force).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
            )
        })?;
        // `stop` returns only after the child was reaped (or it had already
        // exited), so its registry entry is confirmed released.
        release_managed(id);

        Ok(serde_json::to_value(sanitize_process_summary(summary))?)
    }
}

#[async_trait]
impl Tool for ProcessList {
    fn name(&self) -> &str {
        "process_list"
    }

    fn description(&self) -> &str {
        "List all managed background processes with their status, uptime, and recent logs."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {}
        })
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let manager = PROCESS_MANAGER.read().await;
        let processes: Vec<_> = manager
            .list()
            .await
            .into_iter()
            .map(sanitize_process_summary)
            .collect();

        Ok(serde_json::json!({
            "processes": processes,
            "count": processes.len()
        }))
    }
}

#[async_trait]
impl Tool for ProcessLogs {
    fn name(&self) -> &str {
        "process_logs"
    }

    fn description(&self) -> &str {
        "Get recent log output from a managed process. Useful for debugging startup issues or runtime errors."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Process identifier"
                },
                "lines": {
                    "type": "integer",
                    "default": 50,
                    "description": "Number of recent log lines to retrieve (max 500)"
                }
            },
            "required": ["id"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .context("Missing required parameter: id")?;

        let lines = args
            .get("lines")
            .and_then(|v| v.as_u64())
            .unwrap_or(50)
            .min(500) as usize;

        let manager = PROCESS_MANAGER.read().await;
        let mut snapshot = manager.logs_with_meta(id, lines).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
            )
        })?;
        crate::safety::redact::redact_multiline_pem_log_lines(&mut snapshot.logs);
        for line in &mut snapshot.logs {
            line.content = crate::api::usage::redact_and_bound_preview(&line.content, 1024);
        }
        let summary = manager.get(id).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
            )
        })?;

        Ok(serde_json::json!({
            "id": id,
            "status": summary.status,
            "logs": snapshot.logs,
            "log_count": snapshot.logs.len(),
            "buffered_lines": snapshot.buffered_lines,
            "total_lines_emitted": snapshot.total_lines_emitted,
            "dropped_lines": snapshot.dropped_lines,
            "omitted_lines": snapshot.omitted_lines,
            "lines_char_truncated": snapshot.lines_char_truncated,
            "truncated": snapshot.truncated
        }))
    }
}

#[async_trait]
impl Tool for ProcessRestart {
    fn name(&self) -> &str {
        "process_restart"
    }

    fn description(&self) -> &str {
        "Restart a managed process. Useful after configuration changes or to recover from errors."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Process identifier"
                }
            },
            "required": ["id"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .context("Missing required parameter: id")?;

        let manager = PROCESS_MANAGER.read().await;
        if crate::boot::offline_fallback::is_process_offline_mode() {
            if let Ok(existing) = manager.get(id).await {
                super::enforce_offline_process_command(
                    &existing.command,
                    &existing.args,
                    &HashMap::new(),
                    None,
                    "process_restart",
                )?;
            }
        }
        let summary = manager.restart_tracked(id).await.map_err(|e| {
            anyhow::anyhow!(
                "{}",
                crate::api::usage::redact_and_bound_preview(&format!("{e:#}"), 512)
            )
        })?;

        use crate::process_manager::ProcessStatus;
        let summary = sanitize_process_summary(summary);
        match &summary.status {
            ProcessStatus::Running => Ok(serde_json::to_value(summary)?),
            ProcessStatus::HealthCheckFailed => {
                anyhow::bail!(
                    "Process '{}' restarted but health check failed. Check logs with process_logs.",
                    summary.id
                );
            }
            ProcessStatus::Crashed { exit_code } => {
                anyhow::bail!(
                    "Process '{}' exited immediately after restart with code {}. Check logs with process_logs.",
                    summary.id,
                    exit_code
                        .map(|c| c.to_string())
                        .unwrap_or_else(|| "unknown".to_string()),
                );
            }
            other => {
                anyhow::bail!(
                    "Process '{}' is in unexpected state {:?} after restart. Check logs with process_logs.",
                    summary.id,
                    other,
                );
            }
        }
    }
}

#[async_trait]
impl Tool for PortCheck {
    fn name(&self) -> &str {
        "port_check"
    }

    fn description(&self) -> &str {
        "Check port availability and find open ports. Use reserve=true to hold a port for a later process_start call and reduce races."
    }

    fn schema(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "port": {
                    "type": "integer",
                    "description": "Specific port to check"
                },
                "find_available": {
                    "type": "boolean",
                    "default": false,
                    "description": "Find an available port in the range"
                },
                "reserve": {
                    "type": "boolean",
                    "default": false,
                    "description": "Reserve the checked/found port until process_start consumes it or cleanup runs"
                },
                "range_start": {
                    "type": "integer",
                    "default": 3000,
                    "description": "Start of port range to search"
                },
                "range_end": {
                    "type": "integer",
                    "default": 9000,
                    "description": "End of port range to search"
                }
            }
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let specific_port = args.get("port").and_then(|v| v.as_u64()).map(|p| p as u16);

        let find_available = args
            .get("find_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let reserve = args
            .get("reserve")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let range_start = args
            .get("range_start")
            .and_then(|v| v.as_u64())
            .unwrap_or(3000) as u16;

        let range_end = args
            .get("range_end")
            .and_then(|v| v.as_u64())
            .unwrap_or(9000) as u16;

        let manager = PROCESS_MANAGER.read().await;

        if let Some(port) = specific_port {
            if reserve {
                manager.reserve_port(port).await?;
                return Ok(serde_json::json!({
                    "port": port,
                    "available": true,
                    "reserved": true,
                    "reservation_ttl_secs": 30
                }));
            }

            let reserved = manager.has_reserved_port(port).await;
            let available = is_port_available(port).await;
            let info = if !available {
                port_info(port)
                    .await
                    .map(|s| crate::api::usage::redact_and_bound_preview(&s, 300))
            } else {
                None
            };

            return Ok(serde_json::json!({
                "port": port,
                "available": available,
                "reserved": reserved,
                "process_info": info
            }));
        }

        if find_available {
            let port = if reserve {
                Some(
                    manager
                        .reserve_available_port(range_start, range_end)
                        .await?,
                )
            } else {
                find_available_port(range_start, range_end).await
            };
            let reserved = reserve && port.is_some();
            return Ok(serde_json::json!({
                "available_port": port,
                "range_searched": format!("{}-{}", range_start, range_end),
                "reserved": reserved
            }));
        }

        // Default: check common dev ports
        let common_ports = [3000, 3001, 4000, 5000, 5173, 8000, 8080, 8888, 9000];
        let mut results = Vec::new();

        for port in common_ports {
            let available = is_port_available(port).await;
            results.push(serde_json::json!({
                "port": port,
                "available": available
            }));
        }

        Ok(serde_json::json!({
            "ports": results
        }))
    }
}

fn managed_entry(id: &str) -> Option<crate::resources::Resource> {
    crate::resources::managed_process_entry(crate::resources::ResourceRegistry::global(), id)
}

/// Mark a managed process's registry entry released (after a confirmed stop).
fn release_managed(id: &str) {
    if let Some(entry) = managed_entry(id) {
        crate::resources::ResourceRegistry::global().release(&entry.id, "managed process stopped");
    }
}

/// Whether managed process `id` has exited (reaping it). `None` if unknown.
pub(crate) async fn managed_exited(id: &str) -> Option<bool> {
    PROCESS_MANAGER.read().await.has_exited(id).await
}

/// Signal managed process `id` (SIGTERM, or SIGKILL with `force`) without
/// waiting. `Ok(false)` if it is not managed by this process.
pub(crate) async fn signal_managed(id: &str, force: bool) -> Result<bool> {
    PROCESS_MANAGER.read().await.signal(id, force).await
}

/// Stop all managed background processes and print a summary.
///
/// Call this when the interactive loop exits to ensure cleanup.
pub async fn cleanup_all_processes() {
    #[cfg(test)]
    let _prune = PRUNE_GUARD.lock().await;
    let manager = PROCESS_MANAGER.read().await;
    let reconcile_before = manager.reconcile(false).await;
    let stopped = manager.stop_all().await;
    let reconcile_after = manager.reconcile(true).await;
    let released_reservations = manager.clear_port_reservations().await;
    let orphaned = reconcile_before.orphaned_entries + reconcile_after.orphaned_entries;
    let removed_inactive = reconcile_after.removed_inactive;
    if stopped > 0 {
        println!(
            "Stopped {} background process{}",
            stopped,
            if stopped == 1 { "" } else { "es" }
        );
    }
    if released_reservations > 0 {
        println!(
            "Released {} port reservation{}",
            released_reservations,
            if released_reservations == 1 { "" } else { "s" }
        );
    }
    if orphaned > 0 {
        println!(
            "Reconciled {} orphaned process entr{}",
            orphaned,
            if orphaned == 1 { "y" } else { "ies" }
        );
    }
    if removed_inactive > 0 {
        println!(
            "Pruned {} inactive process entr{}",
            removed_inactive,
            if removed_inactive == 1 { "y" } else { "ies" }
        );
    }
}

pub async fn reconcile_managed_processes(prune_inactive: bool) -> ProcessReconcileReport {
    #[cfg(test)]
    let _prune = if prune_inactive {
        Some(PRUNE_GUARD.lock().await)
    } else {
        None
    };
    let manager = PROCESS_MANAGER.read().await;
    manager.reconcile(prune_inactive).await
}

pub async fn process_inventory(log_lines: usize) -> ProcessInventory {
    let manager = PROCESS_MANAGER.read().await;
    sanitize_process_inventory(manager.inventory(log_lines).await)
}

pub fn try_process_inventory(log_lines: usize) -> Option<ProcessInventory> {
    let manager = PROCESS_MANAGER.try_read().ok()?;
    manager
        .try_inventory(log_lines)
        .map(sanitize_process_inventory)
}

#[cfg(test)]
#[path = "../../tests/unit/tools/process/process_test.rs"]
mod tests;

#[cfg(test)]
mod process_redaction_tests {
    use super::*;
    use crate::process_manager::{LogLine, LogStream, ProcessStatus, ProcessSummary};
    use chrono::Utc;

    #[tokio::test]
    async fn process_summary_inventory_env_and_error_diagnostics_redact_secrets() {
        let summary = ProcessSummary {
            id: "dev-srv".to_string(),
            command: "node --token=cmd_tok_111".to_string(),
            args: vec![
                "--api-key".to_string(),
                "sk-proc-1234567890abcdef".to_string(),
                "https://admin:proc_pw_222@host.local:8443/v1?api_key=proc_qk_333".to_string(),
            ],
            status: ProcessStatus::Running,
            pid: Some(4242),
            started_at: Some(Utc::now()),
            uptime_secs: Some(12),
            health_matched: true,
            restart_count: 0,
            expected_port: Some(3000),
            recent_logs: vec![
                LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stdout,
                    content: "booted with Bearer proc_bearer_444 and hf_AbCdEfGhIjKlMnOpQr555"
                        .to_string(),
                },
                LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stderr,
                    content: "Cookie: sid=proc_cookie_666".to_string(),
                },
            ],
        };
        let inv = sanitize_process_inventory(ProcessInventory {
            total: 1,
            running: 1,
            processes: vec![summary],
            ..Default::default()
        });
        let inv_json = serde_json::to_string(&inv).unwrap();
        for leaked in [
            "cmd_tok_111",
            "1234567890abcdef",
            "proc_pw_222",
            "proc_qk_333",
            "proc_bearer_444",
            "hf_AbCdEfGhIjKlMnOpQr555",
            "proc_cookie_666",
        ] {
            assert!(
                !inv_json.contains(leaked),
                "ProcessInventory leaked `{leaked}`: {inv_json}"
            );
        }

        let mut env = HashMap::new();
        env.insert("RUST_LOG".to_string(), "info".to_string());
        env.insert("CUSTOM_DB_PASS".to_string(), "db_secret_777".to_string());
        let safe_env = sanitize_process_env_for_diagnostics(&env);
        assert_eq!(safe_env.get("RUST_LOG").map(String::as_str), Some("info"));
        assert_eq!(
            safe_env.get("CUSTOM_DB_PASS").map(String::as_str),
            Some("[REDACTED]")
        );

        let meta_err = ProcessStart
            .execute(serde_json::json!({
                "id": "bad-meta",
                "command": "node",
                "args": ["--token=meta_secret_888;id"]
            }))
            .await
            .expect_err("metachar rejected");
        assert!(
            !meta_err.to_string().contains("meta_secret_888"),
            "metachar error leaked secret: {meta_err}"
        );
    }

    #[test]
    fn p1_2_process_summary_redacts_multiline_pem_pgp_and_age_across_log_lines() {
        use crate::process_manager::{LogLine, LogStream, ProcessStatus, ProcessSummary};
        use chrono::Utc;

        let mk = |stream: LogStream, s: &str| LogLine {
            timestamp: Utc::now(),
            stream,
            content: s.to_string(),
        };
        let summary = ProcessSummary {
            id: "pem-worker".to_string(),
            command: "worker".to_string(),
            args: vec![],
            status: ProcessStatus::Running,
            pid: Some(42),
            started_at: Some(Utc::now()),
            uptime_secs: Some(1),
            health_matched: true,
            restart_count: 0,
            expected_port: None,
            recent_logs: vec![
                mk(LogStream::Stdout, "-----BEGIN OPENSSH PRIVATE KEY-----"),
                mk(LogStream::Stderr, "[info] unrelated interleaved stderr"),
                mk(
                    LogStream::Stdout,
                    "b3BlbnNzaC1rZXktdjEAAAAASuperSecretOpenSshBodyLine1111==",
                ),
                mk(LogStream::Stdout, "-----END OPENSSH PRIVATE KEY-----"),
                mk(LogStream::Stderr, "-----BEGIN PGP PRIVATE KEY BLOCK-----"),
                mk(LogStream::Stderr, "Comment: prod-signing"),
                mk(LogStream::Stderr, ""),
                mk(LogStream::Stderr, "lQdGBGZSuperSecretPgpBodyLine2222=="),
                mk(LogStream::Stderr, "-----END PGP PRIVATE KEY BLOCK-----"),
                mk(LogStream::Stdout, "-----BEGIN AGE-SECRET-KEY-----"),
                mk(
                    LogStream::Stdout,
                    "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ",
                ),
                mk(LogStream::Stdout, "-----END AGE-SECRET-KEY-----"),
                mk(LogStream::Stdout, "healthy ready"),
            ],
        };
        let clean = sanitize_process_summary(summary);
        let serialized = serde_json::to_string(&clean).unwrap();
        assert!(
            serialized.contains("unrelated interleaved stderr"),
            "{serialized}"
        );
        assert!(serialized.contains("healthy ready"), "{serialized}");
        for secret_body in [
            "SuperSecretOpenSshBodyLine1111",
            "SuperSecretPgpBodyLine2222",
            "AGE-SECRET-KEY-1QQQQQQ",
        ] {
            assert!(
                !serialized.contains(secret_body),
                "multi-line key body `{secret_body}` leaked across LogLine entries: {serialized}"
            );
        }
    }
}
