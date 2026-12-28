//! Run supervisor — process model that owns N concurrent agent runs.
//!
//! Provides the concurrent-run lifecycle (`spawn`, `spawn_controlled`,
//! `pause`, `resume`, `abort`, `status`, `list`, `remove`, `reap_terminal`)
//! plus an agent-launching convenience (`start`), per-run broadcast event
//! streams (`attach`, `wait_for_terminal`), and optional concurrency bounds
//! (`with_max_concurrent`).
//!
//! The design deliberately keeps the testable primitive — [`RunSupervisor::spawn`]
//! — independent of any live LLM. Tests spawn trivial futures (`async { Ok(()) }`,
//! `async { Err(...) }`, long sleeps) and assert state transitions without
//! touching [`crate::agent::Agent`], which requires a configured API client.
//!
//! Cancellation and pause use [`std::sync::atomic::AtomicBool`] paired with
//! [`tokio::sync::Notify`] (zero polling loops). Agent runs share that flag and
//! save a checkpoint before settling an abort. Generic futures, which have no
//! checkpoint contract, are hard-cancelled unless they cooperate via
//! [`RunPauseGate`].

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, RwLock as SyncRwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinHandle;

use crate::agent::tui_events::{AgentEvent, EventEmitter};
use crate::lifecycle::TaskControl;

/// Maximum number of log entries retained per supervised run.
pub const MAX_SUBAGENT_LOGS: usize = 256;

/// Loopback port range dedicated to the co-resident `FunctionGemma 270M` reflex tier (`ML-03`),
/// disjoint from the primary local boot server port range (`8787..=8797`).
pub const REFLEX_PORT_RANGE: std::ops::RangeInclusive<u16> = 8798..=8808;

/// 3-tier neural cascade routing target for supervised subagents (`ML-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CascadeTier {
    /// Co-resident lightweight reflex model (`FunctionGemma 270M` on `:8798..=8808`
    /// or active local boot server / `[models.reflex]`).
    Reflex,
    /// Fast local or configured worker model (`[models.fast]` or active fast config).
    Fast,
    /// Full configured deep reasoning model (`[models.deep]` or active reasoning config).
    Deep,
}

impl CascadeTier {
    /// Parse `"reflex"`, `"fast"`, or `"deep"` (case-insensitive, trimmed).
    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "reflex" => Some(Self::Reflex),
            "fast" => Some(Self::Fast),
            "deep" => Some(Self::Deep),
            _ => None,
        }
    }

    /// Canonical lowercase tier identifier (`"reflex"`, `"fast"`, `"deep"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reflex => "reflex",
            Self::Fast => "fast",
            Self::Deep => "deep",
        }
    }
}

impl std::fmt::Display for CascadeTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

tokio::task_local! {
    static ACTIVE_SUBAGENT_TAINT: Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>;
    static ACTIVE_SUBAGENT_DEPTH: (usize, usize);
}

/// Return `true` when executing inside a supervised subagent task scope.
pub fn is_in_supervised_subagent_scope() -> bool {
    ACTIVE_SUBAGENT_TAINT.try_with(|_| ()).is_ok()
}

/// Snapshot any `(current_depth, max_depth)` active in the current supervised subagent task scope.
pub fn current_inherited_subagent_depth() -> Option<(usize, usize)> {
    ACTIVE_SUBAGENT_DEPTH.try_with(|pair| *pair).ok()
}

/// Snapshot any inherited `SessionTaintState` active in the current supervised subagent task scope.
pub fn current_inherited_subagent_taint() -> Option<crate::safety::taint_airlock::SessionTaintState>
{
    ACTIVE_SUBAGENT_TAINT
        .try_with(|cell| cell.read().unwrap_or_else(|e| e.into_inner()).clone())
        .ok()
}

/// Monotonically merge newly ingested `taint` into the current supervised subagent task scope, if any.
pub fn record_current_subagent_taint(taint: &crate::safety::taint_airlock::SessionTaintState) {
    if !taint.is_tainted() {
        return;
    }
    let _ = ACTIVE_SUBAGENT_TAINT.try_with(|cell| {
        cell.write().unwrap_or_else(|e| e.into_inner()).merge(taint);
    });
}

fn latch_taint_for_live_generation(
    latch: &SyncRwLock<(u64, crate::safety::taint_airlock::SessionTaintState)>,
    live_gen: Option<&AtomicU64>,
    expected_gen: u64,
    taint: &crate::safety::taint_airlock::SessionTaintState,
) -> bool {
    if !taint.is_tainted() && taint.provenance.is_empty() {
        return live_gen.is_none_or(|g| g.load(Ordering::Acquire) == expected_gen);
    }
    let mut guard = latch.write().unwrap_or_else(|e| e.into_inner());
    if live_gen.is_some_and(|g| g.load(Ordering::Acquire) != expected_gen) || guard.0 > expected_gen
    {
        return false;
    }
    if guard.0 < expected_gen {
        let mut fresh = crate::safety::taint_airlock::SessionTaintState::default();
        fresh.advance_declassification_generation_to(expected_gen);
        *guard = (expected_gen, fresh);
    }
    guard.1.merge(taint);
    guard.1.advance_declassification_generation_to(expected_gen);
    true
}

/// Lifecycle status of a single run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RunStatus {
    /// The run is currently executing.
    Running,
    /// The run is paused via [`RunSupervisor::pause`].
    Paused,
    /// The run completed cleanly (`Ok(())` with verified clean completion).
    Completed,
    /// The run finished (`Ok(())`) with a caveat or without verified clean completion.
    CompletedWithCaveat,
    /// The run failed (`Err(_)`).
    Failed,
    /// The run was aborted via [`RunSupervisor::abort`].
    Aborted,
}

impl RunStatus {
    /// Stable lowercase label for structured status displays.
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Paused => "paused",
            RunStatus::Completed => "completed",
            RunStatus::CompletedWithCaveat => "completed_with_caveat",
            RunStatus::Failed => "failed",
            RunStatus::Aborted => "aborted",
        }
    }

    /// Whether the run has settled and will not progress further.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Completed
                | RunStatus::CompletedWithCaveat
                | RunStatus::Failed
                | RunStatus::Aborted
        )
    }

    /// The event broadcast to a run's subscribers when it settles in this
    /// status. Emitted exactly once per run, *after* the status write, so
    /// any waiter woken by the event already observes the final status
    /// (P0-3). Only meaningful for terminal statuses.
    fn terminal_event(self) -> AgentEvent {
        match self {
            RunStatus::Completed => AgentEvent::Completed {
                message: "run completed".to_string(),
            },
            RunStatus::CompletedWithCaveat => AgentEvent::CompletedWithCaveat {
                message: "run completed with caveat".to_string(),
                caveat: "outcome not verified clean".to_string(),
            },
            RunStatus::Failed => AgentEvent::Error {
                message: "run failed".to_string(),
            },
            other => AgentEvent::Status {
                message: format!("run status: {other:?}"),
            },
        }
    }
}

impl std::fmt::Display for RunStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Opaque, monotonic identifier for a run.
///
/// Generated by an [`AtomicU64`] counter on the supervisor — no dates or
/// randomness involved, so IDs are strictly monotonic within a supervisor
/// instance and trivially comparable/orderable.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct RunId(pub u64);

impl std::fmt::Display for RunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "run-{}", self.0)
    }
}

/// Bounded log entry captured for a supervised run or subagent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SubagentLogEntry {
    pub timestamp_ms: u64,
    pub kind: String,
    pub message: String,
}

/// Snapshot of a run's bounded log ring buffer together with loss/truncation accounting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SubagentLogsSnapshot {
    pub entries: Vec<SubagentLogEntry>,
    pub buffered_logs: usize,
    pub total_logs_emitted: u64,
    pub dropped_logs: u64,
    pub omitted_logs: u64,
    pub messages_char_truncated: u64,
    pub truncated: bool,
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
}

fn default_token_accounting_complete() -> bool {
    true
}

/// Detailed snapshot of a supervised run or subagent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SubagentSnapshot {
    pub id: RunId,
    pub role: Option<String>,
    pub task: String,
    pub status: RunStatus,
    pub depth: usize,
    pub parent_id: Option<RunId>,
    pub elapsed: Duration,
    pub tool_calls: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default = "default_token_accounting_complete")]
    pub token_accounting_complete: bool,
    #[serde(default)]
    pub estimated_or_partial_tokens: u64,
    pub mutating_tool_calls: usize,
    pub final_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<CascadeTier>,
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
}

/// Terminal outcome returned by [`RunSupervisor::wait_result`] and [`RunSupervisor::wait_all`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SubagentOutcome {
    pub id: RunId,
    pub role: Option<String>,
    pub status: RunStatus,
    pub depth: usize,
    pub elapsed: Duration,
    pub tool_calls: usize,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    #[serde(default = "default_token_accounting_complete")]
    pub token_accounting_complete: bool,
    #[serde(default)]
    pub estimated_or_partial_tokens: u64,
    pub mutating_tool_calls: usize,
    pub final_output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<CascadeTier>,
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
}

/// Outcome of [`RunSupervisor::steer`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SteerOutcome {
    /// Steering guidance was queued into the live (`Running` or `Paused`) run.
    Queued { id: RunId, queue_len: usize },
    /// A follow-up subagent run was spawned from a `Completed` run.
    SpawnedFollowUp {
        parent_id: RunId,
        follow_up_id: RunId,
    },
}

/// Typed error returned when a [`SubagentStartSpec`] captured taint state from a stale
/// pre-declassification generation (`P0 #3`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "Refused stale subagent spawn: spec captured taint generation {captured_generation}, \
     but current session declassification generation is {current_generation} \
     (carries_taint={carries_taint})"
)]
pub struct StaleSubagentTaintGenerationError {
    pub captured_generation: u64,
    pub current_generation: u64,
    pub carries_taint: bool,
}

/// Specification for spawning a supervised tool-bearing subagent via
/// [`RunSupervisor::start_subagent`].
#[derive(Debug, Clone)]
pub struct SubagentStartSpec {
    pub task: String,
    pub config: crate::config::Config,
    pub role: Option<String>,
    pub role_system_prompt: Option<String>,
    pub allowed_tools: Option<Vec<String>>,
    pub read_only: bool,
    pub depth: usize,
    pub max_subagent_depth: usize,
    pub parent_id: Option<RunId>,
    pub timeout: Option<Duration>,
    pub workspace_root: Option<crate::tools::workspace_root::WorkspaceRoot>,
    pub tier: Option<CascadeTier>,
    pub model_profile: Option<String>,
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
    pub captured_taint_generation: u64,
    pub(crate) captured_generation_bound: bool,
    pub(crate) sink_generation_mismatch: Option<(u64, u64)>,
    pub parent_taint_sink: Option<Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
}

impl SubagentStartSpec {
    /// Create a new subagent start spec inheriting `config` at depth `1`
    /// (and any active task-scoped subagent taint and generation).
    pub fn new(task: impl Into<String>, config: crate::config::Config) -> Self {
        let max_subagent_depth = config.agent.max_subagent_depth;
        let inherited = current_inherited_subagent_taint();
        let captured_taint_generation = inherited.as_ref().map_or(
            0,
            crate::safety::taint_airlock::SessionTaintState::declassification_generation,
        );
        let captured_generation_bound = inherited.is_some();
        Self {
            task: task.into(),
            config,
            role: None,
            role_system_prompt: None,
            allowed_tools: None,
            read_only: false,
            depth: 1,
            max_subagent_depth,
            parent_id: None,
            timeout: None,
            workspace_root: None,
            tier: None,
            model_profile: None,
            session_taint: inherited.unwrap_or_default(),
            captured_taint_generation,
            captured_generation_bound,
            sink_generation_mismatch: None,
            parent_taint_sink: None,
        }
    }

    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        self.role = Some(role.into());
        self
    }

    pub fn with_role_system_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.role_system_prompt = Some(prompt.into());
        self
    }

    pub fn with_allowed_tools(mut self, tools: Vec<String>) -> Self {
        self.allowed_tools = Some(tools);
        self
    }

    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn with_depth(mut self, depth: usize, max_subagent_depth: usize) -> Self {
        self.depth = depth;
        self.max_subagent_depth = max_subagent_depth;
        self
    }

    pub fn with_parent_id(mut self, parent_id: RunId) -> Self {
        self.parent_id = Some(parent_id);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_workspace_root(
        mut self,
        root: crate::tools::workspace_root::WorkspaceRoot,
    ) -> Self {
        self.workspace_root = Some(root);
        self
    }

    pub fn with_tier(mut self, tier: CascadeTier) -> Self {
        self.tier = Some(tier);
        self
    }

    pub fn with_tier_opt(mut self, tier: Option<CascadeTier>) -> Self {
        self.tier = tier;
        self
    }

    pub fn with_model_profile(mut self, model_profile: impl Into<String>) -> Self {
        let trimmed = model_profile.into().trim().to_string();
        if !trimmed.is_empty() {
            self.model_profile = Some(trimmed);
        }
        self
    }

    /// Explicitly stamp the parent declassification generation captured when this spec was created (`P0 #3`).
    pub fn with_captured_taint_generation(mut self, generation: u64) -> Self {
        self.captured_taint_generation = generation;
        self.captured_generation_bound = true;
        self.session_taint
            .advance_declassification_generation_to(generation);
        self
    }

    /// Monotonically merge `taint` into this subagent start specification,
    /// binding `captured_generation_bound = true` so subsequent sink attachments
    /// cannot launder a pre-declassification taint snapshot into a newer generation.
    pub fn with_session_taint(
        mut self,
        taint: crate::safety::taint_airlock::SessionTaintState,
    ) -> Self {
        if !self.captured_generation_bound {
            self.captured_taint_generation = self
                .captured_taint_generation
                .max(taint.declassification_generation());
        }
        self.captured_generation_bound = true;
        self.session_taint.merge(&taint);
        self
    }

    /// Attach a live parent taint sink so any taint accumulated during the subagent run
    /// propagates monotonically back into the parent session upon settlement.
    ///
    /// If this spec was already bound to a specific `captured_taint_generation` and `sink`
    /// carries a mismatched `declassification_generation`, records `sink_generation_mismatch`
    /// so `validate_subagent_spec_taint_generation` / `start_subagent` fails closed instead of
    /// silently advancing `captured_taint_generation`.
    pub fn with_parent_taint_sink(
        mut self,
        sink: Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
    ) -> Self {
        let parent_now = sink.read().unwrap_or_else(|e| e.into_inner()).clone();
        let parent_gen = parent_now.declassification_generation();
        if self.captured_generation_bound {
            if parent_gen != self.captured_taint_generation {
                self.sink_generation_mismatch = Some((self.captured_taint_generation, parent_gen));
            } else {
                self.session_taint.merge(&parent_now);
            }
        } else {
            self.captured_taint_generation = self.captured_taint_generation.max(parent_gen);
            self.captured_generation_bound = true;
            self.session_taint.merge(&parent_now);
        }
        self.parent_taint_sink = Some(sink);
        self
    }
}

/// Capacity of each run's broadcast event channel.
const EVENT_CHANNEL_CAPACITY: usize = 256;

const CANCELLATION_GRACE: Duration = Duration::from_secs(2);

/// Cooperative pause/cancel gate passed to futures launched with
/// [`RunSupervisor::spawn_controlled`].
#[derive(Clone)]
pub struct RunPauseGate {
    paused: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    pause_notify: Arc<Notify>,
    cancel_notify: Arc<Notify>,
    steering_queue: Arc<SyncMutex<VecDeque<String>>>,
}

impl RunPauseGate {
    /// Whether the run is currently paused via [`RunSupervisor::pause`].
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// Whether the run has been cancelled via [`RunSupervisor::abort`].
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    /// Drain any steering messages queued via [`RunSupervisor::steer`] in FIFO order.
    pub fn take_steering_messages(&self) -> Vec<String> {
        self.steering_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect()
    }

    /// Pop the next steering message queued via [`RunSupervisor::steer`], if any.
    pub fn pop_steering_message(&self) -> Option<String> {
        self.steering_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
    }

