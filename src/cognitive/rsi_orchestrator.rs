use crate::cognitive::compilation_manager::CompilationSandbox;
use crate::cognitive::meta_learning::MetaLearner;
use crate::cognitive::metrics::MetricsStore;
use crate::cognitive::self_edit::{
    AppliedMutation, ImprovementCategory, ImprovementRecord, ImprovementSource, ImprovementTarget,
    SelfEditOrchestrator,
};
use crate::errors::{Result, SelfwareError};
use crate::safety::process_env::SanitizedEnvExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;
use tracing::{debug, error, info, warn};

/// Serializable snapshot of RSI loop state for persistence across restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RSIState {
    /// Total iterations completed so far (across restarts).
    pub total_iterations: usize,
    /// Consecutive failures at the time of save.
    pub consecutive_failures: usize,
    /// Max iterations limit.
    pub max_iterations: usize,
    /// Circuit-breaker threshold.
    pub max_consecutive_failures: usize,
}

/// What one improvement cycle actually did.
///
/// `NoEligibleMutation` is deliberately NOT a failure. The cycle it replaces
/// returned `Ok(false)`, which `run_loop` counted toward the circuit breaker —
/// so a run in which nothing was ever attempted reported "N consecutive
/// failures" and stopped on a breaker that had never fired. With the category
/// cooldown persisted, that misreport could repeat across restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CycleOutcome {
    /// A mutation was evaluated on the paid suites and improved fitness; the
    /// failure counter resets.
    Improved,
    /// A mutation was attempted and did not improve fitness. Counts toward the
    /// circuit breaker.
    NotImproved,
    /// Nothing was attempted: there was no target, or none with a mutation that
    /// can reach evaluation. Not a failure.
    NoEligibleMutation,
}

/// The outer loop for Recursive Self-Improvement
pub struct RSIOrchestrator {
    edit_orchestrator: SelfEditOrchestrator,
    meta_learner: MetaLearner,
    metrics: MetricsStore,
    project_root: PathBuf,
    is_running: bool,
    /// Hard upper bound on the number of improvement iterations before the loop terminates.
    max_iterations: usize,
    /// Total iterations completed (persisted across restarts).
    total_iterations: usize,
    /// Tracks how many improvement cycles have failed in a row without a single success.
    consecutive_failures: usize,
    /// Circuit-breaker threshold: if this many consecutive failures occur, the loop aborts.
    max_consecutive_failures: usize,
    /// Per-run ceiling on improvement iterations. Each iteration runs TWO paid
    /// e2e benchmark suites (baseline + sandbox), so an unbounded run burns
    /// unbounded money — the old default allowed 100 iterations (200 suites)
    /// per run. Override with `SELFWARE_RSI_MAX_ITERATIONS_PER_RUN`.
    max_iterations_per_run: usize,
    /// Path to the persisted RSI state file.
    state_path: PathBuf,
    /// Latched true when `rsi_state.json` failed to load for any reason other
    /// than genuine `NotFound` (e.g. corrupt JSON, symlink, non-regular file,
    /// or `PermissionDenied`). Keeps the circuit breaker open and blocks
    /// `save_state` from overwriting the unreadable file.
    state_load_failed: bool,
    /// Human-readable error from the failed state load, if latched.
    state_load_error: Option<String>,
    /// Most recent baseline metrics load error encountered during improvement recording.
    last_metrics_error: Option<String>,
}

/// Default per-run iteration ceiling (10 iterations = 20 paid e2e suites).
const DEFAULT_MAX_ITERATIONS_PER_RUN: usize = 10;

/// Env var overriding the per-run iteration ceiling.
const MAX_ITERATIONS_PER_RUN_ENV: &str = "SELFWARE_RSI_MAX_ITERATIONS_PER_RUN";

/// Read the per-run iteration ceiling from the environment, falling back to
/// the default when unset or unparseable.
fn max_iterations_per_run_from_env() -> usize {
    parse_max_iterations_per_run(std::env::var(MAX_ITERATIONS_PER_RUN_ENV).ok().as_deref())
}

/// Pure parsing core of [`max_iterations_per_run_from_env`]: a positive
/// integer wins; anything else falls back to the default. Kept separate so it
/// is deterministically unit-testable without touching process environment.
fn parse_max_iterations_per_run(value: Option<&str>) -> usize {
    value
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_MAX_ITERATIONS_PER_RUN)
}

impl RSIOrchestrator {
    pub fn new(project_root: PathBuf) -> Self {
        let state_path = Self::default_state_path(&project_root);
        let metrics_path = project_root.join(".selfware").join("metrics.jsonl");
        let mut orch = Self {
            edit_orchestrator: SelfEditOrchestrator::new(project_root.clone()),
            meta_learner: MetaLearner::new(),
            metrics: MetricsStore::with_path(metrics_path),
            project_root,
            is_running: false,
            max_iterations: 100,
            total_iterations: 0,
            consecutive_failures: 0,
            max_consecutive_failures: 5,
            max_iterations_per_run: max_iterations_per_run_from_env(),
            state_path,
            state_load_failed: false,
            state_load_error: None,
            last_metrics_error: None,
        };
        let _ = orch.reload_state();
        orch
    }

    fn default_state_path(project_root: &Path) -> PathBuf {
        project_root.join(".selfware").join("rsi_state.json")
    }

    /// Whether the most recent `rsi_state.json` load failed (non-`NotFound`).
    pub fn state_load_failed(&self) -> bool {
        self.state_load_failed
    }

    /// Diagnostic message when `state_load_failed()` is true.
    pub fn state_load_error(&self) -> Option<&str> {
        self.state_load_error.as_deref()
    }

    /// Most recent baseline metrics load error from `record_improvement`, if any.
    pub fn last_metrics_error(&self) -> Option<&str> {
        self.last_metrics_error.as_deref()
    }

    /// Whether the RSI circuit breaker is currently open (either due to a
    /// latched state/history/meta-learner load failure or reaching `max_consecutive_failures`).
    pub fn is_circuit_breaker_open(&self) -> bool {
        self.state_load_failed
            || self.edit_orchestrator.history_load_failed()
            || self.meta_learner.state_load_failed()
            || self.consecutive_failures >= self.max_consecutive_failures
    }

    fn check_persistence_latches(&self) -> Result<()> {
        if self.state_load_failed {
            return Err(SelfwareError::Internal(format!(
                "RSI circuit breaker open: refusing to run because RSI state {} failed to load ({})",
                self.state_path.display(),
                self.state_load_error
                    .as_deref()
                    .unwrap_or("state load failed")
            )));
        }
        if self.edit_orchestrator.history_load_failed() {
            return Err(SelfwareError::Internal(format!(
                "RSI circuit breaker open: refusing to run because improvement history failed to load ({})",
                self.edit_orchestrator
                    .history_load_error()
                    .unwrap_or("history load failed")
            )));
        }
        if self.meta_learner.state_load_failed() {
            let reason = self
                .meta_learner
                .state_load_error()
                .unwrap_or_else(|| "meta-learner state load failed".to_string());
            return Err(SelfwareError::Internal(format!(
                "RSI circuit breaker open: refusing to run because meta-learner state failed to load ({reason})"
            )));
        }
        Ok(())
    }

    /// Override the per-run iteration ceiling (see
    /// `DEFAULT_MAX_ITERATIONS_PER_RUN`). Each iteration runs two paid e2e
    /// benchmark suites, so this is effectively the run's cost ceiling.
    pub fn with_max_iterations_per_run(mut self, max: usize) -> Self {
        self.max_iterations_per_run = max.max(1);
        self
    }

