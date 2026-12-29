//! Structured failure-mode classification for agent runs.
//!
//! When a `run_task` ends — successfully or otherwise — selfware already
//! tracks all of the signals needed to explain *why*: how many mutating
//! tool calls happened, whether the progress guard fired, whether the
//! model fake-completed, whether a circuit breaker tripped, and so on.
//!
//! Historically this state was discarded as soon as the loop exited,
//! leaving SWE-bench-Pro post-mortems to grep through the log file with
//! a forensic Bash script. This module promotes it to a first-class
//! structured artifact so the harness — and the CLI — can surface a
//! concrete failure category, evidence, and a one-line piece of advice
//! at the end of every run.
//!
//! The classifier is purely *observational*: it inspects already-recorded
//! agent state and returns a verdict. It does not mutate the agent.

use serde::Serialize;
use std::path::Path;

use super::Agent;

/// A category of run outcome.
///
/// `Success` is included so the same artifact format describes both
/// happy and unhappy endings — making downstream histograms trivial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum FailureKind {
    /// Run reached a natural completion with at least one mutating tool call.
    Success,
    /// 3+ "Assistant response prefill incompatible" 400s tripped the breaker.
    PrefillBreaker,
    /// Progress guard fired: long read-only streak ended without writes.
    ReadLoop,
    /// `consecutive_no_action_prompts` hit the abort threshold (prose-only).
    NontermProse,
    /// Hard-block reached after repeated failed retries on the same tool.
    RetryLoop,
    /// Most recent tool-call turns ran nothing because every call failed at
    /// the tool protocol (unparseable markup, malformed native call, unknown
    /// tool); the run stopped instead of re-sending the same step. The
    /// evidence names the last rejection reasons.
    ToolProtocolStall,
    /// Wall-clock budget exhausted while making progress.
    Timeout,
    /// ONE model call exceeded the per-call cap (`agent.max_call_secs`) and
    /// was aborted. Distinct from `Timeout` (the run's wall budget) and from
    /// `MaxIterations`: neither more wall time nor more iterations helps —
    /// the cap, the output budget or the reasoning effort must change.
    CallTimeCap,
    /// Selfware-side panic, invariant violation, or known bug.
    SelfwareError,
    /// Completed naturally but performed zero mutating tool calls — no files
    /// were changed. Not a failure (e.g. a read-only / Q&A task), but NOT a
    /// real edit either, so it must never be labeled REAL_EDIT.
    NoChange,
    /// Token budget (`max_budget_tokens`) exhausted — distinct from a
    /// wall-clock timeout; the fix is a bigger token budget, not more wall time.
    BudgetExhausted,
    /// Safety policy refused the operations the task depended on, so the run
    /// burned its budget with no way forward. Distinct from `Timeout`: more
    /// wall-clock or iterations cannot fix a (correct) safety refusal — the
    /// task or the safety configuration must change.
    BlockedBySafety,
    /// A tool call required interactive confirmation/approval that a
    /// non-interactive run could not provide (e.g. `shell_exec` in a
    /// headless AutoEdit run). The run stopped on purpose, NOT because
    /// iterations ran out — the remedy is operator action (approve the tool,
    /// switch mode, grant permission), never "raise max_iterations".
    PermissionRequired,
    /// `max_iterations` hit without any other distinguishing signal.
    MaxIterations,
    /// Model emitted "Final answer:" without ever mutating a tool.
    FakeComplete,
    /// The run ended (naturally, often on its last permitted iteration) on a
    /// task that REQUIRED file changes, but no file change reached disk —
    /// mutating-classified calls were only probes/builds/tests. This is the
    /// failure twin of `NoChange`: a read-only task that changes nothing is
    /// done; an edit task that changes nothing is not (24k-context e2e: a
    /// documentation task spent 40/40 iterations re-reading files and
    /// rendered "✅ Completed — no file changes made", exit 0).
    RequiredEditMissing,
    /// The run ended naturally, but the verification it credited did not
    /// pass on the final tree (a failing check with no later covering pass).
    /// A failure: a "completed" label over failed checks claims a verified
    /// result that does not exist (AGENTS.md rule 3). Read-only tasks that
    /// changed nothing keep `NoChange` (their deliverable is the report), with
    /// the failed verification named in the evidence and banner.
    VerificationFailed,
    /// The run stopped because its error-recovery budget ran out: either
    /// the consecutive cap (no successful step between recoveries) or the
    /// lifetime cap (recoveries over the whole run, successes in between
    /// notwithstanding). The stop reason names which. Distinct from
    /// `MaxIterations`: more iterations would only buy more failing
    /// re-sends — the recurring error's cause must be fixed.
    RecoveryExhausted,
    /// Repeated stale edit retries after a successful mutation (`EDIT_FAILURE_LOOP_AFTER_EDIT`).
    WriteLoop,
    /// Repeated observational shell commands after a successful mutation (`VERIFICATION_LOOP_AFTER_EDIT`).
    VerificationSkip,
    /// Consecutive empty assistant responses exhausted recovery (`EMPTY_RESPONSE_LOOP`).
    EmptyResponse,
    /// Outcome could not be classified from available signals.
    Unknown,
}

/// Advice for a MAX_ITERATIONS stop on a verified, unchanged tree whose
/// last turns only re-read it (see `agent::finish_stall`).
pub(crate) const FINISH_STALL_ADVICE: &str = "the changes were made and verified, but the model kept re-reading instead of giving its final answer — more iterations will not help; ask for the summary alone, or use a model that stops when told the work is verified";

/// Evidence suffix naming a failed verification on an otherwise honest
/// `NoChange` completion; `cli_banner` keys its non-✅ header on it.
pub(crate) const VERIFICATION_FAILED_NOTE: &str =
    "verification FAILED — no check the run ran passed on the final tree";

/// Evidence note for a read-only run that changed nothing but whose model ran
/// checks that did not pass: they concern the workspace, not a change (there
/// is none to verify), so they are reported, never as "verification FAILED"
/// (0.9.4 live finding: a Python review's stray `cargo_check` turned the
/// verdict red). `cli_banner` keys its ℹ️ header on it.
pub(crate) const VERIFICATION_INFORMATIONAL_NOTE: &str =
    "did not pass — informational: no edits were made, so no change was verified";

/// Evidence note for a completed edit run on which no verification check ran
/// (every stage was not runnable, or none applied); `cli_banner` keys its
/// non-✅ header on it (review C2, 0.9.1).
pub(crate) const VERIFICATION_NOT_PERFORMED_NOTE: &str =
    "verification NOT PERFORMED — no check ran on the final tree";

