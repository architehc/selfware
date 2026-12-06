//! Model-callable subagent lifecycle tool (`subagent`).
//!
//! Exposes unified lifecycle operations (`spawn`, `list`, `status`, `logs`,
//! `pause`, `resume`, `steer`/`send`, `wait`, `abort`/`kill`, `reap`) wired to
//! the session's shared [`RunSupervisor`], enforcing `SafetyChecker`,
//! `ComputerConfig` inheritance, workspace-root scoping, and bounded recursion
//! depth (`depth < max_subagent_depth`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::config::Config;
use crate::safety::SafetyChecker;
use crate::supervision::{
    RunId, RunSupervisor, SteerOutcome, SubagentOutcome, SubagentSnapshot, SubagentStartSpec,
};
use crate::tools::workspace_root::{self, WorkspaceRoot};
use crate::tools::Tool;

/// Unified subagent supervision and orchestration tool (`name() -> "subagent"`).
#[derive(Clone)]
pub struct SubagentTool {
    supervisor: Arc<RunSupervisor>,
    config: Config,
    depth: usize,
    max_depth: usize,
    workspace_root: WorkspaceRoot,
    parent_id: Option<RunId>,
}

impl Default for SubagentTool {
    fn default() -> Self {
        let config = Config::default();
        let max_depth = config.agent.max_subagent_depth;
        Self {
            supervisor: Arc::new(RunSupervisor::new()),
            config,
            depth: 0,
            max_depth,
            workspace_root: WorkspaceRoot::follow_process_cwd(),
            parent_id: None,
        }
    }
}

impl SubagentTool {
    /// Construct a `SubagentTool` bound to a live session supervisor, config,
    /// recursion depth, workspace root, and optional parent run ID.
    pub fn with_runtime(
        supervisor: Arc<RunSupervisor>,
        config: Config,
        depth: usize,
        max_depth: usize,
        workspace_root: WorkspaceRoot,
        parent_id: Option<RunId>,
    ) -> Self {
        Self {
            supervisor,
            config,
            depth,
            max_depth,
            workspace_root,
            parent_id,
        }
    }

    pub fn supervisor(&self) -> &Arc<RunSupervisor> {
        &self.supervisor
    }