    /// Save the current loop state to disk so it can be resumed.
    ///
    /// The write is atomic: the JSON goes to a temp file in the same
    /// directory, is fsynced, then renamed over the target — a crash
    /// mid-write can never leave a truncated `rsi_state.json` (same pattern
    /// as `session::chat_store`).
    ///
    /// Refuses to overwrite the existing file when a previous load failed.
    pub fn save_state(&self) -> std::result::Result<(), std::io::Error> {
        if self.state_load_failed {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "refusing to overwrite RSI state {} after failed load: {}",
                    self.state_path.display(),
                    self.state_load_error
                        .as_deref()
                        .unwrap_or("state load failed")
                ),
            ));
        }
        check_rsi_state_parent_dir(&self.state_path, true)?;
        match std::fs::symlink_metadata(&self.state_path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to overwrite symlink or non-regular RSI state {}",
                        self.state_path.display()
                    ),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let state = RSIState {
            total_iterations: self.total_iterations,
            consecutive_failures: self.consecutive_failures,
            max_iterations: self.max_iterations,
            max_consecutive_failures: self.max_consecutive_failures,
        };
        let json = serde_json::to_string_pretty(&state).map_err(std::io::Error::other)?;

        crate::session::checkpoint::write_bytes_atomically(
            &self.state_path,
            json.as_bytes(),
            0o600,
        )?;
        Ok(())
    }

    /// Access the RSI performance metrics store.
    pub fn metrics_store(&self) -> &MetricsStore {
        &self.metrics
    }

    fn load_state_optional(&self) -> std::result::Result<Option<RSIState>, std::io::Error> {
        if !check_rsi_state_parent_dir(&self.state_path, false)? {
            return Ok(None);
        }
        match std::fs::symlink_metadata(&self.state_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing to load symlink or non-regular RSI state {}",
                            self.state_path.display()
                        ),
                    ));
                }
            }
        }
        let data = crate::tools::file::read_to_string_capped(
            &self.state_path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .map_err(|e| match e.downcast_ref::<std::io::Error>() {
            Some(ioe) => std::io::Error::new(ioe.kind(), e.to_string()),
            None => std::io::Error::other(e.to_string()),
        })?;
        let parsed = serde_json::from_str(&data)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        Ok(Some(parsed))
    }

    /// Load previously persisted state (`Err(NotFound)` when genuinely absent).
    pub fn load_state(&self) -> std::result::Result<RSIState, std::io::Error> {
        match self.load_state_optional()? {
            Some(state) => Ok(state),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("RSI state file not found: {}", self.state_path.display()),
            )),
        }
    }

    /// Load or reload persisted state from `state_path`, latching the circuit
    /// breaker open if `rsi_state.json` exists or is blocked by an unreadable /
    /// symlink / corrupt entry. Only genuine `NotFound` initializes fresh state.
    pub fn reload_state(&mut self) -> std::result::Result<(), std::io::Error> {
        match self.load_state_optional() {
            Ok(None) => {
                self.state_load_failed = false;
                self.state_load_error = None;
                Ok(())
            }
            Ok(Some(state)) => {
                self.state_load_failed = false;
                self.state_load_error = None;
                // Decay the stored failure streak on load instead of carrying it
                // across verbatim. A state file saved on a tripped breaker
                // (5 consecutive failures) would otherwise re-abort iteration 1 of
                // every future run: the first non-improving cycle would trip the
                // breaker again instantly, locking the loop across restarts until
                // the state file is deleted by hand. Halving preserves the
                // breaker's hysteresis — a transient bad run ages out
                // geometrically, while a persistently broken environment still
                // re-engages the breaker within two or three failures, keeping
                // the paid-suite budget protection.
                let loaded = state.consecutive_failures;
                let decayed = loaded / 2;
                info!(
                    "Restored RSI state: {} iterations completed; failure streak {} decayed to {} \
                     on restart so a tripped breaker cannot instantly re-abort the loop",
                    state.total_iterations, loaded, decayed
                );
                self.total_iterations = state.total_iterations;
                self.consecutive_failures = decayed;
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string();
                error!(
                    "Failed to load RSI state from {}: {}; latching circuit breaker OPEN and refusing overwrites",
                    self.state_path.display(),
                    msg
                );
                self.state_load_failed = true;
                self.state_load_error = Some(msg);
                self.consecutive_failures =
                    self.consecutive_failures.max(self.max_consecutive_failures);
                Err(err)
            }
        }
    }

    /// Record one failed (or non-improving) cycle: bump `consecutive_failures`,
    /// warn when the next failure would trip the breaker, and when the
    /// threshold is reached persist state and return the circuit-breaker
    /// error that aborts the loop. Non-improving cycles count too — each one
    /// burned two paid e2e suites without progress, so an unbroken string of
    /// them must abort the loop exactly like unbroken errors. Only a genuine
    /// improvement (`Ok(true)` in `run_loop`) resets the counter.
    fn record_cycle_failure(&mut self, iteration: usize) -> Result<()> {
        self.consecutive_failures += 1;

        if self.consecutive_failures >= self.max_consecutive_failures {
            error!(
                "Circuit breaker tripped: {} consecutive failures reached the limit of {}. \
                 Aborting RSI loop to prevent runaway damage.",
                self.consecutive_failures, self.max_consecutive_failures
            );
            // Persist state before aborting so it survives the restart.
            self.total_iterations += iteration;
            if let Err(save_err) = self.save_state() {
                warn!(
                    "Failed to save RSI state on circuit-breaker abort: {}",
                    save_err
                );
            }
            return Err(SelfwareError::Internal(format!(
                "RSI loop aborted: {} consecutive failures (limit: {})",
                self.consecutive_failures, self.max_consecutive_failures
            )));
        }

        if self.consecutive_failures >= self.max_consecutive_failures.saturating_sub(1) {
            warn!(
                "Next failure will trip the circuit breaker ({}/{} consecutive failures)",
                self.consecutive_failures, self.max_consecutive_failures
            );
        }
        Ok(())
    }

    /// Run the RSI outer loop with safety guardrails.
    ///
    /// The loop will terminate if any of the following conditions are met:
    /// - `max_iterations` cycles have been executed (lifetime, persisted).
    /// - `max_iterations_per_run` cycles have been executed in THIS invocation
    ///   (per-run cost ceiling — each iteration runs two paid e2e suites).
    /// - `max_consecutive_failures` failures occur in a row (circuit breaker).
    /// - `stop()` is called externally.
    pub async fn run_loop(&mut self) -> Result<()> {
        self.check_persistence_latches()?;
        self.is_running = true;
        // Don't reset consecutive_failures — the restored value from disk
        // carries over so the circuit breaker state survives restarts.
        let mut iteration: usize = 0;

        info!(
            "Starting outer RSI loop (max_iterations={}, total_completed={}, max_consecutive_failures={}, max_iterations_per_run={})...",
            self.max_iterations, self.total_iterations, self.max_consecutive_failures, self.max_iterations_per_run
        );

        while self.is_running
            && (self.total_iterations + iteration) < self.max_iterations
            && iteration < self.max_iterations_per_run
        {
            iteration += 1;
            let global_iter = self.total_iterations + iteration;
            info!("RSI iteration {}/{}", global_iter, self.max_iterations);

            // Warn when approaching the iteration limit
            let remaining = self.max_iterations - global_iter;
            if remaining <= 10 && remaining > 0 {
                warn!(
                    "Approaching iteration limit: {} iterations remaining",
                    remaining
                );
            }

            let cycle_result = self.execute_improvement_cycle().await;
            match cycle_result {
                Ok(CycleOutcome::Improved) => {
                    info!("Improvement cycle succeeded and was integrated.");
                    self.consecutive_failures = 0;
                }
                Ok(CycleOutcome::NotImproved) => {
                    info!("Improvement cycle did not yield a better fitness score. Changes discarded.");
                    // Non-improving cycles count toward the circuit breaker
                    // (see record_cycle_failure); a genuine improvement is
                    // the only thing that resets it.
                    self.record_cycle_failure(iteration)?;
                }
                Ok(CycleOutcome::NoEligibleMutation) => {
                    // Nothing was attempted, so there is no failure to count,
                    // and no point continuing: the scan is deterministic, so
                    // the next cycle would find the same empty set.
                    warn!(
                        "RSI loop stopped: no eligible improvement target — no candidate has a \
                         mutation that can reach evaluation. Nothing was attempted, so the \
                         circuit breaker is not engaged."
                    );
                    self.is_running = false;
                    break;
                }
                Err(SelfwareError::Safety(crate::errors::SafetyError::KillswitchActive {
                    reason,
                })) => {
                    warn!("RSI loop stopped immediately: fail-closed killswitch active: {reason}");
                    self.is_running = false;
                    break;
                }
                Err(e) => {
                    error!("Improvement cycle failed: {}", e);
                    self.record_cycle_failure(iteration)?;

                    // Exponential backoff: 60s * 2^(failures-1), capped at 3600s
                    let backoff_secs = std::cmp::min(
                        60u64.saturating_mul(1u64 << (self.consecutive_failures - 1)),
                        3600,
                    );
                    warn!(
                        "Backing off for {} seconds before next attempt",
                        backoff_secs
                    );
                    tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                    continue;
                }
            }

            // Normal inter-cycle sleep (only on non-error paths; errors use backoff above)
            tokio::time::sleep(Duration::from_secs(60)).await;
        }

        self.total_iterations += iteration;

        if self.total_iterations >= self.max_iterations {
            warn!(
                "RSI loop terminated: reached maximum iteration limit of {}",
                self.max_iterations
            );
        } else if iteration >= self.max_iterations_per_run && self.is_running {
            // Honest cost-ceiling stop: each iteration runs TWO paid e2e
            // benchmark suites (baseline + sandbox), so this caps the spend
            // of a single `run_loop` invocation.
            warn!(
                "RSI run stopped: per-run cost ceiling reached ({} iterations = {} paid e2e suites this run). \
                 Rerun to continue from persisted state, or raise the ceiling via {}.",
                iteration,
                iteration.saturating_mul(2),
                MAX_ITERATIONS_PER_RUN_ENV
            );
        }

        // Persist state on clean exit so it survives process restarts.
        if let Err(e) = self.save_state() {
            warn!("Failed to save RSI state on exit: {}", e);
        }

        Ok(())
    }

    pub fn stop(&mut self) {
        self.is_running = false;
        // Save state when explicitly stopped (e.g. Ctrl+C handler).
        if let Err(e) = self.save_state() {
            warn!("Failed to save RSI state on stop: {}", e);
        }
    }

    /// Executes a single plan -> act -> verify -> reflect cycle.
    ///
    /// Returns what the cycle actually did — see [`CycleOutcome`]. A cycle that
    /// attempts nothing is reported as [`CycleOutcome::NoEligibleMutation`], not
    /// as a failure.
    async fn execute_improvement_cycle(&mut self) -> Result<CycleOutcome> {
        info!("Beginning new improvement cycle");

        self.check_persistence_latches()?;

        // Fail-closed killswitch check before starting cycle
        if let Err(err) = crate::safety::killswitch::check_killswitch(Some(&self.project_root)) {
            warn!("Killswitch active in RSI orchestrator: {err}; halting cycle");
            return Err(SelfwareError::Safety(
                crate::errors::SafetyError::KillswitchActive {
                    reason: err.to_string(),
                },
            ));
        }

        // NOTE on cost: each cycle that reaches fitness evaluation runs TWO
        // paid e2e benchmark suites (baseline + sandbox). Cheap local gates
        // (target selection, trivial-mutation detection, compilation/tests)
        // therefore run FIRST so mutations that cannot matter never burn a
        // paid suite.

        // 1. Consult meta-learner for strategy priorities (fail-closed if latched)
        let strategy_rankings = self.meta_learner.try_analyze_strategies()?;
        if !strategy_rankings.is_empty() {
            info!(
                "Meta-learner strategy rankings (top 3): {:?}",
                strategy_rankings.iter().take(3).collect::<Vec<_>>()
            );
        }

        // 2. Identify Target (Introspect — fail-closed if history or metrics failed to load)
        let mut targets = self.edit_orchestrator.try_analyze_self()?;
        if targets.is_empty() {
            info!("No improvement targets found in this cycle.");
            return Ok(CycleOutcome::NoEligibleMutation);
        }

        // Re-weight target priorities using meta-learned category weights
        for target in &mut targets {
            target.priority = self
                .meta_learner
                .try_weight_priority(&target.category, target.priority)?;
        }
        // Re-sort by weighted priority (highest first)
        targets.sort_by(|a, b| {
            b.priority
                .partial_cmp(&a.priority)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Pick highest priority targets that have a concrete mutation strategy.
        if crate::safety::killswitch::is_killswitch_active() {
            warn!("Killswitch active; blocking target selection");
            return Err(SelfwareError::Safety(
                crate::errors::SafetyError::KillswitchActive {
                    reason: "Killswitch active during target selection".to_string(),
                },
            ));
        }
        let eligible_targets: Vec<ImprovementTarget> = targets
            .iter()
            .filter(|t| self.edit_orchestrator.supports_target(t))
            .cloned()
            .collect();
        if eligible_targets.is_empty() {
            info!(
                "No supported improvement targets found in this cycle ({} candidate(s), none \
                 with a mutation that can reach evaluation).",
                targets.len()
            );
            return Ok(CycleOutcome::NoEligibleMutation);
        }

        let mut selected: Option<(
            ImprovementTarget,
            crate::cognitive::compilation_manager::CompilationSandbox,
            crate::cognitive::self_edit::AppliedMutation,
        )> = None;
        let mut saw_read_failure = false;
        let mut last_apply_err: Option<anyhow::Error> = None;

        for candidate in eligible_targets {
            // Re-check killswitch on every candidate iteration so a mid-loop
            // trip halts immediately rather than continuing through the list.
            if let Err(err) = crate::safety::killswitch::check_killswitch(Some(&self.project_root))
            {
                warn!("Killswitch active in RSI orchestrator loop: {err}; halting cycle");
                return Err(SelfwareError::Safety(
                    crate::errors::SafetyError::KillswitchActive {
                        reason: err.to_string(),
                    },
                ));
            }

            info!("Selected improvement target: {:?}", candidate);

            // 3. Create Sandbox
            let sandbox = self.edit_orchestrator.create_sandbox()?;

            // 4. Apply Mutation
            info!("Applying mutation to sandbox...");
            let applied = match self
                .edit_orchestrator
                .apply_target_in_sandbox(&candidate, &sandbox)
            {
                Ok(applied) => applied,
                Err(e) => {
                    let _ = sandbox.cleanup();
                    let msg = e.to_string();
                    let msg_lower = msg.to_ascii_lowercase();
                    if crate::safety::killswitch::is_killswitch_active()
                        || msg_lower.contains("killswitch")
                    {
                        return Err(SelfwareError::Safety(
                            crate::errors::SafetyError::KillswitchActive { reason: msg },
                        ));
                    }
                    if msg_lower.contains("deny list")
                        || msg_lower.contains("path traversal")
                        || msg_lower.contains("escapes sandbox")
                    {
                        return Err(e.into());
                    }
                    warn!(
                        "Failed to apply mutation for '{}': {} — continuing to next candidate",
                        candidate.description, e
                    );
                    last_apply_err = Some(e);
                    continue;
                }
            };
            info!("Applied mutation: {}", applied.summary);

            // 4b. Trivial-mutation gate (free): if the diff only rewrites comment
            // or documentation lines, the mutation cannot change benchmark
            // behaviour — skip the paid evaluation entirely instead of burning
            // two e2e suites to confirm a no-op. An unreadable diff is NEVER
            // labeled SkippedTrivial: record it as a failed check and keep
            // scanning remaining candidates.
            match try_mutation_is_trivial(
                &self.project_root,
                sandbox.work_dir(),
                &applied.edited_files,
            ) {
                Ok(true) => {
                    info!(
                        "Mutation for '{}' only touches comment/doc lines — skipping paid e2e evaluation.",
                        candidate.description
                    );
                    self.record_improvement(
                        &candidate,
                        None,
                        0.0,
                        false,
                        true,
                        crate::cognitive::self_edit::ProposalStatus::SkippedTrivial,
                    )
                    .await?;
                    sandbox.cleanup()?;
                }
                Ok(false) => {
                    selected = Some((candidate, sandbox, applied));
                    break;
                }
                Err(read_err) => {
                    warn!(
                        "Failed to read mutation diff for '{}': {} — recording failure and scanning remaining candidates.",
                        candidate.description, read_err
                    );
                    self.record_improvement(
                        &candidate,
                        None,
                        0.0,
                        false,
                        true,
                        crate::cognitive::self_edit::ProposalStatus::VerificationFailed,
                    )
                    .await?;
                    sandbox.cleanup()?;
                    saw_read_failure = true;
                }
            }
        }

        let Some((target, sandbox, applied)) = selected else {
            if saw_read_failure {
                return Ok(CycleOutcome::NotImproved);
            }
            if let Some(apply_err) = last_apply_err {
                return Err(apply_err.into());
            }
            return Ok(CycleOutcome::NoEligibleMutation);
        };

        // 5. Verify compilation and tests in sandbox (local, no paid suites)
        info!("Verifying compilation in sandbox...");
        if !sandbox.verify()? {
            warn!("Compilation or tests failed in sandbox. Rejecting mutation.");
            // Baseline was not measured yet (see note above) — record a 0.0
            // baseline; the record's `verified=false` marks this as rejected
            // before evaluation, so the exact baseline is not meaningful.
            self.record_improvement(
                &target,
                None,
                0.0,
                false,
                true,
                crate::cognitive::self_edit::ProposalStatus::VerificationFailed,
            )
            .await?;
            sandbox.cleanup()?;
            return Ok(CycleOutcome::NotImproved);
        }

        // 6. Measure Baseline Fitness (PAID suite #1) — deferred until the
        // mutation is known to be non-trivial and compiling.
        let baseline_report = self.run_benchmark_report(&self.project_root).await?;
        let baseline_score = baseline_report.average_score;
        debug!("Baseline fitness score: {}", baseline_score);

        // 7. Measure New Fitness in Sandbox (PAID suite #2)
        let new_report = self.run_benchmark_report(sandbox.work_dir()).await?;
        let new_score = new_report.average_score;
        debug!("New fitness score: {}", new_score);

        // 7a. DarwinX Non-Regression Invariant Gate:
        // Passed(baseline) ∩ Failed(candidate) = ∅
        if let Err(regressed) = baseline_report.check_darwinx_non_regression(&new_report) {
            warn!(
                "DarwinX Non-Regression violation: candidate broke previously passing scenario(s): {:?}. Rejecting mutation.",
                regressed
            );
            self.record_improvement(
                &target,
                Some(new_score),
                baseline_score,
                true,
                true,
                crate::cognitive::self_edit::ProposalStatus::EvaluatedRegression,
            )
            .await?;
            sandbox.cleanup()?;
            return Ok(CycleOutcome::NotImproved);
        }

        // 7c. Evaluate
        if new_score > baseline_score {
            info!(
                "Mutation improved fitness ({} > {}). Merging.",
                new_score, baseline_score
            );
            // Validate baseline metrics store before merging sandbox changes so a
            // corrupt/symlinked metrics store fails closed prior to workspace mutation.
            if let Err(err) = self.metrics.running_average(5) {
                let err_msg = err.to_string();
                self.last_metrics_error = Some(err_msg.clone());
                let _ = sandbox.cleanup();
                return Err(SelfwareError::Internal(format!(
                    "Refusing to merge and record improvement '{}' because baseline metrics store failed to load: {}",
                    target.id, err_msg
                )));
            }
            self.merge_sandbox(sandbox, &applied).await?;

            // Record success
            self.record_improvement(
                &target,
                Some(new_score),
                baseline_score,
                true,
                false,
                crate::cognitive::self_edit::ProposalStatus::EvaluatedSuccess,
            )
            .await?;
            Ok(CycleOutcome::Improved)
        } else {
            info!(
                "Mutation degraded or did not improve fitness ({} <= {}). Rolling back.",
                new_score, baseline_score
            );
            self.record_improvement(
                &target,
                Some(new_score),
                baseline_score,
                true,
                true,
                crate::cognitive::self_edit::ProposalStatus::EvaluatedRegression,
            )
            .await?;
            sandbox.cleanup()?;
            Ok(CycleOutcome::NotImproved)
        }
    }

    async fn run_benchmark_report(&self, work_dir: &std::path::Path) -> Result<BenchmarkReport> {
        info!("Running E2E benchmark suite in {:?}", work_dir);
        let script_path = work_dir.join("system_tests/projecte2e/run_projecte2e.sh");

        let run_id = uuid::Uuid::new_v4().to_string();
        let reports_dir = work_dir.join("system_tests/projecte2e/reports");
        crate::evolution::fitness::prune_report_dirs(&reports_dir, "rsi-", 10, &[]);
        let unique_out_dir = reports_dir.join(format!("rsi-{}", run_id));
        std::fs::create_dir_all(&unique_out_dir).map_err(|e| {
            SelfwareError::Internal(format!(
                "Failed to create benchmark output directory: {}",
                e
            ))
        })?;

        let _lease_file = std::fs::File::create(unique_out_dir.join(".lease"))
            .map_err(|e| SelfwareError::Internal(format!("Failed to create lease file: {}", e)))?;
        #[cfg(unix)]
        unsafe {
            use std::os::fd::AsRawFd;
            let rc = nix::libc::flock(
                _lease_file.as_raw_fd(),
                nix::libc::LOCK_EX | nix::libc::LOCK_NB,
            );
            if rc != 0 {
                return Err(SelfwareError::Internal(format!(
                    "Failed to acquire exclusive lease lock on {}: rc={rc}",
                    unique_out_dir.display()
                )));
            }
        }
        let _ = crate::session::checkpoint::write_bytes_atomically(
            &unique_out_dir.join(".lease_pid"),
            std::process::id().to_string().as_bytes(),
            0o600,
        );
        let _lease_guard = crate::evolution::fitness::LeaseGuard {
            dir: unique_out_dir.clone(),
            lease_file: Some(_lease_file),
        };

        let output = Command::new("bash")
            .sanitized_env()
            .arg(&script_path)
            .env("OUT_DIR", &unique_out_dir)
            .env("SELFWARE_LEASE_HELD", "1")
            .current_dir(work_dir)
            .output()
            .await
            .map_err(|e| {
                SelfwareError::Internal(format!("Failed to run benchmark script: {}", e))
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(SelfwareError::Internal(format!(
                "Benchmark script failed with exit code {:?}: {}",
                output.status.code(),
                stderr
            )));
        }

        if let Err(e) = crate::session::checkpoint::write_bytes_atomically(
            &unique_out_dir.join(".completed"),
            b"",
            0o600,
        ) {
            tracing::warn!(
                "Failed to write .completed marker to {}: {e}",
                unique_out_dir.display()
            );
        }

        let results_tsv = unique_out_dir.join("results.tsv");
        if !results_tsv.exists() {
            return Err(SelfwareError::Internal(format!(
                "Benchmark results.tsv not found in {:?}",
                unique_out_dir
            )));
        }

        let tsv_content = crate::tools::file::read_to_string_capped(
            &results_tsv,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .map_err(|e| SelfwareError::Internal(format!("Failed to read results.tsv: {}", e)))?;

        parse_benchmark_report(&tsv_content).map_err(|e| {
            SelfwareError::Internal(format!("Failed to parse benchmark report: {}", e))
        })
    }

    async fn merge_sandbox(
        &self,
        sandbox: CompilationSandbox,
        applied: &AppliedMutation,
    ) -> Result<()> {
        // Re-check killswitch immediately before writing back to workspace
        if let Err(err) = crate::safety::killswitch::check_killswitch(Some(&self.project_root)) {
            warn!("Killswitch active before merge_sandbox: {err}; aborting merge");
            return Err(SelfwareError::Safety(
                crate::errors::SafetyError::KillswitchActive {
                    reason: err.to_string(),
                },
            ));
        }

        info!("Merging sandbox changes back to main workspace...");

        if applied.edited_files.is_empty() {
            return Ok(());
        }

        let canonical_project_root = self.project_root.canonicalize().map_err(|e| {
            SelfwareError::Internal(format!("Failed to canonicalize project root: {}", e))
        })?;
        let canonical_sandbox_root = sandbox.work_dir().canonicalize().map_err(|e| {
            SelfwareError::Internal(format!("Failed to canonicalize sandbox root: {}", e))
        })?;

        struct StagedMergeFile {
            rel_path: String,
            destination: PathBuf,
            new_bytes: Vec<u8>,
            new_mode: u32,
            original: Option<(Vec<u8>, u32)>,
        }

        // Deduplicate edited_files while preserving first-seen order so each
        // destination's pre-merge snapshot is captured once from the clean workspace.
        let mut unique_rel_paths = Vec::with_capacity(applied.edited_files.len());
        let mut seen_rel_paths = std::collections::HashSet::new();
        for rel_path in &applied.edited_files {
            if seen_rel_paths.insert(rel_path.clone()) {
                unique_rel_paths.push(rel_path.clone());
            }
        }

        // Phase 1: Validate every path and snapshot all source + pre-existing destination
        // bytes BEFORE touching any destination directory or file on disk.
        let mut staged: Vec<StagedMergeFile> = Vec::with_capacity(unique_rel_paths.len());
        for rel_path in unique_rel_paths {
            let rel = Path::new(&rel_path);
            if rel.is_absolute()
                || rel
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(SelfwareError::Internal(format!(
                    "Path traversal detected or absolute path forbidden in merge candidate: {}",
                    rel_path
                )));
            }

            let dummy_target = ImprovementTarget::new(
                ImprovementCategory::CodeQuality,
                "merge_check",
                "merge_check",
                ImprovementSource::TechDebt,
            )
            .with_file(rel_path.clone());
            if self.edit_orchestrator.is_denied(&dummy_target) {
                return Err(SelfwareError::Internal(format!(
                    "Cannot merge denied file: {}",
                    rel_path
                )));
            }

            // Verify every component of `rel` inside `sandbox.work_dir()` via
            // `symlink_metadata` so an in-sandbox symlink (e.g. `src/foo.rs ->
            // .git/config`) can never pass containment and be read through its
            // canonical target.
            let mut source_probe = sandbox.work_dir().to_path_buf();
            for comp in rel.components() {
                let std::path::Component::Normal(seg) = comp else {
                    return Err(SelfwareError::Internal(format!(
                        "Invalid sandbox source path component in {}",
                        rel_path
                    )));
                };
                source_probe.push(seg);
                let meta = std::fs::symlink_metadata(&source_probe).map_err(|e| {
                    SelfwareError::Internal(format!(
                        "Failed to inspect sandbox source component {}: {}",
                        rel_path, e
                    ))
                })?;
                if meta.file_type().is_symlink() {
                    return Err(SelfwareError::Internal(format!(
                        "Refusing to merge symlinked sandbox source component: {}",
                        rel_path
                    )));
                }
            }

            let source = sandbox.work_dir().join(rel);
            let canonical_source = source.canonicalize().map_err(|e| {
                SelfwareError::Internal(format!(
                    "Failed to canonicalize sandbox source {}: {}",
                    rel_path, e
                ))
            })?;
            if !canonical_source.starts_with(&canonical_sandbox_root) {
                return Err(SelfwareError::Internal(format!(
                    "Sandbox source {} escapes sandbox directory",
                    rel_path
                )));
            }

            // Validate existing destination ancestors without mutating the workspace yet.
            let mut ancestor = self.project_root.clone();
            if let Some(rel_parent) = rel.parent() {
                for comp in rel_parent.components() {
                    let std::path::Component::Normal(seg) = comp else {
                        return Err(SelfwareError::Internal(format!(
                            "Invalid merge path component in {}",
                            rel_path
                        )));
                    };
                    ancestor.push(seg);
                    match std::fs::symlink_metadata(&ancestor) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() {
                                return Err(SelfwareError::Internal(format!(
                                    "Merge destination ancestor {} is a symlink",
                                    rel_path
                                )));
                            }
                            if !meta.is_dir() {
                                return Err(SelfwareError::Internal(format!(
                                    "Merge destination ancestor {} is not a directory",
                                    rel_path
                                )));
                            }
                            let canon_anc = ancestor.canonicalize().map_err(|e| {
                                SelfwareError::Internal(format!(
                                    "Failed to canonicalize destination ancestor {}: {}",
                                    rel_path, e
                                ))
                            })?;
                            if !canon_anc.starts_with(&canonical_project_root) {
                                return Err(SelfwareError::Internal(format!(
                                    "Merge destination {} escapes project root",
                                    rel_path
                                )));
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                        Err(e) => {
                            return Err(SelfwareError::Internal(format!(
                                "Failed to inspect merge destination ancestor {}: {}",
                                rel_path, e
                            )));
                        }
                    }
                }
            }

            let destination = self.project_root.join(rel);
            let original = match destination.symlink_metadata() {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        return Err(SelfwareError::Internal(format!(
                            "Merge destination {} is not a regular file",
                            rel_path
                        )));
                    }
                    let orig_bytes = read_regular_file_nofollow(&destination).map_err(|e| {
                        SelfwareError::Internal(format!(
                            "Failed to snapshot pre-merge destination {}: {}",
                            rel_path, e
                        ))
                    })?;
                    #[cfg(unix)]
                    let orig_mode = {
                        use std::os::unix::fs::PermissionsExt;
                        meta.permissions().mode() & 0o777
                    };
                    #[cfg(not(unix))]
                    let orig_mode = 0o644;
                    Some((orig_bytes, orig_mode))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    return Err(SelfwareError::Internal(format!(
                        "Failed to inspect merge destination {}: {}",
                        rel_path, e
                    )));
                }
            };

            let new_bytes = read_regular_file_nofollow(&source).map_err(|e| {
                SelfwareError::Internal(format!(
                    "Failed to read sandbox source {}: {}",
                    rel_path, e
                ))
            })?;
            #[cfg(unix)]
            let new_mode = {
                use std::os::unix::fs::PermissionsExt;
                std::fs::symlink_metadata(&source)
                    .map(|m| m.permissions().mode() & 0o777)
                    .unwrap_or(0o644)
            };
            #[cfg(not(unix))]
            let new_mode = 0o644;

            staged.push(StagedMergeFile {
                rel_path,
                destination,
                new_bytes,
                new_mode,
                original,
            });
        }

        // Phase 2: Apply staged writes transactionally; on any failure, restore
        // all modified files and remove newly created files/directories.
        let mut applied_count = 0usize;
        let mut created_dirs: Vec<PathBuf> = Vec::new();
        let mut merge_err: Option<String> = None;

        'apply_loop: for entry in &staged {
            let rel = Path::new(&entry.rel_path);
            let mut ancestor = self.project_root.clone();
            if let Some(rel_parent) = rel.parent() {
                for comp in rel_parent.components() {
                    let std::path::Component::Normal(seg) = comp else {
                        merge_err = Some(format!(
                            "Invalid merge path component in {}",
                            entry.rel_path
                        ));
                        break 'apply_loop;
                    };
                    ancestor.push(seg);
                    match std::fs::symlink_metadata(&ancestor) {
                        Ok(meta) => {
                            if meta.file_type().is_symlink() || !meta.is_dir() {
                                merge_err = Some(format!(
                                    "Merge destination ancestor {} is not a safe directory",
                                    entry.rel_path
                                ));
                                break 'apply_loop;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            if let Err(create_err) = std::fs::create_dir(&ancestor) {
                                merge_err = Some(format!(
                                    "Failed to create merge dir {}: {}",
                                    ancestor.display(),
                                    create_err
                                ));
                                break 'apply_loop;
                            }
                            created_dirs.push(ancestor.clone());
                            match ancestor.canonicalize() {
                                Ok(canon_anc) if canon_anc.starts_with(&canonical_project_root) => {
                                }
                                Ok(_) => {
                                    merge_err = Some(format!(
                                        "Merge destination {} escapes project root",
                                        entry.rel_path
                                    ));
                                    break 'apply_loop;
                                }
                                Err(canon_err) => {
                                    merge_err = Some(format!(
                                        "Failed to canonicalize created destination dir {}: {}",
                                        entry.rel_path, canon_err
                                    ));
                                    break 'apply_loop;
                                }
                            }
                        }
                        Err(e) => {
                            merge_err = Some(format!(
                                "Failed to inspect merge destination ancestor {}: {}",
                                entry.rel_path, e
                            ));
                            break 'apply_loop;
                        }
                    }
                }
            }

            if let Err(e) =
                write_file_nofollow_atomic(&entry.destination, &entry.new_bytes, entry.new_mode)
            {
                merge_err = Some(format!(
                    "Failed to merge sandbox file {}: {}",
                    entry.rel_path, e
                ));
                break;
            }
            applied_count += 1;
        }

        if let Some(err_msg) = merge_err {
            warn!(
                "merge_sandbox failed after {} file(s); rolling back workspace: {}",
                applied_count, err_msg
            );
            let mut rollback_errors = Vec::new();
            for entry in staged.iter().take(applied_count).rev() {
                match &entry.original {
                    Some((orig_bytes, orig_mode)) => {
                        if let Err(rb_err) =
                            write_file_nofollow_atomic(&entry.destination, orig_bytes, *orig_mode)
                        {
                            rollback_errors.push(format!("{}: {}", entry.rel_path, rb_err));
                        }
                    }
                    None => {
                        if let Err(rb_err) = std::fs::remove_file(&entry.destination) {
                            if rb_err.kind() != std::io::ErrorKind::NotFound {
                                rollback_errors.push(format!("{}: {}", entry.rel_path, rb_err));
                            }
                        }
                    }
                }
            }
            for dir in created_dirs.into_iter().rev() {
                let _ = std::fs::remove_dir(&dir);
            }
            if rollback_errors.is_empty() {
                return Err(SelfwareError::Internal(err_msg));
            }
            return Err(SelfwareError::Internal(format!(
                "{} (rollback errors: {})",
                err_msg,
                rollback_errors.join("; ")
            )));
        }

        sandbox.cleanup()?;
        info!("Successfully merged sandbox changes");
        Ok(())
    }

    async fn record_improvement(
        &mut self,
        target: &ImprovementTarget,
        new_score: Option<f64>,
        baseline_score: f64,
        verified: bool,
        rolled_back: bool,
        status: crate::cognitive::self_edit::ProposalStatus,
    ) -> Result<()> {
        let effectiveness_score = new_score.map_or(0.0, |score| score - baseline_score);
        let before_metrics = match self.metrics.running_average(5) {
            Ok(avg) => {
                self.last_metrics_error = None;
                avg
            }
            Err(err) => {
                let err_msg = err.to_string();
                self.last_metrics_error = Some(err_msg.clone());
                return Err(SelfwareError::Internal(format!(
                    "Refusing to record improvement '{}' with unreadable or corrupt baseline metrics store: {}",
                    target.id, err_msg
                )));
            }
        };
        let record = ImprovementRecord {
            target_id: target.id.clone(),
            category: target.category.clone(),
            description: target.description.clone(),
            before_metrics,
            after_metrics: None,
            git_commits: Vec::new(),
            verified,
            rolled_back,
            effectiveness_score,
            completed_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            status,
        };
        // Update meta-learner weights based on the outcome so future cycles
        // can prioritise categories that historically succeed.
        if let Err(err) = self.meta_learner.try_update_weights(&record) {
            warn!("Failed to persist meta-learner weights: {}", err);
        }

        self.edit_orchestrator.record_result(record)?;
        Ok(())
    }

    #[cfg(test)]
    fn with_paths(project_root: PathBuf, state_path: PathBuf, history_path: PathBuf) -> Self {
        let meta_path = project_root.join(".selfware/test-meta-learner.json");
        let metrics_path = project_root.join(".selfware/test-metrics.jsonl");
        Self::with_all_paths(
            project_root,
            state_path,
            history_path,
            meta_path,
            metrics_path,
        )
    }

    #[cfg(test)]
    fn with_all_paths(
        project_root: PathBuf,
        state_path: PathBuf,
        history_path: PathBuf,
        meta_path: PathBuf,
        metrics_path: PathBuf,
    ) -> Self {
        let mut orch = Self {
            edit_orchestrator: SelfEditOrchestrator::with_history_path(
                project_root.clone(),
                history_path,
            ),
            meta_learner: MetaLearner::with_path(meta_path),
            metrics: MetricsStore::with_path(metrics_path),
            project_root,
            is_running: false,
            max_iterations: 100,
            total_iterations: 0,
            consecutive_failures: 0,
            max_consecutive_failures: 5,
            max_iterations_per_run: DEFAULT_MAX_ITERATIONS_PER_RUN,
            state_path,
            state_load_failed: false,
            state_load_error: None,
            last_metrics_error: None,
        };
        let _ = orch.reload_state();
        orch
    }
}

