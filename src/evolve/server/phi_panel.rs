//! Phi Meta-Agent Fleet, Pending Approvals, Time/Project Tracker & Policy Web Panel API (`/api/phi/*`).
//!
//! Enforces:
//! - Session authentication (`x-selfware-session`) on every `GET` and `POST` route.
//! - Loopback `Origin`/`Referer` guard on every `POST` mutation route.
//! - Backward-compatible `GET /api/phi/policy` emitting all legacy `PhiPolicy` top-level
//!   fields alongside `project_policy: PhiProjectPolicy`.
//! - Honest 4-state progress (`Verified`, `Caveated`, `InFlight`, `Blocked`), measured time
//!   ledgers, and `"unmeasured"` ETA until `verified_count >= 1` (`AGENTS.md` Rules 3 & 4).
//! - Atomic `O_NOFOLLOW` persistence for `.selfware/phi_projects.json` and `[phi.policy]`.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use axum::{
    extract::{Path as AxumPath, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    bad_request, conflict, internal_error, not_found, require_loopback_origin, require_session,
    unprocessable, ApiResult, EvolveServer,
};
use crate::cli::subagent_cmd::parse_run_id_str;
use crate::phi::policy::{PhiPolicy, PhiPolicyMode};
use crate::phi::project_policy::{
    CaveatRunNotice, PhiFocusMode, PhiInterruptTrigger, PhiPolicyEnforcer, PhiProjectPolicy,
    PolicyDirective, TickContext,
};
use crate::phi::project_tracker::{
    LinkedRun, ProjectStoreError, ProjectTracker, TaskPriority, TaskProgressState, TrackedTask,
};
use crate::safety::functiongemma_guardrail::{
    is_disallowed_allowlist_target, overlaps_default_denied_path,
};
use crate::safety::jit_access::{validate_allowed_dir_candidate, PendingApprovalDecision};
use crate::safety::path_validator::{
    open_nofollow_and_resolve, path_has_forbidden_private_discovery_component,
};
use crate::safety::redact::redact_secrets;
use crate::supervision::run_supervisor::{CascadeTier, RunId, RunStatus, SubagentStartSpec};
use crate::token_count::estimate_content_tokens;
use crate::tools::workspace_root::WorkspaceRoot;

const MAX_CONFIG_TOML_BYTES: u64 = 4 * 1024 * 1024;

fn project_store_error_to_api(err: ProjectStoreError) -> (StatusCode, Json<Value>) {
    match err {
        ProjectStoreError::Safety { code, message } => (
            StatusCode::FORBIDDEN,
            Json(json!({
                "ok": false,
                "error": code,
                "detail": message,
            })),
        ),
        ProjectStoreError::Invalid { message } => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "ok": false,
                "error": "project_store_persistence_failed",
                "detail": message,
            })),
        ),
    }
}

/// Execute a serialized read-modify-persist-commit update against `ProjectTracker`
/// under `ProjectTracker::with_exclusive_store_lock` (process mutex + Unix `flock(LOCK_EX)`
/// on `.selfware/phi/projects.lock`).
///
/// Persists `<project_root>/.selfware/phi_projects.json` BEFORE committing to
/// `server.project_tracker`, and propagates any `ProjectStoreError` directly as
/// `403 FORBIDDEN` (`Safety`) or `500 INTERNAL_SERVER_ERROR` (`Invalid`).
fn mutate_project_tracker_exclusively<T, F>(
    server: &EvolveServer,
    mutate: F,
) -> ApiResult<(ProjectTracker, T)>
where
    F: FnOnce(&mut ProjectTracker) -> ApiResult<(T, bool)>,
{
    let ws_root = server.project_root.as_ref();
    let mut api_err: Option<(StatusCode, Json<Value>)> = None;

    let lock_res = ProjectTracker::with_exclusive_store_lock(ws_root, || {
        let store_path = ProjectTracker::default_store_path(ws_root);
        let mut working = match std::fs::symlink_metadata(&store_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => server
                .project_tracker
                .read()
                .map_err(|_| ProjectStoreError::invalid("project tracker lock poisoned"))?
                .clone(),
            _ => ProjectTracker::load_for_workspace(ws_root)?,
        };

        let (out, should_persist) = match mutate(&mut working) {
            Ok(pair) => pair,
            Err(err) => {
                api_err = Some(err);
                return Err(ProjectStoreError::invalid("__aborted_by_api_err__"));
            }
        };

        if should_persist {
            working.save_for_workspace(ws_root)?;
            let mut guard = server
                .project_tracker
                .write()
                .map_err(|_| ProjectStoreError::invalid("project tracker lock poisoned"))?;
            *guard = working.clone();
        }
        Ok((working, out))
    });

    if let Some(err) = api_err {
        return Err(err);
    }
    lock_res.map_err(project_store_error_to_api)
}

fn process_phi_policy_async_lock(project_root: &Path) -> Arc<tokio::sync::Mutex<()>> {
    static POLICY_ASYNC_LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let registry = POLICY_ASYNC_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let key = std::fs::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

fn process_phi_policy_file_lock(target: &Path) -> Arc<StdMutex<()>> {
    static POLICY_FILE_LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<StdMutex<()>>>>> =
        OnceLock::new();
    let registry = POLICY_FILE_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let key = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(
        map.entry(key)
            .or_insert_with(|| Arc::new(StdMutex::new(()))),
    )
}

pub(super) fn routes() -> Router<Arc<EvolveServer>> {
    Router::new()
        .route("/api/phi/agents", get(phi_agents_list_handler))
        .route("/api/phi/agents/spawn", post(phi_agents_spawn_handler))
        .route("/api/phi/agents/:id/steer", post(phi_agents_steer_handler))
        .route(
            "/api/phi/agents/:id/control",
            post(phi_agents_control_handler),
        )
        .route("/api/phi/approvals", get(phi_approvals_list_handler))
        .route(
            "/api/phi/approvals/:id",
            post(phi_approvals_resolve_handler),
        )
        .route(
            "/api/phi/projects",
            get(phi_projects_get_handler).post(phi_projects_post_handler),
        )
        .route(
            "/api/phi/projects/tasks/:id",
            post(phi_projects_task_update_handler),
        )
        .route(
            "/api/phi/policy",
            get(phi_policy_get_handler).post(phi_policy_post_handler),
        )
}

/// True strictly when a supervised run's token accounting is complete:
/// `snap.token_accounting_complete` holds, zero partial/estimated tokens were
/// recorded, and whenever any tokens were observed (`prompt`, `completion`, or
/// `total`), `total_tokens > 0` and `total_tokens >= prompt_tokens + completion_tokens`
/// (`AGENTS.md` Rules 3 & 4 — never fabricating a complete total from `prompt + completion`).
pub(crate) fn snapshot_token_accounting_complete(
    snap: &crate::supervision::run_supervisor::SubagentSnapshot,
) -> bool {
    if !snap.token_accounting_complete || snap.estimated_or_partial_tokens > 0 {
        return false;
    }
    let has_any_tokens =
        snap.prompt_tokens > 0 || snap.completion_tokens > 0 || snap.total_tokens > 0;
    if has_any_tokens {
        let component_sum = snap.prompt_tokens.saturating_add(snap.completion_tokens);
        if snap.total_tokens == 0 || snap.total_tokens < component_sum {
            return false;
        }
    }
    true
}

/// Classify one supervised subagent row's signal state (`"degraded"`, `"warning"`,
/// or `"observed_signals"`), inspecting the full buffered log slice as well.
pub(crate) fn classify_subagent_row_signal_state_with_logs(
    snap: &crate::supervision::run_supervisor::SubagentSnapshot,
    logs: &[crate::supervision::run_supervisor::SubagentLogEntry],
) -> &'static str {
    let has_degraded_log = logs.iter().any(|entry| {
        entry.kind.trim().eq_ignore_ascii_case("degraded")
            || entry
                .message
                .to_ascii_lowercase()
                .contains("token accounting incomplete")
    });
    if !snapshot_token_accounting_complete(snap) || has_degraded_log {
        return "degraded";
    }
    let has_warning_log = logs.iter().any(|entry| {
        matches!(
            entry.kind.trim().to_ascii_lowercase().as_str(),
            "warning" | "warn" | "error" | "caveat" | "degraded"
        )
    });
    classify_subagent_row_signal_state(snap, has_warning_log)
}

/// Classify one supervised subagent row's signal state (`"degraded"`, `"warning"`,
/// or `"observed_signals"`).
pub(crate) fn classify_subagent_row_signal_state(
    snap: &crate::supervision::run_supervisor::SubagentSnapshot,
    has_warning_log: bool,
) -> &'static str {
    if !snapshot_token_accounting_complete(snap) {
        "degraded"
    } else if matches!(
        snap.status,
        RunStatus::CompletedWithCaveat | RunStatus::Failed | RunStatus::Aborted
    ) || snap.caveat.as_ref().is_some_and(|c| !c.trim().is_empty())
        || snap.error.as_ref().is_some_and(|e| !e.trim().is_empty())
        || snap.session_taint.is_tainted()
        || has_warning_log
    {
        "warning"
    } else {
        "observed_signals"
    }
}

/// Aggregate fleet-level signal state across supervised subagent snapshots,
/// preserving `"degraded"` > `"warning"` > `"observed_signals"`.
#[allow(dead_code)]
pub(crate) fn summarize_supervisor_fleet_signal_state(
    snapshots: &[crate::supervision::run_supervisor::SubagentSnapshot],
) -> &'static str {
    let mut any_warning = false;
    for snap in snapshots {
        match classify_subagent_row_signal_state(snap, false) {
            "degraded" => return "degraded",
            "warning" => any_warning = true,
            _ => {}
        }
    }
    if any_warning {
        "warning"
    } else {
        "observed_signals"
    }
}

/// Aggregate fleet-level signal state across a live [`crate::supervision::RunSupervisor`],
/// scanning the full buffered log ring (`MAX_SUBAGENT_LOGS`) of every supervised run so
/// warning/degraded log events older than the 8-entry UI tail are never dropped.
pub(crate) async fn summarize_live_supervisor_fleet_signal_state(
    supervisor: &crate::supervision::RunSupervisor,
) -> &'static str {
    let snapshots = supervisor.list_detailed().await;
    let mut any_warning = false;
    for snap in &snapshots {
        let full_logs = supervisor
            .logs(
                &snap.id,
                crate::supervision::run_supervisor::MAX_SUBAGENT_LOGS,
            )
            .await
            .unwrap_or_default();
        match classify_subagent_row_signal_state_with_logs(snap, &full_logs) {
            "degraded" => return "degraded",
            "warning" => any_warning = true,
            _ => {}
        }
    }
    if any_warning {
        "warning"
    } else {
        "observed_signals"
    }
}

