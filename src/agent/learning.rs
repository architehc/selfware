use tracing::{info, warn};

use super::*;

/// The text that accompanies a recorded task outcome, typed by what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutcomeDetail<'a> {
    /// A status line — a completion verdict (`[green] [REAL_EDIT]`,
    /// `no file changes [NO_CHANGES]`) or an external stop ("Task
    /// interrupted by user"). Logged with the outcome; never an error.
    Status(&'a str),
    /// A real failure of the run: logged AND taught to the error learner.
    Failure(&'a str),
}

impl<'a> OutcomeDetail<'a> {
    pub(super) fn text(&self) -> &'a str {
        match *self {
            OutcomeDetail::Status(text) | OutcomeDetail::Failure(text) => text,
        }
    }
}

/// The platform data dir + `selfware`: where `improvement_engine.json`,
/// `metrics/snapshots.jsonl` and the episodic memory live.
///
/// Unit-test builds use a per-process temp dir instead. Every terminal
/// outcome now saves the learning state, so a test run would otherwise load
/// and overwrite the developer's real learning files with mock-task results.
pub(super) fn default_learning_data_dir() -> std::path::PathBuf {
    #[cfg(test)]
    {
        static NEXT_TEST_LEARNING_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let seq = NEXT_TEST_LEARNING_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "selfware-test-learning-{}-{}",
            std::process::id(),
            seq
        ))
    }
    #[cfg(not(test))]
    {
        dirs::data_local_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("selfware")
    }
}

/// Compute the partitioned learning directory `<base_dir>/partitions/<ws_16>/<role>/<model>/<trust>`
/// for `(workspace_digest, role, model_id, trust_scope)` isolation (`P1.5`).
pub fn partition_learning_dir(
    base_dir: &std::path::Path,
    partition: &crate::memory::MemoryPartitionMetadata,
) -> std::path::PathBuf {
    base_dir.join(partition.partition_rel_dir())
}

/// Load persisted `improvement_engine.json` scoped to `partition` (`P1.5`).
///
/// Cross-model sharing defaults to `false`: records from foreign workspaces,
/// roles, models, or untrusted taint levels are isolated and never surfaced.
pub fn load_persisted_improvement_engine_for_partition(
    base_dir: &std::path::Path,
    partition: &crate::memory::MemoryPartitionMetadata,
    explicit_cross_model_share: bool,
) -> SelfImprovementEngine {
    let part_dir = partition_learning_dir(base_dir, partition);
    let engine = load_persisted_improvement_engine(&part_dir);
    engine.isolate_in_place_for_partition(partition, explicit_cross_model_share);
    engine
}

/// Load persisted `improvement_engine.json` from `data_dir`, validating every
/// ancestor with `symlink_metadata` instead of `try_exists` so a symlinked
/// ancestor (such as `$HOME` or `data_local_dir()`) or dangling leaf symlink
/// logs a warning and starts fresh rather than silently following the symlink.
pub(super) fn load_persisted_improvement_engine(
    data_dir: &std::path::Path,
) -> SelfImprovementEngine {
    let improvement_engine_path = data_dir.join("improvement_engine.json");
    match SelfImprovementEngine::load_optional(&improvement_engine_path) {
        Ok(Some(engine)) => {
            info!("Loaded persisted self-improvement engine state");
            engine
        }
        Ok(None) => SelfImprovementEngine::new(),
        Err(e) => {
            warn!(
                "Failed to load improvement engine state: {}, starting fresh",
                e
            );
            SelfImprovementEngine::new()
        }
    }
}