fn is_macos_system_root_symlink(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        (path == Path::new("/var")
            && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/var")))
            || (path == Path::new("/tmp")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/tmp")))
            || (path == Path::new("/etc")
                && std::fs::read_link(path).ok().as_deref() == Some(Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

fn check_rsi_state_parent_dir(path: &Path, create_missing: bool) -> std::io::Result<bool> {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(true);
    };
    let mut parent_exists = false;
    for (idx, anc) in parent.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            if idx == 0 && std::fs::metadata(anc).is_ok_and(|m| m.is_dir()) {
                parent_exists = true;
            }
            continue;
        }
        match std::fs::symlink_metadata(anc) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing symlink or non-directory RSI state ancestor {}",
                            anc.display()
                        ),
                    ));
                }
                if idx == 0 {
                    parent_exists = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        }
    }
    if parent_exists {
        return Ok(true);
    }
    if !create_missing {
        return Ok(false);
    }
    std::fs::create_dir_all(parent)?;
    for anc in parent.ancestors() {
        if anc.as_os_str().is_empty() {
            break;
        }
        if is_macos_system_root_symlink(anc) {
            continue;
        }
        let pm = std::fs::symlink_metadata(anc)?;
        if pm.file_type().is_symlink() || !pm.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing symlink or non-directory RSI state ancestor {}",
                    anc.display()
                ),
            ));
        }
    }
    Ok(true)
}

