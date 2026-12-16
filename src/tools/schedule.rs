//! ToolRegistry wrappers for cronjobs & scheduled functions (`schedule_list`,
//! `schedule_check`, `schedule_set`, `schedule_remove`, `schedule_run_due`).

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};

use crate::config::SafetyConfig;
use crate::safety::{RiskLevel, ToolMetadata};
use crate::schedule::{
    check_schedule, list_schedules, remove_schedule, run_due_schedules, upsert_schedule,
    ScheduleAddRequest, ScheduleCheckRequest, ScheduleContext,
};
use crate::tools::{workspace_root, Tool};

fn resolve_workspace_path(raw: &str, root: &Path) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('~')
        || trimmed.starts_with('$')
        || trimmed.starts_with('*')
        || trimmed == "/"
    {
        return trimmed.to_string();
    }
    let pb = PathBuf::from(trimmed);
    if pb.is_absolute() {
        trimmed.to_string()
    } else {
        root.join(pb).to_string_lossy().into_owned()
    }
}

fn build_context(
    args: &Value,
    root: PathBuf,
    safety_config: Option<&SafetyConfig>,
) -> ScheduleContext {
    let mut ctx = ScheduleContext::for_cwd(root.clone());
    if let Some(sp) = args
        .get("store_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ctx.store_path = Some(PathBuf::from(resolve_workspace_path(sp, &root)));
    }
    if let Some(cfg) = safety_config {
        if !cfg.allowed_paths.is_empty() {
            ctx.allowed_paths_override = Some(cfg.allowed_paths.clone());
        }
    }
    ctx
}

/// Read-only tool listing scheduled jobs from `~/.selfware/schedules.json` (or `store_path`).
#[derive(Default)]
pub struct ScheduleListTool {
    safety_config: Option<SafetyConfig>,
}

impl ScheduleListTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for ScheduleListTool {
    fn name(&self) -> &str {
        "schedule_list"
    }

    fn description(&self) -> &str {
        "List scheduled cron jobs from ~/.selfware/schedules.json (or store_path) without creating a missing file."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "store_path": {
                    "type": "string",
                    "description": "Optional path to schedules.json store (defaults to ~/.selfware/schedules.json)."
                }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let root = workspace_root::current().path();
        let ctx = build_context(&args, root, self.safety_config.as_ref());
        let report = list_schedules(&ctx);
        Ok(serde_json::to_value(report)?)
    }
}

/// Read-only tool validating a 5-field cron expression, workdir, command/task,
/// upcoming run times, and duplicate/overlap conflicts.
#[derive(Default)]
pub struct ScheduleCheckTool {
    safety_config: Option<SafetyConfig>,
}

impl ScheduleCheckTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for ScheduleCheckTool {
    fn name(&self) -> &str {
        "schedule_check"
    }

    fn description(&self) -> &str {
        "Validate a 5-field cron expression (or existing job ID), workdir, command/task guardrails, next run timestamps, and duplicate/overlap conflicts."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "cron_expr": {
                    "type": "string",
                    "description": "5-field cron expression or macro (@hourly, @daily, @weekly, @monthly, @yearly)."
                },
                "command": {
                    "type": "string",
                    "description": "Optional shell command to validate against safety guardrails."
                },
                "task": {
                    "type": "string",
                    "description": "Optional agent task prompt to validate (mutually exclusive with command)."
                },
                "workdir": {
                    "type": "string",
                    "description": "Optional working directory to validate against allowed workspace paths."
                },
                "store_path": {
                    "type": "string",
                    "description": "Optional path to schedules.json store for duplicate/overlap detection."
                }
            },
            "required": ["cron_expr"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::read_only()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let cron_expr = args
            .get("cron_expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if cron_expr.is_empty() {
            bail!("Missing required non-empty `cron_expr` for `schedule_check`.");
        }
        let root = workspace_root::current().path();
        let ctx = build_context(&args, root.clone(), self.safety_config.as_ref());
        let req = ScheduleCheckRequest {
            id_or_expr: Some(cron_expr.to_string()),
            expr: None,
            command: args
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_string),
            task: args.get("task").and_then(Value::as_str).map(str::to_string),
            workdir: args
                .get("workdir")
                .and_then(Value::as_str)
                .map(|w| resolve_workspace_path(w, &root)),
            name: None,
        };
        let report = check_schedule(&ctx, &req);
        Ok(serde_json::to_value(report)?)
    }
}

/// Guarded tool adding or updating a scheduled job by `name`.
#[derive(Default)]
pub struct ScheduleSetTool {
    safety_config: Option<SafetyConfig>,
}

