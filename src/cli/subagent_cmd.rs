//! Shared `/subagent` slash-command parser, executor, and status formatter.
//!
//! Used uniformly across the interactive REPL (`Agent::interactive*`),
//! the TUI dashboard (`src/ui/tui/mod.rs`), the orchestrator REPL
//! (`src/cli/orchestrate_cmd.rs`), and multi-agent interactive mode
//! (`src/orchestration/multiagent/interactive.rs`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Result};

use crate::config::Config;
use crate::supervision::{
    RunId, RunSupervisor, SteerOutcome, SubagentLogEntry, SubagentOutcome, SubagentSnapshot,
    SubagentStartSpec,
};
use crate::swarm::AgentRole;

/// Target for `/subagent wait` and `/subagent abort` (`kill`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentTarget {
    Id(RunId),
    All,
}

/// Parsed `/subagent` slash command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentSlashAction {
    Help,
    Spawn {
        role: Option<AgentRole>,
        task: String,
    },
    List,
    Status {
        id: RunId,
    },
    Logs {
        id: RunId,
        tail: usize,
    },
    Pause {
        id: RunId,
    },
    Resume {
        id: RunId,
    },
    Steer {
        id: RunId,
        message: String,
    },
    Wait {
        target: SubagentTarget,
    },
    Abort {
        target: SubagentTarget,
    },
    Reap,
}

/// Valid role names advertised in usage and error messages.
pub const VALID_ROLE_NAMES: &str =
    "architect, coder, tester, reviewer, documenter, devops, security, performance, visual_critic, general";

/// Human-readable usage text for `/subagent`.
pub fn subagent_usage_text() -> String {
    [
        "Usage: /subagent <command> [args]",
        "  /subagent spawn [--role <role>] <task>  — spawn an isolated supervised subagent",
        "  /subagent list                          — list active and completed subagents",
        "  /subagent status <id>                   — inspect detailed status, tokens & output",
        "  /subagent logs <id> [tail]              — show recent events and output",
        "  /subagent pause <id>                    — cooperatively pause a running subagent",
        "  /subagent resume <id>                   — resume a paused subagent",
        "  /subagent steer <id> <message>          — inject live steering guidance (alias: send)",
        "  /subagent wait <id|all>                 — await completion and print output",
        "  /subagent abort <id|all>                — cooperatively abort subagent(s) (alias: kill)",
        "  /subagent reap                          — remove finished subagents from the roster",
    ]
    .join("\n")
}

/// Parse a run identifier (`run-1`, `RUN-1`, or `1`).
pub fn parse_run_id_str(raw: &str) -> Result<RunId> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("Subagent id cannot be empty");
    }
    let numeric = trimmed
        .strip_prefix("run-")
        .or_else(|| trimmed.strip_prefix("RUN-"))
        .unwrap_or(trimmed);
    let id: u64 = numeric.parse().map_err(|_| {
        anyhow::anyhow!("Invalid subagent id '{trimmed}' (expected e.g. run-1 or 1)")
    })?;
    if id == 0 {
        bail!("Invalid subagent id '{trimmed}': run IDs start at 1");
    }
    Ok(RunId(id))
}

fn parse_target_str(raw: &str) -> Result<SubagentTarget> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("all") {
        Ok(SubagentTarget::All)
    } else {
        Ok(SubagentTarget::Id(parse_run_id_str(trimmed)?))
    }
}

fn split_first_word(s: &str) -> (&str, &str) {
    let trimmed = s.trim_start();
    match trimmed.find(char::is_whitespace) {
        Some(idx) => (&trimmed[..idx], trimmed[idx..].trim_start()),
        None => (trimmed, ""),
    }
}

