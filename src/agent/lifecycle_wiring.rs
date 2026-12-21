//! The main agent run on the typed task lifecycle (formal/DESIGN.md §9
//! phase 1).
//!
//! Behaviour of the run is unchanged: this only mirrors it into
//! [`crate::lifecycle::TaskMachine`] and the event log.
//!
//! | run moment                                   | task event                 |
//! |----------------------------------------------|----------------------------|
//! | `run_task` creates the checkpoint            | (new) → queued, `start`    |
//! | loop state enters `Executing`                | `planned`                  |
//! | `continue_execution` of an interrupted task  | `resume`, `start`          |
//! | run ends, `RunEnd::Completed` (clean)        | `succeed`                  |
//! | run ends, `RunEnd::Completed` (with caveat)  | `fail` (`completed_with_caveat`) |
//! | run ends, `RunEnd::Failed` (deadline/budget clock) | `timeout`            |
//! | run ends, `RunEnd::Failed` (anything else)   | `fail`                     |
//! | run ends, `RunEnd::Interrupted`/`Terminated` | `interrupt`                |
//!
//! The terminal event is derived from the same `RunEnd::classify` the CLI
//! reports as `outcome:`, so the log and the run summary cannot disagree.
//! The task id is the checkpoint `task_id`.
//!
//! | pause requested, loop reaches its safe point | `pause`                   |
//! | edit applied while paused                    | `edit`                     |
//! | resume requested (or after an edit)          | `resume`                   |
//! | run ends after a cancel request (Tasks pane) | `cancel` (not `interrupt`) |
//! | `run --fork-of` / fork from the Tasks pane   | (new) → queued, `parent`   |
//!
//! Pause, edit, resume and cancel come from the shared
//! [`TaskControl`](crate::lifecycle::control::TaskControl) and are acted on
//! only at the loop's safe point — the top of an iteration, between steps —
//! so a pause never interrupts a model call or a tool call.
//!
//! Not mapped yet (no main-loop site owns them today): `need_input` /
//! `input_arrived` (approval prompts), `verify` / `verified` / `reject`
//! (the completion gate).
//!
//! The agent itself is mirrored onto [`crate::lifecycle::AgentMachine`]
//! (type `main`, id `main-<8 hex>`): created idle with its first task,
//! `assign` when a task (or a resumed segment) starts, `block` / `unblock`
//! while its task is paused, `done` when the task ends, `stop` when the
//! agent is dropped. Its tasks carry it as `owner` and their terminal
//! records carry the measured `usage` — what `selfware agents` and the
//! Tasks pane's agent list project.

use super::Agent;
use crate::errors::{AgentError, RunEnd};
use crate::lifecycle::control::{LiveTask, TaskConstraints, TaskControl, TaskEdit, MAIN_AGENT};
use crate::lifecycle::{
    AgentEvent, AgentMachine, AgentState, ApplyError, Effect, Entity, Label, RecordedUsage,
    TaskEvent, TaskMachine, TaskState, Tracked,
};
use anyhow::Context as _;
use tracing::warn;

/// The terminal task event for a finished run, and its cause.
pub(crate) fn terminal_event_for_run(
    result: &anyhow::Result<()>,
    shutdown: Option<crate::ShutdownReason>,
    failure_mode: Option<&super::failure_mode::FailureMode>,
) -> (TaskEvent, String) {
    let first_line = |e: &anyhow::Error| e.to_string().lines().next().unwrap_or("").to_string();
    match RunEnd::classify(result, shutdown) {
        RunEnd::Completed => match failure_mode {
            Some(fm) if fm.is_clean_success() => {
                (TaskEvent::Succeed, "outcome completed".to_string())
            }
            Some(fm) => {
                let caveat = fm
                    .clean_success_caveat()
                    .and_then(|c| c.lines().next().map(str::to_string))
                    .filter(|c| !c.is_empty());
                let cause = match caveat {
                    Some(c) => format!("outcome completed_with_caveat: {c}"),
                    None => "outcome completed_with_caveat".to_string(),
                };
                (TaskEvent::Fail, cause)
            }
            None => (TaskEvent::Fail, "outcome completed_with_caveat".to_string()),
        },
        RunEnd::Interrupted => (
            TaskEvent::Interrupt,
            match result {
                Err(e) => format!("outcome interrupted: {}", first_line(e)),
                Ok(()) => "outcome interrupted: user interrupt".to_string(),
            },
        ),
        RunEnd::Terminated => (
            TaskEvent::Interrupt,
            "outcome terminated (SIGTERM)".to_string(),
        ),
        RunEnd::Failed => {
            let reason = match result {
                Err(e) => first_line(e),
                Ok(()) => "run timeout".to_string(),
            };
            if is_deadline_stop(result, shutdown) {
                (
                    TaskEvent::Timeout,
                    format!("outcome failed (deadline): {reason}"),
                )
            } else if shutdown.is_none()
                && result.as_ref().err().is_some_and(|e| {
                    e.chain().any(|c| {
                        matches!(
                            crate::errors::as_agent_error(c),
                            Some(AgentError::Cancelled)
                        )
                    })
                })
            {
                // Process exit semantics (`formal/SupervisionBounds.lean`) reserve exit 130
                // strictly for UNIX SIGINT (`ShutdownReason::UserInterrupt`), while in-session
                // task cancellation (`agent.cancelled = true` with `shutdown == None`) must
                // transition `TaskMachine` via `TaskEvent::Interrupt` so the checkpoint segment
                // remains resumable (`formal/TaskFsm.lean` P1).
                (
                    TaskEvent::Interrupt,
                    format!("outcome interrupted: {reason}"),
                )
            } else {
                (TaskEvent::Fail, format!("outcome failed: {reason}"))
            }
        }
    }
}

