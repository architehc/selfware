//! Multi-Agent Chat
//!
//! The main multi-agent chat orchestrator and execution logic.
//!
//! Each agent in the fan-out makes exactly **one non-streaming chat
//! completion** — no tools, no ReAct loop. Results are aggregated verbatim.

use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex, RwLock, Semaphore};
use tokio::task::JoinSet;

use crate::api::types::{Message, Usage};
use crate::api::{ApiClient, ThinkingMode};
use crate::config::Config;

use super::config::{MultiAgentConfig, MultiAgentFailurePolicy};
use super::types::{
    AgentInstance, AgentResult, AgentStatus, MultiAgentEvent, MAX_CONCURRENT_AGENTS,
};

/// RAII cleanup guard ensuring any agent that emitted `AgentStarted` emits
/// `AgentFailed` if its task is cancelled, aborted, or panics before settling.
struct AgentCleanupGuard {
    agent_id: usize,
    started: Arc<AtomicBool>,
    settled: Arc<AtomicBool>,
    event_tx: Option<mpsc::Sender<MultiAgentEvent>>,
}

impl Drop for AgentCleanupGuard {
    fn drop(&mut self) {
        if self.started.load(Ordering::Acquire) && !self.settled.swap(true, Ordering::AcqRel) {
            if let Some(ref tx) = self.event_tx {
                let error = if std::thread::panicking() {
                    "Agent task panicked".to_string()
                } else {
                    "Cancelled (fail-fast)".to_string()
                };
                let _ = tx.try_send(MultiAgentEvent::AgentFailed {
                    agent_id: self.agent_id,
                    error,
                });
            }
        }
    }
}

/// RAII reservation guard ensuring `BudgetGuard` reservations are always released
/// and fail-closed unmetered latches are engaged if an armed task is cancelled,
/// aborted, or panics before settling.
pub(super) struct ReservationGuard {
    budget: BudgetGuard,
    reserved: usize,
    armed: bool,
}

impl ReservationGuard {
    pub(super) fn new(budget: BudgetGuard, reserved: usize) -> Self {
        Self {
            budget,
            reserved,
            armed: true,
        }
    }

    pub(super) fn settle(
        mut self,
        usage: Option<&Usage>,
        provider_usage_complete: bool,
        fallback_tokens: usize,
    ) {
        self.armed = false;
        self.budget.settle(
            self.reserved,
            usage,
            provider_usage_complete,
            fallback_tokens,
        );
    }
}

impl Drop for ReservationGuard {
    fn drop(&mut self) {
        if self.armed {
            self.budget.settle(self.reserved, None, false, 0);
        }
    }
}

/// Multi-agent chat orchestrator
///
/// NOTE: This struct uses `tokio::sync::RwLock` and `tokio::sync::Mutex`, which do NOT
/// poison on panic (unlike their `std::sync` counterparts). Therefore lock poisoning
/// recovery is not needed here.
pub struct MultiAgentChat {
    pub(super) config: MultiAgentConfig,
    pub(super) api_config: Config,
    pub(super) client: Arc<ApiClient>,
    pub(super) semaphore: Arc<Semaphore>,
    pub(super) agents: Arc<RwLock<Vec<AgentInstance>>>,
    pub(super) results: Arc<Mutex<Vec<AgentResult>>>,
    pub(super) event_tx: Option<mpsc::Sender<MultiAgentEvent>>,
    pub(super) run_supervisor: Arc<crate::supervision::RunSupervisor>,
    pub(super) last_budget_tracker: std::sync::Mutex<Option<Arc<std::sync::Mutex<BudgetTracker>>>>,
}

impl MultiAgentChat {
    /// Default heartbeat timeout: an agent is considered unhealthy if its
    /// last heartbeat is older than this duration.
    pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(300);

    /// Create a new multi-agent chat system
    pub fn new(api_config: &Config, agent_config: MultiAgentConfig) -> Result<Self> {
        let client = ApiClient::new(api_config).context("Failed to create API client")?;

        let concurrency = agent_config.max_concurrency.clamp(1, MAX_CONCURRENT_AGENTS);

        Ok(Self {
            config: agent_config,
            api_config: api_config.clone(),
            client: Arc::new(client),
            semaphore: Arc::new(Semaphore::new(concurrency)),
            agents: Arc::new(RwLock::new(Vec::new())),
            results: Arc::new(Mutex::new(Vec::new())),
            event_tx: None,
            run_supervisor: Arc::new(crate::supervision::RunSupervisor::with_max_concurrent(
                concurrency,
            )),
            last_budget_tracker: std::sync::Mutex::new(None),
        })
    }

