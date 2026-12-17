//! Swarm Coordinator
//!
//! The main swarm coordinator that manages agents, memory, decisions, and tasks.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use super::memory::SharedMemory;
use super::types::{
    Agent, AgentRole, AgentStatus, Decision, DecisionStatus, SwarmRunStatus, SwarmTask, TaskStatus,
    TaskTerminalReason,
};

/// Maximum number of completed/failed tasks retained in `Swarm::active_tasks`
/// before the oldest terminal entries are evicted.
pub const MAX_RETAINED_TASKS: usize = 512;

/// Maximum number of resolved/timed-out decisions retained in `Swarm::decisions`
/// before the oldest terminal entries are evicted.
pub const MAX_RETAINED_DECISIONS: usize = 512;

/// Conflict resolution strategy
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ConflictStrategy {
    /// Highest priority role wins
    #[default]
    PriorityWins,
    /// Highest confidence wins
    ConfidenceWins,
    /// Majority vote wins
    MajorityWins,
    /// Request human intervention
    HumanIntervention,
    /// Accept all (merge if possible)
    AcceptAll,
}

/// Agent swarm coordinator
pub struct Swarm {
    /// Agents in the swarm
    agents: HashMap<String, Agent>,
    /// Shared memory.
    ///
    /// Uses `std::sync::RwLock` intentionally: all lock acquisitions are brief
    /// (HashMap read/write) and never held across `.await` points, so async
    /// executor starvation is not a concern. Callers use the
    /// `unwrap_or_else(|e| e.into_inner())` pattern to recover from poisoning.
    memory: Arc<RwLock<SharedMemory>>,
    /// Active decisions
    decisions: HashMap<String, Decision>,
    /// Conflict resolution strategy
    conflict_strategy: ConflictStrategy,
    /// Minimum consensus threshold (0.0 - 1.0)
    consensus_threshold: f32,
    /// Task queue (pending tasks waiting to be executed)
    task_queue: Vec<SwarmTask>,
    /// Active and completed tasks (tasks that have been popped from queue)
    active_tasks: HashMap<String, SwarmTask>,
    /// Overall lifecycle status of this swarm run (terminal failure states are absorbing)
    run_status: SwarmRunStatus,
    /// Monotonic counter incremented on every task assignment or reassignment
    next_assignment_epoch: u64,
    /// Active `(task_id, agent_id) -> assignment_epoch` bindings
    agent_assignment_epochs: HashMap<(String, String), u64>,
    /// Timeout for pending decisions (seconds)
    decision_timeout_secs: u64,
    /// Optional shared resource pressure for task gating
    resource_pressure: Option<Arc<std::sync::RwLock<crate::resource::ResourcePressure>>>,
}

/// Swarm statistics
#[derive(Debug, Clone)]
pub struct SwarmStats {
    pub total_agents: usize,
    pub agents_by_role: HashMap<AgentRole, usize>,
    pub agents_by_status: HashMap<AgentStatus, usize>,
    pub pending_decisions: usize,
    pub queued_tasks: usize,
    pub average_trust: f32,
}

impl Swarm {
    /// Create new swarm
    pub fn new() -> Self {
        Self {
            agents: HashMap::new(),
            memory: Arc::new(RwLock::new(SharedMemory::new())),
            decisions: HashMap::new(),
            conflict_strategy: ConflictStrategy::default(),
            consensus_threshold: 0.6,
            task_queue: Vec::new(),
            active_tasks: HashMap::new(),
            run_status: SwarmRunStatus::Running,
            next_assignment_epoch: 0,
            agent_assignment_epochs: HashMap::new(),
            decision_timeout_secs: 300,
            resource_pressure: None,
        }
    }

    fn allocate_assignment_epoch(&mut self) -> u64 {
        self.next_assignment_epoch = self.next_assignment_epoch.saturating_add(1);
        self.next_assignment_epoch
    }

    /// Return the swarm run's current lifecycle status.
    pub fn run_status(&self) -> SwarmRunStatus {
        self.run_status
    }

    /// Return the latest monotonically allocated assignment epoch (`0` before any assignment).
    pub fn current_assignment_epoch(&self) -> u64 {
        self.next_assignment_epoch
    }