    /// Number of steering messages currently queued.
    pub fn steering_queue_len(&self) -> usize {
        self.steering_queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Suspend while paused, waking immediately on resume or cancellation.
    ///
    /// Returns `true` if cancelled before or during the pause, `false` if resumed.
    pub async fn wait_if_paused(&self) -> bool {
        loop {
            if self.is_cancelled() {
                return true;
            }
            if !self.is_paused() {
                return false;
            }
            let pause_notified = self.pause_notify.notified();
            let cancel_notified = self.cancel_notify.notified();
            tokio::pin!(pause_notified);
            tokio::pin!(cancel_notified);
            pause_notified.as_mut().enable();
            cancel_notified.as_mut().enable();
            if self.is_cancelled() {
                return true;
            }
            if !self.is_paused() {
                return false;
            }
            tokio::select! {
                _ = &mut pause_notified => {}
                _ = &mut cancel_notified => return true,
            }
        }
    }
}

#[derive(Clone)]
struct FollowUpSpec {
    config: crate::config::Config,
    role_system_prompt: Option<String>,
    allowed_tools: Option<Vec<String>>,
    read_only: bool,
    max_subagent_depth: usize,
    workspace_root: Option<crate::tools::workspace_root::WorkspaceRoot>,
    tier: Option<CascadeTier>,
    model_profile: Option<String>,
    parent_taint_sink: Option<Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn truncate_log_message(message: &str, max_chars: usize) -> String {
    if message.chars().count() <= max_chars {
        return message.to_string();
    }
    let prefix: String = message.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{prefix}...")
}

struct RunTelemetry {
    role: Option<String>,
    depth: usize,
    parent_id: Option<RunId>,
    tier: Option<CascadeTier>,
    session_taint: Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
    parent_taint_sink: Option<Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
    spawn_declassification_gen: AtomicU64,
    supervisor_declassification_gen: SyncMutex<Option<Arc<AtomicU64>>>,
    supervisor_latched_taint:
        SyncMutex<Option<Arc<SyncRwLock<(u64, crate::safety::taint_airlock::SessionTaintState)>>>>,
    active_runs_counter: SyncMutex<Option<Arc<AtomicUsize>>>,
    settled_flag: AtomicBool,
    started_at: Instant,
    finished_at: SyncMutex<Option<Instant>>,
    tool_calls: AtomicUsize,
    mutating_tool_calls: AtomicUsize,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
    measured_total_tokens: AtomicU64,
    token_accounting_complete: AtomicBool,
    incomplete_or_estimated_tokens: AtomicU64,
    final_output: SyncMutex<Option<String>>,
    caveat: SyncMutex<Option<String>>,
    error: SyncMutex<Option<String>>,
    logs: SyncMutex<VecDeque<SubagentLogEntry>>,
    total_logs_emitted: AtomicU64,
    dropped_logs: AtomicU64,
    messages_char_truncated: AtomicU64,
    follow_up: SyncMutex<Option<FollowUpSpec>>,
}

impl RunTelemetry {
    fn new(
        role: Option<String>,
        depth: usize,
        parent_id: Option<RunId>,
        follow_up: Option<FollowUpSpec>,
    ) -> Self {
        Self::new_with_cascade_and_taint(
            role,
            depth,
            parent_id,
            follow_up,
            None,
            crate::safety::taint_airlock::SessionTaintState::default(),
            None,
        )
    }

    fn new_with_cascade_and_taint(
        role: Option<String>,
        depth: usize,
        parent_id: Option<RunId>,
        follow_up: Option<FollowUpSpec>,
        tier: Option<CascadeTier>,
        initial_taint: crate::safety::taint_airlock::SessionTaintState,
        parent_taint_sink: Option<Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
    ) -> Self {
        Self {
            role,
            depth,
            parent_id,
            tier,
            session_taint: Arc::new(SyncRwLock::new(initial_taint)),
            parent_taint_sink,
            spawn_declassification_gen: AtomicU64::new(0),
            supervisor_declassification_gen: SyncMutex::new(None),
            supervisor_latched_taint: SyncMutex::new(None),
            active_runs_counter: SyncMutex::new(None),
            settled_flag: AtomicBool::new(false),
            started_at: Instant::now(),
            finished_at: SyncMutex::new(None),
            tool_calls: AtomicUsize::new(0),
            mutating_tool_calls: AtomicUsize::new(0),
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
            measured_total_tokens: AtomicU64::new(0),
            token_accounting_complete: AtomicBool::new(true),
            incomplete_or_estimated_tokens: AtomicU64::new(0),
            final_output: SyncMutex::new(None),
            caveat: SyncMutex::new(None),
            error: SyncMutex::new(None),
            logs: SyncMutex::new(VecDeque::with_capacity(32)),
            total_logs_emitted: AtomicU64::new(0),
            dropped_logs: AtomicU64::new(0),
            messages_char_truncated: AtomicU64::new(0),
            follow_up: SyncMutex::new(follow_up),
        }
    }

    #[cfg(test)]
    fn bind_supervisor_lifecycle(
        &self,
        spawn_gen: u64,
        supervisor_gen: Arc<AtomicU64>,
        active_counter: Arc<AtomicUsize>,
    ) {
        self.bind_supervisor_lifecycle_with_reservation(
            spawn_gen,
            supervisor_gen,
            None,
            active_counter,
            false,
        );
    }

    fn bind_supervisor_lifecycle_with_reservation(
        &self,
        spawn_gen: u64,
        supervisor_gen: Arc<AtomicU64>,
        latched_taint: Option<
            Arc<SyncRwLock<(u64, crate::safety::taint_airlock::SessionTaintState)>>,
        >,
        active_counter: Arc<AtomicUsize>,
        already_reserved: bool,
    ) {
        self.spawn_declassification_gen
            .store(spawn_gen, Ordering::Release);
        *self
            .supervisor_declassification_gen
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(supervisor_gen);
        *self
            .supervisor_latched_taint
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = latched_taint;
        if !already_reserved {
            active_counter.fetch_add(1, Ordering::AcqRel);
        }
        *self
            .active_runs_counter
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(active_counter);
    }

    fn is_same_declassification_generation(&self) -> bool {
        self.supervisor_declassification_gen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_none_or(|sup_gen| {
                sup_gen.load(Ordering::Acquire)
                    == self.spawn_declassification_gen.load(Ordering::Acquire)
            })
    }

    fn set_finished_now(&self) {
        {
            let mut finished = self.finished_at.lock().unwrap_or_else(|e| e.into_inner());
            if finished.is_none() {
                *finished = Some(Instant::now());
            }
        }
        if !self.settled_flag.swap(true, Ordering::AcqRel) {
            // Generation fence (`P0 #2b` + `MD #9`): perform the generation-rechecked
            // taint merge into `supervisor_latched_taint` and `parent_taint_sink`
            // BEFORE decrementing `active_runs_counter`, and re-verify
            // `declassification_generation` under each sink write lock so once
            // `/taint clear` observes `active_running_count() == 0` under
            // `declassification_mutex` (or bumps `declassification_generation`),
            // zero pre-clear child taint can ever land afterward.
            let spawn_gen = self.spawn_declassification_gen.load(Ordering::Acquire);
            let sup_gen_opt = self
                .supervisor_declassification_gen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let gen_matches = sup_gen_opt
                .as_ref()
                .is_none_or(|sup_gen| sup_gen.load(Ordering::Acquire) == spawn_gen);
            if gen_matches {
                let child_taint = self
                    .session_taint
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if child_taint.is_tainted() || !child_taint.provenance.is_empty() {
                    if let Some(ref latch) = *self
                        .supervisor_latched_taint
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                    {
                        latch_taint_for_live_generation(
                            latch,
                            sup_gen_opt.as_deref(),
                            spawn_gen,
                            &child_taint,
                        );
                    }
                    if let Some(ref parent_sink) = self.parent_taint_sink {
                        let mut sink_guard = parent_sink.write().unwrap_or_else(|e| e.into_inner());
                        let still_live = sup_gen_opt
                            .as_ref()
                            .is_none_or(|sup_gen| sup_gen.load(Ordering::Acquire) == spawn_gen)
                            && sink_guard.declassification_generation() <= spawn_gen;
                        if still_live {
                            sink_guard.merge(&child_taint);
                        }
                    }
                }
            }
            if let Some(ref counter) = *self
                .active_runs_counter
                .lock()
                .unwrap_or_else(|e| e.into_inner())
            {
                counter.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }

    fn elapsed(&self) -> Duration {
        let end = (*self.finished_at.lock().unwrap_or_else(|e| e.into_inner()))
            .unwrap_or_else(Instant::now);
        end.saturating_duration_since(self.started_at)
    }

    fn push_log(&self, kind: impl Into<String>, message: impl Into<String>) {
        let raw_message = message.into();
        let was_char_truncated = raw_message.chars().count() > 512;
        let mut logs = self.logs.lock().unwrap_or_else(|e| e.into_inner());
        self.total_logs_emitted.fetch_add(1, Ordering::Relaxed);
        if was_char_truncated {
            self.messages_char_truncated.fetch_add(1, Ordering::Relaxed);
        }
        while logs.len() >= MAX_SUBAGENT_LOGS {
            logs.pop_front();
            self.dropped_logs.fetch_add(1, Ordering::Relaxed);
        }
        logs.push_back(SubagentLogEntry {
            timestamp_ms: now_epoch_ms(),
            kind: kind.into(),
            message: truncate_log_message(&raw_message, 512),
        });
    }

    fn record_terminal_payload(&self, event: &AgentEvent) {
        match event {
            AgentEvent::Completed { message } => {
                if !message.trim().is_empty() {
                    let mut out = self.final_output.lock().unwrap_or_else(|e| e.into_inner());
                    if out.as_ref().is_none_or(|s| s.trim().is_empty()) {
                        *out = Some(message.trim().to_string());
                    }
                }
            }
            AgentEvent::CompletedWithCaveat { message, caveat } => {
                if !message.trim().is_empty() {
                    let mut out = self.final_output.lock().unwrap_or_else(|e| e.into_inner());
                    if out.as_ref().is_none_or(|s| s.trim().is_empty()) {
                        *out = Some(message.trim().to_string());
                    }
                }
                if !caveat.trim().is_empty() {
                    let mut cav = self.caveat.lock().unwrap_or_else(|e| e.into_inner());
                    if cav.is_none() {
                        *cav = Some(caveat.trim().to_string());
                    }
                }
            }
            AgentEvent::Error { message } if !message.trim().is_empty() => {
                let mut err = self.error.lock().unwrap_or_else(|e| e.into_inner());
                if err.is_none() {
                    *err = Some(message.clone());
                }
            }
            _ => {}
        }
    }

    fn record_event(&self, event: &AgentEvent) {
        match event {
            AgentEvent::Started => {
                self.push_log("started", "Run started");
            }
            AgentEvent::Completed { message } => {
                self.record_terminal_payload(event);
                let msg = if message.trim().is_empty() {
                    "Run completed".to_string()
                } else {
                    message.trim().to_string()
                };
                self.push_log("completed", msg);
            }
            AgentEvent::CompletedWithCaveat { message, caveat } => {
                self.record_terminal_payload(event);
                let msg = if message.trim().is_empty() {
                    format!("Run completed with caveat ({caveat})")
                } else {
                    format!("({caveat}) {}", message.trim())
                };
                self.push_log("completed_with_caveat", msg);
            }
            AgentEvent::Error { message } => {
                self.record_terminal_payload(event);
                self.push_log("error", message.clone());
            }
            AgentEvent::Status { message } => {
                self.push_log("status", message.clone());
            }
            AgentEvent::TokenUsageWithTotal {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            } => {
                self.prompt_tokens
                    .fetch_add(*prompt_tokens, Ordering::Relaxed);
                self.completion_tokens
                    .fetch_add(*completion_tokens, Ordering::Relaxed);
                self.measured_total_tokens
                    .fetch_add(*total_tokens, Ordering::Relaxed);
            }
            AgentEvent::TokenUsage {
                prompt_tokens,
                completion_tokens,
            } => {
                self.prompt_tokens
                    .fetch_add(*prompt_tokens, Ordering::Relaxed);
                self.completion_tokens
                    .fetch_add(*completion_tokens, Ordering::Relaxed);
                self.token_accounting_complete
                    .store(false, Ordering::Release);
                self.incomplete_or_estimated_tokens.fetch_add(
                    prompt_tokens.saturating_add(*completion_tokens),
                    Ordering::Relaxed,
                );
            }
            AgentEvent::TokenUsageIncomplete {
                prompt_tokens,
                completion_tokens,
            } => {
                self.token_accounting_complete
                    .store(false, Ordering::Release);
                self.incomplete_or_estimated_tokens.fetch_add(
                    prompt_tokens.saturating_add(*completion_tokens),
                    Ordering::Relaxed,
                );
            }
            AgentEvent::ToolStarted { name } => {
                self.push_log("tool_started", name.clone());
            }
            AgentEvent::ToolCompleted {
                name,
                success,
                duration_ms,
            } => {
                self.tool_calls.fetch_add(1, Ordering::Relaxed);
                if *success
                    && crate::safety::tool_metadata::classify_tool_metadata(name)
                        .is_some_and(|m| !m.read_only)
                {
                    self.mutating_tool_calls.fetch_add(1, Ordering::Relaxed);
                }
                self.push_log(
                    "tool_completed",
                    format!("{name} (success={success}, {duration_ms}ms)"),
                );
            }
            AgentEvent::ToolProgress { name, status } => {
                self.push_log("tool_progress", format!("{name}: {status}"));
            }
            AgentEvent::InputQueued { message, position } => {
                self.push_log("input_queued", format!("[#{position}] {message}"));
            }
            AgentEvent::AssistantDelta { .. }
            | AgentEvent::ThinkingDelta { .. }
            | AgentEvent::ThinkingEnd
            | AgentEvent::SpinnerStart { .. }
            | AgentEvent::SpinnerUpdate { .. }
            | AgentEvent::SpinnerStop
            | AgentEvent::PermissionRequested { .. }
            | AgentEvent::PermissionDismissed
            | AgentEvent::ModeChangeRequested { .. } => {}
        }
    }

    fn snapshot(&self, id: RunId, task: &str, status: RunStatus) -> SubagentSnapshot {
        let prompt_tokens = self.prompt_tokens.load(Ordering::Acquire);
        let completion_tokens = self.completion_tokens.load(Ordering::Acquire);
        let measured_total_tokens = self.measured_total_tokens.load(Ordering::Acquire);
        let token_accounting_complete = self.token_accounting_complete.load(Ordering::Acquire);
        let estimated_or_partial_tokens =
            self.incomplete_or_estimated_tokens.load(Ordering::Acquire);
        SubagentSnapshot {
            id,
            role: self.role.clone(),
            task: task.to_string(),
            status,
            depth: self.depth,
            parent_id: self.parent_id,
            elapsed: self.elapsed(),
            tool_calls: self.tool_calls.load(Ordering::Acquire),
            prompt_tokens,
            completion_tokens,
            total_tokens: measured_total_tokens,
            token_accounting_complete,
            estimated_or_partial_tokens,
            mutating_tool_calls: self.mutating_tool_calls.load(Ordering::Acquire),
            final_output: self
                .final_output
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            caveat: self
                .caveat
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            tier: self.tier,
            session_taint: if self.is_same_declassification_generation() {
                self.session_taint
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            } else {
                crate::safety::taint_airlock::SessionTaintState::default()
            },
        }
    }

    fn outcome(&self, id: RunId, status: RunStatus) -> SubagentOutcome {
        let prompt_tokens = self.prompt_tokens.load(Ordering::Acquire);
        let completion_tokens = self.completion_tokens.load(Ordering::Acquire);
        let measured_total_tokens = self.measured_total_tokens.load(Ordering::Acquire);
        let token_accounting_complete = self.token_accounting_complete.load(Ordering::Acquire);
        let estimated_or_partial_tokens =
            self.incomplete_or_estimated_tokens.load(Ordering::Acquire);
        SubagentOutcome {
            id,
            role: self.role.clone(),
            status,
            depth: self.depth,
            elapsed: self.elapsed(),
            tool_calls: self.tool_calls.load(Ordering::Acquire),
            prompt_tokens,
            completion_tokens,
            total_tokens: measured_total_tokens,
            token_accounting_complete,
            estimated_or_partial_tokens,
            mutating_tool_calls: self.mutating_tool_calls.load(Ordering::Acquire),
            final_output: self
                .final_output
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            caveat: self
                .caveat
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            tier: self.tier,
            session_taint: if self.is_same_declassification_generation() {
                self.session_taint
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            } else {
                crate::safety::taint_airlock::SessionTaintState::default()
            },
        }
    }
}

/// Forward progress immediately, but let the supervisor publish the terminal
/// event after committing the final status. Diagnostic Error events still flow.
struct SupervisedEmitter {
    tx: tokio::sync::broadcast::Sender<AgentEvent>,
    terminal: SyncMutex<Option<AgentEvent>>,
    telemetry: Arc<RunTelemetry>,
}

impl SupervisedEmitter {
    #[allow(dead_code)]
    fn new() -> Self {
        Self::new_with_telemetry(Arc::new(RunTelemetry::new(None, 0, None, None)))
    }

    fn new_with_telemetry(telemetry: Arc<RunTelemetry>) -> Self {
        let (tx, _) = tokio::sync::broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            tx,
            terminal: SyncMutex::new(None),
            telemetry,
        }
    }

    fn take_terminal(&self) -> Option<AgentEvent> {
        self.terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

impl EventEmitter for SupervisedEmitter {
    fn emit(&self, event: AgentEvent) {
        self.telemetry.record_event(&event);
        let _ = self.tx.send(event);
    }

    fn emit_terminal(&self, event: AgentEvent) {
        self.telemetry.record_terminal_payload(&event);
        self.terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert(event);
    }
}

async fn wait_for_cancellation(cancel: &AtomicBool, cancel_notify: &Notify) {
    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let notified = cancel_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if cancel.load(Ordering::Acquire) {
            return;
        }
        notified.await;
    }
}

/// RAII settlement guard ensuring panicking or cancelled runs always settle to a
/// terminal status, emit a single terminal event, and wake `terminal_notify`.
struct SettlementGuard {
    armed: bool,
    status: Arc<SyncRwLock<RunStatus>>,
    emitter: Arc<SupervisedEmitter>,
    terminal_notify: Arc<Notify>,
    telemetry: Arc<RunTelemetry>,
}

impl Drop for SettlementGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut status = self.status.write().unwrap_or_else(|e| e.into_inner());
        if !status.is_terminal() {
            *status = RunStatus::Failed;
            self.telemetry.set_finished_now();
            let terminal = match self.emitter.take_terminal() {
                Some(event @ AgentEvent::Error { .. }) => event,
                _ => AgentEvent::Error {
                    message: "run panicked".to_string(),
                },
            };
            self.emitter.emit(terminal);
            self.terminal_notify.notify_waiters();
        }
    }
}

/// Internal handle for a single run.
struct RunHandle {
    status: Arc<SyncRwLock<RunStatus>>,
    cancel: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
    paused: Arc<AtomicBool>,
    pause_notify: Arc<Notify>,
    terminal_notify: Arc<Notify>,
    task_control: Arc<SyncMutex<Option<TaskControl>>>,
    steering_queue: Arc<SyncMutex<VecDeque<String>>>,
    join: JoinHandle<()>,
    cooperative_abort_grace: Option<Duration>,
    /// Human-readable task description for diagnostics/listing.
    task: String,
    emitter: Arc<SupervisedEmitter>,
    telemetry: Arc<RunTelemetry>,
    /// Per-run broadcast sender for `AgentEvent`s.
    ///
    /// Every run — whether created via [`RunSupervisor::spawn`] (pure future)
    /// or [`RunSupervisor::start`] (real agent) — gets its own broadcast
    /// channel so that [`attach`](RunSupervisor::attach) always works.
    /// Exactly one **terminal event** is broadcast when the run settles
    /// (completed/failed/aborted); the sender itself lives here for the
    /// supervisor's lifetime, so receivers must not rely on the channel
    /// closing — use [`RunSupervisor::wait_for_terminal`] to wait for the
    /// end of a run.
    events: tokio::sync::broadcast::Sender<AgentEvent>,
}

struct SupervisorState {
    runs: SyncRwLock<HashMap<RunId, RunHandle>>,
    next_id: AtomicU64,
    max_concurrent: Option<Arc<Semaphore>>,
    active_runs: Arc<AtomicUsize>,
    declassification_generation: Arc<AtomicU64>,
    latched_generation_taint:
        Arc<SyncRwLock<(u64, crate::safety::taint_airlock::SessionTaintState)>>,
    declassification_mutex: SyncMutex<()>,
    taint_cells: SyncMutex<
        Vec<(
            u64,
            std::sync::Weak<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
        )>,
    >,
    registered_parent_handles: SyncMutex<
        Vec<std::sync::Weak<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
    >,
}

/// Exclusive synchronization guard serializing [`RunSupervisor`] run spawns against
/// interactive `/taint clear` (`active_running_count() == 0` -> `save_final` -> generation bump).
pub struct SupervisorDeclassificationGuard<'a>(#[allow(dead_code)] std::sync::MutexGuard<'a, ()>);

/// Supervisor owning N concurrent agent runs.
///
/// Create with [`RunSupervisor::new`] (unbounded) or
/// [`RunSupervisor::with_max_concurrent`], then drive runs via
/// [`spawn`](Self::spawn), [`spawn_controlled`](Self::spawn_controlled),
/// [`start`](Self::start), or [`start_subagent`](Self::start_subagent).
#[derive(Clone)]
pub struct RunSupervisor {
    state: Arc<SupervisorState>,
}

impl Default for RunSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl RunSupervisor {
    /// Create an empty supervisor with unbounded concurrency.
    pub fn new() -> Self {
        Self {
            state: Arc::new(SupervisorState {
                runs: SyncRwLock::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                max_concurrent: None,
                active_runs: Arc::new(AtomicUsize::new(0)),
                declassification_generation: Arc::new(AtomicU64::new(0)),
                latched_generation_taint: Arc::new(SyncRwLock::new((
                    0,
                    crate::safety::taint_airlock::SessionTaintState::default(),
                ))),
                declassification_mutex: SyncMutex::new(()),
                taint_cells: SyncMutex::new(Vec::new()),
                registered_parent_handles: SyncMutex::new(Vec::new()),
            }),
        }
    }

