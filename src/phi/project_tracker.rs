//! Phi time & project management tracker (`Project -> Milestone -> TrackedTask -> LinkedRun`).
//!
//! Enforces `AGENTS.md` Rules 3 & 4:
//! - Four-state honest progress (`Verified`, `Caveated`, `InFlight`, `Blocked`).
//!   `Caveated` tasks NEVER count toward `verified_pct`.
//! - Measured wall-clock breakdown (`active_compute_secs`, `human_wait_secs`,
//!   `self_heal_secs`) and timebox checkpoints (`50%`, `80%`, `overrun`).
//! - Empirical ETA (`compute_empirical_eta_secs`) returns `None` (`"unmeasured"`)
//!   until `verified_count >= 1`.
//! - Atomic `O_NOFOLLOW` JSON persistence (`.selfware/phi_projects.json`) via
//!   `open_parent_dir_fd` on Unix, rejecting symlinks and hardlinks (`nlink != 1`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::supervision::run_supervisor::{CascadeTier, RunId, RunStatus};
use crate::token_count::estimate_content_tokens;

/// Schema version for `.selfware/phi_projects.json`.
pub const PROJECT_STORE_VERSION: u32 = 1;

/// Default workspace-relative store path.
pub const DEFAULT_PROJECT_STORE_REL_PATH: &str = ".selfware/phi_projects.json";

/// Default workspace-relative advisory lock path serializing `ProjectTracker` read-modify-write updates.
pub const DEFAULT_PROJECT_LOCK_REL_PATH: &str = ".selfware/phi/projects.lock";

/// Maximum project tracker store file size (4 MiB).
pub const MAX_PROJECT_STORE_BYTES: u64 = 4 * 1024 * 1024;

/// Task priority tier used for `PhiProjectPolicy` cascade routing and P0 freeze gates.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskPriority {
    P0,
    #[default]
    Normal,
    Triage,
}

impl TaskPriority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::P0 => "p0",
            Self::Normal => "normal",
            Self::Triage => "triage",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "p0" | "critical" | "high" => Some(Self::P0),
            "normal" | "p1" | "medium" => Some(Self::Normal),
            "triage" | "p2" | "low" => Some(Self::Triage),
            _ => None,
        }
    }
}

impl fmt::Display for TaskPriority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Four-state honest progress classification for a [`TrackedTask`] (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskProgressState {
    /// Completed cleanly and all configured Definition-of-Done gates are green.
    Verified,
    /// Finished with caveat (`RunStatus::CompletedWithCaveat` or partial coverage);
    /// NEVER counts toward `verified_pct`.
    Caveated,
    /// Active `RunSupervisor` run or scheduled work in progress.
    #[default]
    InFlight,
    /// `FROST` engine crash, pending R4 human approval, safety block, or timebox overrun.
    Blocked,
}

impl TaskProgressState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Caveated => "caveated",
            Self::InFlight => "in_flight",
            Self::Blocked => "blocked",
        }
    }
}

impl fmt::Display for TaskProgressState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Link between a [`TrackedTask`] and a `RunSupervisor` run, checkpoint, or commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedRun {
    #[serde(default)]
    pub run_id: Option<RunId>,
    #[serde(default)]
    pub checkpoint_id: Option<String>,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub tier: Option<CascadeTier>,
    #[serde(default)]
    pub status: Option<RunStatus>,
    #[serde(default)]
    pub caveat: Option<String>,
    #[serde(default)]
    pub token_count: u64,
    pub linked_at: DateTime<Utc>,
}

impl LinkedRun {
    pub fn from_run(run_id: RunId) -> Self {
        Self {
            run_id: Some(run_id),
            checkpoint_id: None,
            commit_sha: None,
            role: None,
            tier: None,
            status: Some(RunStatus::Running),
            caveat: None,
            token_count: 0,
            linked_at: Utc::now(),
        }
    }
}

/// Measured wall-clock breakdown and timebox checkpoints for a [`TrackedTask`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TaskTimeLedger {
    /// Measured LLM inference + tool execution wall time (seconds).
    #[serde(default)]
    pub active_compute_secs: u64,
    /// Measured time blocked on R4 / `ask_user` / confirmation (seconds).
    #[serde(default)]
    pub human_wait_secs: u64,
    /// Measured retries, compaction, backoff, and failover time (seconds).
    #[serde(default)]
    pub self_heal_secs: u64,
    /// Optional task timebox budget (seconds).
    #[serde(default)]
    pub timebox_secs: Option<u64>,
    #[serde(default)]
    pub checkpoint_50_evaluated: bool,
    #[serde(default)]
    pub checkpoint_80_evaluated: bool,
    #[serde(default)]
    pub overrun: bool,
}

impl TaskTimeLedger {
    /// Active compute + self-heal seconds (excludes human wait when evaluating ETA & compute timebox).
    pub const fn compute_and_heal_secs(&self) -> u64 {
        self.active_compute_secs.saturating_add(self.self_heal_secs)
    }

    /// Total attributed wall-clock seconds across compute, self-heal, and human wait.
    pub const fn total_attributed_secs(&self) -> u64 {
        self.active_compute_secs
            .saturating_add(self.human_wait_secs)
            .saturating_add(self.self_heal_secs)
    }

    /// Fraction of `timebox_secs` consumed by `active_compute_secs + self_heal_secs` (percentage `0.0..`).
    pub fn timebox_pct(&self, fallback_timebox_secs: Option<u64>) -> Option<f64> {
        let tb = self.timebox_secs.or(fallback_timebox_secs)?;
        if tb == 0 {
            return None;
        }
        Some((self.compute_and_heal_secs() as f64 / tb as f64) * 100.0)
    }
}

/// Definition-of-Done verification evidence attached to a [`TrackedTask`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TaskDodState {
    #[serde(default)]
    pub clean_success: bool,
    #[serde(default)]
    pub test_pass: bool,
    #[serde(default)]
    pub unresolved_ledger_obligations: usize,
    #[serde(default)]
    pub unverified_taint_blockers: usize,
    #[serde(default)]
    pub unmetered_tokens: bool,
}

impl TaskDodState {
    /// True only when every Definition-of-Done condition is satisfied:
    /// `clean_success && test_pass && unresolved_ledger_obligations == 0 && unverified_taint_blockers == 0 && !unmetered_tokens`.
    pub const fn all_satisfied(&self) -> bool {
        self.clean_success
            && self.test_pass
            && self.unresolved_ledger_obligations == 0
            && self.unverified_taint_blockers == 0
            && !self.unmetered_tokens
    }
}

/// A tracked unit of work within a [`Milestone`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub priority: TaskPriority,
    #[serde(default)]
    pub state: TaskProgressState,
    #[serde(default)]
    pub time_ledger: TaskTimeLedger,
    #[serde(default)]
    pub dod: TaskDodState,
    #[serde(default)]
    pub linked_runs: Vec<LinkedRun>,
    /// Measured count of workspace file edits landed during this task.
    #[serde(default)]
    pub workspace_edit_delta: u64,
    /// Measured count of test executions landed during this task.
    #[serde(default)]
    pub test_delta: u64,
    #[serde(default)]
    pub caveat_reason: Option<String>,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl TrackedTask {
    pub fn new(id: impl Into<String>, title: impl Into<String>, priority: TaskPriority) -> Self {
        let now = Utc::now();
        Self {
            id: id.into(),
            title: title.into(),
            priority,
            state: TaskProgressState::InFlight,
            time_ledger: TaskTimeLedger::default(),
            dod: TaskDodState::default(),
            linked_runs: Vec::new(),
            workspace_edit_delta: 0,
            test_delta: 0,
            caveat_reason: None,
            blocked_reason: None,
            notes: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn with_timebox_secs(mut self, secs: u64) -> Self {
        self.time_ledger.timebox_secs = Some(secs);
        self
    }

    /// True if any workspace edit or test run has occurred since task start.
    pub const fn has_workspace_progress(&self) -> bool {
        self.workspace_edit_delta > 0 || self.test_delta > 0
    }

    /// Record text token consumption through `crate::token_count::estimate_content_tokens`.
    pub fn measure_and_record_tokens(&mut self, text: &str) -> u64 {
        let tokens = estimate_content_tokens(text) as u64;
        if let Some(last) = self.linked_runs.last_mut() {
            last.token_count = last.token_count.saturating_add(tokens);
        }
        tokens
    }
}

/// A milestone grouping [`TrackedTask`] items with an optional UTC deadline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub deadline_utc: Option<DateTime<Utc>>,
    #[serde(default)]
    pub tasks: Vec<TrackedTask>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Milestone {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: id.into(),
            title: title.into(),
            deadline_utc: None,
            tasks: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn breakdown(&self) -> ProgressBreakdown {
        let refs: Vec<&TrackedTask> = self.tasks.iter().collect();
        ProgressBreakdown::from_tasks(&refs)
    }
}

/// Top-level tracked project containing [`Milestone`] entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub workspace_root: Option<PathBuf>,
    #[serde(default)]
    pub milestones: Vec<Milestone>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Project {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            id: id.into(),
            name: name.into(),
            description: None,
            workspace_root: None,
            milestones: Vec::new(),
            created_at: now,
            updated_at: now,
        }
    }

    pub fn all_tasks(&self) -> Vec<&TrackedTask> {
        self.milestones
            .iter()
            .flat_map(|m| m.tasks.iter())
            .collect()
    }

    pub fn breakdown(&self) -> ProgressBreakdown {
        let refs = self.all_tasks();
        ProgressBreakdown::from_tasks(&refs)
    }
}