    /// Return the currently reserved (unsettled) token count from the most
    /// recent [`run_task`](Self::run_task) call. Should always be `0` once
    /// `run_task` returns.
    pub fn last_reserved_tokens(&self) -> usize {
        let guard = self
            .last_budget_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .map(|tracker| {
                tracker
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .reserved_tokens
            })
            .unwrap_or(0)
    }

    /// Set event sender for streaming events
    pub fn with_events(mut self, tx: mpsc::Sender<MultiAgentEvent>) -> Self {
        self.event_tx = Some(tx);
        self
    }

    /// Initialize agents with their roles
    pub async fn initialize_agents(&self) -> Result<()> {
        let mut agents = self.agents.write().await;
        agents.clear();

        for (i, role) in self.config.roles.iter().enumerate() {
            let agent = AgentInstance {
                id: i,
                role: *role,
                name: format!("Agent-{}-{}", i, role.name()),
                messages: vec![Message::system(role.system_prompt())],
                status: AgentStatus::Idle,
                last_heartbeat: Instant::now(),
            };
            agents.push(agent);
        }

        Ok(())
    }

    /// Send an event if event channel is configured.
    /// Uses `try_send` so this remains non-async; events are dropped if the
    /// bounded channel is full (back-pressure safety).
    fn emit(&self, event: MultiAgentEvent) {
        if let Some(ref tx) = self.event_tx {
            if let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(event) {
                tracing::warn!("MultiAgent event channel full, dropping event");
            }
            // Closed channel errors are silently ignored (receiver gone).
        }
    }

    /// Run a task across all agents concurrently.
    ///
    /// Each agent makes exactly one non-streaming chat completion (no tools,
    /// no agentic loop) and the results are returned in completion order.
    ///
    /// Sampling/timeout resolution per agent: `MultiAgentConfig` overrides
    /// win when set, otherwise the loaded [`Config`] values are inherited
    /// (`temperature`, `max_tokens`, and `agent.step_timeout_secs` for the
    /// per-call timeout).
    ///
    /// Spend guardrails: `--max-budget-tokens` / `--max-cost-usd` (merged by
    /// the CLI into `config.agent`) are enforced across the fan-out — see
    /// `BudgetGuard`. `--max-turns` (`agent.max_iterations`) has no meaning
    /// here because every agent makes exactly one call; it is deliberately
    /// ignored rather than silently half-applied.
    ///
    /// Returns an error immediately when a configured limit is already
    /// exhausted (zero budget) before any paid call is made. Otherwise the
    /// run completes with partial results: agents that were skipped to stay
    /// within budget appear as failed results whose error explains why.
    ///
    /// Fails closed for a task that asks about this workspace's code — see the
    /// grounding note in the body.
    pub async fn run_task(&self, task: &str) -> Result<Vec<AgentResult>> {
        // A fan-out is N parallel one-shot completions with NO tools (see
        // `run_single_agent`): no agent can read a file, run a test, or cite
        // evidence, and the role names are personas rather than tool-using
        // workers. A task about this repository therefore cannot be answered
        // from anything but model priors — which is how a "review" of a file
        // none of the agents opened came back as confident findings. This is the
        // single-agent path's grounding gate; the remedy here is a different
        // command, because no fan-out configuration can ground.
        let project_name = std::env::current_dir()
            .ok()
            .and_then(|dir| dir.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_default();
        // The stricter predicate, not `task_references_project_code`: that one
        // biases to true because reading a file first is cheap, but here the
        // remedy is a refusal, where a false positive blocks a legitimate
        // request (live-tested: the looser one refused a retry-policy question
        // on the word "repository" alone).
        if crate::agent::task_policy::task_references_workspace_artifact(task, &project_name) {
            anyhow::bail!(
                "multi-chat cannot answer questions about this workspace: each agent runs a \
                 single completion with no tools, so none of them can read a file, run a test, \
                 or cite evidence (the role names are personas, not tool-using workers). Use \
                 `selfware run \"<task>\"` for a tool-using agent, or ask something that does \
                 not depend on this repository."
            );
        }

        let start = Instant::now();

        // Initialize agents if not already done
        {
            let agents = self.agents.read().await;
            if agents.is_empty() {
                drop(agents);
                self.initialize_agents().await?;
            }
        }

        // Clear previous results
        {
            let mut results = self.results.lock().await;
            results.clear();
        }

        // Get agent count
        let agent_count = {
            let agents = self.agents.read().await;
            agents.len()
        };

        let base_config = self.client.config();

        // Resolve sampling/timeout: explicit MultiAgentConfig overrides win,
        // otherwise inherit the user's loaded Config (P1-1/P1-3).
        let resolved_max_tokens = self.config.max_tokens.unwrap_or(base_config.max_tokens);
        let timeout = Duration::from_secs(
            self.config
                .timeout_secs
                .unwrap_or(base_config.agent.step_timeout_secs),
        );

        // ── Spend guardrails (P0-3) ─────────────────────────────────────
        // Refuse to start a fan-out whose configured limits are already
        // exhausted; the per-agent gate then keeps cumulative spend within
        // the limits (see BudgetGuard).
        let limits = BudgetLimits {
            max_budget_tokens: base_config.agent.max_budget_tokens,
            max_cost_usd: base_config.agent.max_cost_usd,
        };
        if let Some(0) = limits.max_budget_tokens {
            anyhow::bail!(
                "multi-chat: --max-budget-tokens is 0; no agent calls can be made. \
                 Raise the budget or drop the flag."
            );
        }
        if let Some(max) = limits.max_cost_usd {
            anyhow::ensure!(
                max.is_finite() && max > 0.0,
                "multi-chat: --max-cost-usd must be a positive number (got {max}); \
                 no agent calls can be made."
            );
        }
        let budget = BudgetGuard::new(limits, resolved_max_tokens);
        *self
            .last_budget_tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&budget.tracker));