    /// Create an empty supervisor capping the number of actively executing runs
    /// to `max_concurrent.max(1)`. Queued runs remain visible as [`RunStatus::Running`]
    /// and respond immediately to [`abort`](Self::abort).
    pub fn with_max_concurrent(max_concurrent: usize) -> Self {
        Self {
            state: Arc::new(SupervisorState {
                runs: SyncRwLock::new(HashMap::new()),
                next_id: AtomicU64::new(1),
                max_concurrent: Some(Arc::new(Semaphore::new(max_concurrent.max(1)))),
                active_runs: Arc::new(AtomicUsize::new(0)),
                declassification_generation: Arc::new(AtomicU64::new(0)),
                latched_generation_taint: Arc::new(SyncRwLock::new((
                    0,
                    crate::safety::taint_airlock::SessionTaintState::default(),
                ))),
                declassification_mutex: SyncMutex::new(()),
                taint_cells: SyncMutex::new(Vec::new()),
                registered_parent_handles: SyncMutex::new(Vec::new()),
            }),
        }
    }

    /// Acquire the spawn/declassification synchronization guard so callers (such as
    /// `Agent::declassify_session_taint_by_interactive_user`) can atomically verify
    /// `active_running_count() == 0`, persist the declassified checkpoint to disk,
    /// and bump `declassification_generation` without any concurrent spawn slipping in.
    pub fn acquire_declassification_guard(&self) -> SupervisorDeclassificationGuard<'_> {
        SupervisorDeclassificationGuard(
            self.state
                .declassification_mutex
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
        )
    }

    /// Bind a parent `SessionTaintState` handle to this supervisor's declassification
    /// generation lifecycle so `/taint clear` advances and clears it without polluting
    /// child-only [`Self::recorded_session_taint`] (`P0 #3`).
    pub fn register_parent_taint_handle(
        &self,
        handle: &Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
    ) {
        {
            let mut guard = handle.write().unwrap_or_else(|e| e.into_inner());
            let handle_gen = guard.declassification_generation();
            let prev_sup_gen = self
                .state
                .declassification_generation
                .fetch_max(handle_gen, Ordering::AcqRel);
            let synced_gen = prev_sup_gen.max(handle_gen);
            guard.advance_declassification_generation_to(synced_gen);
        }
        let mut handles = self
            .state
            .registered_parent_handles
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        handles.retain(|w| w.strong_count() > 0);
        let already_registered = handles
            .iter()
            .any(|w| w.upgrade().is_some_and(|arc| Arc::ptr_eq(&arc, handle)));
        if !already_registered {
            handles.push(Arc::downgrade(handle));
        }
    }

    /// Snapshot the active declassification generation, monotonic union of
    /// [`Self::recorded_session_taint`], all live registered parent taint handles
    /// in the current generation, and any active task-local subagent taint,
    /// together with the primary live registered parent taint sink (if any).
    pub fn inherited_parent_taint_snapshot(
        &self,
    ) -> (
        u64,
        crate::safety::taint_airlock::SessionTaintState,
        Option<Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>>,
    ) {
        let mut live_handles: Vec<
            Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
        > = Vec::new();
        {
            let mut handles = self
                .state
                .registered_parent_handles
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            handles.retain(|w| match w.upgrade() {
                Some(arc) => {
                    live_handles.push(arc);
                    true
                }
                None => false,
            });
        }
        let mut max_handle_gen = 0u64;
        for h in &live_handles {
            let g = h
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .declassification_generation();
            max_handle_gen = max_handle_gen.max(g);
        }
        if max_handle_gen > 0 {
            self.state
                .declassification_generation
                .fetch_max(max_handle_gen, Ordering::AcqRel);
        }
        let current_gen = self.declassification_generation();
        let mut combined = self.recorded_session_taint();
        combined.advance_declassification_generation_to(current_gen);
        let mut primary_sink: Option<
            Arc<SyncRwLock<crate::safety::taint_airlock::SessionTaintState>>,
        > = None;
        for h in live_handles {
            let snap = h.read().unwrap_or_else(|e| e.into_inner()).clone();
            if snap.declassification_generation() == current_gen {
                combined.merge(&snap);
                primary_sink = Some(h);
            }
        }
        if let Some(active) = current_inherited_subagent_taint() {
            if active.declassification_generation() == current_gen
                || !is_in_supervised_subagent_scope()
            {
                combined.merge(&active);
            }
        }
        combined.advance_declassification_generation_to(current_gen);
        (current_gen, combined, primary_sink)
    }

    /// Verify that `spec` was not created prior to an interactive `/taint clear`
    /// declassification (`P0 #3b`). Rejects any stale pre-declassification spec
    /// whenever it carries taint or was explicitly bound to an earlier generation.
    pub fn validate_subagent_spec_taint_generation(
        &self,
        spec: &SubagentStartSpec,
    ) -> Result<u64, StaleSubagentTaintGenerationError> {
        self.validate_subagent_spec_taint_generation_against(
            spec,
            self.declassification_generation(),
        )
    }

    fn validate_subagent_spec_taint_generation_against(
        &self,
        spec: &SubagentStartSpec,
        sup_gen: u64,
    ) -> Result<u64, StaleSubagentTaintGenerationError> {
        let sink_snapshot = spec
            .parent_taint_sink
            .as_ref()
            .map(|s| s.read().unwrap_or_else(|e| e.into_inner()).clone());
        let sink_gen = sink_snapshot.as_ref().map_or(
            0,
            crate::safety::taint_airlock::SessionTaintState::declassification_generation,
        );
        let current_generation = sup_gen.max(sink_gen);
        let carries_taint = spec.session_taint.is_tainted()
            || !spec.session_taint.provenance.is_empty()
            || sink_snapshot
                .as_ref()
                .is_some_and(|s| s.is_tainted() || !s.provenance.is_empty());

        if let Some((captured_gen, mismatch_sink_gen)) = spec.sink_generation_mismatch {
            return Err(StaleSubagentTaintGenerationError {
                captured_generation: captured_gen,
                current_generation: current_generation.max(mismatch_sink_gen),
                carries_taint,
            });
        }

        if spec.captured_taint_generation != current_generation
            && (carries_taint || spec.captured_generation_bound)
        {
            return Err(StaleSubagentTaintGenerationError {
                captured_generation: spec.captured_taint_generation,
                current_generation,
                carries_taint,
            });
        }
        Ok(current_generation)
    }

    /// Count all supervised runs currently in a non-terminal state (`Starting`,
    /// `Running`, or `Paused`). Synchronous and fail-closed (`P0 #2b`).
    pub fn active_running_count(&self) -> usize {
        let atomic_count = self.state.active_runs.load(Ordering::Acquire);
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let map_count = runs
            .values()
            .filter(|h| {
                !h.status
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_terminal()
            })
            .count();
        atomic_count.max(map_count)
    }

    /// Current monotonic interactive declassification generation (`P0 #2b`).
    pub fn declassification_generation(&self) -> u64 {
        self.state
            .declassification_generation
            .load(Ordering::Acquire)
    }

    /// Create an `Arc<RunSupervisor>` sharing the exact same underlying
    /// run table and concurrency cap.
    pub fn shared_clone(&self) -> Arc<RunSupervisor> {
        Arc::new(self.clone())
    }