/// Honest 4-state progress & measured time breakdown (`AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressBreakdown {
    pub total_tasks: usize,
    pub verified_count: usize,
    pub caveated_count: usize,
    pub in_flight_count: usize,
    pub blocked_count: usize,
    /// Strictly `verified_count / total_tasks * 100.0`; `Caveated` NEVER increments this.
    pub verified_pct: f64,
    pub caveated_pct: f64,
    pub in_flight_pct: f64,
    pub blocked_pct: f64,
    pub active_compute_secs: u64,
    pub human_wait_secs: u64,
    pub self_heal_secs: u64,
    pub empirical_eta_secs: Option<u64>,
    pub eta_display: String,
}

impl ProgressBreakdown {
    pub fn from_tasks(tasks: &[&TrackedTask]) -> Self {
        let total_tasks = tasks.len();
        let mut verified_count = 0usize;
        let mut caveated_count = 0usize;
        let mut in_flight_count = 0usize;
        let mut blocked_count = 0usize;
        let mut active_compute_secs = 0u64;
        let mut human_wait_secs = 0u64;
        let mut self_heal_secs = 0u64;

        for t in tasks {
            match t.state {
                TaskProgressState::Verified => verified_count += 1,
                TaskProgressState::Caveated => caveated_count += 1,
                TaskProgressState::InFlight => in_flight_count += 1,
                TaskProgressState::Blocked => blocked_count += 1,
            }
            active_compute_secs =
                active_compute_secs.saturating_add(t.time_ledger.active_compute_secs);
            human_wait_secs = human_wait_secs.saturating_add(t.time_ledger.human_wait_secs);
            self_heal_secs = self_heal_secs.saturating_add(t.time_ledger.self_heal_secs);
        }

        let (verified_pct, caveated_pct, in_flight_pct, blocked_pct) = if total_tasks == 0 {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            let denom = total_tasks as f64;
            (
                (verified_count as f64 / denom) * 100.0,
                (caveated_count as f64 / denom) * 100.0,
                (in_flight_count as f64 / denom) * 100.0,
                (blocked_count as f64 / denom) * 100.0,
            )
        };

        let empirical_eta_secs = compute_empirical_eta_secs(tasks);
        let eta_display = match empirical_eta_secs {
            Some(secs) => format_duration_secs(secs),
            None => "unmeasured".to_string(),
        };

        Self {
            total_tasks,
            verified_count,
            caveated_count,
            in_flight_count,
            blocked_count,
            verified_pct,
            caveated_pct,
            in_flight_pct,
            blocked_pct,
            active_compute_secs,
            human_wait_secs,
            self_heal_secs,
            empirical_eta_secs,
            eta_display,
        }
    }
}

/// Compute empirical ETA strictly as:
/// `mean(active_compute_secs + self_heal_secs of Verified tasks) * remaining_unverified_tasks`.
///
/// Explicitly returns `None` (`"unmeasured"`) until `verified_count >= 1` (`AGENTS.md` Rule 4).
pub fn compute_empirical_eta_secs(tasks: &[&TrackedTask]) -> Option<u64> {
    let mut verified_sum: u128 = 0;
    let mut verified_count: u128 = 0;
    let mut remaining_unverified: u128 = 0;

    for task in tasks {
        if task.state == TaskProgressState::Verified {
            verified_count += 1;
            verified_sum += task.time_ledger.compute_and_heal_secs() as u128;
        } else {
            remaining_unverified += 1;
        }
    }

    if verified_count == 0 {
        return None;
    }
    if remaining_unverified == 0 {
        return Some(0);
    }

    let mean_secs = verified_sum as f64 / verified_count as f64;
    let eta = (mean_secs * remaining_unverified as f64).round();
    if !eta.is_finite() || eta <= 0.0 {
        Some(0)
    } else if eta >= u64::MAX as f64 {
        Some(u64::MAX)
    } else {
        Some(eta as u64)
    }
}