    pub fn depth(&self) -> usize {
        self.depth
    }

    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    fn effective_workspace_root(&self) -> WorkspaceRoot {
        let current = workspace_root::current();
        if current.is_explicit() {
            current
        } else {
            self.workspace_root.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum IdTarget {
    All,
    Run(RunId),
}

fn parse_run_id_value(val: &Value) -> Result<RunId> {
    match val {
        Value::Number(n) => {
            let raw = n.as_u64().ok_or_else(|| {
                anyhow::anyhow!("Invalid subagent id '{n}': expected positive integer")
            })?;
            if raw == 0 {
                anyhow::bail!("Invalid subagent id '0': run IDs start at 1");
            }
            Ok(RunId(raw))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                anyhow::bail!("Subagent id cannot be empty");
            }
            let numeric = trimmed
                .strip_prefix("run-")
                .or_else(|| trimmed.strip_prefix("RUN-"))
                .unwrap_or(trimmed);
            let raw: u64 = numeric
                .parse()
                .map_err(|_| anyhow::anyhow!("Invalid subagent id '{trimmed}'"))?;
            if raw == 0 {
                anyhow::bail!("Invalid subagent id '{trimmed}': run IDs start at 1");
            }
            Ok(RunId(raw))
        }
        other => anyhow::bail!("Invalid subagent id {other}: expected string or integer"),
    }
}

fn parse_id_target(args: &Value, action: &str) -> Result<IdTarget> {
    let val = args
        .get("id")
        .filter(|v| !v.is_null())
        .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='{action}'"))?;
    if let Some(s) = val.as_str() {
        if s.trim().eq_ignore_ascii_case("all") {
            return Ok(IdTarget::All);
        }
    }
    Ok(IdTarget::Run(parse_run_id_value(val)?))
}

fn snapshot_to_json(s: &SubagentSnapshot) -> Value {
    json!({
        "id": s.id.to_string(),
        "run_id": s.id.0,
        "role": s.role,
        "task": s.task,
        "status": format!("{:?}", s.status),
        "depth": s.depth,
        "parent_id": s.parent_id.map(|p| p.to_string()),
        "elapsed_ms": s.elapsed.as_millis() as u64,
        "tool_calls": s.tool_calls,
        "prompt_tokens": s.prompt_tokens,
        "completion_tokens": s.completion_tokens,
        "total_tokens": s.total_tokens,
        "mutating_tool_calls": s.mutating_tool_calls,
        "final_output": s.final_output,
        "error": s.error,
    })
}

fn outcome_to_json(o: &SubagentOutcome) -> Value {
    json!({
        "id": o.id.to_string(),
        "run_id": o.id.0,
        "role": o.role,
        "status": format!("{:?}", o.status),
        "succeeded": o.status == crate::supervision::RunStatus::Completed,
        "depth": o.depth,
        "elapsed_ms": o.elapsed.as_millis() as u64,
        "tool_calls": o.tool_calls,
        "prompt_tokens": o.prompt_tokens,
        "completion_tokens": o.completion_tokens,
        "total_tokens": o.total_tokens,
        "mutating_tool_calls": o.mutating_tool_calls,
        "final_output": o.final_output,
        "error": o.error,
    })
}

#[async_trait]
impl Tool for SubagentTool {
    fn name(&self) -> &str {
        "subagent"
    }

    fn description(&self) -> &str {
        "Spawn and manage supervised subagents across their full lifecycle: spawn, list, status, logs, pause, resume, steer (or send), wait, abort (or kill), and reap."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["spawn", "list", "status", "logs", "pause", "resume", "steer", "wait", "abort", "reap"],
                    "description": "Subagent lifecycle action to execute."
                },
                "id": {
                    "type": ["string", "integer"],
                    "description": "Subagent run ID (e.g. \"run-1\", \"1\", or 1), or \"all\" for wait/abort."
                },
                "task": {
                    "type": "string",
                    "description": "Task prompt for the spawned subagent (required for action=\"spawn\")."
                },
                "role": {
                    "type": "string",
                    "description": "Optional role (architect, coder, tester, reviewer, documenter, devops, security, performance, visual_critic, general, or custom role)."
                },
                "message": {
                    "type": "string",
                    "description": "Steering guidance message (required for action=\"steer\")."
                },
                "tools": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional allowlist of tool names the spawned subagent may use."
                },
                "read_only": {
                    "type": "boolean",
                    "description": "When true, restrict the spawned subagent to read-only tools."
                },
                "wait": {
                    "type": "boolean",
                    "description": "When true on action=\"spawn\", wait for completion and return the outcome."
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Optional timeout in seconds for spawn or wait."
                },
                "tail": {
                    "type": "integer",
                    "description": "Number of recent log entries to return for action=\"logs\" (default: 50)."
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing required 'action' parameter"))?;

        match action {
            "spawn" => {
                if self.depth >= self.max_depth {
                    anyhow::bail!(
                        "Subagent recursion depth limit reached: current depth {} >= max_subagent_depth {}",
                        self.depth,
                        self.max_depth
                    );
                }

                let task = args
                    .get("task")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'task' parameter for action='spawn'"))?
                    .to_string();

                let role = args
                    .get("role")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

                let allowed_tools = match args.get("tools") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(items)) => {
                        let mut out = Vec::with_capacity(items.len());
                        for item in items {
                            let s = item
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .ok_or_else(|| {
                                    anyhow::anyhow!("'tools' entries must be non-empty strings")
                                })?;
                            out.push(s.to_string());
                        }
                        Some(out)
                    }
                    Some(_) => anyhow::bail!("'tools' must be an array of tool name strings"),
                };

                let read_only = args
                    .get("read_only")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let wait_sync = args
                    .get("wait")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let timeout = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .map(|s| Duration::from_secs(s.max(1)));

                let base_root = self.effective_workspace_root();
                let workspace_override = ["workspace", "workspace_root", "path", "cwd"]
                    .iter()
                    .find_map(|key| args.get(*key).and_then(|v| v.as_str()))
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let effective_root = if let Some(raw_path) = workspace_override {
                    if crate::safety::source_context::path_contains_private_discovery_state(
                        Path::new(raw_path),
                    ) {
                        anyhow::bail!(
                            "Subagent workspace path '{}' targets a forbidden private discovery directory",
                            raw_path
                        );
                    }
                    let checker =
                        SafetyChecker::with_working_dir(&self.config.safety, base_root.path());
                    checker.check_path_for_write(raw_path)?;
                    let resolved = base_root.resolve(Path::new(raw_path));
                    if crate::safety::source_context::path_contains_private_discovery_state(
                        &resolved,
                    ) {
                        anyhow::bail!(
                            "Subagent workspace path '{}' resolves into a forbidden private discovery directory",
                            resolved.display()
                        );
                    }
                    checker.check_path_for_write(&resolved.to_string_lossy())?;
                    let resolved_probe = resolved.join("__subagent_workspace_probe__");
                    checker.check_path_for_write(&resolved_probe.to_string_lossy())?;
                    if !resolved.is_dir() {
                        anyhow::bail!(
                            "Subagent workspace path '{}' is not an existing directory",
                            resolved.display()
                        );
                    }
                    let canonical = std::fs::canonicalize(&resolved).map_err(|e| {
                        anyhow::anyhow!(
                            "Failed to canonicalize subagent workspace path '{}': {e}",
                            resolved.display()
                        )
                    })?;
                    if !canonical.is_dir() {
                        anyhow::bail!(
                            "Subagent workspace path '{}' is not an existing directory",
                            canonical.display()
                        );
                    }
                    if crate::safety::source_context::path_contains_private_discovery_state(
                        &canonical,
                    ) {
                        anyhow::bail!(
                            "Subagent workspace path '{}' canonicalizes into a forbidden private discovery directory",
                            canonical.display()
                        );
                    }
                    checker.check_path_for_write(&canonical.to_string_lossy())?;
                    let canonical_probe = canonical.join("__subagent_workspace_probe__");
                    checker.check_path_for_write(&canonical_probe.to_string_lossy())?;
                    WorkspaceRoot::fixed(canonical)
                } else {
                    base_root
                };

                let child_depth = self.depth.saturating_add(1);
                let mut spec = SubagentStartSpec::new(task, self.config.clone())
                    .with_depth(child_depth, self.max_depth)
                    .with_read_only(read_only)
                    .with_workspace_root(effective_root);
                if let Some(r) = role.clone() {
                    spec = spec.with_role(r);
                }
                if let Some(tools) = allowed_tools {
                    spec = spec.with_allowed_tools(tools);
                }
                if let Some(pid) = self.parent_id {
                    spec = spec.with_parent_id(pid);
                }
                if let Some(t) = timeout {
                    spec = spec.with_timeout(t);
                }

                let id = self.supervisor.start_subagent(spec).await?;
                if wait_sync {
                    let outcome = self.supervisor.wait_result(&id, timeout).await?;
                    Ok(outcome_to_json(&outcome))
                } else {
                    Ok(json!({
                        "id": id.to_string(),
                        "run_id": id.0,
                        "role": role,
                        "status": "Running",
                        "depth": child_depth,
                    }))
                }
            }
            "list" => {
                let snapshots = self.supervisor.list_detailed().await;
                let items: Vec<Value> = snapshots.iter().map(snapshot_to_json).collect();
                Ok(json!({
                    "subagents": items,
                    "count": snapshots.len(),
                }))
            }
            "status" => {
                let id_val = args
                    .get("id")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='status'"))?;
                let id = parse_run_id_value(id_val)?;
                let snap = self
                    .supervisor
                    .status_detailed(&id)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("Unknown subagent run id: {id}"))?;
                Ok(snapshot_to_json(&snap))
            }
            "logs" => {
                let id_val = args
                    .get("id")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='logs'"))?;
                let id = parse_run_id_value(id_val)?;
                let tail = args
                    .get("tail")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(50) as usize;
                let snap = self
                    .supervisor
                    .logs_with_meta(&id, tail)
                    .await
                    .ok_or_else(|| anyhow::anyhow!("Unknown subagent run id: {id}"))?;
                Ok(json!({
                    "id": id.to_string(),
                    "run_id": id.0,
                    "count": snap.entries.len(),
                    "logs": snap.entries,
                    "buffered_logs": snap.buffered_logs,
                    "total_logs_emitted": snap.total_logs_emitted,
                    "dropped_logs": snap.dropped_logs,
                    "omitted_logs": snap.omitted_logs,
                    "messages_char_truncated": snap.messages_char_truncated,
                    "truncated": snap.truncated,
                }))
            }
            "pause" => {
                let id_val = args
                    .get("id")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='pause'"))?;
                let id = parse_run_id_value(id_val)?;
                self.supervisor.pause(&id).await?;
                Ok(json!({
                    "id": id.to_string(),
                    "run_id": id.0,
                    "status": "Paused",
                }))
            }
            "resume" => {
                let id_val = args
                    .get("id")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='resume'"))?;
                let id = parse_run_id_value(id_val)?;
                self.supervisor.resume(&id).await?;
                Ok(json!({
                    "id": id.to_string(),
                    "run_id": id.0,
                    "status": "Running",
                }))
            }
            "steer" | "send" => {
                let id_val = args
                    .get("id")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'id' parameter for action='{action}'"))?;
                let id = parse_run_id_value(id_val)?;
                let message = args
                    .get("message")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing required 'message' parameter for action='{action}'"))?
                    .to_string();
                let outcome = self.supervisor.steer(&id, message).await?;
                match outcome {
                    SteerOutcome::Queued { id, queue_len } => Ok(json!({
                        "id": id.to_string(),
                        "run_id": id.0,
                        "mode": "queued",
                        "queue_len": queue_len,
                    })),
                    SteerOutcome::SpawnedFollowUp {
                        parent_id,
                        follow_up_id,
                    } => Ok(json!({
                        "id": parent_id.to_string(),
                        "follow_up_id": follow_up_id.to_string(),
                        "follow_up_run_id": follow_up_id.0,
                        "mode": "follow_up",
                    })),
                }
            }
            "wait" => {
                let target = parse_id_target(&args, "wait")?;
                let timeout = args
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .map(|s| Duration::from_secs(s.max(1)));
                match target {
                    IdTarget::All => {
                        let outcomes = self.supervisor.wait_all(None, timeout).await?;
                        let total_mutating: usize =
                            outcomes.iter().map(|o| o.mutating_tool_calls).sum();
                        let all_succeeded = outcomes
                            .iter()
                            .all(|o| o.status == crate::supervision::RunStatus::Completed);
                        let items: Vec<Value> = outcomes.iter().map(outcome_to_json).collect();
                        Ok(json!({
                            "outcomes": items,
                            "count": outcomes.len(),
                            "all_succeeded": all_succeeded,
                            "mutating_tool_calls": total_mutating,
                        }))
                    }
                    IdTarget::Run(id) => {
                        let outcome = self.supervisor.wait_result(&id, timeout).await?;
                        Ok(outcome_to_json(&outcome))
                    }
                }
            }
            "abort" | "kill" => {
                let target = parse_id_target(&args, action)?;
                match target {
                    IdTarget::All => {
                        let aborted = self.supervisor.abort_all().await;
                        let ids: Vec<String> = aborted.iter().map(ToString::to_string).collect();
                        Ok(json!({
                            "aborted": ids,
                            "count": aborted.len(),
                        }))
                    }
                    IdTarget::Run(id) => {
                        if !self.supervisor.abort(&id).await {
                            anyhow::bail!("Unknown subagent run id: {id}");
                        }
                        Ok(json!({
                            "id": id.to_string(),
                            "run_id": id.0,
                            "aborted": [id.to_string()],
                            "status": "Aborted",
                        }))
                    }
                }
            }
            "reap" => {
                let reaped = self.supervisor.reap_terminal().await;
                let items: Vec<Value> = reaped
                    .iter()
                    .map(|(id, status)| {
                        json!({
                            "id": id.to_string(),
                            "run_id": id.0,
                            "status": format!("{status:?}"),
                        })
                    })
                    .collect();
                Ok(json!({
                    "reaped": items,
                    "count": reaped.len(),
                }))
            }
            other => anyhow::bail!(
                "Unknown subagent action '{other}'. Valid actions: spawn, list, status, logs, pause, resume, steer, wait, abort, reap"
            ),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/subagent/subagent_test.rs"]
mod tests;
