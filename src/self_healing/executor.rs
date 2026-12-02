use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, info, warn};

use super::{RecoveryAction, RecoveryStrategy, SelfHealingConfig, StateCheckpoint, StateManager};

/// Callback invoked when [`RecoveryAction::Fallback`] executes.
pub type FallbackHandler = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Recovery execution result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryExecution {
    /// Strategy used
    pub strategy: String,
    /// Started at
    pub started_at: u64,
    /// Completed at
    pub completed_at: Option<u64>,
    /// Success
    pub success: bool,
    /// Actions executed
    pub actions_executed: Vec<String>,
    /// Error if failed
    pub error: Option<String>,
    /// Checkpoint payload recovered by `Restart` or `RestoreCheckpoint`, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_checkpoint: Option<StateCheckpoint>,
    /// Fallback target applied by a registered fallback handler, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_target: Option<String>,
}

/// Tracks retry state for a given error pattern to support exponential backoff.
#[derive(Debug, Clone)]
struct RetryState {
    /// Number of retry attempts so far
    attempt_count: u32,
    /// Delay used on the last retry (ms)
    last_delay_ms: u64,
    /// Timestamp of first attempt
    first_attempt_at: u64,
}

enum ActionOutcome {
    Applied,
    Restored(StateCheckpoint),
    SwitchedFallback(String),
}

/// Recovery executor — runs recovery actions with real retry delays,
/// exponential backoff, checkpoint restore, cache clearing, and more.
pub struct RecoveryExecutor {
    config: SelfHealingConfig,
    /// Execution history
    history: RwLock<VecDeque<RecoveryExecution>>,
    /// Per-pattern retry state for exponential backoff
    retry_states: RwLock<HashMap<String, RetryState>>,
    /// Optional handler performing actual endpoint/profile fallback switches
    fallback_handler: RwLock<Option<FallbackHandler>>,
    /// Statistics
    stats: ExecutorStats,
}

/// Executor statistics
#[derive(Debug, Default)]
pub struct ExecutorStats {
    pub executions: AtomicU64,
    pub successes: AtomicU64,
    pub failures: AtomicU64,
    pub retries_performed: AtomicU64,
    pub total_backoff_ms: AtomicU64,
}

impl RecoveryExecutor {
    pub fn new(config: SelfHealingConfig) -> Self {
        Self {
            history: RwLock::new(VecDeque::with_capacity(100)),
            retry_states: RwLock::new(HashMap::new()),
            fallback_handler: RwLock::new(None),
            config,
            stats: ExecutorStats::default(),
        }
    }

    /// Builder: attach a handler that performs [`RecoveryAction::Fallback`] switches.
    pub fn with_fallback_handler<F>(self, handler: F) -> Self
    where
        F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
    {
        self.set_fallback_handler(handler);
        self
    }

    /// Register or replace the handler that performs [`RecoveryAction::Fallback`] switches.
    pub fn set_fallback_handler<F>(&self, handler: F)
    where
        F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
    {
        *self.fallback_handler.write() = Some(Arc::new(handler));
    }

    /// Execute a recovery strategy without external state access.
    pub async fn execute(&self, strategy: &RecoveryStrategy) -> RecoveryExecution {
        self.execute_internal(strategy, None, None).await
    }

    /// Execute a recovery strategy with state-manager integration for
    /// restore/clear/reset actions.
    pub async fn execute_with_state(
        &self,
        strategy: &RecoveryStrategy,
        state_manager: &StateManager,
    ) -> RecoveryExecution {
        self.execute_internal(strategy, Some(state_manager), None)
            .await
    }

    /// Execute a recovery strategy with state manager and an error pattern key
    /// used to track per-pattern retry state for exponential backoff.
    pub async fn execute_for_pattern(
        &self,
        strategy: &RecoveryStrategy,
        state_manager: &StateManager,
        pattern_key: &str,
    ) -> RecoveryExecution {
        self.execute_internal(strategy, Some(state_manager), Some(pattern_key))
            .await
    }