pub fn format_duration_secs(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h{:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

/// Persistence error for `.selfware/phi_projects.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectStoreError {
    Safety { code: String, message: String },
    Invalid { message: String },
}

impl ProjectStoreError {
    pub fn safety(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Safety {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid {
            message: message.into(),
        }
    }

    pub fn is_safety(&self) -> bool {
        matches!(self, Self::Safety { .. })
    }
}

impl fmt::Display for ProjectStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Safety { code, message } => write!(f, "safety[{code}]: {message}"),
            Self::Invalid { message } => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ProjectStoreError {}

/// In-memory & persisted store of Phi tracked projects, milestones, and tasks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectTracker {
    #[serde(default = "default_store_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub projects: Vec<Project>,
    /// Set by `PhiPolicyEnforcer` when a milestone hits the 80% timebox checkpoint
    /// with `< 50%` verified tasks.
    #[serde(default)]
    pub non_p0_spawns_frozen: bool,
}

fn default_store_version() -> u32 {
    PROJECT_STORE_VERSION
}

impl Default for ProjectTracker {
    fn default() -> Self {
        Self {
            schema_version: PROJECT_STORE_VERSION,
            projects: Vec::new(),
            non_p0_spawns_frozen: false,
        }
    }
}

impl ProjectTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn default_store_path(workspace_root: &Path) -> PathBuf {
        workspace_root.join(DEFAULT_PROJECT_STORE_REL_PATH)
    }

    pub fn default_lock_path(workspace_root: &Path) -> PathBuf {
        workspace_root.join(DEFAULT_PROJECT_LOCK_REL_PATH)
    }

    pub fn create_project(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        description: Option<String>,
        workspace_root: Option<PathBuf>,
    ) -> Result<&mut Project, String> {
        let id_str = id.into();
        if id_str.trim().is_empty() {
            return Err("Project id must not be empty".to_string());
        }
        if self.projects.iter().any(|p| p.id == id_str) {
            return Err(format!("Project '{id_str}' already exists"));
        }
        let mut proj = Project::new(id_str, name);
        proj.description = description;
        proj.workspace_root = workspace_root;
        self.projects.push(proj);
        Ok(self.projects.last_mut().expect("just pushed project"))
    }

    pub fn get_project(&self, project_id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == project_id)
    }

    pub fn get_project_mut(&mut self, project_id: &str) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == project_id)
    }

    pub fn add_milestone(
        &mut self,
        project_id: &str,
        milestone_id: impl Into<String>,
        title: impl Into<String>,
        deadline_utc: Option<DateTime<Utc>>,
    ) -> Result<&mut Milestone, String> {
        let ms_id = milestone_id.into();
        if ms_id.trim().is_empty() {
            return Err("Milestone id must not be empty".to_string());
        }
        let project = self
            .get_project_mut(project_id)
            .ok_or_else(|| format!("Unknown project '{project_id}'"))?;
        if project.milestones.iter().any(|m| m.id == ms_id) {
            return Err(format!(
                "Milestone '{ms_id}' already exists in project '{project_id}'"
            ));
        }
        let mut ms = Milestone::new(ms_id, title);
        ms.deadline_utc = deadline_utc;
        project.updated_at = Utc::now();
        project.milestones.push(ms);
        Ok(project
            .milestones
            .last_mut()
            .expect("just pushed milestone"))
    }

    pub fn add_task(
        &mut self,
        project_id: &str,
        milestone_id: &str,
        task: TrackedTask,
    ) -> Result<&mut TrackedTask, String> {
        if task.id.trim().is_empty() {
            return Err("Task id must not be empty".to_string());
        }
        if self.find_task(&task.id).is_some() {
            return Err(format!("Task '{}' already exists", task.id));
        }
        let project = self
            .get_project_mut(project_id)
            .ok_or_else(|| format!("Unknown project '{project_id}'"))?;
        let milestone = project
            .milestones
            .iter_mut()
            .find(|m| m.id == milestone_id)
            .ok_or_else(|| format!("Unknown milestone '{milestone_id}' in '{project_id}'"))?;
        let now = Utc::now();
        project.updated_at = now;
        milestone.updated_at = now;
        milestone.tasks.push(task);
        Ok(milestone.tasks.last_mut().expect("just pushed task"))
    }

    pub fn find_task(&self, task_id: &str) -> Option<&TrackedTask> {
        self.projects
            .iter()
            .flat_map(|p| p.milestones.iter())
            .flat_map(|m| m.tasks.iter())
            .find(|t| t.id == task_id)
    }

    pub fn find_task_mut(&mut self, task_id: &str) -> Option<&mut TrackedTask> {
        self.projects
            .iter_mut()
            .flat_map(|p| p.milestones.iter_mut())
            .flat_map(|m| m.tasks.iter_mut())
            .find(|t| t.id == task_id)
    }

    pub fn link_run(&mut self, task_id: &str, run: LinkedRun) -> Result<(), String> {
        let task = self
            .find_task_mut(task_id)
            .ok_or_else(|| format!("Unknown task '{task_id}'"))?;
        if let Some(status) = run.status {
            match status {
                RunStatus::CompletedWithCaveat => {
                    task.state = TaskProgressState::Caveated;
                    if let Some(ref cav) = run.caveat {
                        task.caveat_reason = Some(cav.clone());
                    }
                }
                RunStatus::Failed | RunStatus::Aborted => {
                    task.state = TaskProgressState::Blocked;
                    if task.blocked_reason.is_none() {
                        task.blocked_reason = Some(format!("run settled as {}", status.as_str()));
                    }
                }
                RunStatus::Running | RunStatus::Paused => {
                    if task.state != TaskProgressState::Blocked {
                        task.state = TaskProgressState::InFlight;
                    }
                }
                RunStatus::Completed => {
                    // Never transition directly to `TaskProgressState::Verified` here!
                    // Leave a completed run as `InFlight` (or `Caveated` if basic
                    // `clean_success`/`test_pass` booleans are false) until
                    // `PhiProjectPolicy::check_dod_for_verified` validates all DoD
                    // obligations (unresolved ledger obligations, session/unverified
                    // taint, and metered tokens) during policy enforcement.
                    if task.state == TaskProgressState::InFlight
                        && (!task.dod.clean_success || !task.dod.test_pass)
                    {
                        task.state = TaskProgressState::Caveated;
                        if task.caveat_reason.is_none() {
                            let mut reasons = Vec::new();
                            if !task.dod.clean_success {
                                reasons.push("clean_success=false".to_string());
                            }
                            if !task.dod.test_pass {
                                reasons.push("test_pass=false".to_string());
                            }
                            task.caveat_reason = Some(reasons.join("; "));
                        }
                    }
                }
            }
        }
        task.linked_runs.push(run);
        task.updated_at = Utc::now();
        Ok(())
    }

    pub fn record_active_compute(&mut self, task_id: &str, secs: u64) -> Result<(), String> {
        let task = self
            .find_task_mut(task_id)
            .ok_or_else(|| format!("Unknown task '{task_id}'"))?;
        task.time_ledger.active_compute_secs =
            task.time_ledger.active_compute_secs.saturating_add(secs);
        if let Some(tb) = task.time_ledger.timebox_secs {
            if tb > 0 && task.time_ledger.compute_and_heal_secs() > tb {
                task.time_ledger.overrun = true;
            }
        }
        task.updated_at = Utc::now();
        Ok(())
    }

    pub fn record_human_wait(&mut self, task_id: &str, secs: u64) -> Result<(), String> {
        let task = self
            .find_task_mut(task_id)
            .ok_or_else(|| format!("Unknown task '{task_id}'"))?;
        task.time_ledger.human_wait_secs = task.time_ledger.human_wait_secs.saturating_add(secs);
        task.updated_at = Utc::now();
        Ok(())
    }

    pub fn record_self_heal(&mut self, task_id: &str, secs: u64) -> Result<(), String> {
        let task = self
            .find_task_mut(task_id)
            .ok_or_else(|| format!("Unknown task '{task_id}'"))?;
        task.time_ledger.self_heal_secs = task.time_ledger.self_heal_secs.saturating_add(secs);
        if let Some(tb) = task.time_ledger.timebox_secs {
            if tb > 0 && task.time_ledger.compute_and_heal_secs() > tb {
                task.time_ledger.overrun = true;
            }
        }
        task.updated_at = Utc::now();
        Ok(())
    }

    pub fn record_workspace_progress(
        &mut self,
        task_id: &str,
        edits: u64,
        tests: u64,
    ) -> Result<(), String> {
        let task = self
            .find_task_mut(task_id)
            .ok_or_else(|| format!("Unknown task '{task_id}'"))?;
        task.workspace_edit_delta = task.workspace_edit_delta.saturating_add(edits);
        task.test_delta = task.test_delta.saturating_add(tests);
        task.updated_at = Utc::now();
        Ok(())
    }

    /// Overall breakdown across all tracked projects.
    pub fn overall_breakdown(&self) -> ProgressBreakdown {
        let tasks: Vec<&TrackedTask> = self
            .projects
            .iter()
            .flat_map(|p| p.milestones.iter())
            .flat_map(|m| m.tasks.iter())
            .collect();
        ProgressBreakdown::from_tasks(&tasks)
    }

    pub fn project_breakdown(&self, project_id: &str) -> Option<ProgressBreakdown> {
        self.get_project(project_id).map(Project::breakdown)
    }

    pub fn milestone_breakdown(
        &self,
        project_id: &str,
        milestone_id: &str,
    ) -> Option<ProgressBreakdown> {
        self.get_project(project_id)
            .and_then(|p| p.milestones.iter().find(|m| m.id == milestone_id))
            .map(Milestone::breakdown)
    }

    /// Execute `f` while holding an exclusive operation-level lock for `workspace_root`
    /// combining a process-wide per-workspace `Mutex` and a Unix `flock(LOCK_EX)` on
    /// `<workspace_root>/.selfware/phi/projects.lock` (`O_NOFOLLOW`, `0o600`, `nlink == 1`).
    ///
    /// Reentrant on the current thread so nested `save_for_workspace` calls inside `f`
    /// never deadlock or prematurely release the outer advisory lock.
    pub fn with_exclusive_store_lock<T, F>(
        workspace_root: &Path,
        f: F,
    ) -> Result<T, ProjectStoreError>
    where
        F: FnOnce() -> Result<T, ProjectStoreError>,
    {
        let lock_path = Self::default_lock_path(workspace_root);
        with_exclusive_lock_path(&lock_path, f)
    }

    /// Perform an atomic serialized read-modify-write update on
    /// `<workspace_root>/.selfware/phi_projects.json` under [`Self::with_exclusive_store_lock`].
    pub fn update_for_workspace<T, F>(
        workspace_root: &Path,
        mutate: F,
    ) -> Result<(Self, T), ProjectStoreError>
    where
        F: FnOnce(&mut Self) -> Result<T, ProjectStoreError>,
    {
        Self::with_exclusive_store_lock(workspace_root, || {
            let mut tracker = Self::load_for_workspace(workspace_root)?;
            let out = mutate(&mut tracker)?;
            tracker.save_for_workspace(workspace_root)?;
            Ok((tracker, out))
        })
    }

    /// Load tracker from `<workspace_root>/.selfware/phi_projects.json` using
    /// `O_NOFOLLOW` + regular-file + `nlink == 1` validation.
    pub fn load_for_workspace(workspace_root: &Path) -> Result<Self, ProjectStoreError> {
        Self::load_from_path(&Self::default_store_path(workspace_root))
    }

    /// Save tracker to `<workspace_root>/.selfware/phi_projects.json` atomically
    /// with `O_NOFOLLOW` parent pinning under [`Self::with_exclusive_store_lock`].
    pub fn save_for_workspace(&self, workspace_root: &Path) -> Result<(), ProjectStoreError> {
        Self::with_exclusive_store_lock(workspace_root, || {
            self.save_to_path(&Self::default_store_path(workspace_root))
        })
    }

    /// Load tracker from `store_path` with strict symlink, hardlink (`nlink != 1`),
    /// and size cap enforcement. Missing file returns `Ok(ProjectTracker::default())`.
    pub fn load_from_path(store_path: &Path) -> Result<Self, ProjectStoreError> {
        validate_store_path_lexically(store_path)?;

        let file = match open_store_read_nofollow(store_path)? {
            Some(f) => f,
            None => return Ok(Self::default()),
        };

        let mut buf = Vec::new();
        file.take(MAX_PROJECT_STORE_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| {
                ProjectStoreError::invalid(format!(
                    "Failed to read project store '{}': {e}",
                    store_path.display()
                ))
            })?;
        if buf.len() as u64 > MAX_PROJECT_STORE_BYTES {
            return Err(ProjectStoreError::invalid(format!(
                "Project store '{}' exceeds {} byte cap",
                store_path.display(),
                MAX_PROJECT_STORE_BYTES
            )));
        }

        let text = String::from_utf8(buf).map_err(|_| {
            ProjectStoreError::invalid(format!(
                "Project store '{}' is not valid UTF-8",
                store_path.display()
            ))
        })?;
        if text.trim().is_empty() {
            return Err(ProjectStoreError::invalid(format!(
                "Project store '{}' is empty",
                store_path.display()
            )));
        }
        let parsed: Self = serde_json::from_str(&text).map_err(|e| {
            ProjectStoreError::invalid(format!(
                "Invalid JSON in project store '{}': {e}",
                store_path.display()
            ))
        })?;
        if parsed.schema_version != PROJECT_STORE_VERSION {
            return Err(ProjectStoreError::invalid(format!(
                "Unsupported project store schema_version {} (expected {})",
                parsed.schema_version, PROJECT_STORE_VERSION
            )));
        }
        Ok(parsed)
    }

    /// Atomically persist tracker to `store_path` using `open_parent_dir_fd` +
    /// `O_CREAT | O_EXCL | O_NOFOLLOW` + `sync_all` + `renameat` on Unix,
    /// rejecting symlinks and hardlinks and serializing via the store's `.lock` file.
    pub fn save_to_path(&self, store_path: &Path) -> Result<(), ProjectStoreError> {
        validate_store_path_lexically(store_path)?;
        if self.schema_version != PROJECT_STORE_VERSION {
            return Err(ProjectStoreError::invalid(format!(
                "Refused saving unsupported project store schema_version {}",
                self.schema_version
            )));
        }

        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| {
            ProjectStoreError::invalid(format!("Failed to serialize project store: {e}"))
        })?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_PROJECT_STORE_BYTES {
            return Err(ProjectStoreError::invalid(format!(
                "Serialized project store exceeds {} byte cap",
                MAX_PROJECT_STORE_BYTES
            )));
        }

        let lock_path = derive_lock_path_for_store(store_path);
        with_exclusive_lock_path(&lock_path, || {
            write_store_atomically_nofollow(store_path, &bytes)
        })
    }

    /// Render a concise human-readable summary of all tracked projects,
    /// showing the 4-state honest progress split, measured time ledger, and empirical ETA.
    pub fn format_status(&self, project_filter: Option<&str>) -> String {
        let projects: Vec<&Project> = match project_filter {
            Some(id) => self.projects.iter().filter(|p| p.id == id).collect(),
            None => self.projects.iter().collect(),
        };
        if projects.is_empty() {
            return match project_filter {
                Some(id) => format!("No tracked project with id '{id}'."),
                None => "No Phi projects tracked yet. Use `/project add <name>` or `selfware phi project add <name>`.".to_string(),
            };
        }

        let mut lines = Vec::new();
        if self.non_p0_spawns_frozen {
            lines.push("POLICY ALERT: non-P0 agent spawns are FROZEN (80% timebox checkpoint < 50% verified).".to_string());
        }

        for proj in projects {
            let pb = proj.breakdown();
            lines.push(format!(
                "Project: {} ({}) · tasks={} · verified={:.1}% ({}/{}) · caveated={:.1}% ({}) · in_flight={:.1}% ({}) · blocked={:.1}% ({}) · ETA={}",
                proj.name,
                proj.id,
                pb.total_tasks,
                pb.verified_pct,
                pb.verified_count,
                pb.total_tasks,
                pb.caveated_pct,
                pb.caveated_count,
                pb.in_flight_pct,
                pb.in_flight_count,
                pb.blocked_pct,
                pb.blocked_count,
                pb.eta_display,
            ));
            lines.push(format!(
                "  Time Ledger: compute={} · human_wait={} · self_heal={}",
                format_duration_secs(pb.active_compute_secs),
                format_duration_secs(pb.human_wait_secs),
                format_duration_secs(pb.self_heal_secs),
            ));
            for ms in &proj.milestones {
                let mb = ms.breakdown();
                let dl = ms
                    .deadline_utc
                    .map(|d| format!(" · deadline={}", d.to_rfc3339()))
                    .unwrap_or_default();
                lines.push(format!(
                    "  Milestone [{}] {}: verified={:.1}% ({}/{}) · caveated={} · in_flight={} · blocked={} · ETA={}{}",
                    ms.id,
                    ms.title,
                    mb.verified_pct,
                    mb.verified_count,
                    mb.total_tasks,
                    mb.caveated_count,
                    mb.in_flight_count,
                    mb.blocked_count,
                    mb.eta_display,
                    dl
                ));
                for task in &ms.tasks {
                    let tb_note = task
                        .time_ledger
                        .timebox_secs
                        .map(|tb| format!(" / timebox={}", format_duration_secs(tb)))
                        .unwrap_or_default();
                    let overrun_tag = if task.time_ledger.overrun {
                        " [OVERRUN]"
                    } else {
                        ""
                    };
                    let cav_tag = task
                        .caveat_reason
                        .as_deref()
                        .map(|r| format!(" (caveat: {r})"))
                        .unwrap_or_default();
                    let blk_tag = task
                        .blocked_reason
                        .as_deref()
                        .map(|r| format!(" (blocked: {r})"))
                        .unwrap_or_default();
                    lines.push(format!(
                        "    - [{} | {}] {} ({}) · compute={} wait={} heal={}{}{}{}{}",
                        task.priority,
                        task.state,
                        task.title,
                        task.id,
                        format_duration_secs(task.time_ledger.active_compute_secs),
                        format_duration_secs(task.time_ledger.human_wait_secs),
                        format_duration_secs(task.time_ledger.self_heal_secs),
                        tb_note,
                        overrun_tag,
                        cav_tag,
                        blk_tag,
                    ));
                }
            }
        }
        lines.join("\n")
    }
}