        // Build a dedicated per-agent client only when sampling overrides
        // are actually set; otherwise reuse the base client (which already
        // carries the user's temperature/max_tokens).
        let client = if self.config.temperature.is_some() || self.config.max_tokens.is_some() {
            let mut per_agent_config = base_config.clone();
            if let Some(t) = self.config.temperature {
                per_agent_config.temperature = t;
            }
            if let Some(mt) = self.config.max_tokens {
                per_agent_config.max_tokens = mt;
            }
            Arc::new(
                ApiClient::new(&per_agent_config)
                    .context("Failed to create per-agent API client")?,
            )
        } else {
            Arc::clone(&self.client)
        };

        // Shared cancellation state for FailFast policy
        let cancelled = Arc::new(tokio::sync::Notify::new());

        // Spawn concurrent agent tasks using JoinSet for structured cancellation
        let mut join_set = JoinSet::new();

        for agent_id in 0..agent_count {
            let semaphore = Arc::clone(&self.semaphore);
            let agents = Arc::clone(&self.agents);
            let results = Arc::clone(&self.results);
            let task = task.to_string();
            let event_tx = self.event_tx.clone();
            let failure_policy = self.config.failure_policy;
            let cancelled = Arc::clone(&cancelled);
            let client = Arc::clone(&client);
            let budget = budget.clone();

            join_set.spawn(async move {
                let started = Arc::new(AtomicBool::new(false));
                let settled = Arc::new(AtomicBool::new(false));
                let _cleanup = AgentCleanupGuard {
                    agent_id,
                    started: Arc::clone(&started),
                    settled: Arc::clone(&settled),
                    event_tx: event_tx.clone(),
                };
                tokio::select! {
                    _ = cancelled.notified() => {
                        // Aborted by policy
                        Ok(())
                    }
                    res = Self::run_single_agent(
                        agent_id, task, client, budget, semaphore, agents, results, timeout, event_tx,
                        started, settled,
                    ) => {
                        if failure_policy == MultiAgentFailurePolicy::FailFast && res.is_err() {
                            cancelled.notify_waiters();
                        }
                        res
                    }
                }
            });
        }