async fn phi_agents_list_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;

    let snapshots = server.run_supervisor.list_detailed().await;
    let mut active = 0usize;
    let mut completed = 0usize;
    let mut caveated = 0usize;
    let mut failed = 0usize;
    let mut aborted = 0usize;
    let mut degraded_rows = 0usize;
    let mut warning_rows = 0usize;
    let mut fleet_token_accounting_complete = true;

    let mut rows = Vec::with_capacity(snapshots.len());
    for snap in snapshots {
        match snap.status {
            RunStatus::Running | RunStatus::Paused => active += 1,
            RunStatus::Completed => completed += 1,
            RunStatus::CompletedWithCaveat => caveated += 1,
            RunStatus::Failed => failed += 1,
            RunStatus::Aborted => aborted += 1,
        }
        let full_logs = server
            .run_supervisor
            .logs(
                &snap.id,
                crate::supervision::run_supervisor::MAX_SUBAGENT_LOGS,
            )
            .await
            .unwrap_or_default();
        let row_token_complete = snapshot_token_accounting_complete(&snap);
        if !row_token_complete {
            fleet_token_accounting_complete = false;
        }
        let row_signal_state = classify_subagent_row_signal_state_with_logs(&snap, &full_logs);
        match row_signal_state {
            "degraded" => degraded_rows += 1,
            "warning" => warning_rows += 1,
            _ => {}
        }
        let tail_start = full_logs.len().saturating_sub(8);
        let logs = full_logs[tail_start..]
            .iter()
            .map(|entry| {
                json!({
                    "timestamp_ms": entry.timestamp_ms,
                    "kind": entry.kind,
                    "message": redact_secrets(&entry.message).into_owned(),
                })
            })
            .collect::<Vec<_>>();

        let measured_or_content_tokens = if snap.total_tokens > 0 {
            snap.total_tokens
        } else {
            let text = snap.final_output.as_deref().unwrap_or(&snap.task);
            estimate_content_tokens(text) as u64
        };

        let tier_override = server
            .agent_tier_overrides
            .read()
            .ok()
            .and_then(|map| map.get(&snap.id.to_string()).copied());
        let effective_tier = tier_override.or(snap.tier);

        rows.push(json!({
            "id": snap.id.to_string(),
            "run_id": snap.id.0,
            "role": snap.role.unwrap_or_else(|| "general".to_string()),
            "task": redact_secrets(&snap.task).into_owned(),
            "tier": effective_tier.map(|t| t.as_str().to_string()),
            "status": snap.status.as_str(),
            "signal_state": row_signal_state,
            "caveat": snap.caveat.as_deref().map(|c| redact_secrets(c).into_owned()),
            "error": snap.error.as_deref().map(|e| redact_secrets(e).into_owned()),
            "final_output": snap.final_output.as_deref().map(|o| redact_secrets(o).into_owned()),
            "token_count": measured_or_content_tokens,
            "prompt_tokens": snap.prompt_tokens,
            "completion_tokens": snap.completion_tokens,
            "total_tokens": snap.total_tokens,
            "token_accounting_complete": row_token_complete,
            "tool_calls": snap.tool_calls,
            "mutating_tool_calls": snap.mutating_tool_calls,
            "taint_state": snap.session_taint,
            "elapsed_secs": snap.elapsed.as_secs_f64(),
            "depth": snap.depth,
            "parent_id": snap.parent_id.map(|p| p.to_string()),
            "logs_tail": logs,
        }));
    }

    let policy = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();

    let fleet_signal_state = if degraded_rows > 0 {
        "degraded"
    } else if warning_rows > 0 {
        "warning"
    } else {
        "observed_signals"
    };

    Ok(Json(json!({
        "total": rows.len(),
        "active": active,
        "completed": completed,
        "caveated": caveated,
        "failed": failed,
        "aborted": aborted,
        "warning_rows": warning_rows,
        "degraded_rows": degraded_rows,
        "signal_state": fleet_signal_state,
        "health": fleet_signal_state,
        "token_accounting_complete": fleet_token_accounting_complete,
        "max_parallel_agents": policy.max_parallel_agents,
        "agents": rows,
    })))
}

#[derive(Debug, Deserialize)]
struct SpawnAgentRequest {
    #[serde(default)]
    role: Option<String>,
    goal: String,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    workdir: Option<String>,
    #[serde(default)]
    read_only: Option<bool>,
}

async fn phi_agents_spawn_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<SpawnAgentRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let goal = req.goal.trim();
    if goal.is_empty() {
        return Err(bad_request("goal must not be empty"));
    }

    let priority = match req.priority.as_deref() {
        Some(raw) => TaskPriority::from_str_opt(raw)
            .ok_or_else(|| bad_request(format!("invalid priority `{raw}`")))?,
        None => TaskPriority::Normal,
    };

    let policy = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();

    let non_p0_frozen = server
        .project_tracker
        .read()
        .map_err(|_| internal_error("project tracker lock poisoned"))?
        .non_p0_spawns_frozen;
    if non_p0_frozen && priority != TaskPriority::P0 {
        return Err(unprocessable(json!({
            "error": "non_p0_spawns_frozen",
            "detail": "Non-P0 agent spawns are frozen by PhiProjectPolicy 80% timebox checkpoint",
        })));
    }

    let tier = match req.tier.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => CascadeTier::from_str_opt(raw)
            .ok_or_else(|| bad_request(format!("invalid tier `{raw}`")))?,
        None => policy.tier_for_priority(priority),
    };

    let mut cfg = {
        let engine_state = server.engine_panel_state.lock().await;
        let mut c = crate::config::Config {
            endpoint: engine_state.endpoint.clone(),
            model: engine_state.model.clone(),
            context_length: engine_state.context_length,
            max_tokens: engine_state.max_tokens,
            safety: engine_state.safety.clone(),
            api_key: None,
            ..Default::default()
        };
        c.agent.offline_mode = engine_state.air_gap;
        c.phi.policy = policy.clone();
        c.sync_default_model_profile();
        c
    };

    let ws_root = if let Some(ref raw_wd) = req.workdir {
        let wd_trimmed = raw_wd.trim();
        let safety_snapshot = cfg.safety.clone();
        let canon = validate_allowed_dir_candidate(Path::new(wd_trimmed), &safety_snapshot)
            .map_err(|e| {
                (
                    StatusCode::FORBIDDEN,
                    Json(json!({"error": format!("refused subagent workdir `{wd_trimmed}`: {e}")})),
                )
            })?;
        let allowed_glob = format!("{}/**", canon.display());
        if !cfg.safety.allowed_paths.contains(&allowed_glob) {
            cfg.safety.allowed_paths.push(allowed_glob);
        }
        WorkspaceRoot::fixed(canon)
    } else {
        WorkspaceRoot::fixed(server.project_root.as_ref().clone())
    };

    let role_clean = req
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("coder")
        .to_string();

    let spawn_ws_path = ws_root.path();
    super::device_mesh::DeviceMeshHub::register_active_for_workspace(
        &spawn_ws_path,
        server.device_mesh_hub(),
    );
    super::register_active_approval_broker_for_workspace(&spawn_ws_path, server.approval_broker());

    let mut spec = SubagentStartSpec::new(goal.to_string(), cfg)
        .with_role(role_clean.clone())
        .with_tier(tier)
        .with_workspace_root(ws_root);
    if let Some(ro) = req.read_only {
        spec = spec.with_read_only(ro);
    }

    let run_id = server
        .run_supervisor
        .start_subagent(spec)
        .await
        .map_err(|e| unprocessable(json!({"error": format!("{e:#}")})))?;

    if let Some(ref task_id) = req.task_id {
        let mut linked = LinkedRun::from_run(run_id);
        linked.role = Some(role_clean.clone());
        linked.tier = Some(tier);
        let link_res = mutate_project_tracker_exclusively(&server, |tracker| {
            if tracker.find_task(task_id).is_some() {
                tracker.link_run(task_id, linked).map_err(bad_request)?;
                Ok(((), true))
            } else {
                Ok(((), false))
            }
        });
        if let Err(err) = link_res {
            let _ = server.run_supervisor.abort(&run_id).await;
            return Err(err);
        }
    }

    Ok(Json(json!({
        "ok": true,
        "id": run_id.to_string(),
        "run_id": run_id.0,
        "role": role_clean,
        "tier": tier.as_str(),
        "priority": priority.as_str(),
        "task_id": req.task_id,
        "goal_tokens": estimate_content_tokens(goal),
    })))
}

#[derive(Debug, Deserialize)]
struct SteerAgentRequest {
    instruction: String,
}

async fn phi_agents_steer_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<SteerAgentRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let run_id = parse_run_id_str(&id).map_err(|e| bad_request(e.to_string()))?;
    let instruction = req.instruction.trim();
    if instruction.is_empty() {
        return Err(bad_request("steering instruction must not be empty"));
    }

    let outcome = server
        .run_supervisor
        .steer(&run_id, instruction.to_string())
        .await
        .map_err(|e| not_found(format!("{e}")))?;

    Ok(Json(json!({
        "ok": true,
        "id": run_id.to_string(),
        "outcome": outcome,
    })))
}

#[derive(Debug, Deserialize)]
struct ControlAgentRequest {
    action: String,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
}

async fn dispatch_targeted_verifier(
    server: &EvolveServer,
    policy: &PhiProjectPolicy,
    parent_run_id: Option<RunId>,
    tier: CascadeTier,
    task_id: Option<&str>,
    task_summary: &str,
    caveat_note: &str,
) -> ApiResult<RunId> {
    let cfg = {
        let engine_state = server.engine_panel_state.lock().await;
        let mut c = crate::config::Config {
            endpoint: engine_state.endpoint.clone(),
            model: engine_state.model.clone(),
            context_length: engine_state.context_length,
            max_tokens: engine_state.max_tokens,
            safety: engine_state.safety.clone(),
            api_key: None,
            ..Default::default()
        };
        c.agent.offline_mode = engine_state.air_gap;
        c.phi.policy = policy.clone();
        c.sync_default_model_profile();
        c
    };
    let parent_label = parent_run_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "none".to_string());
    let goal = format!("Verify caveat for {parent_label} (task: {task_summary}): {caveat_note}");
    super::device_mesh::DeviceMeshHub::register_active_for_workspace(
        &server.project_root,
        server.device_mesh_hub(),
    );
    super::register_active_approval_broker_for_workspace(
        &server.project_root,
        server.approval_broker(),
    );
    let mut spec = SubagentStartSpec::new(goal, cfg)
        .with_role("verifier")
        .with_read_only(true)
        .with_tier(tier)
        .with_workspace_root(WorkspaceRoot::fixed(server.project_root.as_ref().clone()));
    if let Some(pid) = parent_run_id {
        spec = spec.with_parent_id(pid);
    }

    let verifier_id = server
        .run_supervisor
        .start_subagent(spec)
        .await
        .map_err(|e| unprocessable(json!({"error": format!("{e:#}")})))?;

    if let Some(tid) = task_id {
        let mut linked = LinkedRun::from_run(verifier_id);
        linked.role = Some("verifier".to_string());
        linked.tier = Some(tier);
        let link_res = mutate_project_tracker_exclusively(server, |tracker| {
            if tracker.find_task(tid).is_some() {
                tracker.link_run(tid, linked).map_err(bad_request)?;
                Ok(((), true))
            } else {
                Ok(((), false))
            }
        });
        if let Err(err) = link_res {
            let _ = server.run_supervisor.abort(&verifier_id).await;
            return Err(err);
        }
    }
    Ok(verifier_id)
}

