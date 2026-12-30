//! Unified in-chat operational control plane (`M3B`) for `selfware chat` and TUI.
//!
//! Provides standalone slash-command parsers, executors, and honest status
//! renderers (`AGENTS.md` Rules 3 & 4) for:
//! - `/agents [list|status <id>|logs <id>|cancel <id>|wait <id>]`
//! - `/ps [list|logs <id>|stop <id>|clean]`
//! - `/resources [summary|reap]`
//! - `/schedule [list|run-due]`
//! - `/models [list|status]`

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::boot::model::{
    boot_dir, bundled_model_candidates, detect_available_disk_measured, measure_memory_snapshot,
    required_ram_mb_for_spec, resolve_boot_model_context, snapshot_active_boot_server,
    BootModelSpec, BOOT_MODELS,
};
use crate::cli::subagent_cmd::{
    format_elapsed, format_subagent_outcome, format_subagent_status, parse_run_id_str,
};
use crate::config::safety::union_with_default_denied_paths;
use crate::config::SafetyConfig;
use crate::devops::process_manager::{
    LogLine, LogStream, ProcessInventory, ProcessLogsSnapshot, ProcessManager,
    ProcessReconcileReport, ProcessStatus,
};
use crate::engine::{probe_hardware, EngineKind};
use crate::resources::reaper::{self, EntryStatus};
use crate::resources::registry::ResourceRegistry;
use crate::resources::{global_resource_pressure, ResourceDriver, SystemDriver, TeardownPolicy};
use crate::safety::checker::{normalize_path, to_glob_form, DENIED_GLOB_MATCH_OPTIONS};
use crate::safety::redact::redact_secrets;
use crate::schedule::{
    list_schedules, run_due_schedules, RunDueReport, ScheduleContext, ScheduleListReport,
};
use crate::supervision::run_supervisor::{RunId, RunSupervisor, SubagentSnapshot};
use crate::tools::Tool;

const DEFAULT_LOG_TAIL: usize = 50;
const MAX_PS_LOG_LINES: usize = 500;
const INTERACTIVE_DRIVER_TIMEOUT: Duration = Duration::from_secs(3);

/// Strip an optional leading slash command token (e.g. `"/agents"` from `"/agents list"`)
/// so callers may pass either the raw input line or the post-prefix argument slice.
fn strip_slash_prefix<'a>(raw: &'a str, slash_cmd: &str) -> &'a str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix(slash_cmd) {
        if rest.is_empty() {
            return "";
        }
        if rest.starts_with(char::is_whitespace) {
            return rest.trim();
        }
    }
    trimmed
}

fn split_first_word(s: &str) -> (&str, &str) {
    let trimmed = s.trim_start();
    match trimmed.find(char::is_whitespace) {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim_start()),
        None => (trimmed, ""),
    }
}

/// Split CLI-style tokens on whitespace while honoring `'...'` and `"..."` quotes
/// without stripping Windows `\` path separators.
fn split_cli_tokens(raw: &str) -> Result<Vec<String>, &'static str> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            in_token = true;
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            in_token = true;
        } else if ch.is_whitespace() {
            if in_token {
                tokens.push(std::mem::take(&mut current));
                in_token = false;
            }
        } else {
            current.push(ch);
            in_token = true;
        }
    }

    if quote.is_some() {
        return Err("unclosed quote in slash command arguments");
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Redact secrets and any embedded `user:password@` URL credentials before
/// rendering operational strings in chat or TUI panels.
fn scrub_display_text(raw: &str) -> String {
    redact_secrets(raw).into_owned()
}

fn scrub_endpoint_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "(unset)".to_string();
    }
    if let Ok(mut parsed) = url::Url::parse(trimmed) {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            let _ = parsed.set_username("REDACTED");
            let _ = parsed.set_password(None);
            return scrub_display_text(parsed.as_str());
        }
    }
    scrub_display_text(trimmed)
}

fn single_line_preview(s: &str, max_chars: usize) -> String {
    let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let scrubbed = scrub_display_text(&collapsed);
    if scrubbed.chars().count() <= max_chars {
        scrubbed
    } else {
        let prefix: String = scrubbed.chars().take(max_chars.saturating_sub(3)).collect();
        format!("{prefix}...")
    }
}

// ============================================================================
// 1. `/agents [list|status <id>|logs <id>|cancel <id>|wait <id>]`
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum AgentsTarget {
    Id(RunId),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AgentsSlashAction {
    Help,
    List,
    Status { id: RunId },
    Logs { id: RunId, tail: usize },
    Cancel { target: AgentsTarget },
    Wait { target: AgentsTarget },
    Pause { id: RunId },
    Resume { id: RunId },
    Reap,
}

fn agents_usage_text() -> String {
    [
        "Usage: /agents [list|status <id>|logs <id> [tail]|cancel <id|all>|wait <id|all>]",
        "  /agents                  — list active, paused, completed, failed, and cancelled subagents",
        "  /agents list             — same as `/agents`",
        "  /agents status <id>      — inspect detailed subagent state, turns, tokens, and recent events",
        "  /agents logs <id> [tail] — inspect buffered event logs (default tail: 50) and truncation stats",
        "  /agents cancel <id|all>  — cooperatively cancel running/paused subagent(s) (aliases: abort, kill)",
        "  /agents wait <id|all>    — wait for subagent completion and render final outcome",
        "  /agents pause <id>       — cooperatively pause a running subagent",
        "  /agents resume <id>      — resume a paused subagent",
        "  /agents reap             — prune finished subagents from the session supervisor",
    ]
    .join("\n")
}

fn parse_agents_target(raw: &str) -> Result<AgentsTarget, String> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        Ok(AgentsTarget::All)
    } else {
        parse_run_id_str(trimmed)
            .map(AgentsTarget::Id)
            .map_err(|e| e.to_string())
    }
}

fn parse_agents_slash(args: &str) -> Result<AgentsSlashAction, String> {
    let rest = strip_slash_prefix(args, "/agents");
    if rest.is_empty() {
        return Ok(AgentsSlashAction::List);
    }

    let (verb, rem) = split_first_word(rest);
    match verb.to_ascii_lowercase().as_str() {
        "help" | "-h" | "--help" => Ok(AgentsSlashAction::Help),
        "list" | "ls" => {
            if !rem.is_empty() {
                return Err("Usage: /agents list".to_string());
            }
            Ok(AgentsSlashAction::List)
        }
        "status" => {
            let (id_raw, extra) = split_first_word(rem);
            if id_raw.is_empty() || !extra.is_empty() {
                return Err("Usage: /agents status <id>".to_string());
            }
            let id = parse_run_id_str(id_raw).map_err(|e| e.to_string())?;
            Ok(AgentsSlashAction::Status { id })
        }
        "logs" => {
            let (id_raw, tail_raw) = split_first_word(rem);
            if id_raw.is_empty() {
                return Err("Usage: /agents logs <id> [tail]".to_string());
            }
            let id = parse_run_id_str(id_raw).map_err(|e| e.to_string())?;
            let tail = if tail_raw.is_empty() {
                DEFAULT_LOG_TAIL
            } else {
                let (count_str, extra) = split_first_word(tail_raw);
                if !extra.is_empty() {
                    return Err("Usage: /agents logs <id> [tail]".to_string());
                }
                count_str
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid log tail count '{count_str}'"))?
            };
            Ok(AgentsSlashAction::Logs { id, tail })
        }
        "cancel" | "abort" | "kill" | "stop" => {
            let (target_raw, extra) = split_first_word(rem);
            if target_raw.is_empty() || !extra.is_empty() {
                return Err(format!("Usage: /agents {verb} <id|all>"));
            }
            Ok(AgentsSlashAction::Cancel {
                target: parse_agents_target(target_raw)?,
            })
        }
        "wait" => {
            let (target_raw, extra) = split_first_word(rem);
            if target_raw.is_empty() || !extra.is_empty() {
                return Err("Usage: /agents wait <id|all>".to_string());
            }
            Ok(AgentsSlashAction::Wait {
                target: parse_agents_target(target_raw)?,
            })
        }
        "pause" => {
            let (id_raw, extra) = split_first_word(rem);
            if id_raw.is_empty() || !extra.is_empty() {
                return Err("Usage: /agents pause <id>".to_string());
            }
            let id = parse_run_id_str(id_raw).map_err(|e| e.to_string())?;
            Ok(AgentsSlashAction::Pause { id })
        }
        "resume" => {
            let (id_raw, extra) = split_first_word(rem);
            if id_raw.is_empty() || !extra.is_empty() {
                return Err("Usage: /agents resume <id>".to_string());
            }
            let id = parse_run_id_str(id_raw).map_err(|e| e.to_string())?;
            Ok(AgentsSlashAction::Resume { id })
        }
        "reap" => {
            if !rem.is_empty() {
                return Err("Usage: /agents reap".to_string());
            }
            Ok(AgentsSlashAction::Reap)
        }
        other => Err(format!(
            "Unknown /agents command '{other}'.\n{}",
            agents_usage_text()
        )),
    }
}

fn format_agents_table(snapshots: &[SubagentSnapshot]) -> String {
    if snapshots.is_empty() {
        return "No active or completed subagents in this session (0 tracked).\n\
                Hint: use `/subagent spawn [--role <role>] <task>` or `/orchestrate <task>`."
            .to_string();
    }

    let mut active = 0usize;
    let mut completed = 0usize;
    let mut caveated = 0usize;
    let mut failed = 0usize;
    let mut cancelled = 0usize;
    for s in snapshots {
        match s.status {
            crate::supervision::RunStatus::Running | crate::supervision::RunStatus::Paused => {
                active += 1;
            }
            crate::supervision::RunStatus::Completed => completed += 1,
            crate::supervision::RunStatus::CompletedWithCaveat => caveated += 1,
            crate::supervision::RunStatus::Failed => failed += 1,
            crate::supervision::RunStatus::Aborted => cancelled += 1,
        }
    }

    let mut lines = vec![
        format!(
            "Session Subagents (total: {} | active: {}, completed: {}, caveated: {}, failed: {}, cancelled: {}):",
            snapshots.len(),
            active,
            completed,
            caveated,
            failed,
            cancelled
        ),
        format!(
            "  {:<8} {:<13} {:<10} {:>8} {:>16} {:>18}  SUMMARY",
            "ID", "ROLE", "STATE", "ELAPSED", "TURNS/TOOLS", "TOKENS"
        ),
    ];

    for s in snapshots {
        let role = s.role.as_deref().unwrap_or("general");
        let state = format!("{:?}", s.status);
        let elapsed = format_elapsed(s.elapsed);
        let turns = format!("{} (mut={})", s.tool_calls, s.mutating_tool_calls);
        let tokens = if s.token_accounting_complete {
            format!(
                "{} ({}/{})",
                s.total_tokens, s.prompt_tokens, s.completion_tokens
            )
        } else {
            format!(
                "~{}(incomplete)",
                s.total_tokens.saturating_add(s.estimated_or_partial_tokens)
            )
        };
        let preview = match (&s.error, &s.caveat, &s.final_output) {
            (Some(err), _, _) => format!("err: {}", single_line_preview(err, 56)),
            (None, Some(cav), Some(out)) if !out.trim().is_empty() => format!(
                "caveat: {} | out: {}",
                single_line_preview(cav, 28),
                single_line_preview(out, 28)
            ),
            (None, Some(cav), _) => format!("caveat: {}", single_line_preview(cav, 56)),
            (None, None, Some(out)) if !out.trim().is_empty() => {
                format!("out: {}", single_line_preview(out, 56))
            }
            _ => format!("task: {}", single_line_preview(&s.task, 56)),
        };
        let id_col = s.id.to_string();
        lines.push(format!(
            "  {:<8} {:<13} {:<10} {:>8} {:>16} {:>18}  {}",
            id_col,
            single_line_preview(role, 13),
            state,
            elapsed,
            turns,
            tokens,
            preview
        ));
    }

    lines.join("\n")
}

/// Handle `/agents [list|status <id>|logs <id>|cancel <id>|wait <id>]` inside `selfware chat` or TUI.
pub async fn handle_agents_slash(
    supervisor: Option<&crate::supervision::run_supervisor::RunSupervisor>,
    args: &str,
) -> String {
    let action = match parse_agents_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };

    if matches!(action, AgentsSlashAction::Help) {
        return agents_usage_text();
    }

    let Some(sup) = supervisor else {
        return match action {
            AgentsSlashAction::List => {
                "No subagent supervisor attached in this session (0 active or completed subagents)."
                    .to_string()
            }
            _ => "No subagent supervisor attached in this session.".to_string(),
        };
    };

    execute_agents_action(sup, action).await
}