/// Evidence note when every mutated file was explicitly read back (`file_read`)
/// after its final edit (`readback_verified=true`), while no project test suite
/// ran (`project_tests_not_run`). Distinct from [`VERIFICATION_NOT_PERFORMED_NOTE`]
/// so read-back verified edits never falsely claim `"verification NOT PERFORMED"`.
pub(crate) const READBACK_VERIFIED_NOTE: &str = "readback_verified=true; project_tests_not_run";

/// Evidence note for a completed run whose checks still fail on the final
/// tree, but only with errors the tree the task started from already had
/// (`agent::preexisting_failure`); `cli_banner` keys its non-✅ header on it.
pub(crate) const PREEXISTING_FAILURE_NOTE: &str =
    "checks failing before the task too (pre-existing, not caused by this change)";

/// Evidence note for a completed run whose requirements audit could not run;
/// `cli_banner` keys its non-clean header on it.
pub(crate) const AUDIT_NOT_PERFORMED_NOTE: &str = "requirements audit NOT PERFORMED";

/// Evidence note for a completed run whose requirements-audit ledger stepped
/// aside with blocking findings still open; `cli_banner` keys its non-clean
/// header on it so the banner and text outcome line agree.
pub(crate) const AUDIT_OPEN_FINDINGS_NOTE: &str = "requirements audit has OPEN findings";

/// Evidence note for a completed run whose requirements audit ran over
/// truncated inputs (`instruction`, `summary`, or `evidence`) or produced
/// `[UNVERIFIED]` findings; `cli_banner` withholds clean `✅` (`AGENTS.md` Rule 3).
pub(crate) const AUDIT_PARTIAL_NOTE: &str = "requirements audit PARTIAL";

/// Evidence marker for a completed run whose answer (or written deliverable)
/// still carries citations the deterministic check could not verify;
/// `cli_banner` keys its non-clean header on it. The full note reads
/// `citations: N of M could not be verified (W wrong, K not checkable)`,
/// plus `; L location-only (line exists, content not checked)` when any.
/// Location-only citations alone never produce it (see
/// `GroundingStatus::mostly_uncheckable`).
pub(crate) const CITATIONS_UNVERIFIED_NOTE: &str = "could not be verified";

/// Evidence marker for a completed review/report whose answer carries no
/// checkable citation at all (`citations: none checkable: ...`): nothing was
/// checked against the files, so no clean ✅ claim either.
pub(crate) const CITATIONS_NONE_CHECKABLE_NOTE: &str =
    crate::agent::citation_check::CITATIONS_NONE_CHECKABLE;

impl FailureKind {
    /// Short uppercase tag suitable for log lines and CLI output.
    pub fn tag(&self) -> &'static str {
        match self {
            FailureKind::Success => "REAL_EDIT",
            FailureKind::PrefillBreaker => "PREFILL_BREAKER",
            FailureKind::ReadLoop => "READ_LOOP",
            FailureKind::NontermProse => "NONTERM_PROSE",
            FailureKind::RetryLoop => "RETRY_LOOP",
            FailureKind::ToolProtocolStall => "TOOL_PROTOCOL_STALL",
            FailureKind::Timeout => "TIMEOUT",
            FailureKind::CallTimeCap => "CALL_TIME_CAP",
            FailureKind::SelfwareError => "SELFWARE_ERROR",
            FailureKind::NoChange => "NO_CHANGES",
            FailureKind::BudgetExhausted => "BUDGET_EXHAUSTED",
            FailureKind::BlockedBySafety => "BLOCKED_BY_SAFETY",
            FailureKind::PermissionRequired => "PERMISSION_REQUIRED",
            FailureKind::MaxIterations => "MAX_ITERATIONS",
            FailureKind::FakeComplete => "FAKE_COMPLETE",
            FailureKind::RequiredEditMissing => "NO_CHANGES_REQUIRED_EDIT",
            FailureKind::VerificationFailed => "VERIFICATION_FAILED",
            FailureKind::RecoveryExhausted => "RECOVERY_EXHAUSTED",
            FailureKind::WriteLoop => "WRITE_LOOP",
            FailureKind::VerificationSkip => "VERIFICATION_SKIP",
            FailureKind::EmptyResponse => "EMPTY_RESPONSE",
            FailureKind::Unknown => "UNKNOWN",
        }
    }

    pub fn is_success(&self) -> bool {
        matches!(self, FailureKind::Success)
    }

    /// Whether this outcome is NOT a hard failure — a real edit (`Success`) or
    /// a no-op (`NoChange`), including runs whose `FailureMode::banner_header`
    /// withholds a clean "✅" because of a caveat. Consumers that gate green
    /// completion (`TaskEnd.success`, `ProgressEvent::TaskCompleted`, and the
    /// learning completed-bit) must check [`FailureMode::is_clean_success`].
    pub fn is_nonfailure(&self) -> bool {
        matches!(self, FailureKind::Success | FailureKind::NoChange)
    }
}

/// Structured failure-mode verdict for a single run.
///
/// `evidence` is a one-or-two-sentence summary with concrete numbers
/// (e.g. counter values, byte counts) so a human glancing at the CLI
/// output can immediately see *why* the classifier picked this kind.
/// `advice` is a one-sentence next step.
#[derive(Debug, Clone, Serialize)]
pub struct FailureMode {
    pub kind: FailureKind,
    pub evidence: String,
    pub advice: String,
    /// Files the failed run restored to the best (last-green) snapshot
    /// after classification. Empty unless a restore actually happened; the
    /// run summary names them so "files changed" never silently lists a
    /// file whose edits were rolled back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub restored_files: Vec<String>,
}