async fn phi_agents_control_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ControlAgentRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let run_id = parse_run_id_str(&id).map_err(|e| bad_request(e.to_string()))?;
    let action = req.action.trim().to_ascii_lowercase();

    match action.as_str() {
        "pause" => {
            server
                .run_supervisor
                .pause(&run_id)
                .await
                .map_err(|e| bad_request(format!("{e}")))?;
            Ok(Json(json!({
                "ok": true,
                "id": run_id.to_string(),
                "action": "pause",
                "status": "paused",
            })))
        }
        "resume" => {
            server
                .run_supervisor
                .resume(&run_id)
                .await
                .map_err(|e| bad_request(format!("{e}")))?;
            Ok(Json(json!({
                "ok": true,
                "id": run_id.to_string(),
                "action": "resume",
                "status": "running",
            })))
        }
        "abort" | "cancel" => {
            let aborted = server.run_supervisor.abort(&run_id).await;
            if !aborted {
                return Err(not_found(format!("no active or known run `{run_id}`")));
            }
            Ok(Json(json!({
                "ok": true,
                "id": run_id.to_string(),
                "action": "abort",
                "status": "aborted",
            })))
        }
        "reroute_tier" => {
            let snap = server
                .run_supervisor
                .status_detailed(&run_id)
                .await
                .ok_or_else(|| not_found(format!("unknown subagent run `{run_id}`")))?;
            let raw_tier = req
                .tier
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| bad_request("reroute_tier requires `tier` (reflex, fast, or deep)"))?;
            let new_tier = CascadeTier::from_str_opt(raw_tier)
                .ok_or_else(|| bad_request(format!("invalid tier `{raw_tier}`")))?;
            let previous_tier = {
                let mut map = server
                    .agent_tier_overrides
                    .write()
                    .map_err(|_| internal_error("agent tier overrides lock poisoned"))?;
                let prev = map.insert(run_id.to_string(), new_tier).or(snap.tier);
                prev.map(|t| t.as_str().to_string())
            };
            if matches!(snap.status, RunStatus::Running | RunStatus::Paused) {
                let _ = server
                    .run_supervisor
                    .steer(
                        &run_id,
                        format!("[Phi Tier Re-route -> {}]", new_tier.as_str()),
                    )
                    .await;
            }
            Ok(Json(json!({
                "ok": true,
                "id": run_id.to_string(),
                "action": "reroute_tier",
                "previous_tier": previous_tier,
                "tier": new_tier.as_str(),
            })))
        }
        "verify_caveat" => {
            let snap = server
                .run_supervisor
                .status_detailed(&run_id)
                .await
                .ok_or_else(|| not_found(format!("unknown subagent run `{run_id}`")))?;
            if snap.status != RunStatus::CompletedWithCaveat && snap.caveat.is_none() {
                return Err(unprocessable(json!({
                    "error": "not_caveated",
                    "detail": format!("run {run_id} has status `{}` (expected completed_with_caveat)", snap.status.as_str()),
                })));
            }
            let policy = server
                .phi_project_policy
                .read()
                .map_err(|_| internal_error("phi policy lock poisoned"))?
                .clone();
            let tier = match req.tier.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                Some(raw) => CascadeTier::from_str_opt(raw)
                    .ok_or_else(|| bad_request(format!("invalid tier `{raw}`")))?,
                None => policy.verifier_tier_for_caveat(),
            };
            let caveat_note = snap
                .caveat
                .unwrap_or_else(|| "outcome not verified clean".to_string());
            let verifier_id = dispatch_targeted_verifier(
                &server,
                &policy,
                Some(run_id),
                tier,
                req.task_id.as_deref(),
                &snap.task,
                &caveat_note,
            )
            .await?;

            Ok(Json(json!({
                "ok": true,
                "action": "verify_caveat",
                "parent_run_id": run_id.to_string(),
                "verifier_run_id": verifier_id.to_string(),
                "verifier_numeric_id": verifier_id.0,
                "tier": tier.as_str(),
            })))
        }
        other => Err(bad_request(format!(
            "unsupported agent control action `{other}` (expected pause, resume, abort, reroute_tier, or verify_caveat)"
        ))),
    }
}

async fn phi_approvals_list_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    server.approval_broker.set_web_operator_connected(true);
    let pending = server.approval_broker.list_pending();
    Ok(Json(json!({
        "web_operator_connected": true,
        "count": pending.len(),
        "pending": pending,
    })))
}

#[derive(Debug, Deserialize)]
struct ResolveApprovalRequest {
    action: String,
    #[serde(default)]
    persist_allowed_path: bool,
    #[serde(default)]
    trust_config_confirmed: bool,
}

async fn phi_approvals_resolve_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ResolveApprovalRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let decision = PendingApprovalDecision::from_action_str(
        &req.action,
        req.persist_allowed_path,
        req.trust_config_confirmed,
    )
    .ok_or_else(|| {
        bad_request(format!(
            "unknown approval action `{}` (expected allow_once, switch_cwd_session, persist_allowed_path, allow_extra_scope_session, or deny)",
            req.action
        ))
    })?;

    server
        .approval_broker
        .resolve(&id, decision.clone())
        .map_err(not_found)?;

    Ok(Json(json!({
        "ok": true,
        "id": id,
        "decision": decision,
        "remaining_pending": server.approval_broker.len(),
    })))
}

fn tracker_snapshot_json(tracker: &ProjectTracker) -> Value {
    let breakdown = tracker.overall_breakdown();
    json!({
        "schema_version": tracker.schema_version,
        "non_p0_spawns_frozen": tracker.non_p0_spawns_frozen,
        "overall_breakdown": breakdown,
        "projects": tracker.projects,
    })
}

async fn phi_projects_get_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let ws_root = server.project_root.as_ref();
    let store_path = ProjectTracker::default_store_path(ws_root);
    match std::fs::symlink_metadata(&store_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let tracker = server
                .project_tracker
                .read()
                .map_err(|_| internal_error("project tracker lock poisoned"))?;
            Ok(Json(tracker_snapshot_json(&tracker)))
        }
        _ => {
            let loaded = if ProjectTracker::default_lock_path(ws_root).exists() {
                ProjectTracker::with_exclusive_store_lock(ws_root, || {
                    ProjectTracker::load_for_workspace(ws_root)
                })
            } else {
                ProjectTracker::load_for_workspace(ws_root)
            }
            .map_err(project_store_error_to_api)?;
            if let Ok(mut guard) = server.project_tracker.write() {
                *guard = loaded.clone();
            }
            Ok(Json(tracker_snapshot_json(&loaded)))
        }
    }
}

#[derive(Debug, Deserialize)]
struct ProjectPostRequest {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    milestone_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    deadline_utc: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    timebox_mins: Option<u64>,
    #[serde(default)]
    on_battery: Option<bool>,
    #[serde(default)]
    now_ms: Option<u64>,
    #[serde(default)]
    recent_caveated_runs: Vec<CaveatRunNotice>,
}

fn slugify_panel_id(raw: &str, prefix: &str) -> String {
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

async fn phi_projects_post_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(req): Json<ProjectPostRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let policy = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();

    let kind = req
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| {
            if req.milestone_id.is_some() {
                "task".to_string()
            } else if req.project_id.is_some() {
                "milestone".to_string()
            } else {
                "project".to_string()
            }
        });

    let presence_guard = if kind == "tick" {
        Some(server.phi_presence.lock().await)
    } else {
        None
    };
    let mut staged_presence = presence_guard.as_ref().map(|g| (**g).clone());

    let (committed_tracker, (extra_evaluation, spawn_directives, committed_presence)) =
        mutate_project_tracker_exclusively(&server, |tracker| {
            let mut directives_to_spawn: Vec<(String, Option<RunId>, CascadeTier)> = Vec::new();
            let extra_evaluation = match kind.as_str() {
                "project" => {
                    let name = req
                        .name
                        .as_deref()
                        .or(req.title.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| bad_request("project name must not be empty"))?;
                    let id = req
                        .id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| slugify_panel_id(name, "proj"));
                    tracker
                        .create_project(
                            id,
                            name.to_string(),
                            req.description.clone(),
                            Some(server.project_root.as_ref().clone()),
                        )
                        .map_err(conflict)?;
                    None
                }
                "milestone" => {
                    let project_id = req
                        .project_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            bad_request("project_id is required to create a milestone")
                        })?;
                    let title = req
                        .title
                        .as_deref()
                        .or(req.name.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| bad_request("milestone title must not be empty"))?;
                    let ms_id = req
                        .id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| slugify_panel_id(title, "ms"));
                    let deadline = match req
                        .deadline_utc
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(raw) => Some(
                            chrono::DateTime::parse_from_rfc3339(raw)
                                .map_err(|e| {
                                    bad_request(format!("invalid RFC3339 deadline `{raw}`: {e}"))
                                })?
                                .with_timezone(&chrono::Utc),
                        ),
                        None => None,
                    };
                    tracker
                        .add_milestone(project_id, ms_id, title.to_string(), deadline)
                        .map_err(bad_request)?;
                    None
                }
                "task" => {
                    let project_id = req
                        .project_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| bad_request("project_id is required to create a task"))?;
                    let milestone_id = req
                        .milestone_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| bad_request("milestone_id is required to create a task"))?;
                    let title = req
                        .title
                        .as_deref()
                        .or(req.name.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| bad_request("task title must not be empty"))?;
                    let priority = match req.priority.as_deref() {
                        Some(raw) => TaskPriority::from_str_opt(raw)
                            .ok_or_else(|| bad_request(format!("invalid priority `{raw}`")))?,
                        None => TaskPriority::Normal,
                    };
                    let task_id = req
                        .id
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| slugify_panel_id(title, "task"));
                    let tb_mins = req.timebox_mins.unwrap_or(policy.default_task_timebox_mins);
                    let task = TrackedTask::new(task_id, title.to_string(), priority)
                        .with_timebox_secs(tb_mins.saturating_mul(60));
                    tracker
                        .add_task(project_id, milestone_id, task)
                        .map_err(bad_request)?;
                    None
                }
                "tick" => {
                    let mut enforcer = PhiPolicyEnforcer::new(policy.clone());
                    let presence = staged_presence
                        .as_mut()
                        .expect("phi_presence staged for tick");
                    presence.set_busy(false);
                    let now_ms = req.now_ms.unwrap_or_else(|| {
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis() as u64
                    });
                    let eval = enforcer.evaluate_tick(
                        tracker,
                        presence,
                        &TickContext {
                            now_ms,
                            now_utc: chrono::Utc::now(),
                            on_battery: req.on_battery.unwrap_or(false),
                            recent_caveated_runs: req.recent_caveated_runs.clone(),
                            ..Default::default()
                        },
                    );
                    if policy.auto_verify_caveats {
                        for d in &eval.directives {
                            if let PolicyDirective::SpawnVerifier {
                                task_id,
                                parent_run_id,
                                tier,
                                reason: _,
                            } = d
                            {
                                directives_to_spawn.push((task_id.clone(), *parent_run_id, *tier));
                            }
                        }
                    }
                    Some(eval)
                }
                other => {
                    return Err(bad_request(format!(
                        "unknown project action kind `{other}` (expected project, milestone, task, or tick)"
                    )));
                }
            };

            Ok((
                (extra_evaluation, directives_to_spawn, staged_presence),
                true,
            ))
        })?;

    if let (Some(mut guard), Some(next_pres)) = (presence_guard, committed_presence) {
        *guard = next_pres;
    }
    let mut snap = tracker_snapshot_json(&committed_tracker);

    if !spawn_directives.is_empty() {
        let mut spawned_verifiers = Vec::with_capacity(spawn_directives.len());
        for (task_id, parent_run_id, tier) in spawn_directives {
            let verifier_id = dispatch_targeted_verifier(
                &server,
                &policy,
                parent_run_id,
                tier,
                Some(&task_id),
                &task_id,
                "tick directive SpawnVerifier (CompletedWithCaveat)",
            )
            .await?;
            spawned_verifiers.push(json!({
                "task_id": task_id,
                "parent_run_id": parent_run_id.map(|r| r.to_string()),
                "verifier_run_id": verifier_id.to_string(),
                "tier": tier.as_str(),
            }));
        }
        let tracker = server
            .project_tracker
            .read()
            .map_err(|_| internal_error("project tracker lock poisoned"))?;
        snap = tracker_snapshot_json(&tracker);
        snap["spawned_verifiers"] = json!(spawned_verifiers);
    }

    if let Some(eval) = extra_evaluation {
        snap["tick_evaluation"] = serde_json::to_value(eval).map_err(internal_error)?;
    }
    snap["ok"] = json!(true);
    Ok(Json(snap))
}