    async fn execute_internal(
        &self,
        strategy: &RecoveryStrategy,
        state_manager: Option<&StateManager>,
        pattern_key: Option<&str>,
    ) -> RecoveryExecution {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if !self.config.enabled {
            return RecoveryExecution {
                strategy: strategy.name.clone(),
                started_at: now,
                completed_at: Some(now),
                success: false,
                actions_executed: vec![],
                error: Some("Self-healing is disabled".to_string()),
                restored_checkpoint: None,
                fallback_target: None,
            };
        }

        self.stats.executions.fetch_add(1, Ordering::Relaxed);

        let mut actions_executed = Vec::new();
        let mut success = !strategy.actions.is_empty();
        let mut error = if strategy.actions.is_empty() {
            Some("Recovery strategy contains no actions".to_string())
        } else {
            None
        };
        let mut restored_checkpoint: Option<StateCheckpoint> = None;
        let mut fallback_target: Option<String> = None;

        let max_actions = self.config.max_healing_attempts.max(1) as usize;

        for (index, action) in strategy.actions.iter().enumerate() {
            if index >= max_actions {
                success = false;
                error = Some(format!(
                    "Recovery aborted: exceeded max healing attempts ({})",
                    self.config.max_healing_attempts
                ));
                break;
            }

            let name = action_name(action);
            actions_executed.push(name.to_string());

            info!("Executing recovery action: {}", name);

            match self
                .execute_action(action, state_manager, pattern_key)
                .await
            {
                Ok(ActionOutcome::Applied) => {}
                Ok(ActionOutcome::Restored(checkpoint)) => {
                    restored_checkpoint = Some(checkpoint);
                }
                Ok(ActionOutcome::SwitchedFallback(target)) => {
                    fallback_target = Some(target);
                }
                Err(e) => {
                    success = false;
                    error = Some(format!("Action '{}' failed: {}", name, e));
                    warn!("Recovery action '{}' failed: {}", name, e);
                    break;
                }
            }

            debug!("Recovery action '{}' completed successfully", name);
        }

        if success {
            if restored_checkpoint.is_some() {
                if let Some(mgr) = state_manager {
                    mgr.record_restore();
                }
            }
            self.stats.successes.fetch_add(1, Ordering::Relaxed);
            info!(
                "Recovery strategy '{}' completed successfully ({} actions)",
                strategy.name,
                actions_executed.len()
            );
        } else {
            restored_checkpoint = None;
            fallback_target = None;
            self.stats.failures.fetch_add(1, Ordering::Relaxed);
        }

        let completed_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let execution = RecoveryExecution {
            strategy: strategy.name.clone(),
            started_at: now,
            completed_at: Some(completed_at),
            success,
            actions_executed,
            error,
            restored_checkpoint,
            fallback_target,
        };

        {
            let mut history = self.history.write();
            history.push_back(execution.clone());
            while history.len() > 100 {
                history.pop_front();
            }
        }

        execution
    }

    async fn execute_action(
        &self,
        action: &RecoveryAction,
        state_manager: Option<&StateManager>,
        pattern_key: Option<&str>,
    ) -> Result<ActionOutcome, String> {
        match action {
            RecoveryAction::Retry {
                delay_ms,
                max_attempts,
            } => {
                self.execute_retry(*delay_ms, *max_attempts, pattern_key)
                    .await?;
                Ok(ActionOutcome::Applied)
            }

            RecoveryAction::Restart { component } => {
                if component.trim().is_empty() {
                    return Err("component cannot be empty".to_string());
                }

                let manager = state_manager
                    .ok_or_else(|| "state manager unavailable for restart action".to_string())?;

                info!(
                    "Recovery: restarting component '{}' (restoring last checkpoint)",
                    component
                );

                if let Some(checkpoint) = manager.peek(None) {
                    info!(
                        "Component '{}' state restored from checkpoint '{}'",
                        component, checkpoint.id
                    );
                    Ok(ActionOutcome::Restored(checkpoint))
                } else {
                    Err(format!(
                        "no checkpoint available to restart component '{}'",
                        component
                    ))
                }
            }

            RecoveryAction::Fallback { target } => {
                if target.trim().is_empty() {
                    return Err("fallback target cannot be empty".to_string());
                }

                let handler = self.fallback_handler.read().clone().ok_or_else(|| {
                    format!("no fallback handler registered to switch to '{}'", target)
                })?;

                info!("Recovery: activating fallback '{}'", target);
                handler(target)?;
                Ok(ActionOutcome::SwitchedFallback(target.clone()))
            }

            RecoveryAction::RestoreCheckpoint { checkpoint_id } => {
                let manager = state_manager
                    .ok_or_else(|| "state manager unavailable for restore action".to_string())?;

                if let Some(checkpoint) = manager.peek(checkpoint_id.as_deref()) {
                    info!(
                        "Restored checkpoint '{}' ({})",
                        checkpoint.id, checkpoint.description
                    );
                    Ok(ActionOutcome::Restored(checkpoint))
                } else {
                    Err("no checkpoint available to restore".to_string())
                }
            }

            RecoveryAction::ClearCache { scope } => {
                let manager = state_manager.ok_or_else(|| {
                    "state manager unavailable for clear-cache action".to_string()
                })?;

                info!("Recovery: clearing cache (scope: {})", scope);
                manager.clear();

                // Also clear retry states so the next recovery starts fresh
                {
                    self.retry_states.write().clear();
                    debug!("Retry states cleared");
                }

                Ok(ActionOutcome::Applied)
            }

            RecoveryAction::ResetState { scope } => {
                let manager = state_manager.ok_or_else(|| {
                    "state manager unavailable for reset-state action".to_string()
                })?;

                info!("Recovery: resetting state (scope: {})", scope);
                manager.clear();

                // Reset retry tracking
                self.retry_states.write().clear();

                Ok(ActionOutcome::Applied)
            }

            RecoveryAction::Custom { name, params } => {
                if name.trim().is_empty() {
                    return Err("custom action name cannot be empty".to_string());
                }

                info!("Recovery: executing custom action '{}'", name);

                // Reserve Ok for custom actions the agent loop genuinely applies.
                match name.as_str() {
                    "compress_context" => {
                        info!("Custom action: context compression requested");
                        Ok(ActionOutcome::Applied)
                    }
                    "switch_parsing_mode" => {
                        let mode = params.get("mode").map(|s| s.as_str()).unwrap_or("xml");
                        info!("Custom action: switch parsing mode to '{}'", mode);
                        Ok(ActionOutcome::Applied)
                    }
                    _ => Err(format!("unsupported custom recovery action '{}'", name)),
                }
            }
        }
    }