async fn execute_agents_action(sup: &RunSupervisor, action: AgentsSlashAction) -> String {
    match action {
        AgentsSlashAction::Help => agents_usage_text(),
        AgentsSlashAction::List => {
            let snapshots = sup.list_detailed().await;
            format_agents_table(&snapshots)
        }
        AgentsSlashAction::Status { id } => match sup.status_detailed(&id).await {
            Some(snap) => {
                let logs = sup.logs(&id, 5).await.unwrap_or_default();
                scrub_display_text(&format_subagent_status(&snap, &logs))
            }
            None => format!("Unknown subagent run id: {id}"),
        },
        AgentsSlashAction::Logs { id, tail } => match sup.logs_with_meta(&id, tail).await {
            Some(log_snap) => {
                let mut lines = vec![format!(
                    "Logs for {id} (showing {} of {} buffered, {} emitted):",
                    log_snap.entries.len(),
                    log_snap.buffered_logs,
                    log_snap.total_logs_emitted
                )];
                if log_snap.truncated {
                    lines.push(format!(
                        "  [note: truncated — omitted={}, dropped={}, char_truncated={}]",
                        log_snap.omitted_logs,
                        log_snap.dropped_logs,
                        log_snap.messages_char_truncated
                    ));
                }
                if log_snap.entries.is_empty() {
                    lines.push("  (no events recorded yet)".to_string());
                } else {
                    for entry in &log_snap.entries {
                        lines.push(format!(
                            "  [{}] {}",
                            entry.kind,
                            scrub_display_text(&entry.message)
                        ));
                    }
                }
                if let Some(snap) = sup.status_detailed(&id).await {
                    if let Some(ref out) = snap.final_output {
                        if !out.trim().is_empty() {
                            lines.push(format!("Final output:\n{}", scrub_display_text(out)));
                        }
                    }
                    if let Some(ref err) = snap.error {
                        lines.push(format!("Error: {}", scrub_display_text(err)));
                    }
                }
                lines.join("\n")
            }
            None => format!("Unknown subagent run id: {id}"),
        },
        AgentsSlashAction::Cancel { target } => {
            match target {
                AgentsTarget::Id(id) => match sup.status(&id).await {
                    None => format!("Unknown subagent run id: {id}"),
                    Some(st) if st.is_terminal() => {
                        format!("Subagent {id} already settled ({st:?}); nothing to cancel.")
                    }
                    Some(_) => {
                        let _ = sup.abort(&id).await;
                        match sup.status(&id).await {
                            Some(st) if st != crate::supervision::RunStatus::Aborted => {
                                format!("Subagent {id} settled as {st:?} before cancellation took effect.")
                            }
                            _ => format!("Cancelled {id} (status: Aborted)."),
                        }
                    }
                },
                AgentsTarget::All => {
                    let aborted = sup.abort_all().await;
                    if aborted.is_empty() {
                        "No active subagents to cancel.".to_string()
                    } else {
                        let ids: Vec<String> = aborted.iter().map(ToString::to_string).collect();
                        format!("Cancelled {} subagent(s): {}", ids.len(), ids.join(", "))
                    }
                }
            }
        }
        AgentsSlashAction::Wait { target } => match target {
            AgentsTarget::Id(id) => match sup.wait_result(&id, None).await {
                Ok(outcome) => scrub_display_text(&format_subagent_outcome(&outcome)),
                Err(e) => format!(
                    "Failed waiting for {id}: {}",
                    scrub_display_text(&e.to_string())
                ),
            },
            AgentsTarget::All => match sup.wait_all(None, None).await {
                Ok(outcomes) if outcomes.is_empty() => "No subagents to wait for.".to_string(),
                Ok(outcomes) => outcomes
                    .iter()
                    .map(|o| scrub_display_text(&format_subagent_outcome(o)))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(e) => format!(
                    "Failed waiting for subagents: {}",
                    scrub_display_text(&e.to_string())
                ),
            },
        },
        AgentsSlashAction::Pause { id } => match sup.pause(&id).await {
            Ok(()) => format!("Paused {id}."),
            Err(e) => format!("Failed to pause {id}: {e}"),
        },
        AgentsSlashAction::Resume { id } => match sup.resume(&id).await {
            Ok(()) => format!("Resumed {id}."),
            Err(e) => format!("Failed to resume {id}: {e}"),
        },
        AgentsSlashAction::Reap => {
            let reaped = sup.reap_terminal().await;
            if reaped.is_empty() {
                "No finished subagents to reap.".to_string()
            } else {
                let items: Vec<String> = reaped
                    .iter()
                    .map(|(id, st)| format!("{id} ({st:?})"))
                    .collect();
                format!(
                    "Reaped {} finished subagent(s): {}",
                    items.len(),
                    items.join(", ")
                )
            }
        }
    }
}

// ============================================================================
// 2. `/ps [list|logs <id>|stop <id>|clean]` (Background Program Management)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum PsSlashAction {
    Help,
    List,
    Logs { id: String, lines: usize },
    Stop { id: String, force: bool },
    StopAll,
    Clean,
}

fn ps_usage_text() -> String {
    [
        "Usage: /ps [list|logs <id> [lines]|stop <id> [--force]|clean]",
        "  /ps                      — list managed background processes (PID, status, uptime, command)",
        "  /ps list                 — same as `/ps`",
        "  /ps logs <id> [lines]    — show recent stdout/stderr lines (default: 50, max: 500)",
        "  /ps stop <id> [--force]  — stop a managed background process (or `/ps stop all`)",
        "  /ps clean                — reconcile exited children and prune inactive entries",
    ]
    .join("\n")
}

fn parse_ps_slash(args: &str) -> Result<PsSlashAction, String> {
    let rest = strip_slash_prefix(args, "/ps");
    if rest.is_empty() {
        return Ok(PsSlashAction::List);
    }

    let tokens = split_cli_tokens(rest).map_err(str::to_string)?;
    let Some(verb) = tokens.first().map(|s| s.to_ascii_lowercase()) else {
        return Ok(PsSlashAction::List);
    };
    let tail = &tokens[1..];

    match verb.as_str() {
        "help" | "-h" | "--help" => Ok(PsSlashAction::Help),
        "list" | "ls" => {
            if !tail.is_empty() {
                return Err("Usage: /ps list".to_string());
            }
            Ok(PsSlashAction::List)
        }
        "logs" => {
            if tail.is_empty() || tail.len() > 2 {
                return Err("Usage: /ps logs <id> [lines]".to_string());
            }
            let id = tail[0].trim().to_string();
            if id.is_empty() {
                return Err("Usage: /ps logs <id> [lines]".to_string());
            }
            let lines = if let Some(raw_lines) = tail.get(1) {
                let parsed = raw_lines
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid log line count '{raw_lines}'"))?;
                parsed.clamp(1, MAX_PS_LOG_LINES)
            } else {
                DEFAULT_LOG_TAIL
            };
            Ok(PsSlashAction::Logs { id, lines })
        }
        "stop" | "kill" => {
            let mut force = verb == "kill";
            let mut target_id: Option<String> = None;
            for tok in tail {
                match tok.as_str() {
                    "--force" | "-f" => force = true,
                    other if other.starts_with('-') => {
                        return Err(format!(
                            "Unknown flag '{other}'. Usage: /ps stop <id> [--force]"
                        ));
                    }
                    other => {
                        if target_id.is_some() {
                            return Err("Usage: /ps stop <id> [--force]".to_string());
                        }
                        target_id = Some(other.to_string());
                    }
                }
            }
            let Some(id) = target_id.filter(|s| !s.trim().is_empty()) else {
                return Err("Usage: /ps stop <id> [--force]".to_string());
            };
            if id.eq_ignore_ascii_case("all") && !force {
                Ok(PsSlashAction::StopAll)
            } else {
                Ok(PsSlashAction::Stop { id, force })
            }
        }
        "clean" | "prune" | "reap" => {
            if !tail.is_empty() {
                return Err("Usage: /ps clean".to_string());
            }
            Ok(PsSlashAction::Clean)
        }
        other => Err(format!(
            "Unknown /ps command '{other}'.\n{}",
            ps_usage_text()
        )),
    }
}

fn format_process_status(status: &ProcessStatus) -> String {
    match status {
        ProcessStatus::Starting => "Starting".to_string(),
        ProcessStatus::Running => "Running".to_string(),
        ProcessStatus::HealthCheckFailed => "HealthCheckFailed".to_string(),
        ProcessStatus::Stopped => "Stopped".to_string(),
        ProcessStatus::Crashed { exit_code: Some(c) } => format!("Crashed({c})"),
        ProcessStatus::Crashed { exit_code: None } => "Crashed".to_string(),
        ProcessStatus::Restarting { attempt } => format!("Restarting(#{attempt})"),
    }
}

fn is_process_active(status: &ProcessStatus) -> bool {
    matches!(
        status,
        ProcessStatus::Starting | ProcessStatus::Running | ProcessStatus::Restarting { .. }
    )
}

fn format_uptime_secs(uptime_secs: Option<i64>, status: &ProcessStatus) -> String {
    if !is_process_active(status) {
        return "-".to_string();
    }
    let Some(raw) = uptime_secs else {
        return "-".to_string();
    };
    let secs = raw.max(0) as u64;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3_600 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h{:02}m", secs / 3_600, (secs % 3_600) / 60)
    }
}

fn format_process_inventory(inv: &ProcessInventory) -> String {
    if inv.processes.is_empty() && inv.reserved_ports.is_empty() {
        return "No managed background processes (0 active, 0 inactive).".to_string();
    }

    let mut lines = vec![format!(
        "Managed Background Processes (total: {} | running: {}, starting: {}, restarting: {}, inactive: {}):",
        inv.total, inv.running, inv.starting, inv.restarting, inv.inactive
    )];

    if !inv.processes.is_empty() {
        lines.push(format!(
            "  {:<16} {:>8} {:<18} {:>8} {:>6}  COMMAND",
            "ID", "PID", "STATUS", "UPTIME", "PORT"
        ));
        for p in &inv.processes {
            let pid_str = p
                .pid
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "-".to_string());
            let status_str = format_process_status(&p.status);
            let uptime_str = format_uptime_secs(p.uptime_secs, &p.status);
            let port_str = p
                .expected_port
                .map(|port| port.to_string())
                .unwrap_or_else(|| "-".to_string());
            let full_cmd = if p.args.is_empty() {
                p.command.clone()
            } else {
                format!("{} {}", p.command, p.args.join(" "))
            };
            let restart_note = if p.restart_count > 0 {
                format!(" [restarts={}]", p.restart_count)
            } else {
                String::new()
            };
            lines.push(format!(
                "  {:<16} {:>8} {:<18} {:>8} {:>6}  {}{}",
                single_line_preview(&p.id, 16),
                pid_str,
                status_str,
                uptime_str,
                port_str,
                single_line_preview(&full_cmd, 64),
                restart_note
            ));
        }
    }

    if !inv.reserved_ports.is_empty() {
        let ports: Vec<String> = inv.reserved_ports.iter().map(ToString::to_string).collect();
        lines.push(format!("  Reserved ports: {}", ports.join(", ")));
    }

    lines.join("\n")
}

fn format_process_logs(id: &str, status: &ProcessStatus, snap: &ProcessLogsSnapshot) -> String {
    let mut lines = vec![format!(
        "Logs for '{}' ({}, showing {} of {} buffered, {} emitted):",
        scrub_display_text(id),
        format_process_status(status),
        snap.logs.len(),
        snap.buffered_lines,
        snap.total_lines_emitted
    )];
    if snap.truncated {
        lines.push(format!(
            "  [note: truncated — omitted={}, dropped={}, char_truncated={}]",
            snap.omitted_lines, snap.dropped_lines, snap.lines_char_truncated
        ));
    }
    if snap.logs.is_empty() {
        lines.push("  (no log output captured)".to_string());
    } else {
        let mut sanitized_logs = snap.logs.clone();
        crate::safety::redact::redact_multiline_pem_log_lines(&mut sanitized_logs);
        for entry in &sanitized_logs {
            let stream = match entry.stream {
                LogStream::Stdout => "out",
                LogStream::Stderr => "err",
            };
            lines.push(format!(
                "  [{stream}] {}",
                scrub_display_text(&entry.content)
            ));
        }
    }
    lines.join("\n")
}