/// Scenario outcome parsed from benchmark reports.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioOutcome {
    pub name: String,
    pub score: f64,
    pub passed: bool,
}

/// Structured outcome of a full benchmark evaluation run.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkReport {
    pub average_score: f64,
    pub scenarios: std::collections::HashMap<String, ScenarioOutcome>,
}

impl BenchmarkReport {
    /// DarwinX non-regression invariant:
    /// Passed(baseline) ∩ Failed(candidate) = ∅
    ///
    /// Every scenario that passed in the baseline MUST also pass in the candidate,
    /// and the suite of scenario names must match.
    pub fn check_darwinx_non_regression(
        &self,
        candidate: &BenchmarkReport,
    ) -> std::result::Result<(), Vec<String>> {
        let baseline_names: std::collections::HashSet<&str> =
            self.scenarios.keys().map(|s| s.as_str()).collect();
        let candidate_names: std::collections::HashSet<&str> =
            candidate.scenarios.keys().map(|s| s.as_str()).collect();

        if baseline_names != candidate_names {
            let missing: Vec<String> = baseline_names
                .difference(&candidate_names)
                .map(|s| s.to_string())
                .collect();
            let unexpected: Vec<String> = candidate_names
                .difference(&baseline_names)
                .map(|s| s.to_string())
                .collect();
            let mut errors = Vec::new();
            if !missing.is_empty() {
                errors.push(format!("Missing scenarios in candidate: {:?}", missing));
            }
            if !unexpected.is_empty() {
                errors.push(format!(
                    "Unexpected scenarios in candidate: {:?}",
                    unexpected
                ));
            }
            return Err(errors);
        }

        let mut regressed = Vec::new();
        for (name, baseline_sc) in &self.scenarios {
            if baseline_sc.passed {
                if let Some(cand_sc) = candidate.scenarios.get(name) {
                    if !cand_sc.passed {
                        regressed.push(name.clone());
                    }
                } else {
                    regressed.push(name.clone());
                }
            }
        }
        if regressed.is_empty() {
            Ok(())
        } else {
            Err(regressed)
        }
    }
}