#[derive(Debug, Deserialize)]
struct TaskUpdateRequest {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    active_compute_secs_delta: Option<u64>,
    #[serde(default)]
    human_wait_secs_delta: Option<u64>,
    #[serde(default)]
    self_heal_secs_delta: Option<u64>,
    #[serde(default)]
    timebox_secs: Option<u64>,
    #[serde(default)]
    workspace_edit_delta: Option<u64>,
    #[serde(default)]
    test_delta: Option<u64>,
    #[serde(default)]
    clean_success: Option<bool>,
    #[serde(default)]
    test_pass: Option<bool>,
    #[serde(default)]
    unresolved_ledger_obligations: Option<usize>,
    #[serde(default)]
    unverified_taint_blockers: Option<usize>,
    #[serde(default)]
    unmetered_tokens: Option<bool>,
    #[serde(default)]
    caveat_reason: Option<String>,
    #[serde(default)]
    blocked_reason: Option<String>,
    #[serde(default)]
    evaluate_tick: bool,
    #[serde(default)]
    on_battery: bool,
}

async fn phi_projects_task_update_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<TaskUpdateRequest>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let policy = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();

    let presence_guard = if req.evaluate_tick {
        Some(server.phi_presence.lock().await)
    } else {
        None
    };
    let mut staged_presence = presence_guard.as_ref().map(|g| (**g).clone());

    let (
        committed_tracker,
        (task_snapshot, dod_refusal_reasons, tick_eval, spawn_directives, committed_presence),
    ) = mutate_project_tracker_exclusively(&server, |tracker| {
        if tracker.find_task(&id).is_none() {
            return Err(not_found(format!("unknown tracked task `{id}`")));
        }

        if let Some(secs) = req.active_compute_secs_delta {
            tracker
                .record_active_compute(&id, secs)
                .map_err(bad_request)?;
        }
        if let Some(secs) = req.human_wait_secs_delta {
            tracker.record_human_wait(&id, secs).map_err(bad_request)?;
        }
        if let Some(secs) = req.self_heal_secs_delta {
            tracker.record_self_heal(&id, secs).map_err(bad_request)?;
        }
        if req.workspace_edit_delta.is_some() || req.test_delta.is_some() {
            tracker
                .record_workspace_progress(
                    &id,
                    req.workspace_edit_delta.unwrap_or(0),
                    req.test_delta.unwrap_or(0),
                )
                .map_err(bad_request)?;
        }

        let mut dod_refusal_reasons: Option<Vec<String>> = None;
        {
            let task = tracker
                .find_task_mut(&id)
                .ok_or_else(|| not_found(format!("unknown tracked task `{id}`")))?;

            if let Some(tb) = req.timebox_secs {
                task.time_ledger.timebox_secs = Some(tb);
            }
            if let Some(v) = req.clean_success {
                task.dod.clean_success = v;
            }
            if let Some(v) = req.test_pass {
                task.dod.test_pass = v;
            }
            if let Some(v) = req.unresolved_ledger_obligations {
                task.dod.unresolved_ledger_obligations = v;
            }
            if let Some(v) = req.unverified_taint_blockers {
                task.dod.unverified_taint_blockers = v;
            }
            if let Some(v) = req.unmetered_tokens {
                task.dod.unmetered_tokens = v;
            }
            if let Some(ref cav) = req.caveat_reason {
                task.caveat_reason = Some(cav.clone());
            }
            if let Some(ref blk) = req.blocked_reason {
                task.blocked_reason = Some(blk.clone());
            }

            if let Some(ref raw_state) = req.state {
                match raw_state.trim().to_ascii_lowercase().as_str() {
                    "verified" => {
                        if let Err(unmet) = policy.check_dod_for_verified(&task.dod, false) {
                            task.state = TaskProgressState::Caveated;
                            task.caveat_reason = Some(unmet.join("; "));
                            dod_refusal_reasons = Some(unmet);
                        } else {
                            task.state = TaskProgressState::Verified;
                        }
                    }
                    "caveated" => task.state = TaskProgressState::Caveated,
                    "in_flight" | "inflight" => task.state = TaskProgressState::InFlight,
                    "blocked" => task.state = TaskProgressState::Blocked,
                    other => {
                        return Err(bad_request(format!(
                            "invalid task state `{other}` (expected verified, caveated, in_flight, or blocked)"
                        )));
                    }
                }
            }
            task.updated_at = chrono::Utc::now();
        }

        let mut directives_to_spawn: Vec<(String, Option<RunId>, CascadeTier)> = Vec::new();
        let tick_eval = if req.evaluate_tick {
            let mut enforcer = PhiPolicyEnforcer::new(policy.clone());
            let presence = staged_presence
                .as_mut()
                .expect("phi_presence staged for evaluate_tick");
            presence.set_busy(false);
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let eval = enforcer.evaluate_tick(
                tracker,
                presence,
                &TickContext {
                    now_ms,
                    now_utc: chrono::Utc::now(),
                    on_battery: req.on_battery,
                    ..Default::default()
                },
            );
            if policy.auto_verify_caveats {
                for d in &eval.directives {
                    if let PolicyDirective::SpawnVerifier {
                        task_id,
                        parent_run_id,
                        tier,
                        reason: _,
                    } = d
                    {
                        directives_to_spawn.push((task_id.clone(), *parent_run_id, *tier));
                    }
                }
            }
            Some(eval)
        } else {
            None
        };

        let task_snapshot = tracker.find_task(&id).cloned();
        Ok((
            (
                task_snapshot,
                dod_refusal_reasons,
                tick_eval,
                directives_to_spawn,
                staged_presence,
            ),
            true,
        ))
    })?;

    if let (Some(mut guard), Some(next_pres)) = (presence_guard, committed_presence) {
        *guard = next_pres;
    }
    let mut payload = tracker_snapshot_json(&committed_tracker);
    payload["task"] = serde_json::to_value(task_snapshot).map_err(internal_error)?;

    if !spawn_directives.is_empty() {
        let mut spawned_verifiers = Vec::with_capacity(spawn_directives.len());
        for (task_id, parent_run_id, tier) in spawn_directives {
            let verifier_id = dispatch_targeted_verifier(
                &server,
                &policy,
                parent_run_id,
                tier,
                Some(&task_id),
                &task_id,
                "tick directive SpawnVerifier (CompletedWithCaveat)",
            )
            .await?;
            spawned_verifiers.push(json!({
                "task_id": task_id,
                "parent_run_id": parent_run_id.map(|r| r.to_string()),
                "verifier_run_id": verifier_id.to_string(),
                "tier": tier.as_str(),
            }));
        }
        let tracker = server
            .project_tracker
            .read()
            .map_err(|_| internal_error("project tracker lock poisoned"))?;
        let task_snapshot = tracker.find_task(&id).cloned();
        payload = tracker_snapshot_json(&tracker);
        payload["task"] = serde_json::to_value(task_snapshot).map_err(internal_error)?;
        payload["spawned_verifiers"] = json!(spawned_verifiers);
    }

    payload["ok"] = json!(dod_refusal_reasons.is_none());
    if let Some(reasons) = dod_refusal_reasons {
        payload["dod_refused_reasons"] = json!(reasons);
    }
    if let Some(eval) = tick_eval {
        payload["tick_evaluation"] = serde_json::to_value(eval).map_err(internal_error)?;
    }
    Ok(Json(payload))
}

fn build_policy_response(legacy: &PhiPolicy, project_policy: &PhiProjectPolicy) -> Value {
    let mut obj = serde_json::to_value(legacy).unwrap_or_else(|_| json!({}));
    if let Some(map) = obj.as_object_mut() {
        map.insert(
            "project_policy".to_string(),
            serde_json::to_value(project_policy).unwrap_or_else(|_| json!({})),
        );
    }
    obj
}

async fn phi_policy_get_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    let legacy = server
        .phi_runtime_policy
        .read()
        .map_err(|_| internal_error("phi runtime policy lock poisoned"))?
        .clone();
    let project_policy = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();
    Ok(Json(build_policy_response(&legacy, &project_policy)))
}

fn parse_policy_mode(raw: &str) -> Option<PhiPolicyMode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "observe" | "observe_only" | "shadow" => Some(PhiPolicyMode::ObserveOnly),
        "advise" | "advisor" => Some(PhiPolicyMode::Advise),
        "mediate" | "mediator" => Some(PhiPolicyMode::Mediate),
        "enforce" | "strict" | "gate" => Some(PhiPolicyMode::Enforce),
        _ => None,
    }
}

fn resolve_confined_policy_persist_path(
    project_root: &Path,
    explicit_path: Option<&Path>,
) -> ApiResult<PathBuf> {
    let raw_target = match explicit_path {
        Some(p) => {
            let s = p.to_string_lossy();
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.contains('\0') || trimmed.chars().any(char::is_control)
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({"error": "invalid control characters in persist_path"})),
                ));
            }
            if p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
                || trimmed.split(['/', '\\']).any(|seg| seg.trim() == "..")
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(
                        json!({"error": "refusing parent-directory traversal (`..`) in persist_path"}),
                    ),
                ));
            }
            if is_disallowed_allowlist_target(trimmed).is_some()
                || overlaps_default_denied_path(trimmed)
                || path_has_forbidden_private_discovery_component(p, false, false)
            {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(
                        json!({"error": "refusing protected, credential, or private path in persist_path"}),
                    ),
                ));
            }
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                project_root.join(p)
            }
        }
        None => project_root.join("selfware.toml"),
    };

    let parent = raw_target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(project_root);
    let file_name = raw_target.file_name().ok_or_else(|| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "persist_path must name a config file"})),
        )
    })?;
    let file_name_str = file_name.to_string_lossy();
    if !file_name_str.ends_with(".toml") {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "persist_path must point to a .toml configuration file"})),
        ));
    }

    if let Ok(meta) = std::fs::symlink_metadata(&raw_target) {
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": "refusing symlink or non-regular persist_path"})),
            ));
        }
    }
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(|e| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": format!("refusing symlinked config directory: {e}")})),
        )
    })?;

    let canon_project_root = open_nofollow_and_resolve(project_root).map_err(|e| {
        (
            StatusCode::FORBIDDEN,
            Json(json!({"error": format!("cannot resolve project_root: {e}")})),
        )
    })?;
    let canon_parent = if parent.exists() {
        open_nofollow_and_resolve(parent).map_err(|e| {
            (
                StatusCode::FORBIDDEN,
                Json(json!({"error": format!("refusing unsafe persist_path parent: {e}")})),
            )
        })?
    } else {
        parent.to_path_buf()
    };
    let candidate = canon_parent.join(file_name);

    if path_has_forbidden_private_discovery_component(&candidate, false, false)
        || overlaps_default_denied_path(&candidate.to_string_lossy())
        || is_disallowed_allowlist_target(&candidate.to_string_lossy()).is_some()
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": "resolved persist_path overlaps protected or private path"})),
        ));
    }

    let in_project_root = candidate.starts_with(&canon_project_root);
    let is_user_global_cfg = dirs::home_dir().is_some_and(|home| {
        let global_dir = home.join(".config").join("selfware");
        let global_canon = open_nofollow_and_resolve(&global_dir)
            .unwrap_or_else(|_| global_dir.clone())
            .join("config.toml");
        candidate == global_canon
            || raw_target == home.join(".config").join("selfware").join("config.toml")
    });

    if !in_project_root && !is_user_global_cfg {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": format!(
                    "persist_path `{}` is confined to `{}` or `~/.config/selfware/config.toml`",
                    raw_target.display(),
                    canon_project_root.display()
                )
            })),
        ));
    }

    Ok(candidate)
}