fn parse_spawn_args(mut rest: &str) -> Result<SubagentSlashAction> {
    let mut role: Option<AgentRole> = None;

    loop {
        let trimmed = rest.trim_start();
        if let Some(after_eq) = trimmed.strip_prefix("--role=") {
            let (raw_role, remainder) = split_first_word(after_eq);
            if raw_role.is_empty() {
                bail!("Missing role name after `--role=`. Valid roles: {VALID_ROLE_NAMES}");
            }
            let parsed = AgentRole::from_str_name(raw_role).ok_or_else(|| {
                anyhow::anyhow!("Unknown role '{raw_role}'. Valid roles: {VALID_ROLE_NAMES}")
            })?;
            role = Some(parsed);
            rest = remainder;
            continue;
        }
        if trimmed == "--role" || trimmed.starts_with("--role ") || trimmed.starts_with("--role\t")
        {
            let after_flag = trimmed["--role".len()..].trim_start();
            let (raw_role, remainder) = split_first_word(after_flag);
            if raw_role.is_empty() {
                bail!("Missing role name after `--role`. Valid roles: {VALID_ROLE_NAMES}");
            }
            let parsed = AgentRole::from_str_name(raw_role).ok_or_else(|| {
                anyhow::anyhow!("Unknown role '{raw_role}'. Valid roles: {VALID_ROLE_NAMES}")
            })?;
            role = Some(parsed);
            rest = remainder;
            continue;
        }
        rest = trimmed;
        break;
    }

    let task = rest.trim().to_string();
    if task.is_empty() {
        bail!("Usage: /subagent spawn [--role <role>] <task>");
    }

    Ok(SubagentSlashAction::Spawn { role, task })
}

/// Parse a `/subagent ...` slash command into a [`SubagentSlashAction`].
pub fn parse_subagent_slash(input: &str) -> Result<SubagentSlashAction> {
    let trimmed = input.trim();
    let Some(after_prefix) = trimmed.strip_prefix("/subagent") else {
        bail!("Expected `/subagent` command, got '{trimmed}'");
    };
    if !after_prefix.is_empty() && !after_prefix.starts_with(char::is_whitespace) {
        bail!("Expected `/subagent` command, got '{trimmed}'");
    }

    let rest = after_prefix.trim();
    if rest.is_empty() {
        return Ok(SubagentSlashAction::Help);
    }

    let (verb, args) = split_first_word(rest);
    match verb.to_ascii_lowercase().as_str() {
        "help" | "-h" | "--help" => Ok(SubagentSlashAction::Help),
        "spawn" => parse_spawn_args(args),
        "list" | "ls" => {
            if !args.is_empty() {
                bail!("Usage: /subagent list");
            }
            Ok(SubagentSlashAction::List)
        }
        "status" => {
            let (id_raw, extra) = split_first_word(args);
            if id_raw.is_empty() || !extra.is_empty() {
                bail!("Usage: /subagent status <id>");
            }
            Ok(SubagentSlashAction::Status {
                id: parse_run_id_str(id_raw)?,
            })
        }
        "logs" => {
            let (id_raw, tail_raw) = split_first_word(args);
            if id_raw.is_empty() {
                bail!("Usage: /subagent logs <id> [tail]");
            }
            let id = parse_run_id_str(id_raw)?;
            let tail = if tail_raw.is_empty() {
                50
            } else {
                let (count_str, extra) = split_first_word(tail_raw);
                if !extra.is_empty() {
                    bail!("Usage: /subagent logs <id> [tail]");
                }
                let parsed: usize = count_str
                    .parse()
                    .map_err(|_| anyhow::anyhow!("Invalid tail count '{count_str}'"))?;
                parsed
            };
            Ok(SubagentSlashAction::Logs { id, tail })
        }
        "pause" => {
            let (id_raw, extra) = split_first_word(args);
            if id_raw.is_empty() || !extra.is_empty() {
                bail!("Usage: /subagent pause <id>");
            }
            Ok(SubagentSlashAction::Pause {
                id: parse_run_id_str(id_raw)?,
            })
        }
        "resume" => {
            let (id_raw, extra) = split_first_word(args);
            if id_raw.is_empty() || !extra.is_empty() {
                bail!("Usage: /subagent resume <id>");
            }
            Ok(SubagentSlashAction::Resume {
                id: parse_run_id_str(id_raw)?,
            })
        }
        "steer" | "send" => {
            let (id_raw, msg) = split_first_word(args);
            let message = msg.trim().to_string();
            if id_raw.is_empty() || message.is_empty() {
                bail!("Usage: /subagent {verb} <id> <message>");
            }
            Ok(SubagentSlashAction::Steer {
                id: parse_run_id_str(id_raw)?,
                message,
            })
        }
        "wait" => {
            let (target_raw, extra) = split_first_word(args);
            if target_raw.is_empty() || !extra.is_empty() {
                bail!("Usage: /subagent wait <id|all>");
            }
            Ok(SubagentSlashAction::Wait {
                target: parse_target_str(target_raw)?,
            })
        }
        "abort" | "kill" => {
            let (target_raw, extra) = split_first_word(args);
            if target_raw.is_empty() || !extra.is_empty() {
                bail!("Usage: /subagent {verb} <id|all>");
            }
            Ok(SubagentSlashAction::Abort {
                target: parse_target_str(target_raw)?,
            })
        }
        "reap" => {
            if !args.is_empty() {
                bail!("Usage: /subagent reap");
            }
            Ok(SubagentSlashAction::Reap)
        }
        other => bail!(
            "Unknown /subagent command '{other}'.\n{}",
            subagent_usage_text()
        ),
    }
}