/// Parse TSV benchmark report into a structured `BenchmarkReport`.
pub fn parse_benchmark_report(tsv_content: &str) -> std::result::Result<BenchmarkReport, String> {
    let mut lines = tsv_content.lines().filter(|l| !l.trim().is_empty());
    let header = lines
        .next()
        .ok_or_else(|| "Benchmark TSV report is empty".to_string())?;
    let header_parts: Vec<&str> = header.split('|').map(|s| s.trim()).collect();
    const EXPECTED_COLUMNS: [&str; 12] = [
        "scenario",
        "type",
        "difficulty",
        "baseline_status",
        "post_status",
        "agent_status",
        "timed_out",
        "duration_secs",
        "score",
        "changed_files",
        "error_hits",
        "notes",
    ];

    if header_parts != EXPECTED_COLUMNS {
        return Err(format!(
            "Invalid TSV header: expected '{}', got '{}'",
            EXPECTED_COLUMNS.join("|"),
            header
        ));
    }

    let mut total_score = 0.0;
    let mut count = 0;
    let mut scenarios = std::collections::HashMap::new();

    for (i, line) in lines.enumerate() {
        let line_num = i + 2; // 1-based, accounting for header
        let parts: Vec<&str> = line.trim().split('|').collect();
        if parts.len() < 11 {
            return Err(format!(
                "Malformed TSV row {line_num}: expected at least 11 columns, got {}",
                parts.len()
            ));
        }
        let name = parts[0].trim().to_string();
        if name.is_empty() {
            return Err(format!("Empty scenario name on TSV row {line_num}"));
        }
        if scenarios.contains_key(&name) {
            return Err(format!(
                "Duplicate scenario '{}' on TSV row {line_num}",
                name
            ));
        }

        let score = parts[8]
            .trim()
            .parse::<f64>()
            .map_err(|e| format!("Invalid score '{}' on TSV row {line_num}: {e}", parts[8]))?;
        if !score.is_finite() || !(0.0..=100.0).contains(&score) {
            return Err(format!(
                "Out-of-range score {score} on TSV row {line_num} (must be 0..=100)"
            ));
        }

        let scenario_type = parts[1].trim();
        let post_status = parts[4].trim();
        let agent_status = parts[5].trim();
        let error_hits = parts[10].trim();
        let has_error = if let Ok(hits) = error_hits.parse::<u64>() {
            hits > 0
        } else {
            !error_hits.is_empty() && error_hits != "0"
        };

        let passed = match scenario_type {
            "coding" => post_status == "0" && score >= 70.0,
            "swarm" => agent_status == "0" && !has_error && score >= 70.0,
            unknown => {
                return Err(format!(
                    "Unknown scenario type '{unknown}' on TSV row {line_num} (expected 'coding' or 'swarm')"
                ));
            }
        };

        scenarios.insert(
            name.clone(),
            ScenarioOutcome {
                name,
                score,
                passed,
            },
        );
        total_score += score;
        count += 1;
    }

    if count == 0 {
        return Err("Benchmark report contains no scenarios".to_string());
    }

    let average_score = total_score / count as f64;

    Ok(BenchmarkReport {
        average_score,
        scenarios,
    })
}