fn format_reconcile_report(rep: &ProcessReconcileReport) -> String {
    if rep.removed_inactive == 0 && rep.exited_processes == 0 && rep.orphaned_entries == 0 {
        format!(
            "No inactive or orphaned background processes to clean (scanned {}).",
            rep.scanned
        )
    } else {
        format!(
            "Cleaned background processes (scanned: {}, pruned inactive: {}, reconciled exited: {}, orphaned: {}).",
            rep.scanned, rep.removed_inactive, rep.exited_processes, rep.orphaned_entries
        )
    }
}

/// Handle `/ps [list|logs <id>|stop <id>|clean]` inside `selfware chat` or TUI.
pub async fn handle_ps_slash(
    pm: Option<&crate::devops::process_manager::ProcessManager>,
    args: &str,
) -> String {
    let action = match parse_ps_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };

    match (action, pm) {
        (PsSlashAction::Help, _) => ps_usage_text(),
        (PsSlashAction::List, Some(m)) => {
            let _ = m.reconcile(false).await;
            format_process_inventory(&m.inventory(5).await)
        }
        (PsSlashAction::List, None) => {
            let _ = crate::tools::process::reconcile_managed_processes(false).await;
            format_process_inventory(&crate::tools::process::process_inventory(5).await)
        }
        (PsSlashAction::Logs { id, lines }, Some(m)) => match m.get(&id).await {
            Ok(summary) => match m.logs_with_meta(&id, lines).await {
                Ok(snap) => format_process_logs(&id, &summary.status, &snap),
                Err(e) => format!(
                    "Failed to read logs for '{}': {}",
                    id,
                    scrub_display_text(&e.to_string())
                ),
            },
            Err(e) => scrub_display_text(&e.to_string()),
        },
        (PsSlashAction::Logs { id, lines }, None) => {
            let payload = serde_json::json!({ "id": id, "lines": lines });
            match crate::tools::process::ProcessLogs.execute(payload).await {
                Ok(val) => {
                    let status: ProcessStatus = val
                        .get("status")
                        .cloned()
                        .and_then(|v| serde_json::from_value(v).ok())
                        .unwrap_or(ProcessStatus::Stopped);
                    let logs: Vec<LogLine> = val
                        .get("logs")
                        .cloned()
                        .and_then(|v| serde_json::from_value(v).ok())
                        .unwrap_or_default();
                    let snap = ProcessLogsSnapshot {
                        logs,
                        buffered_lines: val
                            .get("buffered_lines")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as usize,
                        total_lines_emitted: val
                            .get("total_lines_emitted")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0),
                        dropped_lines: val
                            .get("dropped_lines")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0),
                        omitted_lines: val
                            .get("omitted_lines")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0),
                        lines_char_truncated: val
                            .get("lines_char_truncated")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0),
                        truncated: val
                            .get("truncated")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    };
                    format_process_logs(&id, &status, &snap)
                }
                Err(e) => scrub_display_text(&e.to_string()),
            }
        }
        (other, pm_opt) => execute_ps_mutation(other, pm_opt).await,
    }
}

async fn execute_ps_mutation(action: PsSlashAction, pm: Option<&ProcessManager>) -> String {
    match (action, pm) {
        (PsSlashAction::Stop { id, force }, Some(m)) => match m.get(&id).await {
            Ok(existing) if !is_process_active(&existing.status) => format!(
                "Process '{}' is already inactive ({}); use `/ps clean` to prune it.",
                scrub_display_text(&id),
                format_process_status(&existing.status)
            ),
            Ok(_) => match m.stop(&id, force).await {
                Ok(summary) => format!(
                    "Stopped process '{}' (status: {}).",
                    scrub_display_text(&summary.id),
                    format_process_status(&summary.status)
                ),
                Err(e) => format!(
                    "Failed to stop '{}': {}",
                    id,
                    scrub_display_text(&e.to_string())
                ),
            },
            Err(e) => scrub_display_text(&e.to_string()),
        },
        (PsSlashAction::Stop { id, force }, None) => {
            let inv = crate::tools::process::process_inventory(0).await;
            if let Some(existing) = inv.processes.iter().find(|p| p.id == id) {
                if !is_process_active(&existing.status) {
                    return format!(
                        "Process '{}' is already inactive ({}); use `/ps clean` to prune it.",
                        scrub_display_text(&id),
                        format_process_status(&existing.status)
                    );
                }
            }
            let payload = serde_json::json!({ "id": id, "force": force });
            match crate::tools::process::ProcessStop.execute(payload).await {
                Ok(_) => format!(
                    "Stopped process '{}' (status: Stopped).",
                    scrub_display_text(&id)
                ),
                Err(e) => scrub_display_text(&e.to_string()),
            }
        }
        (PsSlashAction::StopAll, Some(m)) => {
            let stopped = m.stop_all().await;
            if stopped == 0 {
                "No active background processes to stop.".to_string()
            } else {
                format!("Stopped {stopped} active background process(es).")
            }
        }
        (PsSlashAction::StopAll, None) => {
            let inv = crate::tools::process::process_inventory(0).await;
            let active_ids: Vec<String> = inv
                .processes
                .into_iter()
                .filter(|p| is_process_active(&p.status))
                .map(|p| p.id)
                .collect();
            if active_ids.is_empty() {
                return "No active background processes to stop.".to_string();
            }
            let mut stopped = 0usize;
            for id in active_ids {
                let payload = serde_json::json!({ "id": id, "force": false });
                if crate::tools::process::ProcessStop
                    .execute(payload)
                    .await
                    .is_ok()
                {
                    stopped += 1;
                }
            }
            format!("Stopped {stopped} active background process(es).")
        }
        (PsSlashAction::Clean, Some(m)) => format_reconcile_report(&m.reconcile(true).await),
        (PsSlashAction::Clean, None) => {
            format_reconcile_report(&crate::tools::process::reconcile_managed_processes(true).await)
        }
        _ => ps_usage_text(),
    }
}

// ============================================================================
// 3. `/resources [summary|reap]` (Live Hardware, Local Engine & Registry)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum ResourcesSlashAction {
    Help,
    Summary { zombies_only: bool },
    Reap { dry_run: bool, include_kept: bool },
}

fn resources_usage_text() -> String {
    [
        "Usage: /resources [summary|reap [--dry-run] [--include-kept]]",
        "  /resources               — live RAM/CPU/disk headroom, local boot server, and registry summary",
        "  /resources summary       — same as `/resources` (supports `--zombies`)",
        "  /resources reap          — drain zombie resources from ended sessions (`--dry-run`, `--include-kept`)",
    ]
    .join("\n")
}

fn parse_resources_slash(args: &str) -> Result<ResourcesSlashAction, String> {
    let rest = strip_slash_prefix(args, "/resources");
    if rest.is_empty() {
        return Ok(ResourcesSlashAction::Summary {
            zombies_only: false,
        });
    }

    let tokens = split_cli_tokens(rest).map_err(str::to_string)?;
    let Some(first) = tokens.first() else {
        return Ok(ResourcesSlashAction::Summary {
            zombies_only: false,
        });
    };

    if first == "--zombies" && tokens.len() == 1 {
        return Ok(ResourcesSlashAction::Summary { zombies_only: true });
    }

    let verb = first.to_ascii_lowercase();
    let tail = &tokens[1..];
    match verb.as_str() {
        "help" | "-h" | "--help" => Ok(ResourcesSlashAction::Help),
        "summary" | "list" | "ls" | "status" => {
            let mut zombies_only = false;
            for tok in tail {
                if tok == "--zombies" {
                    zombies_only = true;
                } else {
                    return Err(format!(
                        "Unknown flag '{tok}'. Usage: /resources summary [--zombies]"
                    ));
                }
            }
            Ok(ResourcesSlashAction::Summary { zombies_only })
        }
        "reap" => {
            let mut dry_run = false;
            let mut include_kept = false;
            for tok in tail {
                match tok.as_str() {
                    "--dry-run" | "-n" => dry_run = true,
                    "--include-kept" => include_kept = true,
                    other => {
                        return Err(format!(
                            "Unknown flag '{other}'. Usage: /resources reap [--dry-run] [--include-kept]"
                        ));
                    }
                }
            }
            Ok(ResourcesSlashAction::Reap {
                dry_run,
                include_kept,
            })
        }
        other => Err(format!(
            "Unknown /resources command '{other}'.\n{}",
            resources_usage_text()
        )),
    }
}

fn render_hardware_and_engine_status(workspace_root: &Path) -> Vec<String> {
    let hw = probe_hardware();
    let mem = measure_memory_snapshot();
    let (disk_free_mb, disk_measured) = detect_available_disk_measured(workspace_root);
    let pressure = *global_resource_pressure()
        .read()
        .unwrap_or_else(|e| e.into_inner());

    let ram_line = if hw.simulated {
        if hw.ram_available_measured {
            format!(
                "  RAM:              [simulated] {} / {} MiB available (selfware RSS: {} MiB [measured])",
                hw.ram_available_mb, hw.ram_total_mb, mem.selfware_rss_mb
            )
        } else {
            "  RAM:              [unmeasured] simulated hardware profile omitted available RAM"
                .to_string()
        }
    } else if mem.measured {
        let used_mb = mem.system_total_mb.saturating_sub(mem.system_available_mb);
        let child_note = match (mem.llama_server_rss_mb, mem.llama_server_pid) {
            (Some(rss), Some(pid)) => format!(" + llama-server {rss} MiB (PID {pid})"),
            _ => String::new(),
        };
        format!(
            "  RAM:              [measured] {} / {} MiB available ({} MiB used · selfware {} MiB RSS{})",
            mem.system_available_mb, mem.system_total_mb, used_mb, mem.selfware_rss_mb, child_note
        )
    } else {
        "  RAM:              [unmeasured] host/cgroup memory total or availability returned 0"
            .to_string()
    };

    let cores = hw
        .cpu_cores
        .max(std::thread::available_parallelism().map_or(0, std::num::NonZeroUsize::get));
    let cpu_brand = if hw.cpu_brand.trim().is_empty() {
        hw.arch.as_str()
    } else {
        hw.cpu_brand.trim()
    };
    let cpu_line = if hw.simulated {
        format!(
            "  CPU:              [simulated] {} core(s) ({}, backend: {}) · load: [unmeasured]",
            hw.cpu_cores,
            cpu_brand,
            hw.cpu_backend().as_str()
        )
    } else if cores > 0 {
        if cfg!(unix) {
            let load = sysinfo::System::load_average();
            format!(
                "  CPU:              [measured] {cores} core(s) ({cpu_brand}, backend: {}) · load 1m/5m/15m: {:.2}/{:.2}/{:.2} [measured]",
                hw.cpu_backend().as_str(),
                load.one,
                load.five,
                load.fifteen
            )
        } else {
            format!(
                "  CPU:              [measured] {cores} core(s) ({cpu_brand}, backend: {}) · load: [unmeasured]",
                hw.cpu_backend().as_str()
            )
        }
    } else {
        "  CPU:              [unmeasured] core count unavailable".to_string()
    };

    let disk_line = if hw.simulated {
        match hw.disk_available_mb {
            Some(mb) => format!(
                "  Workspace Disk:   [simulated] {mb} MiB ({:.1} GiB) free ({})",
                mb as f64 / 1024.0,
                workspace_root.display()
            ),
            None => format!(
                "  Workspace Disk:   [unmeasured] simulated profile omitted disk_available_mb ({})",
                workspace_root.display()
            ),
        }
    } else if disk_measured {
        format!(
            "  Workspace Disk:   [measured] {disk_free_mb} MiB ({:.1} GiB) free ({})",
            disk_free_mb as f64 / 1024.0,
            workspace_root.display()
        )
    } else {
        format!(
            "  Workspace Disk:   [unmeasured] mount capacity unknown ({})",
            workspace_root.display()
        )
    };

    let accel_line = match hw.primary_gpu() {
        Some(g) if g.unified_memory => {
            let badge = if hw.simulated {
                "simulated"
            } else if g.vram_free_measured || hw.ram_available_measured {
                "measured"
            } else {
                "unmeasured"
            };
            format!(
                "  Accelerator:      [{}] {} ({} MiB unified, backend: {})",
                badge,
                g.name,
                g.vram_total_mb,
                hw.preferred_backend().as_str()
            )
        }
        Some(g) if g.vram_free_measured => format!(
            "  Accelerator:      [{}] {} ({} / {} MiB free VRAM, backend: {})",
            if hw.simulated { "simulated" } else { "measured" },
            g.name,
            g.vram_free_mb,
            g.vram_total_mb,
            hw.preferred_backend().as_str()
        ),
        Some(g) => format!(
            "  Accelerator:      [unmeasured] {} ({} MiB total VRAM, free VRAM unmeasured, backend: {})",
            g.name,
            g.vram_total_mb,
            hw.preferred_backend().as_str()
        ),
        None => format!("  Accelerator:      CPU only ({})", hw.preferred_backend().as_str()),
    };

    let pressure_line = if pressure.is_measured() {
        format!("  Monitor Pressure: [measured] {pressure:?}")
    } else {
        "  Monitor Pressure: [unmeasured] Unknown (monitor loop has not recorded a full probe)"
            .to_string()
    };

    let boot_srv = snapshot_active_boot_server();
    let engine_line = match boot_srv.kind {
        None | Some(EngineKind::StandbyNoServer) => {
            "  Local Boot Srv:   standby (no process-managed local boot server active)".to_string()
        }
        Some(EngineKind::StubHarness) => format!(
            "  Local Boot Srv:   {} [NON-NEURAL STUB — neural_inference=false] · endpoint={}",
            EngineKind::StubHarness.as_str(),
            boot_srv
                .endpoint_v1
                .as_deref()
                .map(scrub_endpoint_url)
                .unwrap_or_else(|| "none".to_string())
        ),
        Some(kind) => format!(
            "  Local Boot Srv:   {} (neural_inference={}) · model={} · ctx={} · endpoint={}",
            kind.as_str(),
            kind.is_neural(),
            boot_srv.model_id.as_deref().unwrap_or("(unknown)"),
            boot_srv
                .ctx_size
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".to_string()),
            boot_srv
                .endpoint_v1
                .as_deref()
                .map(scrub_endpoint_url)
                .unwrap_or_else(|| "none".to_string())
        ),
    };

    vec![
        "System & Inference Headroom:".to_string(),
        ram_line,
        cpu_line,
        disk_line,
        accel_line,
        pressure_line,
        engine_line,
    ]
}