/// Format a [`Duration`] concisely for subagent status tables.
pub fn format_elapsed(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        let secs = d.as_secs();
        format!("{}m{}s", secs / 60, secs % 60)
    }
}

fn single_line_preview(s: &str, max_chars: usize) -> String {
    let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let prefix: String = collapsed
            .chars()
            .take(max_chars.saturating_sub(3))
            .collect();
        format!("{prefix}...")
    }
}

/// Format a list of [`SubagentSnapshot`] entries as a readable table.
pub fn format_subagent_list(snapshots: &[SubagentSnapshot]) -> String {
    if snapshots.is_empty() {
        return "No active or completed subagents in this session.".to_string();
    }
    let mut lines = vec![format!("Subagents ({}):", snapshots.len())];
    for s in snapshots {
        let role = s.role.as_deref().unwrap_or("general");
        let elapsed = format_elapsed(s.elapsed);
        let preview = match (&s.error, &s.caveat, &s.final_output) {
            (Some(err), _, _) => format!(" | err: {}", single_line_preview(err, 60)),
            (None, Some(cav), Some(out)) if !out.trim().is_empty() => format!(
                " | caveat: {} | out: {}",
                single_line_preview(cav, 36),
                single_line_preview(out, 36)
            ),
            (None, Some(cav), _) => format!(" | caveat: {}", single_line_preview(cav, 60)),
            (None, None, Some(out)) if !out.trim().is_empty() => {
                format!(" | out: {}", single_line_preview(out, 60))
            }
            _ => format!(" | task: {}", single_line_preview(&s.task, 50)),
        };
        let tok_field = if s.token_accounting_complete {
            format!("tok={}", s.total_tokens)
        } else {
            let approx = s.total_tokens.saturating_add(s.estimated_or_partial_tokens);
            format!("tok=~{approx}(incomplete)")
        };
        lines.push(format!(
            "  {} | role={} | {:?} | {} | tools={} (mut={}) | {}{}",
            s.id, role, s.status, elapsed, s.tool_calls, s.mutating_tool_calls, tok_field, preview
        ));
    }
    lines.join("\n")
}

/// Format detailed status for a single [`SubagentSnapshot`].
pub fn format_subagent_status(s: &SubagentSnapshot, recent_logs: &[SubagentLogEntry]) -> String {
    let role = s.role.as_deref().unwrap_or("general");
    let parent = s
        .parent_id
        .map(|p| p.to_string())
        .unwrap_or_else(|| "root".to_string());
    let tokens_field = if s.token_accounting_complete {
        format!(
            "tokens: {} (prompt {}, completion {})",
            s.total_tokens, s.prompt_tokens, s.completion_tokens
        )
    } else {
        let approx = s.total_tokens.saturating_add(s.estimated_or_partial_tokens);
        format!(
            "tokens: incomplete (~{} incl. estimates; {} measured)",
            approx, s.total_tokens
        )
    };
    let mut lines = vec![
        format!("Subagent {} ({:?})", s.id, s.status),
        format!(
            "  role: {role} · depth: {} · parent: {parent} · elapsed: {}",
            s.depth,
            format_elapsed(s.elapsed)
        ),
        format!(
            "  tool_calls: {} (mutating: {}) · {}",
            s.tool_calls, s.mutating_tool_calls, tokens_field
        ),
        format!("  task: {}", single_line_preview(&s.task, 160)),
    ];
    if let Some(ref cav) = s.caveat {
        if !cav.trim().is_empty() {
            lines.push(format!("  caveat: {}", cav.trim()));
        }
    } else if s.status == crate::supervision::RunStatus::CompletedWithCaveat {
        lines.push("  caveat: outcome not verified clean".to_string());
    }
    if let Some(ref out) = s.final_output {
        if !out.trim().is_empty() {
            lines.push(format!("  output: {}", single_line_preview(out, 240)));
        }
    }
    if let Some(ref err) = s.error {
        lines.push(format!("  error: {err}"));
    }
    if !recent_logs.is_empty() {
        lines.push(format!("  recent events ({}):", recent_logs.len()));
        for entry in recent_logs {
            lines.push(format!("    [{}] {}", entry.kind, entry.message));
        }
    }
    lines.join("\n")
}