    /// Spawn a generic future as a supervised run and return its [`RunId`].
    ///
    /// This is the **core testable primitive**: tests pass trivial futures
    /// (`async { Ok(()) }`, `async { Err(...) }`, a long `sleep`) and assert
    /// state transitions without needing a live LLM.
    ///
    /// The future runs on a dedicated tokio task. On completion the run's
    /// status becomes [`RunStatus::Completed`] (for `Ok`) or
    /// [`RunStatus::Failed`] (for `Err`) — **unless** the cancel flag was set
    /// first, in which case the status becomes [`RunStatus::Aborted`]
    /// regardless of the future's own outcome. If the future panics, an RAII
    /// guard settles the run to [`RunStatus::Failed`] and emits `AgentEvent::Error`.
    ///
    /// The `RunId` is allocated with a monotonic `fetch_add` on an internal
    /// [`AtomicU64`]; no dates/randomness are used.
    ///
    /// When the run settles, exactly one terminal event is broadcast on the
    /// run's event channel (after the status write) so that
    /// [`wait_for_terminal`](Self::wait_for_terminal) and `attach`
    /// subscribers observe the end of the run.
    pub async fn spawn<F>(&self, task: String, run: F) -> RunId
    where
        F: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let telemetry = Arc::new(RunTelemetry::new(None, 0, None, None));
        let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(telemetry));
        self.spawn_with_events(task, emitter, Arc::new(AtomicBool::new(false)), None, run)
            .await
    }

    /// Spawn a future with a cooperative [`RunPauseGate`] supporting [`pause`](Self::pause)
    /// and [`resume`](Self::resume).
    pub async fn spawn_controlled<F, Fut>(&self, task: String, build_run: F) -> RunId
    where
        F: FnOnce(RunPauseGate) -> Fut,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_notify = Arc::new(Notify::new());
        let paused = Arc::new(AtomicBool::new(false));
        let pause_notify = Arc::new(Notify::new());
        let steering_queue = Arc::new(SyncMutex::new(VecDeque::new()));
        let gate = RunPauseGate {
            paused: Arc::clone(&paused),
            cancel: Arc::clone(&cancel),
            pause_notify: Arc::clone(&pause_notify),
            cancel_notify: Arc::clone(&cancel_notify),
            steering_queue: Arc::clone(&steering_queue),
        };
        let run = build_run(gate);
        let telemetry = Arc::new(RunTelemetry::new(None, 0, None, None));
        let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(Arc::clone(
            &telemetry,
        )));
        self.spawn_with_options(
            task,
            emitter,
            telemetry,
            cancel,
            cancel_notify,
            paused,
            pause_notify,
            Arc::new(SyncMutex::new(None)),
            steering_queue,
            None,
            false,
            run,
        )
        .await
    }

    /// Shared status and event settlement for generic futures and agent runs.
    async fn spawn_with_events<F>(
        &self,
        task: String,
        emitter: Arc<SupervisedEmitter>,
        cancel: Arc<AtomicBool>,
        cooperative_abort_grace: Option<Duration>,
        run: F,
    ) -> RunId
    where
        F: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let telemetry = Arc::clone(&emitter.telemetry);
        self.spawn_with_options(
            task,
            emitter,
            telemetry,
            cancel,
            Arc::new(Notify::new()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(Notify::new()),
            Arc::new(SyncMutex::new(None)),
            Arc::new(SyncMutex::new(VecDeque::new())),
            cooperative_abort_grace,
            false,
            run,
        )
        .await
    }

    #[inline(never)]
    fn box_supervised_run_future<F>(
        run: F,
    ) -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>
    where
        F: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        Box::pin(run)
    }

    #[allow(clippy::too_many_arguments)]
    async fn spawn_with_options<F>(
        &self,
        task: String,
        emitter: Arc<SupervisedEmitter>,
        telemetry: Arc<RunTelemetry>,
        cancel: Arc<AtomicBool>,
        cancel_notify: Arc<Notify>,
        paused: Arc<AtomicBool>,
        pause_notify: Arc<Notify>,
        task_control: Arc<SyncMutex<Option<TaskControl>>>,
        steering_queue: Arc<SyncMutex<VecDeque<String>>>,
        cooperative_abort_grace: Option<Duration>,
        require_clean_terminal_event: bool,
        run: F,
    ) -> RunId
    where
        F: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.try_spawn_with_options(
            task,
            emitter,
            telemetry,
            cancel,
            cancel_notify,
            paused,
            pause_notify,
            task_control,
            steering_queue,
            cooperative_abort_grace,
            require_clean_terminal_event,
            None,
            run,
        )
        .await
        .expect("unconstrained spawn_with_options cannot fail taint generation check")
    }

    #[allow(clippy::too_many_arguments)]
    async fn try_spawn_with_options<F>(
        &self,
        task: String,
        emitter: Arc<SupervisedEmitter>,
        telemetry: Arc<RunTelemetry>,
        cancel: Arc<AtomicBool>,
        cancel_notify: Arc<Notify>,
        paused: Arc<AtomicBool>,
        pause_notify: Arc<Notify>,
        task_control: Arc<SyncMutex<Option<TaskControl>>>,
        steering_queue: Arc<SyncMutex<VecDeque<String>>>,
        cooperative_abort_grace: Option<Duration>,
        require_clean_terminal_event: bool,
        expected_taint_fence: Option<(u64, bool, bool)>,
        run: F,
    ) -> Result<RunId, StaleSubagentTaintGenerationError>
    where
        F: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        // Synchronize against concurrent `/taint clear` (`acquire_declassification_guard`)
        // and reserve an active run slot BEFORE re-checking `declassification_generation`.
        let _declassify_gate = self.acquire_declassification_guard();
        self.state.active_runs.fetch_add(1, Ordering::AcqRel);
        let sink_gen = telemetry
            .parent_taint_sink
            .as_ref()
            .map(|s| {
                s.read()
                    .unwrap_or_else(|e| e.into_inner())
                    .declassification_generation()
            })
            .unwrap_or(0);
        if sink_gen > 0 {
            self.state
                .declassification_generation
                .fetch_max(sink_gen, Ordering::AcqRel);
        }
        let sup_gen = self
            .state
            .declassification_generation
            .load(Ordering::Acquire);
        let spawn_gen = sup_gen.max(sink_gen);
        if let Some((captured_gen, carries_taint, bound)) = expected_taint_fence {
            if captured_gen != spawn_gen && (carries_taint || bound) {
                self.state.active_runs.fetch_sub(1, Ordering::AcqRel);
                return Err(StaleSubagentTaintGenerationError {
                    captured_generation: captured_gen,
                    current_generation: spawn_gen,
                    carries_taint,
                });
            }
        }
        let telemetry_gen = telemetry
            .session_taint
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .declassification_generation();
        let spawn_gen = spawn_gen.max(telemetry_gen);
        if spawn_gen > sup_gen {
            self.state
                .declassification_generation
                .fetch_max(spawn_gen, Ordering::AcqRel);
        }
        if let Some(ref sink) = telemetry.parent_taint_sink {
            sink.write()
                .unwrap_or_else(|e| e.into_inner())
                .advance_declassification_generation_to(spawn_gen);
        }
        let initial_taint_snap = {
            let mut guard = telemetry
                .session_taint
                .write()
                .unwrap_or_else(|e| e.into_inner());
            guard.advance_declassification_generation_to(spawn_gen);
            guard.clone()
        };
        latch_taint_for_live_generation(
            &self.state.latched_generation_taint,
            Some(&self.state.declassification_generation),
            spawn_gen,
            &initial_taint_snap,
        );

        let id = RunId(self.state.next_id.fetch_add(1, Ordering::Relaxed));
        telemetry.bind_supervisor_lifecycle_with_reservation(
            spawn_gen,
            Arc::clone(&self.state.declassification_generation),
            Some(Arc::clone(&self.state.latched_generation_taint)),
            Arc::clone(&self.state.active_runs),
            true,
        );
        let status = Arc::new(SyncRwLock::new(RunStatus::Running));
        let terminal_notify = Arc::new(Notify::new());

        let status_clone = Arc::clone(&status);
        let cancel_clone = Arc::clone(&cancel);
        let cancel_notify_clone = Arc::clone(&cancel_notify);
        let terminal_notify_clone = Arc::clone(&terminal_notify);
        let max_concurrent = self.state.max_concurrent.clone();
        let event_tx = emitter.tx.clone();
        let emitter_for_handle = Arc::clone(&emitter);
        let telemetry_for_task = Arc::clone(&telemetry);
        let boxed_run = Self::box_supervised_run_future(run);

        let join = crate::tools::workspace_root::spawn(async move {
            let mut guard = SettlementGuard {
                armed: true,
                status: Arc::clone(&status_clone),
                emitter: Arc::clone(&emitter),
                terminal_notify: Arc::clone(&terminal_notify_clone),
                telemetry: Arc::clone(&telemetry_for_task),
            };

            let _permit = if let Some(sem) = max_concurrent {
                tokio::select! {
                    permit = sem.acquire_owned() => match permit {
                        Ok(p) => Some(p),
                        Err(_) => return,
                    },
                    _ = wait_for_cancellation(&cancel_clone, &cancel_notify_clone) => {
                        let mut status = status_clone.write().unwrap_or_else(|e| e.into_inner());
                        if !status.is_terminal() {
                            *status = RunStatus::Aborted;
                            telemetry_for_task.set_finished_now();
                            emitter.emit(RunStatus::Aborted.terminal_event());
                            terminal_notify_clone.notify_waiters();
                        }
                        guard.armed = false;
                        return;
                    }
                }
            } else {
                None
            };

            let result = boxed_run.await;
            let mut status = status_clone.write().unwrap_or_else(|e| e.into_inner());
            if !status.is_terminal() {
                let captured_terminal = emitter.take_terminal();
                let recorded_caveat = telemetry_for_task
                    .caveat
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                // If the cancel flag was flipped (abort), treat the outcome as
                // Aborted regardless of what the future returned.
                let (final_status, terminal) = if cancel_clone.load(Ordering::Acquire) {
                    (RunStatus::Aborted, RunStatus::Aborted.terminal_event())
                } else {
                    match &result {
                        Ok(()) => match captured_terminal {
                            Some(event @ AgentEvent::Completed { .. })
                                if recorded_caveat.is_none() =>
                            {
                                (RunStatus::Completed, event)
                            }
                            Some(AgentEvent::Completed { message }) => {
                                let caveat = recorded_caveat
                                    .unwrap_or_else(|| "outcome not verified clean".to_string());
                                (
                                    RunStatus::CompletedWithCaveat,
                                    AgentEvent::CompletedWithCaveat { message, caveat },
                                )
                            }
                            Some(event @ AgentEvent::CompletedWithCaveat { .. }) => {
                                (RunStatus::CompletedWithCaveat, event)
                            }
                            _ if recorded_caveat.is_some() || require_clean_terminal_event => {
                                let caveat = recorded_caveat
                                    .unwrap_or_else(|| "outcome not verified clean".to_string());
                                let message = telemetry_for_task
                                    .final_output
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone()
                                    .unwrap_or_else(|| "run completed with caveat".to_string());
                                (
                                    RunStatus::CompletedWithCaveat,
                                    AgentEvent::CompletedWithCaveat { message, caveat },
                                )
                            }
                            _ => (RunStatus::Completed, RunStatus::Completed.terminal_event()),
                        },
                        Err(err) => {
                            let event = match captured_terminal {
                                Some(event @ AgentEvent::Error { .. }) => event,
                                _ => AgentEvent::Error {
                                    message: err.to_string(),
                                },
                            };
                            (RunStatus::Failed, event)
                        }
                    }
                };
                // Status first, THEN the terminal event (P0-3): any waiter woken
                // by the event must already observe the final status.
                *status = final_status;
                telemetry_for_task.set_finished_now();
                telemetry_for_task.record_terminal_payload(&terminal);
                emitter.emit(terminal);
                terminal_notify_clone.notify_waiters();
            }
            guard.armed = false;
        });

        {
            let mut cells = self
                .state
                .taint_cells
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cells.retain(|(_, w)| w.strong_count() > 0);
            cells.push((spawn_gen, Arc::downgrade(&telemetry.session_taint)));
            if let Some(ref sink) = telemetry.parent_taint_sink {
                cells.push((spawn_gen, Arc::downgrade(sink)));
            }
        }

        let handle = RunHandle {
            status,
            cancel,
            cancel_notify,
            paused,
            pause_notify,
            terminal_notify,
            task_control,
            steering_queue,
            join,
            cooperative_abort_grace,
            task,
            emitter: emitter_for_handle,
            telemetry,
            events: event_tx,
        };

        self.state
            .runs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, handle);
        Ok(id)
    }

    /// Build a real agent run from a [`crate::config::Config`] and spawn it.
    ///
    /// This constructs an [`crate::agent::Agent`] and calls
    /// [`Agent::run_task`](crate::agent::Agent::run_task). **Requires a live
    /// LLM** (a configured API client); tests should use [`spawn`](Self::spawn)
    /// instead.
    ///
    /// A per-run `tokio::sync::broadcast` channel is created and an emitter
    /// is wired onto the agent via
    /// [`Agent::with_event_emitter`](crate::agent::Agent::with_event_emitter)
    /// before `run_task` is called, so that [`attach`](Self::attach) returns a
    /// live subscriber that receives the agent's `AgentEvent`s.
    pub async fn start(&self, task: String, config: crate::config::Config) -> RunId {
        let max_depth = config.agent.max_subagent_depth;
        let (_current_gen, inherited_taint, parent_sink) = self.inherited_parent_taint_snapshot();
        let follow_up = FollowUpSpec {
            config: config.clone(),
            role_system_prompt: None,
            allowed_tools: None,
            read_only: config.plan_mode,
            max_subagent_depth: max_depth,
            workspace_root: None,
            tier: None,
            model_profile: None,
            parent_taint_sink: parent_sink.clone(),
        };
        let telemetry = Arc::new(RunTelemetry::new_with_cascade_and_taint(
            None,
            0,
            None,
            Some(follow_up),
            None,
            inherited_taint,
            parent_sink,
        ));
        let child_taint_scope = Arc::clone(&telemetry.session_taint);
        let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(Arc::clone(
            &telemetry,
        )));
        let agent_emitter = Arc::clone(&emitter);
        let agent_telemetry = Arc::clone(&telemetry);
        let cancel = Arc::new(AtomicBool::new(false));
        let agent_cancel = Arc::clone(&cancel);
        let cancel_notify = Arc::new(Notify::new());
        let agent_cancel_notify = Arc::clone(&cancel_notify);
        let paused = Arc::new(AtomicBool::new(false));
        let pause_notify = Arc::new(Notify::new());
        let steering_queue = Arc::new(SyncMutex::new(VecDeque::new()));
        let pause_gate = RunPauseGate {
            paused: Arc::clone(&paused),
            cancel: Arc::clone(&cancel),
            pause_notify: Arc::clone(&pause_notify),
            cancel_notify: Arc::clone(&cancel_notify),
            steering_queue: Arc::clone(&steering_queue),
        };
        let pre_task_control = TaskControl::new(Arc::clone(&cancel));
        let task_control_slot = Arc::new(SyncMutex::new(Some(pre_task_control.clone())));
        let supervisor_for_agent = self.shared_clone();
        // A forced cancellation still runs task teardown. Give it the
        // configured polite deadline plus the teardown engine's force grace
        // before resorting to JoinHandle::abort.
        let abort_grace = CANCELLATION_GRACE
            + Duration::from_secs(config.resources.teardown_deadline_secs)
            + Duration::from_secs(4);
        self.spawn_with_options(
            task.clone(),
            emitter,
            telemetry,
            cancel,
            cancel_notify,
            paused,
            pause_notify,
            task_control_slot,
            steering_queue,
            Some(abort_grace),
            true,
            ACTIVE_SUBAGENT_DEPTH.scope(
                (0, max_depth),
                ACTIVE_SUBAGENT_TAINT.scope(child_taint_scope, async move {
                    // A supervised run is unattended, so a backend that is not
                    // listening must be named here rather than surfacing later as
                    // an agent-loop "Network error" after five streaming retries.
                    let mut agent = tokio::select! {
                        res = async {
                            let preflight = crate::llm_doctor::preflight_endpoint(&config).await?;
                            if let Some(advisory) = preflight.advisory(&config) {
                                tracing::warn!("{advisory}");
                            }
                            anyhow::Ok(Box::new(Box::pin(crate::agent::Agent::new(config)).await?))
                        } => res?,
                        _ = wait_for_cancellation(&agent_cancel, &agent_cancel_notify) => {
                            return Err(crate::errors::AgentError::for_current_shutdown().into());
                        }
                    };
                    agent.configure_supervised_runtime(
                        agent_emitter.clone(),
                        pre_task_control,
                        supervisor_for_agent,
                        0,
                        max_depth,
                        None,
                        None,
                        false,
                    );

                    if pause_gate.wait_if_paused().await {
                        return Err(crate::errors::AgentError::for_current_shutdown().into());
                    }

                    // Normal cancellation checks get a chance to persist and exit.
                    // If a provider/tool is unresponsive, drop its future and persist
                    // the last resumable state before the supervisor announces abort.
                    let mut forced_cancel = false;
                    let result = tokio::select! {
                        result = Box::pin(agent.run_task(&task)) => result,
                        _ = async {
                            wait_for_cancellation(&agent_cancel, &agent_cancel_notify).await;
                            tokio::time::sleep(CANCELLATION_GRACE).await;
                        } => {
                            forced_cancel = true;
                            // Same typed mapping as the agent loop: a SIGTERM that
                            // latched the process-wide shutdown is Terminated, not a
                            // user cancel; a supervisor-only cancel stays Cancelled.
                            Err(crate::errors::AgentError::for_current_shutdown().into())
                        }
                    };
                    let final_agent_taint = agent.effective_session_taint();
                    if (final_agent_taint.is_tainted() || !final_agent_taint.provenance.is_empty())
                        && agent_telemetry.is_same_declassification_generation()
                    {
                        let spawn_gen = agent_telemetry
                            .spawn_declassification_gen
                            .load(Ordering::Acquire);
                        let mut guard = agent_telemetry
                            .session_taint
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        if agent_telemetry.is_same_declassification_generation()
                            && guard.declassification_generation() <= spawn_gen
                        {
                            guard.merge(&final_agent_taint);
                        }
                    }
                    agent_telemetry
                        .mutating_tool_calls
                        .store(agent.total_mutating_tool_calls(), Ordering::Release);
                    if result.is_ok() {
                        let fallback = agent.last_assistant_response().trim();
                        if !fallback.is_empty() {
                            let mut out = agent_telemetry
                                .final_output
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            if out.as_ref().is_none_or(|s| s.trim().is_empty()) {
                                *out = Some(fallback.to_string());
                            }
                        }
                    } else if let Err(ref err) = result {
                        let mut e = agent_telemetry
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if e.is_none() {
                            *e = Some(err.to_string());
                        }
                    }
                    let mut checkpoint_error = None;
                    if agent_cancel.load(Ordering::Acquire) {
                        if let Err(error) = agent.save_checkpoint(&task) {
                            agent_emitter.emit(AgentEvent::Error {
                                message: format!("Cancellation checkpoint save failed: {error}"),
                            });
                            checkpoint_error = Some(error);
                        }
                    }
                    let mut lifecycle_error = None;
                    if forced_cancel {
                        lifecycle_error = agent.finish_forced_cancel(&result).await;
                    }
                    if let Some(error) = checkpoint_error {
                        return Err(error);
                    }
                    if let Some(log_err) = lifecycle_error {
                        let msg = format!(
                            "Forced cancellation lifecycle persistence failed: {log_err:#}"
                        );
                        agent_emitter.emit(AgentEvent::Error {
                            message: msg.clone(),
                        });
                        *agent_telemetry
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(msg);
                        return match result {
                            Ok(()) => Err(log_err),
                            Err(err) => Err(err.context(format!(
                                "terminal task lifecycle persistence also failed: {log_err:#}"
                            ))),
                        };
                    }
                    result
                }),
            ),
        )
        .await
    }

    /// Spawn a supervised, tool-bearing subagent according to [`SubagentStartSpec`].
    ///
    /// Enforces `spec.depth <= spec.max_subagent_depth`, inherits parent `SafetyConfig`
    /// and `ComputerConfig` verbatim, shares the session `RunSupervisor`, pre-populates
    /// `TaskControl`, applies optional role prompts / tool allowlists / read-only policy,
    /// and scopes execution to the target [`crate::tools::workspace_root::WorkspaceRoot`].
    pub async fn start_subagent(&self, spec: SubagentStartSpec) -> anyhow::Result<RunId> {
        self.start_subagent_boxed(spec).await
    }

    #[inline(never)]
    fn start_subagent_boxed(
        &self,
        spec: SubagentStartSpec,
    ) -> std::pin::Pin<Box<dyn Future<Output = anyhow::Result<RunId>> + Send + '_>> {
        Box::pin(self.start_subagent_inner(spec))
    }

    async fn start_subagent_inner(&self, spec: SubagentStartSpec) -> anyhow::Result<RunId> {
        if spec.task.trim().is_empty() {
            anyhow::bail!("Subagent task cannot be empty");
        }
        if spec.depth > spec.max_subagent_depth {
            anyhow::bail!(
                "Subagent recursion depth limit exceeded: depth {} exceeds max_subagent_depth {}",
                spec.depth,
                spec.max_subagent_depth
            );
        }

        // Fence stale pre-declassification `SubagentStartSpec` BEFORE emitting telemetry,
        // registering active-child cells, or propagating taint back (`P0 #3b`).
        self.validate_subagent_spec_taint_generation(&spec)?;
        let spec_carries_taint = spec.session_taint.is_tainted()
            || !spec.session_taint.provenance.is_empty()
            || spec.parent_taint_sink.as_ref().is_some_and(|s| {
                let g = s.read().unwrap_or_else(|e| e.into_inner());
                g.is_tainted() || !g.provenance.is_empty()
            });
        let taint_fence = Some((
            spec.captured_taint_generation,
            spec_carries_taint,
            spec.captured_generation_bound,
        ));

        let resolved_role_prompt = match (&spec.role_system_prompt, &spec.role) {
            (Some(custom), _) if !custom.trim().is_empty() => Some(custom.clone()),
            (_, Some(role_name)) if !role_name.trim().is_empty() => {
                if let Some(known) =
                    crate::orchestration::swarm::AgentRole::from_str_name(role_name)
                {
                    Some(known.system_prompt().to_string())
                } else {
                    Some(format!(
                        "You are acting in the role of '{}'. Focus your work on that responsibility.",
                        role_name.trim()
                    ))
                }
            }
            _ => None,
        };

        let mut subagent_config = spec.config.clone();
        subagent_config.agent.max_subagent_depth = spec.max_subagent_depth;
        if spec.read_only {
            subagent_config.plan_mode = true;
        }
        Self::apply_subagent_cascade_target(
            &mut subagent_config,
            spec.tier,
            spec.model_profile.as_deref(),
        )?;
        let effective_root = spec
            .workspace_root
            .clone()
            .unwrap_or_else(crate::tools::workspace_root::current);

        let follow_up = FollowUpSpec {
            config: subagent_config.clone(),
            role_system_prompt: resolved_role_prompt.clone(),
            allowed_tools: spec.allowed_tools.clone(),
            read_only: spec.read_only,
            max_subagent_depth: spec.max_subagent_depth,
            workspace_root: Some(effective_root.clone()),
            tier: spec.tier,
            model_profile: spec.model_profile.clone(),
            parent_taint_sink: spec.parent_taint_sink.clone(),
        };

        let telemetry = Arc::new(RunTelemetry::new_with_cascade_and_taint(
            spec.role.clone(),
            spec.depth,
            spec.parent_id,
            Some(follow_up),
            spec.tier,
            spec.session_taint.clone(),
            spec.parent_taint_sink,
        ));
        let child_taint_scope = Arc::clone(&telemetry.session_taint);
        let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(Arc::clone(
            &telemetry,
        )));
        let agent_emitter = Arc::clone(&emitter);
        let agent_telemetry = Arc::clone(&telemetry);
        let operator_cancel = Arc::new(AtomicBool::new(false));
        let operator_cancel_for_task = Arc::clone(&operator_cancel);
        let child_cancel = Arc::new(AtomicBool::new(false));
        let child_cancel_for_task = Arc::clone(&child_cancel);
        let cancel_notify = Arc::new(Notify::new());
        let operator_cancel_notify = Arc::clone(&cancel_notify);
        let paused = Arc::new(AtomicBool::new(false));
        let pause_notify = Arc::new(Notify::new());
        let steering_queue = Arc::new(SyncMutex::new(VecDeque::new()));
        let pause_gate = RunPauseGate {
            paused: Arc::clone(&paused),
            cancel: Arc::clone(&operator_cancel),
            pause_notify: Arc::clone(&pause_notify),
            cancel_notify: Arc::clone(&cancel_notify),
            steering_queue: Arc::clone(&steering_queue),
        };

        let pre_task_control = TaskControl::new(Arc::clone(&child_cancel));
        let task_control_slot = Arc::new(SyncMutex::new(Some(pre_task_control.clone())));
        let supervisor_for_agent = self.shared_clone();
        let abort_grace = CANCELLATION_GRACE
            + Duration::from_secs(subagent_config.resources.teardown_deadline_secs)
            + Duration::from_secs(4);
        let task = spec.task;
        let allowed_tools = spec.allowed_tools;
        let read_only = spec.read_only;
        let depth = spec.depth;
        let max_depth = spec.max_subagent_depth;
        let timeout = spec.timeout;

        let id = self
            .try_spawn_with_options(
                task.clone(),
                emitter,
                telemetry,
                operator_cancel,
                cancel_notify,
                paused,
                pause_notify,
                task_control_slot,
                steering_queue,
                Some(abort_grace),
                true,
                taint_fence,
                crate::tools::workspace_root::scope(
                    effective_root,
                    ACTIVE_SUBAGENT_DEPTH.scope(
                        (depth, max_depth),
                        ACTIVE_SUBAGENT_TAINT.scope(child_taint_scope, async move {
                    let mut agent = tokio::select! {
                        res = async {
                            let preflight =
                                crate::llm_doctor::preflight_endpoint(&subagent_config).await?;
                            if let Some(advisory) = preflight.advisory(&subagent_config) {
                                tracing::warn!("{advisory}");
                            }
                            anyhow::Ok(Box::new(
                                Box::pin(crate::agent::Agent::new(subagent_config)).await?,
                            ))
                        } => res?,
                        _ = wait_for_cancellation(&operator_cancel_for_task, &operator_cancel_notify) => {
                            child_cancel_for_task.store(true, Ordering::Release);
                            return Err(crate::errors::AgentError::for_current_shutdown().into());
                        }
                    };
                    let allowed_set = allowed_tools.map(|list| {
                        list.into_iter()
                            .collect::<std::collections::HashSet<String>>()
                    });
                    agent.configure_supervised_runtime(
                        agent_emitter.clone(),
                        pre_task_control,
                        supervisor_for_agent,
                        depth,
                        max_depth,
                        resolved_role_prompt.as_deref(),
                        allowed_set,
                        read_only,
                    );

                    if pause_gate.wait_if_paused().await {
                        child_cancel_for_task.store(true, Ordering::Release);
                        return Err(crate::errors::AgentError::for_current_shutdown().into());
                    }

                    let mut forced_cancel = false;
                    let mut timed_out = false;
                    let run_future = async {
                        if let Some(limit) = timeout {
                            let res = agent
                                .run_task_bounded(
                                    &task,
                                    limit,
                                    format!("subagent timed out after {}s", limit.as_secs()),
                                    false,
                                )
                                .await;
                            if res.as_ref().is_err_and(|e| {
                                e.chain()
                                    .any(|c| c.is::<crate::api::client::WallClockBudgetExceeded>())
                            }) {
                                timed_out = true;
                            }
                            res
                        } else {
                            Box::pin(agent.run_task(&task)).await
                        }
                    };

                    let result = tokio::select! {
                        result = run_future => result,
                        _ = async {
                            wait_for_cancellation(&operator_cancel_for_task, &operator_cancel_notify).await;
                            child_cancel_for_task.store(true, Ordering::Release);
                            tokio::time::sleep(CANCELLATION_GRACE).await;
                        } => {
                            forced_cancel = true;
                            Err(crate::errors::AgentError::for_current_shutdown().into())
                        }
                    };

                    let final_agent_taint = agent.effective_session_taint();
                    if (final_agent_taint.is_tainted() || !final_agent_taint.provenance.is_empty())
                        && agent_telemetry.is_same_declassification_generation()
                    {
                        let spawn_gen = agent_telemetry
                            .spawn_declassification_gen
                            .load(Ordering::Acquire);
                        let mut guard = agent_telemetry
                            .session_taint
                            .write()
                            .unwrap_or_else(|e| e.into_inner());
                        if agent_telemetry.is_same_declassification_generation()
                            && guard.declassification_generation() <= spawn_gen
                        {
                            guard.merge(&final_agent_taint);
                        }
                    }
                    agent_telemetry
                        .mutating_tool_calls
                        .store(agent.total_mutating_tool_calls(), Ordering::Release);
                    if result.is_ok() {
                        let fallback = agent.last_assistant_response().trim();
                        if !fallback.is_empty() {
                            let mut out = agent_telemetry
                                .final_output
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            if out.as_ref().is_none_or(|s| s.trim().is_empty()) {
                                *out = Some(fallback.to_string());
                            }
                        }
                    } else if let Err(ref err) = result {
                        let mut e = agent_telemetry
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if timed_out {
                            let full = format!("{err:#}");
                            *e = Some(full.clone());
                            *agent_emitter
                                .terminal
                                .lock()
                                .unwrap_or_else(|p| p.into_inner()) =
                                Some(AgentEvent::Error { message: full });
                        } else if e.is_none() {
                            *e = Some(err.to_string());
                        }
                    }

                    let mut checkpoint_error = None;
                    if !timed_out && operator_cancel_for_task.load(Ordering::Acquire) {
                        if let Err(error) = agent.save_checkpoint(&task) {
                            agent_emitter.emit(AgentEvent::Error {
                                message: format!("Cancellation checkpoint save failed: {error}"),
                            });
                            checkpoint_error = Some(error);
                        }
                    }
                    let mut lifecycle_error = None;
                    if forced_cancel {
                        lifecycle_error = agent.finish_forced_cancel(&result).await;
                    }
                    if let Some(error) = checkpoint_error {
                        return Err(error);
                    }
                    if let Some(log_err) = lifecycle_error {
                        let msg =
                            format!("Forced cancellation lifecycle persistence failed: {log_err:#}");
                        agent_emitter.emit(AgentEvent::Error {
                            message: msg.clone(),
                        });
                        *agent_telemetry
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) = Some(msg);
                        return match result {
                            Ok(()) => Err(log_err),
                            Err(err) => Err(err.context(format!(
                                "terminal task lifecycle persistence also failed: {log_err:#}"
                            ))),
                        };
                    }
                    result
                        }),
                    ),
                ),
            )
            .await?;
        Ok(id)
    }

    /// Abort a run, allowing an agent to save its checkpoint before settlement.
    ///
    /// Returns `true` if the run existed, `false` otherwise. Aborting an
    /// already-settled run preserves its final status and event.
    pub async fn abort(&self, id: &RunId) -> bool {
        let (status, abort_handle, emitter, cooperative_grace, terminal_notify, telemetry) = {
            let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
            let Some(handle) = runs.get(id) else {
                return false;
            };
            {
                let status = handle.status.read().unwrap_or_else(|e| e.into_inner());
                if status.is_terminal() {
                    return true;
                }
            }
            handle.cancel.store(true, Ordering::Release);
            handle.cancel_notify.notify_waiters();
            handle.pause_notify.notify_waiters();
            if let Some(tc) = handle
                .task_control
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                if let Some(live) = tc.snapshot() {
                    let _ = tc.request_cancel(&live.id);
                }
            }
            (
                handle.status.clone(),
                handle.join.abort_handle(),
                handle.emitter.clone(),
                handle.cooperative_abort_grace,
                handle.terminal_notify.clone(),
                handle.telemetry.clone(),
            )
        };
        if let Some(grace) = cooperative_grace {
            let _ = tokio::time::timeout(grace, async {
                loop {
                    let notified = terminal_notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if status
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_terminal()
                    {
                        break;
                    }
                    notified.await;
                }
            })
            .await;
        }
        let mut should_abort = false;
        {
            let mut status = status.write().unwrap_or_else(|e| e.into_inner());
            if !status.is_terminal() {
                *status = RunStatus::Aborted;
                telemetry.set_finished_now();
                emitter.emit(RunStatus::Aborted.terminal_event());
                terminal_notify.notify_waiters();
                should_abort = true;
            }
        }
        if should_abort {
            abort_handle.abort();
        }
        true
    }

    /// Cooperatively abort every non-terminal run and return their [`RunId`]s
    /// sorted deterministically.
    pub async fn abort_all(&self) -> Vec<RunId> {
        let active_ids: Vec<RunId> = {
            let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
            let mut ids: Vec<RunId> = runs
                .iter()
                .filter(|(_, h)| {
                    !h.status
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_terminal()
                })
                .map(|(id, _)| *id)
                .collect();
            ids.sort();
            ids
        };
        let mut aborted = Vec::with_capacity(active_ids.len());
        for id in active_ids {
            if self.abort(&id).await {
                aborted.push(id);
            }
        }
        aborted
    }

    /// Read the current [`RunStatus`] of a run, or `None` if it doesn't exist.
    pub async fn status(&self, id: &RunId) -> Option<RunStatus> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        runs.get(id)
            .map(|h| *h.status.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Read a detailed [`SubagentSnapshot`] for `id`, or `None` if unknown.
    pub async fn status_detailed(&self, id: &RunId) -> Option<SubagentSnapshot> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        runs.get(id).map(|h| {
            h.telemetry.snapshot(
                *id,
                &h.task,
                *h.status.read().unwrap_or_else(|e| e.into_inner()),
            )
        })
    }

    /// Snapshot of all runs and their current statuses.
    pub async fn list(&self) -> Vec<(RunId, RunStatus)> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(runs.len());
        for (id, handle) in runs.iter() {
            out.push((
                *id,
                *handle.status.read().unwrap_or_else(|e| e.into_inner()),
            ));
        }
        out
    }

    /// Detailed snapshots of all runs, sorted deterministically by [`RunId`].
    pub async fn list_detailed(&self) -> Vec<SubagentSnapshot> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<SubagentSnapshot> = runs
            .iter()
            .map(|(id, h)| {
                h.telemetry.snapshot(
                    *id,
                    &h.task,
                    *h.status.read().unwrap_or_else(|e| e.into_inner()),
                )
            })
            .collect();
        out.sort_by_key(|s| s.id);
        out
    }

    /// Return the most recent `tail` log entries for `id`, or `None` if unknown.
    pub async fn logs(&self, id: &RunId, tail: usize) -> Option<Vec<SubagentLogEntry>> {
        self.logs_with_meta(id, tail).await.map(|s| s.entries)
    }

    /// Return the most recent `tail` log entries for `id` along with ring-buffer
    /// drop, tail-omission, and per-message character-truncation metadata.
    pub async fn logs_with_meta(&self, id: &RunId, tail: usize) -> Option<SubagentLogsSnapshot> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let handle = runs.get(id)?;
        let logs = handle
            .telemetry
            .logs
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let buffered_logs = logs.len();
        let total_logs_emitted = handle.telemetry.total_logs_emitted.load(Ordering::Relaxed);
        let dropped_logs = handle.telemetry.dropped_logs.load(Ordering::Relaxed);
        let messages_char_truncated = handle
            .telemetry
            .messages_char_truncated
            .load(Ordering::Relaxed);
        let start = buffered_logs.saturating_sub(tail);
        let entries: Vec<SubagentLogEntry> = logs.iter().skip(start).cloned().collect();
        let omitted_logs = dropped_logs.saturating_add(start as u64);
        let truncated = omitted_logs > 0 || messages_char_truncated > 0;
        let session_taint = if handle.telemetry.is_same_declassification_generation() {
            handle
                .telemetry
                .session_taint
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        } else {
            crate::safety::taint_airlock::SessionTaintState::default()
        };
        Some(SubagentLogsSnapshot {
            entries,
            buffered_logs,
            total_logs_emitted,
            dropped_logs,
            omitted_logs,
            messages_char_truncated,
            truncated,
            session_taint,
        })
    }

    /// Steer a supervised run with new operator/coordinator guidance.
    ///
    /// - For `Running` or `Paused` runs: enqueues `message` into [`TaskControl::enqueue_user_message`]
    ///   and the [`RunPauseGate`] steering queue, and logs a status event.
    /// - For `Completed` runs: spawns a follow-up subagent run carrying the prior task & output
    ///   plus the new guidance.
    /// - For `Failed` or `Aborted` runs: returns an error.
    pub async fn steer(&self, id: &RunId, message: String) -> anyhow::Result<SteerOutcome> {
        let trimmed = message.trim().to_string();
        if trimmed.is_empty() {
            anyhow::bail!("steering message cannot be empty");
        }

        enum Action {
            Live { queue_len: usize },
            FollowUp(Box<SubagentStartSpec>),
        }

        let action = {
            let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
            let handle = runs
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown run id: {id}"))?;
            let status = *handle.status.read().unwrap_or_else(|e| e.into_inner());
            match status {
                RunStatus::Running | RunStatus::Paused => {
                    const MAX_STEERING_QUEUE_LEN: usize = 100;
                    let tc_opt = handle
                        .task_control
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let mut sq = handle
                        .steering_queue
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if sq.len() >= MAX_STEERING_QUEUE_LEN
                        || tc_opt
                            .as_ref()
                            .is_some_and(|tc| tc.queued_message_count() >= MAX_STEERING_QUEUE_LEN)
                    {
                        anyhow::bail!(
                            "steering queue is full (max {} pending messages)",
                            MAX_STEERING_QUEUE_LEN
                        );
                    }
                    sq.push_back(trimmed.clone());
                    let mut queue_len = sq.len();
                    drop(sq);
                    if let Some(tc) = tc_opt {
                        let tc_len = tc.enqueue_user_message(trimmed.clone());
                        queue_len = queue_len.max(tc_len);
                    }
                    handle.emitter.emit(AgentEvent::Status {
                        message: format!("Steered {id}: {}", truncate_log_message(&trimmed, 120)),
                    });
                    Action::Live { queue_len }
                }
                RunStatus::Completed | RunStatus::CompletedWithCaveat => {
                    let follow_up_spec = handle
                        .telemetry
                        .follow_up
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let Some(follow_up) = follow_up_spec else {
                        let status_desc = if status == RunStatus::CompletedWithCaveat {
                            "caveated"
                        } else {
                            "completed"
                        };
                        anyhow::bail!(
                            "cannot steer {status_desc} run {id}: no agent configuration recorded for follow-up"
                        );
                    };
                    let prev_output = handle
                        .telemetry
                        .final_output
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let prev_caveat = handle
                        .telemetry
                        .caveat
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let prev_desc = if status == RunStatus::CompletedWithCaveat {
                        "previous task finished with caveat"
                    } else {
                        "previous completed task"
                    };
                    let caveat_section = match prev_caveat {
                        Some(ref cav)
                            if status == RunStatus::CompletedWithCaveat
                                && !cav.trim().is_empty() =>
                        {
                            format!("Previous caveat:\n{}\n\n", cav.trim())
                        }
                        _ => String::new(),
                    };
                    let follow_up_task = match prev_output {
                        Some(out) if !out.trim().is_empty() => format!(
                            "Follow-up guidance for your {prev_desc}.\n\n\
                             Previous task:\n{}\n\n\
                             {caveat_section}\
                             Your previous output:\n{}\n\n\
                             New guidance:\n{}",
                            handle.task,
                            out.trim(),
                            trimmed
                        ),
                        _ => format!(
                            "Follow-up guidance for your {prev_desc}.\n\n\
                             Previous task:\n{}\n\n\
                             {caveat_section}\
                             New guidance:\n{}",
                            handle.task, trimmed
                        ),
                    };
                    let (mut current_gen, mut combined_taint, registered_sink) =
                        self.inherited_parent_taint_snapshot();
                    let sink_to_attach = follow_up.parent_taint_sink.or(registered_sink);
                    if let Some(ref sink) = sink_to_attach {
                        let sink_snap = sink.read().unwrap_or_else(|e| e.into_inner()).clone();
                        let sink_gen = sink_snap.declassification_generation();
                        if sink_gen > current_gen {
                            self.state
                                .declassification_generation
                                .fetch_max(sink_gen, Ordering::AcqRel);
                            current_gen = sink_gen;
                            combined_taint = self.recorded_session_taint();
                        }
                        if sink_gen == current_gen {
                            combined_taint.merge(&sink_snap);
                        }
                    }
                    combined_taint.advance_declassification_generation_to(current_gen);
                    if handle.telemetry.is_same_declassification_generation() {
                        let target_taint = handle
                            .telemetry
                            .session_taint
                            .read()
                            .unwrap_or_else(|e| e.into_inner())
                            .clone();
                        combined_taint.merge(&target_taint);
                    }
                    let mut spec = SubagentStartSpec::new(follow_up_task, follow_up.config)
                        .with_depth(handle.telemetry.depth, follow_up.max_subagent_depth)
                        .with_read_only(follow_up.read_only)
                        .with_parent_id(*id)
                        .with_tier_opt(follow_up.tier)
                        .with_captured_taint_generation(current_gen)
                        .with_session_taint(combined_taint);
                    if let Some(role) = handle.telemetry.role.clone() {
                        spec = spec.with_role(role);
                    }
                    if let Some(prompt) = follow_up.role_system_prompt {
                        spec = spec.with_role_system_prompt(prompt);
                    }
                    if let Some(tools) = follow_up.allowed_tools {
                        spec = spec.with_allowed_tools(tools);
                    }
                    if let Some(ws) = follow_up.workspace_root {
                        spec = spec.with_workspace_root(ws);
                    }
                    if let Some(mp) = follow_up.model_profile {
                        spec = spec.with_model_profile(mp);
                    }
                    if let Some(sink) = sink_to_attach {
                        spec = spec.with_parent_taint_sink(sink);
                    }
                    Action::FollowUp(Box::new(spec))
                }
                RunStatus::Failed | RunStatus::Aborted => {
                    anyhow::bail!("cannot steer terminal run {id} ({status:?})");
                }
            }
        };

        match action {
            Action::Live { queue_len } => Ok(SteerOutcome::Queued { id: *id, queue_len }),
            Action::FollowUp(spec) => {
                let follow_up_id = self.start_subagent(*spec).await?;
                Ok(SteerOutcome::SpawnedFollowUp {
                    parent_id: *id,
                    follow_up_id,
                })
            }
        }
    }

    /// Attach to a run's event stream.
    ///
    /// Returns a live `tokio::sync::broadcast::Receiver<AgentEvent>` for the
    /// run's event channel, or `None` if the run id is unknown.
    ///
    /// Multiple callers can attach to the same run simultaneously — the
    /// underlying `tokio::sync::broadcast` channel fans out each emitted
    /// `AgentEvent` to every active subscriber.
    ///
    /// For runs created via [`start`](Self::start), the agent's events flow
    /// through this channel in real time. Every run — `spawn` or `start` —
    /// also broadcasts exactly one terminal event when it settles. The
    /// channel itself is **never closed** (the sender lives in the
    /// supervisor), so to wait for the end of a run use
    /// [`wait_for_terminal`](Self::wait_for_terminal) rather than blocking
    /// on `recv()`.
    pub async fn attach(&self, id: &RunId) -> Option<tokio::sync::broadcast::Receiver<AgentEvent>> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        runs.get(id).map(|h| h.events.subscribe())
    }

    /// Wait until the run `id` reaches a terminal status
    /// ([`RunStatus::Completed`], [`RunStatus::Failed`], or
    /// [`RunStatus::Aborted`]), draining the run's event stream into
    /// `on_event` as events arrive.
    ///
    /// Uses [`tokio::sync::Notify`] (zero polling) paired with `rx.recv()`
    /// so a settled run wakes immediately even when its terminal event was
    /// broadcast before the receiver attached or was lost to lag.
    ///
    /// Returns the terminal status, or `None` if the run id is unknown.
    pub async fn wait_for_terminal(
        &self,
        id: &RunId,
        mut rx: tokio::sync::broadcast::Receiver<AgentEvent>,
        mut on_event: impl FnMut(AgentEvent),
    ) -> Option<RunStatus> {
        let (status_arc, terminal_notify) = {
            let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
            let handle = runs.get(id)?;
            (
                Arc::clone(&handle.status),
                Arc::clone(&handle.terminal_notify),
            )
        };
        loop {
            let notified = terminal_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let st = *status_arc.read().unwrap_or_else(|e| e.into_inner());
            if st.is_terminal() {
                // Drain any queued events before reporting the settled run.
                loop {
                    match rx.try_recv() {
                        Ok(event) => on_event(event),
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
                return Some(st);
            }
            tokio::select! {
                ev = rx.recv() => {
                    match ev {
                        Ok(ev) => on_event(ev),
                        // All senders dropped: no further events can arrive.
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            return Some(*status_arc.read().unwrap_or_else(|e| e.into_inner()));
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    }
                }
                _ = &mut notified => {}
            }
        }
    }

    /// Event-driven wait for a single run to settle, returning [`SubagentOutcome`].
    pub async fn wait_result(
        &self,
        id: &RunId,
        timeout: Option<Duration>,
    ) -> anyhow::Result<SubagentOutcome> {
        let (status_arc, terminal_notify, telemetry) = {
            let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
            let handle = runs
                .get(id)
                .ok_or_else(|| anyhow::anyhow!("unknown run id: {id}"))?;
            (
                Arc::clone(&handle.status),
                Arc::clone(&handle.terminal_notify),
                Arc::clone(&handle.telemetry),
            )
        };

        let deadline = timeout.map(|d| tokio::time::Instant::now() + d);
        loop {
            let notified = terminal_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let st = *status_arc.read().unwrap_or_else(|e| e.into_inner());
            if st.is_terminal() {
                return Ok(telemetry.outcome(*id, st));
            }
            if let Some(dl) = deadline {
                let sleep = tokio::time::sleep_until(dl);
                tokio::pin!(sleep);
                tokio::select! {
                    _ = &mut notified => {}
                    _ = &mut sleep => {
                        anyhow::bail!("timed out waiting for run {id}");
                    }
                }
            } else {
                notified.await;
            }
        }
    }

    /// Event-driven wait for either the specified `ids` or all currently tracked runs.
    pub async fn wait_all(
        &self,
        ids: Option<&[RunId]>,
        timeout: Option<Duration>,
    ) -> anyhow::Result<Vec<SubagentOutcome>> {
        let target_ids: Vec<RunId> = match ids {
            Some(slice) => slice.to_vec(),
            None => {
                let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
                let mut all: Vec<RunId> = runs.keys().copied().collect();
                all.sort();
                all
            }
        };
        let deadline = timeout.map(|d| tokio::time::Instant::now() + d);
        let mut outcomes = Vec::with_capacity(target_ids.len());
        for id in target_ids {
            let remaining = match deadline {
                Some(dl) => {
                    let now = tokio::time::Instant::now();
                    if now >= dl {
                        // Still allow already-settled runs to return immediately.
                        Some(Duration::ZERO)
                    } else {
                        Some(dl.saturating_duration_since(now))
                    }
                }
                None => None,
            };
            outcomes.push(self.wait_result(&id, remaining).await?);
        }
        Ok(outcomes)
    }

    /// Pause a running run.
    ///
    /// Returns an error if the run does not exist or has already settled into
    /// a terminal status. Calling `pause` on an already-paused run is idempotent.
    pub async fn pause(&self, id: &RunId) -> anyhow::Result<()> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let handle = runs
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unknown run id: {id}"))?;
        let mut status = handle.status.write().unwrap_or_else(|e| e.into_inner());
        if status.is_terminal() {
            anyhow::bail!("cannot pause terminal run {id} ({:?})", *status);
        }
        if *status == RunStatus::Paused {
            return Ok(());
        }
        handle.paused.store(true, Ordering::Release);
        *status = RunStatus::Paused;
        handle.emitter.emit(AgentEvent::Status {
            message: "run paused".to_string(),
        });
        drop(status);
        handle.pause_notify.notify_waiters();
        if let Some(tc) = handle
            .task_control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            if let Some(live) = tc.snapshot() {
                let _ = tc.request_pause(&live.id);
            }
        }
        Ok(())
    }

    /// Resume a paused run.
    ///
    /// Returns an error if the run does not exist, has already settled into a
    /// terminal status, or is not currently [`RunStatus::Paused`].
    pub async fn resume(&self, id: &RunId) -> anyhow::Result<()> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let handle = runs
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unknown run id: {id}"))?;
        let mut status = handle.status.write().unwrap_or_else(|e| e.into_inner());
        if status.is_terminal() {
            anyhow::bail!("cannot resume terminal run {id} ({:?})", *status);
        }
        if *status != RunStatus::Paused {
            anyhow::bail!("run {id} is not paused ({:?})", *status);
        }
        handle.paused.store(false, Ordering::Release);
        *status = RunStatus::Running;
        handle.emitter.emit(AgentEvent::Status {
            message: "run resumed".to_string(),
        });
        drop(status);
        handle.pause_notify.notify_waiters();
        if let Some(tc) = handle
            .task_control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            if let Some(live) = tc.snapshot() {
                let _ = tc.request_resume(&live.id);
            }
        }
        Ok(())
    }

    /// Remove a settled (terminal) run handle from the supervisor.
    ///
    /// Returns `Ok(None)` if unknown, `Ok(Some(status))` if removed, or `Err`
    /// if the run is still active (`Running` or `Paused`).
    pub async fn remove(&self, id: &RunId) -> anyhow::Result<Option<RunStatus>> {
        let mut runs = self.state.runs.write().unwrap_or_else(|e| e.into_inner());
        let Some(handle) = runs.get(id) else {
            return Ok(None);
        };
        let status = *handle.status.read().unwrap_or_else(|e| e.into_inner());
        if !status.is_terminal() {
            anyhow::bail!("cannot remove active run {id} ({status:?})");
        }
        if handle.telemetry.is_same_declassification_generation() {
            let spawn_gen = handle
                .telemetry
                .spawn_declassification_gen
                .load(Ordering::Acquire);
            let snap = handle
                .telemetry
                .session_taint
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            latch_taint_for_live_generation(
                &self.state.latched_generation_taint,
                Some(&self.state.declassification_generation),
                spawn_gen,
                &snap,
            );
        }
        runs.remove(id);
        Ok(Some(status))
    }

    /// Drain and return all terminal run handles from the supervisor.
    pub async fn reap_terminal(&self) -> Vec<(RunId, RunStatus)> {
        let mut runs = self.state.runs.write().unwrap_or_else(|e| e.into_inner());
        let mut reaped = Vec::new();
        runs.retain(|id, handle| {
            let status = *handle.status.read().unwrap_or_else(|e| e.into_inner());
            if status.is_terminal() {
                if handle.telemetry.is_same_declassification_generation() {
                    let spawn_gen = handle
                        .telemetry
                        .spawn_declassification_gen
                        .load(Ordering::Acquire);
                    let snap = handle
                        .telemetry
                        .session_taint
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    latch_taint_for_live_generation(
                        &self.state.latched_generation_taint,
                        Some(&self.state.declassification_generation),
                        spawn_gen,
                        &snap,
                    );
                }
                reaped.push((*id, status));
                false
            } else {
                true
            }
        });
        reaped.sort_by_key(|(id, _)| *id);
        reaped
    }

    /// Emit an `AgentEvent` directly to a run's broadcast channel.
    ///
    /// This is primarily intended for testing fan-out without a live LLM:
    /// a test can [`spawn`](Self::spawn) a trivial future, [`attach`](Self::attach)
    /// multiple subscribers, then call this to push an event and verify every
    /// subscriber receives it.
    ///
    /// Returns `true` if the run existed, `false` otherwise.
    #[allow(dead_code)]
    pub(crate) async fn emit_event(&self, id: &RunId, event: AgentEvent) -> bool {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        match runs.get(id) {
            Some(h) => {
                h.emitter.emit(event);
                true
            }
            None => false,
        }
    }

    /// Read the monotonic `SessionTaintState` currently associated with `id`.
    pub async fn run_session_taint(
        &self,
        id: &RunId,
    ) -> Option<crate::safety::taint_airlock::SessionTaintState> {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        runs.get(id).map(|h| {
            if h.telemetry.is_same_declassification_generation() {
                h.telemetry
                    .session_taint
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            } else {
                crate::safety::taint_airlock::SessionTaintState::default()
            }
        })
    }

    /// Synchronously merge `taint` into run `id`'s live `telemetry.session_taint` and
    /// `latched_generation_taint` (and `parent_taint_sink` if already terminal) when
    /// `id` belongs to the current `declassification_generation`.
    pub fn merge_taint_into_run(
        &self,
        id: &RunId,
        taint: &crate::safety::taint_airlock::SessionTaintState,
    ) -> bool {
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        let Some(handle) = runs.get(id) else {
            return false;
        };
        let spawn_gen = handle
            .telemetry
            .spawn_declassification_gen
            .load(Ordering::Acquire);
        if self
            .state
            .declassification_generation
            .load(Ordering::Acquire)
            != spawn_gen
            || !handle.telemetry.is_same_declassification_generation()
        {
            return false;
        }
        {
            let mut guard = handle
                .telemetry
                .session_taint
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if self
                .state
                .declassification_generation
                .load(Ordering::Acquire)
                != spawn_gen
                || guard.declassification_generation() > spawn_gen
            {
                return false;
            }
            guard.merge(taint);
            guard.advance_declassification_generation_to(spawn_gen);
        }
        if !latch_taint_for_live_generation(
            &self.state.latched_generation_taint,
            Some(&self.state.declassification_generation),
            spawn_gen,
            taint,
        ) {
            return false;
        }
        if handle
            .status
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_terminal()
            || handle.telemetry.settled_flag.load(Ordering::Acquire)
        {
            if let Some(ref parent_sink) = handle.telemetry.parent_taint_sink {
                let mut sink_guard = parent_sink.write().unwrap_or_else(|e| e.into_inner());
                if self
                    .state
                    .declassification_generation
                    .load(Ordering::Acquire)
                    != spawn_gen
                    || sink_guard.declassification_generation() > spawn_gen
                {
                    return false;
                }
                sink_guard.merge(taint);
            }
        }
        true
    }

    /// Monotonically merge `taint` into run `id` (and propagate to its `parent_taint_sink` if already settled).
    /// Ignores taint updates from stale runs whose `declassification_generation` no longer matches the supervisor.
    pub async fn record_run_taint(
        &self,
        id: &RunId,
        taint: &crate::safety::taint_airlock::SessionTaintState,
    ) -> bool {
        self.merge_taint_into_run(id, taint)
    }

    /// Synchronously snapshot the monotonic union of all live, retained, and reaped
    /// subagent taint from the current `declassification_generation` tracked by this supervisor.
    pub fn recorded_session_taint(&self) -> crate::safety::taint_airlock::SessionTaintState {
        let current_gen = self.declassification_generation();
        let mut combined = crate::safety::taint_airlock::SessionTaintState::default();
        combined.advance_declassification_generation_to(current_gen);
        {
            let latched = self
                .state
                .latched_generation_taint
                .read()
                .unwrap_or_else(|e| e.into_inner());
            if latched.0 == current_gen {
                combined.merge(&latched.1);
            }
        }
        {
            let mut cells = self
                .state
                .taint_cells
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cells.retain(|(cell_gen, weak)| {
                if *cell_gen != current_gen {
                    return false;
                }
                if let Some(cell) = weak.upgrade() {
                    let guard = cell.read().unwrap_or_else(|e| e.into_inner());
                    combined.merge(&guard);
                    true
                } else {
                    false
                }
            });
        }
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        for handle in runs.values() {
            if handle
                .telemetry
                .spawn_declassification_gen
                .load(Ordering::Acquire)
                != current_gen
            {
                continue;
            }
            let guard = handle
                .telemetry
                .session_taint
                .read()
                .unwrap_or_else(|e| e.into_inner());
            combined.merge(&guard);
        }
        combined
    }

    /// Atomically advance `declassification_generation` and clear inherited/recorded
    /// supervised-subagent taint across all tracked runs, latched generation taint,
    /// and parent sinks on this supervisor upon an explicit foreground interactive `/taint clear` (`P0 #2b`).
    /// Strictly no-ops if invoked from inside a supervised subagent scope.
    pub fn declassify_session_taint_by_interactive_user(&self) -> usize {
        if is_in_supervised_subagent_scope() {
            return 0;
        }
        let guard = self.acquire_declassification_guard();
        self.declassify_session_taint_with_guard(&guard)
    }

    /// Execute supervisor taint declassification while already holding [`SupervisorDeclassificationGuard`].
    pub fn declassify_session_taint_with_guard(
        &self,
        _guard: &SupervisorDeclassificationGuard<'_>,
    ) -> usize {
        if is_in_supervised_subagent_scope() {
            return 0;
        }
        let mut prev_gen = self
            .state
            .declassification_generation
            .load(Ordering::Acquire);
        loop {
            let candidate = prev_gen.saturating_add(1);
            match self
                .state
                .declassification_generation
                .compare_exchange_weak(prev_gen, candidate, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break,
                Err(actual) => prev_gen = actual,
            }
        }
        let next_gen = prev_gen.saturating_add(1);
        let mut cleared = 0usize;
        {
            let mut latched = self
                .state
                .latched_generation_taint
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if latched.0 == prev_gen && (latched.1.is_tainted() || !latched.1.provenance.is_empty())
            {
                cleared += 1;
            }
            let mut clean = crate::safety::taint_airlock::SessionTaintState::default();
            clean.advance_declassification_generation_to(next_gen);
            *latched = (next_gen, clean);
        }
        {
            let mut cells = self
                .state
                .taint_cells
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cells.retain(|(cell_gen, weak)| {
                if let Some(cell) = weak.upgrade() {
                    let mut guard = cell.write().unwrap_or_else(|e| e.into_inner());
                    if guard.is_tainted() || !guard.provenance.is_empty() {
                        guard.declassify_by_interactive_user();
                        cleared += 1;
                    }
                    guard.advance_declassification_generation_to(next_gen);
                    *cell_gen >= next_gen
                } else {
                    false
                }
            });
        }
        {
            let mut parent_handles = self
                .state
                .registered_parent_handles
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            parent_handles.retain(|weak| {
                if let Some(cell) = weak.upgrade() {
                    let mut guard = cell.write().unwrap_or_else(|e| e.into_inner());
                    if guard.is_tainted() || !guard.provenance.is_empty() {
                        guard.declassify_by_interactive_user();
                        cleared += 1;
                    }
                    guard.advance_declassification_generation_to(next_gen);
                    true
                } else {
                    false
                }
            });
        }
        let runs = self.state.runs.read().unwrap_or_else(|e| e.into_inner());
        for handle in runs.values() {
            let mut guard = handle
                .telemetry
                .session_taint
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if guard.is_tainted() || !guard.provenance.is_empty() {
                guard.declassify_by_interactive_user();
                cleared += 1;
            }
            guard.advance_declassification_generation_to(next_gen);
            if let Some(ref sink) = handle.telemetry.parent_taint_sink {
                let mut sink_guard = sink.write().unwrap_or_else(|e| e.into_inner());
                if sink_guard.is_tainted() || !sink_guard.provenance.is_empty() {
                    sink_guard.declassify_by_interactive_user();
                    cleared += 1;
                }
                sink_guard.advance_declassification_generation_to(next_gen);
            }
        }
        cleared
    }

    /// Route `config` according to an optional 3-tier neural cascade target (`Reflex`,
    /// `Fast`, `Deep`) and/or an explicit `[models.<name>]` profile (`ML-03`).
    pub fn apply_subagent_cascade_target(
        config: &mut crate::config::Config,
        tier: Option<CascadeTier>,
        model_profile: Option<&str>,
    ) -> anyhow::Result<()> {
        let explicit_profile = model_profile.map(str::trim).filter(|s| !s.is_empty());
        if let Some(profile_name) = explicit_profile {
            let profile = find_model_profile_case_insensitive(config, profile_name)
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!("Unknown subagent model_profile '{profile_name}'")
                })?;
            apply_model_profile_to_config(config, &profile);
            return Ok(());
        }

        let Some(cascade_tier) = tier else {
            return Ok(());
        };

        match cascade_tier {
            CascadeTier::Reflex => {
                if let Some(profile) =
                    find_model_profile_case_insensitive(config, "reflex").cloned()
                {
                    apply_model_profile_to_config(config, &profile);
                } else if let Some(reflex_endpoint) = probe_coresident_reflex_endpoint() {
                    config.endpoint = reflex_endpoint;
                    config.model = crate::boot::model::SERVER_ALIAS.to_string();
                    config.context_length = crate::boot::model::FUNCTIONGEMMA_CTX_32K;
                    config.max_tokens = config.max_tokens.min(4_096);
                } else {
                    let boot_snap = crate::boot::model::snapshot_active_boot_server();
                    if let Some(ep) = boot_snap.endpoint_v1 {
                        config.endpoint = ep;
                        config.model = boot_snap
                            .model_id
                            .unwrap_or_else(|| crate::boot::model::SERVER_ALIAS.to_string());
                        config.context_length = boot_snap
                            .ctx_size
                            .unwrap_or(crate::boot::model::FUNCTIONGEMMA_CTX_32K);
                    }
                    config.max_tokens = config.max_tokens.min(4_096);
                }
            }
            CascadeTier::Fast => {
                if let Some(profile) = find_model_profile_case_insensitive(config, "fast").cloned()
                {
                    apply_model_profile_to_config(config, &profile);
                } else {
                    config.max_tokens = config.max_tokens.min(16_384);
                }
            }
            CascadeTier::Deep => {
                if let Some(profile) = find_model_profile_case_insensitive(config, "deep")
                    .or_else(|| find_model_profile_case_insensitive(config, "reasoning"))
                    .cloned()
                {
                    apply_model_profile_to_config(config, &profile);
                }
            }
        }
        Ok(())
    }
}