async fn handle_resources_slash_with_driver(
    registry: Option<&ResourceRegistry>,
    driver: &dyn ResourceDriver,
    workspace_root: &Path,
    args: &str,
) -> String {
    let action = match parse_resources_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };

    if matches!(action, ResourcesSlashAction::Help) {
        return resources_usage_text();
    }

    let reg: &ResourceRegistry = match registry {
        Some(r) => r,
        None => ResourceRegistry::global(),
    };
    match action {
        ResourcesSlashAction::Help => resources_usage_text(),
        ResourcesSlashAction::Summary { zombies_only } => {
            let mut lines = render_hardware_and_engine_status(workspace_root);
            let listing = reaper::list(reg, driver, false, false).await;
            let mut active = 0usize;
            let mut kept = 0usize;
            let mut zombies = 0usize;
            for entry in &listing.entries {
                match entry.status {
                    EntryStatus::Active => active += 1,
                    EntryStatus::Kept | EntryStatus::KeptOrphan => kept += 1,
                    EntryStatus::Zombie(_) => zombies += 1,
                    EntryStatus::Released => {}
                }
            }
            lines.push(String::new());
            lines.push(format!(
                "Tracked Resources (total: {} | active: {}, kept: {}, zombie: {}):",
                listing.entries.len(),
                active,
                kept,
                zombies
            ));
            for row in reaper::render_listing(&listing, zombies_only).lines() {
                lines.push(format!("  {}", scrub_display_text(row)));
            }
            lines.join("\n")
        }
        ResourcesSlashAction::Reap {
            dry_run,
            include_kept,
        } => {
            let report = reaper::reap(
                reg,
                driver,
                dry_run,
                include_kept,
                TeardownPolicy::default(),
            )
            .await;
            let mode = if dry_run { " (dry-run)" } else { "" };
            format!(
                "Resource Reaper{mode}:\n{}",
                scrub_display_text(&reaper::render_reap(&report))
            )
        }
    }
}

/// Handle `/resources [summary|reap]` inside `selfware chat` or TUI.
pub async fn handle_resources_slash(
    registry: Option<&crate::resources::registry::ResourceRegistry>,
    workspace_root: &std::path::Path,
    args: &str,
) -> String {
    let driver = SystemDriver {
        command_timeout: INTERACTIVE_DRIVER_TIMEOUT,
    };
    handle_resources_slash_with_driver(registry, &driver, workspace_root, args).await
}

// ============================================================================
// 4. `/schedule [list|run-due]` & `/models [list|status]`
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScheduleSlashAction {
    Help,
    List {
        store_path: Option<PathBuf>,
    },
    RunDue {
        dry_run: bool,
        now_rfc3339: Option<String>,
        store_path: Option<PathBuf>,
    },
}

fn schedule_usage_text() -> String {
    [
        "Usage: /schedule [list|run-due [--dry-run]]",
        "  /schedule                    — list scheduled cron and event-triggered jobs",
        "  /schedule list               — same as `/schedule` (optional `--store <path>`)",
        "  /schedule run-due            — evaluate and run due scheduled jobs safely",
        "  /schedule run-due --dry-run  — preview due jobs without executing commands",
    ]
    .join("\n")
}

fn parse_schedule_slash(args: &str) -> Result<ScheduleSlashAction, String> {
    let rest = strip_slash_prefix(args, "/schedule");
    if rest.is_empty() {
        return Ok(ScheduleSlashAction::List { store_path: None });
    }

    let tokens = split_cli_tokens(rest).map_err(str::to_string)?;
    let Some(first) = tokens.first() else {
        return Ok(ScheduleSlashAction::List { store_path: None });
    };
    let verb = first.to_ascii_lowercase();
    let tail = &tokens[1..];

    match verb.as_str() {
        "help" | "-h" | "--help" => Ok(ScheduleSlashAction::Help),
        "list" | "ls" => {
            let mut store_path = None;
            let mut idx = 0usize;
            while idx < tail.len() {
                let tok = tail[idx].as_str();
                if tok == "--store" {
                    let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                        return Err("Missing path after `--store`.".to_string());
                    };
                    store_path = Some(PathBuf::from(val));
                    idx += 2;
                } else if let Some(val) = tok.strip_prefix("--store=") {
                    if val.trim().is_empty() {
                        return Err("Missing path after `--store=`.".to_string());
                    }
                    store_path = Some(PathBuf::from(val));
                    idx += 1;
                } else {
                    return Err(format!("Unknown flag '{tok}'. Usage: /schedule list"));
                }
            }
            Ok(ScheduleSlashAction::List { store_path })
        }
        "run-due" | "run_due" => {
            let mut dry_run = false;
            let mut now_rfc3339 = None;
            let mut store_path = None;
            let mut idx = 0usize;
            while idx < tail.len() {
                let tok = tail[idx].as_str();
                if tok == "--dry-run" || tok == "-n" {
                    dry_run = true;
                    idx += 1;
                } else if tok == "--store" {
                    let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                        return Err("Missing path after `--store`.".to_string());
                    };
                    store_path = Some(PathBuf::from(val));
                    idx += 2;
                } else if let Some(val) = tok.strip_prefix("--store=") {
                    if val.trim().is_empty() {
                        return Err("Missing path after `--store=`.".to_string());
                    }
                    store_path = Some(PathBuf::from(val));
                    idx += 1;
                } else if tok == "--now" {
                    let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                        return Err("Missing RFC3339 timestamp after `--now`.".to_string());
                    };
                    now_rfc3339 = Some(val.clone());
                    idx += 2;
                } else if let Some(val) = tok.strip_prefix("--now=") {
                    if val.trim().is_empty() {
                        return Err("Missing RFC3339 timestamp after `--now=`.".to_string());
                    }
                    now_rfc3339 = Some(val.to_string());
                    idx += 1;
                } else {
                    return Err(format!(
                        "Unknown flag '{tok}'. Usage: /schedule run-due [--dry-run]"
                    ));
                }
            }
            Ok(ScheduleSlashAction::RunDue {
                dry_run,
                now_rfc3339,
                store_path,
            })
        }
        other => Err(format!(
            "Unknown /schedule command '{other}'.\n{}",
            schedule_usage_text()
        )),
    }
}

fn check_workspace_denied_by_safety(
    workspace_root: &Path,
    safety: &SafetyConfig,
) -> Option<String> {
    let denied = union_with_default_denied_paths(safety.denied_paths.clone());
    let raw_str = workspace_root.to_string_lossy();
    let norm_pb = normalize_path(workspace_root);
    let norm_str = norm_pb.to_string_lossy();

    for cand in [raw_str.as_ref(), norm_str.as_ref()] {
        let glob_target = to_glob_form(cand);
        let trimmed = glob_target.trim_end_matches('/');
        let probe_child = if trimmed.is_empty() {
            "__probe__".to_string()
        } else {
            format!("{trimmed}/__probe__")
        };
        for pattern in &denied {
            if let Ok(pat) = glob::Pattern::new(&to_glob_form(pattern)) {
                if pat.matches_with(&glob_target, DENIED_GLOB_MATCH_OPTIONS)
                    || pat.matches_with(&probe_child, DENIED_GLOB_MATCH_OPTIONS)
                {
                    return Some(pattern.clone());
                }
            }
        }
    }
    None
}

fn format_schedule_list(report: &ScheduleListReport) -> String {
    if !report.ok {
        let mut lines = vec![format!(
            "Schedule list failed ({:?}): {}",
            report.status,
            report.error.as_deref().unwrap_or("unknown error")
        )];
        if !report.guardrails_triggered.is_empty() {
            lines.push(format!(
                "  guardrails: {}",
                report.guardrails_triggered.join(", ")
            ));
        }
        for rem in &report.remediation {
            lines.push(format!("  remediation: {rem}"));
        }
        return lines.join("\n");
    }

    if report.jobs.is_empty() {
        return format!(
            "No scheduled jobs configured (0 jobs in {}).\n\
             Hint: use `selfware schedule add` or the `schedule_set` tool.",
            scrub_display_text(&report.store_path)
        );
    }

    let mut lines = vec![format!(
        "Scheduled Jobs ({} total, store: {}):",
        report.count,
        scrub_display_text(&report.store_path)
    )];
    for job in &report.jobs {
        let state = if job.enabled { "enabled" } else { "disabled" };
        let target = job
            .command
            .as_deref()
            .map(|c| format!("cmd: {}", single_line_preview(c, 52)))
            .or_else(|| {
                job.task
                    .as_deref()
                    .map(|t| format!("task: {}", single_line_preview(t, 52)))
            })
            .unwrap_or_else(|| "-".to_string());
        let last_note = match (&job.last_status, &job.last_run_at) {
            (Some(st), Some(at)) => format!(" · last={st} ({at})"),
            (Some(st), None) => format!(" · last={st}"),
            _ => String::new(),
        };
        lines.push(format!(
            "  {} [{}] `{}` · {} · workdir={}{}",
            job.id,
            state,
            job.cron,
            target,
            scrub_display_text(&job.workdir),
            last_note
        ));
    }
    lines.join("\n")
}

fn format_run_due_report(report: &RunDueReport) -> String {
    let mode = if report.dry_run { "dry-run" } else { "live" };
    if !report.ok && report.due.is_empty() {
        let mut lines = vec![format!(
            "Schedule run-due ({mode}) failed ({:?}): {}",
            report.status,
            report.error.as_deref().unwrap_or("failed")
        )];
        if !report.guardrails_triggered.is_empty() {
            lines.push(format!(
                "  guardrails: {}",
                report.guardrails_triggered.join(", ")
            ));
        }
        for rem in &report.remediation {
            lines.push(format!("  remediation: {rem}"));
        }
        return lines.join("\n");
    }

    let queued_agent = report
        .due
        .iter()
        .filter(|d| d.status == "queued_for_agent")
        .count();
    let mut lines = vec![format!(
        "Schedule run-due ({mode}, status: {:?}, now: {}): {} due, {} executed, {} queued_for_agent, {} failed",
        report.status,
        report.now,
        report.due.len(),
        report.executed.len(),
        queued_agent,
        report.failed_count
    )];

    if report.due.is_empty() {
        lines.push("  No scheduled jobs are due right now.".to_string());
    } else {
        for item in &report.due {
            let code_note = item
                .exit_code
                .map(|c| format!(" exit={c}"))
                .unwrap_or_default();
            let err_note = item
                .error
                .as_deref()
                .map(|e| format!(" — {}", single_line_preview(e, 72)))
                .unwrap_or_default();
            lines.push(format!(
                "  {} (`{}`): status={} executed={}{}{}",
                item.id, item.cron, item.status, item.executed, code_note, err_note
            ));
        }
    }
    if !report.guardrails_triggered.is_empty() {
        lines.push(format!(
            "  guardrails: {}",
            report.guardrails_triggered.join(", ")
        ));
    }
    lines.join("\n")
}