/// Format a [`SubagentOutcome`].
pub fn format_subagent_outcome(o: &SubagentOutcome) -> String {
    let role = o.role.as_deref().unwrap_or("general");
    let tok_field = if o.token_accounting_complete {
        format!("tok={}", o.total_tokens)
    } else {
        let approx = o.total_tokens.saturating_add(o.estimated_or_partial_tokens);
        format!("tok=~{approx}(incomplete)")
    };
    let mut lines = vec![format!(
        "{} | role={} | {:?} | {} | tools={} | {}",
        o.id,
        role,
        o.status,
        format_elapsed(o.elapsed),
        o.tool_calls,
        tok_field
    )];
    if let Some(ref cav) = o.caveat {
        if !cav.trim().is_empty() {
            lines.push(format!("  caveat: {}", cav.trim()));
        }
    } else if o.status == crate::supervision::RunStatus::CompletedWithCaveat {
        lines.push("  caveat: outcome not verified clean".to_string());
    }
    if let Some(ref out) = o.final_output {
        if !out.trim().is_empty() {
            lines.push(format!("  output: {out}"));
        }
    }
    if let Some(ref err) = o.error {
        lines.push(format!("  error: {err}"));
    }
    lines.join("\n")
}

/// Execute a parsed [`SubagentSlashAction`] against the shared [`RunSupervisor`].
pub async fn execute_subagent_slash_command(
    action: SubagentSlashAction,
    supervisor: &Arc<RunSupervisor>,
    config: &Config,
) -> String {
    match action {
        SubagentSlashAction::Help => subagent_usage_text(),
        SubagentSlashAction::Spawn { role, task } => {
            let (current_gen, inherited_taint, parent_sink) =
                supervisor.inherited_parent_taint_snapshot();
            let mut spec = SubagentStartSpec::new(task, config.clone())
                .with_depth(1, config.agent.max_subagent_depth)
                .with_workspace_root(crate::tools::workspace_root::current())
                .with_captured_taint_generation(current_gen)
                .with_session_taint(inherited_taint);
            if let Some(sink) = parent_sink {
                spec = spec.with_parent_taint_sink(sink);
            }
            let role_label = role.map(|r| r.name().to_string());
            if let Some(r) = role {
                spec = spec
                    .with_role(r.name())
                    .with_role_system_prompt(r.system_prompt());
            }
            match supervisor.start_subagent(spec).await {
                Ok(id) => format!(
                    "Spawned subagent {} (role: {}) — status: Running",
                    id,
                    role_label.as_deref().unwrap_or("general")
                ),
                Err(e) => format!("Failed to spawn subagent: {e}"),
            }
        }
        SubagentSlashAction::List => {
            let snapshots = supervisor.list_detailed().await;
            format_subagent_list(&snapshots)
        }
        SubagentSlashAction::Status { id } => match supervisor.status_detailed(&id).await {
            Some(snap) => {
                let logs = supervisor.logs(&id, 5).await.unwrap_or_default();
                format_subagent_status(&snap, &logs)
            }
            None => format!("Unknown subagent run id: {id}"),
        },
        SubagentSlashAction::Logs { id, tail } => match supervisor.logs(&id, tail).await {
            Some(entries) => {
                let mut lines = vec![format!("Logs for {id} ({} entries):", entries.len())];
                if entries.is_empty() {
                    lines.push("  (no events recorded yet)".to_string());
                } else {
                    for entry in entries {
                        lines.push(format!("  [{}] {}", entry.kind, entry.message));
                    }
                }
                if let Some(snap) = supervisor.status_detailed(&id).await {
                    if let Some(ref out) = snap.final_output {
                        if !out.trim().is_empty() {
                            lines.push(format!("Final output:\n{out}"));
                        }
                    }
                    if let Some(ref err) = snap.error {
                        lines.push(format!("Error: {err}"));
                    }
                }
                lines.join("\n")
            }
            None => format!("Unknown subagent run id: {id}"),
        },
        SubagentSlashAction::Pause { id } => match supervisor.pause(&id).await {
            Ok(()) => format!("Paused {id}"),
            Err(e) => format!("Failed to pause {id}: {e}"),
        },
        SubagentSlashAction::Resume { id } => match supervisor.resume(&id).await {
            Ok(()) => format!("Resumed {id}"),
            Err(e) => format!("Failed to resume {id}: {e}"),
        },
        SubagentSlashAction::Steer { id, message } => {
            let (_, inherited_taint, _) = supervisor.inherited_parent_taint_snapshot();
            if inherited_taint.is_tainted() {
                supervisor.merge_taint_into_run(&id, &inherited_taint);
            }
            match supervisor.steer(&id, message).await {
                Ok(SteerOutcome::Queued { id, queue_len }) => {
                    format!("Steered {id} (queued live guidance #{queue_len})")
                }
                Ok(SteerOutcome::SpawnedFollowUp {
                    parent_id,
                    follow_up_id,
                }) => {
                    if inherited_taint.is_tainted() {
                        supervisor.merge_taint_into_run(&follow_up_id, &inherited_taint);
                    }
                    format!(
                        "Steered completed {parent_id}: spawned follow-up subagent {follow_up_id}"
                    )
                }
                Err(e) => format!("Failed to steer {id}: {e}"),
            }
        }
        SubagentSlashAction::Wait { target } => match target {
            SubagentTarget::Id(id) => match supervisor.wait_result(&id, None).await {
                Ok(outcome) => format_subagent_outcome(&outcome),
                Err(e) => format!("Failed waiting for {id}: {e}"),
            },
            SubagentTarget::All => match supervisor.wait_all(None, None).await {
                Ok(outcomes) => {
                    if outcomes.is_empty() {
                        "No subagents to wait for.".to_string()
                    } else {
                        outcomes
                            .iter()
                            .map(format_subagent_outcome)
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                }
                Err(e) => format!("Failed waiting for subagents: {e}"),
            },
        },
        SubagentSlashAction::Abort { target } => match target {
            SubagentTarget::Id(id) => {
                if supervisor.abort(&id).await {
                    format!("Aborted {id} (cooperative cancellation)")
                } else if let Some(status) = supervisor.status(&id).await {
                    format!("Subagent {id} already settled ({status:?})")
                } else {
                    format!("Unknown subagent run id: {id}")
                }
            }
            SubagentTarget::All => {
                let aborted = supervisor.abort_all().await;
                if aborted.is_empty() {
                    "No active subagents to abort.".to_string()
                } else {
                    let ids: Vec<String> = aborted.iter().map(ToString::to_string).collect();
                    format!("Aborted {} subagent(s): {}", ids.len(), ids.join(", "))
                }
            }
        },
        SubagentSlashAction::Reap => {
            let reaped = supervisor.reap_terminal().await;
            if reaped.is_empty() {
                "No finished subagents to reap.".to_string()
            } else {
                let ids: Vec<String> = reaped
                    .iter()
                    .map(|(id, status)| format!("{id} ({status:?})"))
                    .collect();
                format!(
                    "Reaped {} finished subagent(s): {}",
                    ids.len(),
                    ids.join(", ")
                )
            }
        }
    }
}

/// Format live session subagents (if any) alongside the static swarm roster.
///
/// Preserves `crate::cli::agents_status_text` verbatim when no subagents are
/// tracked in `supervisor`.
pub async fn agents_and_subagents_status_text(supervisor: &RunSupervisor) -> String {
    let snapshots = supervisor.list_detailed().await;
    if snapshots.is_empty() {
        return crate::cli::agents_status_text();
    }
    format!(
        "{}\n\n{}",
        format_subagent_list(&snapshots),
        crate::cli::agents_status_text()
    )
}