fn find_model_profile_case_insensitive<'a>(
    config: &'a crate::config::Config,
    name: &str,
) -> Option<&'a crate::config::ModelProfile> {
    config.models.get(name).or_else(|| {
        config
            .models
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    })
}

fn apply_model_profile_to_config(
    config: &mut crate::config::Config,
    profile: &crate::config::ModelProfile,
) {
    config.endpoint = profile.endpoint.clone();
    config.model = profile.model.clone();
    config.api_key = profile.api_key.clone();
    config.max_tokens = profile.max_tokens;
    config.temperature = profile.temperature;
    config.context_length = profile.context_length;
    config.extra_body = profile.extra_body.clone();
    if let Some(nfc) = profile.native_function_calling {
        config.agent.native_function_calling = nfc;
    }
    if let Some(mr) = profile.max_retries {
        config.retry.max_retries = mr;
    }
}

/// Probe a single loopback port for an OpenAI-compatible co-resident reflex server.
pub fn probe_coresident_reflex_port(port: u16) -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};

    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(15)).ok()?;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(30)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(40)));
    stream
        .write_all(b"GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .ok()?;
    let mut buf = [0u8; 1024];
    let n = stream.read(&mut buf).ok()?;
    if n == 0 {
        return None;
    }
    let resp = String::from_utf8_lossy(&buf[..n]);
    let lower = resp.to_ascii_lowercase();
    let is_http_200 = resp.starts_with("HTTP/1.1 200") || resp.starts_with("HTTP/1.0 200");
    let is_models_payload = lower.contains("\"data\"")
        || lower.contains("boot-assistant")
        || lower.contains("functiongemma")
        || lower.contains("\"object\":\"list\"")
        || lower.contains("\"object\": \"list\"");
    if is_http_200 && is_models_payload {
        Some(format!("http://127.0.0.1:{port}/v1"))
    } else {
        None
    }
}