/// Handle `/schedule [list|run-due]` inside `selfware chat` or TUI.
pub async fn handle_schedule_slash(
    workspace_root: &std::path::Path,
    safety: &crate::config::SafetyConfig,
    args: &str,
) -> String {
    let action = match parse_schedule_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };

    if matches!(action, ScheduleSlashAction::Help) {
        return schedule_usage_text();
    }

    if let Some(pat) = check_workspace_denied_by_safety(workspace_root, safety) {
        return format!(
            "Schedule refused by safety guardrail: workspace '{}' matches denied path pattern '{}'.",
            scrub_display_text(&workspace_root.to_string_lossy()),
            pat
        );
    }

    let mut ctx = ScheduleContext::for_cwd(workspace_root.to_path_buf());
    ctx.allowed_paths_override = Some(safety.allowed_paths.clone());
    if let Err(err) =
        crate::schedule::validate_schedule_global_workdir(&ctx, &workspace_root.to_string_lossy())
    {
        return format!(
            "Schedule refused by safety guardrail ({:?}): {}",
            err.status,
            scrub_display_text(&err.message)
        );
    }

    match action {
        ScheduleSlashAction::Help => schedule_usage_text(),
        ScheduleSlashAction::List { store_path } => {
            ctx.store_path = store_path;
            format_schedule_list(&list_schedules(&ctx))
        }
        ScheduleSlashAction::RunDue {
            dry_run,
            now_rfc3339,
            store_path,
        } => {
            ctx.store_path = store_path;
            let report = run_due_schedules(&ctx, dry_run, now_rfc3339.as_deref()).await;
            format_run_due_report(&report)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelsSlashAction {
    Help,
    List,
    Status,
}

fn models_usage_text() -> String {
    [
        "Usage: /models [list|status]",
        "  /models         — list verified local boot models, cache status, and active model/endpoint",
        "  /models list    — same as `/models`",
        "  /models status  — inspect active model/endpoint, local boot engine, and cached GGUF weights",
    ]
    .join("\n")
}

fn parse_models_slash(args: &str) -> Result<ModelsSlashAction, String> {
    let rest = strip_slash_prefix(args, "/models");
    if rest.is_empty() {
        return Ok(ModelsSlashAction::List);
    }

    let (verb, extra) = split_first_word(rest);
    if !extra.is_empty() {
        return Err(format!(
            "Unexpected argument '{extra}'.\n{}",
            models_usage_text()
        ));
    }
    match verb.to_ascii_lowercase().as_str() {
        "help" | "-h" | "--help" => Ok(ModelsSlashAction::Help),
        "list" | "ls" => Ok(ModelsSlashAction::List),
        "status" => Ok(ModelsSlashAction::Status),
        other => Err(format!(
            "Unknown /models command '{other}'.\n{}",
            models_usage_text()
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CacheBadge {
    Cached,
    Bundled,
    NotCached,
    SizeMismatch(u64),
    SymlinkRefused,
}

impl CacheBadge {
    fn is_usable_on_disk(self) -> bool {
        matches!(self, Self::Cached | Self::Bundled)
    }

    fn label(self) -> String {
        match self {
            Self::Cached => "[cached]".to_string(),
            Self::Bundled => "[bundled]".to_string(),
            Self::NotCached => "[not cached]".to_string(),
            Self::SizeMismatch(actual) => format!("[size-mismatch: {actual}B]"),
            Self::SymlinkRefused => "[symlink-refused]".to_string(),
        }
    }
}

fn classify_boot_model_cache(
    spec: &BootModelSpec,
    cache_dir: &Path,
    bundled_candidates: &[PathBuf],
) -> CacheBadge {
    let dest = cache_dir.join(spec.file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&dest) {
        if meta.file_type().is_symlink() {
            return CacheBadge::SymlinkRefused;
        }
        if meta.file_type().is_file() {
            return if meta.len() == spec.size_bytes {
                CacheBadge::Cached
            } else {
                CacheBadge::SizeMismatch(meta.len())
            };
        }
    }
    let has_bundled = bundled_candidates.iter().any(|cand| {
        std::fs::symlink_metadata(cand).is_ok_and(|m| {
            !m.file_type().is_symlink() && m.file_type().is_file() && m.len() == spec.size_bytes
        })
    });
    if has_bundled {
        CacheBadge::Bundled
    } else {
        CacheBadge::NotCached
    }
}

fn scan_extra_cached_ggufs(cache_dir: &Path) -> Vec<(String, u64)> {
    let Ok(dir_meta) = std::fs::symlink_metadata(cache_dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return Vec::new();
    };
    let mut extras = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".gguf") {
            continue;
        }
        if BOOT_MODELS
            .iter()
            .any(|spec| spec.file_name.eq_ignore_ascii_case(name))
        {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                extras.push((name.to_string(), meta.len()));
            }
        }
    }
    extras.sort_by(|a, b| a.0.cmp(&b.0));
    extras
}

fn render_models_slash_in_dir(
    active_model: &str,
    active_endpoint: &str,
    args: &str,
    cache_dir: &Path,
    check_bundled: bool,
) -> String {
    let action = match parse_models_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };
    if matches!(action, ModelsSlashAction::Help) {
        return models_usage_text();
    }

    let model_display = if active_model.trim().is_empty() {
        "(unset)".to_string()
    } else {
        scrub_display_text(active_model.trim())
    };
    let endpoint_display = scrub_endpoint_url(active_endpoint);
    let boot_srv = snapshot_active_boot_server();
    let boot_srv_line = match boot_srv.kind {
        None | Some(EngineKind::StandbyNoServer) => {
            "standby (no local boot server active)".to_string()
        }
        Some(EngineKind::StubHarness) => format!(
            "{} [NON-NEURAL STUB — neural_inference=false]",
            EngineKind::StubHarness.as_str()
        ),
        Some(kind) => format!(
            "{} (neural_inference={}, model={})",
            kind.as_str(),
            kind.is_neural(),
            boot_srv.model_id.as_deref().unwrap_or("-")
        ),
    };

    let bundled = if check_bundled {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let env_model = std::env::var("SELFWARE_BOOT_MODEL").ok();
        bundled_model_candidates(exe_dir.as_deref(), env_model.as_deref())
    } else {
        Vec::new()
    };

    let catalog_rows: Vec<(&BootModelSpec, CacheBadge)> = BOOT_MODELS
        .iter()
        .map(|spec| (spec, classify_boot_model_cache(spec, cache_dir, &bundled)))
        .collect();
    let extras = scan_extra_cached_ggufs(cache_dir);
    let cached_count = catalog_rows
        .iter()
        .filter(|(_, b)| b.is_usable_on_disk())
        .count()
        + extras.len();

    let (disk_mb, disk_measured) = detect_available_disk_measured(cache_dir);
    let disk_note = if disk_measured {
        format!("[measured] {disk_mb} MiB free")
    } else {
        "[unmeasured] mount capacity unknown".to_string()
    };

    let mut lines = vec![
        "Models & Local Boot Catalog:".to_string(),
        format!("  Active model     : {model_display}"),
        format!("  Active endpoint  : {endpoint_display}"),
        format!("  Local boot engine: {boot_srv_line}"),
        format!(
            "  Boot cache dir   : {} ({cached_count} cached · {disk_note})",
            cache_dir.display()
        ),
    ];

    if cached_count == 0 && matches!(action, ModelsSlashAction::Status) {
        lines.push("  Cached GGUFs     : none cached on disk (0 local GGUF weights)".to_string());
    }

    if matches!(action, ModelsSlashAction::List) || cached_count > 0 {
        lines.push(String::new());
        lines.push("  Catalog Models:".to_string());
        for (spec, badge) in &catalog_rows {
            if matches!(action, ModelsSlashAction::Status) && matches!(badge, CacheBadge::NotCached)
            {
                continue;
            }
            let ctx = resolve_boot_model_context(Some(spec.id), None);
            let req_ram = required_ram_mb_for_spec(spec, ctx);
            let size_mib = spec.size_bytes as f64 / (1024.0 * 1024.0);
            let active_tag = if active_model.trim().eq_ignore_ascii_case(spec.id)
                || active_model.trim().eq_ignore_ascii_case(spec.file_name)
            {
                " *active*"
            } else {
                ""
            };
            lines.push(format!(
                "    {:<16} {:<32} {:>7.1} MiB · ctx={:<6} · req={} MiB{}",
                badge.label(),
                spec.id,
                size_mib,
                ctx,
                req_ram,
                active_tag
            ));
        }
        for (file_name, len) in &extras {
            lines.push(format!(
                "    {:<16} {:<32} {:>7.1} MiB (custom GGUF)",
                "[cached]",
                file_name,
                *len as f64 / (1024.0 * 1024.0)
            ));
        }
    }

    lines.push(String::new());
    lines.push("  Quick Actions:".to_string());
    lines.push("    /model <name>                   — switch active chat model".to_string());
    lines.push(
        "    /upgrade <gemma|lfm3|bonsai>    — upgrade local cohort model in chat".to_string(),
    );
    lines.push(
        "    selfware models upgrade <slug>  — verified CLI model upgrade & canary".to_string(),
    );
    lines.push(
        "    selfware models test --all-cached — run 8-axis behavior & honeypot audit".to_string(),
    );
    lines.join("\n")
}

/// Handle `/models [list|status]` inside `selfware chat` or TUI.
pub fn handle_models_slash(active_model: &str, active_endpoint: &str, args: &str) -> String {
    render_models_slash_in_dir(active_model, active_endpoint, args, &boot_dir(), true)
}

// ============================================================================
// 5. `/project ...` and `/phi policy ...` (Phi Time/Project & Policy Control)
// ============================================================================

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProjectSlashAction {
    Help,
    Status {
        project_id: Option<String>,
    },
    Add {
        id: Option<String>,
        name: String,
        description: Option<String>,
    },
    Milestone {
        project_id: String,
        id: Option<String>,
        title: String,
        deadline_utc: Option<String>,
    },
    Task {
        project_id: String,
        milestone_id: String,
        id: Option<String>,
        title: String,
        priority: crate::phi::project_tracker::TaskPriority,
        timebox_mins: Option<u64>,
    },
    Tick {
        on_battery: bool,
    },
}

#[allow(dead_code)]
fn project_usage_text() -> String {
    [
        "Usage: /project [status [id]|add <name>|milestone <proj> <title>|task <proj> <ms> <title>|tick]",
        "  /project                                   — show 4-state progress, time ledger & empirical ETA",
        "  /project status [project_id]               — show status for all projects or one project",
        "  /project add <name> [--id <id>] [--desc <d>] — create a tracked project",
        "  /project milestone <proj> <title> [--id <id>] [--deadline <rfc3339>] — add a milestone",
        "  /project task <proj> <ms> <title> [--id <id>] [--priority p0|normal|triage] [--timebox <mins>]",
        "  /project tick [--battery]                  — evaluate 50%/80% checkpoints & policy directives",
    ]
    .join("\n")
}

#[allow(dead_code)]
fn parse_project_slash(args: &str) -> Result<ProjectSlashAction, String> {
    let rest = strip_slash_prefix(args, "/project");
    if rest.is_empty() {
        return Ok(ProjectSlashAction::Status { project_id: None });
    }

    let tokens = split_cli_tokens(rest).map_err(str::to_string)?;
    let Some(first) = tokens.first() else {
        return Ok(ProjectSlashAction::Status { project_id: None });
    };
    let verb = first.to_ascii_lowercase();
    let tail = &tokens[1..];

    match verb.as_str() {
        "help" | "-h" | "--help" => Ok(ProjectSlashAction::Help),
        "status" | "list" | "ls" => {
            if tail.len() > 1 {
                return Err("Usage: /project status [project_id]".to_string());
            }
            Ok(ProjectSlashAction::Status {
                project_id: tail.first().cloned(),
            })
        }
        "add" | "new" => {
            let mut id = None;
            let mut description = None;
            let mut name_parts = Vec::new();
            let mut idx = 0usize;
            while idx < tail.len() {
                match tail[idx].as_str() {
                    "--id" => {
                        let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                            return Err("Missing value after `--id`.".to_string());
                        };
                        id = Some(val.clone());
                        idx += 2;
                    }
                    "--desc" | "--description" => {
                        let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                            return Err("Missing value after `--desc`.".to_string());
                        };
                        description = Some(val.clone());
                        idx += 2;
                    }
                    other if other.starts_with('-') => {
                        return Err(format!("Unknown flag '{other}'.\n{}", project_usage_text()));
                    }
                    other => {
                        name_parts.push(other.to_string());
                        idx += 1;
                    }
                }
            }
            let name = name_parts.join(" ");
            if name.trim().is_empty() {
                return Err("Usage: /project add <name> [--id <id>] [--desc <text>]".to_string());
            }
            Ok(ProjectSlashAction::Add {
                id,
                name,
                description,
            })
        }
        "milestone" | "ms" => {
            if tail.len() < 2 {
                return Err(
                    "Usage: /project milestone <project_id> <title> [--id <id>] [--deadline <rfc3339>]"
                        .to_string(),
                );
            }
            let project_id = tail[0].clone();
            let mut id = None;
            let mut deadline_utc = None;
            let mut title_parts = Vec::new();
            let mut idx = 1usize;
            while idx < tail.len() {
                match tail[idx].as_str() {
                    "--id" => {
                        let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                            return Err("Missing value after `--id`.".to_string());
                        };
                        id = Some(val.clone());
                        idx += 2;
                    }
                    "--deadline" => {
                        let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                            return Err("Missing RFC3339 value after `--deadline`.".to_string());
                        };
                        deadline_utc = Some(val.clone());
                        idx += 2;
                    }
                    other if other.starts_with('-') => {
                        return Err(format!("Unknown flag '{other}'.\n{}", project_usage_text()));
                    }
                    other => {
                        title_parts.push(other.to_string());
                        idx += 1;
                    }
                }
            }
            let title = title_parts.join(" ");
            if title.trim().is_empty() {
                return Err(
                    "Usage: /project milestone <project_id> <title> [--id <id>] [--deadline <rfc3339>]"
                        .to_string(),
                );
            }
            Ok(ProjectSlashAction::Milestone {
                project_id,
                id,
                title,
                deadline_utc,
            })
        }
        "task" => {
            if tail.len() < 3 {
                return Err(
                    "Usage: /project task <project_id> <milestone_id> <title> [--id <id>] [--priority p0|normal|triage] [--timebox <mins>]"
                        .to_string(),
                );
            }
            let project_id = tail[0].clone();
            let milestone_id = tail[1].clone();
            let mut id = None;
            let mut priority = crate::phi::project_tracker::TaskPriority::Normal;
            let mut timebox_mins = None;
            let mut title_parts = Vec::new();
            let mut idx = 2usize;
            while idx < tail.len() {
                match tail[idx].as_str() {
                    "--id" => {
                        let Some(val) = tail.get(idx + 1).filter(|s| !s.trim().is_empty()) else {
                            return Err("Missing value after `--id`.".to_string());
                        };
                        id = Some(val.clone());
                        idx += 2;
                    }
                    "--priority" => {
                        let Some(val) = tail.get(idx + 1) else {
                            return Err("Missing value after `--priority`.".to_string());
                        };
                        priority = crate::phi::project_tracker::TaskPriority::from_str_opt(val)
                            .ok_or_else(|| {
                                format!("Invalid priority '{val}' (expected p0, normal, or triage)")
                            })?;
                        idx += 2;
                    }
                    "--timebox" => {
                        let Some(val) = tail.get(idx + 1) else {
                            return Err("Missing minutes after `--timebox`.".to_string());
                        };
                        let mins = val
                            .parse::<u64>()
                            .map_err(|_| format!("Invalid timebox minutes '{val}'"))?;
                        timebox_mins = Some(mins);
                        idx += 2;
                    }
                    other if other.starts_with('-') => {
                        return Err(format!("Unknown flag '{other}'.\n{}", project_usage_text()));
                    }
                    other => {
                        title_parts.push(other.to_string());
                        idx += 1;
                    }
                }
            }
            let title = title_parts.join(" ");
            if title.trim().is_empty() {
                return Err("Usage: /project task <project_id> <milestone_id> <title>".to_string());
            }
            Ok(ProjectSlashAction::Task {
                project_id,
                milestone_id,
                id,
                title,
                priority,
                timebox_mins,
            })
        }
        "tick" => {
            let mut on_battery = false;
            for tok in tail {
                if tok == "--battery" {
                    on_battery = true;
                } else {
                    return Err(format!(
                        "Unknown flag '{tok}'. Usage: /project tick [--battery]"
                    ));
                }
            }
            Ok(ProjectSlashAction::Tick { on_battery })
        }
        other => Err(format!(
            "Unknown /project command '{other}'.\n{}",
            project_usage_text()
        )),
    }
}