impl FailureMode {
    /// Build a verdict directly from the agent state at run end.
    ///
    /// `outcome` describes how the loop terminated as observed by the
    /// `run_execution_loop`: natural completion, `Failed { reason }`,
    /// or partial (loop exited the iteration ceiling without entering
    /// any terminal state).
    pub fn classify(agent: &Agent, outcome: RunOutcome) -> Self {
        // Pull observational state off the agent. All accessors are
        // cheap and read-only.
        let mutating = agent.total_mutating_tool_calls();
        let progress_guard = agent.progress_guard_fire_count();
        let no_action_consecutive = agent.consecutive_no_tool_call_turns();
        let permanently_blocked = agent.permanently_blocked_tool_calls_len();
        let total_calls = agent.total_tool_call_count();
        let final_answer_len = agent.last_assistant_response_len();
        let has_final_answer_marker = agent.last_assistant_response_has_final_answer();
        // Read-only classification stored at task start: on a review /
        // analysis / report task 0 mutating calls is the CORRECT outcome,
        // never a FakeComplete.
        let read_only = agent.current_task_is_read_only();
        let circuit_open = agent.prefill_breaker_open();
        let prefill_400s = agent.prefill_400_count();
        // A run that kept hitting the safety checker and never found another
        // way forward must not be mislabeled TIMEOUT / MAX_ITERATIONS — no
        // budget increase fixes a (correct) safety refusal. Computed once and
        // checked before the timeout/max-iterations mappings below.
        let safety_blocked = safety_blocked_share(agent);

        match outcome {
            RunOutcome::NaturalCompletion => {
                let base = (|| -> FailureMode {
                    // A "Final answer" with 0 mutating calls is only fake when the
                    // task was expected to mutate. On a read-only task (review /
                    // analysis / report) the prose answer IS the deliverable —
                    // fall through to the honest NoChange label below.
                    if mutating == 0 && has_final_answer_marker && !read_only {
                        return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::FakeComplete,
                        evidence: format!(
                            "model emitted 'Final answer' but performed 0 mutating tool calls across {} total calls",
                            total_calls
                        ),
                        advice: "the model said it was done but changed no files — restate the task with the exact file(s) and change required, or confirm whether it was meant to be read-only".to_string(),
                    };
                    }
                    // Bug fix: a natural completion that performed zero mutating
                    // calls on a task explicitly requiring mutation is also a
                    // FakeComplete — even when the model never wrote the literal
                    // "Final answer" marker. Without this, runs like
                    // `selfware -p "fix the failing test"` that exit cleanly with
                    // a chatty no-op response were wrongly tagged Success.
                    if mutating == 0 && agent.current_task_requires_mutation() {
                        return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::FakeComplete,
                        evidence: format!(
                            "task required mutation but agent completed naturally with 0 mutating tool calls (total={})",
                            total_calls
                        ),
                        advice: "the model said it was done but changed no files — restate the task with the exact file(s) and change required, or confirm whether it was meant to be read-only".to_string(),
                    };
                    }
                    // Reaching here with 0 mutating calls means: the task was
                    // read-only (final-answer marker or not) OR there was no
                    // marker on a non-mutation task — i.e. a legitimate read-only
                    // / Q&A completion. It changed
                    // nothing, so it is NOT a REAL_EDIT; label it honestly.
                    if mutating == 0 {
                        return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::NoChange,
                        evidence: format!(
                            "completed naturally with 0 mutating tool calls ({} total) — no files changed",
                            total_calls
                        ),
                        advice: "if this task needed edits, the model made none; if it was read-only/Q&A, this is expected".to_string(),
                    };
                    }
                    // REAL_EDIT must mean files actually changed (2026-09-22 e2e:
                    // runs whose only "mutations" were read-shaped shell probes
                    // rendered REAL_EDIT with "files changed: none"). With
                    // mutating > 0 but no file evidence — no file-tool write and
                    // no write-shaped shell command — label the run honestly as
                    // NoChange instead of crediting an edit that never landed.
                    if agent.written_paths().is_empty() && !agent.shell_write_evidence() {
                        // On a task that REQUIRED edits, "no file reached disk"
                        // is a failure, not an honest no-op: never render ✅.
                        if agent.current_task_requires_mutation() {
                            return FailureMode {
                            restored_files: Vec::new(),
                            kind: FailureKind::RequiredEditMissing,
                            evidence: format!(
                                "task required file changes but none reached disk: {mutating} mutating-classified call(s) were probes/builds, {total_calls} total, {}/{} iterations used",
                                agent.current_iteration(),
                                agent.loop_control.max_iterations()
                            ),
                            advice: "the model investigated without editing — name the exact file(s) and change to make, or raise the context budget if it kept re-reading files it could not hold".to_string(),
                        };
                        }
                        return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::NoChange,
                        evidence: format!(
                            "completed naturally; {mutating} mutating tool call(s) but no file reached disk ({total_calls} total)"
                        ),
                        advice: "shell probes and reads do not change files — if the task needed edits, none landed; check the run summary's files-changed line".to_string(),
                    };
                    }
                    let progress_note = if progress_guard > 0 {
                        format!(", {} progress guards", progress_guard)
                    } else {
                        ", 0 progress guards".to_string()
                    };
                    FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::Success,
                        evidence: format!(
                            "{} mutating tool calls, {} total tool calls{}, completed naturally",
                            mutating, total_calls, progress_note
                        ),
                        advice: "-".to_string(),
                    }
                })();
                super::review_coverage::with_review_coverage(
                    with_citation_status(
                        with_audit_status(
                            with_preexisting_failures(
                                with_verification_and_readback_verdict(
                                    base,
                                    agent.credited_verification_summary(),
                                    read_only,
                                    agent.post_mutation_readback_verified(),
                                    agent.task_satisfied_by_readback_verification(),
                                ),
                                &agent.preexisting_failure_notes(),
                            ),
                            agent.requirements_audit_status().as_ref(),
                        ),
                        agent.grounding_status().as_ref(),
                    ),
                    agent.review_coverage().as_ref(),
                )
            }
            RunOutcome::Failed { reason } => {
                if circuit_open || prefill_400s >= 3 {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::PrefillBreaker,
                        evidence: format!(
                            "{} prefill-incompatible 400s tripped the circuit breaker (open={})",
                            prefill_400s, circuit_open
                        ),
                        advice: "disable assistant prefill or switch to a server build that accepts the prefill format".to_string(),
                    };
                }
                // Explicit loop-abort markers carry their own diagnosis. Match them
                // BEFORE the counter fallback (which otherwise misfiles them as
                // MaxIterations with the exact-wrong "raise max_iterations" advice
                // even though the ceiling was never approached — FAIL-MISLABEL-MAXITER).
                // Error-recovery budget exhausted (consecutive or lifetime
                // cap). Matched before every other marker: the reason embeds
                // the last recovered error's text, which may itself mention a
                // timeout or a budget and would otherwise misfile the stop.
                if reason.contains(super::task_runner::ERROR_RECOVERY_EXHAUSTED_MARKER) {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::RecoveryExhausted,
                        evidence: format!(
                            "stopped: {} ({} tool calls executed, {} mutating)",
                            truncate(&reason, 400),
                            total_calls,
                            mutating
                        ),
                        advice: "the same kind of error kept recurring — read the recovered errors in the log and fix their cause (provider, tool, environment); do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains(super::preexisting_failure::UNATTRIBUTED_FAILURE_LOOP_MARKER) {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::VerificationFailed,
                        evidence: format!(
                            "stopped: {} ({} tool calls executed, {} mutating)",
                            truncate(&reason, 700),
                            total_calls,
                            mutating
                        ),
                        advice: "a check kept failing unchanged and it could not be established whether it already failed before the task — run it on a clean checkout of the starting revision; if it fails there too, fix or exclude it first; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("FAKE_COMPLETE_LOOP") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::FakeComplete,
                        evidence: format!(
                            "aborted early: repeated final answers with 0 mutating tool calls ({} total)",
                            total_calls
                        ),
                        advice: "the model will not edit — narrow/clarify the task or supply the target file and exact change; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("NONTERM_PROSE_NO_TOOL") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::NontermProse,
                        evidence: "aborted early: repeated prose-only turns with no tool call".to_string(),
                        advice: "the model narrated instead of acting — ensure native tool-calling works and give a concrete single-goal task; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains(super::protocol_stall::PROTOCOL_STALL_MARKER) {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::ToolProtocolStall,
                        evidence: format!(
                            "stopped: {} ({} tool calls executed in total)",
                            truncate(&reason, 700),
                            total_calls
                        ),
                        advice: "the model's tool calls are not in a syntax selfware accepts — check the chat template / native_function_calling setting or switch model; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("READ_LOOP_NO_EDIT") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::ReadLoop,
                        evidence: "aborted early: read-only tool loop on a mutation task with 0 edits".to_string(),
                        advice: "the model kept reading without editing — point it at the file to change; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("WORKSPACE_STAGNATION") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::ReadLoop,
                        evidence: format!(
                            "aborted early: {} ({} total tool calls, {} mutating)",
                            truncate(&reason, 400),
                            total_calls,
                            mutating
                        ),
                        advice: "the model kept reading without changing the workspace — point it at the file to change; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("EDIT_FAILURE_LOOP_AFTER_EDIT") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::WriteLoop,
                        evidence: format!(
                            "stopped: {} ({} total tool calls, {} mutating)",
                            truncate(&reason, 400),
                            total_calls,
                            mutating
                        ),
                        advice: "the model kept retrying stale edits after a mutation — re-read the target file or narrow the edit scope; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("VERIFICATION_LOOP_AFTER_EDIT") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::VerificationSkip,
                        evidence: format!(
                            "stopped: {} ({} total tool calls, {} mutating)",
                            truncate(&reason, 400),
                            total_calls,
                            mutating
                        ),
                        advice: "the model looped on observational shell commands after editing instead of running verification — specify the verification command in the task; do NOT raise max_iterations".to_string(),
                    };
                }
                if reason.contains("EMPTY_RESPONSE_LOOP") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::EmptyResponse,
                        evidence: format!(
                            "stopped: {} ({} total tool calls, {} mutating)",
                            truncate(&reason, 400),
                            total_calls,
                            mutating
                        ),
                        advice: "the provider returned consecutive empty responses — check the endpoint, model, or token/reasoning budget; do NOT raise max_iterations".to_string(),
                    };
                }
                // Permission / operator-approval stop (2026-09-21 review,
                // P2): a tool that requires interactive confirmation in a
                // non-interactive run ends the loop with the TYPED
                // `ConfirmationRequired` error, whose message names the
                // non-interactive mode. Unrecognized, the generic fallback
                // filed it as MAX_ITERATIONS after 3 iterations ("raise
                // max_iterations") although the cap was never approached:
                // the stop was deliberate and the remedy is operator action.
                // Matched before the counter fallbacks exactly like the
                // other explicit loop-abort markers above.
                if reason.contains("requires confirmation but running in non-interactive mode") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::PermissionRequired,
                        evidence: format!(
                            "run stopped before executing {}: it required interactive approval unavailable in this mode ({} total tool calls, {} mutating)",
                            reason
                                .split('\'')
                                .nth(1)
                                .map(|t| format!("`{t}`"))
                                .unwrap_or_else(|| "a tool call".to_string()),
                            total_calls,
                            mutating
                        ),
                        advice: "re-run with `-m auto-edit` (file edits) or `-m yolo` (all tools), run interactively, or pre-grant the permission — do NOT raise max_iterations".to_string(),
                    };
                }
                // Safety-blocked runs burn their whole budget and then get
                // mislabeled TIMEOUT / MAX_ITERATIONS. Check the safety share
                // BEFORE those mappings so exit status stops lying.
                if let Some((blocked, window)) = safety_blocked {
                    return blocked_by_safety_failure(blocked, window);
                }
                if reason.contains("Max iterations") {
                    let mut fm = classify_max_iter_failure(
                        mutating,
                        progress_guard,
                        no_action_consecutive,
                        permanently_blocked,
                        total_calls,
                        final_answer_len,
                        safety_blocked,
                        read_only,
                    );
                    // Finish stall: the cap hit a verified, unchanged tree
                    // after turns that only re-read it. "Raise
                    // max_iterations" is exactly wrong there — more turns
                    // bought more re-reads (c24: 40→50, no answer).
                    if fm.kind == FailureKind::MaxIterations {
                        if let Some(clause) = agent.finish_stall_outcome_clause() {
                            fm.evidence = format!("{}; {clause}", fm.evidence);
                            fm.advice = FINISH_STALL_ADVICE.to_string();
                        }
                    }
                    // The last done-check's verdict with its verified /
                    // unverified breakdown (see `agent::done_check`).
                    if let Some(clause) = agent.done_check_failure_clause() {
                        fm.evidence = format!("{}; {clause}", fm.evidence);
                    }
                    return fm;
                }
                // Per-call cap (`agent.max_call_secs`): one call was aborted.
                // Its message ("Per-call time cap exceeded") carries neither
                // "timeout" nor "wall-clock", so it used to fall through to
                // MAX_ITERATIONS with "raise max_iterations" advice (0.8.2
                // live validation D1). Name the real knob.
                if reason.contains("Per-call time cap exceeded")
                    || reason.contains("agent.max_call_secs")
                {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::CallTimeCap,
                        evidence: format!(
                            "{} — one model call was aborted at the per-call cap, with {} mutating tool calls completed",
                            truncate(&reason, 120),
                            mutating
                        ),
                        advice: "raise agent.max_call_secs in the config, or lower max_tokens / reasoning effort so one call fits; more iterations or wall time will not help".to_string(),
                    };
                }
                // Cost cap: same kind as the token cap, but name the right knob.
                if reason.contains("Cost budget exhausted") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::BudgetExhausted,
                        evidence: format!(
                            "cost budget exhausted with {} mutating tool calls completed ({})",
                            mutating,
                            truncate(&reason, 80)
                        ),
                        advice: "increase --max-cost-usd or shrink the task scope".to_string(),
                    };
                }
                // Token-budget exhaustion is NOT a wall-clock timeout — the fix
                // is a bigger --max-budget-tokens, not more wall time. Check it
                // first so it isn't misfiled as Timeout with the wrong advice.
                if reason.contains("budget exhausted")
                    || reason.to_lowercase().contains("token budget")
                {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::BudgetExhausted,
                        evidence: format!(
                            "token budget exhausted with {} mutating tool calls completed",
                            mutating
                        ),
                        advice: "increase --max-budget-tokens or shrink the task scope".to_string(),
                    };
                }
                let lower_reason = reason.to_lowercase();
                if lower_reason.contains("gateway timeout")
                    || lower_reason.contains("stream truncated")
                    || lower_reason.contains("response stream truncated")
                {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::Timeout,
                        evidence: format!(
                            "{} ({} mutating tool calls completed)",
                            truncate(&reason, 200),
                            mutating
                        ),
                        advice: "upstream proxy/tunnel cut the LLM request — keep streaming enabled (`streaming = true`), lower `max_tokens` or reasoning effort, or resume the checkpoint".to_string(),
                    };
                }
                if reason.contains("wall-clock") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::Timeout,
                        evidence: format!(
                            "wall-clock time budget exhausted with {} mutating tool calls completed",
                            mutating
                        ),
                        advice: "increase --max-wall-secs or shrink the task scope".to_string(),
                    };
                }
                if lower_reason.contains("timeout") || lower_reason.contains("timed out") {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::Timeout,
                        evidence: format!(
                            "{} ({} mutating tool calls completed)",
                            truncate(&reason, 200),
                            mutating
                        ),
                        advice: "increase `agent.step_timeout_secs` / `agent.stream_stall_timeout_secs` or resume the checkpoint".to_string(),
                    };
                }
                if reason.contains("panic")
                    || reason.contains("invariant")
                    || reason.starts_with("internal:")
                {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::SelfwareError,
                        evidence: format!("selfware-side error: {}", truncate(&reason, 160)),
                        advice: "file a bug with the trace attached; this is not a model failure"
                            .to_string(),
                    };
                }
                // Fall through: check counter-based loop detectors first, but if
                // none fired, do NOT claim `max_iterations reached` (`reason` did
                // not contain "Max iterations" — e.g. an unrecoverable API 404/502
                // error at iteration 5/400). Report `FailureKind::Unknown` with the
                // actual stop reason instead (AGENTS.md rules 3 & 5).
                let fm = classify_max_iter_failure(
                    mutating,
                    progress_guard,
                    no_action_consecutive,
                    permanently_blocked,
                    total_calls,
                    final_answer_len,
                    safety_blocked,
                    read_only,
                );
                if fm.kind == FailureKind::MaxIterations {
                    return FailureMode {
                        restored_files: Vec::new(),
                        kind: FailureKind::Unknown,
                        evidence: format!(
                            "stopped: {} ({} mutating, {} total tool calls)",
                            truncate(&reason, 160),
                            mutating,
                            total_calls
                        ),
                        advice: "inspect the failure reason above (e.g. provider/endpoint status or environment error); do NOT raise max_iterations".to_string(),
                    };
                }
                fm
            }
            RunOutcome::Partial => classify_max_iter_failure(
                mutating,
                progress_guard,
                no_action_consecutive,
                permanently_blocked,
                total_calls,
                final_answer_len,
                safety_blocked,
                read_only,
            ),
        }
    }

    /// Serialize the verdict to a `failure_mode.json` next to `result.json`.
    ///
    /// `result_dir` is the directory the SWE-bench Pro harness uses for a
    /// single instance's artifacts. Failures here are non-fatal: artifact
    /// writing is best-effort and must never abort a run.
    pub async fn write_artifact(&self, result_dir: &Path) -> std::io::Result<()> {
        let result_dir = result_dir.to_path_buf();
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let path = result_dir.join("failure_mode.json");
        tokio::fs::create_dir_all(&result_dir).await?;
        tokio::task::spawn_blocking(move || {
            crate::session::checkpoint::write_bytes_atomically(&path, json.as_bytes(), 0o600)
                .map_err(std::io::Error::other)
        })
        .await
        .map_err(std::io::Error::other)?
    }

    /// Render a multi-line CLI banner suitable for the end of a non-TUI run.
    pub fn cli_banner(&self) -> String {
        format!(
            "{}\n   evidence: {}\n   advice: {}",
            self.banner_header(),
            banner_evidence(&self.evidence),
            self.advice
        )
    }

    /// A plain "✅ Completed — no file changes made" verdict: no edits, and
    /// nothing else (citations, verification, audit) to warn about.
    pub fn is_plain_no_change(&self) -> bool {
        matches!(self.kind, FailureKind::NoChange) && self.banner_header().starts_with('✅')
    }

    /// Whether this outcome earns a clean ✅: the one decision the banner
    /// header makes, reused by every other green signal (the CLI's "Task
    /// complete." line) so they cannot disagree (review of C2, 0.9.1).
    pub fn is_clean_success(&self) -> bool {
        self.banner_header().starts_with('✅')
    }

    /// Why the banner withholds a clean ✅ (e.g. "edits landed, but
    /// verification NOT PERFORMED"), from the same header text; `None` for a
    /// clean success. Lets every consumer of the outcome (learner, telemetry,
    /// session log) name the caveat the user saw instead of recording green.
    pub fn clean_success_caveat(&self) -> Option<String> {
        let header = self.banner_header();
        if header.starts_with('✅') {
            return None;
        }
        Some(
            header
                .split_once(" — ")
                .map(|(_, caveat)| caveat.to_string())
                .unwrap_or(header),
        )
    }

    fn banner_header(&self) -> String {
        if self.kind.is_nonfailure()
            && self
                .evidence
                .contains(super::review_coverage::REVIEW_COVERAGE_PARTIAL_NOTE)
        {
            // A review that ended with relevant files unread (budget, or the
            // model stopped reading): finished, never a completed review.
            let detail = self
                .evidence
                .split(super::review_coverage::REVIEW_COVERAGE_PARTIAL_NOTE)
                .nth(1)
                .map(|d| {
                    d.trim_start_matches([' ', '—'])
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            format!(
                "⚠️ Review finished with PARTIAL coverage ({}) — {detail}",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure() && self.evidence.contains(AUDIT_NOT_PERFORMED_NOTE) {
            // Allowed with an explicit warning: the audit infrastructure
            // failed, so the result was never audited — no clean ✅ claim.
            format!(
                "⚠️ Task completed ({}) — {AUDIT_NOT_PERFORMED_NOTE}; the result was not audited",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure() && self.evidence.contains(AUDIT_OPEN_FINDINGS_NOTE) {
            // Allowed after bounded audit-ledger rejections, with an explicit
            // warning: open findings remain — never a clean ✅ claim.
            let detail = self
                .evidence
                .split(AUDIT_OPEN_FINDINGS_NOTE)
                .nth(1)
                .map(|d| {
                    let trimmed = d.trim_start();
                    let trimmed = trimmed
                        .strip_prefix('(')
                        .unwrap_or(trimmed)
                        .split("; citations")
                        .next()
                        .unwrap_or("")
                        .trim_end();
                    trimmed.strip_suffix(')').unwrap_or(trimmed).to_string()
                })
                .filter(|d| !d.is_empty());
            match detail {
                Some(detail) => format!(
                    "⚠️ Task completed ({}) — {AUDIT_OPEN_FINDINGS_NOTE}: {detail}",
                    self.kind.tag()
                ),
                None => format!(
                    "⚠️ Task completed ({}) — {AUDIT_OPEN_FINDINGS_NOTE}",
                    self.kind.tag()
                ),
            }
        } else if self.kind.is_nonfailure() && self.evidence.contains(AUDIT_PARTIAL_NOTE) {
            // Advisory completion over truncated audit inputs or unverified
            // auditor claims: never a clean ✅ claim (AGENTS.md rule 3).
            let detail = self
                .evidence
                .split(AUDIT_PARTIAL_NOTE)
                .nth(1)
                .map(|d| {
                    let trimmed = d.trim_start();
                    let trimmed = trimmed
                        .strip_prefix('(')
                        .unwrap_or(trimmed)
                        .split("; citations")
                        .next()
                        .unwrap_or("")
                        .trim_end();
                    trimmed.strip_suffix(')').unwrap_or(trimmed).to_string()
                })
                .filter(|d| !d.is_empty());
            match detail {
                Some(detail) => format!(
                    "⚠️ Task completed ({}) — {AUDIT_PARTIAL_NOTE} ({detail})",
                    self.kind.tag()
                ),
                None => format!(
                    "⚠️ Task completed ({}) — {AUDIT_PARTIAL_NOTE}",
                    self.kind.tag()
                ),
            }
        } else if matches!(self.kind, FailureKind::NoChange)
            && self.evidence.contains(PREEXISTING_FAILURE_NOTE)
        {
            // Nothing was changed: checks the model ran that fail with
            // errors the tree already had are findings about the workspace,
            // reported as informational — still never ✅ (0.9.4).
            format!(
                "ℹ️ Completed — no file changes made; checks run during the task fail on the unchanged tree ({PREEXISTING_FAILURE_NOTE}; informational) ({})",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure() && self.evidence.contains(PREEXISTING_FAILURE_NOTE) {
            // The change broke nothing, but a check still fails on the final
            // tree with errors the starting tree already had: not verified
            // green, so no clean ✅ (c24).
            format!(
                "⚠️ Task completed ({}) — {PREEXISTING_FAILURE_NOTE}; not a verified result",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure()
            && self.evidence.contains(CITATIONS_UNVERIFIED_NOTE)
            && !self.evidence.contains(VERIFICATION_FAILED_NOTE)
        {
            // Allowed with an explicit warning: the citation gate stepped
            // aside after its bounded correction rounds — no clean ✅ claim
            // for an answer whose cited evidence does not match the files.
            format!(
                "⚠️ Task completed ({}) — some citations could not be verified; the answer is not fully grounded",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure()
            && self.evidence.contains(CITATIONS_NONE_CHECKABLE_NOTE)
            && !self.evidence.contains(VERIFICATION_FAILED_NOTE)
        {
            // A review/report answer with nothing checkable: completed, but
            // not grounded — say so instead of a clean ✅.
            format!(
                "⚠️ Task completed ({}) — {CITATIONS_NONE_CHECKABLE_NOTE}; the answer was not checked against the files",
                self.kind.tag()
            )
        } else if self.kind.is_nonfailure()
            && self
                .evidence
                .contains(crate::agent::citation_check::CITATIONS_NOT_CHECKED_INFO)
            && !self.evidence.contains(VERIFICATION_FAILED_NOTE)
            && !self.evidence.contains(VERIFICATION_NOT_PERFORMED_NOTE)
        {
            // Nobody asked for citations and the answer has none: stated
            // plainly, not a warning, and not a clean ✅ either (0.9.2).
            format!(
                "ℹ️ Completed ({}) — the answer was not checked against the files (no citations were requested)",
                self.kind.tag()
            )
        } else if self.kind.is_success() && self.evidence.contains(VERIFICATION_NOT_PERFORMED_NOTE)
        {
            // Edits landed, but no check ever ran on them — no clean ✅.
            format!(
                "⚠️ Task completed ({}) — edits landed, but {VERIFICATION_NOT_PERFORMED_NOTE}",
                self.kind.tag()
            )
        } else if self.kind.is_success() {
            format!("✅ Task completed successfully ({})", self.kind.tag())
        } else if matches!(self.kind, FailureKind::NoChange)
            && self.evidence.contains(VERIFICATION_FAILED_NOTE)
        {
            // Read-only deliverable, but its own checks failed: never ✅.
            format!(
                "⚠️ Finished — no file changes made, and verification FAILED ({})",
                self.kind.tag()
            )
        } else if matches!(self.kind, FailureKind::NoChange)
            && self.evidence.contains(VERIFICATION_INFORMATIONAL_NOTE)
        {
            // Read-only deliverable; checks the model ran did not pass, but
            // nothing was changed, so nothing was being verified.
            format!(
                "ℹ️ Completed — no file changes made; checks run during the task did not pass (informational, not a verification failure) ({})",
                self.kind.tag()
            )
        } else if matches!(self.kind, FailureKind::NoChange) {
            // Completed, but made no edits — honest neutral banner, not a
            // "successfully (REAL_EDIT)" claim and not an abort.
            format!("✅ Completed — no file changes made ({})", self.kind.tag())
        } else if matches!(self.kind, FailureKind::RequiredEditMissing) {
            format!(
                "❌ Task incomplete — required file changes were not made ({})",
                self.kind.tag()
            )
        } else if matches!(self.kind, FailureKind::VerificationFailed) {
            format!(
                "❌ Task incomplete — verification failed on the final tree ({})",
                self.kind.tag()
            )
        } else {
            format!("❌ Task aborted ({})", self.kind.tag())
        }
    }
}

/// How `run_execution_loop` terminated, from the caller's perspective.
#[derive(Debug, Clone)]
pub enum RunOutcome {
    /// Agent reached `AgentState::Completed` or returned successfully.
    NaturalCompletion,
    /// Agent transitioned to `AgentState::Failed { reason }`.
    Failed { reason: String },
    /// Loop exited without a terminal state (e.g. iteration ceiling fall-through).
    Partial,
}

/// Count of distinct tool calls the safety checker refused during this run.
/// `recent_failed_tool_attempts` dedups identical (tool, args, kind) attempts,
/// so this counts distinct refused operations, not retries of the same one.
fn safety_blocked_count(agent: &Agent) -> usize {
    agent
        .recent_failed_tool_attempts
        .iter()
        .filter(|attempt| attempt.failure_kind == "safety")
        .count()
}

/// `Some((blocked, window))` when safety refusals dominate the recent
/// tool-failure window — the run could not proceed because the safety checker
/// refused the operations the model attempted. `None` otherwise.
fn safety_blocked_share(agent: &Agent) -> Option<(usize, usize)> {
    let window = agent.recent_failed_tool_attempts.len();
    let blocked = safety_blocked_count(agent);
    (blocked >= 2 && blocked * 2 >= window).then_some((blocked, window))
}

/// Fold the run's credited verification (`Agent::credited_verification_summary`:
/// `(passed, checks)`, `None` = nothing ran) into a natural-completion verdict.
///
/// A non-failure verdict over FAILED verification must not render as a
/// completed task (e2e c40: "verification: failed (1 checks)" printed under
/// "✅ Completed" and exit 0):
/// - `Success` (edits landed) → `VerificationFailed` (failure, non-zero exit).
/// - `NoChange` on a task NOT classified read-only → `VerificationFailed`: the
///   run's own checks failed and nothing was changed to address them.
/// - `NoChange` on a read-only task stays `NoChange` (the report is the
///   deliverable; a failing check is a finding about the workspace). The
///   evidence names the checks as INFORMATIONAL — nothing changed, so no
///   change was verified (0.9.4) — and the banner is ℹ️, not ✅.
///
/// - `Success` with no check at all (`None`) stays `Success` (exit 0) but
///   carries `VERIFICATION_NOT_PERFORMED_NOTE`, so the banner is not ✅.
///
/// Failure verdicts pass through unchanged.
#[cfg(test)]
pub(crate) fn with_verification_verdict(
    base: FailureMode,
    verification: Option<(bool, usize)>,
    read_only: bool,
) -> FailureMode {
    with_verification_and_readback_verdict(base, verification, read_only, false, false)
}

pub(crate) fn with_verification_and_readback_verdict(
    base: FailureMode,
    verification: Option<(bool, usize)>,
    read_only: bool,
    readback_verified: bool,
    readback_satisfies_contract: bool,
) -> FailureMode {
    let checks = match verification {
        Some((false, checks)) => checks,
        Some((true, _)) if base.kind == FailureKind::Success && readback_verified && !read_only => {
            return FailureMode {
                evidence: format!("{}; readback_verified=true", base.evidence),
                ..base
            };
        }
        None if base.kind == FailureKind::Success => {
            if readback_verified {
                if readback_satisfies_contract {
                    return FailureMode {
                        evidence: format!("{}; {READBACK_VERIFIED_NOTE}", base.evidence),
                        ..base
                    };
                }
                return FailureMode {
                    evidence: format!("{}; {READBACK_VERIFIED_NOTE}", base.evidence),
                    ..base
                };
            }
            return FailureMode {
                evidence: format!("{}; {VERIFICATION_NOT_PERFORMED_NOTE}", base.evidence),
                ..base
            };
        }
        _ => return base,
    };
    match base.kind {
        FailureKind::Success => FailureMode {
            kind: FailureKind::VerificationFailed,
            evidence: format!(
                "{}; but {checks} verification check(s) did not pass on the final tree",
                base.evidence
            ),
            advice: "the edits landed but the run's own verification failed — fix the failing check and rerun it to green".to_string(),
            restored_files: base.restored_files,
        },
        FailureKind::NoChange if !read_only => FailureMode {
            kind: FailureKind::VerificationFailed,
            evidence: format!(
                "{}; {checks} verification check(s) failed and nothing was changed to address them",
                base.evidence
            ),
            advice: "the run ended with failing checks and no edits — if the task needed changes, none landed".to_string(),
            restored_files: base.restored_files,
        },
        // Read-only and nothing changed: the checks the model ran are
        // findings about the workspace, not a verification of a change.
        FailureKind::NoChange => FailureMode {
            evidence: format!(
                "{}; {checks} check(s) run during the task {VERIFICATION_INFORMATIONAL_NOTE}",
                base.evidence
            ),
            ..base
        },
        _ => base,
    }
}

/// Fold checks that fail on the final tree only with pre-existing errors into
/// a non-failure verdict's evidence. The kind (and exit status) is unchanged —
/// the change caused no failure — but the banner is never a clean ✅ over a
/// check that still fails (AGENTS.md rule 3), and the evidence names each
/// one. Failure verdicts pass through unchanged.
pub(crate) fn with_preexisting_failures(base: FailureMode, notes: &[String]) -> FailureMode {
    if notes.is_empty() || !base.kind.is_nonfailure() {
        return base;
    }
    FailureMode {
        evidence: format!(
            "{}; {PREEXISTING_FAILURE_NOTE}: {}",
            base.evidence,
            notes.join("; ")
        ),
        ..base
    }
}

/// Fold a requirements audit that could NOT run into a non-failure verdict's
/// evidence (AGENTS.md rule 3). The kind — and so the exit status — is
/// unchanged: the audit is advisory when its infrastructure fails
/// (gateway timeout, side-call cap, unparseable answer). But the banner and
/// every consumer of the evidence must see that it did not run, instead of
/// the clean "completed successfully" of an audited run. Failure verdicts and
/// performed audits pass through unchanged.
pub(crate) fn with_audit_status(
    base: FailureMode,
    audit: Option<&crate::agent::RequirementsAuditStatus>,
) -> FailureMode {
    if !base.kind.is_nonfailure() {
        return base;
    }
    match audit {
        Some(crate::agent::RequirementsAuditStatus::NotPerformed(reason)) => FailureMode {
            evidence: format!("{}; {AUDIT_NOT_PERFORMED_NOTE} ({reason})", base.evidence),
            ..base
        },
        Some(status) if status.open_findings() > 0 => FailureMode {
            evidence: format!(
                "{}; {AUDIT_OPEN_FINDINGS_NOTE} ({})",
                base.evidence,
                status.label()
            ),
            ..base
        },
        Some(status) if status.is_partial() => {
            let reasons = status.partial_reasons();
            let detail = if reasons.is_empty() {
                status.label()
            } else {
                reasons.join("; ")
            };
            FailureMode {
                evidence: format!("{}; {AUDIT_PARTIAL_NOTE} ({detail})", base.evidence),
                ..base
            }
        }
        _ => base,
    }
}

/// The evidence as the text banner shows it: without the citation note that
/// [`with_citation_status`] appends (always last, as `; citations…`). The
/// banner header already names the citation verdict, and the run summary
/// prints the note itself once — the banner repeating it made the same
/// result appear four times at the end of a run (0.9.1). The `evidence`
/// field (JSON result, failure_mode.json, failure hint) keeps the note.
pub(crate) fn banner_evidence(evidence: &str) -> &str {
    match evidence.find("; citations") {
        Some(at) => &evidence[..at],
        None => evidence,
    }
}

/// Fold citations that still could not be verified (after the citation
/// gate's bounded correction rounds) into a non-failure verdict's evidence.
/// Like [`with_audit_status`], the kind — and the exit status — is unchanged,
/// but the banner and every evidence consumer see
/// `citations: N of M could not be verified (W wrong, K not checkable)`
/// (or `citations: none checkable: ...`) instead of a clean pass
/// (AGENTS.md rule 3). Failure verdicts and grounded answers (no
/// `GroundingStatus::warning_note`) pass through unchanged.
pub(crate) fn with_citation_status(
    base: FailureMode,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
) -> FailureMode {
    let note = grounding.and_then(|g| g.warning_note().or_else(|| g.info_note()));
    match note {
        Some(note) if base.kind.is_nonfailure() => FailureMode {
            evidence: format!("{}; {}", base.evidence, note),
            ..base
        },
        _ => base,
    }
}

fn blocked_by_safety_failure(blocked: usize, window: usize) -> FailureMode {
    FailureMode {
        restored_files: Vec::new(),
        kind: FailureKind::BlockedBySafety,
        evidence: format!(
            "safety policy refused {} of the last {} failed tool call(s); the run burned its budget with no way forward",
            blocked, window
        ),
        advice: "the safety checker refused the required operations — adjust the task or the safety configuration (allowed paths/commands); do NOT raise max_iterations or the wall-clock budget".to_string(),
    }
}

fn classify_max_iter_failure(
    mutating: usize,
    progress_guard: usize,
    no_action_consecutive: usize,
    permanently_blocked: usize,
    total_calls: usize,
    final_answer_len: usize,
    safety_blocked: Option<(usize, usize)>,
    read_only: bool,
) -> FailureMode {
    // Order matters: most specific signals first.

    // 0) Safety-blocked: the budget burned because the safety checker refused
    // the required operations — not a timeout/iteration problem.
    if let Some((blocked, window)) = safety_blocked {
        return blocked_by_safety_failure(blocked, window);
    }

    // 1) Prose-only termination.
    if no_action_consecutive >= super::recovery::MAX_NO_ACTION_PROMPTS && mutating == 0 {
        return FailureMode {
            restored_files: Vec::new(),
            kind: FailureKind::NontermProse,
            evidence: format!(
                "{} consecutive prose-only turns; model emitted {}KB of text without tool calls",
                no_action_consecutive,
                final_answer_len / 1024
            ),
            advice: "try a smaller context budget or a stronger quant".to_string(),
        };
    }

    // 2) Read-loop: progress guard fired and no edits ever landed.
    if progress_guard > 0 && mutating == 0 {
        return FailureMode {
            restored_files: Vec::new(),
            kind: FailureKind::ReadLoop,
            evidence: format!(
                "progress guard fired {} time(s); {} read/verify calls but 0 mutating calls",
                progress_guard, total_calls
            ),
            advice: "the model kept reading without editing — name the file to change and the concrete edit it should make"
                .to_string(),
        };
    }

    // 3) Retry-loop: tools were permanently blocked after repeated failures.
    if permanently_blocked >= 1 {
        return FailureMode {
            restored_files: Vec::new(),
            kind: FailureKind::RetryLoop,
            evidence: format!(
                "{} tool call(s) hard-blocked after repeated failures (mutating={}, total={})",
                permanently_blocked, mutating, total_calls
            ),
            advice: "a tool call kept failing — check the tool error in the log and adjust the task inputs, or steer the model away from that operation".to_string(),
        };
    }

    // 4) Fake-complete (caught by gate, not by natural completion). On a
    // read-only task prose output is the deliverable — 0 mutating calls is
    // expected, so fall through to the honest MaxIterations label.
    if !read_only && mutating == 0 && final_answer_len > 0 {
        return FailureMode {
            restored_files: Vec::new(),
            kind: FailureKind::FakeComplete,
            evidence: format!(
                "model produced {}B of final answer text but executed 0 mutating calls",
                final_answer_len
            ),
            advice: "the model said it was done but changed no files — restate the task with the exact file(s) and change required, or confirm whether it was meant to be read-only".to_string(),
        };
    }

    // 5) Otherwise: max iterations with no clear discriminator.
    FailureMode {
        restored_files: Vec::new(),
        kind: FailureKind::MaxIterations,
        evidence: format!(
            "max_iterations reached with {} mutating, {} total tool calls",
            mutating, total_calls
        ),
        advice: "raise max_iterations or split the task into smaller subtasks".to_string(),
    }
}

fn truncate(s: &str, max: usize) -> String {
    // `char_indices()` guarantees we slice at a valid UTF-8 boundary and only
    // walks the string once.
    match s.char_indices().nth(max) {
        Some((idx, _)) => format!("{}…", &s[..idx]),
        None => s.to_string(),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/failure_mode/failure_mode_test.rs"]
mod tests;