    /// Mark the swarm run `Completed` iff it is still `Running`, has no queued or
    /// `InProgress` tasks, and no task settled in a failed/partial state.
    /// Absorbing terminal failure states (`Failed`, `Cancelled`, `Aborted`, `TimedOut`)
    /// can never transition back to `Completed`.
    pub fn complete_run(&mut self) -> bool {
        if self.run_status.is_absorbing_failure() {
            return false;
        }
        if self.run_status == SwarmRunStatus::Completed {
            return true;
        }
        if !self.task_queue.is_empty() {
            return false;
        }
        let any_unsettled_or_failed = self.active_tasks.values().any(|t| {
            !matches!(t.status, TaskStatus::Completed)
                || t.terminal_reason
                    .is_some_and(|r| r != TaskTerminalReason::Completed)
        });
        if any_unsettled_or_failed {
            return false;
        }
        self.run_status = SwarmRunStatus::Completed;
        true
    }

    fn transition_run_to_absorbing_failure(
        &mut self,
        target: SwarmRunStatus,
        task_reason: TaskTerminalReason,
    ) -> bool {
        if self.run_status.is_terminal() {
            return false;
        }
        self.run_status = target;
        while let Some(mut queued) = self.task_queue.pop() {
            queued.status = TaskStatus::Failed;
            queued.terminal_reason = Some(task_reason);
            self.active_tasks.insert(queued.id.clone(), queued);
        }
        let mut to_release = Vec::new();
        for task in self.active_tasks.values_mut() {
            if !task.is_terminal() {
                task.status = TaskStatus::Failed;
                task.terminal_reason = Some(task_reason);
                to_release.extend(task.assigned_agents.iter().cloned());
            }
        }
        for agent_id in to_release {
            if let Some(agent) = self.agents.get_mut(&agent_id) {
                agent.set_idle();
            }
        }
        self.prune_completed_tasks();
        true
    }

    /// Transition the swarm run into the absorbing `Failed` terminal state.
    pub fn fail_run(&mut self) -> bool {
        self.transition_run_to_absorbing_failure(SwarmRunStatus::Failed, TaskTerminalReason::Failed)
    }

    /// Transition the swarm run into the absorbing `Cancelled` terminal state.
    pub fn cancel_run(&mut self) -> bool {
        self.transition_run_to_absorbing_failure(
            SwarmRunStatus::Cancelled,
            TaskTerminalReason::Cancelled,
        )
    }

    /// Transition the swarm run into the absorbing `Aborted` terminal state.
    pub fn abort_run(&mut self) -> bool {
        self.transition_run_to_absorbing_failure(
            SwarmRunStatus::Aborted,
            TaskTerminalReason::Aborted,
        )
    }

    /// Transition the swarm run into the absorbing `TimedOut` terminal state.
    pub fn timeout_run(&mut self) -> bool {
        self.transition_run_to_absorbing_failure(
            SwarmRunStatus::TimedOut,
            TaskTerminalReason::TimedOut,
        )
    }

    fn prune_completed_tasks(&mut self) {
        if self.active_tasks.len() <= MAX_RETAINED_TASKS {
            return;
        }
        let excess = self.active_tasks.len() - MAX_RETAINED_TASKS;
        let mut terminal: Vec<(u64, String)> = self
            .active_tasks
            .iter()
            .filter(|(_, task)| {
                matches!(
                    task.status,
                    TaskStatus::Completed | TaskStatus::Partial | TaskStatus::Failed
                )
            })
            .map(|(id, task)| (task.created_at, id.clone()))
            .collect();
        terminal.sort_unstable();
        for (_, id) in terminal.into_iter().take(excess) {
            self.active_tasks.remove(&id);
        }
    }

    fn prune_resolved_decisions(&mut self) {
        if self.decisions.len() <= MAX_RETAINED_DECISIONS {
            return;
        }
        let excess = self.decisions.len() - MAX_RETAINED_DECISIONS;
        let mut terminal: Vec<(u64, String)> = self
            .decisions
            .iter()
            .filter(|(_, decision)| {
                matches!(
                    decision.status,
                    DecisionStatus::Resolved | DecisionStatus::TimedOut
                )
            })
            .map(|(id, decision)| {
                (
                    decision.resolved_at.unwrap_or(decision.created_at),
                    id.clone(),
                )
            })
            .collect();
        terminal.sort_unstable();
        for (_, id) in terminal.into_iter().take(excess) {
            self.decisions.remove(&id);
        }
    }

    /// Set conflict strategy
    pub fn with_conflict_strategy(mut self, strategy: ConflictStrategy) -> Self {
        self.conflict_strategy = strategy;
        self
    }

    /// Set consensus threshold
    pub fn with_consensus_threshold(mut self, threshold: f32) -> Self {
        self.consensus_threshold = threshold.clamp(0.0, 1.0);
        self
    }