#[allow(dead_code)]
fn slash_slug(raw: &str, prefix: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        format!("{prefix}-{}", chrono::Utc::now().timestamp())
    } else {
        trimmed.chars().take(48).collect()
    }
}

/// Handle `/project ...` against an in-memory `ProjectTracker` and `PhiProjectPolicy`.
#[allow(dead_code)]
pub fn handle_project_slash(
    tracker: &mut crate::phi::project_tracker::ProjectTracker,
    policy: &crate::phi::project_policy::PhiProjectPolicy,
    workspace_root: &Path,
    args: &str,
) -> String {
    use crate::phi::policy::{PhiPolicy, PhiPresence};
    use crate::phi::project_policy::{PhiPolicyEnforcer, TickContext};
    use crate::phi::project_tracker::TrackedTask;

    let action = match parse_project_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };

    match action {
        ProjectSlashAction::Help => project_usage_text(),
        ProjectSlashAction::Status { project_id } => {
            scrub_display_text(&tracker.format_status(project_id.as_deref()))
        }
        ProjectSlashAction::Add {
            id,
            name,
            description,
        } => {
            let proj_id = id.unwrap_or_else(|| slash_slug(&name, "proj"));
            match tracker.create_project(
                proj_id.clone(),
                name.clone(),
                description,
                Some(workspace_root.to_path_buf()),
            ) {
                Ok(_) => scrub_display_text(&format!("Created project '{name}' (id: {proj_id}).")),
                Err(e) => scrub_display_text(&format!("Failed to create project: {e}")),
            }
        }
        ProjectSlashAction::Milestone {
            project_id,
            id,
            title,
            deadline_utc,
        } => {
            let ms_id = id.unwrap_or_else(|| slash_slug(&title, "ms"));
            let parsed_deadline = match deadline_utc {
                Some(raw) => match chrono::DateTime::parse_from_rfc3339(raw.trim()) {
                    Ok(dt) => Some(dt.with_timezone(&chrono::Utc)),
                    Err(e) => return format!("Invalid RFC3339 deadline '{raw}': {e}"),
                },
                None => None,
            };
            match tracker.add_milestone(&project_id, ms_id.clone(), title.clone(), parsed_deadline)
            {
                Ok(_) => scrub_display_text(&format!(
                    "Added milestone '{title}' (id: {ms_id}) to project '{project_id}'."
                )),
                Err(e) => scrub_display_text(&format!("Failed to add milestone: {e}")),
            }
        }
        ProjectSlashAction::Task {
            project_id,
            milestone_id,
            id,
            title,
            priority,
            timebox_mins,
        } => {
            let task_id = id.unwrap_or_else(|| slash_slug(&title, "task"));
            let effective_mins = timebox_mins.unwrap_or(policy.default_task_timebox_mins);
            let task = TrackedTask::new(task_id.clone(), title.clone(), priority)
                .with_timebox_secs(effective_mins.saturating_mul(60));
            match tracker.add_task(&project_id, &milestone_id, task) {
                Ok(_) => scrub_display_text(&format!(
                    "Added task '{title}' (id: {task_id}, priority: {priority}, tier: {}, timebox: {effective_mins}m) to {project_id}/{milestone_id}.",
                    policy.tier_for_priority(priority)
                )),
                Err(e) => scrub_display_text(&format!("Failed to add task: {e}")),
            }
        }
        ProjectSlashAction::Tick { on_battery } => {
            let mut enforcer = PhiPolicyEnforcer::new(policy.clone());
            let mut presence = PhiPresence::new(&PhiPolicy::default());
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let eval = enforcer.evaluate_tick(
                tracker,
                &mut presence,
                &TickContext {
                    now_ms,
                    now_utc: chrono::Utc::now(),
                    on_battery,
                    ..Default::default()
                },
            );
            let mut lines = vec![format!(
                "Phi Project Tick: max_parallel={} · non_p0_frozen={} · directives={}",
                eval.effective_max_parallel_agents,
                eval.non_p0_spawns_frozen,
                eval.directives.len()
            )];
            for d in &eval.directives {
                lines.push(format!("  - {}", scrub_display_text(&format!("{d:?}"))));
            }
            lines.push(scrub_display_text(&tracker.format_status(None)));
            lines.join("\n")
        }
    }
}

/// Handle `/project ...` backed by `<workspace_root>/.selfware/phi_projects.json`.
#[allow(dead_code)]
pub fn handle_project_slash_persisted(
    workspace_root: &Path,
    policy: &crate::phi::project_policy::PhiProjectPolicy,
    args: &str,
) -> String {
    use crate::phi::project_tracker::ProjectTracker;

    let action = match parse_project_slash(args) {
        Ok(a) => a,
        Err(err) => return err,
    };
    if matches!(action, ProjectSlashAction::Help) {
        return project_usage_text();
    }
    let mut tracker = match ProjectTracker::load_for_workspace(workspace_root) {
        Ok(t) => t,
        Err(e) => return format!("Failed to load .selfware/phi_projects.json: {e}"),
    };
    let should_save = !matches!(action, ProjectSlashAction::Status { .. });
    let out = handle_project_slash(&mut tracker, policy, workspace_root, args);
    if should_save {
        if let Err(e) = tracker.save_for_workspace(workspace_root) {
            return format!("{out}\nWarning: failed to persist .selfware/phi_projects.json: {e}");
        }
    }
    out
}

#[allow(dead_code)]
fn phi_policy_usage_text() -> String {
    [
        "Usage: /phi policy [show|set <key>=<value> ...|help]",
        "  /phi policy                    — display active PhiProjectPolicy",
        "  /phi policy show               — display active PhiProjectPolicy",
        "  /phi policy set <k>=<v> [...]  — update policy fields (validated immediately)",
        "    Keys: default_task_timebox_mins, checkpoint_50, checkpoint_80, stall_replan_mins,",
        "          focus_mode (deep_work|balanced|hands_on), p0_tier, normal_tier, triage_tier,",
        "          max_parallel_agents, battery_max_parallel_agents, require_clean_success,",
        "          require_test_pass, auto_verify_caveats, forbid_unmetered_tokens,",
        "          block_on_taint, offline_fallback_fg270m, digest_cron, interrupt_on",
    ]
    .join("\n")
}

#[allow(dead_code)]
fn parse_bool_token(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("Invalid boolean '{raw}' (expected true/false)")),
    }
}