        // Wait for all agents to complete or fail
        while let Some(result) = join_set.join_next().await {
            match result {
                Ok(Ok(_)) => {
                    // Task finished
                }
                Ok(Err(e)) => {
                    // Not printed: the failure is already reported per agent
                    // (AgentFailed event + summary table), and a raw eprintln
                    // here would tear through the multi-chat TUI.
                    tracing::debug!("Agent-specific error: {}", e);
                    if self.config.failure_policy == MultiAgentFailurePolicy::FailFast {
                        cancelled.notify_waiters();
                        // Abort all remaining in-flight tasks
                        join_set.abort_all();
                        // Drain remaining tasks to ensure clean shutdown
                        while join_set.join_next().await.is_some() {}
                        break;
                    }
                }
                Err(e) if e.is_cancelled() => {
                    // Task was cancelled (e.g., via abort_all), not an error
                    tracing::debug!("Agent task cancelled: {}", e);
                }
                Err(e) => {
                    // Task panicked
                    tracing::error!("Agent task panicked: {}", e);
                    if self.config.failure_policy == MultiAgentFailurePolicy::FailFast {
                        cancelled.notify_waiters();
                        // Abort all remaining in-flight tasks
                        join_set.abort_all();
                        // Drain remaining tasks to ensure clean shutdown
                        while join_set.join_next().await.is_some() {}
                        break;
                    }
                }
            }
        }

        {
            let mut agents = self.agents.write().await;
            for agent in agents.iter_mut() {
                if agent.status == AgentStatus::Working {
                    agent.status = AgentStatus::Idle;
                }
            }
        }

        let total_duration = start.elapsed();

        // Collect results
        let results = {
            let results = self.results.lock().await;
            results.clone()
        };

        self.emit(MultiAgentEvent::AllCompleted {
            results: results.clone(),
            total_duration,
        });