    /// Set decision timeout in seconds
    pub fn with_decision_timeout(mut self, secs: u64) -> Self {
        self.decision_timeout_secs = secs;
        self
    }

    /// Set shared resource pressure handle for task gating
    pub fn set_resource_pressure(
        &mut self,
        pressure: Arc<std::sync::RwLock<crate::resource::ResourcePressure>>,
    ) {
        self.resource_pressure = Some(pressure);
    }

    /// Sweep pending decisions that have exceeded the timeout, marking them
    /// as `TimedOut`. Returns the IDs of timed-out decisions.
    pub fn sweep_timed_out_decisions(&mut self) -> Vec<String> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let timeout = self.decision_timeout_secs;
        let mut timed_out = Vec::new();

        for (id, decision) in &mut self.decisions {
            if matches!(
                decision.status,
                DecisionStatus::Pending | DecisionStatus::Conflict
            ) && now.saturating_sub(decision.created_at) >= timeout
            {
                decision.status = DecisionStatus::TimedOut;
                decision.outcome = None;
                decision.resolved_at = Some(now);
                timed_out.push(id.clone());
            }
        }

        if !timed_out.is_empty() {
            timed_out.sort();
            self.prune_resolved_decisions();
        }
        timed_out
    }

    /// Add agent to swarm
    pub fn add_agent(&mut self, agent: Agent) -> String {
        let id = agent.id.clone();
        self.agents.insert(id.clone(), agent);
        id
    }

    /// Remove agent
    pub fn remove_agent(&mut self, id: &str) -> Option<Agent> {
        self.agents.remove(id)
    }

    /// Get agent
    pub fn get_agent(&self, id: &str) -> Option<&Agent> {
        self.agents.get(id)
    }

    /// Get agent mutably
    pub fn get_agent_mut(&mut self, id: &str) -> Option<&mut Agent> {
        self.agents.get_mut(id)
    }

    /// List agents
    pub fn list_agents(&self) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self.agents.values().collect();
        agents.sort_by(|a, b| a.id.cmp(&b.id));
        agents
    }

    /// List agents by role
    pub fn agents_by_role(&self, role: AgentRole) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self.agents.values().filter(|a| a.role == role).collect();
        agents.sort_by(|a, b| a.id.cmp(&b.id));
        agents
    }

    /// List idle agents
    pub fn idle_agents(&self) -> Vec<&Agent> {
        let mut agents: Vec<&Agent> = self
            .agents
            .values()
            .filter(|a| a.status == AgentStatus::Idle)
            .collect();
        agents.sort_by(|a, b| a.id.cmp(&b.id));
        agents
    }

    /// Get shared memory
    pub fn memory(&self) -> Arc<RwLock<SharedMemory>> {
        Arc::clone(&self.memory)
    }

    /// Create a decision.
    ///
    /// NOTE: the decision/vote API is currently library-only. No production
    /// execution path creates decisions — the multi-chat "consensus" step was
    /// removed because every agent self-voted at a fixed confidence and the
    /// resulting winner was deterministic (last finisher) and never used.
    /// The API is retained for embedders and remains covered by swarm tests.
    pub fn create_decision(&mut self, question: impl Into<String>, options: Vec<String>) -> String {
        self.prune_resolved_decisions();
        let decision = Decision::new(question, options);
        let id = decision.id.clone();
        self.decisions.insert(id.clone(), decision);
        id
    }

    /// Add vote to decision
    pub fn vote(
        &mut self,
        decision_id: &str,
        agent_id: &str,
        choice: impl Into<String>,
        confidence: f32,
        reasoning: impl Into<String>,
    ) -> Result<()> {
        if !confidence.is_finite() || !(0.0..=1.0).contains(&confidence) {
            return Err(anyhow!(
                "Vote confidence must be finite and within [0.0, 1.0], got {}",
                confidence
            ));
        }

        let agent = self
            .agents
            .get(agent_id)
            .ok_or_else(|| anyhow!("Agent not found: {}", agent_id))?;

        let decision = self
            .decisions
            .get_mut(decision_id)
            .ok_or_else(|| anyhow!("Decision not found: {}", decision_id))?;

        if !decision.is_pending() {
            return Err(anyhow!("Decision already resolved"));
        }

        let vote = super::types::Vote::new(agent_id, agent.role, choice, confidence, reasoning);
        decision.add_vote(vote);

        Ok(())
    }

    /// Resolve a decision
    pub fn resolve_decision(&mut self, decision_id: &str) -> Result<Option<String>> {
        let trust_scores: HashMap<String, f32> = self
            .agents
            .iter()
            .map(|(id, a)| (id.clone(), a.trust_score))
            .collect();

        let consensus_threshold = self.consensus_threshold;

        let outcome = {
            let decision = self
                .decisions
                .get_mut(decision_id)
                .ok_or_else(|| anyhow!("Decision not found: {}", decision_id))?;
            decision.resolve_with_threshold(&trust_scores, consensus_threshold)
        };
        self.prune_resolved_decisions();
        Ok(outcome)
    }

    /// List all decisions
    pub fn list_decisions(&self) -> Vec<&Decision> {
        let mut decisions: Vec<&Decision> = self.decisions.values().collect();
        decisions.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        decisions
    }

    /// Get a specific decision
    pub fn get_decision(&self, id: &str) -> Option<&Decision> {
        self.decisions.get(id)
    }

    /// List all tasks in the queue
    pub fn list_tasks(&self) -> Vec<&SwarmTask> {
        self.task_queue.iter().collect()
    }

    /// Get a specific task (checks both queued and active tasks)
    pub fn get_task(&self, id: &str) -> Option<&SwarmTask> {
        self.active_tasks
            .get(id)
            .or_else(|| self.task_queue.iter().find(|t| t.id == *id))
    }

    /// Handle conflict
    pub fn resolve_conflict(&mut self, decision_id: &str) -> Result<Option<String>> {
        // First, check the status without holding a mutable borrow.
        let status = self
            .decisions
            .get(decision_id)
            .ok_or_else(|| anyhow!("Decision not found: {}", decision_id))?
            .status;

        if status != DecisionStatus::Conflict {
            return Ok(self
                .decisions
                .get(decision_id)
                .and_then(|d| d.outcome.clone()));
        }

        // Compute the resolution based on conflict strategy.
        let resolution: Option<String> = {
            let decision = self
                .decisions
                .get(decision_id)
                .ok_or_else(|| anyhow!("Decision not found: {}", decision_id))?;

            match self.conflict_strategy {
                ConflictStrategy::PriorityWins => {
                    // Find vote with highest priority role
                    let best_vote = decision.votes.iter().max_by_key(|v| v.role.priority());
                    best_vote.map(|v| v.choice.clone())
                }
                ConflictStrategy::ConfidenceWins => {
                    // Find vote with highest confidence
                    let best_vote = decision.votes.iter().max_by(|a, b| {
                        a.confidence
                            .partial_cmp(&b.confidence)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    best_vote.map(|v| v.choice.clone())
                }
                ConflictStrategy::MajorityWins => {
                    // Simple majority with deterministic lexicographical tie-break
                    let mut counts: std::collections::HashMap<&str, usize> = HashMap::new();
                    for vote in &decision.votes {
                        *counts.entry(&vote.choice).or_insert(0) += 1;
                    }
                    counts
                        .into_iter()
                        .max_by(|(choice_a, count_a), (choice_b, count_b)| {
                            count_a.cmp(count_b).then_with(|| choice_b.cmp(choice_a))
                        })
                        .map(|(choice, _)| choice.to_string())
                }
                ConflictStrategy::HumanIntervention => {
                    // Return None to indicate human input needed
                    None
                }
                ConflictStrategy::AcceptAll => {
                    // Return all unique choices joined in deterministic order
                    let choices: std::collections::BTreeSet<_> =
                        decision.votes.iter().map(|v| v.choice.as_str()).collect();
                    if choices.is_empty() {
                        None
                    } else {
                        Some(choices.into_iter().collect::<Vec<_>>().join(", "))
                    }
                }
            }
        };

        // Update the decision's status and outcome to reflect the resolution.
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let decision = self
            .decisions
            .get_mut(decision_id)
            .ok_or_else(|| anyhow!("Decision not found: {}", decision_id))?;

        if resolution.is_some() {
            decision.status = DecisionStatus::Resolved;
            decision.outcome = resolution.clone();
        } else {
            // HumanIntervention or no votes: leave as Conflict but record that
            // resolution was attempted (no outcome to set).
            // Keep status as Conflict so callers know human input is still needed.
        }
        decision.resolved_at = Some(now);
        self.prune_resolved_decisions();

        Ok(resolution)
    }

    /// Queue a task. Returns an error if the swarm run has already terminated
    /// or if resource pressure is `High` or `Critical`.
    pub fn queue_task(&mut self, task: SwarmTask) -> Result<()> {
        if self.run_status.is_terminal() {
            return Err(anyhow!(
                "Cannot queue task: swarm run is in absorbing terminal state {:?}",
                self.run_status
            ));
        }
        if task.is_terminal() {
            return Err(anyhow!(
                "Cannot queue already-terminal task {} ({:?})",
                task.id,
                task.status
            ));
        }
        if let Some(ref pressure_lock) = self.resource_pressure {
            let pressure = pressure_lock.read().unwrap_or_else(|e| e.into_inner());
            if matches!(
                *pressure,
                crate::resource::ResourcePressure::High
                    | crate::resource::ResourcePressure::Critical
            ) {
                return Err(anyhow!(
                    "Cannot queue task: resource pressure is {:?}",
                    *pressure
                ));
            }
        }
        self.task_queue.push(task);
        // Keep ascending order so `pop()` returns the highest numeric priority.
        self.task_queue.sort_unstable_by_key(|task| task.priority);
        Ok(())
    }

    /// Get next task (highest priority)
    /// Moves the task from the queue to active_tasks
    pub fn next_task(&mut self) -> Option<String> {
        let task = self.task_queue.pop()?;
        let task_id = task.id.clone();
        // Move task to active_tasks so it can be assigned and completed
        self.active_tasks.insert(task_id.clone(), task);
        self.prune_completed_tasks();
        Some(task_id)
    }

    /// Assign task to agents, returning the assigned agent IDs.
    /// If the task is still in the queue (not yet moved to active_tasks),
    /// it will be moved automatically before assignment.
    pub fn assign_task(&mut self, task_id: &str) -> Vec<String> {
        self.assign_task_with_epoch(task_id)
            .map(|(_, ids)| ids)
            .unwrap_or_default()
    }

    /// Assign task to agents and return `(assignment_epoch, assigned_agent_ids)`.
    ///
    /// Refuses assignment when the swarm run or task is already in an absorbing
    /// terminal state, or when the task is already `InProgress` (use
    /// [`Self::reassign_task`] to supersede a stalled/timed-out attempt with a
    /// new monotonic `assignment_epoch`).
    pub fn assign_task_with_epoch(&mut self, task_id: &str) -> Option<(u64, Vec<String>)> {
        if self.run_status.is_terminal() {
            tracing::warn!(
                "Refusing to assign task {} while swarm run is {:?}",
                task_id,
                self.run_status
            );
            return None;
        }

        // Ensure the task is in active_tasks (move from queue if needed)
        if !self.active_tasks.contains_key(task_id) {
            if let Some(index) = self.task_queue.iter().position(|t| t.id == *task_id) {
                let task = self.task_queue.remove(index);
                self.active_tasks.insert(task_id.to_string(), task);
                self.prune_completed_tasks();
            } else {
                tracing::warn!("Task {} not found in active tasks or queue", task_id);
                return None;
            }
        }

        let required_roles = {
            let task = match self.active_tasks.get(task_id) {
                Some(t) => t,
                None => {
                    tracing::error!("Task {} disappeared after queue check", task_id);
                    return None;
                }
            };
            if task.is_terminal() {
                tracing::warn!(
                    "Refusing to assign terminal task {} ({:?})",
                    task_id,
                    task.status
                );
                return None;
            }
            if task.status == TaskStatus::InProgress {
                tracing::warn!(
                    "Task {} is already InProgress at epoch {}; use reassign_task to supersede",
                    task_id,
                    task.assignment_epoch
                );
                return None;
            }
            task.required_roles.clone()
        };

        if required_roles.is_empty() {
            tracing::warn!("No required roles declared for task {}", task_id);
            return None;
        }

        let assigned = self.select_idle_agents_for_roles(task_id, &required_roles)?;
        let epoch = self.allocate_assignment_epoch();

        for agent_id in &assigned {
            if let Some(agent) = self.agents.get_mut(agent_id) {
                agent.start_working();
            }
            self.agent_assignment_epochs
                .insert((task_id.to_string(), agent_id.clone()), epoch);
        }

        if let Some(task) = self.active_tasks.get_mut(task_id) {
            task.assignment_epoch = epoch;
            task.results.clear();
            task.result_success.clear();
            task.assigned_agents = assigned.clone();
            task.status = TaskStatus::InProgress;
        }

        Some((epoch, assigned))
    }

    /// Supersede an `InProgress` (or `Pending`) task attempt with a new monotonic
    /// `assignment_epoch`, invalidating any in-flight completion/failure reports
    /// from the prior epoch and clearing stale partial results.
    ///
    /// Absorbing terminal tasks (`Completed`, `Partial`, `Failed`, `Cancelled`,
    /// `Aborted`, `TimedOut`) can NEVER be reassigned and return `None`.
    pub fn reassign_task(&mut self, task_id: &str) -> Option<(u64, Vec<String>)> {
        if self.run_status.is_terminal() {
            return None;
        }
        if !self.active_tasks.contains_key(task_id) {
            return self.assign_task_with_epoch(task_id);
        }
        let (prev_assigned, required_roles) = {
            let task = self.active_tasks.get(task_id)?;
            if task.is_terminal() {
                tracing::warn!(
                    "Refusing to reassign terminal task {} ({:?})",
                    task_id,
                    task.status
                );
                return None;
            }
            (task.assigned_agents.clone(), task.required_roles.clone())
        };
        if required_roles.is_empty() {
            return None;
        }

        // Release previously assigned workers and advance the epoch unconditionally
        // so any late completion from the superseded attempt fails epoch validation.
        for agent_id in &prev_assigned {
            self.agent_assignment_epochs
                .remove(&(task_id.to_string(), agent_id.clone()));
            if let Some(agent) = self.agents.get_mut(agent_id) {
                if agent.status == AgentStatus::Working {
                    agent.set_idle();
                }
            }
        }
        let new_epoch = self.allocate_assignment_epoch();
        if let Some(task) = self.active_tasks.get_mut(task_id) {
            task.assignment_epoch = new_epoch;
            task.assigned_agents.clear();
            task.results.clear();
            task.result_success.clear();
            task.status = TaskStatus::Pending;
        }

        let assigned = self.select_idle_agents_for_roles(task_id, &required_roles)?;
        for agent_id in &assigned {
            if let Some(agent) = self.agents.get_mut(agent_id) {
                agent.start_working();
            }
            self.agent_assignment_epochs
                .insert((task_id.to_string(), agent_id.clone()), new_epoch);
        }
        if let Some(task) = self.active_tasks.get_mut(task_id) {
            task.assigned_agents = assigned.clone();
            task.status = TaskStatus::InProgress;
        }
        Some((new_epoch, assigned))
    }

    fn select_idle_agents_for_roles(
        &self,
        task_id: &str,
        required_roles: &[AgentRole],
    ) -> Option<Vec<String>> {
        let mut assigned = Vec::with_capacity(required_roles.len());
        let mut chosen_ids = std::collections::HashSet::with_capacity(required_roles.len());

        // Verify distinct idle candidates exist for ALL required_roles before
        // marking any agent Working or transitioning the task to InProgress.
        for role in required_roles {
            let best = self
                .agents
                .values()
                .filter(|a| {
                    a.role == *role && a.status == AgentStatus::Idle && !chosen_ids.contains(&a.id)
                })
                .max_by(|a, b| {
                    a.trust_score
                        .partial_cmp(&b.trust_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.id.cmp(&a.id))
                });

            let Some(agent) = best else {
                tracing::warn!(
                    "Insufficient idle agents for role {:?} on task {} ({}/{} staffed)",
                    role,
                    task_id,
                    assigned.len(),
                    required_roles.len()
                );
                return None;
            };
            chosen_ids.insert(agent.id.clone());
            assigned.push(agent.id.clone());
        }
        Some(assigned)
    }

    /// Epoch-validated task completion report.
    ///
    /// Rejects (`false`) without mutating task state if:
    /// - the swarm run or task is already in an absorbing terminal state,
    /// - `assignment_epoch == 0` or does not match the task's active `assignment_epoch`,
    /// - `agent_id` is not assigned to the task in `assignment_epoch`, or
    /// - `agent_id` already submitted a result for `assignment_epoch`.
    pub fn complete_task_for_epoch(
        &mut self,
        task_id: &str,
        agent_id: &str,
        assignment_epoch: u64,
        result: impl Into<String>,
        success: bool,
    ) -> bool {
        if self.run_status.is_terminal() {
            tracing::warn!(
                "Rejecting late completion for task {} from {} while swarm run is {:?}",
                task_id,
                agent_id,
                self.run_status
            );
            return false;
        }
        if assignment_epoch == 0 {
            tracing::warn!(
                "Rejecting completion for task {} from {} with invalid epoch 0",
                task_id,
                agent_id
            );
            return false;
        }

        let all_done = {
            let Some(task) = self.active_tasks.get_mut(task_id) else {
                tracing::warn!(
                    "Task {} not found in active tasks during completion",
                    task_id
                );
                return false;
            };
            if task.is_terminal() {
                tracing::warn!(
                    "Rejecting late completion for terminal task {} ({:?}, reason={:?}) from {}",
                    task_id,
                    task.status,
                    task.terminal_reason,
                    agent_id
                );
                return false;
            }
            if task.assignment_epoch != assignment_epoch {
                tracing::warn!(
                    "Rejecting stale completion for task {} from {}: report epoch {} != active epoch {}",
                    task_id,
                    agent_id,
                    assignment_epoch,
                    task.assignment_epoch
                );
                return false;
            }
            if task.assigned_agents.is_empty()
                || !task.assigned_agents.iter().any(|id| id == agent_id)
            {
                tracing::warn!(
                    "Rejecting completion for task {} from unassigned agent {}",
                    task_id,
                    agent_id
                );
                return false;
            }
            if let Some(&bound_epoch) = self
                .agent_assignment_epochs
                .get(&(task_id.to_string(), agent_id.to_string()))
            {
                if bound_epoch != assignment_epoch {
                    tracing::warn!(
                        "Rejecting completion for task {} from {}: agent bound to epoch {} != {}",
                        task_id,
                        agent_id,
                        bound_epoch,
                        assignment_epoch
                    );
                    return false;
                }
            }
            if task.results.contains_key(agent_id) {
                tracing::warn!(
                    "Rejecting duplicate completion report for task {} from {} in epoch {}",
                    task_id,
                    agent_id,
                    assignment_epoch
                );
                return false;
            }

            task.results.insert(agent_id.to_string(), result.into());
            task.result_success.insert(agent_id.to_string(), success);

            let done = task
                .assigned_agents
                .iter()
                .all(|id| task.results.contains_key(id));
            if done {
                let successes = task
                    .assigned_agents
                    .iter()
                    .filter(|id| task.result_success.get(*id).copied().unwrap_or(false))
                    .count();
                let fully_staffed = task.required_roles.is_empty()
                    || task.assigned_agents.len() >= task.required_roles.len();
                match successes {
                    0 => {
                        task.status = TaskStatus::Failed;
                        task.terminal_reason = Some(TaskTerminalReason::Failed);
                    }
                    n if n == task.assigned_agents.len() && fully_staffed => {
                        task.status = TaskStatus::Completed;
                        task.terminal_reason = Some(TaskTerminalReason::Completed);
                    }
                    _ => {
                        task.status = TaskStatus::Partial;
                        task.terminal_reason = Some(TaskTerminalReason::Partial);
                    }
                }
            }
            done
        };

        self.agent_assignment_epochs
            .remove(&(task_id.to_string(), agent_id.to_string()));
        if let Some(agent) = self.agents.get_mut(agent_id) {
            agent.complete_task(success);
            agent.set_idle();
        }
        if all_done {
            self.prune_completed_tasks();
        }
        true
    }

    /// Record `agent_id`'s completion outcome (`success`), derive task status
    /// from the per-agent success flags once all assigned agents report, and
    /// return the agent to `Idle`.
    ///
    /// Absorbing terminal states (`Failed`, `Cancelled`, `Aborted`, `TimedOut`,
    /// `Partial`, `Completed`) are strictly preserved against late completions.
    pub fn complete_task(
        &mut self,
        task_id: &str,
        agent_id: &str,
        result: impl Into<String>,
        success: bool,
    ) {
        if self.run_status.is_terminal() {
            tracing::warn!(
                "Rejecting late completion for task {} while swarm run is {:?}",
                task_id,
                self.run_status
            );
            return;
        }
        let epoch = {
            let Some(task) = self.active_tasks.get(task_id) else {
                tracing::warn!(
                    "Task {} not found in active tasks during completion",
                    task_id
                );
                return;
            };
            if task.is_terminal() {
                tracing::warn!(
                    "Rejecting late completion for terminal task {} ({:?}, reason={:?})",
                    task_id,
                    task.status,
                    task.terminal_reason
                );
                return;
            }
            if task.assigned_agents.is_empty() {
                tracing::warn!("Task {} has no assigned agents, cannot complete", task_id);
                if let Some(agent) = self.agents.get_mut(agent_id) {
                    agent.complete_task(success);
                    agent.set_idle();
                }
                return;
            }
            task.assignment_epoch
        };

        let effective_epoch = if epoch == 0 {
            let promoted = self.allocate_assignment_epoch();
            if let Some(task) = self.active_tasks.get_mut(task_id) {
                task.assignment_epoch = promoted;
            }
            promoted
        } else {
            epoch
        };
        let _ = self.complete_task_for_epoch(task_id, agent_id, effective_epoch, result, success);
    }

    fn settle_task_terminal_failure(
        &mut self,
        task_id: &str,
        expected_epoch: Option<u64>,
        reason: TaskTerminalReason,
    ) -> bool {
        if !self.active_tasks.contains_key(task_id) {
            if expected_epoch.is_some() {
                return false;
            }
            if let Some(idx) = self.task_queue.iter().position(|t| t.id == *task_id) {
                let mut queued = self.task_queue.remove(idx);
                queued.status = TaskStatus::Failed;
                queued.terminal_reason = Some(reason);
                self.active_tasks.insert(task_id.to_string(), queued);
                self.prune_completed_tasks();
                return true;
            }
        }

        let assigned = match self.active_tasks.get_mut(task_id) {
            Some(task) => {
                if task.is_terminal() {
                    tracing::warn!(
                        "Ignoring terminal failure transition ({:?}) on already-terminal task {} ({:?}, reason={:?})",
                        reason,
                        task_id,
                        task.status,
                        task.terminal_reason
                    );
                    return false;
                }
                if let Some(epoch) = expected_epoch {
                    if epoch == 0 || task.assignment_epoch != epoch {
                        tracing::warn!(
                            "Rejecting stale epoch failure ({:?}) for task {}: epoch {} != active {}",
                            reason,
                            task_id,
                            epoch,
                            task.assignment_epoch
                        );
                        return false;
                    }
                }
                task.status = TaskStatus::Failed;
                task.terminal_reason = Some(reason);
                task.assigned_agents.clone()
            }
            None => {
                tracing::warn!("Task {} not found in active tasks during failure", task_id);
                return false;
            }
        };

        for agent_id in &assigned {
            self.agent_assignment_epochs
                .remove(&(task_id.to_string(), agent_id.clone()));
            if let Some(agent) = self.agents.get_mut(agent_id) {
                agent.set_idle();
            }
        }
        self.prune_completed_tasks();
        true
    }

    /// Epoch-validated failure settlement: marks `task_id` as `Failed` iff it is
    /// non-terminal and currently at `assignment_epoch`.
    pub fn fail_task_for_epoch(&mut self, task_id: &str, assignment_epoch: u64) -> bool {
        self.settle_task_terminal_failure(
            task_id,
            Some(assignment_epoch),
            TaskTerminalReason::Failed,
        )
    }

    /// Mark a task as failed and return its assigned agents to the idle pool.
    ///
    /// Absorbing: if `task_id` has already settled into a terminal state, its
    /// existing terminal status and reason are preserved.
    pub fn fail_task(&mut self, task_id: &str) {
        let _ = self.settle_task_terminal_failure(task_id, None, TaskTerminalReason::Failed);
    }

    /// Mark a task as cancelled (strictly absorbing) and release assigned agents.
    pub fn cancel_task(&mut self, task_id: &str) -> bool {
        self.settle_task_terminal_failure(task_id, None, TaskTerminalReason::Cancelled)
    }

    /// Mark a task as aborted (strictly absorbing) and release assigned agents.
    pub fn abort_task(&mut self, task_id: &str) -> bool {
        self.settle_task_terminal_failure(task_id, None, TaskTerminalReason::Aborted)
    }

    /// Mark a task as timed out (strictly absorbing) and release assigned agents.
    pub fn timeout_task(&mut self, task_id: &str) -> bool {
        self.settle_task_terminal_failure(task_id, None, TaskTerminalReason::TimedOut)
    }

    /// Get swarm statistics
    pub fn stats(&self) -> SwarmStats {
        let mut by_role = HashMap::new();
        let mut by_status = HashMap::new();
        let mut total_trust = 0.0;

        for agent in self.agents.values() {
            *by_role.entry(agent.role).or_insert(0) += 1;
            *by_status.entry(agent.status).or_insert(0) += 1;
            total_trust += agent.trust_score;
        }

        let avg_trust = if self.agents.is_empty() {
            0.0
        } else {
            total_trust / self.agents.len() as f32
        };

        SwarmStats {
            total_agents: self.agents.len(),
            agents_by_role: by_role,
            agents_by_status: by_status,
            pending_decisions: self.decisions.values().filter(|d| d.is_pending()).count(),
            queued_tasks: self.task_queue.len(),
            average_trust: avg_trust,
        }
    }
}

impl Default for Swarm {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/orchestration/swarm/coordinator/coordinator_test.rs"]
mod tests;