fn validate_store_path_lexically(path: &Path) -> Result<(), ProjectStoreError> {
    let raw = path.to_string_lossy();
    if raw.trim().is_empty() {
        return Err(ProjectStoreError::invalid("Store path must not be empty"));
    }
    if raw.chars().any(|c| c.is_control() || c == '\0') {
        return Err(ProjectStoreError::safety(
            "unsafe_store_path",
            format!("Store path '{raw}' contains control characters"),
        ));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(ProjectStoreError::safety(
            "path_traversal_blocked",
            format!("Store path '{raw}' must not contain `..` traversal"),
        ));
    }
    Ok(())
}

#[cfg(windows)]
fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

#[cfg(not(windows))]
fn is_symlink_or_reparse_point(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn is_verified_macos_root_alias_target(dir: &Path, link_target: &Path) -> bool {
    (dir == Path::new("/var") && link_target == Path::new("private/var"))
        || (dir == Path::new("/tmp") && link_target == Path::new("private/tmp"))
        || (dir == Path::new("/etc") && link_target == Path::new("private/etc"))
}

fn is_macos_root_system_alias(dir: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        if dir == Path::new("/var") || dir == Path::new("/tmp") || dir == Path::new("/etc") {
            return std::fs::read_link(dir)
                .ok()
                .is_some_and(|target| is_verified_macos_root_alias_target(dir, &target));
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (
            dir,
            is_verified_macos_root_alias_target as fn(&Path, &Path) -> bool,
        );
        false
    }
}

fn resolve_verified_store_path(store_path: &Path) -> Result<(PathBuf, PathBuf), ProjectStoreError> {
    let raw_abs = if store_path.is_absolute() {
        store_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| {
                ProjectStoreError::invalid(format!(
                    "Cannot resolve current directory for project store '{}': {e}",
                    store_path.display()
                ))
            })?
            .join(store_path)
    };
    let mut abs = PathBuf::new();
    for comp in raw_abs.components() {
        match comp {
            Component::Prefix(p) => abs.push(p.as_os_str()),
            Component::RootDir => abs.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(ProjectStoreError::safety(
                    "path_traversal_blocked",
                    format!(
                        "Store path '{}' must not contain `..` traversal",
                        store_path.display()
                    ),
                ));
            }
            Component::Normal(part) => abs.push(part),
        }
    }

    check_parent_chain_no_symlinks(&abs)?;

    let expected_real = if cfg!(target_os = "macos") {
        if let Ok(rest) = abs.strip_prefix("/var") {
            if is_macos_root_system_alias(Path::new("/var")) {
                Path::new("/private/var").join(rest)
            } else {
                abs.clone()
            }
        } else if let Ok(rest) = abs.strip_prefix("/tmp") {
            if is_macos_root_system_alias(Path::new("/tmp")) {
                Path::new("/private/tmp").join(rest)
            } else {
                abs.clone()
            }
        } else if let Ok(rest) = abs.strip_prefix("/etc") {
            if is_macos_root_system_alias(Path::new("/etc")) {
                Path::new("/private/etc").join(rest)
            } else {
                abs.clone()
            }
        } else {
            abs.clone()
        }
    } else {
        abs.clone()
    };

    Ok((abs, expected_real))
}