/// Scan [`REFLEX_PORT_RANGE`] (`8798..=8808`) on `127.0.0.1` for an active co-resident reflex server.
pub fn probe_coresident_reflex_endpoint() -> Option<String> {
    for port in REFLEX_PORT_RANGE {
        if let Some(endpoint) = probe_coresident_reflex_port(port) {
            return Some(endpoint);
        }
    }
    None
}

#[cfg(test)]
mod cascade_and_taint_tests {
    use super::*;
    use crate::config::{Config, ModelProfile};
    use crate::safety::taint_airlock::{SessionTaintState, TaintKind};

    #[test]
    fn cascade_tier_parsing_and_profile_routing() {
        assert_eq!(
            CascadeTier::from_str_opt("reflex"),
            Some(CascadeTier::Reflex)
        );
        assert_eq!(CascadeTier::from_str_opt(" FAST "), Some(CascadeTier::Fast));
        assert_eq!(CascadeTier::from_str_opt("Deep"), Some(CascadeTier::Deep));
        assert_eq!(CascadeTier::from_str_opt("unknown"), None);

        let mut base = Config::default();
        base.models.insert(
            "reflex".to_string(),
            ModelProfile {
                endpoint: "http://127.0.0.1:8798/v1".to_string(),
                model: "boot-assistant".to_string(),
                context_length: 32_768,
                max_tokens: 2_048,
                ..Default::default()
            },
        );
        base.models.insert(
            "deep".to_string(),
            ModelProfile {
                endpoint: "http://127.0.0.1:8000/v1".to_string(),
                model: "inkling-2-mini-gsq-rco-q2k-xl".to_string(),
                context_length: 65_536,
                max_tokens: 32_768,
                ..Default::default()
            },
        );

        let mut reflex_cfg = base.clone();
        RunSupervisor::apply_subagent_cascade_target(
            &mut reflex_cfg,
            Some(CascadeTier::Reflex),
            None,
        )
        .unwrap();
        assert_eq!(reflex_cfg.endpoint, "http://127.0.0.1:8798/v1");
        assert_eq!(reflex_cfg.model, "boot-assistant");
        assert_eq!(reflex_cfg.max_tokens, 2_048);

        let mut deep_cfg = base.clone();
        RunSupervisor::apply_subagent_cascade_target(&mut deep_cfg, Some(CascadeTier::Deep), None)
            .unwrap();
        assert_eq!(deep_cfg.model, "inkling-2-mini-gsq-rco-q2k-xl");

        assert!(RunSupervisor::apply_subagent_cascade_target(
            &mut base,
            None,
            Some("missing-profile"),
        )
        .is_err());
    }

