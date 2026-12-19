//! Model-callable subagent lifecycle tool (`subagent`).
//!
//! Exposes unified lifecycle operations (`spawn`, `list`, `status`, `logs`,
//! `pause`, `resume`, `steer`/`send`, `wait`, `abort`/`kill`, `reap`) wired to
//! the session's shared [`RunSupervisor`], enforcing `SafetyChecker`,
//! `ComputerConfig` inheritance, workspace-root scoping, and bounded recursion
//! depth (`depth < max_subagent_depth`).

use std::path::Path;
use std::sync::{Arc, RwLock as SyncRwLock};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::config::Config;
use crate::safety::taint_airlock::SessionTaintState;
use crate::safety::SafetyChecker;
pub use crate::supervision::run_supervisor::CascadeTier;
use crate::supervision::run_supervisor::{
    current_inherited_subagent_taint, record_current_subagent_taint,
};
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
    session_taint: Arc<SyncRwLock<SessionTaintState>>,
}

impl Default for SubagentTool {
    fn default() -> Self {
        let config = Config::default();
        let max_depth = config.agent.max_subagent_depth;
        let supervisor = Arc::new(RunSupervisor::new());
        let initial_taint = current_inherited_subagent_taint().unwrap_or_default();
        let session_taint = Arc::new(SyncRwLock::new(initial_taint));
        supervisor.register_parent_taint_handle(&session_taint);
        Self {
            supervisor,
            config,
            depth: 0,
            max_depth,
            workspace_root: WorkspaceRoot::follow_process_cwd(),
            parent_id: None,
            session_taint,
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
        let mut initial_taint = current_inherited_subagent_taint().unwrap_or_default();
        initial_taint.merge(&supervisor.recorded_session_taint());
        initial_taint
            .advance_declassification_generation_to(supervisor.declassification_generation());
        let session_taint = Arc::new(SyncRwLock::new(initial_taint));
        supervisor.register_parent_taint_handle(&session_taint);
        Self {
            supervisor,
            config,
            depth,
            max_depth,
            workspace_root,
            parent_id,
            session_taint,
        }
    }

    /// Share a live parent `SessionTaintState` handle so spawned subagents inherit
    /// current session taint and propagate child taint back monotonically on completion.
    pub fn with_session_taint_handle(
        mut self,
        session_taint: Arc<SyncRwLock<SessionTaintState>>,
    ) -> Self {
        if let Some(inherited) = current_inherited_subagent_taint() {
            if inherited.is_tainted() {
                session_taint
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .merge(&inherited);
            }
        }
        self.supervisor.register_parent_taint_handle(&session_taint);
        self.session_taint = session_taint;
        self
    }

    /// Snapshot the effective `SessionTaintState` and live parent taint handle's
    /// `declassification_generation` atomically (`P0 #3a`).
    pub fn snapshot_taint_and_generation(&self) -> (SessionTaintState, u64) {
        let handle_snap = self
            .session_taint
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let captured_gen = handle_snap.declassification_generation();
        let mut effective = handle_snap;
        effective.merge(&self.supervisor.recorded_session_taint());
        if let Some(active) = current_inherited_subagent_taint() {
            effective.merge(&active);
        }
        (effective, captured_gen)
    }

    /// Construct a [`SubagentStartSpec`] seeded with this tool's live `session_taint`
    /// and `captured_taint_generation` (`P0 #3a`).
    pub fn build_start_spec(&self, task: impl Into<String>) -> SubagentStartSpec {
        let child_depth = self.depth.saturating_add(1);
        let (effective_taint, captured_gen) = self.snapshot_taint_and_generation();
        let mut spec = SubagentStartSpec::new(task, self.config.clone())
            .with_depth(child_depth, self.max_depth)
            .with_workspace_root(self.effective_workspace_root())
            .with_captured_taint_generation(captured_gen)
            .with_session_taint(effective_taint)
            .with_parent_taint_sink(Arc::clone(&self.session_taint));
        if let Some(pid) = self.parent_id {
            spec = spec.with_parent_id(pid);
        }
        spec
    }

    /// Seed an initial `SessionTaintState` snapshot onto this `SubagentTool`.
    pub fn with_session_taint(self, taint: SessionTaintState) -> Self {
        self.merge_child_taint(&taint);
        self
    }

    /// Snapshot the effective `SessionTaintState` (merging live supervisor-recorded
    /// sibling subagent taint and any active task-local subagent taint).
    pub fn session_taint(&self) -> SessionTaintState {
        let mut snap = self
            .session_taint
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        snap.merge(&self.supervisor.recorded_session_taint());
        if let Some(active) = current_inherited_subagent_taint() {
            snap.merge(&active);
        }
        snap
    }

    /// Monotonically merge child taint back into this tool's taint handle and any enclosing subagent scope.
    pub fn merge_child_taint(&self, child: &SessionTaintState) {
        if !child.is_tainted() {
            return;
        }
        self.session_taint
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .merge(child);
        record_current_subagent_taint(child);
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
    let total_tokens = if s.token_accounting_complete {
        Value::from(s.total_tokens)
    } else {
        Value::Null
    };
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
        "total_tokens": total_tokens,
        "measured_total_tokens": s.total_tokens,
        "token_accounting_complete": s.token_accounting_complete,
        "estimated_or_partial_tokens": s.estimated_or_partial_tokens,
        "mutating_tool_calls": s.mutating_tool_calls,
        "final_output": s.final_output,
        "caveat": s.caveat,
        "error": s.error,
        "tier": s.tier.map(|t| t.as_str()),
        "tainted": s.session_taint.is_tainted(),
        "session_taint": s.session_taint,
    })
}