fn check_parent_chain_no_symlinks(store_path: &Path) -> Result<(), ProjectStoreError> {
    let mut cur_opt = store_path.parent();
    while let Some(ancestor) = cur_opt {
        if ancestor.as_os_str().is_empty() || ancestor == Path::new("/") {
            break;
        }
        if is_macos_root_system_alias(ancestor) {
            let meta = std::fs::metadata(ancestor).map_err(|e| {
                ProjectStoreError::invalid(format!(
                    "Cannot inspect project store parent '{}': {e}",
                    ancestor.display()
                ))
            })?;
            if !meta.is_dir() {
                return Err(ProjectStoreError::safety(
                    "non_dir_store_parent_blocked",
                    format!(
                        "Project store parent '{}' is not a directory",
                        ancestor.display()
                    ),
                ));
            }
            cur_opt = ancestor.parent();
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if is_symlink_or_reparse_point(&meta) {
                    return Err(ProjectStoreError::safety(
                        "symlink_store_parent_blocked",
                        format!(
                            "Refused symlinked project store parent '{}'",
                            ancestor.display()
                        ),
                    ));
                }
                if !meta.is_dir() {
                    return Err(ProjectStoreError::safety(
                        "non_dir_store_parent_blocked",
                        format!(
                            "Project store parent '{}' is not a directory",
                            ancestor.display()
                        ),
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ProjectStoreError::invalid(format!(
                    "Cannot inspect project store parent '{}': {e}",
                    ancestor.display()
                )));
            }
        }
        cur_opt = ancestor.parent();
    }
    Ok(())
}

#[cfg(unix)]
fn verify_pinned_store_path(
    expected_real: &Path,
    resolved_real: &Path,
) -> crate::errors::Result<()> {
    if resolved_real != expected_real {
        return Err(crate::errors::SelfwareError::Safety(
            crate::errors::SafetyError::BlockedPath {
                path: format!(
                    "resolved store path '{}' escaped verified prefix '{}'",
                    resolved_real.display(),
                    expected_real.display()
                ),
            },
        ));
    }
    Ok(())
}

#[cfg(unix)]
fn map_parent_dir_fd_error(
    target_path: &Path,
    err: crate::errors::SelfwareError,
) -> ProjectStoreError {
    match err {
        crate::errors::SelfwareError::Safety(_) => ProjectStoreError::safety(
            "parent_dir_fd_failed",
            format!(
                "Refused unsafe parent directory for '{}': {err}",
                target_path.display()
            ),
        ),
        other => ProjectStoreError::invalid(format!(
            "Failed to open or create parent directory for '{}': {other}",
            target_path.display()
        )),
    }
}

fn derive_lock_path_for_store(store_path: &Path) -> PathBuf {
    if store_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "phi_projects.json")
    {
        if let Some(parent) = store_path.parent() {
            if parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == ".selfware")
            {
                return parent.join("phi").join("projects.lock");
            }
        }
    }
    let file_label = store_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("projects");
    match store_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(format!(".{file_label}.lock")),
        _ => PathBuf::from(format!(".{file_label}.lock")),
    }
}

thread_local! {
    static HELD_PROJECT_STORE_LOCKS: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
}

struct ThreadLockReentrancyGuard {
    key: PathBuf,
}

impl Drop for ThreadLockReentrancyGuard {
    fn drop(&mut self) {
        HELD_PROJECT_STORE_LOCKS.with(|set| {
            set.borrow_mut().remove(&self.key);
        });
    }
}

fn process_project_store_mutex(
    canonical_lock_key: &Path,
) -> Result<Arc<Mutex<()>>, ProjectStoreError> {
    static PROCESS_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let registry = PROCESS_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = registry
        .lock()
        .map_err(|_| ProjectStoreError::invalid("Project store process lock registry poisoned"))?;
    Ok(Arc::clone(
        guard
            .entry(canonical_lock_key.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    ))
}

#[cfg(unix)]
struct ProjectFlockGuard {
    file: std::fs::File,
}

#[cfg(unix)]
impl Drop for ProjectFlockGuard {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        unsafe {
            let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn acquire_unix_project_flock(
    abs_lock_path: &Path,
    expected_real: &Path,
) -> Result<ProjectFlockGuard, ProjectStoreError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let (dir_fd, file_name) =
        crate::safety::path_validator::open_parent_dir_fd(abs_lock_path, true, &|real_target| {
            verify_pinned_store_path(expected_real, real_target)
        })
        .map_err(|e| map_parent_dir_fd_error(abs_lock_path, e))?;

    let c_lock = std::ffi::CString::new(file_name.as_bytes())
        .map_err(|e| ProjectStoreError::invalid(format!("Invalid lock filename: {e}")))?;

    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    let stat_rc = unsafe {
        libc::fstatat(
            dir_fd.as_raw_fd(),
            c_lock.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if stat_rc == 0 {
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(ProjectStoreError::safety(
                "symlink_lock_blocked",
                format!(
                    "Refused symlinked or non-regular project lock file '{}'",
                    abs_lock_path.display()
                ),
            ));
        }
        if st.st_nlink != 1 {
            return Err(ProjectStoreError::safety(
                "hardlink_lock_blocked",
                format!(
                    "Refused hard-linked project lock file '{}' (nlink={})",
                    abs_lock_path.display(),
                    st.st_nlink
                ),
            ));
        }
    } else {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(ProjectStoreError::invalid(format!(
                "Cannot inspect project lock file '{}': {err}",
                abs_lock_path.display()
            )));
        }
    }

    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_lock.as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(ProjectStoreError::safety(
                "symlink_lock_blocked",
                format!(
                    "Refused symlinked project lock file '{}'",
                    abs_lock_path.display()
                ),
            ));
        }
        return Err(ProjectStoreError::invalid(format!(
            "Failed to open project lock file '{}': {err}",
            abs_lock_path.display()
        )));
    }

    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(|e| {
        ProjectStoreError::invalid(format!(
            "Failed to stat project lock file '{}': {e}",
            abs_lock_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(ProjectStoreError::safety(
            "non_regular_lock_blocked",
            format!(
                "Refused non-regular project lock file '{}'",
                abs_lock_path.display()
            ),
        ));
    }
    if meta.nlink() != 1 {
        return Err(ProjectStoreError::safety(
            "hardlink_lock_blocked",
            format!(
                "Refused hard-linked project lock file '{}' (nlink={})",
                abs_lock_path.display(),
                meta.nlink()
            ),
        ));
    }

    let flock_rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    if flock_rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(ProjectStoreError::invalid(format!(
            "Failed to acquire flock(LOCK_EX) on '{}': {err}",
            abs_lock_path.display()
        )));
    }
    Ok(ProjectFlockGuard { file })
}

pub(crate) fn with_exclusive_lock_path<T, F>(lock_path: &Path, f: F) -> Result<T, ProjectStoreError>
where
    F: FnOnce() -> Result<T, ProjectStoreError>,
{
    validate_store_path_lexically(lock_path)?;
    let (abs_lock_path, expected_real) = resolve_verified_store_path(lock_path)?;

    let already_held = HELD_PROJECT_STORE_LOCKS.with(|set| set.borrow().contains(&expected_real));
    if already_held {
        return f();
    }

    let proc_mutex = process_project_store_mutex(&expected_real)?;
    let _proc_guard = proc_mutex
        .lock()
        .map_err(|_| ProjectStoreError::invalid("Project store process mutex poisoned"))?;

    #[cfg(unix)]
    let _flock_guard = acquire_unix_project_flock(&abs_lock_path, &expected_real)?;
    #[cfg(not(unix))]
    if let Some(parent) = abs_lock_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            ProjectStoreError::invalid(format!(
                "Failed to create lock directory '{}': {e}",
                parent.display()
            ))
        })?;
        check_parent_chain_no_symlinks(&abs_lock_path)?;
    }

    HELD_PROJECT_STORE_LOCKS.with(|set| {
        set.borrow_mut().insert(expected_real.clone());
    });
    let _reentrancy_guard = ThreadLockReentrancyGuard { key: expected_real };

    f()
}