/// Why a finished run's resource teardown is not driven by
/// [`Effect::TeardownOwned`], or `None` when it is. `tracked` is the task's
/// lifecycle state after `lifecycle_finish`. Teardown still runs in every
/// case (a drain is never lost); this names why it had to run without the
/// effect, for the warning.
pub(crate) fn teardown_fallback_reason(
    effects: &[Effect],
    tracked: Option<TaskState>,
) -> Option<String> {
    if effects.contains(&Effect::TeardownOwned) {
        return None;
    }
    Some(match tracked {
        None => "no task lifecycle tracker for this run".to_string(),
        Some(s) if s.is_terminal() => format!(
            "the task was already `{s}` when the run ended, so no terminal transition was recorded"
        ),
        Some(s) => format!("the terminal transition from `{s}` was refused"),
    })
}

/// A failure caused by a clock running out (the run's own timeout, the wall
/// budget, or the per-call time cap), as opposed to any other failure.
/// Typed causes only.
fn is_deadline_stop(result: &anyhow::Result<()>, shutdown: Option<crate::ShutdownReason>) -> bool {
    if shutdown == Some(crate::ShutdownReason::Timeout) {
        return true;
    }
    let Err(e) = result else { return false };
    e.chain().any(|c| {
        c.is::<crate::api::client::WallClockBudgetExceeded>()
            || c.is::<crate::api::client::CallTimeBudgetExceeded>()
            || matches!(
                crate::errors::as_agent_error(c),
                Some(AgentError::CancelledWithReason(_))
            )
    })
}

impl Agent {
    /// Apply `event` to the current task, propagating any enabled [`EventLog`]
    /// durability write failure ([`ApplyError::Log`]) while logging FSM
    /// transition refusals ([`ApplyError::Invalid`]).
    fn try_lifecycle_apply(
        &mut self,
        event: TaskEvent,
        cause: &str,
    ) -> anyhow::Result<Vec<Effect>> {
        let Some(task) = self.task_lifecycle.as_mut() else {
            return Ok(Vec::new());
        };
        let task_id = task.id().to_string();
        match task.apply(event, cause) {
            Ok(effects) => Ok(effects),
            Err(ApplyError::Invalid(inv)) => {
                warn!("task lifecycle ({task_id}): {inv}");
                Ok(Vec::new())
            }
            Err(err @ ApplyError::Log(_)) => Err(anyhow::Error::new(err).context(format!(
                "task lifecycle ({task_id}) failed to persist `{}`",
                event.label()
            ))),
        }
    }

    /// Apply `event` strictly to the current task, propagating both invalid
    /// transitions and [`EventLog`] persistence failures.
    fn try_lifecycle_apply_strict(
        &mut self,
        event: TaskEvent,
        cause: &str,
    ) -> anyhow::Result<Vec<Effect>> {
        let Some(task) = self.task_lifecycle.as_mut() else {
            return Ok(Vec::new());
        };
        let task_id = task.id().to_string();
        let label = event.label();
        task.apply(event, cause).with_context(|| {
            format!("task lifecycle ({task_id}) failed on required transition `{label}`")
        })
    }

    /// Apply `event` to this agent, propagating any enabled [`EventLog`]
    /// durability write failure ([`ApplyError::Log`]) while logging FSM refusals.
    fn try_agent_apply(&mut self, event: AgentEvent, cause: &str) -> anyhow::Result<()> {
        let Some(agent) = self.agent_lifecycle.as_mut() else {
            return Ok(());
        };
        let agent_id = agent.id().to_string();
        let label = event.label();
        match agent.apply(event, cause) {
            Ok(_) => Ok(()),
            Err(ApplyError::Invalid(inv)) => {
                warn!("agent lifecycle ({agent_id}): {inv}");
                Ok(())
            }
            Err(err @ ApplyError::Log(_)) => Err(anyhow::Error::new(err).context(format!(
                "agent lifecycle ({agent_id}) failed to persist `{label}`"
            ))),
        }
    }

    /// Apply `event` to this agent where the caller signature is infallible.
    fn agent_apply(&mut self, event: AgentEvent, cause: &str) {
        if let Err(e) = self.try_agent_apply(event, cause) {
            warn!("{e:#}");
        }
    }

    /// The agent takes `task_id`: recorded idle on its first task, then
    /// `assign`. A task it still holds that never reported an outcome is
    /// closed with `done` first, in those words. Propagates any [`EventLog`]
    /// write failure.
    fn try_lifecycle_agent_assign(&mut self, task_id: &str) -> anyhow::Result<()> {
        if self.agent_lifecycle.is_none() {
            let tracked: Tracked<AgentMachine> = Tracked::new(
                self.agent_id.clone(),
                AgentState::Idle,
                self.event_log.clone(),
            )
            .with_agent_type(MAIN_AGENT);
            tracked
                .try_record_created("agent started")
                .with_context(|| {
                    format!(
                        "agent lifecycle ({}) failed to persist initial creation record",
                        self.agent_id
                    )
                })?;
            self.agent_lifecycle = Some(tracked);
        }
        let held = self
            .agent_lifecycle
            .as_ref()
            .and_then(|a| a.state().task().map(str::to_string));
        if let Some(prev) = held {
            if prev == task_id {
                return Ok(());
            }
            self.try_agent_apply(
                AgentEvent::Done,
                &format!("task {prev} ended without reporting an outcome"),
            )?;
        }
        self.try_agent_apply(
            AgentEvent::Assign {
                task: task_id.to_string(),
            },
            &format!("assigned task {task_id}"),
        )
    }

    /// The agent is going away (dropped at session / process end).
    pub(super) fn lifecycle_stop_agent(&mut self) {
        if self
            .agent_lifecycle
            .as_ref()
            .is_some_and(|a| !a.is_terminal())
        {
            self.agent_apply(AgentEvent::Stop, "agent ended (session or process end)");
        }
    }

    /// This agent's lifecycle state, if it has worked on a task.
    pub fn agent_lifecycle_state(&self) -> Option<&AgentState> {
        self.agent_lifecycle.as_ref().map(|a| a.state())
    }