        Ok(results)
    }

    /// Run a single agent's task: one non-streaming chat completion, no tools.
    #[allow(clippy::too_many_arguments)]
    async fn run_single_agent(
        agent_id: usize,
        task: String,
        client: Arc<ApiClient>,
        budget: BudgetGuard,
        semaphore: Arc<Semaphore>,
        agents: Arc<RwLock<Vec<AgentInstance>>>,
        results: Arc<Mutex<Vec<AgentResult>>>,
        timeout: Duration,
        event_tx: Option<mpsc::Sender<MultiAgentEvent>>,
        started: Arc<AtomicBool>,
        settled: Arc<AtomicBool>,
    ) -> Result<()> {
        // Acquire semaphore permit
        let _permit = semaphore.acquire().await?;

        let start = Instant::now();

        // Get agent info and update status + heartbeat
        let (agent_name, role, mut messages) = {
            let mut agents = agents.write().await;
            if let Some(agent) = agents.get_mut(agent_id) {
                agent.status = AgentStatus::Working;
                agent.last_heartbeat = Instant::now();
                (agent.name.clone(), agent.role, agent.messages.clone())
            } else {
                return Ok(());
            }
        };

        // Add user task to messages
        messages.push(Message::user(&task));

        // Estimate prompt tokens via the local BPE tokenizer for conservative
        // pre-call budget reservation (not a provider-measured total).
        let prompt_tokens: usize = messages
            .iter()
            .map(|m| crate::token_count::estimate_content_tokens(m.content.text()))
            .sum();

        // Budget gate (P0-3): check before doing any paid work. A skip is
        // recorded honestly but is NOT an error — it must not trip FailFast
        // and cancel sibling agents that are legitimately in flight.
        let mut reservation = match budget.try_reserve(prompt_tokens) {
            Ok(res) => Some(ReservationGuard::new(budget.clone(), res)),
            Err(reason) => {
                let mut agents = agents.write().await;
                if let Some(agent) = agents.get_mut(agent_id) {
                    agent.status = AgentStatus::Idle;
                }
                drop(agents);
                tracing::info!("multi-chat: agent {} not launched: {}", agent_id, reason);
                settled.store(true, Ordering::Release);
                if let Some(ref tx) = event_tx {
                    let _ = tx.try_send(MultiAgentEvent::AgentFailed {
                        agent_id,
                        error: reason.clone(),
                    });
                }
                let mut results = results.lock().await;
                results.push(AgentResult {
                    agent_id,
                    agent_name,
                    role,
                    content: String::new(),
                    usage: None,
                    duration: start.elapsed(),
                    success: false,
                    error: Some(reason),
                });
                return Ok(());
            }
        };

        // Emit start event
        if let Some(ref tx) = event_tx {
            if tx
                .try_send(MultiAgentEvent::AgentStarted {
                    agent_id,
                    name: agent_name.clone(),
                    task: task.clone(),
                })
                .is_ok()
            {
                started.store(true, Ordering::Release);
            }
        }

        // Call the API with timeout, retaining field-presence metadata so
        // omitted token fields or 0/0/0 snapshots cannot pass as cap-complete.
        let attempts_before = client.usage_attempts().len();
        let mut result = tokio::time::timeout(
            timeout,
            client.chat_with_meta(messages.clone(), None, ThinkingMode::Enabled),
        )
        .await;

        // If a proxy/tunnel cut the non-streaming call (e.g. ngrok ERR_NGROK_3004
        // after 300s of silent reasoning), retry once via streamed `side_chat_with_meta`
        // so SSE chunks keep the tunnel alive without truncating configured max_tokens.
        // Settle the abandoned first attempt as unmetered and require a fresh
        // budget reservation before launching the retry.
        if let Ok(Err(ref e)) = result {
            let is_gateway_timeout = e.chain().any(|cause| {
                matches!(
                    crate::errors::as_api_error(cause),
                    Some(crate::errors::ApiError::GatewayTimeout { .. })
                )
            });
            if is_gateway_timeout {
                if let Some(res_guard) = reservation.take() {
                    res_guard.settle(None, false, 0);
                }
                let remaining = timeout.saturating_sub(start.elapsed());
                if !remaining.is_zero() {
                    match budget.try_reserve(prompt_tokens) {
                        Ok(retry_res) => {
                            reservation = Some(ReservationGuard::new(budget.clone(), retry_res));
                            tracing::warn!(
                                "multi-chat: agent {} hit gateway timeout ({}); retrying via streamed side_chat",
                                agent_id,
                                e
                            );
                            let spec = crate::api::SideCall::new("multi_chat_gateway_recovery")
                                .thinking(ThinkingMode::Enabled)
                                .max_tokens(client.config().max_tokens)
                                .time_cap_secs(remaining.as_secs().max(1))
                                .single_attempt();
                            result = tokio::time::timeout(
                                remaining,
                                client.side_chat_with_meta(messages, spec),
                            )
                            .await;
                        }
                        Err(budget_reason) => {
                            let gateway_err =
                                format!("{e}; gateway-timeout retry skipped: {budget_reason}");
                            result = Ok(Err(anyhow::anyhow!(gateway_err)));
                        }
                    }
                }
            }
        }

        let duration = start.elapsed();

        let agent_result = match result {
            Ok(Ok((response, meta))) => {
                let (content, empty_reply_error) = match response.choices.first() {
                    Some(c) => {
                        let text = c.message.content.text_all();
                        let reasoning = c
                            .reasoning_content
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                c.message
                                    .reasoning_content
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty())
                            })
                            .map(ToString::to_string);
                        let has_tools = c
                            .message
                            .tool_calls
                            .as_ref()
                            .is_some_and(|calls| !calls.is_empty());
                        let reply = if !text.trim().is_empty() {
                            text
                        } else {
                            reasoning.unwrap_or_default()
                        };
                        if reply.trim().is_empty() {
                            let err = if has_tools {
                                "Model returned tool calls without text in toolless multi-agent chat"
                            } else {
                                "Model returned empty completion"
                            };
                            (String::new(), Some(err.to_string()))
                        } else {
                            (reply, None)
                        }
                    }
                    None => (
                        String::new(),
                        Some("Model returned empty completion".to_string()),
                    ),
                };

                let attempts_after = client.usage_attempts();
                let completed_wire_attempts: Vec<_> = attempts_after
                    .get(attempts_before..)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|a| matches!(a.outcome, crate::api::AttemptOutcome::Completed))
                    .collect();
                let provider_usage_complete =
                    meta.is_w5_cap_complete(&response.usage, &completed_wire_attempts);

                // Settle the budget reservation: drop the pessimistic reservation and
                // record complete provider-reported usage into `provider_measured_tokens`,
                // or charge partial wire counts / local tokenizer fallback estimates into
                // `actual_tokens` for conservative cap enforcement while latching
                // `unmetered_tokens` so subsequent waves fail closed under `--max-budget-tokens`.
                let reported_total = response.usage.total_tokens.max(
                    response
                        .usage
                        .prompt_tokens
                        .saturating_add(response.usage.completion_tokens),
                );
                let fallback_tokens = if reported_total > 0 {
                    reported_total
                } else {
                    prompt_tokens + crate::token_count::estimate_content_tokens(&content)
                };
                if let Some(res_guard) = reservation.take() {
                    res_guard.settle(
                        Some(&response.usage),
                        provider_usage_complete,
                        fallback_tokens,
                    );
                }

                if let Some(error) = empty_reply_error {
                    settled.store(true, Ordering::Release);
                    if let Some(ref tx) = event_tx {
                        let _ = tx.try_send(MultiAgentEvent::AgentFailed {
                            agent_id,
                            error: error.clone(),
                        });
                    }
                    AgentResult {
                        agent_id,
                        agent_name: agent_name.clone(),
                        role,
                        content: String::new(),
                        usage: provider_usage_complete.then_some(response.usage),
                        duration,
                        success: false,
                        error: Some(error),
                    }
                } else {
                    AgentResult {
                        agent_id,
                        agent_name: agent_name.clone(),
                        role,
                        content,
                        usage: provider_usage_complete.then_some(response.usage),
                        duration,
                        success: true,
                        error: None,
                    }
                }
            }
            Ok(Err(e)) => {
                if let Some(res_guard) = reservation.take() {
                    res_guard.settle(None, false, 0);
                }
                settled.store(true, Ordering::Release);
                let err_msg = if matches!(
                    e.downcast_ref::<crate::errors::ApiError>(),
                    Some(crate::errors::ApiError::InvalidUsage(msg))
                        if msg.contains("usage.completion_tokens == 0")
                ) {
                    "Model returned empty completion".to_string()
                } else {
                    e.to_string()
                };
                if let Some(ref tx) = event_tx {
                    let _ = tx.try_send(MultiAgentEvent::AgentFailed {
                        agent_id,
                        error: err_msg.clone(),
                    });
                }
                AgentResult {
                    agent_id,
                    agent_name: agent_name.clone(),
                    role,
                    content: String::new(),
                    usage: None,
                    duration,
                    success: false,
                    error: Some(err_msg),
                }
            }
            Err(_) => {
                if let Some(res_guard) = reservation.take() {
                    res_guard.settle(None, false, 0);
                }
                settled.store(true, Ordering::Release);
                let error = "Request timed out".to_string();
                if let Some(ref tx) = event_tx {
                    let _ = tx.try_send(MultiAgentEvent::AgentFailed {
                        agent_id,
                        error: error.clone(),
                    });
                }
                AgentResult {
                    agent_id,
                    agent_name: agent_name.clone(),
                    role,
                    content: String::new(),
                    usage: None,
                    duration,
                    success: false,
                    error: Some(error),
                }
            }
        };

        // Update agent status and heartbeat. On success, append BOTH the
        // user task and the assistant reply to the agent's history so the
        // next turn sees the full conversation with correct role
        // alternation (previously the user turn was lost, producing
        // `[system, assistant, user]`). On failure the history is left
        // untouched so it never ends on a dangling user message.
        {
            let mut agents = agents.write().await;
            if let Some(agent) = agents.get_mut(agent_id) {
                agent.status = if agent_result.success {
                    AgentStatus::Completed
                } else {
                    AgentStatus::Failed
                };
                agent.last_heartbeat = Instant::now();
                if agent_result.success {
                    agent.messages.push(Message::user(&task));
                    agent
                        .messages
                        .push(Message::assistant(&agent_result.content));
                }
            }
        }

        // Emit completion event
        settled.store(true, Ordering::Release);
        if let Some(ref tx) = event_tx {
            let _ = tx.try_send(MultiAgentEvent::AgentCompleted {
                agent_id,
                result: agent_result.clone(),
            });
        }

        let agent_failed = !agent_result.success;

        // Store result
        {
            let mut results = results.lock().await;
            results.push(agent_result);
        }

        if agent_failed {
            Err(anyhow::anyhow!("Agent {} failed", agent_id))
        } else {
            Ok(())
        }
    }

    /// Check whether a specific agent is healthy based on its heartbeat.
    ///
    /// An agent is healthy if:
    /// - It exists in the agent list
    /// - Its last heartbeat was within `HEARTBEAT_TIMEOUT`
    /// - It is not in the `Failed` state
    pub async fn is_agent_healthy(&self, agent_id: usize) -> bool {
        let agents = self.agents.read().await;
        if let Some(agent) = agents.get(agent_id) {
            agent.status != AgentStatus::Failed
                && agent.last_heartbeat.elapsed() < Self::HEARTBEAT_TIMEOUT
        } else {
            false
        }
    }

    /// Aggregate results from all agents into a summary
    pub fn aggregate_results(results: &[AgentResult]) -> String {
        let mut summary = String::new();

        summary.push_str("## Multi-Agent Summary\n\n");

        for result in results {
            if result.success && !result.content.trim().is_empty() {
                summary.push_str(&format!(
                    "### {} ({})\n",
                    result.agent_name,
                    result.role.name()
                ));
                summary.push_str(&result.content);
                summary.push_str("\n\n");
            } else {
                let error = result
                    .error
                    .as_deref()
                    .unwrap_or("Model returned empty completion");
                summary.push_str(&format!(
                    "### {} (FAILED)\nError: {}\n\n",
                    result.agent_name, error
                ));
            }
        }

        summary
    }

    /// Sum provider-reported usage across agent results.
    ///
    /// `cost` is `Some` only when at least one agent's provider reported a
    /// USD cost (e.g. OpenRouter's `usage.cost`); it stays `None` for
    /// providers that don't report cost at all.
    pub fn total_usage(results: &[AgentResult]) -> Usage {
        let mut total = Usage::default();
        for result in results {
            if let Some(usage) = result.usage.as_ref().filter(|u| u.has_w5_token_shape()) {
                crate::api::usage::add_usage(&mut total, usage);
            }
        }
        total
    }
}