    /// Execute a retry with exponential backoff.
    async fn execute_retry(
        &self,
        base_delay_ms: u64,
        max_attempts: u32,
        pattern_key: Option<&str>,
    ) -> Result<(), String> {
        if max_attempts == 0 {
            return Err("max_attempts must be greater than 0".to_string());
        }

        let key = pattern_key.unwrap_or("default").to_string();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        // Get or create retry state for this pattern
        let (attempt, actual_delay_ms) = {
            let mut states = self.retry_states.write();

            let state = states.entry(key.clone()).or_insert_with(|| RetryState {
                attempt_count: 0,
                last_delay_ms: 0,
                first_attempt_at: now,
            });

            if state.attempt_count >= max_attempts {
                let elapsed = now.saturating_sub(state.first_attempt_at);
                // Clean up exhausted entry to prevent unbounded map growth
                states.remove(&key);
                return Err(format!(
                    "Max retry attempts ({}) exhausted for pattern '{}' over {}s",
                    max_attempts, key, elapsed
                ));
            }

            // Exponential backoff with jitter: base_delay * 2^attempt ± 25%, capped at 30s
            let exponent = state.attempt_count.min(5);
            let base = base_delay_ms.saturating_mul(1u64 << exponent).min(30_000);
            // Simple jitter: ±25% using timestamp nanos as entropy source
            let jitter_seed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos() as u64;
            let jitter_range = base / 4; // 25%
            let jitter_offset = if jitter_range > 0 {
                jitter_seed % (jitter_range * 2)
            } else {
                0
            };
            let actual_delay = base
                .saturating_sub(jitter_range)
                .saturating_add(jitter_offset)
                .min(30_000);

            state.attempt_count += 1;
            state.last_delay_ms = actual_delay;

            (state.attempt_count, actual_delay)
        };

        info!(
            "Retry attempt {}/{} for '{}' — backing off {}ms",
            attempt, max_attempts, key, actual_delay_ms
        );

        self.stats.retries_performed.fetch_add(1, Ordering::Relaxed);
        self.stats
            .total_backoff_ms
            .fetch_add(actual_delay_ms, Ordering::Relaxed);

        // Actual async sleep — this is the real recovery delay. Using `tokio::time::sleep`
        // keeps the Tokio worker free instead of blocking the thread.
        if actual_delay_ms > 0 {
            let capped_delay = actual_delay_ms.min(30_000);
            tokio::time::sleep(Duration::from_millis(capped_delay)).await;
        }

        debug!(
            "Retry backoff complete for '{}' ({}ms elapsed)",
            key, actual_delay_ms
        );

        Ok(())
    }

    /// Reset retry state for a specific pattern (e.g. after a successful operation).
    pub fn reset_retry_state(&self, pattern_key: &str) {
        self.retry_states.write().remove(pattern_key);
    }

    /// Get the current retry attempt count for a pattern.
    pub fn retry_attempt_count(&self, pattern_key: &str) -> u32 {
        self.retry_states
            .read()
            .get(pattern_key)
            .map(|s| s.attempt_count)
            .unwrap_or(0)
    }

    /// Get success rate
    pub fn success_rate(&self) -> f32 {
        let total = self.stats.executions.load(Ordering::Relaxed) as f32;
        let successes = self.stats.successes.load(Ordering::Relaxed) as f32;
        if total > 0.0 {
            successes / total
        } else {
            0.0
        }
    }

    /// Get history
    pub fn history(&self) -> Vec<RecoveryExecution> {
        self.history.read().iter().cloned().collect()
    }

    /// Get summary
    pub fn summary(&self) -> ExecutorSummary {
        ExecutorSummary {
            executions: self.stats.executions.load(Ordering::Relaxed),
            successes: self.stats.successes.load(Ordering::Relaxed),
            failures: self.stats.failures.load(Ordering::Relaxed),
            success_rate: self.success_rate(),
        }
    }
}

impl Default for RecoveryExecutor {
    fn default() -> Self {
        Self::new(SelfHealingConfig::default())
    }
}

/// Executor summary
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutorSummary {
    pub executions: u64,
    pub successes: u64,
    pub failures: u64,
    pub success_rate: f32,
}

fn action_name(action: &RecoveryAction) -> &str {
    match action {
        RecoveryAction::Retry { .. } => "retry",
        RecoveryAction::Restart { .. } => "restart",
        RecoveryAction::Fallback { .. } => "fallback",
        RecoveryAction::RestoreCheckpoint { .. } => "restore",
        RecoveryAction::ClearCache { .. } => "clear_cache",
        RecoveryAction::ResetState { .. } => "reset_state",
        RecoveryAction::Custom { name, .. } => name.as_str(),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/self_healing/executor/executor_test.rs"]
mod tests;