enum PolicyWriteError {
    #[cfg_attr(not(unix), allow(dead_code))]
    Forbidden(String),
    Internal(String),
}

impl PolicyWriteError {
    fn into_api_error(self) -> (StatusCode, Json<Value>) {
        match self {
            Self::Forbidden(msg) => (
                StatusCode::FORBIDDEN,
                Json(json!({"ok": false, "error": msg})),
            ),
            Self::Internal(msg) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"ok": false, "error": "policy_persistence_failed", "detail": msg})),
            ),
        }
    }
}

#[cfg(unix)]
struct PolicyFlockGuard {
    file: std::fs::File,
}

#[cfg(unix)]
impl Drop for PolicyFlockGuard {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_policy_toml_flock(target: &Path) -> Result<PolicyFlockGuard, PolicyWriteError> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(|e| {
        PolicyWriteError::Forbidden(format!(
            "refusing unsafe parent dir for `{}`: {e}",
            target.display()
        ))
    })?;
    std::fs::create_dir_all(parent).map_err(|e| {
        PolicyWriteError::Internal(format!(
            "failed creating config parent dir `{}`: {e}",
            parent.display()
        ))
    })?;

    let fname = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("selfware.toml");
    let lock_path = parent.join(format!(".{fname}.lock"));
    if let Ok(sym) = std::fs::symlink_metadata(&lock_path) {
        if sym.file_type().is_symlink() || !sym.file_type().is_file() {
            return Err(PolicyWriteError::Forbidden(format!(
                "refusing symlinked or non-regular policy lock `{}`",
                lock_path.display()
            )));
        }
        if sym.nlink() != 1 {
            return Err(PolicyWriteError::Forbidden(format!(
                "refusing hardlinked policy lock `{}` (nlink={})",
                lock_path.display(),
                sym.nlink()
            )));
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    let file = opts.open(&lock_path).map_err(|e| {
        if e.raw_os_error() == Some(libc::ELOOP) {
            PolicyWriteError::Forbidden(format!(
                "refusing symlinked policy lock `{}`",
                lock_path.display()
            ))
        } else {
            PolicyWriteError::Internal(format!(
                "failed opening policy lock `{}`: {e}",
                lock_path.display()
            ))
        }
    })?;
    let meta = file.metadata().map_err(|e| {
        PolicyWriteError::Internal(format!(
            "failed stating policy lock `{}`: {e}",
            lock_path.display()
        ))
    })?;
    if !meta.file_type().is_file() || meta.nlink() != 1 {
        return Err(PolicyWriteError::Forbidden(format!(
            "refusing non-regular or hardlinked policy lock `{}`",
            lock_path.display()
        )));
    }
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(PolicyWriteError::Internal(format!(
            "flock(LOCK_EX) failed on `{}`: {err}",
            lock_path.display()
        )));
    }
    Ok(PolicyFlockGuard { file })
}

#[cfg(unix)]
fn write_toml_atomically_dir_fd(target: &Path, bytes: &[u8]) -> Result<(), PolicyWriteError> {
    use std::io::Write;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    if let Some(parent) = target.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent).map_err(|e| {
            PolicyWriteError::Forbidden(format!(
                "refusing unsafe parent dir for `{}`: {e}",
                target.display()
            ))
        })?;
        std::fs::create_dir_all(parent).map_err(|e| {
            PolicyWriteError::Internal(format!(
                "failed creating config dir `{}`: {e}",
                parent.display()
            ))
        })?;
    }
    let (dir_fd, file_name) =
        crate::safety::path_validator::open_parent_dir_fd(target, true, &|real_target| {
            if let Some(real_parent) = real_target.parent().filter(|p| !p.as_os_str().is_empty()) {
                crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(real_parent)
                    .map_err(|_| {
                        crate::errors::SelfwareError::Safety(
                            crate::errors::SafetyError::BlockedPath {
                                path: real_target.display().to_string(),
                            },
                        )
                    })?;
            }
            Ok(())
        })
        .map_err(|e| match e {
            crate::errors::SelfwareError::Safety(_) => PolicyWriteError::Forbidden(format!(
                "refusing unsafe parent dir for `{}`: {e}",
                target.display()
            )),
            other => PolicyWriteError::Internal(format!(
                "failed opening parent dir for `{}`: {other}",
                target.display()
            )),
        })?;
    let c_target = std::ffi::CString::new(file_name.as_bytes())
        .map_err(|e| PolicyWriteError::Forbidden(format!("invalid config filename: {e}")))?;

    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    let stat_rc = unsafe {
        libc::fstatat(
            dir_fd.as_raw_fd(),
            c_target.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if stat_rc == 0 {
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(PolicyWriteError::Forbidden(format!(
                "refusing symlinked or non-regular config `{}`",
                target.display()
            )));
        }
        if st.st_nlink != 1 {
            return Err(PolicyWriteError::Forbidden(format!(
                "refusing hardlinked config `{}` (nlink={})",
                target.display(),
                st.st_nlink
            )));
        }
    } else {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(PolicyWriteError::Internal(err.to_string()));
        }
    }

    let tmp_name = format!(
        ".selfware.toml.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let c_tmp = std::ffi::CString::new(tmp_name.as_bytes())
        .map_err(|e| PolicyWriteError::Internal(e.to_string()))?;
    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600,
        )
    };
    if fd < 0 {
        return Err(PolicyWriteError::Internal(
            std::io::Error::last_os_error().to_string(),
        ));
    }
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let write_res = (|| -> Result<(), PolicyWriteError> {
        file.write_all(bytes)
            .map_err(|e| PolicyWriteError::Internal(e.to_string()))?;
        file.sync_all()
            .map_err(|e| PolicyWriteError::Internal(e.to_string()))?;
        Ok(())
    })();
    drop(file);
    if let Err(err) = write_res {
        unsafe {
            libc::unlinkat(dir_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
        }
        return Err(err);
    }

    let rename_rc = unsafe {
        libc::renameat(
            dir_fd.as_raw_fd(),
            c_tmp.as_ptr(),
            dir_fd.as_raw_fd(),
            c_target.as_ptr(),
        )
    };
    if rename_rc != 0 {
        let err = std::io::Error::last_os_error();
        unsafe {
            libc::unlinkat(dir_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
        }
        return Err(PolicyWriteError::Internal(err.to_string()));
    }
    dir_fd
        .sync_all()
        .map_err(|e| PolicyWriteError::Internal(e.to_string()))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_toml_atomically_dir_fd(target: &Path, bytes: &[u8]) -> Result<(), PolicyWriteError> {
    crate::session::checkpoint::write_bytes_atomically(target, bytes, 0o600)
        .map_err(|e| PolicyWriteError::Internal(e.to_string()))
}

fn persist_phi_policy_atomically(
    project_root: &Path,
    explicit_path: Option<&Path>,
    policy: &PhiProjectPolicy,
) -> ApiResult<PathBuf> {
    let target = resolve_confined_policy_persist_path(project_root, explicit_path)?;
    let proc_lock = process_phi_policy_file_lock(&target);
    let _proc_guard = proc_lock.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(unix)]
    let _flock_guard =
        acquire_policy_toml_flock(&target).map_err(PolicyWriteError::into_api_error)?;

    let existing = match std::fs::symlink_metadata(&target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "ok": false,
                        "error": format!("refusing symlinked or non-regular config `{}`", target.display()),
                    })),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err((
                        StatusCode::FORBIDDEN,
                        Json(json!({
                            "ok": false,
                            "error": format!("refusing hardlinked config `{}` (nlink={})", target.display(), meta.nlink()),
                        })),
                    ));
                }
            }
            if meta.len() > MAX_CONFIG_TOML_BYTES {
                return Err(bad_request(format!(
                    "config file `{}` exceeds {} byte limit",
                    target.display(),
                    MAX_CONFIG_TOML_BYTES
                )));
            }
            crate::tools::file::read_to_string_capped(&target, MAX_CONFIG_TOML_BYTES)
                .map_err(internal_error)?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(internal_error(e)),
    };

    let mut root_table: toml::value::Table = if existing.trim().is_empty() {
        toml::value::Table::new()
    } else {
        toml::from_str(&existing)
            .map_err(|e| bad_request(format!("invalid TOML in config: {e}")))?
    };
    let policy_val = toml::Value::try_from(policy).map_err(internal_error)?;
    match root_table.get_mut("phi") {
        Some(toml::Value::Table(phi_tbl)) => {
            phi_tbl.insert("policy".to_string(), policy_val);
        }
        _ => {
            let mut phi_tbl = toml::value::Table::new();
            phi_tbl.insert("policy".to_string(), policy_val);
            root_table.insert("phi".to_string(), toml::Value::Table(phi_tbl));
        }
    }
    let rendered = toml::to_string_pretty(&root_table).map_err(internal_error)?;
    write_toml_atomically_dir_fd(&target, rendered.as_bytes())
        .map_err(PolicyWriteError::into_api_error)?;
    Ok(target)
}