/// Spend limits for one fan-out run, read from `config.agent` (where the CLI
/// merges `--max-budget-tokens` / `--max-cost-usd`).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BudgetLimits {
    pub(super) max_budget_tokens: Option<usize>,
    pub(super) max_cost_usd: Option<f64>,
}

/// Cumulative spend accounting shared by all agent tasks of one `run_task`.
///
/// Token enforcement is *pessimistic*: each in-flight call reserves the
/// per-call `max_tokens` cap plus a local BPE tokenizer prompt estimate when it
/// starts, and settles to complete provider-reported `usage.total_tokens` (or a
/// partial wire sum / local tokenizer fallback estimate for conservative cap
/// enforcement) when it finishes, so a concurrent wave cannot overshoot the
/// token budget. Cost enforcement uses actual provider-reported `usage.cost`,
/// which is only known after a call completes — a wave already in flight is
/// allowed to finish, and later launches are then blocked.
///
/// Uses `std::sync::Mutex` (not tokio): critical sections are a few integer
/// ops and are never held across an `.await`.
#[derive(Debug, Default)]
pub(super) struct BudgetTracker {
    /// Cumulative tokens charged against `--max-budget-tokens` across settled
    /// calls: includes complete provider-reported totals plus partial wire sums
    /// or local tokenizer fallback estimates when provider usage was incomplete
    /// or omitted (for conservative cap enforcement; never a pure
    /// provider-measured total — read `provider_measured_tokens` for that).
    pub(super) actual_tokens: usize,
    /// Sum of `usage.total_tokens` strictly from complete provider-reported
    /// calls (excludes partial wire sums and local tokenizer estimates).
    pub(super) provider_measured_tokens: usize,
    /// Sum of provider-reported `usage.cost` from completed calls.
    pub(super) actual_cost: f64,
    /// Pessimistic reservations held by in-flight calls.
    pub(super) reserved_tokens: usize,
    /// Set when `--max-budget-tokens` is active and a dispatched call fails,
    /// times out, or is abandoned without usage, preventing subsequent waves
    /// from bypassing the token cap.
    pub(super) unmetered_tokens: bool,
    /// Set when `--max-cost-usd` is active and a dispatched call fails, times
    /// out, or returns no provider cost, preventing subsequent waves from
    /// bypassing the cost cap.
    pub(super) unmetered_cost: bool,
}