#[cfg(unix)]
fn open_store_read_nofollow(store_path: &Path) -> Result<Option<std::fs::File>, ProjectStoreError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let (abs_store_path, expected_real) = resolve_verified_store_path(store_path)?;

    match std::fs::symlink_metadata(&abs_store_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ProjectStoreError::invalid(format!(
                "Cannot inspect project store '{}': {e}",
                store_path.display()
            )));
        }
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ProjectStoreError::safety(
                    "symlink_store_blocked",
                    format!("Refused symlinked project store '{}'", store_path.display()),
                ));
            }
            if !meta.file_type().is_file() {
                return Err(ProjectStoreError::safety(
                    "non_regular_store_blocked",
                    format!(
                        "Refused non-regular project store '{}'",
                        store_path.display()
                    ),
                ));
            }
            if meta.nlink() != 1 {
                return Err(ProjectStoreError::safety(
                    "hardlink_store_blocked",
                    format!(
                        "Refused hard-linked project store '{}' (nlink={})",
                        store_path.display(),
                        meta.nlink()
                    ),
                ));
            }
        }
    }

    let (dir_fd, file_name) =
        crate::safety::path_validator::open_parent_dir_fd(&abs_store_path, false, &|real_target| {
            verify_pinned_store_path(&expected_real, real_target)
        })
        .map_err(|e| map_parent_dir_fd_error(store_path, e))?;
    let cname = std::ffi::CString::new(file_name.as_bytes())
        .map_err(|e| ProjectStoreError::invalid(format!("Invalid store filename: {e}")))?;
    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            cname.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        if err.raw_os_error() == Some(libc::ELOOP) {
            return Err(ProjectStoreError::safety(
                "symlink_store_blocked",
                format!("Refused symlinked project store '{}'", store_path.display()),
            ));
        }
        return Err(ProjectStoreError::invalid(format!(
            "Failed to open project store '{}': {err}",
            store_path.display()
        )));
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(|e| {
        ProjectStoreError::invalid(format!(
            "Failed to stat opened project store '{}': {e}",
            store_path.display()
        ))
    })?;
    if !meta.file_type().is_file() {
        return Err(ProjectStoreError::safety(
            "non_regular_store_blocked",
            format!(
                "Refused non-regular project store '{}'",
                store_path.display()
            ),
        ));
    }
    if meta.nlink() != 1 {
        return Err(ProjectStoreError::safety(
            "hardlink_store_blocked",
            format!(
                "Refused hard-linked project store '{}' (nlink={})",
                store_path.display(),
                meta.nlink()
            ),
        ));
    }
    Ok(Some(file))
}

#[cfg(not(unix))]
fn open_store_read_nofollow(store_path: &Path) -> Result<Option<std::fs::File>, ProjectStoreError> {
    let (abs_store_path, _) = resolve_verified_store_path(store_path)?;
    match std::fs::symlink_metadata(&abs_store_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ProjectStoreError::invalid(format!(
                "Cannot inspect project store '{}': {e}",
                store_path.display()
            )));
        }
        Ok(meta) => {
            if is_symlink_or_reparse_point(&meta) || !meta.file_type().is_file() {
                return Err(ProjectStoreError::safety(
                    "symlink_store_blocked",
                    format!(
                        "Refused symlinked or non-regular project store '{}'",
                        store_path.display()
                    ),
                ));
            }
        }
    }
    let file = std::fs::File::open(&abs_store_path).map_err(|e| {
        ProjectStoreError::invalid(format!(
            "Failed to open project store '{}': {e}",
            store_path.display()
        ))
    })?;
    Ok(Some(file))
}

#[cfg(unix)]
fn write_store_atomically_nofollow(
    store_path: &Path,
    bytes: &[u8],
) -> Result<(), ProjectStoreError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;

    let (abs_store_path, expected_real) = resolve_verified_store_path(store_path)?;

    let (dir_fd, file_name) =
        crate::safety::path_validator::open_parent_dir_fd(&abs_store_path, true, &|real_target| {
            verify_pinned_store_path(&expected_real, real_target)
        })
        .map_err(|e| map_parent_dir_fd_error(store_path, e))?;

    let c_target = std::ffi::CString::new(file_name.as_bytes())
        .map_err(|e| ProjectStoreError::invalid(format!("Invalid store filename: {e}")))?;

    // Check existing destination via fstatat(AT_SYMLINK_NOFOLLOW) on pinned dir_fd.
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
        let fmt_bits = st.st_mode & libc::S_IFMT;
        if fmt_bits != libc::S_IFREG {
            return Err(ProjectStoreError::safety(
                "symlink_store_blocked",
                format!(
                    "Refused to overwrite symlinked or non-regular project store '{}'",
                    store_path.display()
                ),
            ));
        }
        if st.st_nlink != 1 {
            return Err(ProjectStoreError::safety(
                "hardlink_store_blocked",
                format!(
                    "Refused to overwrite hard-linked project store '{}' (nlink={})",
                    store_path.display(),
                    st.st_nlink
                ),
            ));
        }
    } else {
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(ProjectStoreError::invalid(format!(
                "Cannot inspect project store '{}': {err}",
                store_path.display()
            )));
        }
    }

    let tmp_name = format!(
        ".phi_projects.tmp.{}.{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let c_tmp = std::ffi::CString::new(tmp_name.as_bytes())
        .map_err(|e| ProjectStoreError::invalid(format!("Invalid temporary filename: {e}")))?;

    let fd = unsafe {
        libc::openat(
            dir_fd.as_raw_fd(),
            c_tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600,
        )
    };
    if fd < 0 {
        let err = std::io::Error::last_os_error();
        return Err(ProjectStoreError::invalid(format!(
            "Failed to create atomic temp file for '{}': {err}",
            store_path.display()
        )));
    }

    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let res = (|| -> Result<(), ProjectStoreError> {
        let meta = file.metadata().map_err(|e| {
            ProjectStoreError::invalid(format!("Failed to stat temporary store file: {e}"))
        })?;
        if !meta.file_type().is_file() || meta.nlink() != 1 {
            return Err(ProjectStoreError::safety(
                "unsafe_temp_file",
                "Temporary project store file has unexpected type or link count",
            ));
        }
        file.write_all(bytes).map_err(|e| {
            ProjectStoreError::invalid(format!("Failed to write project store: {e}"))
        })?;
        file.sync_all().map_err(|e| {
            ProjectStoreError::invalid(format!("Failed to sync project store: {e}"))
        })?;
        drop(file);
        if unsafe {
            libc::renameat(
                dir_fd.as_raw_fd(),
                c_tmp.as_ptr(),
                dir_fd.as_raw_fd(),
                c_target.as_ptr(),
            )
        } != 0
        {
            let err = std::io::Error::last_os_error();
            return Err(ProjectStoreError::invalid(format!(
                "Failed to publish project store '{}': {err}",
                store_path.display()
            )));
        }
        dir_fd.sync_all().map_err(|e| {
            ProjectStoreError::invalid(format!("Failed to sync project store directory: {e}"))
        })?;
        Ok(())
    })();

    if res.is_err() {
        unsafe {
            libc::unlinkat(dir_fd.as_raw_fd(), c_tmp.as_ptr(), 0);
        }
    }
    res
}