/// Whether the mutation applied to the sandbox only rewrites comment or
/// documentation lines. Such a mutation cannot change benchmark behaviour, so
/// the paid e2e evaluation is skipped for it.
///
/// Heuristic (deliberately conservative): compare each edited file's content
/// in the project root vs the sandbox after dropping blank lines, lines that
/// consist ENTIRELY of a comment/doc marker (`//…`, `///…`, `//!…`, `/*…`,
/// `*…`, `--…`, plus `#…` only in file types where `#` is a comment — in Rust,
/// `#` starts an attribute and counts as code), AND inline trailing `//`
/// comments (string-literal aware, so `let u = "http://a/b";` keeps its code
/// content). Stripping the inline comment is what makes a TODO/FIXME marker
/// rewrite on a code-bearing line classify as trivial: the marker text lives
/// inside the trailing comment, so old and new compare equal once comment text
/// is removed.
///
/// A line mixing code and a changed comment still counts as code whenever the
/// CODE changed — only comment-text-only diffs compare equal. When in doubt we
/// evaluate: a false "trivial" would silently skip a real change, and the
/// stripper's corners (lifetimes, raw strings) are arranged to err towards
/// NOT stripping.
fn read_regular_file_nofollow(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing to read non-regular file: {}", path.display()),
        ));
    }
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut file = std::fs::File::open(path)?;
    let mut out = Vec::with_capacity(meta.len().min(16 * 1024 * 1024) as usize);
    file.read_to_end(&mut out)?;
    Ok(out)
}