/// Handle `/phi policy [show|set <key>=<val> ...]` inside `selfware chat` or TUI.
#[allow(dead_code)]
pub fn handle_phi_policy_slash(
    policy: &mut crate::phi::project_policy::PhiProjectPolicy,
    args: &str,
) -> String {
    use crate::phi::project_policy::{PhiFocusMode, PhiInterruptTrigger};
    use crate::supervision::run_supervisor::CascadeTier;
    use std::collections::BTreeSet;

    let mut rest = strip_slash_prefix(args, "/phi");
    rest = strip_slash_prefix(rest, "policy");
    if rest.is_empty() {
        return policy.format_summary();
    }

    let tokens = match split_cli_tokens(rest) {
        Ok(t) => t,
        Err(e) => return e.to_string(),
    };
    let Some(first) = tokens.first() else {
        return policy.format_summary();
    };
    let verb = first.to_ascii_lowercase();
    let tail = &tokens[1..];

    match verb.as_str() {
        "help" | "-h" | "--help" => phi_policy_usage_text(),
        "show" | "status" => {
            if !tail.is_empty() {
                return "Usage: /phi policy show".to_string();
            }
            policy.format_summary()
        }
        "set" => {
            if tail.is_empty() {
                return phi_policy_usage_text();
            }
            let mut candidate = policy.clone();
            for tok in tail {
                let Some((k, v)) = tok.split_once('=') else {
                    return format!(
                        "Expected `key=value`, got '{tok}'.\n{}",
                        phi_policy_usage_text()
                    );
                };
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "default_task_timebox_mins" | "timebox" | "timebox_mins" => {
                        candidate.default_task_timebox_mins = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid integer for {key}: '{val}'"),
                        };
                    }
                    "checkpoint_50" => {
                        candidate.checkpoint_pcts[0] = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid u8 for {key}: '{val}'"),
                        };
                    }
                    "checkpoint_80" => {
                        candidate.checkpoint_pcts[1] = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid u8 for {key}: '{val}'"),
                        };
                    }
                    "stall_replan_mins" => {
                        candidate.stall_replan_mins = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid integer for {key}: '{val}'"),
                        };
                    }
                    "focus_mode" | "focus" => {
                        candidate.focus_mode = match PhiFocusMode::from_str_opt(val) {
                            Some(m) => m,
                            None => return format!("Invalid focus_mode '{val}'"),
                        };
                    }
                    "p0_tier" => {
                        candidate.p0_tier = match CascadeTier::from_str_opt(val) {
                            Some(t) => t,
                            None => return format!("Invalid tier '{val}'"),
                        };
                    }
                    "normal_tier" => {
                        candidate.normal_tier = match CascadeTier::from_str_opt(val) {
                            Some(t) => t,
                            None => return format!("Invalid tier '{val}'"),
                        };
                    }
                    "triage_tier" => {
                        candidate.triage_tier = match CascadeTier::from_str_opt(val) {
                            Some(t) => t,
                            None => return format!("Invalid tier '{val}'"),
                        };
                    }
                    "max_parallel_agents" | "max_parallel" => {
                        candidate.max_parallel_agents = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid integer for {key}: '{val}'"),
                        };
                    }
                    "battery_max_parallel_agents" | "battery_max_parallel" => {
                        candidate.battery_max_parallel_agents = match val.parse() {
                            Ok(n) => n,
                            Err(_) => return format!("Invalid integer for {key}: '{val}'"),
                        };
                    }
                    "require_clean_success" => {
                        candidate.require_clean_success = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "require_test_pass" => {
                        candidate.require_test_pass = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "auto_verify_caveats" => {
                        candidate.auto_verify_caveats = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "forbid_unmetered_tokens" => {
                        candidate.forbid_unmetered_tokens = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "block_on_taint" => {
                        candidate.block_on_taint = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "offline_fallback_fg270m" => {
                        candidate.offline_fallback_fg270m = match parse_bool_token(val) {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                    }
                    "digest_cron" => {
                        if val.eq_ignore_ascii_case("none") || val.eq_ignore_ascii_case("clear") {
                            candidate.digest_cron = None;
                        } else {
                            candidate.digest_cron = Some(val.to_string());
                        }
                    }
                    "interrupt_on" => {
                        let mut set = BTreeSet::new();
                        if !val.eq_ignore_ascii_case("none") {
                            for part in val.split(',') {
                                if part.trim().is_empty() {
                                    continue;
                                }
                                match PhiInterruptTrigger::from_str_opt(part) {
                                    Some(t) => {
                                        set.insert(t);
                                    }
                                    None => {
                                        return format!(
                                            "Invalid interrupt trigger '{part}' (expected frost, permission, p0_slip)"
                                        );
                                    }
                                }
                            }
                        }
                        candidate.interrupt_on = set;
                    }
                    other => {
                        return format!(
                            "Unknown policy key '{other}'.\n{}",
                            phi_policy_usage_text()
                        );
                    }
                }
            }
            if let Err(e) = candidate.validate() {
                return format!("Invalid policy update: {e}");
            }
            *policy = candidate;
            format!("Updated PhiProjectPolicy.\n{}", policy.format_summary())
        }
        other => format!(
            "Unknown /phi policy command '{other}'.\n{}",
            phi_policy_usage_text()
        ),
    }
}

/// Dispatch `/phi <policy|project> ...` inside `selfware chat` or TUI.
#[allow(dead_code)]
pub fn handle_phi_slash(
    policy: &mut crate::phi::project_policy::PhiProjectPolicy,
    tracker: &mut crate::phi::project_tracker::ProjectTracker,
    workspace_root: &Path,
    args: &str,
) -> String {
    let rest = strip_slash_prefix(args, "/phi");
    if rest.is_empty() {
        return [
            "Usage: /phi <policy|project> ...",
            "  /phi policy ...   — inspect or update PhiProjectPolicy",
            "  /phi project ...  — manage tracked projects, milestones, tasks & timeboxes",
        ]
        .join("\n");
    }
    let (sub, rem) = split_first_word(rest);
    match sub.to_ascii_lowercase().as_str() {
        "policy" => handle_phi_policy_slash(policy, rem),
        "project" | "projects" => handle_project_slash(tracker, policy, workspace_root, rem),
        "help" | "-h" | "--help" => {
            [phi_policy_usage_text(), String::new(), project_usage_text()].join("\n")
        }
        other => format!("Unknown /phi subcommand '{other}'. Expected `policy` or `project`."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tui_events::AgentEvent;
    #[cfg(unix)]
    use crate::devops::process_manager::ProcessConfig;
    use crate::resources::driver::LabelledContainer;
    use crate::resources::{
        NewResource, Probe, Resource, ResourceHandle, ResourceKind, SessionRecord,
    };
    use crate::schedule::{add_schedule, ScheduleAddRequest};
    #[cfg(unix)]
    use std::collections::HashMap;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[tokio::test]
    async fn agents_slash_empty_and_parsing() {
        let none_out = handle_agents_slash(None, "").await;
        assert!(none_out.contains("No subagent supervisor attached"));

        let none_status = handle_agents_slash(None, "status run-1").await;
        assert!(none_status.contains("No subagent supervisor attached"));

        let sup = RunSupervisor::new();
        let empty_out = handle_agents_slash(Some(&sup), "list").await;
        assert!(empty_out.contains("No active or completed subagents"));

        let prefixed = handle_agents_slash(Some(&sup), "/agents list").await;
        assert_eq!(empty_out, prefixed);

        let help = handle_agents_slash(None, "--help").await;
        assert!(help.contains("Usage: /agents"));

        let bad_cmd = handle_agents_slash(Some(&sup), "bogus").await;
        assert!(bad_cmd.contains("Unknown /agents command 'bogus'"));

        let bad_id = handle_agents_slash(Some(&sup), "status run-0").await;
        assert!(bad_id.contains("Invalid subagent id"));
    }

    #[tokio::test]
    async fn agents_slash_lifecycle_table_logs_cancel_and_wait() {
        let sup = RunSupervisor::new();

        let fast_id = sup
            .spawn("audit token budget".to_string(), async { Ok(()) })
            .await;
        let _ = sup
            .wait_result(&fast_id, Some(Duration::from_secs(2)))
            .await;
        let _ = sup
            .emit_event(
                &fast_id,
                AgentEvent::TokenUsageWithTotal {
                    prompt_tokens: 120,
                    completion_tokens: 45,
                    total_tokens: 165,
                },
            )
            .await;
        let _ = sup
            .emit_event(
                &fast_id,
                AgentEvent::ToolCompleted {
                    name: "file_read".to_string(),
                    success: true,
                    duration_ms: 4,
                },
            )
            .await;

        let slow_id = sup
            .spawn_controlled("background indexer".to_string(), |gate| async move {
                while !gate.is_cancelled() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Ok(())
            })
            .await;

        let list_out = handle_agents_slash(Some(&sup), "list").await;
        assert!(list_out.contains("Session Subagents (total: 2"));
        assert!(list_out.contains(&fast_id.to_string()));
        assert!(list_out.contains(&slow_id.to_string()));
        assert!(list_out.contains("Completed"));
        assert!(list_out.contains("Running"));
        assert!(list_out.contains("165 (120/45)"));

        let status_out = handle_agents_slash(Some(&sup), &format!("status {fast_id}")).await;
        assert!(status_out.contains(&format!("Subagent {fast_id} (Completed)")));

        let logs_out = handle_agents_slash(Some(&sup), &format!("logs {fast_id} 10")).await;
        assert!(logs_out.contains(&format!("Logs for {fast_id}")));
        assert!(logs_out.contains("file_read"));

        // Honest Rule 3 status: cancelling an already-completed subagent must not claim cancellation.
        let cancel_done = handle_agents_slash(Some(&sup), &format!("cancel {fast_id}")).await;
        assert!(cancel_done.contains("already settled (Completed)"));

        let cancel_live = handle_agents_slash(Some(&sup), &format!("cancel {slow_id}")).await;
        assert!(cancel_live.contains(&format!("Cancelled {slow_id}")));

        let wait_out = handle_agents_slash(Some(&sup), &format!("wait {slow_id}")).await;
        assert!(wait_out.contains("Aborted"));

        let unknown = handle_agents_slash(Some(&sup), "status 999").await;
        assert!(unknown.contains("Unknown subagent run id: run-999"));

        // Caveated finishes must be counted under `caveated`, never clean `completed`.
        let hold = std::sync::Arc::new(tokio::sync::Notify::new());
        let hold_c = std::sync::Arc::clone(&hold);
        let caveated_id = sup
            .spawn("unverified edit".to_string(), async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;
        assert!(
            sup.emit_event(
                &caveated_id,
                AgentEvent::CompletedWithCaveat {
                    message: "patched".to_string(),
                    caveat: "edits landed, but verification NOT PERFORMED".to_string(),
                },
            )
            .await
        );
        hold.notify_one();
        let _ = sup
            .wait_result(&caveated_id, Some(Duration::from_secs(2)))
            .await;
        let list_with_caveat = handle_agents_slash(Some(&sup), "list").await;
        assert!(
            list_with_caveat.contains("completed: 1, caveated: 1"),
            "caveated run must not increment completed count: {list_with_caveat}"
        );
        assert!(list_with_caveat.contains("CompletedWithCaveat"));
    }

    #[tokio::test]
    async fn ps_slash_empty_and_parsing() {
        let pm = ProcessManager::new();
        let empty = handle_ps_slash(Some(&pm), "").await;
        assert!(empty.contains("No managed background processes (0 active, 0 inactive)."));
        assert_eq!(empty, handle_ps_slash(Some(&pm), "/ps list").await);

        let clean_empty = handle_ps_slash(Some(&pm), "clean").await;
        assert!(clean_empty.contains("No inactive or orphaned background processes to clean"));

        let missing_logs = handle_ps_slash(Some(&pm), "logs nope").await;
        assert!(missing_logs.contains("not found"));

        let missing_stop = handle_ps_slash(Some(&pm), "stop nope").await;
        assert!(missing_stop.contains("not found"));

        let bad_sub = handle_ps_slash(Some(&pm), "explode").await;
        assert!(bad_sub.contains("Unknown /ps command 'explode'"));

        let help = handle_ps_slash(None, "help").await;
        assert!(help.contains("Usage: /ps"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ps_slash_spawn_list_logs_stop_clean_and_redaction() {
        let pm = ProcessManager::new();
        let secret_tok = "ghp_1234567890abcdef1234567890abcdef";
        let cfg = ProcessConfig {
            id: "ops-worker".to_string(),
            command: "sh".to_string(),
            args: vec![
                "-c".to_string(),
                format!("echo READY_LINE_{secret_tok}; sleep 30"),
            ],
            cwd: None,
            env: HashMap::new(),
            health_check_pattern: Some("READY_LINE_".to_string()),
            health_check_timeout_secs: Some(5),
            expected_port: None,
            auto_restart: false,
            max_restart_attempts: 0,
        };
        let summary = pm.start(cfg).await.expect("start managed sh process");
        assert!(summary.pid.is_some());

        let list_out = handle_ps_slash(Some(&pm), "list").await;
        assert!(list_out.contains("ops-worker"));
        assert!(list_out.contains("Running"));
        assert!(
            !list_out.contains(secret_tok),
            "command secret must be redacted"
        );

        let logs_out = handle_ps_slash(Some(&pm), "logs ops-worker 20").await;
        assert!(logs_out.contains("Logs for 'ops-worker'"));
        assert!(logs_out.contains("READY_LINE_"));
        assert!(
            !logs_out.contains(secret_tok),
            "log secret must be redacted"
        );

        let stop_out = handle_ps_slash(Some(&pm), "stop ops-worker").await;
        assert!(stop_out.contains("Stopped process 'ops-worker'"));

        // Honest Rule 3 status: second stop reports already inactive rather than claiming a fresh stop.
        let stop_again = handle_ps_slash(Some(&pm), "stop ops-worker").await;
        assert!(stop_again.contains("already inactive"));

        let clean_out = handle_ps_slash(Some(&pm), "clean").await;
        assert!(clean_out.contains("pruned inactive: 1"));
    }

    #[derive(Default)]
    struct FakeOpsDriver {
        stopped: Mutex<HashSet<String>>,
    }

    #[async_trait::async_trait]
    impl ResourceDriver for FakeOpsDriver {
        async fn probe(&self, resource: &Resource) -> Probe {
            if self.stopped.lock().unwrap().contains(&resource.id) {
                Probe::Gone
            } else {
                Probe::Running
            }
        }

        async fn polite_stop(&self, resource: &Resource) -> anyhow::Result<()> {
            self.stopped.lock().unwrap().insert(resource.id.clone());
            Ok(())
        }

        async fn force_stop(&self, resource: &Resource) -> anyhow::Result<()> {
            self.stopped.lock().unwrap().insert(resource.id.clone());
            Ok(())
        }

        async fn labelled_containers(&self) -> anyhow::Result<Vec<LabelledContainer>> {
            Ok(Vec::new())
        }

        fn session_alive(&self, _session: &SessionRecord) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn resources_slash_summary_badges_and_reap() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let ws = normalize_path(tmp.path());
        let empty_reg = ResourceRegistry::in_memory();

        let summary = handle_resources_slash(Some(&empty_reg), &ws, "summary").await;
        assert!(summary.contains("System & Inference Headroom:"));
        assert!(summary.contains("RAM:"));
        assert!(summary.contains("CPU:"));
        assert!(summary.contains("Workspace Disk:"));
        assert!(summary.contains("Local Boot Srv:"));
        assert!(summary.contains("Tracked Resources (total: 0"));
        assert!(summary.contains("No resources recorded."));
        assert!(
            summary.contains("[measured]")
                || summary.contains("[unmeasured]")
                || summary.contains("[simulated]")
        );

        let reg_path = ws.join("resources.json");
        let dead_session = SessionRecord {
            id: "sess-dead-1".to_string(),
            pid: u32::MAX,
            start_time: Some(1),
            started_at: chrono::Utc::now(),
        };
        let dead_reg = ResourceRegistry::at_path_as(&reg_path, dead_session);
        let zombie_id = dead_reg
            .register_owned(
                NewResource::new(
                    ResourceKind::Process,
                    ResourceHandle::Process {
                        pid: 424242,
                        pgid: None,
                        start_time: Some(77),
                        managed_id: None,
                    },
                    "orphaned-dev-server",
                ),
                "task-ended".to_string(),
                None,
            )
            .expect("register dead-session resource");

        let live_reg = ResourceRegistry::at_path(&reg_path);
        let driver = FakeOpsDriver::default();

        let dry = handle_resources_slash_with_driver(
            Some(&live_reg),
            &driver,
            &ws,
            "/resources reap --dry-run",
        )
        .await;
        assert!(dry.contains("Resource Reaper (dry-run):"));
        assert!(dry.contains("Would drain 1:"));
        assert!(dry.contains(&zombie_id));

        let reaped =
            handle_resources_slash_with_driver(Some(&live_reg), &driver, &ws, "reap").await;
        assert!(reaped.contains("reap: 1 released, 0 leaked"));

        let bad = handle_resources_slash(Some(&empty_reg), &ws, "invalid-sub").await;
        assert!(bad.contains("Unknown /resources command 'invalid-sub'"));
    }

    #[tokio::test]
    async fn schedule_slash_empty_add_run_due_and_safety_refusal() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let ws = normalize_path(tmp.path());
        let store = ws.join("schedules.json");
        let safety = SafetyConfig::default();

        let empty_out = handle_schedule_slash(
            &ws,
            &safety,
            &format!("list --store \"{}\"", store.display()),
        )
        .await;
        assert!(empty_out.contains("No scheduled jobs configured (0 jobs"));

        let mut ctx = ScheduleContext::for_cwd(ws.clone());
        ctx.store_path = Some(store.clone());
        ctx.allowed_paths_override = Some(safety.allowed_paths.clone());
        let added = add_schedule(
            &ctx,
            &ScheduleAddRequest {
                name: "nightly-audit".to_string(),
                cron: "* * * * *".to_string(),
                command: None,
                task: Some("summarize workspace status".to_string()),
                workdir: Some(ws.to_string_lossy().into_owned()),
                enabled: true,
            },
        );
        assert!(added.ok, "add_schedule failed: {:?}", added.error);

        let listed = handle_schedule_slash(
            &ws,
            &safety,
            &format!("/schedule list --store \"{}\"", store.display()),
        )
        .await;
        assert!(listed.contains("Scheduled Jobs (1 total"));
        assert!(listed.contains("nightly-audit"));
        assert!(listed.contains("[enabled]"));

        let dry = handle_schedule_slash(
            &ws,
            &safety,
            &format!("run-due --dry-run --store \"{}\"", store.display()),
        )
        .await;
        assert!(dry.contains("dry-run"));
        assert!(dry.contains("1 due, 0 executed"));

        let live = handle_schedule_slash(
            &ws,
            &safety,
            &format!("run-due --store \"{}\"", store.display()),
        )
        .await;
        assert!(live.contains("1 due, 0 executed, 1 queued_for_agent"));
        assert!(live.contains("executed=false"));

        let denied_dir = ws.join("secrets");
        std::fs::create_dir_all(&denied_dir).expect("create secrets dir");
        let refused = handle_schedule_slash(&denied_dir, &safety, "list").await;
        assert!(refused.contains("Schedule refused by safety guardrail"));
    }

    #[test]
    fn models_slash_cache_states_redaction_and_hints() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let cache_dir = normalize_path(tmp.path());

        let empty_status = render_models_slash_in_dir(
            "lfm3-1.7b-gsq-1gb",
            "http://operator:topsecretpass@127.0.0.1:8000/v1",
            "status",
            &cache_dir,
            false,
        );
        assert!(empty_status.contains("Active model     : lfm3-1.7b-gsq-1gb"));
        assert!(!empty_status.contains("topsecretpass"));
        assert!(empty_status.contains("REDACTED"));
        assert!(empty_status.contains("(0 cached"));
        assert!(empty_status.contains("none cached on disk"));
        assert!(empty_status.contains("/model <name>"));
        assert!(empty_status.contains("selfware models upgrade"));
        assert!(empty_status.contains("selfware models test --all-cached"));

        let gemma_file = cache_dir.join(crate::boot::model::MODEL_FILE_NAME);
        std::fs::write(&gemma_file, b"partial").expect("write partial gguf");
        let mismatch = render_models_slash_in_dir(
            "boot-assistant",
            "http://127.0.0.1:8787/v1",
            "list",
            &cache_dir,
            false,
        );
        assert!(mismatch.contains("[size-mismatch: 7B]"));
        assert!(mismatch.contains("(0 cached"));

        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&gemma_file)
            .expect("open partial gguf");
        f.set_len(crate::boot::model::MODEL_SIZE_BYTES)
            .expect("set exact sparse model size");
        drop(f);

        let cached = render_models_slash_in_dir(
            "boot-assistant",
            "http://127.0.0.1:8787/v1",
            "/models list",
            &cache_dir,
            false,
        );
        assert!(cached.contains("(1 cached"));
        assert!(cached.contains("[cached]"));
        assert!(cached.contains("*active*"));

        #[cfg(unix)]
        {
            let lfm_link = cache_dir.join(crate::boot::model::LFM3_1GB_MODEL_FILE_NAME);
            std::os::unix::fs::symlink(&gemma_file, &lfm_link).expect("create test symlink");
            let sym_out = render_models_slash_in_dir(
                "boot-assistant",
                "http://127.0.0.1:8787/v1",
                "list",
                &cache_dir,
                false,
            );
            assert!(sym_out.contains("[symlink-refused]"));
        }

        let pub_help = handle_models_slash("boot-assistant", "http://127.0.0.1:8787/v1", "help");
        assert!(pub_help.contains("Usage: /models"));

        let pub_bad = handle_models_slash("boot-assistant", "http://127.0.0.1:8787/v1", "bogus");
        assert!(pub_bad.contains("Unknown /models command 'bogus'"));
    }

    #[test]
    fn project_and_phi_policy_slash_commands() {
        use crate::phi::project_policy::{PhiFocusMode, PhiProjectPolicy};
        use crate::phi::project_tracker::ProjectTracker;

        let tmp = tempfile::tempdir().unwrap();
        let ws = normalize_path(tmp.path());
        let mut policy = PhiProjectPolicy::default();
        let mut tracker = ProjectTracker::new();

        let show_out = handle_phi_policy_slash(&mut policy, "show");
        assert!(show_out.contains("Phi Project Policy:"));

        let set_out = handle_phi_slash(
            &mut policy,
            &mut tracker,
            &ws,
            "/phi policy set focus_mode=deep_work timebox=45 max_parallel=6",
        );
        assert!(set_out.contains("Updated PhiProjectPolicy."));
        assert_eq!(policy.focus_mode, PhiFocusMode::DeepWork);
        assert_eq!(policy.default_task_timebox_mins, 45);
        assert_eq!(policy.max_parallel_agents, 6);

        let invalid_out = handle_phi_policy_slash(&mut policy, "set checkpoint_50=90");
        assert!(invalid_out.contains("Invalid policy update"));

        let add_proj = handle_project_slash(
            &mut tracker,
            &policy,
            &ws,
            "/project add \"Core Harness\" --id p1",
        );
        assert!(add_proj.contains("Created project 'Core Harness' (id: p1)"));

        let add_ms = handle_project_slash(
            &mut tracker,
            &policy,
            &ws,
            "/project milestone p1 \"Milestone 3\" --id m3",
        );
        assert!(add_ms.contains("Added milestone 'Milestone 3' (id: m3)"));

        let add_task = handle_project_slash(
            &mut tracker,
            &policy,
            &ws,
            "/project task p1 m3 \"Wire policy\" --id t1 --priority p0 --timebox 10",
        );
        assert!(add_task.contains("priority: p0, tier: deep, timebox: 10m"));

        let status = handle_project_slash(&mut tracker, &policy, &ws, "status p1");
        assert!(status.contains("verified=0.0%"));
        assert!(status.contains("ETA=unmeasured"));

        let persisted = handle_project_slash_persisted(&ws, &policy, "add Demo --id demo");
        assert!(persisted.contains("Created project 'Demo'"));
        assert!(ws.join(".selfware/phi_projects.json").is_file());
    }

    #[test]
    fn p1_2_format_process_logs_redacts_multiline_pem_and_age_blocks() {
        use chrono::Utc;
        let snap = ProcessLogsSnapshot {
            logs: vec![
                crate::process_manager::LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stdout,
                    content: "-----BEGIN RSA PRIVATE KEY-----".to_string(),
                },
                crate::process_manager::LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stdout,
                    content: "MIIEpAIBAAKCAQEAOpsPanelSecretRsaLine9999==".to_string(),
                },
                crate::process_manager::LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stdout,
                    content: "-----END RSA PRIVATE KEY-----".to_string(),
                },
                crate::process_manager::LogLine {
                    timestamp: Utc::now(),
                    stream: LogStream::Stdout,
                    content: "server started".to_string(),
                },
            ],
            buffered_lines: 4,
            total_lines_emitted: 4,
            dropped_lines: 0,
            omitted_lines: 0,
            lines_char_truncated: 0,
            truncated: false,
        };
        let rendered = format_process_logs("srv", &ProcessStatus::Running, &snap);
        assert!(rendered.contains("server started"), "{rendered}");
        assert!(
            !rendered.contains("OpsPanelSecretRsaLine9999"),
            "ops_panel format_process_logs leaked multi-line PEM body: {rendered}"
        );
    }
}