/// Per-run spend guard passed to every agent task.
#[derive(Debug, Clone)]
pub(super) struct BudgetGuard {
    pub(super) tracker: Arc<std::sync::Mutex<BudgetTracker>>,
    pub(super) limits: BudgetLimits,
    /// Pessimistic per-call token estimate (the resolved `max_tokens` cap).
    pub(super) estimate: usize,
}

impl BudgetGuard {
    pub(super) fn new(limits: BudgetLimits, estimate: usize) -> Self {
        Self {
            tracker: Arc::new(std::sync::Mutex::new(BudgetTracker::default())),
            limits,
            estimate,
        }
    }

    #[allow(dead_code)]
    pub(super) fn provider_measured_tokens(&self) -> usize {
        self.tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .provider_measured_tokens
    }

    /// Try to reserve budget for one new call. Returns the reserved token count,
    /// or a human-readable reason when launching the call would exceed a configured limit.
    pub(super) fn try_reserve(&self, prompt_tokens: usize) -> Result<usize, String> {
        let mut tracker = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        let call_estimate = self.estimate + prompt_tokens;
        if let Some(max) = self.limits.max_budget_tokens {
            if tracker.unmetered_tokens {
                return Err(format!(
                    "skipped to stay within --max-budget-tokens={max}: \
                     prior call failed, timed out, or did not report token usage"
                ));
            }
            let committed = tracker.actual_tokens + tracker.reserved_tokens;
            if committed + call_estimate > max {
                return Err(format!(
                    "skipped to stay within --max-budget-tokens={max}: \
                     {committed} tokens used/reserved + ~{call_estimate} estimated for this call",
                ));
            }
        }
        if let Some(max) = self.limits.max_cost_usd {
            if tracker.unmetered_cost {
                return Err(format!(
                    "skipped to stay within --max-cost-usd=${max}: \
                     provider did not report usage cost"
                ));
            }
            if tracker.actual_cost >= max {
                return Err(format!(
                    "skipped to stay within --max-cost-usd=${max}: \
                     ${:.6} already spent",
                    tracker.actual_cost
                ));
            }
        }
        tracker.reserved_tokens += call_estimate;
        Ok(call_estimate)
    }