fn write_file_nofollow_atomic(
    destination: &Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(destination) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to overwrite non-regular destination: {}",
                    destination.display()
                ),
            ));
        }
    }
    crate::session::checkpoint::write_bytes_atomically(destination, bytes, unix_mode)
}

fn is_io_not_found(err: &anyhow::Error) -> bool {
    err.downcast_ref::<std::io::Error>()
        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound)
}

fn try_mutation_is_trivial(
    project_root: &Path,
    sandbox_dir: &Path,
    edited_files: &[String],
) -> std::result::Result<bool, String> {
    if edited_files.is_empty() {
        return Ok(true);
    }
    for rel in edited_files {
        let old_res = crate::tools::file::read_to_string_capped(
            &project_root.join(rel),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        );
        let new_res = crate::tools::file::read_to_string_capped(
            &sandbox_dir.join(rel),
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        );

        let (old, new) = match (old_res, new_res) {
            (Ok(old), Ok(new)) => (old, new),
            (Err(e_old), Ok(new)) if is_io_not_found(&e_old) => (String::new(), new),
            (Ok(old), Err(e_new)) if is_io_not_found(&e_new) => (old, String::new()),
            (Err(e_old), Err(e_new)) => {
                return Err(format!(
                    "could not read '{rel}' in project ({e_old}) or sandbox ({e_new})"
                ));
            }
            (Err(e_old), Ok(_)) => {
                return Err(format!("could not read original '{rel}': {e_old}"));
            }
            (Ok(_), Err(e_new)) => {
                return Err(format!("could not read sandbox '{rel}': {e_new}"));
            }
        };

        let ext = Path::new(rel)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let strip_hash = matches!(
            ext,
            "toml" | "sh" | "bash" | "yaml" | "yml" | "py" | "md" | "cfg" | "ini" | "txt"
        );
        // In Rust, `*` can be a dereference operation (`*ptr = ...`) at the
        // start of a line — only strip leading asterisk in non-Rust files.
        let strip_asterisk = ext != "rs";
        if code_lines(&old, strip_hash, strip_asterisk)
            != code_lines(&new, strip_hash, strip_asterisk)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
fn mutation_is_trivial(project_root: &Path, sandbox_dir: &Path, edited_files: &[String]) -> bool {
    try_mutation_is_trivial(project_root, sandbox_dir, edited_files).unwrap_or(false)
}

/// The content lines of `content` with blank lines and whole-line comments
/// removed, then an inline `//` comment stripped from every remaining line —
/// see [`try_mutation_is_trivial`] for the exact stripping rules.
fn code_lines(content: &str, strip_hash: bool, strip_asterisk: bool) -> Vec<&str> {
    // Delegates to the shared predicate (plus the shared inline stripper) so
    // this gate and the target scanner in `self_edit::scan_code_quality`
    // cannot drift apart on what counts as code.
    content
        .lines()
        .map(crate::cognitive::self_edit::strip_inline_comment)
        .map(str::trim)
        .filter(|line| {
            !crate::cognitive::self_edit::line_is_non_code(line, strip_hash, strip_asterisk)
        })
        .collect()
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/rsi_orchestrator/rsi_orchestrator_test.rs"]
mod tests;

#[cfg(test)]
mod state_latch_tests {
    use super::*;

    #[tokio::test]
    async fn corrupt_or_symlink_rsi_state_latches_breaker_open_and_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let project_root = dir.path().to_path_buf();
        let selfware_dir = project_root.join(".selfware");
        std::fs::create_dir_all(&selfware_dir).unwrap();
        let state_path = selfware_dir.join("rsi_state.json");

        // 1. Corrupt JSON state file must NOT disarm the breaker or get overwritten.
        std::fs::write(&state_path, "{corrupt-rsi-state").unwrap();
        let mut orch = RSIOrchestrator::new(project_root.clone());
        assert!(orch.state_load_failed());
        assert!(orch.is_circuit_breaker_open());
        assert!(orch.consecutive_failures >= orch.max_consecutive_failures);
        assert!(orch.load_state().is_err());
        assert!(orch.save_state().is_err());
        assert!(orch.run_loop().await.is_err());
        assert_eq!(
            std::fs::read_to_string(&state_path).unwrap(),
            "{corrupt-rsi-state",
            "corrupt rsi_state.json must not be overwritten"
        );

        // Removing the corrupt file and calling reload_state clears the latch (NotFound).
        std::fs::remove_file(&state_path).unwrap();
        orch.reload_state().unwrap();
        assert!(!orch.state_load_failed());
        orch.consecutive_failures = 0;
        orch.save_state().unwrap();
        assert!(state_path.is_file());

        // 2. Dangling symlink at `rsi_state.json` must latch failure, not start clean.
        #[cfg(unix)]
        {
            std::fs::remove_file(&state_path).unwrap();
            std::os::unix::fs::symlink(dir.path().join("missing-target.json"), &state_path)
                .unwrap();
            let mut linked = RSIOrchestrator::new(project_root.clone());
            assert!(linked.state_load_failed());
            assert!(linked.is_circuit_breaker_open());
            assert!(linked.save_state().is_err());
            assert!(linked.run_loop().await.is_err());
        }
    }

    #[tokio::test]
    async fn latched_history_meta_learner_or_corrupt_metrics_aborts_rsi_cycle_and_loop() {
        {
            let _lock = crate::safety::killswitch::KILLSWITCH_TEST_LOCK.lock();
            crate::safety::killswitch::reset_in_process();
        }

        let dir = tempfile::tempdir().unwrap();
        let project_root = dir.path().join("project");
        let selfware_dir = project_root.join(".selfware");
        std::fs::create_dir_all(project_root.join("src")).unwrap();
        std::fs::create_dir_all(&selfware_dir).unwrap();
        std::fs::write(
            project_root.join("src/lib.rs"),
            "pub fn f() -> usize {\n    42 // TODO: candidate\n}\n",
        )
        .unwrap();

        let state_path = selfware_dir.join("rsi_state.json");
        let clean_history = selfware_dir.join("clean_history.json");
        let clean_meta = selfware_dir.join("clean_meta.json");
        let clean_metrics = selfware_dir.join("clean_metrics.jsonl");

        // 1. Corrupt improvement history aborts execute_improvement_cycle and run_loop immediately.
        let corrupt_history = selfware_dir.join("corrupt_history.json");
        std::fs::write(&corrupt_history, "{corrupt-history").unwrap();
        let mut bad_hist_orch = RSIOrchestrator::with_all_paths(
            project_root.clone(),
            state_path.clone(),
            corrupt_history.clone(),
            clean_meta.clone(),
            clean_metrics.clone(),
        );
        assert!(bad_hist_orch.edit_orchestrator.history_load_failed());
        assert!(bad_hist_orch.is_circuit_breaker_open());
        assert!(bad_hist_orch.execute_improvement_cycle().await.is_err());
        assert!(bad_hist_orch.run_loop().await.is_err());
        assert_eq!(
            std::fs::read_to_string(&corrupt_history).unwrap(),
            "{corrupt-history"
        );

        // 2. Corrupt meta_learner.json aborts execute_improvement_cycle and run_loop without 0.7 priors.
        let corrupt_meta = selfware_dir.join("corrupt_meta.json");
        std::fs::write(&corrupt_meta, "{corrupt-meta").unwrap();
        let mut bad_meta_orch = RSIOrchestrator::with_all_paths(
            project_root.clone(),
            state_path.clone(),
            clean_history.clone(),
            corrupt_meta.clone(),
            clean_metrics.clone(),
        );
        assert!(bad_meta_orch.meta_learner.state_load_failed());
        assert!(bad_meta_orch.is_circuit_breaker_open());
        assert!(bad_meta_orch.execute_improvement_cycle().await.is_err());
        assert!(bad_meta_orch.run_loop().await.is_err());
        assert_eq!(
            std::fs::read_to_string(&corrupt_meta).unwrap(),
            "{corrupt-meta"
        );

        // 3. Corrupt project `.selfware/metrics.jsonl` propagates Err out of execute_improvement_cycle.
        let project_metrics = selfware_dir.join("metrics.jsonl");
        std::fs::write(&project_metrics, "{corrupt-project-metrics\n").unwrap();
        let mut bad_metrics_orch = RSIOrchestrator::with_all_paths(
            project_root,
            state_path,
            clean_history,
            clean_meta,
            clean_metrics,
        );
        assert!(bad_metrics_orch.execute_improvement_cycle().await.is_err());
    }

    #[tokio::test]
    async fn record_improvement_fails_closed_on_corrupt_or_symlinked_metrics_and_preserves_clean_none(
    ) {
        use crate::cognitive::metrics::{PerformanceSnapshot, TerminalOutcome, TerminalRunStats};
        use crate::cognitive::self_edit::ProposalStatus;

        let dir = tempfile::tempdir().unwrap();
        let project_root = dir.path().join("project");
        let selfware_dir = project_root.join(".selfware");
        std::fs::create_dir_all(&selfware_dir).unwrap();

        let state_path = selfware_dir.join("rsi_state.json");
        let history_path = selfware_dir.join("history.json");
        let meta_path = selfware_dir.join("meta.json");
        let metrics_path = selfware_dir.join("metrics.jsonl");

        let mut orch = RSIOrchestrator::with_all_paths(
            project_root,
            state_path,
            history_path,
            meta_path,
            metrics_path.clone(),
        );
        let target = ImprovementTarget::new(
            ImprovementCategory::CodeQuality,
            "Address TODO at src/lib.rs:1: // TODO: test",
            "rationale",
            ImprovementSource::TechDebt,
        )
        .with_file("src/lib.rs");

        // 1. Genuinely missing metrics file -> Ok(None) -> records before_metrics: None cleanly.
        orch.record_improvement(
            &target,
            Some(95.0),
            90.0,
            true,
            false,
            ProposalStatus::EvaluatedSuccess,
        )
        .await
        .unwrap();
        assert!(orch.last_metrics_error().is_none());
        assert_eq!(orch.edit_orchestrator.history().len(), 1);
        assert!(orch.edit_orchestrator.history()[0].before_metrics.is_none());

        // 2. Valid snapshot in metrics file -> records before_metrics: Some(...).
        let snap = PerformanceSnapshot::from_terminal_run(&TerminalRunStats {
            outcome: TerminalOutcome::Completed,
            failure_mode: None,
            loop_turns: 4,
            tool_calls: 6,
            errors_total: 0,
            errors_recovered: 0,
            first_verification_passed: Some(true),
            final_verification_passed: Some(true),
            llm_total_tokens: 1200,
            clean_success: true,
        });
        orch.metrics.record(&snap).unwrap();
        orch.record_improvement(
            &target,
            Some(96.0),
            90.0,
            true,
            false,
            ProposalStatus::EvaluatedSuccess,
        )
        .await
        .unwrap();
        assert!(orch.last_metrics_error().is_none());
        assert_eq!(orch.edit_orchestrator.history().len(), 2);
        assert!(orch.edit_orchestrator.history()[1].before_metrics.is_some());

        // 3. Corrupt/legacy metrics file -> record_improvement fails closed (Err) without persisting fake None.
        std::fs::write(&metrics_path, "{corrupt-metrics-line\n").unwrap();
        let err = orch
            .record_improvement(
                &target,
                Some(97.0),
                90.0,
                true,
                false,
                ProposalStatus::EvaluatedSuccess,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("baseline metrics store"));
        assert!(orch.last_metrics_error().is_some());
        assert_eq!(
            orch.edit_orchestrator.history().len(),
            2,
            "corrupt baseline metrics must not persist a misleading record with before_metrics: None"
        );

        // 4. Symlinked metrics file also fails closed without appending to history.
        #[cfg(unix)]
        {
            std::fs::remove_file(&metrics_path).unwrap();
            let target_file = dir.path().join("outside_metrics.jsonl");
            std::fs::write(&target_file, "").unwrap();
            std::os::unix::fs::symlink(&target_file, &metrics_path).unwrap();
            assert!(orch
                .record_improvement(
                    &target,
                    None,
                    0.0,
                    false,
                    true,
                    ProposalStatus::VerificationFailed,
                )
                .await
                .is_err());
            assert!(orch.last_metrics_error().is_some());
            assert_eq!(orch.edit_orchestrator.history().len(), 2);
        }
    }
}