async fn phi_policy_post_handler(
    State(server): State<Arc<EvolveServer>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    require_session(&headers, &server)?;
    require_loopback_origin(&headers, &server)?;

    let obj = body
        .as_object()
        .ok_or_else(|| bad_request("request body must be a JSON object"))?;

    let policy_op_lock = process_phi_policy_async_lock(&server.project_root);
    let _policy_op_guard = policy_op_lock.lock().await;

    let mut next_project = server
        .phi_project_policy
        .read()
        .map_err(|_| internal_error("phi policy lock poisoned"))?
        .clone();
    let mut next_legacy = server
        .phi_runtime_policy
        .read()
        .map_err(|_| internal_error("phi runtime policy lock poisoned"))?
        .clone();

    // Update legacy PhiPolicy fields if present at top level.
    if let Some(mode_raw) = obj.get("mode").and_then(Value::as_str) {
        next_legacy.mode = parse_policy_mode(mode_raw)
            .ok_or_else(|| bad_request(format!("invalid legacy policy mode `{mode_raw}`")))?;
    }
    if let Some(v) = obj
        .get("unreviewed_evidence_threshold")
        .and_then(Value::as_u64)
    {
        next_legacy.unreviewed_evidence_threshold = v as usize;
    }
    if let Some(v) = obj.get("debt_narrow_scope_lines").and_then(Value::as_u64) {
        next_legacy.debt_narrow_scope_lines = v as usize;
    }
    if let Some(v) = obj.get("debt_gate_lines").and_then(Value::as_u64) {
        next_legacy.debt_gate_lines = v as usize;
    }
    if let Some(v) = obj.get("capitulation_threshold").and_then(Value::as_u64) {
        next_legacy.capitulation_threshold = v as usize;
    }
    if let Some(v) = obj.get("scope_line_limit").and_then(Value::as_u64) {
        next_legacy.scope_line_limit = v as usize;
    }
    if let Some(v) = obj.get("bulk_generation_lines").and_then(Value::as_u64) {
        next_legacy.bulk_generation_lines = v as usize;
    }
    if let Some(v) = obj.get("interrupt_budget").and_then(Value::as_u64) {
        next_legacy.interrupt_budget = v as usize;
    }
    if let Some(v) = obj.get("steward_quiet_ms").and_then(Value::as_u64) {
        next_legacy.steward_quiet_ms = v;
    }
    if let Some(v) = obj.get("quiet_after_activity_ms").and_then(Value::as_u64) {
        next_legacy.quiet_after_activity_ms = v;
    }
    if let Some(v) = obj.get("glance_cooldown_ms").and_then(Value::as_u64) {
        next_legacy.glance_cooldown_ms = v;
    }
    if let Some(v) = obj.get("max_proposals").and_then(Value::as_u64) {
        next_legacy.max_proposals = v as usize;
    }

    // Apply project_policy updates from nested `project_policy` object OR flat top-level keys.
    let pp_source = obj
        .get("project_policy")
        .and_then(Value::as_object)
        .unwrap_or(obj);

    if let Some(v) = pp_source
        .get("default_task_timebox_mins")
        .and_then(Value::as_u64)
    {
        next_project.default_task_timebox_mins = v;
    }
    if let Some(arr) = pp_source.get("checkpoint_pcts").and_then(Value::as_array) {
        if arr.len() != 2 {
            return Err(bad_request("checkpoint_pcts must be a 2-element array"));
        }
        let c0 = arr[0]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| bad_request("checkpoint_pcts[0] must be a u8"))?;
        let c1 = arr[1]
            .as_u64()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| bad_request("checkpoint_pcts[1] must be a u8"))?;
        next_project.checkpoint_pcts = [c0, c1];
    }
    if let Some(v) = pp_source.get("stall_replan_mins").and_then(Value::as_u64) {
        next_project.stall_replan_mins = v;
    }
    if let Some(val) = pp_source.get("milestone_deadline_utc") {
        if val.is_null() {
            next_project.milestone_deadline_utc = None;
        } else if let Some(s) = val.as_str() {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                next_project.milestone_deadline_utc = None;
            } else {
                next_project.milestone_deadline_utc = Some(
                    chrono::DateTime::parse_from_rfc3339(trimmed)
                        .map_err(|e| bad_request(format!("invalid milestone_deadline_utc: {e}")))?
                        .with_timezone(&chrono::Utc),
                );
            }
        }
    }
    if let Some(v) = pp_source
        .get("require_clean_success")
        .and_then(Value::as_bool)
    {
        next_project.require_clean_success = v;
    }
    if let Some(v) = pp_source.get("require_test_pass").and_then(Value::as_bool) {
        next_project.require_test_pass = v;
    }
    if let Some(v) = pp_source
        .get("auto_verify_caveats")
        .and_then(Value::as_bool)
    {
        next_project.auto_verify_caveats = v;
    }
    if let Some(v) = pp_source
        .get("forbid_unmetered_tokens")
        .and_then(Value::as_bool)
    {
        next_project.forbid_unmetered_tokens = v;
    }
    if let Some(v) = pp_source.get("block_on_taint").and_then(Value::as_bool) {
        next_project.block_on_taint = v;
    }
    if let Some(v) = pp_source.get("p0_tier").and_then(Value::as_str) {
        next_project.p0_tier = CascadeTier::from_str_opt(v)
            .ok_or_else(|| bad_request(format!("invalid p0_tier `{v}`")))?;
    }
    if let Some(v) = pp_source.get("normal_tier").and_then(Value::as_str) {
        next_project.normal_tier = CascadeTier::from_str_opt(v)
            .ok_or_else(|| bad_request(format!("invalid normal_tier `{v}`")))?;
    }
    if let Some(v) = pp_source.get("triage_tier").and_then(Value::as_str) {
        next_project.triage_tier = CascadeTier::from_str_opt(v)
            .ok_or_else(|| bad_request(format!("invalid triage_tier `{v}`")))?;
    }
    if let Some(v) = pp_source.get("max_parallel_agents").and_then(Value::as_u64) {
        next_project.max_parallel_agents = v as usize;
    }
    if let Some(v) = pp_source
        .get("battery_max_parallel_agents")
        .and_then(Value::as_u64)
    {
        next_project.battery_max_parallel_agents = v as usize;
    }
    if let Some(v) = pp_source
        .get("offline_fallback_fg270m")
        .and_then(Value::as_bool)
    {
        next_project.offline_fallback_fg270m = v;
    }
    if let Some(v) = pp_source.get("focus_mode").and_then(Value::as_str) {
        next_project.focus_mode = PhiFocusMode::from_str_opt(v)
            .ok_or_else(|| bad_request(format!("invalid focus_mode `{v}`")))?;
    }
    if let Some(val) = pp_source.get("digest_cron") {
        if val.is_null() {
            next_project.digest_cron = None;
        } else if let Some(s) = val.as_str() {
            next_project.digest_cron = if s.trim().is_empty() {
                None
            } else {
                Some(s.trim().to_string())
            };
        }
    }
    if let Some(arr) = pp_source.get("interrupt_on").and_then(Value::as_array) {
        let mut set = BTreeSet::new();
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| bad_request("interrupt_on items must be strings"))?;
            let trig = PhiInterruptTrigger::from_str_opt(s)
                .ok_or_else(|| bad_request(format!("invalid interrupt_on trigger `{s}`")))?;
            set.insert(trig);
        }
        next_project.interrupt_on = set;
    }

    next_project
        .validate()
        .map_err(|e| unprocessable(json!({"error": e})))?;

    let persist = obj.get("persist").and_then(Value::as_bool).unwrap_or(false);
    let persist_path_opt = obj
        .get("persist_path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let persisted_to = if persist {
        let p = persist_phi_policy_atomically(
            &server.project_root,
            persist_path_opt.as_deref(),
            &next_project,
        )?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    {
        let mut guard = server
            .phi_project_policy
            .write()
            .map_err(|_| internal_error("phi policy lock poisoned"))?;
        *guard = next_project.clone();
    }
    {
        let mut guard = server
            .phi_runtime_policy
            .write()
            .map_err(|_| internal_error("phi runtime policy lock poisoned"))?;
        *guard = next_legacy.clone();
    }
    {
        let mut presence = server.phi_presence.lock().await;
        presence.budget = next_legacy.interrupt_budget;
        presence.quiet_after_activity_ms = next_legacy.quiet_after_activity_ms;
        presence.glance_cooldown_ms = next_legacy.glance_cooldown_ms;
    }

    let mut resp = build_policy_response(&next_legacy, &next_project);
    if let Some(map) = resp.as_object_mut() {
        map.insert("ok".to_string(), json!(true));
        map.insert("persisted".to_string(), json!(persisted_to.is_some()));
        if let Some(p) = persisted_to {
            map.insert("persisted_path".to_string(), json!(p));
        }
    }
    Ok(Json(resp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evolve::Graph;
    use crate::safety::jit_access::{PendingApprovalKind, PendingApprovalRequest};
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use std::time::Duration;
    use tower::ServiceExt;

    fn test_server() -> (tempfile::TempDir, EvolveServer) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        let server = EvolveServer::for_project(Graph::default(), dir.path()).unwrap();
        (dir, server)
    }

    #[tokio::test]
    async fn phi_panel_enforces_session_auth_and_origin_guard() {
        let (_dir, server) = test_server();
        for (method, uri) in [
            ("GET", "/api/phi/agents"),
            ("GET", "/api/phi/approvals"),
            ("GET", "/api/phi/projects"),
            ("GET", "/api/phi/policy"),
            ("POST", "/api/phi/projects"),
            ("POST", "/api/phi/policy"),
        ] {
            let unauth = server
                .router()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .header("content-type", "application/json")
                        .body(Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
        }

        let bad_origin = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/policy")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .header("origin", "https://attacker.example")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

        let cross_port_origin = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/policy")
                    .header("content-type", "application/json")
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:9999")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cross_port_origin.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn phi_policy_preserves_legacy_fields_and_persists_only_when_requested() {
        let (dir, server) = test_server();

        // 1. GET preserves all legacy fields alongside project_policy
        let get_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/policy")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_resp.status(), StatusCode::OK);
        let policy_json: Value =
            serde_json::from_slice(&to_bytes(get_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        for legacy_key in [
            "mode",
            "unreviewed_evidence_threshold",
            "debt_narrow_scope_lines",
            "debt_gate_lines",
            "capitulation_threshold",
            "scope_line_limit",
            "bulk_generation_lines",
            "interrupt_budget",
            "steward_quiet_ms",
            "quiet_after_activity_ms",
            "glance_cooldown_ms",
            "max_proposals",
        ] {
            assert!(
                policy_json.get(legacy_key).is_some(),
                "missing legacy field `{legacy_key}` in {policy_json}"
            );
        }
        assert!(policy_json.get("project_policy").is_some());

        // 2. POST without persist=true updates memory only (no selfware.toml written)
        let mem_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/policy")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .header("host", "127.0.0.1:7777")
                    .header("origin", "http://127.0.0.1:7777")
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "focus_mode": "deep_work",
                            "default_task_timebox_mins": 45,
                            "persist": false
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(mem_resp.status(), StatusCode::OK);
        assert!(!dir.path().join("selfware.toml").exists());

        // 3. POST with persist=true writes [phi.policy] atomically to selfware.toml
        let persist_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/policy")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "project_policy": {
                                "focus_mode": "hands_on",
                                "default_task_timebox_mins": 60,
                                "max_parallel_agents": 6
                            },
                            "persist": true
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(persist_resp.status(), StatusCode::OK);
        let toml_text = std::fs::read_to_string(dir.path().join("selfware.toml")).unwrap();
        let reparsed: crate::config::Config = toml::from_str(&toml_text).unwrap();
        assert_eq!(reparsed.phi.policy.focus_mode, PhiFocusMode::HandsOn);
        assert_eq!(reparsed.phi.policy.default_task_timebox_mins, 60);
        assert_eq!(reparsed.phi.policy.max_parallel_agents, 6);

        // 4. External persist_path & .git path -> 403 Forbidden
        let external_dir = tempfile::tempdir().unwrap();
        let external_target = external_dir.path().join("outside.toml");
        for bad_path in [
            external_target.to_string_lossy().into_owned(),
            ".git/config.toml".to_string(),
            "../escape.toml".to_string(),
        ] {
            let rej = server
                .router()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/api/phi/policy")
                        .header("content-type", "application/json")
                        .header(super::super::SESSION_HEADER, server.session_token())
                        .body(Body::from(
                            serde_json::to_vec(&json!({
                                "persist": true,
                                "persist_path": bad_path
                            }))
                            .unwrap(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                rej.status(),
                StatusCode::FORBIDDEN,
                "expected 403 for {bad_path}"
            );
        }
        assert!(!external_target.exists());
    }

    #[tokio::test]
    async fn phi_projects_and_tasks_enforce_honest_dod_and_empirical_eta() {
        let (_dir, server) = test_server();

        let post = |uri: String, payload: Value| {
            let router = server.router();
            let token = server.session_token().to_string();
            async move {
                let resp = router
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri(uri)
                            .header("content-type", "application/json")
                            .header(super::super::SESSION_HEADER, token)
                            .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = resp.status();
                let body: Value =
                    serde_json::from_slice(&to_bytes(resp.into_body(), 1024 * 1024).await.unwrap())
                        .unwrap();
                (status, body)
            }
        };

        let (s1, _) = post(
            "/api/phi/projects".into(),
            json!({"kind": "project", "id": "p1", "name": "Control Panel"}),
        )
        .await;
        assert_eq!(s1, StatusCode::OK);

        let (s2, _) = post(
            "/api/phi/projects".into(),
            json!({"kind": "milestone", "project_id": "p1", "id": "m3", "title": "M3"}),
        )
        .await;
        assert_eq!(s2, StatusCode::OK);

        let (s3, b3) = post(
            "/api/phi/projects".into(),
            json!({
                "kind": "task",
                "project_id": "p1",
                "milestone_id": "m3",
                "id": "t1",
                "title": "Verify ETA",
                "priority": "p0"
            }),
        )
        .await;
        assert_eq!(s3, StatusCode::OK);
        assert_eq!(b3["overall_breakdown"]["eta_display"], "unmeasured");

        // Attempting to promote to Verified without clean_success/test_pass settles as Caveated
        let (s4, b4) = post(
            "/api/phi/projects/tasks/t1".into(),
            json!({
                "state": "verified",
                "active_compute_secs_delta": 120
            }),
        )
        .await;
        assert_eq!(s4, StatusCode::OK);
        assert_eq!(b4["ok"], false);
        assert_eq!(b4["task"]["state"], "caveated");
        assert_eq!(b4["overall_breakdown"]["verified_count"], 0);
        assert_eq!(b4["overall_breakdown"]["caveated_count"], 1);
        assert_eq!(b4["overall_breakdown"]["eta_display"], "unmeasured");

        // Add t2 and mark t1 genuinely verified
        let _ = post(
            "/api/phi/projects".into(),
            json!({
                "kind": "task",
                "project_id": "p1",
                "milestone_id": "m3",
                "id": "t2",
                "title": "Next task"
            }),
        )
        .await;
        let (s5, b5) = post(
            "/api/phi/projects/tasks/t1".into(),
            json!({
                "clean_success": true,
                "test_pass": true,
                "state": "verified"
            }),
        )
        .await;
        assert_eq!(s5, StatusCode::OK);
        assert_eq!(b5["ok"], true);
        assert_eq!(b5["task"]["state"], "verified");
        assert_eq!(b5["overall_breakdown"]["verified_count"], 1);
        assert_eq!(b5["overall_breakdown"]["empirical_eta_secs"], 120);
    }

    #[tokio::test]
    async fn phi_approvals_roundtrip_bridges_pending_approval_broker() {
        let (_dir, server) = test_server();
        let broker = server.approval_broker().clone();
        let req = PendingApprovalRequest {
            id: "req-r4-1".to_string(),
            kind: PendingApprovalKind::JitEditAccess,
            tool_name: "file_edit".to_string(),
            target_path: PathBuf::from("/tmp/external/lib.rs"),
            current_workdir: PathBuf::from("/tmp/ws"),
            suggested_workdir: Some(PathBuf::from("/tmp/external")),
            suggested_allowed_dir: Some(PathBuf::from("/tmp/external")),
            reason: "Path outside workspace".to_string(),
            options: vec!["allow_once".to_string(), "deny".to_string()],
            created_at: chrono::Utc::now(),
            canonical_args_sha256: None,
            workspace_state_sha256: None,
            target_snapshots: Vec::new(),
        };

        let waiter = tokio::spawn({
            let broker = broker.clone();
            async move {
                broker
                    .request_and_wait(req, Some(Duration::from_secs(5)))
                    .await
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;

        let list_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/approvals")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json: Value =
            serde_json::from_slice(&to_bytes(list_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(list_json["web_operator_connected"], true);
        assert_eq!(list_json["count"], 1);
        assert_eq!(list_json["pending"][0]["id"], "req-r4-1");

        let resolve_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/approvals/req-r4-1")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({"action": "allow_once"})).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resolve_resp.status(), StatusCode::OK);

        let decision = waiter.await.unwrap();
        assert_eq!(decision, PendingApprovalDecision::AllowOnce);
    }

    #[tokio::test]
    async fn phi_agents_spawn_steer_and_caveat_verify_roundtrip() {
        let (_dir, server) = test_server();

        // Seed a caveated run directly on RunSupervisor to verify /api/phi/agents & verify_caveat
        let hold = Arc::new(tokio::sync::Notify::new());
        let hold_c = Arc::clone(&hold);
        let run_id = server
            .run_supervisor()
            .spawn("patch parser".to_string(), async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;
        assert!(
            server
                .run_supervisor()
                .emit_event(
                    &run_id,
                    crate::agent::tui_events::AgentEvent::CompletedWithCaveat {
                        message: "patched".to_string(),
                        caveat: "tests not run".to_string(),
                    },
                )
                .await
        );
        hold.notify_one();
        let _ = server
            .run_supervisor()
            .wait_result(&run_id, Some(Duration::from_secs(2)))
            .await;

        let list_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/agents")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json: Value =
            serde_json::from_slice(&to_bytes(list_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(list_json["caveated"], 1);
        assert_eq!(list_json["signal_state"], "warning");
        assert_eq!(list_json["agents"][0]["status"], "completed_with_caveat");
        assert_eq!(list_json["agents"][0]["signal_state"], "warning");

        // Re-route Tier -> updates agent tier cleanly
        let reroute_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/phi/agents/{run_id}/control"))
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({"action": "reroute_tier", "tier": "deep"}))
                            .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reroute_resp.status(), StatusCode::OK);
        let reroute_json: Value = serde_json::from_slice(
            &to_bytes(reroute_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(reroute_json["tier"], "deep");

        // Trigger verify_caveat -> spawns targeted Verifier run
        let verify_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/phi/agents/{run_id}/control"))
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({"action": "verify_caveat"})).unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(verify_resp.status(), StatusCode::OK);
        let verify_json: Value = serde_json::from_slice(
            &to_bytes(verify_resp.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(verify_json["action"], "verify_caveat");
        assert_eq!(verify_json["tier"], "fast");
        let verifier_id =
            parse_run_id_str(verify_json["verifier_run_id"].as_str().unwrap()).unwrap();
        let _ = server.run_supervisor().abort(&verifier_id).await;
    }

    #[tokio::test]
    async fn phi_tick_persists_presence_across_ticks_and_dispatches_spawn_verifier() {
        let (_dir, server) = test_server();

        let post = |payload: Value| {
            let router = server.router();
            let token = server.session_token().to_string();
            async move {
                let resp = router
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/phi/projects")
                            .header("content-type", "application/json")
                            .header(super::super::SESSION_HEADER, token)
                            .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = resp.status();
                let body: Value =
                    serde_json::from_slice(&to_bytes(resp.into_body(), 1024 * 1024).await.unwrap())
                        .unwrap();
                (status, body)
            }
        };

        // Enable p0_slip so High=2 P0Slip signal routes through persistent PhiPresence
        let pol_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/policy")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "project_policy": {
                                "interrupt_on": ["frost", "permission", "p0_slip"]
                            },
                            "persist": false
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pol_resp.status(), StatusCode::OK);

        // Seed P0 task past 80% timebox -> emits High=2 P0Slip signal routed via persistent PhiPresence
        // plus a separate task `t-cav` for SpawnVerifier auto-dispatch.
        assert_eq!(
            post(json!({"kind": "project", "id": "p1", "name": "Presence"}))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            post(json!({"kind": "milestone", "project_id": "p1", "id": "m1", "title": "M1"}))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            post(json!({
                "kind": "task",
                "project_id": "p1",
                "milestone_id": "m1",
                "id": "p0-1",
                "title": "Critical Fix",
                "priority": "p0"
            }))
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            post(json!({
                "kind": "task",
                "project_id": "p1",
                "milestone_id": "m1",
                "id": "t-cav",
                "title": "Caveated Worker Task",
                "priority": "normal"
            }))
            .await
            .0,
            StatusCode::OK
        );

        let upd = server
            .router()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/phi/projects/tasks/p0-1")
                    .header("content-type", "application/json")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::from(
                        serde_json::to_vec(&json!({
                            "timebox_secs": 100,
                            "active_compute_secs_delta": 85
                        }))
                        .unwrap(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upd.status(), StatusCode::OK);

        // Tick 1 (now_ms = 10_000): p0_slip:m1 seen=1 < High quota(2) -> ambient
        let (s1, b1) = post(json!({"kind": "tick", "now_ms": 10_000})).await;
        assert_eq!(s1, StatusCode::OK);
        let chans1 = b1["tick_evaluation"]["presence_channels"]
            .as_array()
            .unwrap();
        let p0_1_ch = chans1
            .iter()
            .find(|entry| entry[0] == "p0_slip:m1")
            .expect("p0_slip:m1 in tick 1");
        assert_eq!(p0_1_ch[1], "ambient", "{b1}");

        // Tick 2 after glance_cooldown_ms (now_ms = 100_000): persistent PhiPresence reaches seen=2 -> glance!
        // Plus recent_caveated_runs on `t-cav` triggers PolicyDirective::SpawnVerifier dispatch on RunSupervisor!
        let (s2, b2) = post(json!({
            "kind": "tick",
            "now_ms": 100_000,
            "recent_caveated_runs": [{
                "task_id": "t-cav",
                "run_id": null,
                "role": "coder",
                "caveat": "unit tests skipped"
            }]
        }))
        .await;
        assert_eq!(s2, StatusCode::OK);
        let chans2 = b2["tick_evaluation"]["presence_channels"]
            .as_array()
            .unwrap();
        let p0_2_ch = chans2
            .iter()
            .find(|entry| entry[0] == "p0_slip:m1")
            .expect("p0_slip:m1 in tick 2");
        assert_eq!(p0_2_ch[1], "glance", "{b2}");
        let spawned = b2["spawned_verifiers"].as_array().unwrap();
        assert_eq!(spawned.len(), 1, "{b2}");
        assert_eq!(spawned[0]["task_id"], "t-cav");
        assert_eq!(spawned[0]["tier"], "fast");
        let vid = parse_run_id_str(spawned[0]["verifier_run_id"].as_str().unwrap()).unwrap();
        let _ = server.run_supervisor().abort(&vid).await;
    }

    #[tokio::test]
    async fn phi_panel_serializes_concurrent_mutations_and_propagates_store_and_toml_persistence_errors(
    ) {
        let (dir, server) = test_server();
        let server = Arc::new(server);

        let send_post = |srv: Arc<EvolveServer>, uri: String, payload: Value| async move {
            let token = srv.session_token().to_string();
            let resp = srv
                .router()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header("content-type", "application/json")
                        .header(super::super::SESSION_HEADER, token)
                        .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = resp.status();
            let body: Value =
                serde_json::from_slice(&to_bytes(resp.into_body(), 1024 * 1024).await.unwrap())
                    .unwrap_or_else(|_| json!({}));
            (status, body)
        };

        // Seed project + milestone + shared counter task
        let (st_p, _) = send_post(
            Arc::clone(&server),
            "/api/phi/projects".to_string(),
            json!({"kind": "project", "id": "p-conc", "name": "Concurrent"}),
        )
        .await;
        assert_eq!(st_p, StatusCode::OK);
        let (st_m, _) = send_post(
            Arc::clone(&server),
            "/api/phi/projects".to_string(),
            json!({"kind": "milestone", "project_id": "p-conc", "id": "m-conc", "title": "M1"}),
        )
        .await;
        assert_eq!(st_m, StatusCode::OK);
        let (st_t, _) = send_post(
            Arc::clone(&server),
            "/api/phi/projects".to_string(),
            json!({
                "kind": "task",
                "project_id": "p-conc",
                "milestone_id": "m-conc",
                "id": "t-shared",
                "title": "Shared Counter"
            }),
        )
        .await;
        assert_eq!(st_t, StatusCode::OK);
        assert!(dir.path().join(".selfware/phi/projects.lock").exists());

        // 1. Concurrent `/api/phi/projects` task creations + `/api/phi/projects/tasks/t-shared`
        //    compute deltas + external `ProjectTracker::update_for_workspace` must serialize
        //    without losing a single update.
        let mut join_handles = Vec::new();
        for idx in 0..10u64 {
            let srv_task = Arc::clone(&server);
            join_handles.push(tokio::spawn(async move {
                let token = srv_task.session_token().to_string();
                let resp = srv_task
                    .router()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/phi/projects")
                            .header("content-type", "application/json")
                            .header(super::super::SESSION_HEADER, token)
                            .body(Body::from(
                                serde_json::to_vec(&json!({
                                    "kind": "task",
                                    "project_id": "p-conc",
                                    "milestone_id": "m-conc",
                                    "id": format!("t-api-{idx}"),
                                    "title": format!("API Task {idx}")
                                }))
                                .unwrap(),
                            ))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(resp.status(), StatusCode::OK);
            }));

            let srv_upd = Arc::clone(&server);
            join_handles.push(tokio::spawn(async move {
                let token = srv_upd.session_token().to_string();
                let resp = srv_upd
                    .router()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/api/phi/projects/tasks/t-shared")
                            .header("content-type", "application/json")
                            .header(super::super::SESSION_HEADER, token)
                            .body(Body::from(
                                serde_json::to_vec(&json!({
                                    "active_compute_secs_delta": 5
                                }))
                                .unwrap(),
                            ))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(resp.status(), StatusCode::OK);
            }));
        }
        let ws_path = dir.path().to_path_buf();
        join_handles.push(tokio::spawn(async move {
            tokio::task::spawn_blocking(move || {
                ProjectTracker::update_for_workspace(&ws_path, |tracker| {
                    tracker
                        .record_active_compute("t-shared", 7)
                        .map_err(ProjectStoreError::invalid)?;
                    Ok(())
                })
                .expect("external update_for_workspace");
            })
            .await
            .unwrap();
        }));

        for h in join_handles {
            h.await.unwrap();
        }

        let reloaded = ProjectTracker::load_for_workspace(dir.path()).unwrap();
        assert_eq!(reloaded.overall_breakdown().total_tasks, 11);
        assert_eq!(
            reloaded
                .find_task("t-shared")
                .unwrap()
                .time_ledger
                .active_compute_secs,
            57
        );

        let get_after_ext = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/projects")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(get_after_ext.status(), StatusCode::OK);
        let get_after_json: Value = serde_json::from_slice(
            &to_bytes(get_after_ext.into_body(), 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(get_after_json["overall_breakdown"]["total_tasks"], 11);
        assert_eq!(
            get_after_json["overall_breakdown"]["active_compute_secs"],
            57
        );

        // 2. Store persistence error propagation:
        //    (a) Corrupt `.selfware/phi_projects.json` -> HTTP 500 (never `ok: true`) without mutating in-memory tracker.
        let store_path = ProjectTracker::default_store_path(dir.path());
        #[cfg(unix)]
        let clean_store_bytes = std::fs::read(&store_path).unwrap();
        std::fs::write(&store_path, b"{corrupt-phi-projects-json").unwrap();

        let (st_500, body_500) = send_post(
            Arc::clone(&server),
            "/api/phi/projects/tasks/t-shared".to_string(),
            json!({"active_compute_secs_delta": 999}),
        )
        .await;
        assert_eq!(st_500, StatusCode::INTERNAL_SERVER_ERROR, "{body_500}");
        assert_ne!(body_500["ok"], json!(true));
        assert_eq!(
            server
                .project_tracker
                .read()
                .unwrap()
                .find_task("t-shared")
                .unwrap()
                .time_ledger
                .active_compute_secs,
            57,
            "failed persistence must never commit in-memory tracker mutation"
        );

        //    (b) Symlinked `.selfware/phi_projects.json` -> HTTP 403 FORBIDDEN (never `ok: true`).
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            std::fs::remove_file(&store_path).unwrap();
            let outside_json = dir.path().join("outside_target.json");
            std::fs::write(&outside_json, &clean_store_bytes).unwrap();
            symlink(&outside_json, &store_path).unwrap();

            let (st_403, body_403) = send_post(
                Arc::clone(&server),
                "/api/phi/projects".to_string(),
                json!({
                    "kind": "task",
                    "project_id": "p-conc",
                    "milestone_id": "m-conc",
                    "id": "t-blocked-by-symlink",
                    "title": "Blocked"
                }),
            )
            .await;
            assert_eq!(st_403, StatusCode::FORBIDDEN, "{body_403}");
            assert_ne!(body_403["ok"], json!(true));
            assert!(server
                .project_tracker
                .read()
                .unwrap()
                .find_task("t-blocked-by-symlink")
                .is_none());

            // Restore clean regular store file
            std::fs::remove_file(&store_path).unwrap();
            std::fs::write(&store_path, &clean_store_bytes).unwrap();

            // 3. TOML policy persistence error propagation:
            //    (a) Hardlinked `selfware.toml` (`nlink != 1`) -> HTTP 403 FORBIDDEN without mutating in-memory policy!
            let toml_path = dir.path().join("selfware.toml");
            let hardlink_peer = dir.path().join("peer_link.toml");
            std::fs::write(&toml_path, "[phi.policy]\nmax_parallel_agents = 4\n").unwrap();
            std::fs::hard_link(&toml_path, &hardlink_peer).unwrap();

            let prev_max_agents = server
                .phi_project_policy
                .read()
                .unwrap()
                .max_parallel_agents;
            let (pol_403, pol_403_body) = send_post(
                Arc::clone(&server),
                "/api/phi/policy".to_string(),
                json!({
                    "project_policy": { "max_parallel_agents": 11 },
                    "persist": true
                }),
            )
            .await;
            assert_eq!(pol_403, StatusCode::FORBIDDEN, "{pol_403_body}");
            assert_ne!(pol_403_body["ok"], json!(true));
            assert_eq!(
                server
                    .phi_project_policy
                    .read()
                    .unwrap()
                    .max_parallel_agents,
                prev_max_agents,
                "failed TOML persistence must not mutate in-memory phi_project_policy"
            );
            std::fs::remove_file(&hardlink_peer).unwrap();

            //    (b) Read-only directory blocking `selfware.toml` atomic temp creation -> HTTP 500 (when non-root).
            let sub_cfg_dir = dir.path().join("ro_cfg");
            std::fs::create_dir_all(&sub_cfg_dir).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sub_cfg_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
            let can_bypass_ro = std::fs::write(sub_cfg_dir.join("probe"), b"x").is_ok();
            if can_bypass_ro {
                let _ = std::fs::remove_file(sub_cfg_dir.join("probe"));
            }
            let (pol_500, pol_500_body) = send_post(
                Arc::clone(&server),
                "/api/phi/policy".to_string(),
                json!({
                    "project_policy": { "max_parallel_agents": 12 },
                    "persist": true,
                    "persist_path": "ro_cfg/policy.toml"
                }),
            )
            .await;
            std::fs::set_permissions(&sub_cfg_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
            if !can_bypass_ro {
                assert_eq!(pol_500, StatusCode::INTERNAL_SERVER_ERROR, "{pol_500_body}");
                assert_ne!(pol_500_body["ok"], json!(true));
                assert_eq!(
                    server
                        .phi_project_policy
                        .read()
                        .unwrap()
                        .max_parallel_agents,
                    prev_max_agents
                );
            }
        }
    }

    #[tokio::test]
    async fn phi_fleet_preserves_member_warnings_and_marks_missing_total_tokens_incomplete() {
        let (_dir, server) = test_server();

        // 1. Spawn a clean completed member alongside a caveated ("warning") member:
        //    fleet summary must preserve `"warning"` across BOTH `/api/phi/agents` and `/api/phi/arena`.
        let clean_id = server
            .run_supervisor()
            .spawn("clean task".to_string(), async { Ok(()) })
            .await;
        let _ = server
            .run_supervisor()
            .wait_result(&clean_id, Some(Duration::from_secs(2)))
            .await;

        let hold = Arc::new(tokio::sync::Notify::new());
        let hold_c = Arc::clone(&hold);
        let warn_id = server
            .run_supervisor()
            .spawn("caveated task".to_string(), async move {
                hold_c.notified().await;
                Ok(())
            })
            .await;
        server
            .run_supervisor()
            .emit_event(
                &warn_id,
                crate::agent::tui_events::AgentEvent::CompletedWithCaveat {
                    message: "done with caveat".to_string(),
                    caveat: "integration check skipped".to_string(),
                },
            )
            .await;
        hold.notify_one();
        let _ = server
            .run_supervisor()
            .wait_result(&warn_id, Some(Duration::from_secs(2)))
            .await;

        let list_resp = server
            .router()
            .oneshot(
                Request::builder()
                    .uri("/api/phi/agents")
                    .header(super::super::SESSION_HEADER, server.session_token())
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_json: Value =
            serde_json::from_slice(&to_bytes(list_resp.into_body(), 1024 * 1024).await.unwrap())
                .unwrap();
        assert_eq!(list_json["total"], 2);
        assert_eq!(list_json["completed"], 1);
        assert_eq!(list_json["caveated"], 1);
        assert_eq!(list_json["warning_rows"], 1);
        assert_eq!(
            list_json["signal_state"], "warning",
            "fleet containing a warning member must never collapse into observed_signals: {list_json}"
        );
        assert_eq!(list_json["health"], "warning");

        // 2. Direct unit check on `snapshot_token_accounting_complete` & `summarize_supervisor_fleet_signal_state`:
        //    even if `token_accounting_complete` defaulted to `true`, missing `total_tokens == 0`
        //    with positive `prompt_tokens` + `completion_tokens` marks token accounting incomplete
        //    (`false`) and downgrades fleet signal state to `"degraded"`.
        let mut clean_snap = server
            .run_supervisor()
            .status_detailed(&clean_id)
            .await
            .expect("clean snapshot");
        clean_snap.prompt_tokens = 120;
        clean_snap.completion_tokens = 30;
        clean_snap.total_tokens = 150;
        clean_snap.token_accounting_complete = true;
        assert!(snapshot_token_accounting_complete(&clean_snap));

        let mut missing_total_snap = clean_snap.clone();
        missing_total_snap.total_tokens = 0;
        assert!(
            !snapshot_token_accounting_complete(&missing_total_snap),
            "missing total_tokens alongside prompt+completion must mark token accounting incomplete"
        );
        assert_eq!(
            classify_subagent_row_signal_state(&missing_total_snap, false),
            "degraded"
        );
        assert_eq!(
            summarize_supervisor_fleet_signal_state(&[clean_snap, missing_total_snap]),
            "degraded"
        );
    }
}