    /// Settle a finished (or failed/timed-out/abandoned post-dispatch) call:
    /// release its reservation and record actual provider-reported usage when
    /// complete (`prompt_tokens`, `completion_tokens`, and a non-zero
    /// `total_tokens` all reported), or record known/fallback tokens and latch
    /// `unmetered_tokens` / `unmetered_cost` when usage is missing or incomplete.
    fn settle(
        &self,
        reserved: usize,
        usage: Option<&Usage>,
        provider_usage_complete: bool,
        fallback_tokens: usize,
    ) {
        let mut tracker = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        tracker.reserved_tokens = tracker.reserved_tokens.saturating_sub(reserved);
        if let Some(usage) = usage {
            let reported_total = usage
                .total_tokens
                .max(usage.prompt_tokens.saturating_add(usage.completion_tokens));
            if provider_usage_complete && usage.has_w5_token_shape() {
                tracker.actual_tokens += usage.total_tokens;
                tracker.provider_measured_tokens += usage.total_tokens;
            } else {
                let estimated_or_partial_tokens = if reported_total > 0 {
                    reported_total
                } else {
                    fallback_tokens
                };
                tracker.actual_tokens += estimated_or_partial_tokens;
                if self.limits.max_budget_tokens.is_some() {
                    tracker.unmetered_tokens = true;
                }
            }
            if let Some(cost) = usage.cost {
                tracker.actual_cost += cost;
            } else if self.limits.max_cost_usd.is_some() {
                tracker.unmetered_cost = true;
            }
        } else {
            if self.limits.max_budget_tokens.is_some() {
                tracker.unmetered_tokens = true;
            }
            if self.limits.max_cost_usd.is_some() {
                tracker.unmetered_cost = true;
            }
        }
    }
}

#[cfg(test)]
mod zero_total_budget_tests {
    use super::*;

    #[test]
    fn explicit_zero_total_tokens_latches_unmetered_and_blocks_next_reservation() {
        let guard = BudgetGuard::new(
            BudgetLimits {
                max_budget_tokens: Some(100),
                max_cost_usd: None,
            },
            16,
        );
        let reserved = guard.try_reserve(10).expect("first call fits");
        let zero_total_usage = Usage {
            prompt_tokens: 30,
            completion_tokens: 20,
            total_tokens: 0,
            cost: None,
            ..Default::default()
        };
        guard.settle(reserved, Some(&zero_total_usage), true, 10);

        let tracker = guard.tracker.lock().unwrap();
        assert_eq!(tracker.actual_tokens, 50);
        assert_eq!(tracker.provider_measured_tokens, 0);
        assert!(
            tracker.unmetered_tokens,
            "total_tokens == 0 must latch unmetered_tokens even when provider_usage_complete was passed"
        );
        drop(tracker);

        let err = guard
            .try_reserve(10)
            .expect_err("subsequent call must be blocked after zero-total partial usage");
        assert!(err.contains("--max-budget-tokens=100"), "{err}");
    }
}