impl ScheduleSetTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for ScheduleSetTool {
    fn name(&self) -> &str {
        "schedule_set"
    }

    fn description(&self) -> &str {
        "Create or update a scheduled command or task job in ~/.selfware/schedules.json after enforcing cron, workdir, duplicate/overlap, and command safety guardrails."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Unique job name (also used to derive a deterministic slug ID)."
                },
                "cron_expr": {
                    "type": "string",
                    "description": "5-field cron expression or macro (@hourly, @daily, @weekly, @monthly, @yearly)."
                },
                "command": {
                    "type": "string",
                    "description": "Bounded shell command to execute when due (mutually exclusive with task)."
                },
                "task": {
                    "type": "string",
                    "description": "Agent task prompt to record when due (mutually exclusive with command)."
                },
                "workdir": {
                    "type": "string",
                    "description": "Working directory for the job (defaults to workspace root)."
                },
                "enabled": {
                    "type": "boolean",
                    "description": "Whether the scheduled job is enabled (default: true)."
                },
                "store_path": {
                    "type": "string",
                    "description": "Optional path to schedules.json store."
                }
            },
            "required": ["name", "cron_expr"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, false, RiskLevel::High, false, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let name = args
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            bail!("Missing required non-empty `name` for `schedule_set`.");
        }
        let cron_expr = args
            .get("cron_expr")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if cron_expr.is_empty() {
            bail!("Missing required non-empty `cron_expr` for `schedule_set`.");
        }
        let root = workspace_root::current().path();
        let ctx = build_context(&args, root.clone(), self.safety_config.as_ref());
        let req = ScheduleAddRequest {
            name: name.to_string(),
            cron: cron_expr.to_string(),
            command: args
                .get("command")
                .and_then(Value::as_str)
                .map(str::to_string),
            task: args.get("task").and_then(Value::as_str).map(str::to_string),
            workdir: args
                .get("workdir")
                .and_then(Value::as_str)
                .map(|w| resolve_workspace_path(w, &root)),
            enabled: args.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        };
        let report = upsert_schedule(&ctx, &req);
        Ok(serde_json::to_value(report)?)
    }
}

/// Destructive external-state tool removing a scheduled job by `id` or unique `name`.
#[derive(Default)]
pub struct ScheduleRemoveTool {
    safety_config: Option<SafetyConfig>,
}

impl ScheduleRemoveTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for ScheduleRemoveTool {
    fn name(&self) -> &str {
        "schedule_remove"
    }

    fn description(&self) -> &str {
        "Remove a scheduled job by ID or unique name from ~/.selfware/schedules.json (or store_path)."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {
                    "type": "string",
                    "description": "Job ID or unique job name to remove."
                },
                "store_path": {
                    "type": "string",
                    "description": "Optional path to schedules.json store."
                }
            },
            "required": ["id"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, true, RiskLevel::High, false, false)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if id.is_empty() {
            bail!("Missing required non-empty `id` for `schedule_remove`.");
        }
        let root = workspace_root::current().path();
        let ctx = build_context(&args, root, self.safety_config.as_ref());
        let report = remove_schedule(&ctx, id);
        Ok(serde_json::to_value(report)?)
    }
}

/// Killswitch-gated runner tool evaluating due jobs (`dry_run: true` to preview).
#[derive(Default)]
pub struct ScheduleRunDueTool {
    safety_config: Option<SafetyConfig>,
}

impl ScheduleRunDueTool {
    pub fn new() -> Self {
        Self {
            safety_config: None,
        }
    }

    pub fn with_safety_config(cfg: SafetyConfig) -> Self {
        Self {
            safety_config: Some(cfg),
        }
    }
}

#[async_trait]
impl Tool for ScheduleRunDueTool {
    fn name(&self) -> &str {
        "schedule_run_due"
    }

    fn description(&self) -> &str {
        "Evaluate and execute due scheduled jobs (or preview with dry_run: true), gated on the killswitch and workdir/command guardrails."
    }

    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "dry_run": {
                    "type": "boolean",
                    "description": "When true, report due jobs without executing commands or mutating the store."
                },
                "now": {
                    "type": "string",
                    "description": "Optional RFC3339 UTC timestamp to evaluate against (defaults to current UTC time)."
                },
                "store_path": {
                    "type": "string",
                    "description": "Optional path to schedules.json store."
                }
            },
            "required": []
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::custom(false, false, RiskLevel::High, false, true)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let root = workspace_root::current().path();
        let ctx = build_context(&args, root, self.safety_config.as_ref());
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let now = args
            .get("now")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let report = run_due_schedules(&ctx, dry_run, now).await;
        Ok(serde_json::to_value(report)?)
    }
}