    /// A tracker still live when a new one takes over belongs to a run whose
    /// future was dropped before it reported an outcome. Record that as an
    /// interruption, in those words, instead of leaving it live forever.
    fn try_lifecycle_supersede(&mut self, next_id: &str) -> anyhow::Result<()> {
        if let Some(prev) = self.task_lifecycle.as_ref() {
            if !prev.is_terminal() && prev.id() != next_id {
                self.try_lifecycle_apply(
                    TaskEvent::Interrupt,
                    "run ended without reporting an outcome (superseded by a new task)",
                )?;
            }
        }
        Ok(())
    }

    /// `run_task`: the new task (its checkpoint `task_id`) is created queued
    /// and started, propagating any [`EventLog`] durability write failure.
    pub(super) fn try_lifecycle_begin_task(
        &mut self,
        task_id: &str,
        task: &str,
    ) -> anyhow::Result<()> {
        self.try_lifecycle_supersede(task_id)?;
        let preserve_pre_cancel = self.task_lifecycle.is_none()
            && self.cancelled.load(std::sync::atomic::Ordering::Relaxed);
        self.task_control.begin_task();
        if preserve_pre_cancel {
            self.cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.task_main_loop_base = Some(self.session_main_loop_tokens());
        let mut tracked: Tracked<TaskMachine> =
            Tracked::new(task_id, TaskState::Queued, self.event_log.clone())
                .with_task_type(Self::infer_task_type(task))
                .with_owner(self.agent_id.clone());
        let cause = match self.pending_fork_parent.take() {
            Some(parent) => {
                let cause = format!("forked from task {parent}");
                tracked = tracked.with_parent(parent);
                cause
            }
            None => "task created".to_string(),
        };
        tracked.try_record_created(&cause).with_context(|| {
            format!("task lifecycle ({task_id}) failed to persist task creation record")
        })?;
        self.task_lifecycle = Some(tracked);
        self.try_lifecycle_apply_strict(TaskEvent::Start, "run started")?;
        self.try_lifecycle_agent_assign(task_id)?;
        self.publish_live_task();
        Ok(())
    }

    /// Infallible convenience wrapper around [`Self::try_lifecycle_begin_task`]
    /// for callers/tests that do not return `Result`.
    #[cfg(test)]
    pub(super) fn lifecycle_begin_task(&mut self, task_id: &str, task: &str) {
        if let Err(err) = self.try_lifecycle_begin_task(task_id, task) {
            warn!(error = %err, "task lifecycle begin failed");
        }
    }

    /// `continue_execution`: an interrupted task resumes as a new segment
    /// (`resume`, then `start`). A task whose last recorded state is not
    /// `interrupted` (a failed task resumed with `--continue`, a crashed
    /// process, no record at all) opens a new segment with `from: null` and
    /// says why — the model never lets a terminal state other than
    /// `interrupted` be left. Inside an auto-continue chain the task is
    /// still live and nothing is recorded.
    pub(super) fn try_lifecycle_begin_resume(&mut self) -> Result<(), String> {
        let Some((task_id, task)) = self
            .current_checkpoint
            .as_ref()
            .map(|c| (c.task_id.clone(), c.task_description.clone()))
        else {
            return Ok(());
        };
        let in_memory = self
            .task_lifecycle
            .as_ref()
            .filter(|t| t.id() == task_id)
            .map(|t| *t.state());
        if in_memory.is_some_and(|s| !s.is_terminal()) {
            return Ok(()); // auto-continue chain: same run, same live task
        }
        let last = match in_memory {
            Some(state) => Some(state),
            None => self
                .event_log
                .last_state(Entity::Task, &task_id)?
                .and_then(|s| TaskState::from_label(&s)),
        };
        self.try_lifecycle_supersede(&task_id)
            .map_err(|e| format!("{e:#}"))?;
        let preserve_pre_cancel = self.task_lifecycle.is_none()
            && self.cancelled.load(std::sync::atomic::Ordering::Relaxed);
        self.task_control.begin_task();
        if preserve_pre_cancel {
            self.cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // The restored usage includes earlier segments whose main/side split
        // was not recorded: report the total only.
        self.task_main_loop_base = None;
        let task_type = Self::infer_task_type(&task);
        let log = self.event_log.clone();
        let agent = self.agent_id.clone();
        let assigned = task_id.clone();
        if last == Some(TaskState::Interrupted) {
            let mut tracked: Tracked<TaskMachine> =
                Tracked::new(task_id, TaskState::Interrupted, log)
                    .with_task_type(task_type)
                    .with_owner(agent);
            tracked
                .apply(TaskEvent::Resume, "resumed")
                .map_err(|e| format!("failed to persist resumed lifecycle transition: {e}"))?;
            self.task_lifecycle = Some(tracked);
        } else {
            let tracked: Tracked<TaskMachine> = Tracked::new(task_id, TaskState::Queued, log)
                .with_task_type(task_type)
                .with_owner(agent);
            let cause = match last {
                Some(s) => format!("new segment: resumed after last recorded state `{s}`"),
                None => "new segment: resumed with no earlier record".to_string(),
            };
            tracked
                .try_record_created(&cause)
                .map_err(|e| format!("failed to persist resumed lifecycle segment record: {e}"))?;
            self.task_lifecycle = Some(tracked);
        }
        self.try_lifecycle_apply_strict(TaskEvent::Start, "run resumed")
            .map_err(|e| format!("{e:#}"))?;
        self.try_lifecycle_agent_assign(&assigned)
            .map_err(|e| format!("{e:#}"))?;
        self.publish_live_task();
        Ok(())
    }

    /// Mirror the loop's `AgentState` into the task: entering `Executing`
    /// from planning is `planned`. Propagates any enabled [`EventLog`] write
    /// failure.
    pub(super) fn try_lifecycle_note_loop_state(&mut self) -> anyhow::Result<()> {
        let planning = self
            .task_lifecycle
            .as_ref()
            .is_some_and(|t| *t.state() == TaskState::Planning);
        if planning && self.loop_control.current_state_label() == "executing" {
            self.try_lifecycle_apply(TaskEvent::Planned, "executing")?;
        }
        Ok(())
    }

    /// The run ended with `result`: record the terminal transition (once).
    /// Always returns the terminal [`Effect`]s (including
    /// [`Effect::TeardownOwned`] fallback when persisting the terminal record
    /// failed) alongside any durability error so callers drain owned resources
    /// first and then surface the persistence failure instead of claiming `Ok(())`.
    pub(super) fn try_lifecycle_finish(
        &mut self,
        result: &anyhow::Result<()>,
    ) -> (Vec<Effect>, Option<anyhow::Error>) {
        self.try_lifecycle_finish_with_sync(result, |file| file.sync_data())
    }

    pub(super) fn try_lifecycle_finish_with_sync<FSync>(
        &mut self,
        result: &anyhow::Result<()>,
        sync_fn: FSync,
    ) -> (Vec<Effect>, Option<anyhow::Error>)
    where
        FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
    {
        let Some(state) = self.task_lifecycle.as_ref().map(|t| *t.state()) else {
            let degraded = self.event_log.is_persistence_degraded().then(|| {
                anyhow::anyhow!("task lifecycle terminal persistence is degraded on EventLog")
            });
            return (Vec::new(), degraded);
        };
        if state.is_terminal() {
            let mut persistence_err: Option<anyhow::Error> = None;
            let mut wrote_done = false;
            if let Some((id, end)) = self
                .task_lifecycle
                .as_ref()
                .map(|t| (t.id().to_string(), *t.state()))
            {
                let still_assigned = self
                    .agent_lifecycle
                    .as_ref()
                    .and_then(|a| a.state().task())
                    .is_some_and(|held| held == id);
                if still_assigned {
                    match self.try_agent_apply(AgentEvent::Done, &format!("task {id} {end}")) {
                        Ok(()) => wrote_done = true,
                        Err(err) => persistence_err = Some(err),
                    }
                }
                if persistence_err.is_none() && self.event_log.is_persistence_degraded() {
                    persistence_err = Some(anyhow::anyhow!(
                        "task lifecycle ({id}) terminal persistence is degraded on EventLog"
                    ));
                }
                if persistence_err.is_none() && wrote_done {
                    if let Some(log_path) = self.event_log.path().map(std::path::Path::to_path_buf)
                    {
                        if let Err(err) = self.event_log.try_sync_data_with(sync_fn) {
                            persistence_err = Some(anyhow::Error::new(err).context(format!(
                                "task lifecycle ({id}) failed to sync terminal EventLog {}",
                                log_path.display()
                            )));
                        }
                    }
                }
            }
            return (Vec::new(), persistence_err);
        }
        let (mut event, mut cause) = terminal_event_for_run(
            result,
            crate::shutdown_reason(),
            self.last_run_failure_mode.as_ref(),
        );
        if event == TaskEvent::Interrupt && self.task_control.cancel_requested() {
            // The stop came from a cancel request, not Ctrl-C / SIGTERM: the
            // task was abandoned on purpose and is not resumable.
            event = TaskEvent::Cancel;
            cause = "cancelled by the user".to_string();
        }
        // Say in the task's own record what the teardown effect is about to
        // drain (its outcome is recorded per resource, owner = this task).
        if let Some(id) = self.task_lifecycle.as_ref().map(|t| t.id().to_string()) {
            let owned = crate::resources::ResourceRegistry::global()
                .owned_by(&id)
                .len();
            if owned > 0 {
                cause.push_str(&format!(
                    "; {owned} owned resource{} to drain",
                    if owned == 1 { "" } else { "s" }
                ));
            }
        }
        let mut persistence_err: Option<anyhow::Error> = None;
        if event == TaskEvent::Succeed && state == TaskState::Planning {
            // The planning turn itself produced the accepted answer.
            if let Err(err) =
                self.try_lifecycle_apply(TaskEvent::Planned, "answered in the planning turn")
            {
                persistence_err = Some(err);
            }
        }
        let usage = self.measured_task_usage();
        if let Some(task) = self.task_lifecycle.as_mut() {
            task.attach_usage(usage);
        }
        let mut effects = match self.try_lifecycle_apply(event, &cause) {
            Ok(eff) => eff,
            Err(err) => {
                if persistence_err.is_none() {
                    persistence_err = Some(err);
                }
                vec![Effect::TeardownOwned]
            }
        };
        if let Some((id, end)) = self
            .task_lifecycle
            .as_ref()
            .filter(|t| t.is_terminal())
            .map(|t| (t.id().to_string(), *t.state()))
        {
            if let Err(err) = self.try_agent_apply(AgentEvent::Done, &format!("task {id} {end}")) {
                if persistence_err.is_none() {
                    persistence_err = Some(err);
                }
            }
        }
        if persistence_err.is_none() {
            if let Some(log_path) = self.event_log.path().map(std::path::Path::to_path_buf) {
                let id = self
                    .task_lifecycle
                    .as_ref()
                    .map(|t| t.id().to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                if let Err(err) = self.event_log.try_sync_data_with(sync_fn) {
                    persistence_err = Some(anyhow::Error::new(err).context(format!(
                        "task lifecycle ({id}) failed to sync terminal EventLog {}",
                        log_path.display()
                    )));
                }
            }
        }
        if persistence_err.is_none() && self.event_log.is_persistence_degraded() {
            let id = self
                .task_lifecycle
                .as_ref()
                .map(|t| t.id().to_string())
                .unwrap_or_else(|| "unknown".to_string());
            persistence_err = Some(anyhow::anyhow!(
                "task lifecycle ({id}) terminal persistence is degraded on EventLog"
            ));
        }
        if !effects.contains(&Effect::TeardownOwned) && persistence_err.is_some() {
            effects.push(Effect::TeardownOwned);
        }
        self.publish_live_task();
        (effects, persistence_err)
    }

    /// Test-only infallible convenience wrapper around [`Self::try_lifecycle_finish`].
    #[cfg(test)]
    pub(crate) fn lifecycle_finish(&mut self, result: &anyhow::Result<()>) -> Vec<Effect> {
        let (effects, err) = self.try_lifecycle_finish(result);
        if let Some(err) = err {
            warn!(error = %err, "terminal task lifecycle persistence failed");
        }
        effects
    }

    /// The current task's lifecycle state, if a task is tracked.
    pub fn task_lifecycle_state(&self) -> Option<TaskState> {
        self.task_lifecycle.as_ref().map(|t| *t.state())
    }

    /// The control handle an in-process UI uses to pause, resume, cancel
    /// and edit this agent's task (see [`TaskControl`]).
    pub fn task_control(&self) -> TaskControl {
        self.task_control.clone()
    }

    /// The next `run_task` is a fork of finished task `parent`: it gets a new
    /// task id recorded with `parent` as its origin.
    pub fn set_fork_parent(&mut self, parent: impl Into<String>) {
        self.pending_fork_parent = Some(parent.into());
    }

    /// The current task's usage as measured by the client (Rule 4). The
    /// main/side split is the session main-loop counter's growth since the
    /// task started; it is left out when that start was not observed.
    pub(crate) fn measured_task_usage(&self) -> RecordedUsage {
        let usage = self.current_task_usage();
        let main = self.task_main_loop_base.map(|base| {
            let grown = self.session_main_loop_tokens().saturating_sub(base);
            usize::try_from(grown)
                .unwrap_or(usize::MAX)
                .min(usage.total_tokens)
        });
        RecordedUsage {
            total_tokens: usage.total_tokens,
            main_tokens: main,
            side_tokens: main.map(|m| usage.total_tokens - m),
            cost_usd: usage.cost_usd,
            cost_complete: usage.cost_complete,
        }
    }

    fn task_constraints(&self) -> TaskConstraints {
        TaskConstraints {
            max_turns: self.loop_control.max_iterations(),
            turns_used: self.loop_control.current_iteration(),
            token_budget: self.config.agent.max_budget_tokens.filter(|&b| b > 0),
            allowed_paths: self.config.safety.allowed_paths.clone(),
        }
    }

    /// The snapshot of the current task the Tasks pane shows.
    pub(crate) fn live_task_snapshot(&self) -> Option<LiveTask> {
        let task = self.task_lifecycle.as_ref()?;
        let checkpoint = self
            .current_checkpoint
            .as_ref()
            .filter(|c| c.task_id == task.id());
        let description = checkpoint
            .map(|c| c.task_description.clone())
            .unwrap_or_default();
        let original_description = checkpoint
            .and_then(|c| c.edited_description())
            .map(|e| e.original);
        let usage = self.measured_task_usage();
        Some(LiveTask {
            id: task.id().to_string(),
            agent: self.agent_id.clone(),
            task_type: Some(Self::infer_task_type(&description).to_string()),
            description,
            original_description,
            state: *task.state(),
            state_since: chrono::Utc::now(),
            step: self.loop_control.current_step(),
            constraints: self.task_constraints(),
            usage: (usage.total_tokens > 0 || usage.cost_usd.is_some()).then_some(usage),
            parent: task.parent().map(str::to_string),
            pause_pending: false,
            paused: self.task_paused(),
        })
    }

    /// Publish the current task's snapshot to the shared control.
    pub(super) fn publish_live_task(&self) {
        if let Some(live) = self.live_task_snapshot() {
            self.task_control.publish(live);
        }
    }

    /// The loop's safe point (top of an iteration, between steps): publish
    /// the snapshot, and if a pause or an edit was requested, pause here —
    /// recording `pause`, then `edit` for an applied edit, then `resume` —
    /// until the user resumes or cancels. Nothing is in flight while
    /// paused: the previous step's model and tool calls have completed.
    ///
    /// Time spent paused is measured and taken out of every wall clock the
    /// run is held to (`max_wall_secs` on both the agent and the API client
    /// side, and the deadline-based lifecycle `timeout` that follows from
    /// them); see `Agent::exclude_paused_time`.
    pub(super) async fn try_task_control_safe_point(&mut self) -> anyhow::Result<()> {
        let queued = self.task_control.take_queued_messages();
        if !queued.is_empty() {
            let count = queued.len();
            let joined = queued.join("\n\n");
            self.messages.push(crate::api::types::Message::user(format!(
                "[Live operator update received while running — incorporate this guidance now]:\n{joined}"
            )));
            self.emit_event(super::AgentEvent::Status {
                message: format!("📨 Injected {count} queued operator message(s) into active run"),
            });
        }
        self.publish_live_task();
        if !self.task_control.pause_requested() {
            return Ok(());
        }
        let pausable = self
            .task_lifecycle
            .as_ref()
            .is_some_and(|t| !t.is_terminal() && *t.state() != TaskState::Paused);
        if !pausable {
            self.task_control.clear_pause();
            return Ok(());
        }
        self.try_lifecycle_apply(TaskEvent::Pause, "paused by the user between steps")?;
        self.try_agent_apply(
            AgentEvent::Block {
                reason: "task paused".to_string(),
            },
            "its task was paused",
        )?;
        let paused_at = std::time::Instant::now();
        self.publish_live_task();
        self.emit_event(super::AgentEvent::Status {
            message: "Task paused between steps — resume, edit or cancel it in the Tasks pane"
                .to_string(),
        });
        let mut edited = false;
        loop {
            if self.is_cancelled() {
                self.exclude_paused_time(paused_at.elapsed());
                // The loop-top cancellation check ends the run next.
                return Ok(());
            }
            if let Some(edit) = self.task_control.take_edit() {
                let edit_res = self.try_apply_task_edit(edit);
                // Pause → edit → resume.
                self.task_control.clear_pause();
                if let Err(err) = edit_res {
                    self.exclude_paused_time(paused_at.elapsed());
                    return Err(err);
                }
                edited = true;
                break;
            }
            if self.task_control.take_resume() {
                break;
            }
            crate::supervision::health::record_heartbeat();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        self.exclude_paused_time(paused_at.elapsed());
        let cause = if edited {
            "resumed after an edit"
        } else {
            "resumed by the user"
        };
        self.try_lifecycle_apply(TaskEvent::Resume, cause)?;
        self.try_agent_apply(AgentEvent::Unblock, cause)?;
        self.publish_live_task();
        self.emit_event(super::AgentEvent::Status {
            message: format!("Task {cause}"),
        });
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) async fn task_control_safe_point(&mut self) {
        if let Err(err) = self.try_task_control_safe_point().await {
            warn!("{err:#}");
        }
    }

    /// Apply a user edit to the paused task: new constraints take effect
    /// for the rest of the run, the change is recorded as an `edit` event
    /// (with the measured usage at that moment) and delivered to the model
    /// as a user message, so the conversation says what changed. An edit
    /// that changes nothing records nothing; one that no longer validates
    /// (progress moved on since it was submitted) is reported, not applied.
    fn try_apply_task_edit(&mut self, mut edit: TaskEdit) -> anyhow::Result<()> {
        let Some(before) = self.live_task_snapshot() else {
            return Ok(());
        };
        if let Err(reason) = edit.validate(&before) {
            self.emit_event(super::AgentEvent::Status {
                message: format!("Edit not applied: {reason}"),
            });
            return Ok(());
        }
        if edit.token_budget != before.constraints.token_budget {
            let mut config = self.config.clone();
            config.agent.max_budget_tokens = edit.token_budget;
            if let Err(e) = self.install_config(config) {
                // Record and announce only what actually took effect.
                warn!("task edit: token budget not applied: {e}");
                self.emit_event(super::AgentEvent::Status {
                    message: format!("Edit: token budget not applied ({e})"),
                });
                edit.token_budget = before.constraints.token_budget;
            }
        }
        let Some(changes) = edit.changes(&before) else {
            return Ok(());
        };
        if edit.max_turns != before.constraints.max_turns {
            self.loop_control.set_max_iterations(edit.max_turns);
        }
        let description_changed = edit.description.trim() != before.description.trim();
        if description_changed {
            if let Some(cp) = self.current_checkpoint.as_mut() {
                // The first edit keeps what the task was started with, so
                // every report can say the description was edited.
                if cp.original_task_description.is_none() {
                    cp.original_task_description = Some(cp.task_description.clone());
                }
                cp.task_description = edit.description.trim().to_string();
            }
        }
        self.messages.push(crate::api::types::Message::user(format!(
            "Task updated: {changes}"
        )));
        let usage = self.measured_task_usage();
        if let Some(task) = self.task_lifecycle.as_mut() {
            task.attach_usage(usage);
        }
        self.try_lifecycle_apply(TaskEvent::Edit, &format!("edited: {changes}"))?;
        if description_changed && self.checkpoint_manager.is_some() {
            // The journal must not keep showing the old description until the
            // next cadence save (a crash before it would lose the edit).
            let description = edit.description.trim().to_string();
            if let Err(e) = self.save_checkpoint_forced(&description) {
                warn!("task edit: checkpoint not saved: {e}");
            }
        }
        Ok(())
    }

    /// The current task's description as edited mid-run, with the original
    /// (`None` when it was not edited).
    pub(crate) fn edited_task_description(
        &self,
    ) -> Option<crate::lifecycle::control::EditedDescription> {
        self.current_checkpoint
            .as_ref()
            .and_then(|c| c.edited_description())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/lifecycle_wiring/lifecycle_wiring_test.rs"]
mod tests;

#[cfg(test)]
mod resume_log_error_tests {
    use super::*;
    use crate::config::Config;
    use crate::lifecycle::EventLog;

    #[tokio::test]
    async fn resume_refuses_to_open_no_earlier_record_segment_when_event_log_unreadable_or_partial()
    {
        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();

        // 1. Unreadable current event log (directory occupying log path)
        let bad_log_path = dir.path().join("dir_events.jsonl");
        std::fs::create_dir(&bad_log_path).unwrap();
        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg.clone()).await.unwrap();
        agent.event_log = EventLog::at(&bad_log_path);
        agent.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
            "t-unreadable".to_string(),
            "Resume check".to_string(),
        ));
        let err = agent
            .try_lifecycle_begin_resume()
            .expect_err("unreadable log must refuse resume segment");
        assert!(
            err.contains("read failed") || err.contains("refusing to read non-regular file"),
            "{err}"
        );
        assert!(agent.task_lifecycle.is_none());

        // 2. Stale rotated `.1` record + unreadable current log must ALSO refuse resume!
        let partial_path = dir.path().join("partial.jsonl");
        let partial_rot = dir.path().join("partial.jsonl.1");
        let seed_log = EventLog::at(&partial_path);
        let tracked: Tracked<TaskMachine> =
            Tracked::new("t-partial", TaskState::Interrupted, seed_log);
        tracked.record_created("seed interrupted");
        std::fs::rename(&partial_path, &partial_rot).unwrap();
        std::fs::create_dir(&partial_path).unwrap();

        let mut agent2 = Agent::new(cfg).await.unwrap();
        agent2.event_log = EventLog::at(&partial_path);
        agent2.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
            "t-partial".to_string(),
            "Resume partial".to_string(),
        ));
        assert!(agent2.try_lifecycle_begin_resume().is_err());
        assert!(
            agent2.task_lifecycle.is_none(),
            "stale rotated state must not be resumed when current generation failed to read"
        );
    }

    #[tokio::test]
    async fn try_lifecycle_begin_task_fails_closed_when_event_log_unwritable() {
        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("regular_file_blocker");
        std::fs::write(&blocker, b"not a directory").unwrap();
        let unwritable_log = EventLog::at(blocker.join("events.jsonl"));

        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.event_log = unwritable_log.clone();

        let err = agent
            .try_lifecycle_begin_task("t-begin-unwritable", "Test task creation write failure")
            .expect_err("unwritable EventLog must fail try_lifecycle_begin_task");
        let rendered = format!("{err:#}");
        assert!(
            rendered.contains("failed to persist task creation record"),
            "{rendered}"
        );
        assert!(
            agent.task_lifecycle.is_none(),
            "failed creation persistence must not leave an unrecorded task tracker active"
        );
        assert!(unwritable_log.is_persistence_degraded());
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn try_lifecycle_begin_resume_fails_closed_when_event_log_write_fails() {
        use std::os::unix::fs::PermissionsExt;

        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let ro_dir = dir.path().join("ro_state");
        std::fs::create_dir_all(&ro_dir).unwrap();
        let log_path = ro_dir.join("events.jsonl");

        // Seed an Interrupted record, then make `events.jsonl` read-only (`0o444`) and
        // `ro_dir` read-only (`0o555`) so `last_state` reads cleanly while appending
        // `Resume` / `record_created` fails with EACCES.
        let seed_log = EventLog::at(&log_path);
        let tracked: Tracked<TaskMachine> =
            Tracked::new("t-ro-resume", TaskState::Interrupted, seed_log);
        tracked.try_record_created("seed interrupted").unwrap();

        std::fs::set_permissions(&log_path, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let can_write_as_root = std::fs::OpenOptions::new()
            .append(true)
            .open(&log_path)
            .is_ok();

        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];

        if !can_write_as_root {
            // 1. Resuming from Interrupted -> fails on `TaskEvent::Resume` append.
            let mut agent = Agent::new(cfg.clone()).await.unwrap();
            agent.event_log = EventLog::at(&log_path);
            agent.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
                "t-ro-resume".to_string(),
                "Resume interrupted over read-only log".to_string(),
            ));
            let err = agent
                .try_lifecycle_begin_resume()
                .expect_err("unwritable log must fail try_lifecycle_begin_resume on Resume");
            assert!(err.contains("failed to persist resumed lifecycle"), "{err}");
            assert!(agent.task_lifecycle.is_none());

            // 2. Resuming a task with no earlier record -> fails on `try_record_created`.
            let mut agent_new_seg = Agent::new(cfg).await.unwrap();
            agent_new_seg.event_log = EventLog::at(&log_path);
            agent_new_seg.current_checkpoint = Some(crate::checkpoint::TaskCheckpoint::new(
                "t-ro-no-record".to_string(),
                "Resume unrecorded task over read-only log".to_string(),
            ));
            let err2 = agent_new_seg.try_lifecycle_begin_resume().expect_err(
                "unwritable log must fail try_lifecycle_begin_resume on record_created",
            );
            assert!(
                err2.contains("failed to persist resumed lifecycle segment record"),
                "{err2}"
            );
            assert!(agent_new_seg.task_lifecycle.is_none());
        }

        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&log_path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    #[tokio::test]
    async fn try_lifecycle_finish_returns_persistence_error_while_preserving_teardown_effect() {
        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let log_dir = dir.path().join("state");
        std::fs::create_dir_all(&log_dir).unwrap();
        let log_path = log_dir.join("events.jsonl");

        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.event_log = EventLog::at(&log_path);
        agent.last_run_failure_mode = Some(crate::agent::failure_mode::FailureMode {
            kind: crate::agent::failure_mode::FailureKind::Success,
            evidence: "1 file modified; verification passed".to_string(),
            advice: "done".to_string(),
            restored_files: Vec::new(),
        });

        agent
            .try_lifecycle_begin_task("t-finish-io-fail", "Complete then fail terminal log write")
            .expect("initial creation and start succeed");
        assert_eq!(agent.task_lifecycle_state(), Some(TaskState::Planning));

        // Replace `events.jsonl` with a directory before terminal persistence so
        // writing the terminal transition fails deterministically even as root.
        std::fs::remove_file(&log_path).unwrap();
        std::fs::create_dir(&log_path).unwrap();

        let (effects, finish_err) = agent.try_lifecycle_finish(&Ok(()));
        assert!(
            effects.contains(&Effect::TeardownOwned),
            "Effect::TeardownOwned must still be returned so owned resources drain: {effects:?}"
        );
        let err = finish_err.expect("terminal EventLog write failure must return Some(err)");
        assert!(format!("{err:#}").contains("failed to persist"), "{err:#}");
        assert!(agent.event_log.is_persistence_degraded());

        // Also verify `finish_forced_cancel` surfaces terminal EventLog failure even on a
        // second call when `task_lifecycle` already transitioned to terminal before `AgentEvent::Done`
        // or while `event_log.is_persistence_degraded()` is latched.
        let forced_err = agent
            .finish_forced_cancel(&Ok(()))
            .await
            .expect("finish_forced_cancel must propagate terminal EventLog failure");
        assert!(
            format!("{forced_err:#}").contains("failed to persist")
                || format!("{forced_err:#}").contains("degraded"),
            "{forced_err:#}"
        );
    }

    #[tokio::test]
    async fn finish_forced_cancel_propagates_degraded_event_log_even_after_terminal_state() {
        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let log_dir = dir.path().join("state2");
        std::fs::create_dir_all(&log_dir).unwrap();
        let log_path = log_dir.join("events.jsonl");

        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.event_log = EventLog::at(&log_path);
        agent.last_run_failure_mode = Some(crate::agent::failure_mode::FailureMode {
            kind: crate::agent::failure_mode::FailureKind::Success,
            evidence: "verified".to_string(),
            advice: "ok".to_string(),
            restored_files: Vec::new(),
        });

        agent
            .try_lifecycle_begin_task("t-second-call", "Terminal then degraded repeat call")
            .unwrap();
        let (_eff1, err1) = agent.try_lifecycle_finish(&Ok(()));
        assert!(err1.is_none());
        assert!(agent.task_lifecycle_state().unwrap().is_terminal());

        // Now degrade `agent.event_log` (simulating `AgentEvent::Done` or prior log write failure
        // that latched `is_persistence_degraded` before `finish_forced_cancel` ran).
        std::fs::remove_file(&log_path).unwrap();
        std::fs::create_dir(&log_path).unwrap();
        let probe: Tracked<TaskMachine> = Tracked::new(
            "t-degrade-probe",
            TaskState::Queued,
            agent.event_log.clone(),
        );
        let _ = probe.try_record_created("trigger degrade");
        assert!(agent.event_log.is_persistence_degraded());

        let (_eff2, err2) = agent.try_lifecycle_finish(&Ok(()));
        assert!(
            err2.is_some(),
            "repeat try_lifecycle_finish must surface degraded EventLog instead of returning None"
        );
        let forced = agent.finish_forced_cancel(&Ok(())).await;
        assert!(
            forced.is_some(),
            "finish_forced_cancel(&Ok(())) must return Some(err) when EventLog persistence is degraded"
        );
    }

    #[tokio::test]
    async fn try_lifecycle_finish_syncs_terminal_event_log_and_propagates_sync_data_failure() {
        let _state = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("sync_events.jsonl");

        let mut cfg = Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            ..Config::default()
        };
        cfg.safety.allowed_paths = vec!["./**".to_string()];

        // 1. Verify terminal `sync_data()` runs AFTER both the terminal task record and
        //    trailing `AgentEvent::Done` record are appended to `events.jsonl`.
        let mut agent = Agent::new(cfg.clone()).await.unwrap();
        agent.event_log = EventLog::at(&log_path);
        agent.last_run_failure_mode = Some(crate::agent::failure_mode::FailureMode {
            kind: crate::agent::failure_mode::FailureKind::Success,
            evidence: "verified".to_string(),
            advice: "ok".to_string(),
            restored_files: Vec::new(),
        });
        agent
            .try_lifecycle_begin_task("t-sync-ok", "Terminal sync check")
            .unwrap();

        let synced_len = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let synced_len_probe = std::sync::Arc::clone(&synced_len);
        let (_effects, sync_ok_err) = agent.try_lifecycle_finish_with_sync(&Ok(()), move |file| {
            file.sync_data()?;
            synced_len_probe.store(file.metadata()?.len(), std::sync::atomic::Ordering::Release);
            Ok(())
        });
        assert!(sync_ok_err.is_none(), "{sync_ok_err:?}");
        assert!(
            synced_len.load(std::sync::atomic::Ordering::Acquire) > 0,
            "terminal EventLog sync hook must be invoked after writing terminal records"
        );
        let raw_log = std::fs::read_to_string(&log_path).unwrap();
        assert!(
            raw_log.contains("\"event\":\"done\""),
            "AgentEvent::Done must already be flushed in file before terminal sync_data(): {raw_log}"
        );

        // 2. Inject an explicit `sync_data()` I/O failure and verify `try_lifecycle_finish_with_sync`
        //    preserves `Effect::TeardownOwned` while returning the sync failure as `Some(err)`.
        let log_path_fail = dir.path().join("sync_fail_events.jsonl");
        let mut agent_fail = Agent::new(cfg).await.unwrap();
        agent_fail.event_log = EventLog::at(&log_path_fail);
        agent_fail
            .try_lifecycle_begin_task("t-sync-fail", "Terminal sync failure propagation")
            .unwrap();
        let cancel_err: anyhow::Result<()> = Err(crate::errors::AgentError::Cancelled.into());
        let (effects, err_opt) = agent_fail.try_lifecycle_finish_with_sync(&cancel_err, |_file| {
            Err(std::io::Error::other(
                "injected terminal EventLog sync_data failure",
            ))
        });
        assert!(
            effects.contains(&Effect::TeardownOwned),
            "Effect::TeardownOwned must still be returned when sync_data() fails: {effects:?}"
        );
        let sync_err =
            err_opt.expect("sync_data() failure must propagate from try_lifecycle_finish");
        let rendered = format!("{sync_err:#}");
        assert!(
            rendered.contains("failed to sync terminal EventLog")
                && rendered.contains("injected terminal EventLog sync_data failure"),
            "unexpected error: {rendered}"
        );
        assert!(
            agent_fail.event_log.is_persistence_degraded(),
            "sync_data() failure must latch EventLog::is_persistence_degraded"
        );
        assert_eq!(agent_fail.event_log.write_failures(), 1);
        assert!(
            agent_fail
                .event_log
                .last_write_error()
                .as_deref()
                .is_some_and(|e| e.contains("injected terminal EventLog sync_data failure")),
            "last_write_error must capture sync_data failure: {:?}",
            agent_fail.event_log.last_write_error()
        );
        assert!(
            agent_fail.event_log.read_all_strict().is_err(),
            "degraded EventLog after sync_data failure must fail read_all_strict closed"
        );

        #[cfg(unix)]
        {
            let real_dir = dir.path().join("real_sync_dir");
            std::fs::create_dir_all(&real_dir).unwrap();
            let real_log = real_dir.join("events.jsonl");
            std::fs::write(&real_log, "{}\n").unwrap();
            let link_dir = dir.path().join("symlink_sync_dir");
            std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
            let symlinked_parent_log = EventLog::at(link_dir.join("events.jsonl"));
            let sym_err = symlinked_parent_log
                .try_sync_data_with(|f| f.sync_data())
                .expect_err("try_sync_data_with must reject symlinked parent directory");
            assert!(
                sym_err.to_string().contains("symlink"),
                "expected symlink ancestor error, got: {sym_err}"
            );
            assert!(symlinked_parent_log.is_persistence_degraded());
            assert_eq!(symlinked_parent_log.write_failures(), 1);
        }
    }
}