    #[test]
    fn probe_coresident_reflex_port_detects_local_openai_models_endpoint() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut req = [0u8; 256];
                let _ = sock.read(&mut req);
                let body = r#"{"object":"list","data":[{"id":"boot-assistant"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes());
            }
        });

        assert_eq!(
            probe_coresident_reflex_port(port),
            Some(format!("http://127.0.0.1:{port}/v1"))
        );
        let _ = handle.join();
    }

    #[test]
    fn subagent_taint_inheritance_and_parent_sink_merge_are_monotonic() {
        let parent_sink = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        parent_sink.write().unwrap().mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/tmp/outside.txt)",
        );

        let spec = SubagentStartSpec::new("inspect", Config::default())
            .with_tier(CascadeTier::Fast)
            .with_parent_taint_sink(Arc::clone(&parent_sink));
        assert!(spec.session_taint.personal_outside_workspace_ingested);

        let telemetry = RunTelemetry::new_with_cascade_and_taint(
            spec.role,
            spec.depth,
            spec.parent_id,
            None,
            spec.tier,
            spec.session_taint,
            spec.parent_taint_sink,
        );
        telemetry.session_taint.write().unwrap().mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://example.org)",
        );
        telemetry.set_finished_now();

        let merged_parent = parent_sink.read().unwrap().clone();
        assert!(merged_parent.has_combined_external_and_personal_taint());
    }

    #[tokio::test]
    async fn active_running_count_and_declassification_generation_fence_stale_child_settlement() {
        let sup = RunSupervisor::new();
        assert_eq!(sup.active_running_count(), 0);
        assert_eq!(sup.declassification_generation(), 0);

        let parent_sink = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        parent_sink.write().unwrap().mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://pre-clear.example)",
        );

        let notify = Arc::new(Notify::new());
        let notify_wait = Arc::clone(&notify);
        let run_id = sup
            .spawn("long-child".to_string(), async move {
                notify_wait.notified().await;
                Ok(())
            })
            .await;
        assert_eq!(sup.active_running_count(), 1);

        // Bind a stale generation-0 telemetry with `parent_sink` to simulate a late child
        // settling after `declassify_session_taint_by_interactive_user()` bumped generation.
        let stale_telemetry = RunTelemetry::new_with_cascade_and_taint(
            Some("worker".to_string()),
            1,
            None,
            None,
            None,
            parent_sink.read().unwrap().clone(),
            Some(Arc::clone(&parent_sink)),
        );
        let dummy_active = Arc::new(AtomicUsize::new(0));
        stale_telemetry.bind_supervisor_lifecycle(
            sup.declassification_generation(),
            Arc::clone(&sup.state.declassification_generation),
            Arc::clone(&dummy_active),
        );
        assert_eq!(dummy_active.load(Ordering::Acquire), 1);

        // Advance declassification generation (`0 -> 1`) and clear `parent_sink`.
        sup.declassify_session_taint_by_interactive_user();
        parent_sink
            .write()
            .unwrap()
            .declassify_by_interactive_user();
        assert_eq!(sup.declassification_generation(), 1);
        assert!(!parent_sink.read().unwrap().is_tainted());

        // Late settlement from generation-0 child MUST NOT merge pre-declassification taint back!
        stale_telemetry.set_finished_now();
        assert_eq!(dummy_active.load(Ordering::Acquire), 0);
        assert!(
            !parent_sink.read().unwrap().is_tainted(),
            "stale pre-declassification child settlement must be fenced from post-clear parent_sink"
        );
        assert!(
            !stale_telemetry
                .outcome(RunId(999), RunStatus::Completed)
                .session_taint
                .is_tainted(),
            "RunTelemetry::outcome must fence stale generation taint"
        );
        let mut late_taint = SessionTaintState::default();
        late_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://stale-run.example)",
        );
        assert!(
            !sup.record_run_taint(&run_id, &late_taint).await,
            "record_run_taint must ignore taint updates from stale declassification generation runs"
        );
        assert!(
            !sup.recorded_session_taint().is_tainted(),
            "stale pre-declassification runs must be fenced from recorded_session_taint"
        );

        // Release `run_id` and verify `active_running_count` drops back to 0.
        notify.notify_one();
        sup.wait_result(&run_id, Some(Duration::from_secs(2)))
            .await
            .expect("run_id settles");
        assert_eq!(sup.active_running_count(), 0);
    }

    #[tokio::test]
    async fn pending_tainted_subagent_spec_created_before_declassify_is_rejected_before_telemetry_or_cells(
    ) {
        let sup = RunSupervisor::new();
        assert_eq!(sup.declassification_generation(), 0);

        let parent_sink = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        sup.register_parent_taint_handle(&parent_sink);
        parent_sink.write().unwrap().mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://pre-clear-pending.example/feed)",
        );
        assert_eq!(parent_sink.read().unwrap().declassification_generation(), 0);

        // Capture a `SubagentStartSpec` at generation `g = 0` BEFORE `/taint clear`.
        let stale_spec = SubagentStartSpec::new("pending tainted child", Config::default())
            .with_parent_taint_sink(Arc::clone(&parent_sink));
        assert!(stale_spec.session_taint.is_tainted());
        assert_eq!(stale_spec.captured_taint_generation, 0);

        // Now perform `/taint clear` (`g = 0 -> g + 1 = 1`).
        sup.declassify_session_taint_by_interactive_user();
        assert_eq!(sup.declassification_generation(), 1);
        assert!(!parent_sink.read().unwrap().is_tainted());
        assert_eq!(parent_sink.read().unwrap().declassification_generation(), 1);
        assert!(!sup.recorded_session_taint().is_tainted());

        // Attempting to start the pre-clear tainted `SubagentStartSpec` MUST fail closed
        // with typed `StaleSubagentTaintGenerationError` BEFORE registering any run,
        // active count, or taint cell!
        let err = sup
            .start_subagent(stale_spec)
            .await
            .expect_err("stale pre-declassification SubagentStartSpec must be rejected");
        let typed = err
            .downcast_ref::<StaleSubagentTaintGenerationError>()
            .expect("error must downcast to typed StaleSubagentTaintGenerationError");
        assert_eq!(typed.captured_generation, 0);
        assert_eq!(typed.current_generation, 1);
        assert!(typed.carries_taint);

        assert_eq!(sup.active_running_count(), 0);
        assert!(
            sup.list().await.is_empty(),
            "rejected stale spec must not allocate a RunHandle or emit telemetry"
        );
        assert!(
            sup.state.taint_cells.lock().unwrap().is_empty(),
            "rejected stale spec must not register any taint_cells entry"
        );
        assert!(
            !parent_sink.read().unwrap().is_tainted(),
            "parent taint handle must remain clean"
        );
        assert!(
            !sup.recorded_session_taint().is_tainted(),
            "supervisor recorded_session_taint must remain clean"
        );

        // A fresh post-clear `SubagentStartSpec` at generation `1` captures generation `1`
        // and passes generation validation cleanly.
        let fresh_spec = SubagentStartSpec::new("fresh post-clear child", Config::default())
            .with_parent_taint_sink(Arc::clone(&parent_sink));
        assert_eq!(fresh_spec.captured_taint_generation, 1);
        assert!(!fresh_spec.session_taint.is_tainted());
        assert_eq!(
            sup.validate_subagent_spec_taint_generation(&fresh_spec),
            Ok(1)
        );
    }

    #[tokio::test]
    async fn latched_generation_taint_survives_reap_and_remove_and_resets_only_on_declassify() {
        let sup = RunSupervisor::new();
        let child_a = sup.spawn("child-a".to_string(), async { Ok(()) }).await;
        let child_b = sup.spawn("child-b".to_string(), async { Ok(()) }).await;
        sup.wait_all(None, Some(Duration::from_secs(2)))
            .await
            .unwrap();

        let mut ext_taint = SessionTaintState::default();
        ext_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://reaped-child.example)",
        );
        assert!(sup.merge_taint_into_run(&child_a, &ext_taint));

        let mut personal_taint = SessionTaintState::default();
        personal_taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/secret.txt)",
        );
        assert!(sup.merge_taint_into_run(&child_b, &personal_taint));

        // Remove child_a and reap_terminal child_b so zero RunHandles or strong taint_cells remain.
        assert_eq!(
            sup.remove(&child_a).await.unwrap(),
            Some(RunStatus::Completed)
        );
        let reaped = sup.reap_terminal().await;
        assert_eq!(reaped, vec![(child_b, RunStatus::Completed)]);
        assert!(sup.list().await.is_empty());

        // `recorded_session_taint()` MUST still report both taint axes from `latched_generation_taint`!
        let retained = sup.recorded_session_taint();
        assert!(
            retained.has_combined_external_and_personal_taint(),
            "reap_terminal/remove must never erase current-generation child taint: {retained:?}"
        );
        assert_eq!(retained.provenance.len(), 2);

        // Interactive declassification resets `latched_generation_taint` and saturates at `u64::MAX`.
        let guard = sup.acquire_declassification_guard();
        assert!(sup.declassify_session_taint_with_guard(&guard) >= 1);
        drop(guard);
        assert_eq!(sup.declassification_generation(), 1);
        assert!(!sup.recorded_session_taint().is_tainted());

        sup.state
            .declassification_generation
            .store(u64::MAX, Ordering::Release);
        sup.declassify_session_taint_by_interactive_user();
        assert_eq!(
            sup.declassification_generation(),
            u64::MAX,
            "declassification generation bump must saturate at u64::MAX without wrapping to 0"
        );
    }

    #[test]
    fn subagent_spec_with_session_taint_binds_generation_and_rejects_mismatched_sink_and_syncs_sup_gen(
    ) {
        let sup = RunSupervisor::new();
        assert_eq!(sup.declassification_generation(), 0);

        // 1. Registering a parent taint handle already at generation 2 advances `sup_gen` via `fetch_max`.
        let advanced_handle = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        advanced_handle
            .write()
            .unwrap()
            .declassify_by_interactive_user();
        advanced_handle
            .write()
            .unwrap()
            .declassify_by_interactive_user();
        assert_eq!(
            advanced_handle
                .read()
                .unwrap()
                .declassification_generation(),
            2
        );
        sup.register_parent_taint_handle(&advanced_handle);
        assert_eq!(
            sup.declassification_generation(),
            2,
            "register_parent_taint_handle must advance supervisor generation via fetch_max"
        );

        // 2. `with_session_taint` sets `captured_generation_bound = true`, and attaching a newer
        //    post-clear `parent_taint_sink` refuses to launder stale generation-0 taint into generation 2!
        let mut stale_gen0 = SessionTaintState::default();
        stale_gen0.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://gen0-stale.example)",
        );
        let mismatched_spec = SubagentStartSpec::new("launder attempt", Config::default())
            .with_session_taint(stale_gen0)
            .with_parent_taint_sink(Arc::clone(&advanced_handle));
        assert!(mismatched_spec.captured_generation_bound);
        assert_eq!(mismatched_spec.captured_taint_generation, 0);
        let err = sup
            .validate_subagent_spec_taint_generation(&mismatched_spec)
            .expect_err("mismatched sink generation must fail validation");
        assert_eq!(err.captured_generation, 0);
        assert_eq!(err.current_generation, 2);
        assert!(err.carries_taint);

        // 3. Even when supervisor generation is 0, attaching a stale generation-0 sink to a
        //    generation-1 bound spec is rejected.
        let sup_zero = RunSupervisor::new();
        let gen0_sink = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        let reverse_mismatch = SubagentStartSpec::new("reverse mismatch", Config::default())
            .with_captured_taint_generation(1)
            .with_parent_taint_sink(gen0_sink);
        assert!(sup_zero
            .validate_subagent_spec_taint_generation(&reverse_mismatch)
            .is_err());
    }

    #[tokio::test]
    async fn md9_taint_clear_race_fenced_against_settling_child_and_terminal_merge() {
        let sup = RunSupervisor::new();
        let parent_sink = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        sup.register_parent_taint_handle(&parent_sink);

        // 1. Hold `parent_sink.write()` while calling `telemetry.set_finished_now()` on a
        //    background thread: `active_running_count()` MUST remain 1 until `set_finished_now`
        //    completes its generation-checked merge into `parent_sink`, AND if generation bumps
        //    while `set_finished_now` is waiting for `parent_sink.write()`, the stale gen-0
        //    child taint MUST NOT merge into the post-clear generation-1 `parent_sink`!
        let mut child_taint = SessionTaintState::default();
        child_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "web_fetch(https://pre-clear-race.example)",
        );
        let telemetry = Arc::new(RunTelemetry::new_with_cascade_and_taint(
            Some("settling-child".to_string()),
            1,
            None,
            None,
            None,
            child_taint.clone(),
            Some(Arc::clone(&parent_sink)),
        ));
        telemetry.bind_supervisor_lifecycle_with_reservation(
            0,
            Arc::clone(&sup.state.declassification_generation),
            Some(Arc::clone(&sup.state.latched_generation_taint)),
            Arc::clone(&sup.state.active_runs),
            false,
        );
        assert_eq!(sup.active_running_count(), 1);

        let sink_write_hold = parent_sink.write().unwrap();
        let tel_bg = Arc::clone(&telemetry);
        let settle_handle = std::thread::spawn(move || {
            tel_bg.set_finished_now();
        });
        // Give `set_finished_now` time to enter `parent_sink.write()` (after passing the outer
        // generation check, BEFORE decrementing `active_runs`).
        std::thread::sleep(Duration::from_millis(25));
        assert_eq!(
            sup.active_running_count(),
            1,
            "active_running_count must stay 1 until settling taint merge finishes"
        );

        // Simulate a generation bump + sink clear right before `sink_write_hold` releases.
        sup.state
            .declassification_generation
            .store(1, Ordering::Release);
        {
            let mut latched = sup.state.latched_generation_taint.write().unwrap();
            let mut clean = SessionTaintState::default();
            clean.advance_declassification_generation_to(1);
            *latched = (1, clean);
        }
        drop(sink_write_hold);
        parent_sink
            .write()
            .unwrap()
            .advance_declassification_generation_to(1);
        settle_handle.join().expect("settle thread");

        assert_eq!(sup.active_running_count(), 0);
        assert!(
            !parent_sink.read().unwrap().is_tainted(),
            "post-clear generation-1 parent_sink must reject stale generation-0 settling taint"
        );
        assert!(
            !sup.recorded_session_taint().is_tainted(),
            "latched_generation_taint must remain clean after generation-1 clear"
        );

        // 2. Also verify `merge_taint_into_run` on an already-terminal run cannot re-taint
        //    `parent_sink` or `latched_generation_taint` after `/taint clear` advances generation!
        let sup2 = RunSupervisor::new();
        let sink2 = Arc::new(SyncRwLock::new(SessionTaintState::default()));
        sup2.register_parent_taint_handle(&sink2);
        let run_id = sup2
            .spawn("trivial".to_string(), async move { Ok(()) })
            .await;
        sup2.wait_result(&run_id, Some(Duration::from_secs(2)))
            .await
            .expect("trivial run settles");
        {
            let runs = sup2.state.runs.read().unwrap();
            assert_eq!(
                runs.get(&run_id)
                    .unwrap()
                    .telemetry
                    .spawn_declassification_gen
                    .load(Ordering::Acquire),
                0
            );
        }
        assert!(sup2.merge_taint_into_run(&run_id, &child_taint));
        assert!(sup2.recorded_session_taint().is_tainted());

        sup2.declassify_session_taint_by_interactive_user();
        assert_eq!(sup2.declassification_generation(), 1);
        assert!(!sup2.recorded_session_taint().is_tainted());
        assert!(!sink2.read().unwrap().is_tainted());
        assert!(
            !sup2.merge_taint_into_run(&run_id, &child_taint),
            "merge_taint_into_run on pre-clear run must fail closed after /taint clear"
        );
        assert!(!sup2.recorded_session_taint().is_tainted());
        assert!(!sink2.read().unwrap().is_tainted());
    }

    #[tokio::test]
    async fn subagent_timeout_preserves_context_when_inner_wall_budget_fires_first() {
        // Exercise the exact macOS CI scheduler-stall race in `start_subagent`:
        // `run_task` already emitted an inner `AgentEvent::Error { message: "Wall-clock timeout: 1s >= 1s" }`
        // into `SupervisedEmitter` before `run_task_bounded` wrapped the typed error with
        // `.context("subagent timed out after 0s")`. Both `outcome.error` and the terminal
        // broadcast `AgentEvent::Error` must surface the subagent timeout context.
        let sup = RunSupervisor::with_max_concurrent(2);
        let telemetry = Arc::new(RunTelemetry::new(None, 0, None, None));
        let emitter = Arc::new(SupervisedEmitter::new_with_telemetry(Arc::clone(
            &telemetry,
        )));
        let agent_emitter = Arc::clone(&emitter);
        let agent_telemetry = Arc::clone(&telemetry);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_notify = Arc::new(Notify::new());
        let paused = Arc::new(AtomicBool::new(false));
        let pause_notify = Arc::new(Notify::new());
        let task_control_slot = Arc::new(SyncMutex::new(None));
        let steering_queue = Arc::new(SyncMutex::new(VecDeque::new()));

        let mut rx = emitter.tx.subscribe();
        let id = sup
            .try_spawn_with_options(
                "slow timed task".to_string(),
                emitter,
                telemetry,
                cancel,
                cancel_notify,
                paused,
                pause_notify,
                task_control_slot,
                steering_queue,
                None,
                true,
                None,
                async move {
                    // Inner `run_task` emits diagnostic + terminal error before `run_task_bounded` wraps it.
                    agent_emitter.emit(AgentEvent::Error {
                        message: "Planning failed: Wall-clock timeout: 1s >= 1s".to_string(),
                    });
                    agent_emitter.emit_terminal(AgentEvent::Error {
                        message: "Wall-clock timeout: 1s >= 1s".to_string(),
                    });
                    let err = anyhow::Error::new(crate::api::client::WallClockBudgetExceeded {
                        elapsed_secs: 1,
                        limit_secs: 1,
                    })
                    .context("subagent timed out after 0s");
                    let timed_out = err
                        .chain()
                        .any(|c| c.is::<crate::api::client::WallClockBudgetExceeded>());
                    assert!(timed_out);
                    {
                        let mut e = agent_telemetry
                            .error
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        let full = format!("{err:#}");
                        *e = Some(full.clone());
                        *agent_emitter
                            .terminal
                            .lock()
                            .unwrap_or_else(|p| p.into_inner()) =
                            Some(AgentEvent::Error { message: full });
                    }
                    Err(err)
                },
            )
            .await
            .expect("spawn");

        let outcome = sup
            .wait_result(&id, Some(Duration::from_secs(2)))
            .await
            .expect("settles");
        assert_eq!(outcome.status, RunStatus::Failed);
        assert!(
            outcome
                .error
                .as_deref()
                .is_some_and(|e| e.contains("subagent timed out after 0s")
                    && e.contains("Wall-clock timeout: 1s >= 1s")),
            "expected contextualized subagent timeout error, got {:?}",
            outcome.error
        );
        let mut saw_subagent_timeout = false;
        while let Ok(ev) = rx.try_recv() {
            if let AgentEvent::Error { message } = ev {
                if message.contains("subagent timed out after 0s") {
                    saw_subagent_timeout = true;
                }
            }
        }
        assert!(
            saw_subagent_timeout,
            "terminal AgentEvent::Error must surface subagent timeout context"
        );
    }
}

#[cfg(test)]
#[path = "../../tests/unit/supervision/run_supervisor/run_supervisor_test.rs"]
mod tests;