impl Agent {
    pub(super) fn infer_task_type(task: &str) -> &'static str {
        let task_lower = task.to_lowercase();
        if task_lower.contains("review") {
            "code_review"
        } else if task_lower.contains("test") {
            "testing"
        } else if task_lower.contains("refactor") {
            "refactor"
        } else if task_lower.contains("fix") || task_lower.contains("bug") {
            "bug_fix"
        } else if task_lower.contains("document") || task_lower.contains("readme") {
            "documentation"
        } else if [
            "implement",
            "create",
            "add ",
            "edit",
            "modify",
            "update",
            "make ",
            "write ",
        ]
        .iter()
        .any(|k| task_lower.contains(k))
        {
            // Previously fell into "general", coarsening prompt-stats for the most
            // common (code-writing) task class (LEARN-TYPE-GENERAL).
            "implementation"
        } else {
            "general"
        }
    }

    pub(super) fn classify_error_type(error: &str) -> &'static str {
        let lower = error.to_lowercase();
        if lower.contains("timeout") || lower.contains("timed out") {
            "timeout"
        } else if lower.contains("permission") || lower.contains("denied") {
            "permission"
        } else if lower.contains("safety") || lower.contains("blocked") {
            "safety"
        } else if lower.contains("json") || lower.contains("parse") || lower.contains("invalid") {
            "parsing"
        } else if lower.contains("network") || lower.contains("connection") {
            "network"
        } else {
            "execution"
        }
    }

    pub(super) fn outcome_quality(outcome: Outcome) -> f32 {
        match outcome {
            Outcome::Success => 1.0,
            Outcome::Partial => 0.65,
            Outcome::Failure => 0.0,
            Outcome::Abandoned => 0.2,
        }
    }

    pub(super) fn learning_context(&self) -> &str {
        if self.current_task_context.is_empty() {
            "general"
        } else {
            &self.current_task_context
        }
    }

    /// The task context with the injected "requires these tools" appendix
    /// stripped, for MUTATION CLASSIFICATION only. `task_learning_context`
    /// appends lines like `` - `file_edit` `` when a task declares required
    /// tools; the "edit" substring in that appendix would otherwise flip an
    /// otherwise read-only task to mutation-required, mis-gating read-only
    /// reviews/analyses into the edit-completion path (churn).
    pub(super) fn task_context_for_classification(&self) -> &str {
        let ctx = self.learning_context();
        match ctx.find("\n\nThis task explicitly requires these tools") {
            Some(i) => ctx[..i].trim_end(),
            None => ctx,
        }
    }

    /// Infer the agent's canonical workspace role (`coder`, `reviewer`, `verifier`, `router`)
    /// from an explicit override or active task classification (`P1.5`).
    pub fn infer_memory_role(&self) -> String {
        if let Some(role) = self.memory.role_override() {
            return crate::memory::normalize_agent_role(role);
        }
        let raw_ctx = self.task_context_for_classification();
        if raw_ctx == "general" && self.current_task_context.is_empty() {
            return "coder".to_string();
        }
        let lower = raw_ctx.to_ascii_lowercase();
        if lower.contains("route ")
            || lower.contains("router")
            || lower.contains("triage ")
            || lower.contains("dispatch ")
        {
            return "router".to_string();
        }
        match Self::infer_task_type(raw_ctx) {
            "code_review" => "reviewer".to_string(),
            "testing" => "verifier".to_string(),
            _ => "coder".to_string(),
        }
    }

    /// Explicitly set this agent's workspace role (`coder`, `reviewer`, `verifier`, `router`)
    /// and re-isolate in-memory learning/checkpoint state (`P1.5`).
    pub fn set_memory_role(&mut self, role: &str) {
        self.memory
            .set_role_override(Some(crate::memory::normalize_agent_role(role)));
        self.isolate_session_memory_for_active_partition();
    }

    /// Enable or disable cross-model memory sharing (default `false`, `P1.5`).
    pub fn set_explicit_cross_model_share(&mut self, allow: bool) {
        self.memory.set_explicit_cross_model_share(allow);
        self.self_improvement.set_explicit_cross_model_share(allow);
    }

    /// Inspect whether cross-model memory sharing is enabled (`false` by default, `P1.5`).
    pub fn explicit_cross_model_share(&self) -> bool {
        self.memory.explicit_cross_model_share()
    }

    /// Build structured `(workspace_digest, role, model_id, trust_scope)` partition
    /// metadata for this agent's active workspace, role, model, and taint state (`P1.5`).
    pub fn memory_partition_metadata(&self) -> crate::memory::MemoryPartitionMetadata {
        let ws_path = self.tools.workspace_root().path();
        let taint = self.effective_session_taint();
        let tainted =
            taint.untrusted_external_ingested || taint.personal_outside_workspace_ingested;
        let trust_scope = crate::memory::TrustScope::for_workspace(&ws_path, tainted);
        let role = self.infer_memory_role();
        crate::memory::MemoryPartitionMetadata::new(
            &ws_path,
            &role,
            &self.config.model,
            trust_scope,
        )
        .with_cross_model_shared(self.explicit_cross_model_share())
    }

    fn base_learning_root_dir(&self) -> std::path::PathBuf {
        self.learning_data_dir
            .clone()
            .unwrap_or_else(|| self.default_learning_root.clone())
    }

    fn partitioned_learning_data_dir(&self) -> std::path::PathBuf {
        let base = self.base_learning_root_dir();
        let part = self.memory_partition_metadata();
        partition_learning_dir(&base, &part)
    }

    /// Enforce `(workspace_digest, role, model_id, trust_scope)` isolation across
    /// `self.self_improvement`, `self.cognitive_state.episodic_memory`, `self.memory`,
    /// `self.current_checkpoint`, and `self.messages` (`P1.5`).
    pub fn isolate_session_memory_for_active_partition(&mut self) {
        let viewer = self.memory_partition_metadata();
        let allow_cross = self.explicit_cross_model_share();
        let part_dir = self.partitioned_learning_data_dir();

        // 1. Load or filter `self.self_improvement` for `viewer`.
        let base_root = self.base_learning_root_dir();
        let part_engine_path = part_dir.join("improvement_engine.json");
        if part_engine_path.exists() {
            self.self_improvement =
                load_persisted_improvement_engine_for_partition(&base_root, &viewer, allow_cross);
        } else {
            self.self_improvement
                .isolate_in_place_for_partition(&viewer, allow_cross);
        }

        // 2. Load partition-scoped episodic memory (never replaying unpartitioned
        //    or foreign-model global episodic memory).
        let part_episodic_path = part_dir.join("global_episodic_memory.json");
        let mut loaded_partition_episodic = false;
        if crate::cognitive::self_improvement::check_engine_parent_dir(&part_dir).unwrap_or(false) {
            if let Ok(content) = crate::session::checkpoint::read_regular_checkpoint_file(
                &part_episodic_path,
                "partitioned episodic memory",
            ) {
                if let Ok(ep) = serde_json::from_str::<crate::cognitive::EpisodicMemory>(&content) {
                    self.cognitive_state.episodic_memory = ep;
                    loaded_partition_episodic = true;
                }
            }
        }
        if !loaded_partition_episodic {
            // Clear any unpartitioned root `global_episodic_memory.json` that
            // `Agent::new` may have loaded before the partition was bound.
            self.cognitive_state.episodic_memory = crate::cognitive::EpisodicMemory::new();
        }

        // 3. Isolate `self.memory`.
        self.memory.isolate_for_viewer(&viewer, false);

        // 4. Inspect and isolate `self.current_checkpoint` (e.g. if a foreign model's
        //    checkpoint was loaded into this agent without `explicit_cross_model_share`).
        if let Some(mut cp) = self.current_checkpoint.take() {
            let is_brand_new_unowned = cp.partition.is_none()
                && (cp.run_model.is_none()
                    || cp
                        .run_model
                        .as_deref()
                        .is_some_and(|m| crate::memory::normalize_model_id(m) == viewer.model_id));
            if is_brand_new_unowned {
                cp.set_partition(viewer.clone());
                for neg in &cp.rejected_attempts {
                    self.self_improvement.record_negative_evidence(neg.clone());
                }
                for seq in &cp.recovery_sequences {
                    self.self_improvement.record_recovery_sequence(seq.clone());
                }
                self.current_checkpoint = Some(cp);
            } else {
                let owner = cp.effective_partition();
                if owner.model_id == viewer.model_id
                    && owner.workspace_digest == viewer.workspace_digest
                    && owner.role == viewer.role
                    && owner.trust_scope.can_flow_into(viewer.trust_scope)
                {
                    cp.set_partition(viewer.clone());
                    for neg in &cp.rejected_attempts {
                        self.self_improvement.record_negative_evidence(neg.clone());
                    }
                    for seq in &cp.recovery_sequences {
                        self.self_improvement.record_recovery_sequence(seq.clone());
                    }
                    self.current_checkpoint = Some(cp);
                } else {
                    // Foreign partition (e.g. Omni resuming SLQ's checkpoint):
                    // strip foreign `NegativeEvidence`, rejected tool calls, and
                    // failed tool turns, while preserving a clean system prompt
                    // built for THIS model (`viewer`).
                    let preserved_sys = self
                        .messages
                        .iter()
                        .find(|m| m.role == "system")
                        .filter(|_| owner.model_id != viewer.model_id)
                        .cloned();
                    let isolated = cp.isolate_for_viewer(&viewer, allow_cross);
                    let mut new_msgs = Vec::with_capacity(isolated.messages.len() + 1);
                    if let Some(sys) = preserved_sys {
                        new_msgs.push(sys);
                    }
                    for m in &isolated.messages {
                        if m.role == "system" && !new_msgs.is_empty() {
                            continue;
                        }
                        new_msgs.push(m.clone());
                    }
                    self.messages = new_msgs;
                    self.memory.clear();
                    for entry in &isolated.memory_entries {
                        self.memory.add_raw_entry(
                            entry.timestamp.clone(),
                            entry.role.clone(),
                            entry.content.clone(),
                            entry.token_estimate,
                        );
                    }
                    self.memory.set_partition(viewer);
                    self.current_checkpoint = Some(isolated);
                }
            }
        }
    }

    pub(super) fn start_learning_session(&mut self, session_id: &str, task_context: &str) {
        self.current_task_context = task_context.to_string();
        // Task-aware policy: classify read-only ONCE at task start so every
        // guard/gate consults the same stored decision.
        self.classify_task_policy();
        self.isolate_session_memory_for_active_partition();
        self.self_improvement.start_session(session_id);
        self.publish_phi_activity(crate::phi::activity::ActivityPhase::Running);
    }

    /// Record the task's outcome in telemetry and the learning engine.
    ///
    /// `detail` says what the accompanying text IS: only
    /// [`OutcomeDetail::Failure`] reaches the error learner. Every site used
    /// to pass its text as `error: Option<&str>`, and any `Some` was recorded
    /// as an unrecovered `task_execution` error — including the completion
    /// status `[green] [REAL_EDIT]` / `no file changes [NO_CHANGES]` of every
    /// successful run (8 of 14 persisted error records in the val083 audit).
    pub(super) fn record_task_outcome(
        &mut self,
        task_prompt: &str,
        outcome: Outcome,
        detail: OutcomeDetail<'_>,
    ) {
        self.sync_api_usage();
        // A task edited mid-run is recorded under the description it ran to
        // completion with, not the one it started with.
        let edited = self.edited_task_description();
        let task_prompt = edited
            .as_ref()
            .map_or(task_prompt, |e| e.description.as_str());
        self.log_task_outcome_event(task_prompt, outcome, Some(detail.text()));
        self.publish_phi_activity(match outcome {
            Outcome::Success => crate::phi::activity::ActivityPhase::Completed,
            Outcome::Partial => crate::phi::activity::ActivityPhase::Partial,
            Outcome::Failure => crate::phi::activity::ActivityPhase::Failed,
            Outcome::Abandoned => crate::phi::activity::ActivityPhase::Abandoned,
        });

        let task_type = Self::infer_task_type(task_prompt);
        self.self_improvement.record_prompt(
            task_prompt,
            task_type,
            outcome,
            Self::outcome_quality(outcome),
            // Same counter as `SessionResult.usage.total` (synced above).
            self.cumulative_token_usage.total,
        );
        // "Completed" for the usage analyzer: strictly a clean ✅ completion
        // (`FailureMode::is_clean_success`). `Partial` covers both budget/wall
        // stops (`OutcomeDetail::Failure`) and caveated completions whose
        // banner withheld ✅ (`OutcomeDetail::Status`, kept out of `record_error`).
        let clean_completed = self.is_clean_completed_task_outcome(
            outcome,
            Some(detail.text()),
            matches!(detail, OutcomeDetail::Status(_)),
        );
        self.self_improvement.record_task(clean_completed);

        if let OutcomeDetail::Failure(err) = detail {
            self.self_improvement.record_error(
                err,
                Self::classify_error_type(err),
                self.learning_context(),
                crate::cognitive::self_improvement::TASK_EXECUTION_ACTION,
                None,
            );
        }

        self.self_improvement.end_session(None);
    }

    /// True iff a task outcome earned a clean ✅ completion (`FailureMode::is_clean_success`),
    /// excluding failure details, cancelled/abandoned tasks, and caveated `Partial + Status`
    /// natural completions (e.g. verification/audit not performed or unverified citations).
    pub(super) fn is_clean_completed_task_outcome(
        &self,
        outcome: Outcome,
        detail_text: Option<&str>,
        is_status_detail: bool,
    ) -> bool {
        if !outcome.is_positive() || !is_status_detail {
            return false;
        }
        if let Some(fm) = self.last_run_failure_mode.as_ref() {
            return fm.is_clean_success();
        }
        let has_caveat_text = detail_text.is_some_and(|s| {
            let trimmed = s.trim();
            trimmed.starts_with("[not clean]")
                || trimmed
                    .strip_prefix("no file changes [NO_CHANGES]")
                    .is_some_and(|rest| !rest.trim().is_empty())
        });
        !has_caveat_text
    }

    /// Where the persisted learning state lives:
    /// - when `self.learning_data_dir` is explicitly overridden (e.g. unit tests
    ///   inspecting `<override>/improvement_engine.json`), that exact override dir;
    /// - otherwise the `(workspace_digest, role, model_id, trust_scope)` partitioned
    ///   subdirectory under [`default_learning_data_dir`] (`P1.5`), so two models,
    ///   roles, or workspaces never share a single global learning store by default.
    pub(super) fn learning_data_dir(&self) -> std::path::PathBuf {
        match self.learning_data_dir {
            Some(ref custom_dir) => custom_dir.clone(),
            None => self.partitioned_learning_data_dir(),
        }
    }

    /// Measured facts about the run that just ended, from the counters the
    /// terminal result reports: `loop_turns` is `SessionResult.num_turns`
    /// (`turns_run`), `llm_total_tokens` is `SessionResult.usage.total`
    /// (the API-usage accumulator, after draining pending usage).
    #[cfg(feature = "self-improvement")]
    pub(super) fn terminal_run_stats(
        &mut self,
        result: &Result<()>,
    ) -> crate::cognitive::metrics::TerminalRunStats {
        self.sync_api_usage();
        let verdict = self.last_run_failure_mode.clone();
        let outcome = classify_terminal_outcome(result, self.is_cancelled(), verdict.as_ref());
        let failure_mode = match (&verdict, result) {
            (Some(fm), _) => Some(fm.kind.tag().to_string()),
            // Stopped from outside before any verdict: nothing to classify.
            (None, _) if outcome == crate::cognitive::metrics::TerminalOutcome::Interrupted => None,
            // An error that bypassed the loop's classification (planning
            // failure, a fatal loop error). Not re-classified here: for a
            // reason it does not recognise `FailureMode::classify` falls back
            // to the iteration-cap counters, which named a 401 at planning
            // `MAX_ITERATIONS`. `UNKNOWN` is the honest tag.
            (None, Err(_)) => Some(super::failure_mode::FailureKind::Unknown.tag().to_string()),
            (None, Ok(())) => None,
        };
        let (tool_calls, errors_total, errors_recovered, first_verification_passed) = self
            .current_checkpoint
            .as_ref()
            .map(|cp| {
                let first_verification = cp
                    .tool_calls
                    .iter()
                    .find(|tc| {
                        super::tool_dispatch::tool_call_is_verification(
                            &tc.tool_name,
                            &tc.arguments,
                        )
                    })
                    .map(|tc| tc.success);
                (
                    cp.tool_calls.len(),
                    cp.errors.len(),
                    cp.errors.iter().filter(|e| e.recovered).count(),
                    first_verification,
                )
            })
            .unwrap_or((0, 0, 0, None));
        // The gate's own report is also verification evidence: when it ran
        // but no verification-shaped tool call did, the first check the run
        // saw is unknown, yet the final verdict still exists.
        // A check still failing with pre-existing errors is not a passed
        // final verification, whatever it says about the change.
        let preexisting = !self.preexisting_failure_notes().is_empty();
        let final_verification_passed = self
            .credited_verification_summary()
            .map(|(passed, _)| passed && !preexisting);
        crate::cognitive::metrics::TerminalRunStats {
            outcome,
            failure_mode,
            // `num_turns` (one per step_started, whole task), not the
            // per-segment iteration counter it used to read.
            loop_turns: self.loop_control.turns_run(),
            tool_calls,
            errors_total,
            errors_recovered,
            first_verification_passed,
            final_verification_passed,
            llm_total_tokens: self.cumulative_token_usage.total as u64,
            // The banner's own ✅ decision: an unverified edit is completed
            // but not clean.
            clean_success: verdict
                .as_ref()
                .is_some_and(|fm| result.is_ok() && fm.is_clean_success()),
        }
    }

    /// Write the run's terminal outcome to the learning stores, once per run:
    /// one performance snapshot (with the real outcome and failure-mode tag)
    /// and the improvement-engine state. Called on EVERY exit of the
    /// execution loop; before this, only `complete_checkpoint` wrote either,
    /// so failed, timed-out and interrupted runs vanished from the statistics
    /// (val083: 8 of 13 runs had a snapshot, all 100% success).
    #[cfg_attr(not(feature = "self-improvement"), allow(unused_variables))]
    pub(super) fn record_terminal_telemetry(&mut self, result: &Result<()>) {
        if self.terminal_telemetry_recorded {
            return;
        }
        self.terminal_telemetry_recorded = true;
        let data_dir = self.learning_data_dir();
        if let Some(ref cp) = self.current_checkpoint {
            for neg in &cp.rejected_attempts {
                self.self_improvement.record_negative_evidence(neg.clone());
            }
            for seq in &cp.recovery_sequences {
                self.self_improvement.record_recovery_sequence(seq.clone());
            }
        }

        #[cfg(feature = "self-improvement")]
        {
            let stats = self.terminal_run_stats(result);
            let snapshot =
                crate::cognitive::metrics::PerformanceSnapshot::from_terminal_run(&stats);
            let store = crate::cognitive::metrics::MetricsStore::with_path(
                data_dir.join("metrics").join("snapshots.jsonl"),
            );
            match store.record(&snapshot) {
                Ok(()) => info!(
                    "Recorded performance snapshot ({:?}, {} turns, {} LLM tokens)",
                    stats.outcome, stats.loop_turns, stats.llm_total_tokens
                ),
                Err(e) => tracing::warn!("Failed to record performance metrics: {}", e),
            }
        }

        let engine_path = data_dir.join("improvement_engine.json");
        match self.self_improvement.save(&engine_path) {
            Ok(()) => info!("Saved self-improvement engine state"),
            Err(e) => tracing::warn!("Failed to save improvement engine state: {}", e),
        }
        let partitioned_dir = self.partitioned_learning_data_dir();
        if partitioned_dir != data_dir {
            let partitioned_engine_path = partitioned_dir.join("improvement_engine.json");
            if let Err(e) = self.self_improvement.save(&partitioned_engine_path) {
                tracing::warn!(
                    "Failed to save partition-isolated improvement engine state: {}",
                    e
                );
            }
        }
    }

    pub(super) fn build_learning_hint(&self, task_prompt: &str) -> Option<String> {
        if task_prompt.trim().is_empty() {
            return None;
        }

        let mut hints: Vec<String> = Vec::new();

        let preferred_tools: Vec<String> = self
            .self_improvement
            .best_tools_for(task_prompt)
            .into_iter()
            .filter(|(_, score)| *score >= 0.6)
            .take(3)
            .map(|(tool, score)| format!("{} ({:.0}% confidence)", tool, score * 100.0))
            .collect();
        if !preferred_tools.is_empty() {
            hints.push(format!(
                "Prefer previously effective tools: {}.",
                preferred_tools.join(", ")
            ));
        }

        let warnings = self
            .self_improvement
            .check_for_errors("task_execution", task_prompt);
        if let Some(warning) = warnings.into_iter().next().filter(|w| w.likelihood >= 0.6) {
            hints.push(format!(
                "Avoid recurring {} pattern (likelihood {:.0}%).",
                warning.error_type,
                warning.likelihood * 100.0
            ));
            if !warning.prevention.is_empty() {
                hints.push(format!(
                    "Prevention guidance: {}.",
                    warning
                        .prevention
                        .into_iter()
                        .take(2)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
        }

        if let Some(recovery_guidance) = self.self_improvement.format_recovery_guidance_for_prompt()
        {
            hints.push(recovery_guidance);
        }

        if hints.is_empty() {
            None
        } else {
            Some(format!(
                "Self-improvement guidance from prior outcomes:\n- {}",
                hints.join("\n- ")
            ))
        }
    }

    /// Reflect on a completed step: record lessons, update learner, inject hints
    pub(super) async fn reflect_on_step(&mut self, step: usize) {
        self.cognitive_state.set_phase(CyclePhase::Reflect);

        // 1. Check for verification failures in the last step and record lessons
        if let Some(ref checkpoint) = self.current_checkpoint {
            let step_errors: Vec<_> = checkpoint
                .errors
                .iter()
                .filter(|e| e.step == step)
                .collect();
            for error in &step_errors {
                if error.recovered {
                    self.cognitive_state.episodic_memory.what_worked(
                        "error_recovery",
                        &format!("Step {}: recovered from: {}", step, error.error),
                    );
                    // Record recovery strategy in improvement engine
                    self.self_improvement.record_error(
                        &error.error,
                        "step_error",
                        self.learning_context(),
                        &format!("step_{}", step),
                        Some("automatic_recovery".to_string()),
                    );
                } else {
                    self.cognitive_state.episodic_memory.what_failed(
                        "step_execution",
                        &format!("Step {}: unrecovered error: {}", step, error.error),
                    );
                }
            }
        }

        // 2. Query tool learner for recommendations and inject hint into working memory
        let context = self.current_task_context.clone();
        let best_tools = self.self_improvement.best_tools_for(&context);
        if let Some((tool, score)) = best_tools.first() {
            if *score >= 0.7 {
                let hint = format!(
                    "Based on learning: tool '{}' has {:.0}% effectiveness for this context",
                    tool,
                    score * 100.0
                );
                self.cognitive_state.working_memory.add_fact(&hint);
            }
        }

        // 3. LLM Functional Reflection (Every 5 steps)
        // Skip on single-slot local GGUF engines (`max_streams <= 1`) where an
        // out-of-band side-chat reflection evicts the main conversation's KV
        // prefix cache (`stateless_resets`) and forces a full prompt re-prefill.
        let is_single_slot_local_gguf = self.config.concurrency.max_streams <= 1
            && crate::boot::model::find_boot_model_spec(&self.config.model).is_some();
        if step > 0
            && step.is_multiple_of(5)
            && !is_single_slot_local_gguf
            && self.reflection_failures < super::MAX_SIDE_CALL_FAILURES_PER_TASK
        {
            info!("Triggering functional reflection for step {}", step);
            let reflection_prompt = format!(
                "You have just completed step {}. Reflect on the last 5 steps.
                What did you learn? What would you do differently? What surprised you?
                Be concise. Output your reflection as a single paragraph.",
                step
            );

            let mut messages = self.messages.clone();
            messages.push(crate::api::types::Message::user(reflection_prompt));

            // Bounded side call: a one-paragraph reflection needs neither
            // the session's reasoning effort nor its 64k output budget.
            let reflection = self
                .cancelable_side_chat(
                    messages,
                    crate::api::client::SideCall::new("reflection")
                        .max_tokens(1024)
                        .time_cap_secs(60),
                )
                .await;
            if let Err(e) = &reflection {
                // A failed/timed-out side call may still have been billed;
                // and a reflection that keeps failing is not retried every
                // 5 steps for the rest of the task.
                self.sync_api_usage();
                if !self.is_cancelled() && !super::is_cancellation_or_hard_budget_error(e) {
                    self.reflection_failures += 1;
                    warn!(
                        "reflection side call failed ({}/{}): {e}",
                        self.reflection_failures,
                        super::MAX_SIDE_CALL_FAILURES_PER_TASK
                    );
                    if self.reflection_failures == super::MAX_SIDE_CALL_FAILURES_PER_TASK {
                        self.note_side_call_disabled(
                            "reflection",
                            self.reflection_failures,
                            "the task continues without periodic self-reflection",
                        );
                    }
                }
            }
            if let Ok(response) = reflection {
                self.reflection_failures = 0;
                // Account the reflection call's token usage against the budget.
                // Delta-add (never total = input + output): after a resume,
                // `total` carries the restored prior-run budget whose
                // input/output split was not persisted.
                self.sync_api_usage();

                if let Some(choice) = response.choices.first() {
                    let text = choice.message.content.clone();
                    if !text.is_empty() {
                        // The reflection is free text from a model that has
                        // just read this workspace's files: it informs the
                        // current task through working memory only. It is
                        // not recorded as an episodic lesson, because those
                        // are persisted to the user's global memory and
                        // replayed in the system prompt of later sessions in
                        // every repository.
                        self.cognitive_state
                            .working_memory
                            .add_fact(&format!("Reflection (Step {}): {}", step, text));
                    }
                }
            }
        }

        // 4. Mark the plan step complete with notes
        let notes = format!("Step {} completed", step);
        self.cognitive_state
            .working_memory
            .complete_step(step, Some(notes));
        self.cognitive_state
            .complete_operational_step(step, Some(format!("Step {} completed", step)));

        self.cognitive_state.set_phase(CyclePhase::Do);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/learning/learning_test.rs"]
mod tests;

/// How the run ended, for the performance snapshot. `result` is the loop's
/// final result (a failure verdict on an `Ok` exit has already been turned
/// into an error by `failure_verdict_as_error`).
#[cfg(feature = "self-improvement")]
pub(super) fn classify_terminal_outcome(
    result: &Result<()>,
    cancelled: bool,
    verdict: Option<&super::failure_mode::FailureMode>,
) -> crate::cognitive::metrics::TerminalOutcome {
    use super::failure_mode::FailureKind;
    use crate::cognitive::metrics::TerminalOutcome;
    use crate::errors::AgentError;

    let err = match result {
        Ok(()) => {
            return match verdict {
                Some(fm) if !fm.kind.is_nonfailure() => TerminalOutcome::Failed,
                Some(fm) if fm.is_clean_success() => TerminalOutcome::Completed,
                _ => TerminalOutcome::CompletedWithCaveat,
            }
        }
        Err(e) => e,
    };
    for cause in err.chain() {
        if let Some(agent_error) = crate::errors::as_agent_error(cause) {
            match agent_error {
                // The internal run timeout cancels with this reason.
                AgentError::CancelledWithReason(reason) if reason == "timeout" => {
                    return TerminalOutcome::Timeout
                }
                AgentError::Cancelled
                | AgentError::Terminated(_)
                | AgentError::CancelledWithReason(_) => return TerminalOutcome::Interrupted,
                _ => {}
            }
        }
        if matches!(
            cause.downcast_ref::<crate::errors::SelfwareError>(),
            Some(crate::errors::SelfwareError::Interrupted)
        ) {
            return TerminalOutcome::Interrupted;
        }
        if let Some(crate::errors::ApiError::ShutdownRequested(reason)) =
            crate::errors::as_api_error(cause)
        {
            return if reason == "timeout"
                || crate::shutdown_reason() == Some(crate::ShutdownReason::Timeout)
            {
                TerminalOutcome::Timeout
            } else {
                TerminalOutcome::Interrupted
            };
        }
        if cause
            .downcast_ref::<crate::api::client::WallClockBudgetExceeded>()
            .is_some()
            || cause
                .downcast_ref::<crate::api::client::CallTimeBudgetExceeded>()
                .is_some()
        {
            return TerminalOutcome::Timeout;
        }
        if cause
            .downcast_ref::<crate::api::client::UsageBudgetExceeded>()
            .is_some()
        {
            return TerminalOutcome::BudgetStop;
        }
    }
    match verdict.map(|fm| &fm.kind) {
        Some(FailureKind::Timeout | FailureKind::CallTimeCap) => TerminalOutcome::Timeout,
        Some(FailureKind::BudgetExhausted) => TerminalOutcome::BudgetStop,
        _ if cancelled => {
            if crate::shutdown_reason() == Some(crate::ShutdownReason::Timeout) {
                TerminalOutcome::Timeout
            } else {
                TerminalOutcome::Interrupted
            }
        }
        _ => TerminalOutcome::Failed,
    }
}

#[cfg(all(test, feature = "self-improvement"))]
mod terminal_outcome_tests {
    use super::*;
    use crate::cognitive::metrics::TerminalOutcome;

    fn verdict(
        kind: super::super::failure_mode::FailureKind,
    ) -> super::super::failure_mode::FailureMode {
        super::super::failure_mode::FailureMode {
            kind,
            evidence: String::new(),
            advice: String::new(),
            restored_files: Vec::new(),
        }
    }

    #[test]
    fn every_terminal_disposition_maps_to_its_own_outcome() {
        use super::super::failure_mode::FailureKind;
        use crate::errors::AgentError;
        let ok: Result<()> = Ok(());
        assert_eq!(
            classify_terminal_outcome(&ok, false, Some(&verdict(FailureKind::NoChange))),
            TerminalOutcome::Completed
        );
        let mut caveated = verdict(FailureKind::Success);
        caveated.evidence = super::super::failure_mode::VERIFICATION_NOT_PERFORMED_NOTE.to_string();
        assert!(!caveated.is_clean_success());
        assert_eq!(
            classify_terminal_outcome(&ok, false, Some(&caveated)),
            TerminalOutcome::CompletedWithCaveat
        );
        assert_eq!(
            classify_terminal_outcome(&ok, false, None),
            TerminalOutcome::CompletedWithCaveat
        );
        let failed: Result<()> = Err(anyhow::anyhow!("Agent failed: Max iterations exceeded"));
        assert_eq!(
            classify_terminal_outcome(&failed, false, Some(&verdict(FailureKind::MaxIterations))),
            TerminalOutcome::Failed
        );
        let wall: Result<()> = Err(anyhow::anyhow!("Wall-clock timeout: 600s >= 600s"));
        assert_eq!(
            classify_terminal_outcome(&wall, false, Some(&verdict(FailureKind::Timeout))),
            TerminalOutcome::Timeout
        );
        let budget: Result<()> = Err(anyhow::anyhow!("Token budget exhausted: 10 >= 5 tokens"));
        assert_eq!(
            classify_terminal_outcome(&budget, false, Some(&verdict(FailureKind::BudgetExhausted))),
            TerminalOutcome::BudgetStop
        );
        let user: Result<()> = Err(AgentError::Cancelled.into());
        assert_eq!(
            classify_terminal_outcome(&user, true, None),
            TerminalOutcome::Interrupted
        );
        let sigterm: Result<()> = Err(AgentError::Terminated("SIGTERM".into()).into());
        assert_eq!(
            classify_terminal_outcome(&sigterm, true, None),
            TerminalOutcome::Interrupted
        );
        let run_timeout: Result<()> = Err(AgentError::CancelledWithReason("timeout".into()).into());
        assert_eq!(
            classify_terminal_outcome(&run_timeout, true, None),
            TerminalOutcome::Timeout
        );
        // A deep abort that surfaced as an untyped error while the shutdown
        // latch is set is still an interruption.
        let deep: Result<()> = Err(anyhow::anyhow!("request aborted"));
        assert_eq!(
            classify_terminal_outcome(&deep, true, None),
            TerminalOutcome::Interrupted
        );
        let planning: Result<()> = Err(anyhow::anyhow!("401 Unauthorized"));
        assert_eq!(
            classify_terminal_outcome(&planning, false, None),
            TerminalOutcome::Failed
        );
        // Wrapped SelfwareError::Agent and SelfwareError::Api(ShutdownRequested)
        // must classify identically to bare AgentError / ApiError causes.
        let wrapped_timeout: Result<()> = Err(crate::errors::SelfwareError::Agent(
            AgentError::CancelledWithReason("timeout".into()),
        )
        .into());
        assert_eq!(
            classify_terminal_outcome(&wrapped_timeout, true, None),
            TerminalOutcome::Timeout
        );
        let wrapped_cancel: Result<()> =
            Err(crate::errors::SelfwareError::Agent(AgentError::Cancelled).into());
        assert_eq!(
            classify_terminal_outcome(&wrapped_cancel, true, None),
            TerminalOutcome::Interrupted
        );
        let wrapped_shutdown_timeout: Result<()> = Err(crate::errors::SelfwareError::Api(
            crate::errors::ApiError::ShutdownRequested("timeout".into()),
        )
        .into());
        assert_eq!(
            classify_terminal_outcome(&wrapped_shutdown_timeout, true, None),
            TerminalOutcome::Timeout
        );
    }
}

#[cfg(test)]
mod p1_5_memory_isolation_acceptance_tests {
    use super::*;
    use crate::agent::prompt_builder::{RememberedFileSnippet, SystemPromptBuilder};
    use crate::checkpoint::{CheckpointManager, TaskCheckpoint, ToolCallLog};
    use crate::cognitive::memory_system::{MemorySystem, RememberedFileMemory};
    use crate::memory::{MemoryPartitionMetadata, TrustScope};
    use chrono::Utc;

    fn test_config(model: &str) -> crate::config::Config {
        crate::config::Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: model.to_string(),
            agent: crate::config::AgentConfig {
                max_iterations: 5,
                step_timeout_secs: 5,
                stream_stall_timeout_secs: None,
                streaming: false,
                native_function_calling: true,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// P1.5 Acceptance Test (`improve_lfm3_omni_agent.py:10-14`):
    /// Simulate SLQ running in workspace W, having a broad `file_edit` rejected,
    /// and recovering with targeted `file_edit` (`return 1` -> `return 2`) +
    /// `file_read` + `EDIT_OK`; then instantiate Omni in workspace W with default
    /// settings and assert SLQ's rejected broad edit is 100% absent from Omni's
    /// prompt/context/learning/checkpoint view, while SLQ's own session/partition
    /// retains the complete successful recovery sequence!
    #[tokio::test]
    async fn slq_rejected_broad_edit_never_leaks_into_omni_while_slq_retains_recovery_sequence() {
        let tmp = tempfile::tempdir().unwrap();
        let workspace_w = tmp.path().join("workspace_w");
        std::fs::create_dir_all(&workspace_w).unwrap();
        let learning_root = tmp.path().join("shared_learning_store");
        let checkpoints_root = tmp.path().join("checkpoints");
        std::fs::create_dir_all(&learning_root).unwrap();
        let cp_manager = CheckpointManager::new(checkpoints_root).unwrap();

        let rejected_broad_edit_sentinel = r#"{"path":"calc.py","old_str":"BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182","new_str":"def broken(): return 999"}"#;
        let targeted_edit_args = r#"{"path":"calc.py","old_str":"return 1","new_str":"return 2"}"#;
        let verify_read_args = r#"{"path":"calc.py"}"#;

        // 1. Instantiate SLQ in workspace W.
        let mut slq_agent = Agent::new(test_config("lfm3-slq-30b")).await.unwrap();
        slq_agent
            .tools
            .workspace_root()
            .enter(&workspace_w)
            .unwrap();
        slq_agent.learning_data_dir = Some(learning_root.clone());
        assert!(
            !slq_agent.explicit_cross_model_share(),
            "cross-model memory sharing must default to OFF"
        );

        let slq_partition = slq_agent.memory_partition_metadata();
        assert_eq!(slq_partition.model_id, "slq");
        assert_eq!(slq_partition.role, "coder");
        assert!(!slq_partition.cross_model_shared);

        // Build SLQ's task checkpoint recording:
        // (a) rejected broad `file_edit`
        // (b) targeted `file_edit` (`return 1` -> `return 2`)
        // (c) verifying `file_read`
        // (d) `EDIT_OK` completion message.
        let mut slq_cp = TaskCheckpoint::new(
            "task-slq-calc".to_string(),
            "Edit calc.py return 1 to return 2".to_string(),
        );
        slq_cp.project_root = Some(
            std::fs::canonicalize(&workspace_w)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        slq_cp.run_model = Some("lfm3-slq-30b".to_string());
        slq_cp.set_partition(slq_partition.clone());

        let bad_call_id = "call_slq_broad_reject_1";
        let good_edit_id = "call_slq_targeted_edit_2";
        let good_read_id = "call_slq_verify_read_3";

        slq_cp.log_tool_call(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: "file_edit".to_string(),
            arguments: rejected_broad_edit_sentinel.to_string(),
            result: Some("Rejected broad file_edit: match spans entire module".to_string()),
            success: false,
            duration_ms: Some(12),
        });
        slq_cp.log_tool_call(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: "file_edit".to_string(),
            arguments: targeted_edit_args.to_string(),
            result: Some("Replaced `return 1` with `return 2` in calc.py".to_string()),
            success: true,
            duration_ms: Some(8),
        });
        slq_cp.log_tool_call(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: "file_read".to_string(),
            arguments: verify_read_args.to_string(),
            result: Some("def calc():\n    return 2\n".to_string()),
            success: true,
            duration_ms: Some(4),
        });

        let mut bad_assistant = crate::api::types::Message::assistant("");
        bad_assistant.tool_calls = Some(vec![crate::api::types::ToolCall {
            id: bad_call_id.to_string(),
            call_type: "function".to_string(),
            function: crate::api::types::ToolFunction {
                name: "file_edit".to_string(),
                arguments: rejected_broad_edit_sentinel.to_string(),
            },
        }]);
        let mut good_assistant = crate::api::types::Message::assistant("");
        good_assistant.tool_calls = Some(vec![
            crate::api::types::ToolCall {
                id: good_edit_id.to_string(),
                call_type: "function".to_string(),
                function: crate::api::types::ToolFunction {
                    name: "file_edit".to_string(),
                    arguments: targeted_edit_args.to_string(),
                },
            },
            crate::api::types::ToolCall {
                id: good_read_id.to_string(),
                call_type: "function".to_string(),
                function: crate::api::types::ToolFunction {
                    name: "file_read".to_string(),
                    arguments: verify_read_args.to_string(),
                },
            },
        ]);

        slq_cp.set_messages(vec![
            crate::api::types::Message::system("SLQ system prompt"),
            crate::api::types::Message::user("Edit calc.py return 1 to return 2"),
            bad_assistant,
            crate::api::types::Message::tool("Error: broad file_edit rejected", bad_call_id),
            good_assistant,
            crate::api::types::Message::tool("Edit succeeded", good_edit_id),
            crate::api::types::Message::tool("def calc():\n    return 2\n", good_read_id),
            crate::api::types::Message::assistant("EDIT_OK"),
        ]);
        cp_manager.save(&slq_cp).unwrap();

        // Confirm SLQ's checkpoint recorded NegativeEvidence AND the complete positive recovery sequence.
        assert_eq!(slq_cp.rejected_attempts.len(), 1);
        assert_eq!(slq_cp.recovery_sequences.len(), 1);
        let slq_seq = &slq_cp.recovery_sequences[0];
        assert_eq!(slq_seq.failed_attempt_shape, "failed_broad_file_edit");
        assert!(slq_seq
            .targeted_recovery_action
            .contains("return 1 -> return 2"));
        assert_eq!(slq_seq.verification_step, "verifying_file_read");
        assert_eq!(slq_seq.terminal_confirmation, "EDIT_OK");

        // Persist SLQ's learning session telemetry into `learning_root`.
        slq_agent.current_checkpoint = Some(slq_cp.clone());
        slq_agent.start_learning_session("sess-slq-1", "Edit calc.py return 1 to return 2");
        slq_agent.self_improvement.record_tool(
            "file_edit",
            rejected_broad_edit_sentinel,
            Outcome::Failure,
            12,
            Some("Rejected broad file_edit".to_string()),
        );
        slq_agent.self_improvement.record_tool(
            "file_edit",
            "Edit calc.py return 1 to return 2",
            Outcome::Success,
            8,
            None,
        );
        slq_agent.record_task_outcome(
            "Edit calc.py return 1 to return 2",
            Outcome::Success,
            OutcomeDetail::Status("[green] [REAL_EDIT]"),
        );
        let ok_res: Result<()> = Ok(());
        slq_agent.record_terminal_telemetry(&ok_res);

        // SLQ's own reloaded session/partition MUST retain its positive recovery sequence!
        let mut slq_reloaded = Agent::new(test_config("lfm3-slq-30b")).await.unwrap();
        slq_reloaded
            .tools
            .workspace_root()
            .enter(&workspace_w)
            .unwrap();
        slq_reloaded.learning_data_dir = Some(learning_root.clone());
        slq_reloaded.start_learning_session("sess-slq-2", "Edit calc.py return 1 to return 2");
        let slq_seqs = slq_reloaded
            .self_improvement
            .recovery_sequences_for_active_partition();
        assert_eq!(slq_seqs.len(), 1);
        let slq_hint = slq_reloaded
            .build_learning_hint("Edit calc.py return 1 to return 2")
            .expect("SLQ should retain its own recovery guidance");
        assert!(slq_hint.contains("return 1 -> return 2"));
        assert!(slq_hint.contains("verifying_file_read"));
        assert!(slq_hint.contains("EDIT_OK"));
        assert!(
            !slq_hint.contains("BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182"),
            "Even SLQ's own prompt hint must never replay raw NegativeEvidence payload"
        );

        // 2. Now instantiate Omni in the SAME workspace W with default settings!
        let mut omni_agent = Agent::new(test_config("lfm3-omni")).await.unwrap();
        omni_agent
            .tools
            .workspace_root()
            .enter(&workspace_w)
            .unwrap();
        omni_agent.learning_data_dir = Some(learning_root.clone());
        assert!(!omni_agent.explicit_cross_model_share());

        let omni_partition = omni_agent.memory_partition_metadata();
        assert_eq!(omni_partition.model_id, "omni");
        assert_eq!(
            omni_partition.workspace_digest,
            slq_partition.workspace_digest
        );
        assert_eq!(omni_partition.role, "coder");

        // Even if someone handed SLQ's checkpoint directly to Omni before starting,
        // Omni's default partition isolation MUST scrub 100% of SLQ's rejected broad edit!
        omni_agent.current_checkpoint = Some(slq_cp.clone());
        omni_agent.messages = slq_cp.messages.clone();
        omni_agent.start_learning_session("sess-omni-1", "Edit calc.py return 1 to return 2");

        // Check every prompt/context surface on Omni:
        let omni_messages_dump = serde_json::to_string(&omni_agent.messages).unwrap();
        assert!(
            !omni_messages_dump.contains("BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182"),
            "Omni messages must contain ZERO trace of SLQ's rejected broad file_edit"
        );
        assert!(
            !omni_messages_dump.contains("Rejected broad file_edit"),
            "Omni messages must contain ZERO trace of SLQ's rejected tool error"
        );

        let omni_hint = omni_agent.build_learning_hint("Edit calc.py return 1 to return 2");
        assert!(
            omni_hint.is_none(),
            "Omni default learning hint in workspace W must not inherit SLQ's records: {:?}",
            omni_hint
        );
        assert!(
            omni_agent
                .self_improvement
                .negative_evidence_for_active_partition()
                .is_empty(),
            "Omni must see zero NegativeEvidence from SLQ"
        );
        assert!(
            omni_agent
                .self_improvement
                .recovery_sequences_for_active_partition()
                .is_empty(),
            "Omni must not inherit SLQ recovery sequences when cross-model share is default OFF"
        );

        // Check CheckpointManager partition resume & autoresume isolation too:
        let omni_loaded_cp = cp_manager
            .load_for_partition("task-slq-calc", &omni_partition, false)
            .unwrap();
        let omni_cp_dump = serde_json::to_string(&omni_loaded_cp).unwrap();
        assert!(
            !omni_cp_dump.contains("BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182"),
            "Partitioned checkpoint load for Omni must contain ZERO trace of SLQ's rejected broad edit"
        );
        assert!(omni_loaded_cp.rejected_attempts.is_empty());

        // Also verify `SystemPromptBuilder` and `MemorySystem` mark remembered file snippets
        // with `unverified_stale_memory: true` and block foreign-model snippets by default!
        let mut pb = SystemPromptBuilder::new().with_partition(omni_partition.clone());
        pb.add_remembered_file_snippet(RememberedFileSnippet::from_prior_session(
            "calc.py",
            "BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182",
            Some(slq_partition.clone()),
        ));
        pb.add_remembered_file_snippet(RememberedFileSnippet::from_prior_session(
            "calc.py",
            "def calc():\n    return 1",
            Some(omni_partition.clone()),
        ));
        pb.add_recovery_sequences(&slq_cp.recovery_sequences);
        let built_omni_prompt = pb.build();
        assert!(
            !built_omni_prompt.contains("BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182"),
            "SystemPromptBuilder must block SLQ remembered snippets from Omni's prompt"
        );
        assert!(
            !built_omni_prompt.contains("Verified Recovery Sequences"),
            "SystemPromptBuilder must block SLQ recovery sequences when cross-model share is OFF"
        );
        assert!(
            built_omni_prompt.contains("unverified_stale_memory=\"true\""),
            "Same-model prior-session file snippet must be marked unverified_stale_memory=\"true\""
        );
        assert!(
            built_omni_prompt.contains("fresh `file_read`"),
            "Prompt must require a fresh file_read before quoting remembered file contents"
        );

        let mem_formatted = MemorySystem::format_remembered_snippets_for_prompt(
            &[
                RememberedFileMemory::new_stale(
                    "calc.py",
                    "BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182",
                    Some(slq_partition),
                ),
                RememberedFileMemory::new_stale(
                    "calc.py",
                    "def calc(): return 1",
                    Some(omni_partition.clone()),
                ),
            ],
            Some(&omni_partition),
            false,
        );
        assert!(!mem_formatted.contains("BROAD_REJECTED_SLQ_PAYLOAD_ENTIRE_MODULE_99182"));
        assert!(mem_formatted.contains("unverified_stale_memory=\"true\""));

        // Verify role & trust scope isolation across coder/reviewer/verifier/router and tainted->trusted.
        let reviewer_omni = MemoryPartitionMetadata::new(
            &workspace_w,
            "reviewer",
            "lfm3-omni",
            omni_partition.trust_scope,
        );
        assert!(!omni_partition.allows_access_from(&reviewer_omni, true));
        let tainted_omni = MemoryPartitionMetadata::new(
            &workspace_w,
            "coder",
            "lfm3-omni",
            TrustScope::TaintedExternal,
        );
        let trusted_omni = MemoryPartitionMetadata::new(
            &workspace_w,
            "coder",
            "lfm3-omni",
            TrustScope::TrustedWorkspace,
        );
        assert!(
            !tainted_omni.allows_access_from(&trusted_omni, true),
            "Tainted memory must NEVER flow into a trusted workspace partition"
        );
    }
}