fn outcome_to_json(o: &SubagentOutcome) -> Value {
    let total_tokens = if o.token_accounting_complete {
        Value::from(o.total_tokens)
    } else {
        Value::Null
    };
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
        "total_tokens": total_tokens,
        "measured_total_tokens": o.total_tokens,
        "token_accounting_complete": o.token_accounting_complete,
        "estimated_or_partial_tokens": o.estimated_or_partial_tokens,
        "mutating_tool_calls": o.mutating_tool_calls,
        "final_output": o.final_output,
        "caveat": o.caveat,
        "error": o.error,
        "tier": o.tier.map(|t| t.as_str()),
        "tainted": o.session_taint.is_tainted(),
        "session_taint": o.session_taint,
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
                },
                "tier": {
                    "type": "string",
                    "enum": ["reflex", "fast", "deep"],
                    "description": "Optional 3-tier neural cascade target for action=\"spawn\": \"reflex\" (co-resident FunctionGemma 270M / lightweight reflex server), \"fast\" (fast worker model), or \"deep\" (full reasoning model)."
                },
                "model_profile": {
                    "type": "string",
                    "description": "Optional named model profile from [models.<name>] in selfware.toml for action=\"spawn\"."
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
                let tier = match args.get("tier") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw)) if raw.trim().is_empty() => None,
                    Some(Value::String(raw)) => Some(CascadeTier::from_str_opt(raw).ok_or_else(
                        || {
                            anyhow::anyhow!(
                                "Invalid subagent 'tier' value '{}': expected 'reflex', 'fast', or 'deep'",
                                raw.trim()
                            )
                        },
                    )?),
                    Some(_) => {
                        anyhow::bail!("'tier' must be a string ('reflex', 'fast', or 'deep')")
                    }
                };
                let model_profile = match args.get("model_profile") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw)) => {
                        let trimmed = raw.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    }
                    Some(_) => anyhow::bail!("'model_profile' must be a string"),
                };
                let (effective_taint, captured_gen) = self.snapshot_taint_and_generation();
                let mut spec = SubagentStartSpec::new(task, self.config.clone())
                    .with_depth(child_depth, self.max_depth)
                    .with_read_only(read_only)
                    .with_workspace_root(effective_root)
                    .with_tier_opt(tier)
                    .with_captured_taint_generation(captured_gen)
                    .with_session_taint(effective_taint)
                    .with_parent_taint_sink(Arc::clone(&self.session_taint));
                if let Some(mp) = model_profile {
                    spec = spec.with_model_profile(mp);
                }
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
                    self.merge_child_taint(&outcome.session_taint);
                    Ok(outcome_to_json(&outcome))
                } else {
                    Ok(json!({
                        "id": id.to_string(),
                        "run_id": id.0,
                        "role": role,
                        "tier": tier.map(|t| t.as_str()),
                        "status": "Running",
                        "depth": child_depth,
                    }))
                }
            }
            "list" => {
                let snapshots = self.supervisor.list_detailed().await;
                for snap in &snapshots {
                    self.merge_child_taint(&snap.session_taint);
                }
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
                self.merge_child_taint(&snap.session_taint);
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
                self.merge_child_taint(&snap.session_taint);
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
                    "tainted": snap.session_taint.is_tainted(),
                    "session_taint": snap.session_taint,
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
                let caller_taint = self.session_taint();
                if caller_taint.is_tainted() {
                    self.supervisor.merge_taint_into_run(&id, &caller_taint);
                }
                let outcome = self.supervisor.steer(&id, message).await?;
                if let SteerOutcome::SpawnedFollowUp { follow_up_id, .. } = &outcome {
                    if caller_taint.is_tainted() {
                        self.supervisor
                            .merge_taint_into_run(follow_up_id, &caller_taint);
                    }
                }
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
                        for outcome in &outcomes {
                            self.merge_child_taint(&outcome.session_taint);
                        }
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
                        self.merge_child_taint(&outcome.session_taint);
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
mod tier_and_taint_schema_tests {
    use super::*;
    use crate::safety::taint_airlock::TaintKind;

    #[tokio::test]
    async fn subagent_tool_exposes_tier_schema_rejects_bad_tier_and_merges_taint() {
        let parent_taint = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        parent_taint.write().unwrap().mark(
            TaintKind::UntrustedExternalIngested,
            "browser_fetch(https://example.com)",
        );

        let tool = SubagentTool::default().with_session_taint_handle(Arc::clone(&parent_taint));
        let schema = tool.schema();
        assert_eq!(
            schema["properties"]["tier"]["enum"],
            json!(["reflex", "fast", "deep"])
        );
        assert!(schema["properties"]["model_profile"].is_object());
        assert!(tool.session_taint().untrusted_external_ingested);

        let bad_tier = tool
            .execute(json!({"action": "spawn", "task": "check", "tier": "turbo"}))
            .await
            .unwrap_err();
        assert!(bad_tier.to_string().contains("tier"));

        let mut child_taint = SessionTaintState::default();
        child_taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/tmp/outside.md)",
        );
        tool.merge_child_taint(&child_taint);
        assert!(parent_taint
            .read()
            .unwrap()
            .has_combined_external_and_personal_taint());
    }

    #[test]
    fn incomplete_token_accounting_serializes_null_total_tokens_and_preserves_measured_and_estimated(
    ) {
        let incomplete_outcome = SubagentOutcome {
            id: RunId(7),
            role: Some("reviewer".to_string()),
            status: crate::supervision::RunStatus::Completed,
            depth: 1,
            elapsed: Duration::from_millis(150),
            tool_calls: 2,
            prompt_tokens: 11,
            completion_tokens: 7,
            total_tokens: 18,
            token_accounting_complete: false,
            estimated_or_partial_tokens: 35,
            mutating_tool_calls: 0,
            final_output: Some("done".to_string()),
            caveat: None,
            error: None,
            tier: None,
            session_taint: SessionTaintState::default(),
        };
        let json = outcome_to_json(&incomplete_outcome);
        assert_eq!(json["token_accounting_complete"], json!(false));
        assert_eq!(json["estimated_or_partial_tokens"], json!(35));
        assert_eq!(json["measured_total_tokens"], json!(18));
        assert!(
            json["total_tokens"].is_null(),
            "incomplete accounting must not publish a non-null total_tokens: {json}"
        );

        let complete_outcome = SubagentOutcome {
            token_accounting_complete: true,
            estimated_or_partial_tokens: 0,
            ..incomplete_outcome
        };
        let complete_json = outcome_to_json(&complete_outcome);
        assert_eq!(complete_json["token_accounting_complete"], json!(true));
        assert_eq!(complete_json["estimated_or_partial_tokens"], json!(0));
        assert_eq!(complete_json["measured_total_tokens"], json!(18));
        assert_eq!(complete_json["total_tokens"], json!(18));
    }

    #[tokio::test]
    async fn caveated_outcome_withholds_succeeded_and_wait_all_succeeded() {
        let caveated_outcome = SubagentOutcome {
            id: RunId(9),
            role: Some("coder".to_string()),
            status: crate::supervision::RunStatus::CompletedWithCaveat,
            depth: 1,
            elapsed: Duration::from_millis(80),
            tool_calls: 1,
            prompt_tokens: 12,
            completion_tokens: 8,
            total_tokens: 25,
            token_accounting_complete: true,
            estimated_or_partial_tokens: 0,
            mutating_tool_calls: 1,
            final_output: Some("wrote patch".to_string()),
            caveat: Some("edits landed, but verification NOT PERFORMED".to_string()),
            error: None,
            tier: None,
            session_taint: SessionTaintState::default(),
        };
        let json = outcome_to_json(&caveated_outcome);
        assert_eq!(json["status"], json!("CompletedWithCaveat"));
        assert_eq!(json["succeeded"], json!(false));
        assert_eq!(
            json["caveat"],
            json!("edits landed, but verification NOT PERFORMED")
        );
        assert_eq!(json["total_tokens"], json!(25));

        let sup = Arc::new(RunSupervisor::new());
        let clean_id = sup.spawn("clean".to_string(), async { Ok(()) }).await;
        let hold = Arc::new(tokio::sync::Notify::new());
        let hold_c = Arc::clone(&hold);
        let caveated_id = sup
            .spawn("caveated".to_string(), async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;
        assert!(
            sup.emit_event(
                &caveated_id,
                crate::agent::tui_events::AgentEvent::CompletedWithCaveat {
                    message: "partial finish".to_string(),
                    caveat: "edits landed, but verification NOT PERFORMED".to_string(),
                },
            )
            .await
        );
        hold.notify_one();

        let tool = SubagentTool::with_runtime(
            Arc::clone(&sup),
            crate::config::Config::default(),
            0,
            2,
            WorkspaceRoot::follow_process_cwd(),
            None,
        );
        let single = tool
            .execute(json!({"action": "wait", "id": caveated_id.0, "timeout_secs": 5}))
            .await
            .unwrap();
        assert_eq!(single["status"], json!("CompletedWithCaveat"));
        assert_eq!(single["succeeded"], json!(false));
        assert_eq!(
            single["caveat"],
            json!("edits landed, but verification NOT PERFORMED")
        );

        let waited_all = tool
            .execute(json!({"action": "wait", "id": "all", "timeout_secs": 5}))
            .await
            .unwrap();
        assert_eq!(waited_all["count"], json!(2));
        assert_eq!(
            waited_all["all_succeeded"],
            json!(false),
            "wait(all) must withhold all_succeeded when any run is CompletedWithCaveat: {waited_all}"
        );
        let _ = clean_id;
    }

    #[tokio::test]
    async fn sibling_in_flight_taint_and_registry_rebind_prevent_taint_laundering() {
        use crate::safety::taint_airlock::TaintKind;

        let sup = Arc::new(RunSupervisor::new());
        let hold = Arc::new(tokio::sync::Notify::new());
        let hold_c = Arc::clone(&hold);
        let child_a = sup
            .spawn("in-flight-child-a".to_string(), async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;

        let mut registry = crate::tools::ToolRegistry::new();
        let seeded_taint = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        registry.configure_subagent_tool_with_taint(
            Arc::clone(&sup),
            Config::default(),
            0,
            2,
            None,
            Some(Arc::clone(&seeded_taint)),
        );

        // Child A ingests external taint while still running (`wait: false`).
        let mut live_child_taint = SessionTaintState::default();
        live_child_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://child-a.example)",
        );
        assert!(sup.record_run_taint(&child_a, &live_child_taint).await);

        let tool_before_rebind = SubagentTool::with_runtime(
            Arc::clone(&sup),
            Config::default(),
            0,
            2,
            WorkspaceRoot::follow_process_cwd(),
            None,
        )
        .with_session_taint_handle(Arc::clone(&seeded_taint));
        assert!(
            tool_before_rebind
                .session_taint()
                .untrusted_external_ingested,
            "spawning Child B while Child A is still running must inherit Child A's live taint"
        );

        // Also seed personal taint on the shared handle, then call `configure_subagent_tool`
        // (with `None`) to simulate a runtime rebind: neither taint axis may be laundered away.
        seeded_taint.write().unwrap().mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/tmp/outside.txt)",
        );
        registry.configure_subagent_tool(Arc::clone(&sup), Config::default(), 0, 2, None);

        let retained_handle = registry
            .subagent_taint_handle_for(&sup)
            .expect("configure_subagent_tool must preserve shared taint handle on same supervisor");
        let tool_after_rebind = SubagentTool::with_runtime(
            Arc::clone(&sup),
            Config::default(),
            0,
            2,
            WorkspaceRoot::follow_process_cwd(),
            None,
        )
        .with_session_taint_handle(retained_handle);
        assert!(
            tool_after_rebind
                .session_taint()
                .has_combined_external_and_personal_taint(),
            "rebind must preserve both parent taint handle and live sibling supervisor taint"
        );

        hold.notify_one();
        let _ = sup
            .wait_result(&child_a, Some(Duration::from_secs(2)))
            .await;
    }

    #[tokio::test]
    async fn subagent_tool_spec_captured_before_taint_clear_is_rejected_without_resurrecting_taint()
    {
        use crate::supervision::run_supervisor::StaleSubagentTaintGenerationError;

        let sup = Arc::new(RunSupervisor::new());
        let parent_taint = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        parent_taint.write().unwrap().mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/private.key)",
        );

        let tool = SubagentTool::with_runtime(
            Arc::clone(&sup),
            Config::default(),
            0,
            2,
            WorkspaceRoot::follow_process_cwd(),
            None,
        )
        .with_session_taint_handle(Arc::clone(&parent_taint));

        // 1. Build a `SubagentStartSpec` via `SubagentTool` at generation `g = 0` while tainted.
        let pending_spec = tool.build_start_spec("inspect workspace");
        assert_eq!(pending_spec.captured_taint_generation, 0);
        assert!(pending_spec.session_taint.is_tainted());

        // 2. Foreground interactive `/taint clear` runs (`g = 0 -> g + 1 = 1`).
        sup.declassify_session_taint_by_interactive_user();
        assert_eq!(sup.declassification_generation(), 1);
        assert!(!parent_taint.read().unwrap().is_tainted());
        assert_eq!(
            parent_taint.read().unwrap().declassification_generation(),
            1
        );
        assert!(!tool.session_taint().is_tainted());

        // 3. Spawning the pre-clear `pending_spec` MUST fail closed before telemetry or cell registration.
        let err = sup.start_subagent(pending_spec).await.expect_err(
            "stale SubagentTool spec from generation 0 must be rejected at generation 1",
        );
        let stale_err = err
            .downcast_ref::<StaleSubagentTaintGenerationError>()
            .expect("must return typed StaleSubagentTaintGenerationError");
        assert_eq!(stale_err.captured_generation, 0);
        assert_eq!(stale_err.current_generation, 1);
        assert!(stale_err.carries_taint);
        assert!(sup.list().await.is_empty());
        assert_eq!(sup.active_running_count(), 0);
        assert!(!parent_taint.read().unwrap().is_tainted());
        assert!(!sup.recorded_session_taint().is_tainted());

        // 4. A fresh post-clear spec built from `tool` now captures generation `1` and validates cleanly.
        let post_clear_spec = tool.build_start_spec("clean post-clear task");
        assert_eq!(post_clear_spec.captured_taint_generation, 1);
        assert!(!post_clear_spec.session_taint.is_tainted());
        assert_eq!(
            sup.validate_subagent_spec_taint_generation(&post_clear_spec),
            Ok(1)
        );
    }

    #[tokio::test]
    async fn subagent_tool_propagates_taint_across_steer_send_status_list_and_logs() {
        let sup = Arc::new(RunSupervisor::new());
        let hold = Arc::new(tokio::sync::Notify::new());
        let hold_c = Arc::clone(&hold);
        let child_id = sup
            .spawn_controlled("steerable-child".to_string(), move |_gate| async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;

        let parent_taint = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        parent_taint.write().unwrap().mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://parent-steerer.example)",
        );
        let steerer_tool = SubagentTool::with_runtime(
            Arc::clone(&sup),
            Config::default(),
            0,
            2,
            WorkspaceRoot::follow_process_cwd(),
            None,
        )
        .with_session_taint_handle(Arc::clone(&parent_taint));

        // 1. `steer` / `send` from a tainted parent propagates taint into the target run AND supervisor latch.
        let steered = steerer_tool
            .execute(json!({
                "action": "steer",
                "id": child_id.0,
                "message": "incorporate external context"
            }))
            .await
            .unwrap();
        assert_eq!(steered["mode"], json!("queued"));
        assert!(
            sup.run_session_taint(&child_id)
                .await
                .unwrap()
                .untrusted_external_ingested,
            "steering a live subagent from a tainted parent must taint the target subagent"
        );

        // Now mark personal outside-workspace taint on the child and verify `status`, `list`, and `logs`
        // each merge child taint into a clean reader's parent taint handle!
        let mut child_personal = SessionTaintState::default();
        child_personal.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/bob/private.env)",
        );
        assert!(sup.merge_taint_into_run(&child_id, &child_personal));

        for observe_args in [
            json!({"action": "status", "id": child_id.0}),
            json!({"action": "list"}),
            json!({"action": "logs", "id": child_id.0, "tail": 10}),
        ] {
            let clean_handle = Arc::new(SyncRwLock::new(SessionTaintState::default()));
            let observer = SubagentTool::with_runtime(
                Arc::clone(&sup),
                Config::default(),
                0,
                2,
                WorkspaceRoot::follow_process_cwd(),
                None,
            )
            .with_session_taint_handle(Arc::clone(&clean_handle));
            // `with_runtime` seeded supervisor taint only onto its internal temporary handle before
            // `with_session_taint_handle` replaced it with `clean_handle`; verify `clean_handle`
            // itself is clean BEFORE executing `status`/`list`/`logs`, and tainted AFTER!
            assert!(!clean_handle.read().unwrap().is_tainted());
            observer.execute(observe_args.clone()).await.unwrap();
            assert!(
                clean_handle
                    .read()
                    .unwrap()
                    .has_combined_external_and_personal_taint(),
                "{observe_args} must merge tainted child output/logs into parent taint handle"
            );
        }

        hold.notify_one();
        sup.wait_result(&child_id, Some(Duration::from_secs(2)))
            .await
            .unwrap();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/subagent/subagent_test.rs"]
mod tests;