#[cfg(not(unix))]
fn write_store_atomically_nofollow(
    store_path: &Path,
    bytes: &[u8],
) -> Result<(), ProjectStoreError> {
    let (abs_store_path, _) = resolve_verified_store_path(store_path)?;
    if let Some(parent) = abs_store_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            ProjectStoreError::invalid(format!(
                "Failed to create directory '{}': {e}",
                parent.display()
            ))
        })?;
        // Re-verify parent chain after directory creation so no newly created or
        // pre-existing ancestor traversed a symlink or reparse point.
        check_parent_chain_no_symlinks(&abs_store_path)?;
    }
    crate::session::checkpoint::write_bytes_atomically(&abs_store_path, bytes, 0o600).map_err(|e| {
        ProjectStoreError::invalid(format!(
            "Failed to write project store '{}': {e}",
            store_path.display()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honest_progress_never_counts_caveated_toward_verified_pct() {
        let mut tracker = ProjectTracker::new();
        tracker
            .create_project("p1", "Core", None, None)
            .expect("create project");
        tracker
            .add_milestone("p1", "m1", "Alpha", None)
            .expect("add milestone");

        let mut t1 = TrackedTask::new("t1", "Verified task", TaskPriority::P0);
        t1.state = TaskProgressState::Verified;
        t1.time_ledger.active_compute_secs = 40;
        t1.time_ledger.self_heal_secs = 10;

        let mut t2 = TrackedTask::new("t2", "Caveated task", TaskPriority::Normal);
        t2.state = TaskProgressState::Caveated;
        t2.caveat_reason = Some("verification not run".to_string());

        let mut t3 = TrackedTask::new("t3", "In-flight task", TaskPriority::Normal);
        t3.state = TaskProgressState::InFlight;

        let mut t4 = TrackedTask::new("t4", "Blocked task", TaskPriority::Triage);
        t4.state = TaskProgressState::Blocked;

        tracker.add_task("p1", "m1", t1).unwrap();
        tracker.add_task("p1", "m1", t2).unwrap();
        tracker.add_task("p1", "m1", t3).unwrap();
        tracker.add_task("p1", "m1", t4).unwrap();

        let pb = tracker.project_breakdown("p1").unwrap();
        assert_eq!(pb.total_tasks, 4);
        assert_eq!(pb.verified_count, 1);
        assert_eq!(pb.caveated_count, 1);
        assert_eq!(pb.in_flight_count, 1);
        assert_eq!(pb.blocked_count, 1);
        assert!((pb.verified_pct - 25.0).abs() < 1e-6);
        assert!((pb.caveated_pct - 25.0).abs() < 1e-6);
        assert!((pb.in_flight_pct - 25.0).abs() < 1e-6);
        assert!((pb.blocked_pct - 25.0).abs() < 1e-6);
        // Mean of verified (40 + 10 = 50s) * 3 unverified tasks = 150s
        assert_eq!(pb.empirical_eta_secs, Some(150));
    }

    #[test]
    fn empirical_eta_is_unmeasured_until_at_least_one_verified_task() {
        let mut t1 = TrackedTask::new("t1", "Caveated only", TaskPriority::P0);
        t1.state = TaskProgressState::Caveated;
        t1.time_ledger.active_compute_secs = 100;

        let mut t2 = TrackedTask::new("t2", "In flight", TaskPriority::Normal);
        t2.state = TaskProgressState::InFlight;
        t2.time_ledger.active_compute_secs = 50;

        let refs = vec![&t1, &t2];
        assert_eq!(compute_empirical_eta_secs(&refs), None);
        let bd = ProgressBreakdown::from_tasks(&refs);
        assert_eq!(bd.eta_display, "unmeasured");
        assert_eq!(bd.verified_pct, 0.0);

        t1.state = TaskProgressState::Verified;
        t1.time_ledger.self_heal_secs = 20; // total 120s
        let refs2 = vec![&t1, &t2];
        assert_eq!(compute_empirical_eta_secs(&refs2), Some(120));
    }

    #[test]
    fn link_run_with_completed_with_caveat_marks_caveated_never_verified() {
        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();
        let mut t1 = TrackedTask::new("t1", "Patch parser", TaskPriority::Normal);
        t1.dod.clean_success = true;
        t1.dod.test_pass = true;
        tracker.add_task("p1", "m1", t1).unwrap();

        let mut run = LinkedRun::from_run(RunId(7));
        run.status = Some(RunStatus::CompletedWithCaveat);
        run.caveat = Some("unit tests skipped".to_string());
        tracker.link_run("t1", run).unwrap();

        let task = tracker.find_task("t1").unwrap();
        assert_eq!(task.state, TaskProgressState::Caveated);
        assert_eq!(task.caveat_reason.as_deref(), Some("unit tests skipped"));
    }

    #[test]
    fn link_run_refuses_verified_when_obligations_taint_or_unmetered_tokens_present() {
        let mut tracker = ProjectTracker::new();
        tracker.create_project("p1", "Core", None, None).unwrap();
        tracker.add_milestone("p1", "m1", "Alpha", None).unwrap();

        let mut t_oblig = TrackedTask::new("t_oblig", "Unresolved ledger", TaskPriority::Normal);
        t_oblig.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 2,
            unverified_taint_blockers: 0,
            unmetered_tokens: false,
        };
        tracker.add_task("p1", "m1", t_oblig).unwrap();

        let mut t_taint = TrackedTask::new("t_taint", "Tainted session", TaskPriority::P0);
        t_taint.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 1,
            unmetered_tokens: false,
        };
        tracker.add_task("p1", "m1", t_taint).unwrap();

        let mut t_unmetered = TrackedTask::new("t_unmetered", "Unmetered", TaskPriority::Normal);
        t_unmetered.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 0,
            unmetered_tokens: true,
        };
        tracker.add_task("p1", "m1", t_unmetered).unwrap();

        let mut t_clean = TrackedTask::new("t_clean", "Clean DoD", TaskPriority::Normal);
        t_clean.dod = TaskDodState {
            clean_success: true,
            test_pass: true,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 0,
            unmetered_tokens: false,
        };
        tracker.add_task("p1", "m1", t_clean).unwrap();

        let mut t_fail_test = TrackedTask::new("t_fail_test", "Tests failed", TaskPriority::Normal);
        t_fail_test.dod = TaskDodState {
            clean_success: true,
            test_pass: false,
            unresolved_ledger_obligations: 0,
            unverified_taint_blockers: 0,
            unmetered_tokens: false,
        };
        tracker.add_task("p1", "m1", t_fail_test).unwrap();

        for (id, run_num) in [
            ("t_oblig", 1),
            ("t_taint", 2),
            ("t_unmetered", 3),
            ("t_clean", 4),
            ("t_fail_test", 5),
        ] {
            let mut run = LinkedRun::from_run(RunId(run_num));
            run.status = Some(RunStatus::Completed);
            tracker.link_run(id, run).unwrap();
        }

        // `link_run` NEVER transitions any task directly to `Verified`: tasks stay `InFlight`
        // (or become `Caveated` when `!clean_success || !test_pass`) until
        // `PhiPolicyEnforcer::evaluate_tick` runs `check_dod_for_verified`.
        assert_eq!(
            tracker.find_task("t_oblig").unwrap().state,
            TaskProgressState::InFlight
        );
        assert_eq!(
            tracker.find_task("t_taint").unwrap().state,
            TaskProgressState::InFlight
        );
        assert_eq!(
            tracker.find_task("t_unmetered").unwrap().state,
            TaskProgressState::InFlight
        );
        assert_eq!(
            tracker.find_task("t_clean").unwrap().state,
            TaskProgressState::InFlight
        );
        assert_eq!(
            tracker.find_task("t_fail_test").unwrap().state,
            TaskProgressState::Caveated
        );
        assert_eq!(tracker.overall_breakdown().verified_count, 0);
        assert_eq!(tracker.overall_breakdown().verified_pct, 0.0);
    }

    #[test]
    fn roundtrip_save_and_load_atomic_store() {
        let tmp = tempfile::tempdir().unwrap();
        let mut tracker = ProjectTracker::new();
        tracker
            .create_project(
                "p1",
                "Selfware",
                Some("v0.9.20".into()),
                Some(tmp.path().to_path_buf()),
            )
            .unwrap();
        tracker
            .add_milestone("p1", "m3", "Phi Tracker", None)
            .unwrap();
        let mut t = TrackedTask::new("t1", "Build store", TaskPriority::P0).with_timebox_secs(1800);
        let measured = t.measure_and_record_tokens("fn hello() { println!(\"hi\"); }");
        assert!(measured > 0);
        tracker.add_task("p1", "m3", t).unwrap();
        tracker.record_active_compute("t1", 30).unwrap();
        tracker.record_human_wait("t1", 12).unwrap();
        tracker.record_self_heal("t1", 5).unwrap();

        tracker.save_for_workspace(tmp.path()).unwrap();
        let loaded = ProjectTracker::load_for_workspace(tmp.path()).unwrap();
        assert_eq!(loaded, tracker);
    }

    #[cfg(unix)]
    #[test]
    fn store_rejects_symlinks_and_hardlinks() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.json");
        std::fs::write(&outside, "{}").unwrap();

        // 1. Symlinked target file refused on load and save.
        let dot_selfware = tmp.path().join(".selfware");
        std::fs::create_dir_all(&dot_selfware).unwrap();
        let store_path = dot_selfware.join("phi_projects.json");
        symlink(&outside, &store_path).unwrap();

        let tracker = ProjectTracker::new();
        let load_err = ProjectTracker::load_from_path(&store_path).unwrap_err();
        assert!(load_err.is_safety(), "expected safety error: {load_err}");
        let save_err = tracker.save_to_path(&store_path).unwrap_err();
        assert!(save_err.is_safety(), "expected safety error: {save_err}");

        // 2. Hardlinked target file (nlink != 1) refused on load and save.
        std::fs::remove_file(&store_path).unwrap();
        std::fs::hard_link(&outside, &store_path).unwrap();
        let load_hl_err = ProjectTracker::load_from_path(&store_path).unwrap_err();
        assert!(
            load_hl_err.is_safety(),
            "expected hardlink safety error: {load_hl_err}"
        );
        let save_hl_err = tracker.save_to_path(&store_path).unwrap_err();
        assert!(
            save_hl_err.is_safety(),
            "expected hardlink safety error: {save_hl_err}"
        );

        // 3. Symlinked `.selfware` parent directory refused.
        let tmp2 = tempfile::tempdir().unwrap();
        let outside_dir = tmp2.path().join("outside_dir");
        std::fs::create_dir_all(&outside_dir).unwrap();
        symlink(&outside_dir, tmp2.path().join(".selfware")).unwrap();
        let sym_parent_store = tmp2.path().join(".selfware/phi_projects.json");
        let parent_err = tracker.save_to_path(&sym_parent_store).unwrap_err();
        assert!(
            parent_err.is_safety(),
            "expected parent symlink error: {parent_err}"
        );

        // 4. Higher symlinked ancestor above workspace root is refused on both save and load
        //    before creating any `.selfware` directory in the target.
        let tmp3 = tempfile::tempdir().unwrap();
        let real_workspace_parent = tmp3.path().join("real_parent");
        std::fs::create_dir_all(real_workspace_parent.join("workspace")).unwrap();
        let retargeted_alias = tmp3.path().join("retargeted_alias");
        symlink(&real_workspace_parent, &retargeted_alias).unwrap();
        let via_retargeted = retargeted_alias.join("workspace/.selfware/phi_projects.json");
        let anc_save_err = tracker.save_to_path(&via_retargeted).unwrap_err();
        assert!(
            anc_save_err.is_safety(),
            "expected ancestor symlink safety error on save: {anc_save_err}"
        );
        assert!(
            !real_workspace_parent.join("workspace/.selfware").exists(),
            "must not create .selfware through symlinked ancestor"
        );
        let anc_load_err = ProjectTracker::load_from_path(&via_retargeted).unwrap_err();
        assert!(
            anc_load_err.is_safety(),
            "expected ancestor symlink safety error on load: {anc_load_err}"
        );

        // 5. macOS root system alias verifier only accepts exact `private/{var,tmp,etc}` targets
        //    and `verify_pinned_store_path` rejects any swapped/escaped real path.
        assert!(is_verified_macos_root_alias_target(
            Path::new("/tmp"),
            Path::new("private/tmp")
        ));
        assert!(is_verified_macos_root_alias_target(
            Path::new("/var"),
            Path::new("private/var")
        ));
        assert!(is_verified_macos_root_alias_target(
            Path::new("/etc"),
            Path::new("private/etc")
        ));
        assert!(!is_verified_macos_root_alias_target(
            Path::new("/tmp"),
            Path::new("/Users/attacker/tmp")
        ));
        assert!(!is_verified_macos_root_alias_target(
            Path::new("/var"),
            Path::new("private/tmp")
        ));
        assert!(!is_verified_macos_root_alias_target(
            Path::new("/etc"),
            Path::new("/evil/etc")
        ));
        assert!(verify_pinned_store_path(
            Path::new("/private/tmp/ws/.selfware/phi_projects.json"),
            Path::new("/private/tmp/outside/.selfware/phi_projects.json"),
        )
        .is_err());
    }

    #[test]
    fn concurrent_update_for_workspace_serializes_without_lost_updates_and_propagates_lock_errors()
    {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path().to_path_buf();

        ProjectTracker::update_for_workspace(&ws, |tracker| {
            tracker
                .create_project("p1", "Serialized Phi", None, Some(ws.clone()))
                .map_err(ProjectStoreError::invalid)?;
            tracker
                .add_milestone("p1", "m1", "Concurrency", None)
                .map_err(ProjectStoreError::invalid)?;
            tracker
                .add_task(
                    "p1",
                    "m1",
                    TrackedTask::new("t-shared", "Shared Counter", TaskPriority::P0),
                )
                .map_err(ProjectStoreError::invalid)?;
            Ok(())
        })
        .expect("seed workspace project");
        assert!(ProjectTracker::default_lock_path(&ws).exists());

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let mut handles = Vec::new();
        for worker in 0..8u64 {
            let ws_clone = ws.clone();
            let bar = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                for iter in 0..5u64 {
                    let task_id = format!("t-{worker}-{iter}");
                    ProjectTracker::update_for_workspace(&ws_clone, |tracker| {
                        tracker
                            .record_active_compute("t-shared", 3)
                            .map_err(ProjectStoreError::invalid)?;
                        tracker
                            .add_task(
                                "p1",
                                "m1",
                                TrackedTask::new(&task_id, &task_id, TaskPriority::Normal),
                            )
                            .map_err(ProjectStoreError::invalid)?;
                        Ok(())
                    })
                    .expect("serialized update_for_workspace");
                }
            }));
        }
        for h in handles {
            h.join().expect("worker thread");
        }

        let final_tracker = ProjectTracker::load_for_workspace(&ws).expect("reload");
        // 1 seed task + 8 * 5 = 41 tasks, and 8 * 5 * 3 = 120s active_compute_secs (zero lost updates!).
        assert_eq!(final_tracker.overall_breakdown().total_tasks, 41);
        assert_eq!(
            final_tracker
                .find_task("t-shared")
                .unwrap()
                .time_ledger
                .active_compute_secs,
            120
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let lock_path = ProjectTracker::default_lock_path(&ws);
            std::fs::remove_file(&lock_path).unwrap();
            let outside = tmp.path().join("outside_lock_target");
            std::fs::write(&outside, "x").unwrap();
            symlink(&outside, &lock_path).unwrap();

            let err = ProjectTracker::with_exclusive_store_lock(&ws, || Ok(())).unwrap_err();
            assert!(
                err.is_safety(),
                "symlinked .selfware/phi/projects.lock must fail closed with Safety error: {err}"
            );
        }
    }
}
