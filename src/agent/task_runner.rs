use anyhow::{Context, Result};
use colored::*;
use tracing::warn;

use super::*;
use crate::orchestration::swarm::{create_dev_swarm, AgentRole, Swarm, SwarmTask};

use super::failure_mode::{FailureKind, FailureMode, RunOutcome};
use super::learning::OutcomeDetail;
use super::tui_events::AgentEvent;

/// Marker delimiters for the per-turn TASK FOCUS overlay stamped onto the
/// leading system prompt by `run_task`. The overlay is per-task, so every
/// run_task call rebuilds it — interactive sessions and queued tasks reuse
/// `self.messages` across calls, and prefixing overlay-on-overlay compounded
/// N copies of the workflow mandate into messages[0] after N turns
/// (interactive context rot). The markers make the overlay self-identifying
/// so the next stamp (or `/clear`) can strip it and rebuild from the clean
/// base, keeping the rendered prompt after N turns identical to after 1,
/// modulo the current overlay's own content.
const FOCUS_OVERLAY_START: &str = "<selfware_focus_overlay>";
const FOCUS_OVERLAY_END: &str = "</selfware_focus_overlay>";

/// Recover the clean base system prompt by dropping the TASK FOCUS overlay a
/// previous turn stamped in. The overlay is always a PREFIX of `content`,
/// wrapped between [`FOCUS_OVERLAY_START`]/[`FOCUS_OVERLAY_END`]; everything
/// after the end marker is the untouched base. Content without the markers
/// passes through unchanged (fresh sessions, resumed pre-marker checkpoints).
pub(super) fn strip_focus_overlay(content: &str) -> String {
    match content.strip_prefix(FOCUS_OVERLAY_START) {
        Some(rest) => match rest.find(FOCUS_OVERLAY_END) {
            Some(end) => rest[end + FOCUS_OVERLAY_END.len()..].to_string(),
            None => content.to_string(),
        },
        None => content.to_string(),
    }
}

/// Rebuild the leading system message for THIS turn: strip any previous
/// overlay, then stamp the current one onto the clean base. An empty overlay
/// leaves exactly the base (and removes a stale overlay from an earlier
/// task). After N turns messages[0] is base + exactly ONE current overlay.
fn stamped_system_message(current: &Message, focus_block: &str) -> Message {
    let base = strip_focus_overlay(current.content.text());
    Message::system(if focus_block.is_empty() {
        base
    } else {
        format!("{FOCUS_OVERLAY_START}{focus_block}{FOCUS_OVERLAY_END}{base}")
    })
}

/// Verification steps for the injected operational plan, derived from the
/// project type's VERIFY/TEST instructions (numbering prefixes stripped). The
/// plan used to hard-code "Run cargo_check"/"Run cargo_test" for every task;
/// on a Python task that steers the model into a cargo invocation that can
/// never pass (finding 1a). Pure so the steering is unit-testable.
fn operational_plan_verification_steps(project_type: super::ProjectType) -> Vec<String> {
    let (verify_step, test_step, _) = super::verification_instructions(project_type);
    // Strip the "3. VERIFY: " / "5. TEST: " numbering prefixes.
    let labelled = |step: &str| -> String {
        step.split_once(": ")
            .map(|(_, rest)| rest)
            .unwrap_or(step)
            .to_string()
    };
    vec![labelled(verify_step), labelled(test_step)]
}

/// Cargo-aware guidance text for the periodic progress injection. Pure: the
/// caller decides `cargo_applies` (a manifest reachable from the task root),
/// this function only renders text.
fn progress_guidance(pct: f64, cargo_applies: bool) -> &'static str {
    if pct < 30.0 {
        "You have plenty of budget remaining. Be thorough — read relevant code, \
         implement carefully, and verify each change."
    } else if pct < 70.0 {
        if cargo_applies {
            "Good progress. Continue implementing and make sure to verify with cargo_check/cargo_test."
        } else {
            "Good progress. Continue implementing and make sure to verify with your project's \
             own test runner (pytest, unittest, npm test, or the project's test command)."
        }
    } else if cargo_applies {
        "You are using most of your budget. Wrap up: ensure all changes compile and tests pass, \
         then provide your final summary."
    } else {
        "You are using most of your budget. Wrap up: ensure your changes work and pass your \
         project's own tests, then provide your final summary."
    }
}

/// Minimum count of accumulated safety denials (blocked/skipped/denied tool
/// outcomes) at which the periodic progress injection stops pushing
/// "keep going / verify" and switches to an honest blocker note (finding D,
/// review item #10). The live /etc/passwd probe was refused correctly 8×
/// while the harness burned 154k tokens / 17 iterations re-injecting
/// positive progress and verification directives against that wall.
const SAFETY_DENIAL_THRESHOLD: usize = 3;

/// Status line for the periodic progress injection. Once safety denials
/// accumulate past [`SAFETY_DENIAL_THRESHOLD`], the "Verification: NOT YET
/// RUN (required before completion)" nudge is itself a push against a wall
/// (verification commands are among the denied tools), so the line names the
/// blocker instead. With zero denials the historical wording is unchanged.
fn progress_injection_status(has_verification: bool, denials: usize) -> String {
    if denials >= SAFETY_DENIAL_THRESHOLD {
        format!("Safety: {denials} tool call(s) denied/blocked — path blocked")
    } else if has_verification {
        "Verification: PASSED".to_string()
    } else {
        "Verification: NOT YET RUN (required before completion)".to_string()
    }
}

/// Honest blocker guidance that replaces the positive-reinforcement bands
/// once safety denials have accumulated. It names the blocker, states that
/// retrying is futile, and offers the two honest exits (different approach,
/// or stop) — it never says "keep going" or pushes verification.
fn denial_blocker_guidance(denials: usize) -> String {
    format!(
        "Tool calls have been denied or blocked {denials} times. This path is not proceeding — \
         retrying the same denied calls will keep failing. Change to a different approach that \
         stays within the allowed operations, or if the denials block the task entirely, stop \
         and report that outcome instead."
    )
}

/// Count operator/safety denials surfaced as skipped tool outcomes in the
/// run's message history: `<tool_result><skipped>…</skipped></tool_result>`
/// (non-native function calling) or `{"skipped": "…"}` (native FC). Those
/// markers are produced ONLY by the confirmation/YOLO denial paths
/// (`tool_dispatch::push_tool_skip_message` — YOLO gate blocks, headless
/// "no operator to confirm" denials, TUI/interactive skips), never by
/// ordinary tool failures, so every match is a denial. The counter is
/// lifetime-of-history rather than per-task: denials stay visible to the
/// model in context, and an aged-out history only delays the threshold.
fn count_safety_denials(messages: &[crate::api::types::Message]) -> usize {
    messages
        .iter()
        .filter(|m| {
            let text = m.content.text();
            (m.role == "user" && text.contains("<tool_result><skipped>"))
                || (m.role == "tool" && text.contains("\"skipped\":"))
        })
        .count()
}

/// The verification directive appended after a synthesized answer's code is
/// auto-written to a file. Project-aware: a Python task must not be told to
/// run `cargo check` (finding 1a).
fn auto_write_verification_directive(cargo_applies: bool) -> &'static str {
    if cargo_applies {
        "Now run cargo check or cargo test to verify."
    } else {
        "Now verify the written file works (the project's compile/syntax check and its \
         test runner, as applicable)."
    }
}

/// Extensions that mark a bare task token as a mentioned file even without a
/// '/'. Root-file blindness: "Create a python script hello.py …" ignored
/// hello.py entirely under the old '/' filter, so no context preloading or
/// target tracking ever saw it.
const MENTIONED_FILE_EXTENSIONS: &[&str] = &[
    ".c", ".cc", ".cpp", ".css", ".go", ".h", ".html", ".java", ".js", ".json", ".md", ".php",
    ".py", ".rb", ".rs", ".sh", ".swift", ".toml", ".ts", ".txt", ".yaml", ".yml",
];

/// Drop trailing punctuation so "hello.py," and "(main.rs)" still resolve to
/// hello.py / main.rs.
fn trim_mention_punctuation(token: &str) -> &str {
    token.trim_end_matches(|c: char| {
        matches!(
            c,
            ',' | ';' | ':' | ')' | ']' | '}' | '"' | '\'' | '`' | '.' | '!' | '?' | '>'
        )
    })
}

/// A task-text token counts as a mentioned file when it (a) looks like a path
/// ("src/lib.rs", "a/b/") — the historical rule, (b) carries a file
/// extension ("hello.py", "main.rs", "Cargo.toml"), or (c) resolves to a real
/// file in the workspace (`std::fs::metadata` against the project root, so
/// bare filenames like "calculator" or "README" surface only when they exist).
fn is_mentioned_file_token(token: &str) -> bool {
    let token = trim_mention_punctuation(token);
    if token.contains('/') && (token.contains('.') || token.ends_with('/')) {
        return true;
    }
    if MENTIONED_FILE_EXTENSIONS
        .iter()
        .any(|ext| token.ends_with(ext))
    {
        return true;
    }
    std::path::Path::new(&super::current_project_root())
        .join(token)
        .is_file()
}

enum PlannedToolExecution {
    NoToolCalls,
    Completed,
    Continued,
    Interrupted,
}

/// Distinguishes fresh task execution from checkpoint resume.
/// Controls minor behavioral differences (event emission, progress display,
/// planning transition label) without duplicating the loop body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopMode {
    NewTask,
    Resume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopSegmentExit {
    Finished,
    AutoContinue,
}

pub(super) fn is_fatal_loop_error(error: &anyhow::Error) -> bool {
    if super::assistant_response::is_terminal_api_client_error(error) {
        return true;
    }
    // Reasoning-budget exhaustion whose bounded step-down retry already ran
    // (or could not run): ErrorRecovery re-sending the step would reopen the
    // same trap at full effort. `retry: None` is still recoverable — the next
    // turn gets its own single step-down retry.
    if crate::errors::reasoning_budget_exhaustion(error).is_some_and(|(_, retry)| retry.is_some()) {
        return true;
    }
    if error.chain().any(|c| {
        c.downcast_ref::<crate::safety::killswitch::KillswitchError>()
            .is_some()
    }) {
        return true;
    }
    if error.chain().any(|c| {
        matches!(
            c.downcast_ref::<crate::errors::SelfwareError>(),
            Some(crate::errors::SelfwareError::Safety(
                crate::errors::SafetyError::KillswitchActive { .. },
            ))
        )
    }) {
        return true;
    }
    let msg = format!("{error:#}");
    msg.contains("READ_LOOP_NO_EDIT")
        || msg.contains("WORKSPACE_STAGNATION")
        || msg.contains("EDIT_FAILURE_LOOP_AFTER_EDIT")
        || msg.contains("VERIFICATION_LOOP_AFTER_EDIT")
        // Repeated fake-complete on a mutation task: the model has demonstrated it
        // will not edit; auto-recovery nudges just multiply the cost (observed 10×).
        || msg.contains("FAKE_COMPLETE_LOOP")
        // NONTERM hard-stop: intended as a terminal abort, but it was neither in
        // this list nor matched by is_no_action_error, so self-healing "recovered"
        // it and retried at the same frozen step ~7× (LOOP-NONTERM-NOTFATAL).
        || msg.contains("NONTERM_PROSE_NO_TOOL")
        // Recovery exhaustion for empty responses: EMPTY_RESPONSE_LOOP already
        // retried once non-streaming; letting the outer runner "recover" and
        // request again just burns the turn budget one empty turn at a time
        // (LOOP-EMPTY-NOTFATAL). Terminal like NONTERM above.
        || msg.contains("EMPTY_RESPONSE_LOOP")
        // Tool-protocol stall: most recent tool-call turns ran nothing because
        // their calls were malformed. Recovery would re-send the same step to
        // the same model (0.8.4 review run: 38 of 53 turns, until SIGTERM).
        || msg.contains(super::protocol_stall::PROTOCOL_STALL_MARKER)
        // The same failure, not attributable to the task's change, kept
        // blocking completion: recovery would only re-send the refused
        // answer (c24: refused until MAX_ITERATIONS).
        || msg.contains(super::preexisting_failure::UNATTRIBUTED_FAILURE_LOOP_MARKER)
}

/// Consecutive context-overflow recoveries (compress + retry) allowed before
/// the run fails with a typed reason. Compression that cannot bring the
/// request under the provider's window will not succeed on a fourth try, and
/// each retry is a billable request the provider rejects.
pub(super) const MAX_CONSECUTIVE_CONTEXT_OVERFLOW_RECOVERIES: u32 = 3;

/// Error-recovery entries allowed IN A ROW (no successful step between
/// them) before the run fails. Ungated hard backstop, independent of the
/// resilience feature and of the per-branch recovery paths.
pub(super) const MAX_CONSECUTIVE_ERROR_RECOVERIES: u32 = 12;

/// Error-recovery entries allowed over the WHOLE run of the execution loop
/// (a task, or one resume of it), successes in between notwithstanding.
///
/// The consecutive counter resets on every successful step, so an
/// error → success → error → … pattern never reached it and was bounded only
/// by `max_iterations` (400 by default): each recovery is a billable
/// re-send. Three times the consecutive cap leaves room for a long run with
/// scattered transient errors while stopping a run that fails every other
/// step.
pub(super) const MAX_RUN_ERROR_RECOVERIES: u32 = 3 * MAX_CONSECUTIVE_ERROR_RECOVERIES;

/// Stop-reason marker for an exhausted error-recovery budget (either cap);
/// `FailureMode::classify` keys `FailureKind::RecoveryExhausted` on it
/// instead of misfiling the stop as MAX_ITERATIONS (or as TIMEOUT when the
/// embedded error text mentions a timeout).
pub(crate) const ERROR_RECOVERY_EXHAUSTED_MARKER: &str = "ERROR_RECOVERY_EXHAUSTED";

/// The two error-recovery bounds of one execution-loop run: consecutive
/// entries (reset by a successful step) and lifetime entries (never reset).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ErrorRecoveryBudget {
    consecutive: u32,
    lifetime: u32,
}

impl ErrorRecoveryBudget {
    /// Count one entry into `ErrorRecovery`. `Some(reason)` when a cap is
    /// reached: the typed stop reason (carrying
    /// [`ERROR_RECOVERY_EXHAUSTED_MARKER`]) names WHICH cap tripped.
    pub(super) fn enter(&mut self, error: &str) -> Option<String> {
        self.consecutive += 1;
        self.lifetime += 1;
        if self.consecutive >= MAX_CONSECUTIVE_ERROR_RECOVERIES {
            return Some(format!(
                "{ERROR_RECOVERY_EXHAUSTED_MARKER}: Error recovery exhausted after {} consecutive attempts: {error}",
                self.consecutive
            ));
        }
        if self.lifetime >= MAX_RUN_ERROR_RECOVERIES {
            return Some(format!(
                "{ERROR_RECOVERY_EXHAUSTED_MARKER}: lifetime error-recovery cap reached ({} recoveries this run, cap {MAX_RUN_ERROR_RECOVERIES}; successful steps in between do not reset it): {error}",
                self.lifetime
            ));
        }
        None
    }

    /// A step succeeded: the consecutive count restarts, the lifetime count
    /// does not.
    pub(super) fn note_progress(&mut self) {
        self.consecutive = 0;
    }

    pub(super) fn consecutive(&self) -> u32 {
        self.consecutive
    }

    pub(super) fn lifetime(&self) -> u32 {
        self.lifetime
    }
}

/// The error text carried into `AgentState::ErrorRecovery`.
///
/// `ErrorRecovery` routes on this string, but `anyhow`'s `Display` shows only
/// the OUTERMOST context layer — a context-window overflow wrapped by
/// `.with_context(..)` (e.g. the streaming→non-streaming fallback) would lose
/// its `Context overflow:` marker and miss the compression recovery. For an
/// overflow anywhere in the chain, lead with the typed cause's text.
pub(super) fn recovery_error_text(error: &anyhow::Error) -> String {
    if crate::errors::is_context_overflow_error(error) {
        for cause in error.chain() {
            match crate::errors::as_api_error(cause) {
                Some(overflow @ crate::errors::ApiError::ContextOverflow(_)) => {
                    return overflow.to_string();
                }
                Some(crate::errors::ApiError::HttpStatus { .. }) => {
                    return format!("Context overflow: {cause}");
                }
                _ => {}
            }
        }
    }
    error.to_string()
}

/// Suffix the run summary puts on a file the failed run rolled back.
pub(super) const RESTORED_FILE_NOTE: &str = "(restored to best snapshot)";

/// Sorted "files changed" list with every file the best-snapshot restore
/// rolled back marked as such. A restored file is not silently listed as a
/// change: its edits since the last green verification were undone. A
/// restored path the tracker did not list is still named.
pub(super) fn annotate_restored_files(mut files: Vec<String>, restored: &[String]) -> Vec<String> {
    let same = |a: &str, b: &str| {
        let (a, b) = (std::path::Path::new(a), std::path::Path::new(b));
        a == b || a.ends_with(b) || b.ends_with(a)
    };
    for r in restored {
        match files.iter_mut().find(|f| same(f, r)) {
            Some(f) => *f = format!("{f} {RESTORED_FILE_NOTE}"),
            None => files.push(format!("{r} {RESTORED_FILE_NOTE}")),
        }
    }
    files.sort();
    files
}

/// The gate's contribution to the credited verdict, counting only checks
/// that actually RAN. A not-run check (missing tool, unconfigured stage) earns
/// no credit, so a report where nothing could run is no gate evidence at all
/// (`None`) rather than "verification: passed (n checks)" (AGENTS.md rule 3).
pub(super) fn gate_verdict_from_checks_that_ran(
    report: &crate::testing::verification::VerificationReport,
) -> Option<(bool, usize)> {
    let ran = report.checks.iter().filter(|c| !c.not_run).count();
    (ran > 0).then_some((report.overall_passed, ran))
}

/// Combine the verification evidence into the run summary's
/// `(overall passed, check count)` — see
/// [`Agent::credited_verification_summary`]. `None` only when nothing ran.
pub(super) fn credited_verification_verdict(
    gate: Option<(bool, usize)>,
    tool_passes: usize,
    tool_failures: usize,
    pass_covers_current_tree: bool,
    blocking_failure: bool,
) -> Option<(bool, usize)> {
    let tool_checks = tool_passes + tool_failures;
    if gate.is_none() && tool_checks == 0 {
        return None;
    }
    let gate_passed = gate.is_none_or(|(passed, _)| passed);
    let tools_passed = tool_checks == 0 || (tool_passes > 0 && pass_covers_current_tree);
    let checks = gate.map_or(0, |(_, n)| n) + tool_checks;
    Some((gate_passed && tools_passed && !blocking_failure, checks))
}

/// Turn a loop that returned `Ok` under a FAILURE verdict into a typed error.
///
/// Natural-completion and partial exits return `Ok(())` after classifying the
/// run. When that classification is a failure (FakeComplete,
/// RequiredEditMissing, MaxIterations, ...), reporting `Ok` rendered
/// "outcome: completed" and exit 0 for a task that did not get done
/// (AGENTS.md rule 3). Non-failure verdicts (`Success`, `NoChange`) and
/// existing errors pass through unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NaturalProgressAction {
    FinishAll,
    CompleteCurrentPhase,
    None,
}

pub(super) fn failure_verdict_as_error(
    result: Result<()>,
    verdict: Option<&FailureMode>,
) -> Result<()> {
    match (result, verdict) {
        (Ok(()), Some(fm)) if !fm.kind.is_nonfailure() => {
            Err(crate::errors::AgentError::TaskFailed {
                message: format!("task incomplete ({}): {}", fm.kind.tag(), fm.evidence),
            }
            .into())
        }
        (result, _) => result,
    }
}

/// True when an `ErrorRecovery` error string is a context-window overflow
/// (the typed `ApiError::ContextOverflow` display, or the client's
/// pre-flight `CONTEXT OVERFLOW` log wording).
pub(super) fn is_context_overflow_text(error: &str) -> bool {
    error.contains("CONTEXT OVERFLOW") || error.contains("Context overflow")
}

/// Outcome of the completion-time requirements audit for this run — the
/// one completion gate that depends on a model call. `None` on the agent
/// means the audit did not apply (read-only task, short instruction, or it
/// never reached completion).
///
/// Honest status (AGENTS.md rule 3): an audit that could not run — gateway
/// timeout, side-call cap, unparseable answer — used to fail open silently,
/// and the run summary then read "completed, verification passed" as if the
/// audit had looked at the work (kvstore_nat, 2026-09-24). Completion is
/// still allowed when the audit INFRASTRUCTURE fails (the audit is advisory
/// on infra failure), but the failure is named on stdout, in stream-json
/// and in the run summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequirementsAuditStatus {
    /// The auditor answered over complete inputs; the verdict label (`ALL ADDRESSED`, …).
    Performed(String),
    /// The audit applied but produced no verdict; the reason.
    NotPerformed(String),
    /// The auditor answered, but inputs (`instruction`, `summary`, or `evidence`)
    /// were truncated or findings were marked `[UNVERIFIED]`: advisory completion
    /// is allowed, while clean `✅` is withheld (`AGENTS.md` Rule 3).
    Partial {
        verdict: String,
        reasons: Vec<String>,
    },
    /// The auditor answered with blocking findings that went into the audit
    /// ledger. `verdict` is the auditor's INITIAL label; the counts are the
    /// ledger's FINAL state, so the run summary never shows a stale
    /// `UNADDRESSED(n)` after the gate accepted the closures (N3).
    FindingsLedger {
        verdict: String,
        resolved: usize,
        wontfix: usize,
        open: usize,
    },
}

impl RequirementsAuditStatus {
    /// One-line label for the run summary / structured result.
    pub fn label(&self) -> String {
        match self {
            RequirementsAuditStatus::Performed(verdict) => verdict.clone(),
            RequirementsAuditStatus::NotPerformed(reason) => {
                format!("NOT PERFORMED — {reason}")
            }
            RequirementsAuditStatus::Partial { verdict, reasons } => {
                if reasons.is_empty() {
                    format!("{verdict} (PARTIAL)")
                } else {
                    format!("{verdict} (PARTIAL — {})", reasons.join("; "))
                }
            }
            RequirementsAuditStatus::FindingsLedger {
                verdict,
                resolved,
                wontfix,
                open,
            } => {
                let total = resolved + wontfix + open;
                if *open == 0 {
                    format!(
                        "all {total} finding(s) closed ({resolved} RESOLVED, {wontfix} WONTFIX; initial verdict: {verdict})"
                    )
                } else {
                    format!(
                        "{open} of {total} finding(s) still OPEN ({resolved} RESOLVED, {wontfix} WONTFIX; initial verdict: {verdict})"
                    )
                }
            }
        }
    }

    /// Audit findings the ledger still holds open at the end of the run
    /// (the ledger steps aside after repeated rejections).
    pub fn open_findings(&self) -> usize {
        match self {
            RequirementsAuditStatus::FindingsLedger { open, .. } => *open,
            _ => 0,
        }
    }

    pub fn is_not_performed(&self) -> bool {
        matches!(self, RequirementsAuditStatus::NotPerformed(_))
    }

    pub fn is_partial(&self) -> bool {
        matches!(self, RequirementsAuditStatus::Partial { .. })
    }

    pub fn partial_reasons(&self) -> &[String] {
        match self {
            RequirementsAuditStatus::Partial { reasons, .. } => reasons.as_slice(),
            _ => &[],
        }
    }
}

/// Human-facing end-of-run summary (headless text mode). Every field comes
/// from tracked run state — no invented numbers (AGENTS.md rule 3): token
/// and cost totals are the API-usage accumulators, files changed is the
/// file tracker's written/edited set, verification is the gate's last
/// report or an honest `None` ("not performed").
#[derive(Debug, Clone)]
pub struct RunSummary {
    /// Iterations consumed (loop counter after the final turn).
    pub iterations: usize,
    /// Agent-loop turns executed (one per `step_started` event) — the
    /// headless result's `num_turns`. Can exceed `iterations`: the planning
    /// turn's tool batch runs without consuming an iteration slot.
    pub turns: usize,
    /// The iteration cap, including any adaptive extension.
    pub max_iterations: usize,
    /// At least one adaptive budget extension fired this run.
    pub budget_extended: bool,
    /// Files written/edited by the agent this run, sorted.
    pub files_changed: Vec<String>,
    /// (overall passed, check count) from the verification gate's last
    /// report; `None` when no verification ran.
    pub verification: Option<(bool, usize)>,
    /// Names of the verification checks that actually ran (gate check types
    /// and the verification commands the run executed), in order, deduped.
    /// A bare "passed (N checks)" named nothing (UX field test, 0.9.0).
    pub verification_checks: Vec<String>,
    /// A read-only task that changed no file: `verification` describes
    /// checks the model ran about the workspace, not a verification of a
    /// change — rendered as informational, never "verification FAILED".
    pub verification_informational: bool,
    /// Checks that fail on the final tree with errors that were ALL already
    /// reported on the tree the task started from — one line each
    /// ("`cargo check`: failing before the task too (pre-existing: …) — not
    /// caused by this change"). Non-empty means the result is NOT verified
    /// green, whatever `verification` says about the change itself.
    pub preexisting_failures: Vec<String>,
    /// Vision tool calls this run as (succeeded, failed); `None` when no
    /// vision tool ran. All-failed means no image was actually seen.
    pub vision_calls: Option<(usize, usize)>,
    /// Total API tokens consumed (input + output).
    pub total_tokens: usize,
    /// Known USD charges; may be incomplete when providers omit billing.
    pub cost_usd: Option<f64>,
    /// Every attempt's cost is known and no legacy/estimated usage lacks provenance.
    pub cost_complete: bool,
    /// Requests in this segment that did not report a provider cost.
    pub unmetered_attempts: usize,
    /// Measured per-call LLM wall-time stats for the run; `None` when no
    /// call was timed. Makes "the model, not the harness, ate the clock"
    /// visible instead of implied (2026-09-22 e2e: ~99% of long-task wall
    /// time was model latency, with multi-minute zero-content calls).
    pub call_latency: Option<crate::api::usage::CallLatencyStats>,
    /// Completion-time requirements audit outcome; `None` when the audit did
    /// not apply to this run.
    pub requirements_audit: Option<RequirementsAuditStatus>,
    /// Deterministic citation check of the final answer (and written
    /// deliverables); `None` when nothing was checked.
    pub grounding: Option<super::citation_check::GroundingStatus>,
    /// Failed summary calls after which context summaries were disabled
    /// for the rest of the task; `None` when they were not disabled.
    pub context_summaries_disabled_after: Option<usize>,
    /// Failed reflection side calls after which periodic reflection was
    /// disabled for the rest of the task; `None` when it was not.
    pub reflection_disabled_after: Option<usize>,
    /// Failed synthesis side calls after which answer synthesis was
    /// disabled for the rest of the task; `None` when it was not.
    pub synthesis_disabled_after: Option<usize>,
    /// The hard budgets this run was held to (`[agent] max_budget_tokens`,
    /// `max_wall_secs`, `max_cost_usd`); all `None` by default, when the
    /// iteration cap is the only bound.
    pub budgets: RunBudgets,
    /// The loop counter reached the (possibly extended) iteration cap.
    pub hit_iteration_cap: bool,
    /// Resource teardown line ("resources: N released, M leaked (…)");
    /// `None` when the task owned no containers/processes/sessions.
    pub resources: Option<String>,
    /// Measured time the task spent paused between steps in this run
    /// segment (Tasks pane); not counted against the wall-clock budget.
    /// `None` when it was never paused.
    pub paused: Option<std::time::Duration>,
    /// The task description as edited mid-run, with the original; `None`
    /// when it was not edited.
    pub edited_task: Option<crate::lifecycle::control::EditedDescription>,
    /// Outcome clause for a run that stopped without a final answer while
    /// its work was verified and unchanged ("the work was done and verified
    /// at turn N … but no final answer was given"); `None` otherwise.
    pub finish_stall_outcome: Option<String>,
    /// What the finish-stall handling did (directive, refusals, withheld
    /// budget extension); `None` when it never engaged.
    pub finish_stall_detail: Option<String>,
    /// Done-checks this run ("done-check: N asked (…); verified DONE at
    /// turn X …"); `None` when none ran.
    pub done_check: Option<String>,
    /// Review coverage (inventory line, files/lines read of the relevant
    /// set, what was not read); `None` when the task was not a code review.
    pub review_coverage: Option<super::ReviewCoverageReport>,
    /// Main turns per workload kind with the quota each ran under, one line
    /// per kind that ran ("mechanical: 41 turns, 5,210 completion tokens —
    /// thinking off, max_tokens 8192"), then any profile quota an explicit
    /// setting overrode ("! ..."). Empty when no workload quota is set.
    pub workloads: Vec<String>,
    /// OpenRouter-equivalent dollar value saved breakdown and average token speed
    /// (`tok/s`) when tokens were consumed.
    pub openrouter_savings: Option<String>,
}

/// The hard run budgets in force, as configured (`None` = not set; a
/// configured `0` is treated as unset, exactly as `enforce_hard_budgets`
/// treats it).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RunBudgets {
    pub max_budget_tokens: Option<usize>,
    pub max_wall_secs: Option<u64>,
    pub max_cost_usd: Option<f64>,
}

impl RunBudgets {
    pub(crate) fn from_config(agent: &crate::config::AgentConfig) -> Self {
        Self {
            max_budget_tokens: agent.max_budget_tokens.filter(|&b| b > 0),
            max_wall_secs: agent.max_wall_secs.filter(|&s| s > 0),
            max_cost_usd: agent.max_cost_usd.filter(|&c| c > 0.0),
        }
    }
}

/// A logged tool call that counts toward the run's credited verification: a
/// verification-shaped call that actually ran a check. A failed call that ran
/// nothing (shell 126/127, a runner the interpreter could not start) is
/// neither a pass nor a failure (`tool_dispatch::verification_call_ran_nothing`).
fn counts_as_verification(tc: &crate::session::checkpoint::ToolCallLog) -> bool {
    super::tool_dispatch::tool_call_is_verification(&tc.tool_name, &tc.arguments)
        && (tc.success
            || !tc.result.as_deref().is_some_and(|r| {
                super::tool_dispatch::verification_call_ran_nothing(&tc.tool_name, &tc.arguments, r)
            }))
}

impl Agent {
    /// Snapshot the run state for the end-of-run summary.
    pub fn run_summary(&self) -> RunSummary {
        let files: Vec<String> = self.file_tracker.stale_files.iter().cloned().collect();
        let restored: &[String] = self
            .last_run_failure_mode
            .as_ref()
            .map(|fm| fm.restored_files.as_slice())
            .unwrap_or(&[]);
        let files_changed = annotate_restored_files(files, restored);
        let task_usage = self.current_task_usage();
        RunSummary {
            iterations: self.loop_control.current_iteration(),
            turns: self.loop_control.turns_run(),
            max_iterations: self.loop_control.max_iterations(),
            budget_extended: self.loop_control.extension_was_used(),
            files_changed,
            verification: self.credited_verification_summary(),
            verification_checks: self.verification_check_names(),
            verification_informational: self.current_task_is_read_only() && self.made_no_edits(),
            preexisting_failures: self.preexisting_failure_notes(),
            vision_calls: self.vision_call_outcomes(),
            total_tokens: task_usage.total_tokens,
            cost_usd: task_usage.cost_usd,
            cost_complete: task_usage.cost_complete,
            unmetered_attempts: task_usage.unmetered_attempts,
            call_latency: {
                let stats = self.client.call_latency_stats();
                (stats.call_count > 0).then_some(stats)
            },
            requirements_audit: self.requirements_audit_status(),
            grounding: self.grounding_status(),
            context_summaries_disabled_after: self
                .compressor
                .summaries_disabled()
                .then(|| self.compressor.summary_failures()),
            reflection_disabled_after: (self.reflection_failures
                >= super::MAX_SIDE_CALL_FAILURES_PER_TASK)
                .then_some(self.reflection_failures),
            synthesis_disabled_after: (self.synthesis_failures
                >= super::MAX_SIDE_CALL_FAILURES_PER_TASK)
                .then_some(self.synthesis_failures),
            budgets: RunBudgets::from_config(&self.config.agent),
            hit_iteration_cap: self.loop_control.current_iteration()
                >= self.loop_control.max_iterations(),
            resources: self.resource_teardown.as_ref().map(|o| o.summary.clone()),
            paused: (!self.task_paused().is_zero()).then(|| self.task_paused()),
            edited_task: self.edited_task_description(),
            finish_stall_outcome: self.finish_stall.outcome_clause(),
            finish_stall_detail: self.finish_stall.summary_detail(),
            done_check: self.done_check.summary_line(),
            review_coverage: self.review_coverage(),
            workloads: self.workload_summary_lines(),
            openrouter_savings: self
                .current_openrouter_savings(&task_usage)
                .map(|s| s.summary_line()),
        }
    }

    /// Run-summary lines for the per-workload quotas: only when a quota is
    /// configured (or a profile quota was overridden), so runs without a
    /// table print nothing new.
    fn workload_summary_lines(&self) -> Vec<String> {
        let workloads = &self.config.workloads;
        if workloads.is_empty() && self.config.workload_overrides.is_empty() {
            return Vec::new();
        }
        let mut lines: Vec<String> = self
            .workload_turns
            .rows
            .iter()
            .map(|(kind, turns, tokens)| {
                let q = workloads.get(*kind);
                let thinking = match q.enable_thinking {
                    Some(true) => "thinking on",
                    Some(false) => "thinking off",
                    None => "thinking as configured",
                };
                let max_tokens = q.max_tokens.unwrap_or(self.config.max_tokens);
                let noun = if *turns == 1 { "turn" } else { "turns" };
                let escalated = match self.workload_turns.escalations(*kind) {
                    0 => String::new(),
                    n => format!(" ({n} re-asked as synthesis: no tool call with thinking off)"),
                };
                format!(
                    "{kind}: {turns} {noun}, {tokens} completion tokens — {thinking}, \
                     max_tokens {max_tokens}{escalated}"
                )
            })
            .collect();
        lines.extend(
            self.config
                .workload_overrides
                .iter()
                .map(|note| format!("! {note}")),
        );
        lines
    }

    /// The current task's measured usage: the per-task accumulators plus
    /// the API ledger's not-yet-synced delta. `run_summary` and the session
    /// totals both read this, so they cannot disagree.
    pub(crate) fn current_task_usage(&self) -> super::session_usage::TaskUsage {
        let pending = self.client.pending_usage();
        let (cost_complete, unmetered_attempts) = self.client.cost_accounting_status();
        let cost = self.cumulative_cost_usd + pending.cost.unwrap_or(0.0);
        super::session_usage::TaskUsage {
            prompt_tokens: self
                .cumulative_token_usage
                .input
                .saturating_add(pending.prompt_tokens),
            completion_tokens: self
                .cumulative_token_usage
                .output
                .saturating_add(pending.completion_tokens),
            total_tokens: self
                .cumulative_token_usage
                .total
                .saturating_add(pending.total_tokens),
            cost_usd: (cost > 0.0 || (cost_complete && !self.client.usage_attempts().is_empty()))
                .then_some(cost),
            cost_complete,
            unmetered_attempts,
        }
    }

    /// True when any LLM call in the current task contributed tokenizer
    /// fallback estimates instead of complete provider-reported token counts.
    pub(crate) fn current_task_has_estimated_fallback(&self) -> bool {
        let agent_key = std::sync::Arc::as_ptr(&self.esc_paused) as usize;
        super::session_usage::agent_task_has_estimated_fallback(agent_key)
            || self.client.usage_attempts().iter().any(|a| {
                a.estimated_usage.as_ref().is_some_and(|e| {
                    e.prompt_tokens > 0 || e.completion_tokens > 0 || e.total_tokens > 0
                })
            })
    }

    /// Session-wide usage: every finished task plus the current one.
    pub(crate) fn session_usage(&self) -> super::session_usage::SessionUsage {
        self.session_usage_prior.with_task_estimated(
            &self.current_task_usage(),
            self.current_task_has_estimated_fallback(),
        )
    }

    /// OpenRouter-equivalent dollar value saved and token speed (`tok/s`) for
    /// the current task, or `None` unless the model is in the explicit reference
    /// pricing table AND completed provider usage receipts reported `cached_tokens > 0`.
    pub(crate) fn current_openrouter_savings(
        &self,
        task_usage: &super::session_usage::TaskUsage,
    ) -> Option<super::session_usage::OpenRouterSavings> {
        if task_usage.prompt_tokens == 0 && task_usage.completion_tokens == 0 {
            return None;
        }
        let shapes = self.client.call_shapes();
        let attempts = self.client.usage_attempts();
        let (cached, tok_per_sec) =
            super::session_usage::measure_cache_and_speed(&shapes, &attempts);
        if cached == 0 {
            return None;
        }
        super::session_usage::OpenRouterSavings::compute(
            &self.config.model,
            task_usage.prompt_tokens,
            cached,
            task_usage.completion_tokens,
            task_usage.cost_usd,
            tok_per_sec,
        )
    }

    /// OpenRouter-equivalent dollar value saved and token speed (`tok/s`) across
    /// the interactive session, or `None` unless the model is in the explicit
    /// reference pricing table AND completed provider usage receipts reported `cached_tokens > 0`.
    pub(crate) fn session_openrouter_savings(
        &self,
    ) -> Option<super::session_usage::OpenRouterSavings> {
        let usage = self.session_usage();
        if usage.prompt_tokens == 0 && usage.completion_tokens == 0 {
            return None;
        }
        let shapes = self.client.call_shapes();
        let attempts = self.client.usage_attempts();
        let (cached, tok_per_sec) =
            super::session_usage::measure_cache_and_speed(&shapes, &attempts);
        if cached == 0 {
            return None;
        }
        super::session_usage::OpenRouterSavings::compute(
            &self.config.model,
            usage.prompt_tokens,
            cached,
            usage.completion_tokens,
            usage.cost_usd,
            tok_per_sec,
        )
    }

    /// Main-loop share of `session_usage` (provider-reported).
    pub(crate) fn session_main_loop_tokens(&self) -> u64 {
        self.session_main_loop_tokens
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The completion-time requirements audit's outcome for this task.
    /// Reflects the FINAL audit-ledger state, not the verdict as first
    /// recorded (N3).
    pub fn requirements_audit_status(&self) -> Option<RequirementsAuditStatus> {
        let recorded = self
            .requirements_audit_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let findings = self
            .audit_findings
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        super::verification::final_requirements_audit_status(recorded, &findings)
    }

    /// The run summary's `verification:` value, built from the SAME evidence
    /// the completion gate credits — not only the dedicated gate report.
    ///
    /// Previously this read `verification_gate.last_results()` alone, so a
    /// run whose gate credited a shell `cargo test` said "verification: not
    /// performed". Sources:
    /// - the verification gate's last report, when one ran during THIS task
    ///   (a stale failing one is re-run on the final tree before the verdict:
    ///   [`Agent::recheck_stale_post_edit_failure`]),
    /// - every verification-shaped tool call in the checkpoint
    ///   (`tool_call_is_verification`: `cargo_test`, shell `cargo test`,
    ///   `pytest`, ...), passing or failing,
    /// - the gate's freshness ledger: a pass only counts when it covers the
    ///   current mutation sequence, and an outstanding in-scope failure
    ///   (`verification_failures.blocking`), or a model-run failure that
    ///   predates the latest edit and was never re-run
    ///   (`verification_failures.stale_unresolved`), makes the result failed.
    ///
    /// A gate report that PASSED at an earlier revision, with no later
    /// credited pass covering the final tree, is not credited at all (it is
    /// re-run on the final tree first: [`Agent::recheck_stale_post_edit_pass`]).
    ///
    /// Returns `None` ("not performed") when no creditable check ran (nothing
    /// ran, or only an uncovered stale gate pass). A model-run pass
    /// that edits have since outdated is reported as NOT passed: rendering
    /// green for a check that does not cover the final tree would claim a
    /// verification that was not performed on it (AGENTS.md rule 3).
    /// Names of the checks behind [`Self::credited_verification_summary`]:
    /// the gate's checks that ran (not-run ones earn nothing and are not
    /// named), then each verification command the run executed. A shell
    /// command is shown shortened in backticks.
    ///
    /// Every counted check is named: a name that occurs more than once is
    /// rendered `name ×n`, so the names always add up to the count in
    /// [`Self::credited_verification_summary`] (0.9.2 validation: "5 checks"
    /// listed 4 names because the two `type_check` runs were deduplicated).
    pub(super) fn verification_check_names(&self) -> Vec<String> {
        let mut counted: Vec<(String, usize)> = Vec::new();
        let mut push = |name: String| match counted.iter_mut().find(|(n, _)| *n == name) {
            Some((_, times)) => *times += 1,
            None => counted.push((name, 1)),
        };
        if let Some(report) = self.credited_gate_report() {
            for check in report.checks.iter().filter(|c| !c.not_run) {
                push(check.check_type.as_str().to_string());
            }
        }
        if let Some(cp) = self.current_checkpoint.as_ref() {
            for tc in cp.tool_calls.iter().filter(|tc| counts_as_verification(tc)) {
                let command = serde_json::from_str::<serde_json::Value>(&tc.arguments)
                    .ok()
                    .and_then(|v| v.get("command").and_then(|c| c.as_str()).map(str::to_owned));
                push(match command {
                    Some(cmd) => {
                        let cmd = cmd.trim();
                        let short: String = cmd.chars().take(40).collect();
                        if cmd.chars().count() > 40 {
                            format!("`{short}…`")
                        } else {
                            format!("`{short}`")
                        }
                    }
                    None => tc.tool_name.clone(),
                });
            }
        }
        counted
            .into_iter()
            .map(|(name, times)| {
                if times > 1 {
                    format!("{name} ×{times}")
                } else {
                    name
                }
            })
            .collect()
    }

    /// (succeeded, failed) vision tool calls this run, from the checkpoint's
    /// tool log; `None` when no vision tool ran.
    pub(super) fn vision_call_outcomes(&self) -> Option<(usize, usize)> {
        let cp = self.current_checkpoint.as_ref()?;
        let (ok, failed) = cp
            .tool_calls
            .iter()
            .filter(|tc| tc.tool_name.starts_with("vision_"))
            .fold((0usize, 0usize), |(ok, failed), tc| {
                if tc.success {
                    (ok + 1, failed)
                } else {
                    (ok, failed + 1)
                }
            });
        (ok + failed > 0).then_some((ok, failed))
    }

    pub(super) fn credited_verification_summary(&self) -> Option<(bool, usize)> {
        let (tool_passes, tool_failures) = self
            .current_checkpoint
            .as_ref()
            .map(|cp| {
                cp.tool_calls
                    .iter()
                    .filter(|tc| counts_as_verification(tc))
                    .fold((0usize, 0usize), |(pass, fail), tc| {
                        if tc.success {
                            (pass + 1, fail)
                        } else {
                            (pass, fail + 1)
                        }
                    })
            })
            .unwrap_or((0, 0));
        // A gate PASS taken before the tree moved on, with nothing covering
        // the final tree, is not credited (`credited_gate_report`): with no
        // other check this reads "not performed", never "passed".
        let task_root = self.verification_task_root();
        let preexisting = self
            .verification_failures
            .preexisting(&task_root, self.mutation_sequence);
        // A failing gate check whose errors were all already there before the
        // task (its ledger record is attributed PreExisting) does not count
        // against the change. It is reported as pre-existing
        // (`preexisting_failure_notes`), never as a pass.
        let gate = self.credited_gate_report().and_then(|report| {
            gate_verdict_from_checks_that_ran(report).map(|(passed, n)| {
                let any_not_run = report.checks.iter().any(|c| c.not_run);
                let mut ran_failed = report
                    .checks
                    .iter()
                    .filter(|c| !c.not_run && !c.passed)
                    .peekable();
                let only_preexisting_failed = !any_not_run
                    && ran_failed.peek().is_some()
                    && ran_failed.all(|c| {
                        let id = format!("gate:{}", c.check_type.as_str());
                        preexisting.iter().any(|r| r.check_id == id)
                    });
                (passed || only_preexisting_failed, n)
            })
        });
        // A model-run failure the edits have outdated, with no pass of the
        // same check since, fails the verdict too: it is not known to be
        // fixed, and the summary names the failed command in its count.
        let blocking = self
            .verification_failures
            .blocking(&task_root, self.mutation_sequence)
            .is_some()
            || (self.has_code_affecting_mutation()
                && self
                    .verification_failures
                    .stale_unresolved(&task_root, self.mutation_sequence)
                    .is_some());
        let verdict = credited_verification_verdict(
            gate,
            tool_passes,
            tool_failures,
            // Same freshness the completion gate uses: a counter-fresh pass, or an
            // accepted-with-proof authoritative pass followed only by doc writes.
            self.verification_pass_covers_current_tree(),
            blocking,
        );
        // A check that ran on the final tree and reported only errors that
        // were already there covers that tree the way the completion gate
        // accepts it: no failure is attributable to the change. The summary
        // and banner still say "failing before the task too", never ✅.
        match verdict {
            Some((false, n))
                if !preexisting.is_empty()
                    && !blocking
                    && gate.is_none_or(|(passed, _)| passed) =>
            {
                Some((true, n))
            }
            other => other,
        }
    }

    /// True when the iteration cap tripped on a run whose edits are covered
    /// by a GREEN verification: at least one mutation, the most recent
    /// verification-shaped tool call passed, no mutation happened after the
    /// last credited pass, and the run summary's credited verification is a
    /// pass. Only then may the cap stop hand over to the completion gate
    /// instead of hard-failing (see the `Failed` arm of the execution loop).
    pub(super) fn cap_hit_with_fresh_green_verification(&self) -> bool {
        if self.mutation_sequence == 0
            || self.last_successful_verification_mutation_sequence < self.mutation_sequence
        {
            return false;
        }
        let last_verification_passed = self
            .current_checkpoint
            .as_ref()
            .and_then(|cp| {
                cp.tool_calls.iter().rev().find(|tc| {
                    super::tool_dispatch::tool_call_is_verification(&tc.tool_name, &tc.arguments)
                })
            })
            .is_some_and(|tc| tc.success);
        last_verification_passed && matches!(self.credited_verification_summary(), Some((true, _)))
    }

    /// Restore the best (last-green) snapshot after a failed run, VISIBLY.
    ///
    /// The restore used to log at `info!` only, while the run summary kept
    /// listing the rolled-back file under "files changed". Now it emits a
    /// `TurnDecision { decision: "best_snapshot_restore" }` progress event,
    /// prints a line, and records the restored files on the run's verdict so
    /// the summary names them as restored.
    pub(super) async fn restore_best_snapshot_after_failure(&mut self) {
        let paths = self.written_paths();
        // Resolve identities BEFORE restoring: a restore can delete a file
        // the run created, and only tracked identities are ever restored.
        let tracked: std::collections::HashSet<std::path::PathBuf> =
            self.best_snapshot.tracked_paths().into_iter().collect();
        let candidates: Vec<(std::path::PathBuf, Option<std::path::PathBuf>)> = paths
            .iter()
            .filter_map(|p| {
                let identity = super::best_snapshot::AgentSnapshot::identity(p).ok();
                identity
                    .as_ref()
                    .is_some_and(|id| tracked.contains(id))
                    .then(|| (p.clone(), identity))
            })
            .collect();
        // Files already byte-identical to the snapshot (the run failed on
        // the verified state itself, e.g. a finish stall at the cap) are not
        // "restored": nothing is written and the summary does not say so.
        let (unchanged, candidates): (Vec<_>, Vec<_>) = candidates
            .into_iter()
            .partition(|(path, _)| self.best_snapshot.already_matches(path));
        let outcome = self.best_snapshot.restore_written(&paths);
        let error_text = outcome.as_ref().err().map(ToString::to_string);
        if !unchanged.is_empty() {
            let mut shown: Vec<String> = unchanged
                .iter()
                .map(|(path, _)| path.display().to_string())
                .collect();
            shown.sort();
            shown.dedup();
            let detail = format!(
                "best (last-green) snapshot: nothing to restore for {} file(s) already in the verified state: {}",
                shown.len(),
                shown.join(", ")
            );
            info!("{detail}");
            cli_println!("↩ {detail}");
        }
        let mut restored: Vec<String> = Vec::new();
        for (path, identity) in candidates {
            let failed = error_text.as_deref().is_some_and(|text| {
                text.contains(&path.display().to_string())
                    || identity
                        .as_ref()
                        .is_some_and(|id| text.contains(&id.display().to_string()))
            });
            let shown = path.display().to_string();
            if !failed && !restored.contains(&shown) {
                restored.push(shown);
            }
        }
        restored.sort();

        if !restored.is_empty() {
            let detail = format!(
                "restored {} file(s) to the best (last-green) snapshot after the failed run: {}",
                restored.len(),
                restored.join(", ")
            );
            warn!("{detail}");
            cli_println!("↩ {detail}");
            self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                decision: "best_snapshot_restore".to_string(),
                detail,
            });
        }
        if let Some(text) = &error_text {
            let detail = format!("best snapshot restore incomplete: {text}");
            warn!("{detail}");
            cli_println!("⚠ {detail}");
            self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                decision: "best_snapshot_restore_failed".to_string(),
                detail,
            });
        }
        if restored.is_empty() {
            return;
        }
        if let Some(fm) = self.last_run_failure_mode.as_mut() {
            fm.restored_files = restored;
            // The verdict artifact was written before the restore; rewrite it
            // so failure_mode.json also names what was rolled back.
            let fm = fm.clone();
            if let Some(dir) = self.failure_mode_artifact_dir() {
                if let Err(e) = fm.write_artifact(&dir).await {
                    warn!("Failed to rewrite failure_mode.json after restore: {e}");
                }
            }
        }
    }

    fn set_loop_state(&mut self, state: AgentState) -> Result<()> {
        self.loop_control.transition_to(state)?;
        self.lifecycle_note_loop_state();
        Ok(())
    }

    fn transition_from_planning_to_executing(&mut self) -> Result<()> {
        self.cognitive_state.set_phase(CyclePhase::Do);
        self.set_loop_state(AgentState::Executing { step: 0 })
    }

    async fn execute_planned_tool_calls_if_any(
        &mut self,
        task_description: &str,
        has_tool_calls: bool,
        step_for_reflection: usize,
    ) -> Result<PlannedToolExecution> {
        if !has_tool_calls {
            return Ok(PlannedToolExecution::NoToolCalls);
        }

        let completed = self.execute_pending_tool_calls(task_description).await?;
        if self.is_cancelled() {
            return Ok(PlannedToolExecution::Interrupted);
        }
        if completed {
            return Ok(PlannedToolExecution::Completed);
        }

        self.loop_control.increment_step()?;
        self.reflect_on_step(step_for_reflection).await;
        Ok(PlannedToolExecution::Continued)
    }

    /// Execute a single task end-to-end: plan → execute → verify → complete.
    ///
    /// Resets loop state, creates a checkpoint, builds the context map, then
    /// enters the execution loop. A Ctrl+C handler is installed to allow
    /// graceful cancellation with checkpoint persistence. The task string is
    /// added as a user message and drives all subsequent LLM turns.
    pub async fn run_task(&mut self, task: &str) -> Result<()> {
        // Run the whole task with this agent's workspace root installed as
        // the task-local root, so project-root detection, verification and
        // every other workspace-relative resolution follows the agent's root
        // (e.g. an entered worktree) instead of the process-global cwd.
        let root = self.tools.workspace_root().clone();
        // Every resource a tool spawns during the task is owned by it (the
        // task id is filled in once the checkpoint exists) and drained when
        // the run ends — success, failure, interrupt or cancel alike.
        // (Boxed: in debug builds every wrapper layer would otherwise hold
        // another stack copy of the very large task future.)
        let owner = crate::resources::Owner::new().with_agent(self.agent_id.clone());
        let result = crate::resources::context::scope(
            owner.clone(),
            self.run_task_in_root_boxed(root, task),
        )
        .await;
        let effects = self.lifecycle_finish(&result);
        self.teardown_after_run(&owner, &effects).await;
        result
    }

    /// Drain everything this session owns (REPL / TUI exit), printing the
    /// summary.
    pub(crate) async fn teardown_session_resources(&self) {
        let registry = crate::resources::ResourceRegistry::global();
        let policy = crate::resources::TeardownPolicy::with_deadline(
            std::time::Duration::from_secs(self.config.resources.teardown_deadline_secs),
        );
        if let Some(line) = crate::resources::teardown::end_session(
            registry,
            &crate::resources::SystemDriver::default(),
            policy,
        )
        .await
        {
            cli_println!("{}", line);
        }
    }

    /// Complete the lifecycle and drain the current task after the supervisor
    /// had to drop `run_task` while it was blocked in an unresponsive call.
    /// The ordinary `run_task` epilogue cannot execute once its future is
    /// dropped, so this is the explicit hard-cancellation continuation.
    pub(crate) async fn finish_forced_cancel(&mut self, result: &Result<()>) {
        let effects = self.lifecycle_finish(result);
        let Some(task_id) = self
            .current_checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.task_id.clone())
        else {
            return;
        };
        let owner = crate::resources::Owner::for_task(task_id).with_agent(self.agent_id.clone());
        let fallback = super::lifecycle_wiring::teardown_fallback_reason(
            &effects,
            self.task_lifecycle_state(),
        );
        if let Some(why) = &fallback {
            let owned = crate::resources::ResourceRegistry::global()
                .owned_by(owner.task().as_deref().unwrap_or_default())
                .len();
            if owned > 0 {
                warn!(
                    "resources: forced cancellation ended without a teardown effect ({why}); draining the {owned} resource(s) anyway"
                );
            }
        }

        self.resource_teardown = None;
        let Some(task) = owner.task() else {
            return;
        };
        let registry = crate::resources::ResourceRegistry::global();
        if registry.owned_by(&task).is_empty() {
            return;
        }
        let policy = crate::resources::TeardownPolicy::with_deadline(
            std::time::Duration::from_secs(self.config.resources.teardown_deadline_secs),
        );
        let budget = policy.deadline + policy.force_grace;
        let report = crate::resources::teardown::teardown_task_within(
            registry,
            &crate::resources::SystemDriver::default(),
            &task,
            policy,
            budget,
        )
        .await;
        if let Some(outcome) = report.outcome() {
            if report.leaked.is_empty() && report.undrained.is_empty() {
                tracing::info!("{}", outcome.summary);
            } else {
                warn!(
                    "{} [{} leak alarm(s)]",
                    outcome.summary,
                    report.leak_alarms.len()
                );
            }
            self.resource_teardown = Some(outcome);
        }
    }

    /// The run ended: drain what the task owns. Normally triggered by the
    /// `TeardownOwned` effect of the task's terminal transition; when that
    /// effect is absent (no tracker, the task already terminal, a refused
    /// transition) the drain still runs and a warning names why. Returns that
    /// reason, `None` when the effect drove the teardown.
    pub(crate) async fn teardown_after_run(
        &mut self,
        owner: &crate::resources::Owner,
        effects: &[crate::lifecycle::Effect],
    ) -> Option<String> {
        let fallback =
            super::lifecycle_wiring::teardown_fallback_reason(effects, self.task_lifecycle_state());
        if let (Some(why), Some(task)) = (&fallback, owner.task()) {
            let owned = crate::resources::ResourceRegistry::global()
                .owned_by(&task)
                .len();
            if owned > 0 {
                warn!(
                    "resources: the run ended without a teardown effect ({why}); draining the {owned} resource(s) task {task} owns anyway"
                );
            }
        }
        self.teardown_task_resources(owner).await;
        fallback
    }

    /// Drain everything the finished task owns (see `crate::resources`)
    /// and keep the summary line for the run summary.
    pub(crate) async fn teardown_task_resources(&mut self, owner: &crate::resources::Owner) {
        self.resource_teardown = None;
        let Some(task) = owner.task() else {
            return;
        };
        let registry = crate::resources::ResourceRegistry::global();
        if registry.owned_by(&task).is_empty() {
            return;
        }
        let policy = crate::resources::TeardownPolicy::with_deadline(
            std::time::Duration::from_secs(self.config.resources.teardown_deadline_secs),
        );
        let report = crate::resources::teardown::teardown_task(
            registry,
            &crate::resources::SystemDriver::default(),
            &task,
            policy,
        )
        .await;
        if let Some(outcome) = report.outcome() {
            if report.leaked.is_empty() {
                tracing::info!("{}", outcome.summary);
            } else {
                // Each resource that entered `leaked` raised LeakAlarm (the
                // registry warned per resource); this is the task's total.
                warn!(
                    "{} [{} leak alarm(s)]",
                    outcome.summary,
                    report.leak_alarms.len()
                );
            }
            self.resource_teardown = Some(outcome);
        }
    }

    /// Returns `true` when `task` invokes the Phi Fox meta-agent, visual screen
    /// reader, or multi-terminal / cross-environment bug hunter so its deferred
    /// visual, terminal, and container tools are pre-activated in the schema.
    pub fn is_phi_meta_agent_task(task: &str) -> bool {
        let lower = task.to_ascii_lowercase();
        lower.contains("phi fox")
            || lower.contains("phi meta-agent")
            || lower.contains("meta-agent")
            || lower.contains("meta agent")
            || lower.contains("screen_capture")
            || lower.contains("vision_analyze")
            || lower.contains("vision_compare")
            || lower.contains("pty_shell")
            || lower.contains("computer_screen")
            || lower.contains("computer_window")
            || (lower.contains("phi")
                && (lower.contains("screen")
                    || lower.contains("visual")
                    || lower.contains("terminal")
                    || lower.contains("environment")
                    || lower.contains("hunt")))
    }

    /// Pre-activates the Phi Fox meta-agent tool suite (visual screen capture,
    /// vision analysis, desktop window/input control, persistent PTY terminals,
    /// background process management, and container sandboxes).
    pub fn activate_phi_meta_agent_tools(&mut self) {
        const PHI_META_AGENT_TOOLS: &[&str] = &[
            "screen_capture",
            "vision_analyze",
            "vision_compare",
            "computer_screen",
            "computer_window",
            "computer_mouse",
            "computer_keyboard",
            "browser_screenshot",
            "pty_shell",
            "process_start",
            "process_stop",
            "process_list",
            "process_logs",
            "process_restart",
            "port_check",
            "container_run",
            "container_exec",
            "container_list",
            "container_logs",
            "container_stop",
            "container_images",
        ];
        for tool_name in PHI_META_AGENT_TOOLS {
            self.tools.activate(tool_name);
        }
    }

    async fn run_task_in_root(&mut self, task: &str) -> Result<()> {
        // Reset loop state so queued tasks don't inherit the previous
        // task's iteration counter and hit the max-iterations limit.
        self.loop_control.reset_for_task();
        // What the user saw belongs to the previous task: a new task's
        // answer is never "already shown" (nor an echo) because an earlier
        // task happened to say the same words.
        crate::output::reset_answer_ledger();
        // A new task starts with no outstanding obligations. Debt is per-task:
        // carrying it across would attribute one task's unread code to another.
        self.task_verification_root = Some(self.tools.workspace_root().path());
        self.evidence_ledger = crate::phi::ledger::Ledger::new();
        // Reset with it: journal entries from a previous task would otherwise
        // be attributed to this one, and the ledger reset would look like a
        // clean start while the telemetry disagreed.
        self.ledger_unattributed.clear();
        self.ledger_journal.clear();
        let phi_policy = crate::phi::policy::PhiPolicy::from_env();
        self.phi_presence = crate::phi::policy::PhiPresence::new(&phi_policy);
        self.phi_mediator = crate::phi::policy::PhiMediator::new(phi_policy);
        self.phi_capitulations = 0;
        self.phi_last_mediation_turn = 0;
        self.clear_failed_tool_attempts();
        self.edit_loop_recovery_used = false;
        self.clear_task_state_memory();
        self.reset_no_action_prompt_state();
        self.total_no_action_prompts = 0;
        self.requirements_audit_done
            .store(false, std::sync::atomic::Ordering::Relaxed);
        *self
            .requirements_audit_status
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        self.reset_citation_gate();
        self.stale_citations = Default::default();
        // Summarizer backoff and failure cap are per-task: a summarizer that
        // died during the previous task gets a fresh chance on this one.
        self.compressor.reset_summary_state_for_task();
        self.synthesis_failures = 0;
        self.reflection_failures = 0;
        self.workload_turns = super::turn_workload::WorkloadTurnCounts::default();
        self.pending_turn_workload = None;
        self.leak_check_scanned_mutation_sequence
            .store(usize::MAX, std::sync::atomic::Ordering::Relaxed);
        self.input_census_note = None;
        self.input_census_suspicious.clear();
        self.input_census_truncated = false;
        self.failed_install_streak = 0;
        self.last_workspace_fingerprint = None;
        self.stagnation_streak = 0;
        self.stagnation_warned
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.read_result_fingerprints.clear();
        self.delivered_read_results.clear();
        self.path_mutation_sequences.clear();
        self.last_opaque_mutation_sequence = 0;
        self.evicted_reread_budget.clear();
        self.best_snapshot.clear();
        self.commit_mode_65_fired
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.commit_mode_85_fired
            .store(false, std::sync::atomic::Ordering::Relaxed);
        *self.wrap_up.lock().unwrap_or_else(|e| e.into_inner()) = Default::default();
        self.audit_findings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.audit_rejected_attempts
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.output_key_check_done
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.verification_deadline_directive_done
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.probe_pivot_done
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.probe_command_counts.clear();
        self.reset_failure_mode_counters();
        self.required_task_tools.clear();
        // Fold the finished task into the session totals BEFORE the per-task
        // accumulators and the API ledger are reset below; otherwise /cost
        // and /quit in a multi-task REPL only ever saw the last task.
        self.session_usage_prior = self.session_usage();
        super::session_usage::clear_agent_task_estimated_fallback(std::sync::Arc::as_ptr(
            &self.esc_paused,
        ) as usize);
        self.cumulative_token_usage = crate::observability::dashboard::TokenUsage::default();
        self.cumulative_cost_usd = 0.0;
        self.task_start_time = std::time::Instant::now();
        // Fresh task → no prior segments; the budget starts at zero.
        self.prior_elapsed_secs = 0;
        self.task_paused = std::time::Duration::ZERO;
        // The shared API client must observe the task boundary too: its
        // wall-budget anchor is latched on the first billable request and
        // would otherwise keep measuring (and exhausting) the PREVIOUS
        // task's window. Resume does not go through run_task and keeps
        // its accumulated window, matching prior_elapsed_secs above.
        self.client.reset_wall_budget();
        // Arm the single-terminal-event guard for this run.
        self.terminal_event_emitted = false;
        self.failure_mode_finalized = false;
        self.confirmation_stop_tool = None;
        self.terminal_telemetry_recorded = false;
        self.last_run_failure_mode = None;
        // Capture the set of paths already dirty relative to HEAD so the
        // completion gate can exclude pre-existing uncommitted changes.
        self.capture_baseline_dirty_paths();
        let task_description = task.to_string();
        let available_tool_names: Vec<String> = self
            .tools
            .list()
            .into_iter()
            .map(|tool| tool.name().to_string())
            .collect();
        let explicit_task_tools = super::tool_dispatch::extract_explicit_requested_tools(
            &task_description,
            available_tool_names.iter().map(String::as_str),
        );
        self.required_task_tools = explicit_task_tools.clone();
        for tool_name in &explicit_task_tools {
            self.tools.activate(tool_name);
        }
        if Self::is_phi_meta_agent_task(&task_description) {
            self.activate_phi_meta_agent_tools();
        }

        // Signal ownership lives solely in `main` (the single SIGINT/SIGTERM
        // handler). It sets the process-global shutdown latch, which
        // `is_cancelled()` observes alongside the agent's programmatic
        // `self.cancelled` token — so the agent no longer installs its own
        // competing signal handler here.

        self.emit_event(AgentEvent::Started);
        self.emit_event(AgentEvent::Status {
            message: "Starting task...".to_string(),
        });

        cli_println!("{}", "🦊 Selfware starting task...".bright_cyan());
        cli_println!("Task: {}", task.bright_white());

        // Always start with a fresh checkpoint for a genuinely new task. When an
        // Agent is reused for a queued follow-up, current_checkpoint is still
        // Some from the previous task, so the new task's checkpoint description
        // (and thus verification/gate) would reference the OLD task. Resetting
        // here ensures each top-level run_task call gets its own checkpoint.
        // Resume/continue_execution is unaffected — it does not go through
        // run_task and keeps its existing checkpoint.
        self.current_checkpoint = None;
        if self.current_checkpoint.is_none() {
            let task_id = uuid::Uuid::new_v4().to_string();
            crate::resources::context::set_current_task(task_id.clone());
            let mut checkpoint = TaskCheckpoint::new(task_id, task.to_string());
            // Baseline for the completion gate's committed-work fallback:
            // only commits made AFTER this point (`<baseline>..HEAD`) are
            // the task's. Captured before any tool runs.
            checkpoint.task_start_head =
                crate::checkpoint::capture_head_sha(&crate::tools::workspace_root::current_path());
            // The whole pre-task working tree, before any tool runs: what a
            // failing check is compared against to tell a failure this task
            // caused from one that was already there.
            checkpoint.task_start_tree = super::preexisting_failure::capture_task_start_tree(
                &crate::tools::workspace_root::current_path(),
            );
            checkpoint.run_endpoint = Some(crate::session::checkpoint::endpoint_identity(
                &self.config.endpoint,
            ));
            checkpoint.run_model = Some(self.config.model.clone());
            self.current_checkpoint = Some(checkpoint);
        }
        if let Some(task_id) = self.current_checkpoint.as_ref().map(|c| c.task_id.clone()) {
            self.lifecycle_begin_task(&task_id, task);
        }
        self.log_task_start_event(task);
        let learning_session_id = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let task_learning_context = if explicit_task_tools.is_empty() {
            task_description.clone()
        } else {
            let required_tool_lines = explicit_task_tools
                .iter()
                .map(|tool| format!("- `{}`", tool))
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "{}\n\nThis task explicitly requires these tools before answering:\n{}\nDo not answer until each required tool has been called successfully.",
                task_description, required_tool_lines
            )
        };
        self.start_learning_session(&learning_session_id, &task_learning_context);
        self.cognitive_state.upsert_strategic_goal(
            "strategic-agent-reliability",
            "Improve long-term autonomous task reliability and production readiness",
        );
        self.cognitive_state.set_active_tactical_plan(
            format!("tactical-{}", learning_session_id),
            format!("Execute task: {}", task_description),
            vec![learning_session_id.clone()],
        );
        // Project language is detected ONCE per task and reused: the
        // operational plan below and the MANDATORY WORKFLOW block (task_focus)
        // both tailor their verification steps to it. The plan used to
        // hard-code "Run cargo_check"/"Run cargo_test" for EVERY task — on a
        // Python task that steers the model into a cargo invocation which can
        // never pass, observed as two live runs burning ~105k tokens and
        // exiting 1 after a correct, tested fix (finding 1a).
        let project_type = super::detect_project_type().await;
        self.cognitive_state
            .set_operational_plan(learning_session_id.clone(), {
                let mut steps = vec![
                    "Plan approach and identify files to modify".to_string(),
                    "Implement changes".to_string(),
                ];
                steps.extend(operational_plan_verification_steps(project_type));
                steps.push("Review and finalize result".to_string());
                steps
            });

        // Initialize hierarchical context map: set modality + build L1 tree.
        self.context_map.set_modality_from_task(&task_description);
        self.build_l1_project_tree().await;

        // For Review modality: auto-load L2 skeletons so the model
        // doesn't need to read 100+ files one by one.
        if matches!(
            self.context_map.modality(),
            Some(super::context_map::ContextModality::Review)
        ) {
            self.auto_load_skeletons_for_review().await;
        }

        // Inject task-focused preamble into the system prompt itself
        // so the model sees it BEFORE the tool list, not after.
        let task_type = crate::tools::task_focus::classify_task(&task_description);
        let preamble = task_type.preamble();
        if !self.messages.is_empty() && self.messages[0].role == "system" {
            // Extract file paths mentioned in the task for explicit targeting.
            // Root-file mentions ("Create a python script hello.py …") were
            // invisible to the historical '/' filter, so no context preloading
            // or target tracking ever saw them. Match (a) path-shaped tokens
            // (the historical rule), (b) extension-bearing tokens
            // ("hello.py", "main.rs", "Cargo.toml"), and (c) tokens that
            // resolve to a real file in the workspace. Trailing punctuation is
            // ignored, so "hello.py," still counts.
            let mentioned_files: Vec<String> = task_description
                .split_whitespace()
                .filter(|w| is_mentioned_file_token(w))
                .map(|w| trim_mention_punctuation(w).to_string())
                .collect();
            let file_hint = if !mentioned_files.is_empty() {
                format!(
                    "\nThe user mentioned these files: {}. Start with those.",
                    mentioned_files.join(", ")
                )
            } else {
                String::new()
            };
            let explicit_tool_guidance = if explicit_task_tools.is_empty() {
                String::new()
            } else {
                let activated_tools = explicit_task_tools
                    .iter()
                    .filter_map(|name| self.tools.get(name))
                    .map(super::result_envelope::tool_element)
                    .collect::<Vec<_>>()
                    .join("\n");
                format!(
                    "\n\n## EXPLICIT TOOL REQUIREMENT\nThe user explicitly required these tools for this task: {}.\nYou MUST call each required tool successfully before giving a final answer.\nDo NOT infer results from filenames, paths, or prior knowledge.\nThese tools are activated for this session:\n{}",
                    explicit_task_tools
                        .iter()
                        .map(|tool| format!("`{}`", tool))
                        .collect::<Vec<_>>()
                        .join(", "),
                    activated_tools
                )
            };

            // Modality gate (capstone: gemini/qwen got IMPLEMENT→VERIFY
            // mandates on explicit read-only tasks — the same hijack class
            // as the census, fixed the same way). Verified read-only tasks
            // get NO mutation mandates: no MANDATORY WORKFLOW, no
            // task-type preamble, no primary-tools steering — only the
            // file hint and explicit tool requirements stay.
            let focus_block = if self.current_task_is_read_only() {
                if file_hint.is_empty() && explicit_tool_guidance.is_empty() {
                    String::new()
                } else {
                    format!("\n\n## TASK FOCUS\n{file_hint}{explicit_tool_guidance}")
                }
            } else {
                // The MANDATORY WORKFLOW block moved here from the static
                // system prompt so read-only tasks can be spared it (it is
                // identical text for mutation tasks, now per-task).
                let (verify_step, test_step, _) = super::verification_instructions(project_type);
                let workflow = format!(
                    "## MANDATORY WORKFLOW\n\
                     1. PLAN: Understand what needs to change — read relevant files first\n\
                     2. IMPLEMENT: Make code changes using file_edit or file_write\n\
                     {verify_step}\n\
                     4. FIX: If verification fails, fix errors before proceeding\n\
                     {test_step}\n"
                );
                let primary_tools: Vec<&str> = if project_type == super::ProjectType::Rust {
                    task_type.primary_tools().to_vec()
                } else {
                    let mut pt = Vec::new();
                    for &tool in task_type.primary_tools() {
                        if tool.starts_with("cargo_") {
                            if !pt.contains(&"shell_exec") {
                                pt.push("shell_exec");
                            }
                        } else {
                            pt.push(tool);
                        }
                    }
                    pt
                };
                format!(
                    "\n\n## TASK FOCUS (READ THIS FIRST)\n{}{}{}{}\n\nPrimary tools for this task: {}\nUse these tools FIRST. Do NOT start with git_status, context_status, or process_list.\n",
                    workflow,
                    preamble,
                    file_hint,
                    explicit_tool_guidance,
                    primary_tools.join(", ")
                )
            };
            // Stamp THIS turn's focus overlay onto the base system prompt
            // without compounding. Interactive sessions and queued tasks reuse
            // `self.messages` across run_task calls; the old prefix-on-prefix
            // left messages[0] carrying N copies of the workflow mandate after
            // N turns. Rebuild from the clean base instead (see
            // `stamped_system_message`): after N turns the rendered system
            // prompt is byte-identical in structure to after 1, differing only
            // in the current overlay's own content.
            let stamped = stamped_system_message(&self.messages[0], &focus_block);
            self.messages[0] = stamped;
        }

        let msg = Message::user(task);
        self.memory.add_message(&msg);
        self.messages.push(msg);

        // Input census (loop 7): the environment's data contract, enumerated
        // deterministically at task start. The hidden verifier grades the full
        // contract — the instruction text is a subset (measured: the cargo and
        // bun TB 3.0 misses were fields the instruction never names).
        // OPT-IN (2026-09-22 long-task e2e): only data-processing/inventory
        // task shapes get the census (see task_requests_data_inventory);
        // ordinary code/review/explain tasks are no longer taxed with it.
        // Self-contained document payloads skip it too (see census_applies).
        let census_requested = super::input_census::task_requests_data_inventory(task);
        if census_requested && super::input_census::census_applies(task) {
            let census = super::input_census::census_task_inputs(&super::current_project_root());
            let census_empty =
                census.key_paths.is_empty() && census.suspicious_identifiers.is_empty();
            self.input_census_suspicious = census.suspicious_identifiers.clone();
            self.input_census_truncated = census.truncated || census.suspicious_truncated;
            self.input_census_note = census.render();
            let detail = if let Some(note) = &self.input_census_note {
                self.messages
                    .push(Message::user(super::input_census::census_directive(note)));
                if census_empty && self.input_census_truncated {
                    "truncated_empty (truncation warning injected)".to_string()
                } else {
                    "applied".to_string()
                }
            } else {
                "empty (no data inputs found)".to_string()
            };
            self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                decision: "input_census".to_string(),
                detail,
            });
        } else if census_requested {
            // The task asked for an inventory but carries its own payload:
            // a real decision about THIS task, so it stays visible.
            self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                decision: "input_census".to_string(),
                detail: "skipped: self-contained document payload".to_string(),
            });
        } else {
            // The ordinary case — the census is opt-in and this task never
            // asked for it. Not a decision anyone acts on: debug log only
            // (0.9.1: every stream-json run opened with this internal
            // `turn_decision … not a data-inventory task` line).
            tracing::debug!("input census not applied: not a data-inventory task");
        }

        // L0 graph orientation: the repo's architectural map, injected at
        // EVERY task start (unlike the census, it is independent of task
        // size) so the model knows the evolve graph exists and what it says.
        // Silent absence when no graph has been built — never an error
        // surfaced to the model, and the graph is never built here. Off the
        // async hot path: the first call may parse the YAML graph.
        {
            let root = super::current_project_root();
            if let Ok(Some(note)) =
                tokio::task::spawn_blocking(move || crate::tools::graph::graph_summary_note(&root))
                    .await
            {
                self.messages.push(Message::user(note));
            }
        }

        // Deferred-tool manifest (`## Deferred tools (...)`) is embedded once in
        // `<｜System｜>` during `Agent::new` so `<｜User｜>` is never rewritten
        // from `<selfware_context_note kind=tool_manifest>` to `<turn_context>`
        // or stripped across turns.

        #[cfg(feature = "consolidation")]
        if let Some(memory_note) = self.recall_consolidated_memory_note(task).await {
            self.messages.push(Message::user(memory_note));
        }

        // A code review starts from the deterministic repository inventory
        // (shown to the user, compact version in context) and runs under the
        // coverage ledger + gate. No-op for any other task.
        self.begin_review_session().await;
        // A review's reading plan is read by parallel shard calls before the
        // main loop (see `review_shards`); no-op for any other task.
        self.review_shard_phase_boxed().await;

        self.run_execution_loop_boxed(&task_description, LoopMode::NewTask)
            .await
    }

    pub(super) async fn run_swarm_task(&mut self, task: &str) -> Result<()> {
        let mut swarm = create_dev_swarm();
        let mut agents = swarm.list_agents();
        agents.sort_by_key(|a| std::cmp::Reverse(a.role.priority()));

        cli_println!(
            "{} Swarm initialized: {} agents",
            "🐝".bright_cyan(),
            agents.len()
        );
        for agent in &agents {
            cli_println!(
                "  {} {} ({})",
                "→".bright_black(),
                agent.name.bright_white(),
                agent.role.name().dimmed()
            );
        }

        // Build role-specific sub-tasks and queue them in the swarm in
        // priority order: Architect -> Coder -> Tester -> Reviewer.
        let phases = swarm_phases();
        for phase in &phases {
            let sub_task = SwarmTask::new(format!("{}: {}", phase.description, task))
                .with_role(phase.role)
                .with_priority(phase.priority);
            if let Err(e) = swarm.queue_task(sub_task) {
                tracing::warn!("Failed to queue swarm task: {}", e);
            }
        }

        cli_println!(
            "{} Queued {} phases for orchestrated execution",
            "🐝".bright_cyan(),
            phases.len()
        );

        // Process tasks from the swarm queue in priority order. Each phase
        // uses the specialist agent's system prompt to guide the LLM, then
        // records the result back into the swarm.
        let outcomes = run_swarm_phases(self, &mut swarm, &phases, |agent, prompt| {
            Box::pin(async move { agent.run_task(&prompt).await })
        })
        .await;

        // Honest verdict (AGENTS.md rule 3): "all phases executed" is NOT
        // success. Any failed or blocked phase means the task did not
        // succeed — report it in red and return an error naming every
        // non-successful phase with its evidence.
        let stats = swarm.stats();
        match swarm_verdict(&phases, &outcomes) {
            Ok(()) => {
                cli_println!(
                    "\n{} Swarm complete: all {} phases succeeded ({} agents, avg trust {:.0}%)",
                    "🐝".bright_green(),
                    phases.len(),
                    stats.total_agents,
                    stats.average_trust * 100.0
                );
                Ok(())
            }
            Err(summary) => {
                cli_println!(
                    "\n{} Swarm finished WITHOUT verified success ({} agents, avg trust {:.0}%):\n  {}",
                    "🐝".bright_red(),
                    stats.total_agents,
                    stats.average_trust * 100.0,
                    summary
                );
                Err(anyhow::anyhow!("swarm task did not succeed: {summary}"))
            }
        }
    }

    /// Build a progress injection message for periodic budget awareness.
    /// Returns `Some(message)` every 5 steps to remind the agent of budget and status.
    fn build_progress_injection(&self, step: usize) -> Option<String> {
        if step == 0 || !(step + 1).is_multiple_of(5) {
            return None;
        }

        let max_steps = self.loop_control.max_iterations();
        let pct = ((step + 1) as f64 / max_steps.max(1) as f64 * 100.0).min(100.0);

        let has_verification = self
            .current_checkpoint
            .as_ref()
            .map(|cp| {
                cp.tool_calls.iter().any(|tc| {
                    tc.success
                        && (matches!(
                            tc.tool_name.as_str(),
                            "cargo_check" | "cargo_test" | "cargo_clippy"
                        ) || (matches!(tc.tool_name.as_str(), "shell_exec" | "pty_shell")
                            && Self::shell_command_is_verification(&tc.arguments)))
                })
            })
            .unwrap_or(false);

        // Safety-denial awareness (finding D, review item #10): once tool
        // calls keep being denied/blocked, the positive "Good progress /
        // plenty of budget / verify with cargo" bands read as pushes against
        // a wall and burn tokens (measured 154k / 17 iterations on the live
        // /etc/passwd probe). Past the threshold the status line and guidance
        // are replaced by an honest blocker note. With zero denials this is
        // byte-for-byte the pre-fix injection (existing tests pin the wording).
        let denials = count_safety_denials(&self.messages);
        let verification_status = progress_injection_status(has_verification, denials);

        let guidance = if denials >= SAFETY_DENIAL_THRESHOLD {
            denial_blocker_guidance(denials)
        } else {
            // Cargo-specific guidance only when cargo applies to THIS task; a
            // Python task kept being told to "verify with cargo_check/cargo_test"
            // in every injection — even after Green Verdict PASSED — and dutifully
            // probed cargo, which cannot pass without a manifest (finding 1).
            let cargo_applies =
                super::verification_scope::cargo_applies_to_task(&self.verification_task_root());
            progress_guidance(pct, cargo_applies).to_string()
        };

        Some(format!(
            "[Progress: step {}/{} ({:.0}% budget used) | {}]\n{}",
            step + 1,
            max_steps,
            pct,
            verification_status,
            guidance
        ))
    }

    /// Heuristic: does a shell_exec/pty_shell argument JSON invoke a recognized
    /// test or type-check runner? Used only to soften the "Verification: NOT YET
    /// RUN" progress nudge for non-Rust projects — it does NOT affect any hard
    /// completion gate.
    fn shell_command_is_verification(arguments_json: &str) -> bool {
        let cmd = serde_json::from_str::<serde_json::Value>(arguments_json)
            .ok()
            .and_then(|v| {
                v.get("command")
                    .and_then(|c| c.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_default()
            .to_lowercase();
        if cmd.is_empty() {
            return false;
        }
        const RUNNERS: &[&str] = &[
            "pytest",
            "py.test",
            "unittest",
            "npm test",
            "npm run test",
            "yarn test",
            "pnpm test",
            "jest",
            "mocha",
            "vitest",
            "go test",
            "cargo test",
            "cargo check",
            "cargo clippy",
            "tox",
            "make test",
            "make check",
            "gradle test",
            "mvn test",
            "mvn verify",
            "rspec",
            "phpunit",
            "dotnet test",
            "ctest",
        ];
        RUNNERS.iter().any(|r| cmd.contains(r))
    }

    pub async fn analyze(&mut self, path: &str) -> Result<()> {
        let task = Planner::analyze_prompt(path);
        self.run_task(&task).await
    }

    /// Review code in a specific file
    pub async fn review(&mut self, file_path: &str) -> Result<()> {
        let anchored = self
            .tools
            .workspace_root()
            .anchor_path(std::path::Path::new(file_path));
        let root = self.tools.workspace_root().clone();
        crate::tools::workspace_root::sync_scope(root, || self.validate_context_path(&anchored))?;
        let content = crate::tools::file::read_to_string_capped_async(
            &anchored,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        .with_context(|| format!("Failed to read file: {}", file_path))?;

        let content = self.sanitize_context_data(&anchored, &content);
        let task = Planner::review_prompt(file_path, &content);
        self.run_task(&task).await
    }

    /// Get memory statistics
    pub fn memory_stats(&self) -> (usize, usize, bool) {
        (
            self.memory.len(),
            self.memory.total_tokens(),
            self.memory.is_near_limit(),
        )
    }

    /// List all saved tasks
    pub fn list_tasks() -> Result<Vec<crate::checkpoint::TaskSummary>> {
        let manager =
            CheckpointManager::default_path().context("Failed to initialize checkpoint manager")?;
        manager.list_tasks()
    }

    /// Get status of a specific task
    pub fn task_status(task_id: &str) -> Result<crate::checkpoint::TaskCheckpoint> {
        let manager =
            CheckpointManager::default_path().context("Failed to initialize checkpoint manager")?;
        manager.load(task_id)
    }

    /// Delete a saved task
    pub fn delete_task(task_id: &str) -> Result<()> {
        let manager =
            CheckpointManager::default_path().context("Failed to initialize checkpoint manager")?;
        manager.delete(task_id)
    }

    /// Continue execution from current state (for resuming tasks)
    pub async fn continue_execution(&mut self) -> Result<()> {
        // A resumed task owns what it spawns, like `run_task`, and is drained
        // when it ends.
        let owner = match self.current_checkpoint.as_ref() {
            Some(cp) => crate::resources::Owner::for_task(cp.task_id.clone()),
            None => crate::resources::Owner::new(),
        }
        .with_agent(self.agent_id.clone());
        let result = crate::resources::context::scope(
            owner.clone(),
            self.continue_execution_segment_boxed(),
        )
        .await;
        let effects = self.lifecycle_finish(&result);
        self.teardown_after_run(&owner, &effects).await;
        result
    }

    /// Build [`Self::continue_execution_segment`] on the heap inside a separate
    /// `#[inline(never)]` function so unoptimized debug poll frames on the
    /// 3-deep auto-continue chain never reserve the recursive child future on
    /// the caller's stack before moving it into `Box`.
    #[inline(never)]
    fn run_task_in_root_boxed<'a>(
        &'a mut self,
        root: crate::tools::workspace_root::WorkspaceRoot,
        task: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(crate::tools::workspace_root::scope(
            root,
            self.run_task_in_root(task),
        ))
    }

    #[inline(never)]
    fn continue_execution_in_root_boxed(
        &mut self,
        root: crate::tools::workspace_root::WorkspaceRoot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(crate::tools::workspace_root::scope(
            root,
            self.continue_execution_in_root(),
        ))
    }

    #[inline(never)]
    fn run_execution_loop_inner_boxed<'a>(
        &'a mut self,
        root: crate::tools::workspace_root::WorkspaceRoot,
        task_description: &'a str,
        mode: LoopMode,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<LoopSegmentExit>> + Send + 'a>>
    {
        Box::pin(crate::tools::workspace_root::scope(
            root,
            self.run_execution_loop_inner(task_description, mode),
        ))
    }

    #[inline(never)]
    fn continue_execution_segment_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(self.continue_execution_segment())
    }

    #[inline(never)]
    fn run_execution_loop_boxed<'a>(
        &'a mut self,
        task_description: &'a str,
        mode: LoopMode,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>> {
        Box::pin(self.run_execution_loop(task_description, mode))
    }

    #[inline(never)]
    fn plan_with_thinking_boxed(
        &mut self,
        thinking: crate::api::ThinkingMode,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        Box::pin(self.plan_with_thinking(thinking))
    }

    #[inline(never)]
    fn execute_planned_tool_calls_if_any_boxed<'a>(
        &'a mut self,
        task_description: &'a str,
        has_tool_calls: bool,
        step_for_reflection: usize,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<PlannedToolExecution>> + Send + 'a>,
    > {
        Box::pin(self.execute_planned_tool_calls_if_any(
            task_description,
            has_tool_calls,
            step_for_reflection,
        ))
    }

    #[inline(never)]
    fn execute_step_with_logging_boxed<'a>(
        &'a mut self,
        task_description: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>> {
        Box::pin(self.execute_step_with_logging(task_description))
    }

    /// One continuation segment in this agent's workspace root, without
    /// recording the run's end on the task lifecycle and without resource
    /// teardown: an auto-continue chain runs inside the outer run, which
    /// records the outcome and drains owned resources once at the real end.
    async fn continue_execution_segment(&mut self) -> Result<()> {
        // See `run_task`: resolve against this agent's workspace root.
        let root = self.tools.workspace_root().clone();
        self.continue_execution_in_root_boxed(root).await
    }

    async fn prepare_continue_execution_in_root(&mut self) -> String {
        // Reset the wall-clock budget baseline to the resume point. Without this,
        // the loop's max-seconds timeout is measured from the ORIGINAL run_task
        // start (or agent creation if resumed in a fresh process), so a task
        // resumed after any real pause could time out immediately (found by
        // GLM-5.2 reviewing task_runner.rs; verified + fixed by Claude).
        self.task_start_time = std::time::Instant::now();
        // Pauses are measured per run segment (in this process).
        self.task_paused = std::time::Duration::ZERO;
        // Arm the single-terminal-event guard for this resumed run.
        self.terminal_event_emitted = false;
        self.failure_mode_finalized = false;
        self.confirmation_stop_tool = None;
        self.terminal_telemetry_recorded = false;
        self.lifecycle_begin_resume();
        let task_description = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_description.clone())
            .unwrap_or_default();
        let learning_session_id = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.start_learning_session(&learning_session_id, &task_description);
        // An auto-continued review keeps its session; a resumed one
        // rebuilds its inventory and restores the checkpointed coverage,
        // findings and gate state (queued by `resume`).
        self.continue_review_session().await;
        if self.cognitive_state.active_tactical_plan.is_none() {
            self.cognitive_state.set_active_tactical_plan(
                format!("tactical-{}", learning_session_id),
                format!("Resume task: {}", task_description),
                vec![learning_session_id.clone()],
            );
        }
        if self.cognitive_state.active_operational_plan.is_none() {
            // Project-aware verification steps, like run_task (finding 1a): a
            // resumed Python task must not be told to run cargo checks.
            let project_type = super::detect_project_type().await;
            self.cognitive_state
                .set_operational_plan(learning_session_id.clone(), {
                    let mut steps = vec![
                        "Resume planning and identify remaining work".to_string(),
                        "Resume implementation".to_string(),
                    ];
                    steps.extend(operational_plan_verification_steps(project_type));
                    steps.push("Review and finalize result".to_string());
                    steps
                });
        }
        task_description
    }

    async fn continue_execution_in_root(&mut self) -> Result<()> {
        let task_description = self.prepare_continue_execution_in_root().await;
        self.run_execution_loop_boxed(&task_description, LoopMode::Resume)
            .await
    }

    /// Shared execution loop used by both `run_task` and `continue_execution`.
    ///
    /// This is the single source of truth for the Planning → Executing →
    /// ErrorRecovery → Completed/Failed state machine. `mode` controls minor
    /// behavioral differences (event emission, progress tracking, labels).
    /// Run the execution loop and emit exactly one authoritative terminal event
    /// (`Completed` with the final answer, or `Error`) so the TUI / RunSupervisor
    /// can always finalize the run — commit+clear the live stream, show the
    /// final answer, unlock input. Previously most success exits emitted no
    /// terminal event (leaving the stream dangling) and the one that did sent
    /// failure-mode evidence instead of the answer.
    /// Wall-clock commit-mode bands (six-model consult, Opus 5 deadline
    /// policy): at 65% of `agent.max_wall_secs` push COMMIT MODE once, at 85%
    /// FINAL STRETCH once — the run must ship something before the hard stop.
    /// No-op when no wall budget is configured. Latches reset in run_task.
    pub(super) fn maybe_inject_commit_mode_directive(&mut self) {
        let Some(max_wall) = self.config.agent.max_wall_secs.filter(|&s| s > 0) else {
            return;
        };
        let elapsed = self.budget_elapsed_secs();
        let pct = elapsed.saturating_mul(100) / max_wall.max(1);
        if pct >= 85
            && !self
                .commit_mode_85_fired
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            self.messages.push(Message::user(
                "<selfware_system_directive>\n\
                 FINAL STRETCH: 85% of the wall-clock budget is gone. Complete with the best \
                 working state you have NOW — do not start new approaches.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        } else if pct >= 65
            && !self
                .commit_mode_65_fired
                .swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            self.messages.push(Message::user(
                "<selfware_system_directive>\n\
                 COMMIT MODE: 65% of the wall-clock budget is used. Stop exploring; produce the \
                 minimal working deliverable now, verify once, then refine only if time remains.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }
    }

    /// The finish stall withholds more budget: the tree is verified and
    /// unchanged, and the latest turns only re-read content already returned
    /// (c24: 40→50 was granted for exactly such turns). Said once, visibly,
    /// and recorded for the run summary (AGENTS.md rule 3).
    fn finish_stall_withholds_budget(&mut self) -> bool {
        if !self.finish_stall.blocks_budget_extension() {
            return false;
        }
        if !self.finish_stall.note_extension_withheld() {
            return true;
        }
        let message = "Iteration budget NOT extended: the work is verified and unchanged, and the \
                       last turns only re-read content already returned — that is not progress"
            .to_string();
        info!("{message}");
        self.emit_progress(super::progress::ProgressEvent::TurnDecision {
            decision: "budget_extension_withheld".to_string(),
            detail: message.clone(),
        });
        self.emit_event(AgentEvent::Status { message });
        true
    }

    /// Adaptive turn budget (loop 13, multi-fire since the TB4 diagnosis): the
    /// iteration cap just tripped. When the last turns each show real forward
    /// progress — a non-error tool result and no identical call repeated —
    /// grant ONE bounded extension (+25% of the original cap, up to a +100%
    /// total ceiling) and resume Executing. Returns the state to continue
    /// with, or `None` to fail as before. Conservative by construction:
    /// error-only streaks, repeated calls, and thin evidence all abort; the
    /// ceiling lives in `AgentLoop::extend_budget_once`.
    fn maybe_extend_iteration_budget(&mut self) -> Option<AgentState> {
        const PROGRESS_WINDOW: usize = 5;
        if !super::loop_control::productive_streak(&self.recent_turn_progress, PROGRESS_WINDOW) {
            return None;
        }
        if self.finish_stall_withholds_budget() {
            return None;
        }
        let added = self.loop_control.extend_budget_once()?;
        let new_cap = self.loop_control.max_iterations();
        info!(
            "Adaptive iteration budget: +{} iterations (new cap {}) after {} productive turns",
            added, new_cap, PROGRESS_WINDOW
        );
        self.emit_progress(super::progress::ProgressEvent::GuardFired {
            kind: "budget_extension".to_string(),
            count: 1,
        });
        self.emit_progress(super::progress::ProgressEvent::TurnDecision {
            decision: "budget_extension".to_string(),
            detail: format!("+{} iterations (new cap {})", added, new_cap),
        });
        self.emit_event(AgentEvent::Status {
            message: format!(
                "Iteration budget extended by +{} (cap {}) — productive streak detected",
                added, new_cap
            ),
        });
        // next_state() already parked the loop in Failed WITHOUT consuming
        // the refused slot; the resumed turn runs now, so it takes its slot.
        let step = self.loop_control.current_step();
        self.loop_control.resume_after_extension();
        Some(AgentState::Executing { step })
    }

    /// The cap tripped. First a done-check at the cap (only when switched
    /// on, see `done_check`): a verified DONE whose answer clears the
    /// completion gate ends the run completed with that answer. Then the cap
    /// completion gate (e2e lowcap: the cap tripped right after a green
    /// verification that covers every edit — the work is done and verified,
    /// so the SAME completion gate a completion claim runs decides, and the
    /// run finishes naturally if it accepts; no further model turn is
    /// granted). True when the run completed (finalized and checkpointed).
    /// Steps run in the order the loop ran them in 0.9.5.
    #[inline(never)]
    fn complete_at_cap_boxed<'a>(
        &'a mut self,
        task_description: &'a str,
        progress: Option<&'a mut output::TaskProgress>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            if self.is_cancelled() {
                return false;
            }
            let done_check = Box::pin(self.done_check_at_cap()).await;
            if self.is_cancelled() {
                return false;
            }
            if !done_check {
                if !(self.cap_hit_with_fresh_green_verification()
                    && self.check_completion_gate().await.is_none())
                {
                    return false;
                }
                if self.is_cancelled() {
                    return false;
                }
                if self
                    .check_stop_hooks_before_completion(false)
                    .await
                    .is_some()
                {
                    return false;
                }
                if self.is_cancelled() {
                    return false;
                }
                self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                    decision: "cap_completion_gate".to_string(),
                    detail: format!(
                        "iteration cap {} reached right after a green verification covering every edit; completion gate accepted",
                        self.loop_control.max_iterations()
                    ),
                });
            }
            record_state_transition("Failed", "Completed");
            let fm = self.finalize_natural_completion(task_description).await;
            if self.is_cancelled() {
                return false;
            }
            self.settle_natural_completion(&fm, progress, NaturalProgressAction::FinishAll);
            true
        })
    }

    /// Auto-checkpoint-and-continue (long-task caps, USER-APPROVED policy):
    /// the iteration cap was just tripped on a run still showing real forward
    /// progress, and the +25%×4 adaptive-extension ceiling is already spent.
    /// Instead of aborting with `Failed{Max iterations exceeded}` the run
    /// persists a checkpoint and immediately chains `continue_execution` —
    /// the exact machinery a manual `selfware resume` uses — so the step
    /// counter and the cumulative token/cost/wall budgets keep accumulating
    /// across the chain.
    ///
    /// Returns `Some(chain_result)` when a continuation ran; the caller must
    /// propagate that result verbatim because the chain already emitted the
    /// single terminal event and recorded the run outcome. Returns `None`
    /// when no continuation should fire (the run is unproductive, or the
    /// adaptive-extension ceiling was not actually reached) and the caller
    /// falls through to the existing typed-failure path.
    /// Prepare an auto-checkpoint-and-continue transition (long-task caps,
    /// USER-APPROVED policy).
    ///
    /// Returns `true` when the boundary checkpoint was persisted and the loop
    /// budget was reset for an immediate iterative continuation segment inside
    /// [`Self::run_execution_loop`] (popping the finished segment's poll frame
    /// instead of recursing 3 levels deep on the C call stack).
    fn prepare_auto_continue(&mut self, task_description: &str) -> bool {
        // Same progress criterion as the adaptive extension (loop 13): the
        // last turns must each show a non-error tool result with no repeated
        // identical call. Anything less is not progress and keeps the
        // existing MaxIterations failure for unproductive runs.
        const PROGRESS_WINDOW: usize = 5;
        if !super::loop_control::productive_streak(&self.recent_turn_progress, PROGRESS_WINDOW) {
            return false;
        }
        if self.finish_stall_withholds_budget() {
            return false;
        }
        if !self.loop_control.extension_ceiling_reached() {
            return false;
        }

        self.prior_elapsed_secs = self.budget_elapsed_secs();
        self.task_start_time = std::time::Instant::now();

        let chain_number = self.loop_control.register_auto_continue();
        if let Err(e) = self.save_checkpoint_forced(task_description) {
            self.loop_control.unregister_auto_continue();
            warn!(
                "Auto-continue aborted: failed to persist the boundary checkpoint ({}) — stopping instead of continuing without a resume point",
                e
            );
            return false;
        }

        info!(
            "Auto-continue {}/{}: iteration cap reached on a productive run with the extension ceiling exhausted — chaining continue_execution",
            chain_number,
            super::loop_control::MAX_AUTO_CONTINUES
        );
        self.emit_progress(super::progress::ProgressEvent::GuardFired {
            kind: "auto_continue_chain".to_string(),
            count: chain_number,
        });
        self.emit_progress(super::progress::ProgressEvent::TurnDecision {
            decision: "auto_continue".to_string(),
            detail: format!(
                "checkpointed and chaining continue_execution ({}/{})",
                chain_number,
                super::loop_control::MAX_AUTO_CONTINUES
            ),
        });
        self.emit_event(AgentEvent::Status {
            message: format!(
                "Iteration cap reached on a productive run — checkpointing and continuing automatically (continuation {}/{})",
                chain_number,
                super::loop_control::MAX_AUTO_CONTINUES
            ),
        });

        // Mirror `Agent::resume`: the continued segment gets a fresh iteration
        // budget (iteration → 0, cap → original, adaptive extensions → fresh)
        // while the step counter keeps counting across the chain.
        self.loop_control.reset_budget_for_resume();
        true
    }

    #[cfg(test)]
    async fn maybe_auto_continue(&mut self, task_description: &str) -> Option<Result<()>> {
        if !self.prepare_auto_continue(task_description) {
            return None;
        }
        Some(self.continue_execution_segment_boxed().await)
    }

    async fn run_execution_loop(&mut self, task_description: &str, mode: LoopMode) -> Result<()> {
        let mut current_task = task_description.to_string();
        let mut current_mode = mode;
        let result = loop {
            // Each segment classifies its own outcome; a stale verdict from a
            // previous segment must not decide this one's exit status.
            self.last_run_failure_mode = None;
            // A resumed loop may start directly in Executing.
            self.lifecycle_note_loop_state();
            let root = self.tools.workspace_root().clone();
            match self
                .run_execution_loop_inner_boxed(root, &current_task, current_mode)
                .await
            {
                Ok(LoopSegmentExit::AutoContinue) => {
                    let next_root = self.tools.workspace_root().clone();
                    current_task = crate::tools::workspace_root::scope(
                        next_root,
                        self.prepare_continue_execution_in_root(),
                    )
                    .await;
                    current_mode = LoopMode::Resume;
                }
                Ok(LoopSegmentExit::Finished) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        // The client raises typed budget stops mid-call: WallClockBudgetExceeded
        // (deadline hit an in-flight call), CallTimeBudgetExceeded (one call
        // past agent.max_call_secs) and UsageBudgetExceeded (token/cost cap).
        // The planning arm returns them directly without classifying, so the
        // run ended with no failure mode (no TIMEOUT tag, no task_failed
        // event, no partial). Classify every such stop here, on every path,
        // exactly as `enforce_hard_budgets` does, using the typed cause's own
        // message so the classifier sees the canonical wording.
        if let Err(e) = &result {
            let budget_reason = e.chain().find_map(|c| {
                if let Some(w) = c.downcast_ref::<crate::api::client::WallClockBudgetExceeded>() {
                    Some(w.to_string())
                } else if let Some(t) =
                    c.downcast_ref::<crate::api::client::CallTimeBudgetExceeded>()
                {
                    Some(t.to_string())
                } else {
                    c.downcast_ref::<crate::api::client::UsageBudgetExceeded>()
                        .map(|u| u.to_string())
                }
            });
            if let Some(reason) = budget_reason.filter(|_| !self.failure_mode_finalized) {
                self.record_typed_task_outcome(
                    task_description,
                    Outcome::Partial,
                    OutcomeDetail::Failure(&reason),
                );
                self.finalize_failure_mode(RunOutcome::Failed { reason })
                    .await;
            }
        }
        let result = failure_verdict_as_error(result, self.last_run_failure_mode.as_ref());
        match &result {
            Ok(()) => {
                // Carry the final answer (may be empty if it already streamed
                // live and was committed turn-by-turn — the TUI treats an empty
                // message as "just finalize", avoiding a duplicate/placeholder
                // line). Emit `AgentEvent::Completed` ONLY when `is_clean_success()`
                // is true; caveated non-failures emit `CompletedWithCaveat`.
                let message = self.last_assistant_response.trim().to_string();
                match self.last_run_failure_mode.as_ref() {
                    Some(fm) if fm.is_clean_success() => {
                        self.emit_terminal_event_once(AgentEvent::Completed { message });
                    }
                    Some(fm) => {
                        let caveat = fm
                            .clean_success_caveat()
                            .unwrap_or_else(|| "outcome not verified clean".to_string());
                        self.emit_micro_tip_once(
                            crate::cli::tour_cmd::MicroTipKind::CompletedWithCaveat,
                        );
                        self.emit_terminal_event_once(AgentEvent::CompletedWithCaveat {
                            message,
                            caveat,
                        });
                    }
                    None => {
                        self.emit_micro_tip_once(
                            crate::cli::tour_cmd::MicroTipKind::CompletedWithCaveat,
                        );
                        self.emit_terminal_event_once(AgentEvent::CompletedWithCaveat {
                            message,
                            caveat: "outcome not classified".to_string(),
                        });
                    }
                }
            }
            Err(e) => {
                // A cancellation can be raised from deep in the loop (e.g. a
                // provider call aborted by shutdown), not only at the top-of-loop
                // check. Persist resumable state here so EVERY cancellation exit
                // saves exactly one checkpoint before the terminal event.
                if self.is_cancelled() {
                    if let Err(ce) = self.save_checkpoint(task_description) {
                        warn!("Failed to save cancelled checkpoint: {}", ce);
                    }
                } else if self.best_snapshot.has_snapshot() {
                    // Submit the best state, not the last state (six-model
                    // consult, Opus 5: a task 80% green at minute 30 submits
                    // a broken edit at minute 60 without this).
                    self.restore_best_snapshot_after_failure().await;
                }
                self.publish_phi_failure_if_unfinished();
                self.emit_terminal_event_once(AgentEvent::Error {
                    message: e.to_string(),
                });
            }
        }
        // Every exit of the loop — completion, failure, budget stop, timeout,
        // interruption — reaches this line, so the learning stores see every
        // terminal outcome, not only the completions.
        self.record_terminal_telemetry(&result);
        result
    }

    /// Enforce the hard budget caps (token count, USD cost, wall-clock).
    ///
    /// Returns `Ok(())` when no cap is exceeded. When a cap is crossed the
    /// run is recorded as `Outcome::Partial`, the failure mode is finalized,
    /// and the method bails with the same reason string the inline checks
    /// used previously — so callers see an `Err` containing the canonical
    /// message (e.g. "Token budget exhausted: ...").
    ///
    /// Called both at the top of each loop iteration (before a billable step
    /// runs) **and** after a billable step completes, so a final LLM call that
    /// pushes cumulative usage past a cap stops the run instead of letting the
    /// over-budget response report success.
    pub(super) async fn enforce_hard_budgets(&mut self, task_description: &str) -> Result<()> {
        self.sync_api_usage();
        if let Some(max_budget) = self.config.agent.max_budget_tokens.filter(|&b| b > 0) {
            let total = self.cumulative_token_usage.total;
            if total >= max_budget {
                let reason = format!("Token budget exhausted: {} >= {} tokens", total, max_budget);
                warn!("{}", reason);
                self.record_typed_task_outcome(
                    task_description,
                    Outcome::Partial,
                    OutcomeDetail::Failure(&reason),
                );
                self.finalize_failure_mode(RunOutcome::Failed {
                    reason: reason.clone(),
                })
                .await;
                anyhow::bail!("{}", reason);
            }
        }
        if let Some(max_cost) = self.config.agent.max_cost_usd.filter(|&c| c > 0.0) {
            if self.cumulative_cost_usd >= max_cost {
                let reason = format!(
                    "Cost budget exhausted: ${:.4} >= ${:.4}",
                    self.cumulative_cost_usd, max_cost
                );
                warn!("{}", reason);
                self.record_typed_task_outcome(
                    task_description,
                    Outcome::Partial,
                    OutcomeDetail::Failure(&reason),
                );
                self.finalize_failure_mode(RunOutcome::Failed {
                    reason: reason.clone(),
                })
                .await;
                anyhow::bail!("{}", reason);
            }
        }
        if let Some(max_secs) = self.config.agent.max_wall_secs.filter(|&s| s > 0) {
            let elapsed = self.budget_elapsed_secs();
            if elapsed >= max_secs {
                let reason = format!("Wall-clock timeout: {}s >= {}s", elapsed, max_secs);
                warn!("{}", reason);
                self.record_typed_task_outcome(
                    task_description,
                    Outcome::Partial,
                    OutcomeDetail::Failure(&reason),
                );
                self.finalize_failure_mode(RunOutcome::Failed {
                    reason: reason.clone(),
                })
                .await;
                anyhow::bail!("{}", reason);
            }
        }
        Ok(())
    }

    /// Record the task's cancellation/shutdown exit once and return the
    /// shared typed cancellation error (`AgentError::for_current_shutdown()`).
    fn cancellation_loop_exit(&mut self, task_description: &str) -> anyhow::Error {
        let err = crate::errors::AgentError::for_current_shutdown();
        let (user_msg, outcome_msg) = match &err {
            crate::errors::AgentError::Terminated(_) => {
                ("[Task terminated by SIGTERM]", "Task terminated by SIGTERM")
            }
            crate::errors::AgentError::CancelledWithReason(_) => {
                ("[Task cancelled by timeout]", "Task cancelled by timeout")
            }
            _ => ("[Task interrupted by user]", "Task interrupted by user"),
        };
        cli_println!(
            "{}",
            format!("\n⚡ Interrupted ({outcome_msg})").bright_yellow()
        );
        self.messages.push(Message::user(user_msg));
        // An external stop is the run's outcome, not an error the
        // agent made: a status, so it never reaches the error learner.
        self.record_typed_task_outcome(
            task_description,
            Outcome::Abandoned,
            OutcomeDetail::Status(outcome_msg),
        );
        err.into()
    }

    async fn run_execution_loop_inner(
        &mut self,
        task_description: &str,
        mode: LoopMode,
    ) -> Result<LoopSegmentExit> {
        #[cfg(feature = "resilience")]
        let mut recovery_attempts = 0u32;
        // Ungated hard backstop: count error-recovery entries between successful
        // tool continuations (consecutive cap) AND over the whole run (lifetime
        // cap — see MAX_RUN_ERROR_RECOVERIES). Independent of the resilience
        // feature and of the per-branch recovery paths (context-overflow /
        // visual / generic), so a recurring error that keeps returning to
        // Executing terminates instead of burning the entire max_iterations
        // budget — also when successful steps interleave with it.
        let mut error_recoveries = ErrorRecoveryBudget::default();
        // Tighter bound for context-overflow compress-and-retry: see
        // MAX_CONSECUTIVE_CONTEXT_OVERFLOW_RECOVERIES. Reset with the generic
        // counter on every successful continuation.
        let mut consecutive_context_overflow_recoveries = 0u32;
        // Tighter bound for proxy/tunnel gateway timeouts (ERR_NGROK_3004):
        // `request_step_completion_with_reasoning_recovery` already retries
        // once with streaming + stepped-down thinking inside the turn, so
        // looping 4×300s in ErrorRecovery burns 20 minutes of wall budget.
        let mut consecutive_gateway_timeout_recoveries = 0u32;

        // Bounded guard: track consecutive planning turns that make no progress
        // (no tool calls / no state transition). Planning does not consume the
        // iteration budget, so without this guard the model could spin forever
        // in the Planning state re-entering planning when the LLM returns plain
        // text with no tool calls. After a small cap, force a transition to
        // Executing so the normal iteration budget and progress guards apply.
        let mut consecutive_planning_no_progress = 0u32;
        const MAX_CONSECUTIVE_PLANNING_NO_PROGRESS: u32 = 4;
        // Planning is the run's first, most fragile turn. A transient provider
        // outage that outlasts the client's per-request retry budget must not
        // instantly kill an unattended run — retry a few times with backoff.
        const MAX_PLANNING_RETRIES: u32 = 3;

        // Phase names are discovered as the run proceeds rather than fixed up
        // front: only planning is known before the first turn, and each
        // execution step is appended when it is actually taken. A fixed
        // plan/execute pair cannot represent a retry, an error recovery, or a
        // run that needed nine steps instead of one.
        // Open-ended from the start: the run's total is unknown, so even the
        // planning phase renders as "Planning · Ns elapsed", never "[1/1] 0%".
        let mut progress = output::TaskProgress::open_ended(&["Planning"]);
        if mode == LoopMode::NewTask {
            progress.start_phase();
        }

        let planning_label = if mode == LoopMode::NewTask {
            "Start"
        } else {
            "Resume"
        };

        // Push each iteration-limit warning band (80%, 90%) at most once, instead
        // of every iteration past the threshold (which piled up duplicate system
        // messages and wasted context — GLM-5.2 finding on task_runner.rs).
        let mut last_warned_band = 0u8;
        while let Some(state) = self.loop_control.next_state() {
            // Adaptive turn budget: the iteration cap just tripped. If the
            // recent turns show real forward progress, grant ONE bounded
            // extension and keep working instead of aborting productive
            // deep-review runs (qwen capstone: died at the 30-turn cap with
            // 23 productive tool calls and no derailment).
            let state = match state {
                AgentState::Failed { ref reason }
                    if reason == super::loop_control::MAX_ITERATIONS_STOP_REASON =>
                {
                    match self.maybe_extend_iteration_budget() {
                        Some(resumed) => resumed,
                        None => state.clone(),
                    }
                }
                other => other,
            };
            // Self-healing restores can move the loop to Executing outside
            // set_loop_state; keep the task lifecycle in step.
            self.lifecycle_note_loop_state();
            // Liveness heartbeat: a turning loop stays healthy on the health
            // endpoint; a hung process stops pinging and goes stale so a
            // systemd/k8s watchdog can restart it.
            crate::supervision::health::record_heartbeat();
            let band = self.loop_control.approaching_limit_band();
            if band > last_warned_band {
                if let Some(warning) = self.loop_control.approaching_limit_warning() {
                    self.messages.push(Message::system(warning));
                }
                last_warned_band = band;
            }
            // Loop 12: one-time verification-deadline directive — at 60% of the
            // iteration budget with no passing verification, converge NOW.
            self.maybe_inject_verification_deadline_directive();
            // Wall-clock commit-mode bands (65% / 85%), each once per task.
            self.maybe_inject_commit_mode_directive();
            // Wrap-up (once, whichever limit first): remaining wall time,
            // tokens or cost below the reserve measured from this run's own
            // call latency / per-turn usage.
            self.maybe_inject_wrap_up();
            // Limit acceptance: a citation-rejected draft is pending and not
            // even one more turn fits the deadline or the budget — finish
            // with that draft (⚠️, "citations not corrected: …") instead of
            // starting a turn the limit will cut off (val083 b2_350000).
            //
            // An EXHAUSTED hard budget (tokens, cost, wall time on the agent's
            // own clock, which includes time from earlier sessions on resume)
            // is checked first. It fails as a timeout/budget stop with the
            // PARTIAL label for every task class, never "Completed" with
            // exit 0 (review D-b, 0.9.1).
            self.enforce_hard_budgets(task_description).await?;
            if self.is_cancelled() {
                return Err(self.cancellation_loop_exit(task_description));
            }
            if let Some(draft) = self.take_rejected_draft_at_limit() {
                // The draft never reached the requirements audit (the citation
                // gate runs first). No turn fits, so the audit steps aside
                // without a model call and records NOT PERFORMED.
                let read_only = self.current_task_is_read_only();
                // Boxed: the run-loop future is already near the debug stack
                // limit under auto-continue re-entry; the audit future is large.
                if Box::pin(self.requirements_audit_at_limit(read_only))
                    .await
                    .is_none()
                    && self
                        .check_stop_hooks_before_completion(true)
                        .await
                        .is_none()
                {
                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }
                    output::final_answer(&draft);
                    record_state_transition("Executing", "Completed");
                    let fm = self.finalize_natural_completion(task_description).await;
                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }
                    self.settle_natural_completion(
                        &fm,
                        (mode == LoopMode::NewTask).then_some(&mut progress),
                        NaturalProgressAction::FinishAll,
                    );
                    return Ok(LoopSegmentExit::Finished);
                }
                if self.is_cancelled() {
                    return Err(self.cancellation_loop_exit(task_description));
                }
            }
            self.trim_message_history();
            if !matches!(state, AgentState::Failed { .. }) {
                // Safe point for the Tasks pane: a requested pause/edit happens
                // here, between steps, never inside a model or tool call.
                self.task_control_safe_point().await;

                // Surface the current step in the live TUI status bar so a
                // converging run is distinguishable from a stalled one (the TUI had
                // no step signal — step/iteration never reached it). Reuses the
                // existing Status event path; a no-op when there is no TUI emitter.
                // "Step N" only: max_iterations is a safety cap, not the task's
                // total, so "Step 2/400" read as 0.5% done (TUI log pane, 0.9.1).
                self.emit_event(AgentEvent::Status {
                    message: step_status_message(self.loop_control.current_step()),
                });
                // Hard limits: token budget, USD cost, and wall-clock timeout
                self.enforce_hard_budgets(task_description).await?;
            }

            if self.is_cancelled() {
                // Return a typed cancellation. `run_execution_loop` maps errors
                // to the single authoritative terminal Error event AND saves the
                // resumable checkpoint (one save for every cancellation exit);
                // returning Ok here would emit a misleading Completed event and
                // make headless callers exit 0.
                return Err(self.cancellation_loop_exit(task_description));
            }

            match state {
                AgentState::Planning => {
                    let _span = enter_agent_step("Planning", 0);
                    record_state_transition(planning_label, "Planning");
                    if mode == LoopMode::NewTask {
                        output::phase_transition(planning_label, "Planning");
                        self.emit_event(AgentEvent::Status {
                            message: "Planning...".to_string(),
                        });
                    } else {
                        cli_println!("{}", "📋 Planning...".bright_yellow());
                    }

                    self.cognitive_state.set_phase(CyclePhase::Plan);

                    let has_tool_calls = {
                        let mut planning_attempt = 0u32;
                        // One bounded reasoning step-down retry per planning
                        // turn (same recovery as the execution turn): set once
                        // a planning call exhausts its budget on hidden
                        // reasoning, never re-armed.
                        let mut planning_step_down: Option<crate::api::client::ReasoningStepDown> =
                            None;
                        let mut planning_gateway_step_down = false;
                        let mut planning_endpoint_scout_used = false;
                        loop {
                            let thinking =
                                if planning_step_down.is_some() || planning_gateway_step_down {
                                    crate::api::ThinkingMode::StepDown(Some(
                                        crate::config::TurnWorkload::Planning,
                                    ))
                                } else {
                                    crate::api::ThinkingMode::Workload(
                                        crate::config::TurnWorkload::Planning,
                                    )
                                };
                            match self.plan_with_thinking_boxed(thinking).await {
                                Ok(has_tool_calls) => break has_tool_calls,
                                Err(e) => {
                                    if !planning_endpoint_scout_used
                                        && !self.is_cancelled()
                                        && !self.offline_fallback.is_active()
                                        && !crate::boot::offline_fallback::is_offline_forced(
                                            &self.config,
                                        )
                                        && crate::boot::endpoint_scout::is_endpoint_down_error(
                                            &format!("{e:#}"),
                                        )
                                        && endpoint_scout_opted_in()
                                    {
                                        planning_endpoint_scout_used = true;
                                        if let Ok(Some(report)) = self
                                            .recover_unreachable_endpoint_with_functiongemma(true)
                                            .await
                                        {
                                            let summary = report.summary_line();
                                            warn!("{summary}");
                                            cli_println!("{} {}", "🦊".cyan(), summary);
                                            self.emit_event(AgentEvent::Status {
                                                message: summary,
                                            });
                                            continue;
                                        }
                                    }
                                    if !self.offline_fallback.is_active()
                                        && !self.is_cancelled()
                                        && crate::boot::offline_fallback::should_auto_offline_fallback(
                                            &self.config,
                                        )
                                        && crate::boot::offline_fallback::is_offline_connectivity_error(
                                            &format!("{e:#}"),
                                        )
                                    {
                                        let air_gap =
                                            crate::boot::offline_fallback::is_offline_forced(
                                                &self.config,
                                            );
                                        match self.activate_offline_fallback_live(None, air_gap).await
                                        {
                                            Ok(banner) => {
                                                self.offline_fallback
                                                    .queue_deep_synthesis_task(task_description);
                                                warn!("{banner}");
                                                cli_println!("  {}", banner);
                                                self.emit_event(AgentEvent::Status {
                                                    message: banner,
                                                });
                                                continue;
                                            }
                                            Err(fallback_err) => {
                                                warn!(
                                                    "Offline neural fallback unavailable: {fallback_err:#}"
                                                );
                                            }
                                        }
                                    }
                                    if (crate::errors::is_gateway_timeout_error(&e)
                                        || crate::errors::is_stream_truncated_error(&e)
                                        || (crate::errors::is_call_time_budget_error(&e)
                                            && self.has_explicit_reasoning_to_step_down()))
                                        && !self.is_cancelled()
                                        && !planning_gateway_step_down
                                    {
                                        planning_gateway_step_down = true;
                                        self.force_non_streaming = false;
                                        let detail = format!(
                                            "{e} — retrying planning turn once over streaming with stepped-down reasoning"
                                        );
                                        warn!("{detail}");
                                        cli_println!("{} {}", "⚠".yellow(), detail);
                                        self.emit_progress(
                                            super::progress::ProgressEvent::TurnDecision {
                                                decision: "gateway_timeout_retry".to_string(),
                                                detail,
                                            },
                                        );
                                        continue;
                                    }
                                    // Reasoning-budget exhaustion is not a
                                    // transient failure: re-sending the same
                                    // request burns the budget again. Retry
                                    // ONCE with reasoning stepped down; a
                                    // second exhaustion (or no lower setting)
                                    // is terminal, typed, and names the retry.
                                    let e = match crate::errors::reasoning_budget_exhaustion(&e) {
                                        Some((reasoning_chars, None)) if !self.is_cancelled() => {
                                            match &planning_step_down {
                                                None => match self.begin_reasoning_step_down(
                                                    reasoning_chars,
                                                    "planning turn",
                                                ) {
                                                    Ok(step) => {
                                                        planning_step_down = Some(step);
                                                        continue;
                                                    }
                                                    Err(no_retry) => no_retry,
                                                },
                                                Some(step) => self.reasoning_step_down_failed(
                                                    reasoning_chars,
                                                    step,
                                                ),
                                            }
                                        }
                                        _ => e,
                                    };
                                    let reasoning_exhausted =
                                        crate::errors::reasoning_budget_exhaustion(&e).is_some();
                                    // Persist resumable state before we risk giving up,
                                    // so the task can be resumed even if planning
                                    // ultimately fails on the first turn.
                                    if let Err(ce) = self.save_checkpoint(task_description) {
                                        warn!("Failed to checkpoint after planning error: {}", ce);
                                    }
                                    planning_attempt += 1;
                                    // A terminal 4xx from the API (e.g. 401
                                    // from a missing/invalid key) can never
                                    // succeed on retry — fail fast so the user
                                    // sees the remediation hint immediately
                                    // instead of after duplicated retries.
                                    // Fatal loop errors (EMPTY_RESPONSE_LOOP,
                                    // NONTERM_PROSE_NO_TOOL, ...) are terminal
                                    // for the same reason: their recovery was
                                    // already exhausted inside the step, so
                                    // retrying planning only duplicates a
                                    // request that is going to fail again.
                                    let terminal_client_error =
                                        super::assistant_response::is_terminal_api_client_error(&e);
                                    let gateway_exhausted = planning_gateway_step_down
                                        && (crate::errors::is_gateway_timeout_error(&e)
                                            || crate::errors::is_stream_truncated_error(&e));
                                    if self.is_cancelled()
                                        || planning_attempt >= MAX_PLANNING_RETRIES
                                        || terminal_client_error
                                        || reasoning_exhausted
                                        || gateway_exhausted
                                        || is_fatal_loop_error(&e)
                                    {
                                        if mode == LoopMode::NewTask {
                                            self.emit_event(AgentEvent::Error {
                                                message: format!("Planning failed: {}", e),
                                            });
                                        }
                                        self.record_typed_task_outcome(
                                            task_description,
                                            Outcome::Failure,
                                            OutcomeDetail::Failure(&e.to_string()),
                                        );
                                        return Err(e);
                                    }
                                    // A context-window overflow will fail
                                    // identically on retry unless the history
                                    // shrinks first — compress before the
                                    // (bounded) planning retry. No backoff: the
                                    // provider is healthy, the payload changed.
                                    if crate::errors::is_context_overflow_error(&e) {
                                        warn!(
                                            "Planning hit a context-window overflow (attempt {}/{}) — hard-compressing before retry",
                                            planning_attempt, MAX_PLANNING_RETRIES
                                        );
                                        self.hard_compress_logged(
                                            "hard_overflow",
                                            "planning request hit a context-window overflow",
                                        );
                                        self.trim_message_history();
                                        continue;
                                    }
                                    let backoff = std::time::Duration::from_secs(
                                        2u64.saturating_pow(planning_attempt).min(30),
                                    );
                                    warn!(
                                        "Planning failed (attempt {}/{}): {} — retrying in {:?}",
                                        planning_attempt, MAX_PLANNING_RETRIES, e, backoff
                                    );
                                    tokio::time::sleep(backoff).await;
                                }
                            }
                        }
                    };

                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }

                    // A planning response with no tool calls may already BE the
                    // final answer for a plain chat / analysis task. Accept it
                    // right here — under the same sanity gates the execution
                    // path applies (execution.rs:650-687) — instead of falling
                    // through to Executing, which would spend a second streaming
                    // call only for the model to repeat the same answer (the TUI
                    // then renders it twice).
                    if !has_tool_calls {
                        if let Some(answer) = self.planning_answer_ready_to_finalize().await {
                            // The planning call was billable; a crossed cap must
                            // stop the run rather than report success over budget
                            // (same post-step enforcement the Executing arm applies).
                            self.enforce_hard_budgets(task_description).await?;
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            if self
                                .check_stop_hooks_before_completion(true)
                                .await
                                .is_none()
                            {
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                output::final_answer(&answer);
                                self.last_assistant_response = answer;
                                record_state_transition("Planning", "Completed");
                                let fm = self.finalize_natural_completion(task_description).await;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                self.settle_natural_completion(
                                    &fm,
                                    (mode == LoopMode::NewTask).then_some(&mut progress),
                                    NaturalProgressAction::CompleteCurrentPhase,
                                );
                                return Ok(LoopSegmentExit::Finished);
                            }
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                        }
                        if self.is_cancelled() {
                            return Err(self.cancellation_loop_exit(task_description));
                        }
                        // Bounded planning guard: if planning returned no tool calls,
                        // count it as a no-progress turn. After a small cap, force a
                        // transition to Executing instead of re-planning forever
                        // (Planning does not consume the iteration budget).
                        consecutive_planning_no_progress += 1;
                        if consecutive_planning_no_progress >= MAX_CONSECUTIVE_PLANNING_NO_PROGRESS
                        {
                            warn!(
                                "Planning made no progress {} consecutive turns — forcing transition to Executing",
                                consecutive_planning_no_progress
                            );
                            consecutive_planning_no_progress = 0;
                            // Inject a directive so the model knows to act.
                            self.messages.push(Message::user(
                                "<selfware_system_directive>\n\
                                 Planning has not produced any tool calls after multiple attempts. \
                                 Stop planning and start executing now: read a file, run a search, \
                                 or take any concrete action.\n\
                                 </selfware_system_directive>"
                                    .to_string(),
                            ));
                            // Fall through to the normal Planning→Executing
                            // transition so the iteration budget applies.
                        }
                    } else {
                        consecutive_planning_no_progress = 0;
                    }

                    record_state_transition("Planning", "Executing");
                    if mode == LoopMode::NewTask {
                        output::phase_transition("Planning", "Executing");
                        self.emit_event(AgentEvent::Status {
                            message: "Executing...".to_string(),
                        });
                        progress.complete_phase();
                    }
                    self.transition_from_planning_to_executing()?;

                    // A planning turn is billable (plan() records tokens + cost).
                    // If it pushed us over a hard cap, stop BEFORE executing the
                    // planned tool calls — those can mutate files. Without this,
                    // the only budget check is at the top of the *next* iteration,
                    // a full tool batch too late.
                    self.enforce_hard_budgets(task_description).await?;

                    match self
                        .execute_planned_tool_calls_if_any_boxed(
                            task_description,
                            has_tool_calls,
                            1,
                        )
                        .await
                    {
                        Ok(PlannedToolExecution::Interrupted) => {
                            return Err(self.cancellation_loop_exit(task_description));
                        }
                        Ok(PlannedToolExecution::Completed) => {
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            #[cfg(feature = "resilience")]
                            {
                                let _ = &recovery_attempts;
                                self.reset_self_healing_retry();
                            }
                            record_state_transition("Executing", "Completed");
                            let fm = self.finalize_natural_completion(task_description).await;
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            // A failure-classified completion (e.g. a required
                            // edit never landed) must not emit `Completed`:
                            // the wrapper turns it into a typed error and
                            // emits the single terminal `Error` event.
                            if fm.kind.is_nonfailure() {
                                let message = self.last_assistant_response.trim().to_string();
                                if fm.is_clean_success() {
                                    self.emit_terminal_event_once(AgentEvent::Completed {
                                        message,
                                    });
                                } else {
                                    let caveat = fm.clean_success_caveat().unwrap_or_else(|| {
                                        "outcome not verified clean".to_string()
                                    });
                                    self.emit_micro_tip_once(
                                        crate::cli::tour_cmd::MicroTipKind::CompletedWithCaveat,
                                    );
                                    self.emit_terminal_event_once(
                                        AgentEvent::CompletedWithCaveat { message, caveat },
                                    );
                                }
                            }
                            self.settle_natural_completion(&fm, None, NaturalProgressAction::None);
                            return Ok(LoopSegmentExit::Finished);
                        }
                        Ok(PlannedToolExecution::Continued) => {
                            #[cfg(feature = "resilience")]
                            {
                                recovery_attempts = 0;
                                self.reset_self_healing_retry();
                            }
                            error_recoveries.note_progress();
                            consecutive_context_overflow_recoveries = 0;
                            consecutive_gateway_timeout_recoveries = 0;
                            self.rigor_mode = false;
                            self.rigor_directive_injected = false;
                        }
                        Ok(PlannedToolExecution::NoToolCalls) => {}
                        Err(e) => {
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            warn!("Initial execution failed: {}", e);

                            if is_confirmation_error(&e) {
                                self.confirmation_stop_tool =
                                    crate::errors::confirmation_required_tool(&e);
                                record_state_transition("Planning", "Failed");
                                if let Some(ref mut checkpoint) = self.current_checkpoint {
                                    checkpoint.log_error(0, e.to_string(), false);
                                }
                                self.set_loop_state(AgentState::Failed {
                                    reason: e.to_string(),
                                })?;
                                continue;
                            }

                            if is_fatal_loop_error(&e) {
                                record_state_transition("Planning", "Failed");
                                if let Some(ref mut checkpoint) = self.current_checkpoint {
                                    checkpoint.log_error(0, e.to_string(), false);
                                }
                                self.set_loop_state(AgentState::Failed {
                                    reason: e.to_string(),
                                })?;
                                continue;
                            }

                            // No-action during planning is recoverable — reset and retry
                            if is_no_action_error(&e) {
                                warn!("No-action during planning — resetting and retrying");
                                self.reset_no_action_prompt_state();
                                self.messages.push(Message::user(
                                    "<selfware_system_directive>\n\
                                     Planning failed because you described intent without calling tools. \
                                     Start by reading a relevant file or searching the codebase.\n\
                                     </selfware_system_directive>"
                                        .to_string(),
                                ));
                            }

                            self.cognitive_state
                                .working_memory
                                .fail_step(1, &e.to_string());
                            self.cognitive_state
                                .fail_operational_step(1, &e.to_string());
                            if let Some(ref mut checkpoint) = self.current_checkpoint {
                                checkpoint.log_error(0, e.to_string(), true);
                            }
                            self.set_loop_state(AgentState::ErrorRecovery {
                                error: recovery_error_text(&e),
                            })?;
                        }
                    }

                    if let Err(e) = self.save_checkpoint(task_description) {
                        warn!("Failed to save checkpoint: {}", e);
                    }
                }
                AgentState::Executing { step } => {
                    let _span = enter_agent_step("Executing", step);

                    // Rigor mode directive injection (Increment 3): when
                    // rigor_mode is active and we haven't yet injected the
                    // careful-mode directive for this episode, inject it now
                    // so the model sees it before its next action. The
                    // directive is injected exactly once per rigor episode.
                    if self.rigor_mode && !self.rigor_directive_injected {
                        self.messages
                            .push(Message::system(Self::careful_mode_directive().to_string()));
                        self.rigor_directive_injected = true;
                    }

                    // The descriptive step line ("📝 Step N → <action>") is printed
                    // inside execute_step_internal once the model's response is known;
                    // a generic "Executing" here would just be uninformative noise.
                    if let Some(task_id) =
                        self.current_checkpoint.as_ref().map(|c| c.task_id.clone())
                    {
                        self.cognitive_state.start_operational_step(
                            &task_id,
                            step + 1,
                            &format!("Execution step {}", step + 1),
                        );
                    }
                    if let Some(progress_msg) = self.build_progress_injection(step) {
                        self.messages.push(Message::system(progress_msg));
                    }
                    if mode == LoopMode::NewTask {
                        // One phase per executed step. The previous curve
                        // ((step + 1) * 0.1) reported a fraction of a fixed
                        // two-phase script, so it read "50%" for the first step
                        // of a one-step run and never reflected the steps
                        // actually taken.
                        progress.begin_step(step);
                    }
                    // Phase-2 synthesis: if the model gathered data but can't
                    // produce a text answer, make a tool-free API call.
                    if let Some(ref synthesis_task) = self.pending_synthesis.take() {
                        info!("Running phase-2 synthesis for stuck model");
                        match self.synthesize_answer(synthesis_task).await {
                            Ok(Some(answer)) => {
                                // synthesize_answer is billable. Enforce hard
                                // budgets BEFORE the auto-write branch below —
                                // otherwise an over-budget synthesis writes
                                // generated code to disk (execute_tool_batch)
                                // before ever being stopped.
                                self.enforce_hard_budgets(task_description).await?;
                                // Check if synthesis produced code that should be
                                // written to a file instead of accepted as text.
                                if super::execution::contains_unwritten_code(&answer) {
                                    if let Some((path, code)) =
                                        super::execution::extract_code_and_path(&answer).await
                                    {
                                        info!("Synthesis produced code — auto-writing to {}", path);
                                        match self
                                            .execute_fence_auto_write_batch(&path, &code)
                                            .await
                                        {
                                            Ok(Ok(())) => {
                                                self.consecutive_read_only_steps = 0;
                                                self.seen_read_targets.clear();
                                                self.has_written_any_file = true;
                                                self.terminal_guard_hits = 0;
                                                let verify_directive = auto_write_verification_directive(
                                                    super::verification_scope::cargo_applies_to_task(
                                                        &self.verification_task_root(),
                                                    ),
                                                );
                                                self.messages.push(Message::user(
                                                    format!(
                                                        "<selfware_system_directive>\n\
                                                         Code from your response was auto-written to file. \
                                                         {verify_directive}\n\
                                                         </selfware_system_directive>"
                                                    )
                                                    .to_string(),
                                                ));
                                            }
                                            Ok(Err(reason)) => {
                                                if self.is_cancelled() {
                                                    return Err(self
                                                        .cancellation_loop_exit(task_description));
                                                }
                                                warn!(
                                                    "Auto-write from synthesis did not write file: {}",
                                                    reason
                                                );
                                                let verify_directive = auto_write_verification_directive(
                                                    super::verification_scope::cargo_applies_to_task(
                                                        &self.verification_task_root(),
                                                    ),
                                                );
                                                self.messages.push(Message::user(format!(
                                                    "<selfware_system_directive>\n\
                                                     Auto-writing the code from your response FAILED: {reason}. \
                                                     Nothing was written to disk. Apply the change yourself \
                                                     with file_edit (or file_read any missing line range first; \
                                                     use file_write only for new files or files already read in full), \
                                                     then {verify_directive}\n\
                                                     </selfware_system_directive>"
                                                )));
                                            }
                                            Err(e) => {
                                                if self.is_cancelled() {
                                                    return Err(self
                                                        .cancellation_loop_exit(task_description));
                                                }
                                                if super::is_cancellation_or_hard_budget_error(&e) {
                                                    return Err(e);
                                                }
                                                // Honest status (AGENTS.md rule 3): the write
                                                // did not happen, so say so — do NOT claim the
                                                // code is on disk or credit a file write.
                                                warn!("Auto-write from synthesis failed: {}", e);
                                                let verify_directive = auto_write_verification_directive(
                                                    super::verification_scope::cargo_applies_to_task(
                                                        &self.verification_task_root(),
                                                    ),
                                                );
                                                self.messages.push(Message::user(format!(
                                                    "<selfware_system_directive>\n\
                                                     Auto-writing the code from your response FAILED: {e}. \
                                                     Nothing was written to disk. Write the code yourself \
                                                     with file_write, then {verify_directive}\n\
                                                     </selfware_system_directive>"
                                                )));
                                            }
                                        }
                                        // Don't complete — let the agent verify
                                        continue;
                                    }
                                    // Has code but can't extract path — skip synthesis completion
                                    info!("Synthesis produced unwritable code — continuing loop");
                                    continue;
                                }
                                // A synthesized answer must clear the same gates as a normal final
                                // answer, otherwise phase-2 synthesis is a backdoor that completes a task
                                // the completion gate would reject.
                                if super::recovery::strip_think_blocks(&answer)
                                    .trim()
                                    .is_empty()
                                {
                                    info!("Synthesis produced an empty answer after stripping think blocks — continuing normal loop");
                                    continue;
                                }
                                // Same progress-note predicate as every other
                                // final-answer path: a synthesis that only
                                // announces its next read is not the answer
                                // (the gate below judges the stored response,
                                // not this synthesized text).
                                if super::verification::is_incomplete_action_response(&answer) {
                                    info!("Synthesis produced a progress note — continuing normal loop");
                                    self.messages.push(Message::user(
                                        super::verification::PROGRESS_NOTE_NUDGE.to_string(),
                                    ));
                                    continue;
                                }
                                Box::pin(self.attribute_blocking_failures()).await;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                let gate_verdict = self.check_completion_gate().await;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                if let Some(gate_msg) = gate_verdict {
                                    info!(
                                        "Synthesis answer rejected by completion gate: {}",
                                        gate_msg
                                    );
                                    // Same visibility gap as the normal path:
                                    // the rejection only reaches the model.
                                    output::gate_blocked(&gate_msg);
                                    self.messages.push(Message::user(format!(
                                        "<selfware_system_directive>\n{}\n</selfware_system_directive>",
                                        gate_msg
                                    )));
                                    continue;
                                }
                                // Synthesis made a billable LLM call; a crossed
                                // cap must stop the run rather than let an
                                // over-budget synthesized answer report success
                                // (the post-step check on the normal path does
                                // not cover this synthesis-completion branch).
                                self.enforce_hard_budgets(task_description).await?;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                if let Some(hook_err) =
                                    self.check_stop_hooks_before_completion(true).await
                                {
                                    if self.is_cancelled() {
                                        return Err(self.cancellation_loop_exit(task_description));
                                    }
                                    output::gate_blocked(&format!("Stop hook failed: {hook_err}"));
                                    continue;
                                }
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                output::final_answer(&answer);
                                self.last_assistant_response = answer;
                                record_state_transition("Executing", "Completed");
                                let fm = self.finalize_natural_completion(task_description).await;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                self.settle_natural_completion(
                                    &fm,
                                    (mode == LoopMode::NewTask).then_some(&mut progress),
                                    NaturalProgressAction::CompleteCurrentPhase,
                                );
                                return Ok(LoopSegmentExit::Finished);
                            }
                            Ok(None) => {
                                info!("Synthesis returned empty — continuing normal loop");
                            }
                            Err(e) => {
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                if super::is_cancellation_or_hard_budget_error(&e) {
                                    return Err(e);
                                }
                                warn!("Synthesis failed: {} — continuing normal loop", e);
                            }
                        }
                    }

                    match self.execute_step_with_logging_boxed(task_description).await {
                        Ok(completed) => {
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            #[cfg(feature = "resilience")]
                            {
                                recovery_attempts = 0;
                                self.reset_self_healing_retry();
                            }
                            error_recoveries.note_progress();
                            consecutive_context_overflow_recoveries = 0;
                            consecutive_gateway_timeout_recoveries = 0;
                            self.rigor_mode = false;
                            self.rigor_directive_injected = false;
                            // A billable step just ran; a crossed cap must stop the run rather than
                            // let a final response that overshot the budget still report success.
                            self.enforce_hard_budgets(task_description).await?;
                            if completed {
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                record_state_transition("Executing", "Completed");
                                let fm = self.finalize_natural_completion(task_description).await;
                                if self.is_cancelled() {
                                    return Err(self.cancellation_loop_exit(task_description));
                                }
                                self.settle_natural_completion(
                                    &fm,
                                    (mode == LoopMode::NewTask).then_some(&mut progress),
                                    NaturalProgressAction::CompleteCurrentPhase,
                                );
                                return Ok(LoopSegmentExit::Finished);
                            }
                            self.loop_control.increment_step()?;
                            self.reflect_on_step(step + 1).await;

                            if let Err(e) = self.save_checkpoint(task_description) {
                                warn!("Failed to save checkpoint: {}", e);
                            }
                        }
                        Err(e) => {
                            if self.is_cancelled() {
                                return Err(self.cancellation_loop_exit(task_description));
                            }
                            warn!("Step failed: {}", e);

                            if mode == LoopMode::NewTask {
                                self.emit_event(AgentEvent::Error {
                                    message: format!("Step {} failed: {}", step + 1, e),
                                });
                            }

                            // Confirmation errors (user denied) are truly fatal
                            if is_confirmation_error(&e) {
                                self.confirmation_stop_tool =
                                    crate::errors::confirmation_required_tool(&e);
                                record_state_transition("Executing", "Failed");
                                if let Some(ref mut checkpoint) = self.current_checkpoint {
                                    checkpoint.log_error(step, e.to_string(), false);
                                }
                                self.set_loop_state(AgentState::Failed {
                                    reason: e.to_string(),
                                })?;
                                continue;
                            }

                            if is_fatal_loop_error(&e) {
                                record_state_transition("Executing", "Failed");
                                if let Some(ref mut checkpoint) = self.current_checkpoint {
                                    checkpoint.log_error(step, e.to_string(), false);
                                }
                                self.set_loop_state(AgentState::Failed {
                                    reason: e.to_string(),
                                })?;
                                continue;
                            }

                            // No-action errors are recoverable — reset counters
                            // and inject a context nudge so the model can try again.
                            if is_no_action_error(&e) {
                                cli_println!(
                                    "{} {}",
                                    "⚠️ Agent stuck in action loop:".bright_yellow(),
                                    e
                                );
                                cli_println!(
                                    "{}",
                                    "Attempting recovery — injecting context refresh."
                                        .bright_yellow()
                                );
                                self.reset_no_action_prompt_state();
                                self.messages.push(Message::user(
                                    "<selfware_system_directive>\n\
                                     You were stuck describing intent without calling tools. \
                                     Your counters have been reset. Start fresh: read a file, \
                                     run a search, or take any concrete action now.\n\
                                     </selfware_system_directive>"
                                        .to_string(),
                                ));
                            }

                            record_state_transition("Executing", "ErrorRecovery");
                            self.cognitive_state
                                .working_memory
                                .fail_step(step + 1, &e.to_string());
                            self.cognitive_state
                                .fail_operational_step(step + 1, &e.to_string());
                            self.cognitive_state
                                .episodic_memory
                                .what_failed("execution", &e.to_string());

                            if let Some(ref mut checkpoint) = self.current_checkpoint {
                                checkpoint.log_error(step, e.to_string(), true);
                            }
                            self.set_loop_state(AgentState::ErrorRecovery {
                                error: recovery_error_text(&e),
                            })?;
                        }
                    }
                }
                AgentState::ErrorRecovery { error } => {
                    let _span = enter_agent_step("ErrorRecovery", self.loop_control.current_step());

                    self.emit_event(AgentEvent::Status {
                        message: "Recovering from error...".to_string(),
                    });
                    cli_println!("{} {}", "⚠️ Recovering from error:".bright_red(), error);

                    if mode == LoopMode::NewTask {
                        // Recovery is real work, and it used to have no phase at
                        // all — a run that spent several turns recovering looked
                        // like it was still on its last step.
                        progress.begin_phase("Recovery");
                    }

                    // Any pending checkpoint-restore recovery from an earlier
                    // ErrorRecovery pass failed to produce a clean step.
                    #[cfg(feature = "resilience")]
                    self.fail_pending_self_healing_recovery();

                    // Hard terminal for recurring errors (any recovery branch):
                    // the consecutive cap, and the lifetime cap that successful
                    // steps in between do not reset.
                    if let Some(reason) = error_recoveries.enter(&error) {
                        warn!(
                            "Error recovery exhausted ({} consecutive, {} this run) — failing task",
                            error_recoveries.consecutive(),
                            error_recoveries.lifetime()
                        );
                        record_state_transition("ErrorRecovery", "Failed");
                        if let Some(ref mut checkpoint) = self.current_checkpoint {
                            checkpoint.log_error(0, error.to_string(), false);
                        }
                        self.set_loop_state(AgentState::Failed { reason })?;
                        continue;
                    }

                    // Bounded context-overflow recovery: each pass compresses
                    // and re-sends. If the provider still rejects the request
                    // after MAX passes, compression cannot fit it — fail with
                    // a typed reason rather than spend the generic 12-pass
                    // budget on requests the provider will keep rejecting.
                    if is_context_overflow_text(&error) {
                        consecutive_context_overflow_recoveries += 1;
                        if consecutive_context_overflow_recoveries
                            > MAX_CONSECUTIVE_CONTEXT_OVERFLOW_RECOVERIES
                        {
                            warn!(
                                "Context overflow persisted after {} compress-and-retry passes — failing task",
                                MAX_CONSECUTIVE_CONTEXT_OVERFLOW_RECOVERIES
                            );
                            record_state_transition("ErrorRecovery", "Failed");
                            if let Some(ref mut checkpoint) = self.current_checkpoint {
                                checkpoint.log_error(0, error.to_string(), false);
                            }
                            self.set_loop_state(AgentState::Failed {
                                reason: format!(
                                    "Context overflow recovery exhausted after {} compress-and-retry passes: {}",
                                    MAX_CONSECUTIVE_CONTEXT_OVERFLOW_RECOVERIES, error
                                ),
                            })?;
                            continue;
                        }
                    }

                    // Bounded gateway-timeout / stream-truncation / long-cooldown recovery:
                    // - If an operator queue-purge cooldown exceeds 180s, fail immediately
                    //   rather than sleeping and retrying into a multi-minute hold.
                    // - If a proxy/tunnel cut the request at 300s (`ERR_NGROK_3004`) or
                    //   truncated the stream mid-response, allow at most one ErrorRecovery
                    //   pass (with `force_non_streaming` cleared) instead of looping 4 × 300s.
                    if crate::api::client::parse_retry_after_secs_unclamped(&error)
                        .is_some_and(|secs| secs > 180)
                    {
                        warn!(
                            "Provider reported long cooldown ({}) — failing fast so checkpoint can be resumed after cooldown",
                            error
                        );
                        record_state_transition("ErrorRecovery", "Failed");
                        if let Some(ref mut checkpoint) = self.current_checkpoint {
                            checkpoint.log_error(0, error.to_string(), false);
                        }
                        self.set_loop_state(AgentState::Failed {
                            reason: format!("Provider cooldown active: {}", error),
                        })?;
                        continue;
                    }
                    if error.to_lowercase().contains("gateway timeout:")
                        || error.contains("stream ended before an accepted terminal indication")
                    {
                        self.force_non_streaming = false;
                        consecutive_gateway_timeout_recoveries += 1;
                        if consecutive_gateway_timeout_recoveries > 1 {
                            warn!(
                                "Gateway timeout or stream truncation persisted after stepped-down retry and recovery — failing task"
                            );
                            record_state_transition("ErrorRecovery", "Failed");
                            if let Some(ref mut checkpoint) = self.current_checkpoint {
                                checkpoint.log_error(0, error.to_string(), false);
                            }
                            self.set_loop_state(AgentState::Failed {
                                reason: format!("Auto-recovery exhausted: {}", error),
                            })?;
                            continue;
                        }
                    }

                    // --- Recovery tree (INCREMENT 2) ---
                    // When auto_recovery is enabled, classify the error and
                    // walk the offline-first resolution tree.  If a resolver
                    // produces a concrete RecoveryAction, apply it and retry.
                    // This sits BETWEEN the error_recoveries
                    // terminal and the existing nudge/advice logic so the
                    // terminal guard still fires at MAX.
                    #[cfg(feature = "resilience")]
                    if self.config.continuous_work.auto_recovery {
                        let kind = crate::self_healing::recovery_tree::classify(&error);
                        let signal = crate::self_healing::FailureSignal {
                            kind,
                            message: error.clone(),
                        };
                        let ctx = crate::self_healing::RecoveryContext {
                            config: &self.config,
                            message: &error,
                        };
                        let outcome = crate::self_healing::RecoveryTree::with_defaults()
                            .resolve(&signal, &ctx);
                        if let crate::self_healing::ResolutionOutcome::Resolved(ref directive) =
                            outcome
                        {
                            match self.apply_recovery_action(directive).await {
                                Ok(true) => {
                                    tracing::info!(
                                        "Recovery tree resolved failure (kind={:?}) — retrying execution",
                                        kind
                                    );
                                    record_state_transition("ErrorRecovery", "Executing");
                                    self.set_loop_state(AgentState::Executing {
                                        step: self.loop_control.current_step(),
                                    })?;
                                    continue;
                                }
                                Ok(false) => {
                                    if !self.rigor_mode {
                                        tracing::warn!(
                                            "Auto-recovery action was not applicable (kind={:?}) — entering rigor mode",
                                            kind
                                        );
                                        self.rigor_mode = true;
                                        self.rigor_directive_injected = false;
                                    }
                                }
                                Err(e) => {
                                    let scout_opted_in = endpoint_scout_opted_in();
                                    if scout_opted_in
                                        && !self.offline_fallback.is_active()
                                        && !crate::boot::offline_fallback::is_offline_forced(
                                            &self.config,
                                        )
                                        && crate::boot::endpoint_scout::is_endpoint_down_error(
                                            &error,
                                        )
                                    {
                                        if let Ok(Some(report)) = self
                                            .recover_unreachable_endpoint_with_functiongemma(true)
                                            .await
                                        {
                                            let summary = report.summary_line();
                                            tracing::info!("{summary}");
                                            self.emit_event(AgentEvent::Status {
                                                message: summary,
                                            });
                                            record_state_transition("ErrorRecovery", "Executing");
                                            self.set_loop_state(AgentState::Executing {
                                                step: self.loop_control.current_step(),
                                            })?;
                                            continue;
                                        }
                                    }
                                    tracing::warn!(
                                        "Auto-recovery action failed to apply (kind={:?}): {} — entering rigor mode",
                                        kind,
                                        e
                                    );
                                    if !self.rigor_mode {
                                        self.rigor_mode = true;
                                        self.rigor_directive_injected = false;
                                    }
                                }
                            }
                        } else if Self::should_enter_rigor(&outcome) {
                            // Escalate / Unresolvable: auto-recovery could NOT
                            // resolve this failure. Enter rigor mode so the
                            // next attempt gets a careful-mode directive and
                            // a tightened completion gate.
                            if !self.rigor_mode {
                                tracing::warn!(
                                    "Auto-recovery failed (outcome={:?}, kind={:?}) — entering rigor mode",
                                    outcome, kind
                                );
                                self.rigor_mode = true;
                                self.rigor_directive_injected = false;
                            }
                        }
                        // Escalate / Unresolvable with auto_recovery disabled:
                        // fall through to existing nudge/advice behavior unchanged.
                    }

                    #[cfg(feature = "resilience")]
                    let mut recovered = false;
                    #[cfg(not(feature = "resilience"))]
                    let recovered = false;
                    #[cfg(feature = "resilience")]
                    {
                        if recovery_attempts < self.config.continuous_work.max_recovery_attempts {
                            recovery_attempts += 1;
                            recovered = self
                                .try_self_healing_recovery(&error, "run_execution_loop")
                                .await;
                        } else {
                            warn!(
                                "Auto-recovery attempts exhausted ({})",
                                self.config.continuous_work.max_recovery_attempts
                            );
                        }
                    }

                    if recovered {
                        record_state_transition("ErrorRecovery", "Executing");
                        self.set_loop_state(AgentState::Executing {
                            step: self.loop_control.current_step(),
                        })?;
                        continue;
                    }

                    if !self.offline_fallback.is_active()
                        && !self.is_cancelled()
                        && crate::boot::offline_fallback::should_auto_offline_fallback(&self.config)
                        && crate::boot::offline_fallback::is_offline_connectivity_error(&error)
                    {
                        let air_gap =
                            crate::boot::offline_fallback::is_offline_forced(&self.config);
                        match self.activate_offline_fallback_live(None, air_gap).await {
                            Ok(banner) => {
                                self.offline_fallback
                                    .queue_deep_synthesis_task(task_description);
                                warn!("{banner}");
                                cli_println!("  {}", banner);
                                self.emit_event(AgentEvent::Status { message: banner });
                                record_state_transition("ErrorRecovery", "Executing");
                                self.set_loop_state(AgentState::Executing {
                                    step: self.loop_control.current_step(),
                                })?;
                                continue;
                            }
                            Err(fallback_err) => {
                                warn!("Offline neural fallback unavailable: {fallback_err:#}");
                            }
                        }
                    }

                    // Context overflow: the message history is too large.
                    // Hard-compress before retrying — adding more messages would
                    // only make things worse.
                    if is_context_overflow_text(&error) {
                        warn!("Context overflow detected — hard-compressing before retry");
                        self.hard_compress_logged(
                            "hard_overflow",
                            "request hit a context-window overflow",
                        );
                        self.trim_message_history();
                    } else if error.contains("Visual assertion failed") {
                        // Visual assertion failure: provide specific recovery guidance
                        warn!("Visual assertion failure detected — entering visual recovery mode");

                        // Use pending visual assertion for smarter recovery if available
                        // First, extract the data we need from the checkpoint
                        let assertion_data = self.current_checkpoint.as_ref().and_then(|cp| {
                            cp.pending_visual_assertion.as_ref().map(|a| {
                                let hash = a
                                    .verification_result
                                    .as_ref()
                                    .map(|vr| vr.screenshot_hash.clone())
                                    .unwrap_or_default();
                                let tool =
                                    a.tool_name.clone().unwrap_or_else(|| "unknown".to_string());
                                let expected =
                                    a.expected.clone().unwrap_or_else(|| "unknown".to_string());
                                let observed =
                                    a.observed.clone().unwrap_or_else(|| "unknown".to_string());
                                (hash, tool, expected, observed)
                            })
                        });

                        // Check for visual stuck loop if we have assertion data with a hash
                        let stuck_recovery =
                            if let Some((hash, tool, _, _)) = assertion_data.as_ref() {
                                if !hash.is_empty() {
                                    self.detect_visual_stuck_loop_advanced(hash, tool, false)
                                } else {
                                    None
                                }
                            } else {
                                None
                            };

                        // Format stuck loop info using the dedicated handler
                        let stuck_info = stuck_recovery
                            .as_ref()
                            .map(|strategy| self.handle_visual_stuck_loop(strategy));

                        let pending_assertion_info = assertion_data.map(|(_, tool, expected, observed)| {
                            format!(
                                "\nPending assertion details:\n- Tool: {}\n- Expected: {}\n- Observed: {}{}",
                                tool, expected, observed,
                                stuck_info.as_deref().map(|s| format!("\n{}", s)).unwrap_or_default()
                            )
                        });

                        // Clear the pending visual assertion since we're handling the recovery
                        if self.current_checkpoint.is_some() {
                            // Pending assertion preserved for retry — cleared only on successful re-verification
                        }

                        cli_println!(
                            "{}",
                            "🖥️ Visual assertion failed — action did not produce expected UI state"
                                .bright_red()
                        );

                        let recovery_msg = format!(
                            "VISUAL ASSERTION FAILED: The previous action did not produce the expected visual result.\n\n\
                            This is a HARD GATE — the UI state must be correct before continuing.\n\n\
                            RECOVERY STRATEGY:\n\
                            1. Use computer_screen to capture the current state\n\
                            2. Analyze what actually happened vs what was expected\n\
                            3. Try a different approach — the previous action did not work\n\
                            4. Consider: was the element not clickable? Was the window not ready?\n\n\
                            Error: {}\n{}\n{}",
                            error,
                            pending_assertion_info.as_deref().unwrap_or(""),
                            self.cognitive_state.summary()
                        );
                        self.messages.push(Message::user(recovery_msg));
                    } else {
                        // Generic, non-self-recoverable error. Under resilience, once
                        // recovery attempts are exhausted, stop nudging — a generic
                        // "try a different approach" just burns the remaining
                        // iterations to MAX_ITERATIONS. Fail the task instead.
                        #[cfg(feature = "resilience")]
                        if recovery_attempts >= self.config.continuous_work.max_recovery_attempts {
                            warn!(
                                "Auto-recovery exhausted ({} attempts) on a non-recoverable error — failing task instead of nudging",
                                self.config.continuous_work.max_recovery_attempts
                            );
                            record_state_transition("ErrorRecovery", "Failed");
                            if let Some(ref mut checkpoint) = self.current_checkpoint {
                                checkpoint.log_error(0, error.to_string(), false);
                            }
                            self.set_loop_state(AgentState::Failed {
                                reason: format!("Auto-recovery exhausted: {}", error),
                            })?;
                            continue;
                        }
                        let cognitive_summary = self.cognitive_state.summary();
                        // Derive structured failure-mode advice for the current
                        // recovery situation and inject it so the model gets a
                        // concrete next step instead of only a generic nudge.
                        let failure_advice = self.recovery_failure_advice(&error);
                        self.messages.push(Message::user(format!(
                            "The previous action failed with error: {}. Please try a different approach.\n\n{}{}",
                            error, cognitive_summary, failure_advice
                        )));
                    }

                    record_state_transition("ErrorRecovery", "Executing");
                    self.set_loop_state(AgentState::Executing {
                        step: self.loop_control.current_step(),
                    })?;
                }
                AgentState::Completed => {
                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }
                    record_state_transition("Executing", "Completed");
                    let fm = self.finalize_natural_completion(task_description).await;
                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }
                    self.settle_natural_completion(
                        &fm,
                        (mode == LoopMode::NewTask).then_some(&mut progress),
                        NaturalProgressAction::FinishAll,
                    );
                    return Ok(LoopSegmentExit::Finished);
                }
                AgentState::Failed { mut reason } => {
                    // Auto-checkpoint-and-continue (long-task caps,
                    // USER-APPROVED policy): a PRODUCTIVE run that already
                    // exhausted the +25%×4 adaptive extensions checkpoints and
                    // chains `continue_execution` — the manual-`resume` path —
                    // instead of dying at the cap. The chain is bounded at
                    // [`MAX_AUTO_CONTINUES`] per task; past that the run stops
                    // with the typed AUTO_CONTINUE_LIMIT reason rather than
                    // looping forever. Unproductive runs keep the existing
                    // typed MaxIterations failure unchanged.
                    // The cap tripped right after a green verification that
                    // covers every edit (e2e lowcap: cargo_test passed on the
                    // last permitted iteration, then the run hard-failed and
                    // rolled the files back). The work is done and verified —
                    // run the SAME completion gate a completion claim runs,
                    // and finish naturally if it accepts. The cap itself is
                    // not loosened: no further model turn is granted.
                    // The cap tripped: a done-check (when switched on, see
                    // `done_check`) or the cap completion gate may still end
                    // the run completed. One boxed call keeps the run-loop
                    // future small (it recurses under auto-continue and sits
                    // within ~10 % of the 2 MiB debug test stack).
                    if reason == super::loop_control::MAX_ITERATIONS_STOP_REASON
                        && self
                            .complete_at_cap_boxed(
                                task_description,
                                (mode == LoopMode::NewTask).then_some(&mut progress),
                            )
                            .await
                    {
                        if self.is_cancelled() {
                            return Err(self.cancellation_loop_exit(task_description));
                        }
                        return Ok(LoopSegmentExit::Finished);
                    }
                    if self.is_cancelled() {
                        return Err(self.cancellation_loop_exit(task_description));
                    }
                    if reason == super::loop_control::MAX_ITERATIONS_STOP_REASON {
                        if self.loop_control.auto_continue_count()
                            >= super::loop_control::MAX_AUTO_CONTINUES
                        {
                            // Note: do NOT `set_state` here — the loop is
                            // already `Failed`, and the state machine rejects
                            // a `Failed → Failed` transition (set_state would
                            // panic). The local `reason` binding carries the
                            // typed stop through the failure machinery below.
                            reason = format!(
                                "AUTO_CONTINUE_LIMIT: automatic continuation chained {} times on this task and the iteration cap was reached again",
                                super::loop_control::MAX_AUTO_CONTINUES
                            );
                        } else if self.prepare_auto_continue(task_description) {
                            return Ok(LoopSegmentExit::AutoContinue);
                        }
                    }
                    record_state_transition("Executing", "Failed");
                    if mode == LoopMode::NewTask {
                        progress.fail_phase();
                    }

                    // A stop that already finalized (hard budget) recorded its
                    // outcome where it tripped; do not record the run twice.
                    let already_finalized = self.failure_mode_finalized;
                    let fm = self
                        .finalize_failure_mode(RunOutcome::Failed {
                            reason: reason.clone(),
                        })
                        .await;
                    self.emit_terminal_event_once(AgentEvent::Error {
                        message: format!("Task aborted ({}): {}", fm.kind.tag(), fm.evidence),
                    });
                    if !already_finalized {
                        self.record_typed_task_outcome(
                            task_description,
                            Outcome::Failure,
                            OutcomeDetail::Failure(&format!("{} [{}]", reason, fm.kind.tag())),
                        );
                    }
                    if let Err(e) = self.fail_checkpoint(&reason) {
                        warn!("Failed to save failed checkpoint: {}", e);
                    }
                    // A headless confirmation stop stays TYPED to the caller
                    // (exit code 6, `RunEnd::Failed`): the loop state only
                    // carried its text, and a plain bail exited 1. Returned
                    // bare: its message already is the reason, and a context
                    // layer printed it twice ("Caused by: …").
                    if let Some(tool_name) = self.confirmation_stop_tool.take() {
                        return Err(
                            crate::errors::AgentError::ConfirmationRequired { tool_name }.into(),
                        );
                    }
                    anyhow::bail!("Agent failed: {}", reason);
                }
            }
        }

        if self.is_cancelled() {
            return Err(self.cancellation_loop_exit(task_description));
        }

        // Classify the outcome for instrumentation. Use the canonical
        // `FailureMode::classify` so the partial-exit log line matches the
        // structured artifact and CLI banner emitted just below.
        let fm = self.finalize_failure_mode(RunOutcome::Partial).await;
        if self.is_cancelled() {
            return Err(self.cancellation_loop_exit(task_description));
        }
        let detail = format!(
            "Execution stopped: {} (step {})",
            fm.kind.tag(),
            self.loop_control.current_step()
        );
        let detail = if fm.kind.is_nonfailure() {
            OutcomeDetail::Status(&detail)
        } else {
            OutcomeDetail::Failure(&detail)
        };
        self.record_typed_task_outcome(task_description, Outcome::Partial, detail);
        self.settle_natural_completion(
            &fm,
            (mode == LoopMode::NewTask).then_some(&mut progress),
            NaturalProgressAction::None,
        );
        Ok(LoopSegmentExit::Finished)
    }

    /// Derive a concrete failure-mode advice string for the current mid-recovery
    /// situation.
    ///
    /// `FailureMode::classify` is designed to run at run-end with a
    /// [`RunOutcome`].  Mid-recovery we don't have a terminal outcome yet, but
    /// we *do* have the error string and all the observational agent state that
    /// `classify` consumes.  This helper constructs a synthetic
    /// `RunOutcome::Failed { reason: error }` and calls `classify` to obtain
    /// the structured verdict, then formats the advice as a recovery guidance
    /// block suitable for injection into the next attempt's message context.
    ///
    /// The classification logic itself is not modified — we only *consume* its
    /// advice here.  If the advice is empty or "-" (e.g. for success), an empty
    /// string is returned so the recovery message stays clean.
    fn recovery_failure_advice(&self, error: &str) -> String {
        let fm = FailureMode::classify(
            self,
            RunOutcome::Failed {
                reason: error.to_string(),
            },
        );
        if fm.advice.is_empty() || fm.advice == "-" {
            return String::new();
        }
        format!(
            "\n\n## Failure mode guidance [{}]\n\
             Evidence: {}\n\
             Advice: {}",
            fm.kind.tag(),
            fm.evidence,
            fm.advice
        )
    }

    /// Build a `FailureMode` for the current run state and surface it on the
    /// CLI. Also writes a `failure_mode.json` artifact next to the agent's
    /// checkpoint directory (best-effort; never fails the run).
    /// Finalize a natural completion: classify the run FIRST, then record the
    /// telemetry outcome from the verdict. Previously every natural-completion
    /// site recorded `Outcome::Success` *before* classification ran, so a no-op
    /// run (NoChange — zero mutating tool calls) was logged as a full success,
    /// inflating the success rate (#43). NoChange (and any future non-Success
    /// non-failure) is recorded as `Partial`: honest completion, but not a real
    /// edit. Returns the classified `FailureMode`.
    async fn finalize_natural_completion(&mut self, task_description: &str) -> FailureMode {
        let fm = self
            .finalize_failure_mode(RunOutcome::NaturalCompletion)
            .await;
        if self.is_cancelled() {
            return fm;
        }
        let (outcome, detail) = natural_completion_record(&fm);
        // Success and NoChange carry a completion STATUS; only a failure
        // verdict is an error for the learner (val083: every completed run's
        // status was stored as an unrecovered execution error).
        let detail = if fm.kind.is_nonfailure() {
            OutcomeDetail::Status(&detail)
        } else {
            OutcomeDetail::Failure(&detail)
        };
        self.record_typed_task_outcome(task_description, outcome, detail);
        fm
    }

    pub(super) fn settle_natural_completion(
        &mut self,
        fm: &FailureMode,
        progress: Option<&mut output::TaskProgress>,
        progress_action: NaturalProgressAction,
    ) {
        if !fm.kind.is_nonfailure() {
            if let Some(p) = progress {
                p.fail_phase();
            }
            let reason = format!("task incomplete ({}): {}", fm.kind.tag(), fm.evidence);
            if let Err(e) = self.fail_checkpoint(&reason) {
                warn!("Failed to save failed checkpoint: {}", e);
            }
            return;
        }
        if fm.is_clean_success() {
            if let Some(p) = progress {
                match progress_action {
                    NaturalProgressAction::FinishAll => p.finish_all(),
                    NaturalProgressAction::CompleteCurrentPhase => p.complete_phase(),
                    NaturalProgressAction::None => {}
                }
            }
            if let Err(e) = self.complete_checkpoint() {
                warn!("Failed to save completed checkpoint: {}", e);
            }
        } else if let Err(e) = self.complete_checkpoint_with_caveat() {
            warn!("Failed to save caveated checkpoint: {}", e);
        }
    }

    /// The end-of-run outcome banner to print, or `None` when it would only
    /// be noise: a plain NO_CHANGES verdict on a task that never implied
    /// changes (chat, Q&A, a greeting — not a mutation task, no mutating
    /// call). "✅ Completed — no file changes made" plus advice about edits
    /// answers a question nobody asked there. The verdict itself is
    /// unchanged: the run summary, JSON result and failure_mode.json still
    /// carry NO_CHANGES, and every ⚠️/❌ banner is still printed.
    pub(crate) fn outcome_banner(&self, mode: &FailureMode) -> Option<String> {
        let noise = mode.is_plain_no_change()
            && !self.current_task_requires_mutation()
            && self.total_mutating_tool_calls() == 0;
        (!noise).then(|| mode.cli_banner())
    }

    async fn finalize_failure_mode(&mut self, outcome: RunOutcome) -> FailureMode {
        // One terminal verdict per run. A hard-budget stop finalizes where it
        // trips and then reaches the loop's failure branch as an error; the
        // first classification (which names the real cause) stands, and no
        // second `task_failed` is emitted.
        if self.failure_mode_finalized {
            if let Some(mode) = self.last_run_failure_mode.clone() {
                return mode;
            }
        }
        let is_failed = matches!(outcome, RunOutcome::Failed { .. });
        if !is_failed && self.is_cancelled() {
            return FailureMode::classify(
                self,
                RunOutcome::Failed {
                    reason: "Task cancelled by user".to_string(),
                },
            );
        }
        // A post-edit failure recorded before the tree moved on (e.g. before
        // the model installed the test runner) must not decide the verdict
        // of the final tree: re-run it once so the verdict reads the final
        // tree's result. Only for runs whose verdict folds the credited
        // verification in (natural completion, partial); a hard failure is
        // classified by its own cause and is not delayed by a re-run.
        // Boxed: the re-check embeds the whole post-edit verification
        // future, and inlining it into every caller of this function
        // overflowed the test thread's stack on the deepest run paths.
        // The mirror case: a stale PASS with no later check covering the
        // final tree is re-run too, so ✅ never rests on an earlier revision;
        // a pass at the final revision is not re-run (no extra cost).
        if !is_failed {
            Box::pin(self.recheck_stale_post_edit_failure()).await;
            if self.is_cancelled() {
                return FailureMode::classify(
                    self,
                    RunOutcome::Failed {
                        reason: "Task cancelled by user".to_string(),
                    },
                );
            }
            Box::pin(self.recheck_stale_post_edit_pass()).await;
            if self.is_cancelled() {
                return FailureMode::classify(
                    self,
                    RunOutcome::Failed {
                        reason: "Task cancelled by user".to_string(),
                    },
                );
            }
            // A failure the re-checks just recorded on the final tree is
            // judged like any other: pre-existing, new, or unknown — so the
            // verdict reports a failure that was already there as such.
            Box::pin(self.attribute_blocking_failures()).await;
            if self.is_cancelled() {
                return FailureMode::classify(
                    self,
                    RunOutcome::Failed {
                        reason: "Task cancelled by user".to_string(),
                    },
                );
            }
        }
        self.failure_mode_finalized = true;
        let mode = FailureMode::classify(self, outcome);
        self.last_run_failure_mode = Some(mode.clone());
        // Wire the classified verdict/advice into the recovery path: set it
        // as a pending failure hint so the next execution turn (whether from
        // self-healing recovery, a retry, or a subsequent task) receives the
        // post-mortem guidance as a system hint.
        if !mode.advice.is_empty() && mode.advice != "-" {
            self.pending_failure_hint = Some(format!(
                "Failure mode guidance [{}]: {} — Advice: {}",
                mode.kind.tag(),
                mode.evidence,
                mode.advice
            ));
        }
        // Emit a structured progress event so non-TUI consumers can see the
        // run's terminal state. Clean ✅ runs (`FailureMode::is_clean_success`)
        // emit `TaskCompleted`; caveated or failed runs emit `TaskFailed` so
        // the banner, session log, and headless event stream never disagree.
        if mode.is_clean_success() {
            self.emit_progress(super::progress::ProgressEvent::TaskCompleted {
                outcome: mode.kind.tag().to_string(),
            });
        } else if let Some(caveat) = mode
            .clean_success_caveat()
            .filter(|_| mode.kind.is_nonfailure())
        {
            self.emit_progress(super::progress::ProgressEvent::TaskFailed {
                reason: format!("{} (not clean): {}", mode.kind.tag(), caveat),
            });
        } else {
            self.emit_progress(super::progress::ProgressEvent::TaskFailed {
                reason: format!("{}: {}", mode.kind.tag(), mode.evidence),
            });
        }
        if let Some(banner) = self.outcome_banner(&mode) {
            cli_println!(
                "{}",
                crate::output::hyperlink::linkify_for_terminal(&banner)
            );
        }
        // Best-effort artifact write so the SWE-bench Pro harness can pick it up.
        if let Some(dir) = self.failure_mode_artifact_dir() {
            if let Err(e) = mode.write_artifact(&dir).await {
                warn!(
                    "Failed to write failure_mode.json to {}: {}",
                    dir.display(),
                    e
                );
            }
        }
        mode
    }

    /// Resolve the directory `failure_mode.json` should be written to.
    ///
    /// Order:
    /// 1. `SELFWARE_RESULT_DIR` env var (set by the SWE-bench Pro harness
    ///    next to its `result.json`).
    /// 2. The current task's checkpoint directory under `~/.selfware/...`.
    /// 3. None — silently skip the artifact write.
    fn failure_mode_artifact_dir(&self) -> Option<std::path::PathBuf> {
        if let Ok(dir) = std::env::var("SELFWARE_RESULT_DIR") {
            if !dir.is_empty() {
                return Some(std::path::PathBuf::from(dir));
            }
        }
        let task_id = self
            .current_checkpoint
            .as_ref()
            .map(|c| c.task_id.clone())?;
        let home = dirs::home_dir()?;
        Some(home.join(".selfware").join("checkpoints").join(task_id))
    }
}

/// One phase of the swarm pipeline. Phases run strictly in priority order;
/// `depends_on` lists roles whose phases must have succeeded first — a phase
/// whose required input failed is blocked, not run on a broken foundation.
struct SwarmPhase {
    role: AgentRole,
    description: &'static str,
    priority: u8,
    depends_on: &'static [AgentRole],
}

/// The swarm pipeline: Architect -> Coder -> Tester/Reviewer.
fn swarm_phases() -> Vec<SwarmPhase> {
    vec![
        SwarmPhase {
            role: AgentRole::Architect,
            description: "Design the architecture and plan the implementation",
            priority: 10,
            depends_on: &[],
        },
        SwarmPhase {
            role: AgentRole::Coder,
            description: "Implement the changes based on the architecture plan",
            priority: 8,
            depends_on: &[AgentRole::Architect],
        },
        SwarmPhase {
            role: AgentRole::Tester,
            description: "Write and run tests to verify the implementation",
            priority: 6,
            depends_on: &[AgentRole::Coder],
        },
        SwarmPhase {
            role: AgentRole::Reviewer,
            description: "Review the code changes for quality and correctness",
            priority: 4,
            depends_on: &[AgentRole::Coder],
        },
    ]
}

/// Outcome of a single swarm phase, aggregated into the final task verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PhaseOutcome {
    /// The phase ran and its agent run earned a clean ✅ (`is_clean_success()`).
    Success,
    /// The phase exited `Ok(())` without earning a clean ✅ verdict; the caveat
    /// text is retained as evidence so `swarm_verdict` never reports green.
    Partial(String),
    /// The phase ran and failed; the error text is retained as evidence.
    Failed(String),
    /// The phase was not run because a phase it depends on did not succeed.
    Blocked { dependency: AgentRole },
}

/// Clean-success probe for the agent driving [`run_swarm_phases`].
trait SwarmPhaseAgent {
    /// `None` when the latest phase completed cleanly (`is_clean_success()`),
    /// or `Some(caveat)` naming why clean success was not earned.
    fn phase_clean_success_caveat(&self) -> Option<String>;
}

impl SwarmPhaseAgent for Agent {
    fn phase_clean_success_caveat(&self) -> Option<String> {
        match self.last_run_failure_mode.as_ref() {
            Some(fm) if fm.is_clean_success() => None,
            Some(fm) => Some(
                fm.clean_success_caveat()
                    .unwrap_or_else(|| format!("{}: {}", fm.kind.tag(), fm.evidence)),
            ),
            None => Some("phase exited Ok(()) without a clean-success verdict".to_string()),
        }
    }
}

#[cfg(test)]
impl SwarmPhaseAgent for () {
    fn phase_clean_success_caveat(&self) -> Option<String> {
        None
    }
}

/// First dependency of `role` (if any) whose phase did not succeed.
fn phase_blocked_by(
    role: AgentRole,
    phases: &[SwarmPhase],
    outcomes: &[(AgentRole, PhaseOutcome)],
) -> Option<AgentRole> {
    let phase = phases.iter().find(|p| p.role == role)?;
    phase.depends_on.iter().copied().find(|dep| {
        outcomes
            .iter()
            .any(|(r, o)| r == dep && *o != PhaseOutcome::Success)
    })
}

/// Aggregate per-phase outcomes into the task verdict. `Ok` only when every
/// phase ran and succeeded cleanly; otherwise the error names each caveated,
/// failed, blocked, or never-run phase with its evidence.
fn swarm_verdict(
    phases: &[SwarmPhase],
    outcomes: &[(AgentRole, PhaseOutcome)],
) -> Result<(), String> {
    let mut problems: Vec<String> = outcomes
        .iter()
        .filter_map(|(role, outcome)| match outcome {
            PhaseOutcome::Success => None,
            PhaseOutcome::Partial(caveat) => Some(format!(
                "phase '{}' COMPLETED WITH CAVEAT: {}",
                role.name(),
                caveat
            )),
            PhaseOutcome::Failed(evidence) => {
                Some(format!("phase '{}' FAILED: {}", role.name(), evidence))
            }
            PhaseOutcome::Blocked { dependency } => Some(format!(
                "phase '{}' BLOCKED (input phase '{}' did not succeed)",
                role.name(),
                dependency.name()
            )),
        })
        .collect();
    for phase in phases {
        if !outcomes.iter().any(|(role, _)| *role == phase.role) {
            problems.push(format!("phase '{}' DID NOT RUN", phase.role.name()));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// Process the queued swarm phases in priority order, recording each phase's
/// outcome in the swarm and in the returned vector. A phase whose required
/// input phase did not succeed is blocked (its task settled as failed)
/// instead of run.
///
/// `run_phase` is injected so tests can script phase failures without an
/// LLM; production passes `Agent::run_task`.
async fn run_swarm_phases<A, F>(
    agent: &mut A,
    swarm: &mut Swarm,
    phases: &[SwarmPhase],
    mut run_phase: F,
) -> Vec<(AgentRole, PhaseOutcome)>
where
    A: SwarmPhaseAgent,
    F: for<'a> FnMut(
        &'a mut A,
        String,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>,
    >,
{
    let mut outcomes: Vec<(AgentRole, PhaseOutcome)> = Vec::new();
    let mut phase_num = 0usize;
    while let Some(task_id) = swarm.next_task() {
        phase_num += 1;

        // Get the task details from active_tasks
        let sub_task = match swarm.get_task(&task_id) {
            Some(t) => t.clone(),
            None => {
                warn!("Task {} not found after next_task()", task_id);
                break;
            }
        };

        let role = sub_task.required_roles.first().copied();
        let role_name = role.map(|r| r.name()).unwrap_or("General");

        // A phase whose required input failed is blocked, not run: its
        // output would build on a broken foundation, and the swarm must not
        // report it as done.
        if let Some(role) = role {
            if let Some(dependency) = phase_blocked_by(role, phases, &outcomes) {
                warn!(
                    "Swarm phase '{}' blocked: input phase '{}' did not succeed",
                    role_name,
                    dependency.name()
                );
                cli_println!(
                    "\n{} Phase {}/{}: {} ({}) {}",
                    "🐝".bright_cyan(),
                    phase_num,
                    phases.len(),
                    sub_task.description.bright_white(),
                    role_name.bright_yellow(),
                    format!(
                        "BLOCKED — input phase '{}' did not succeed",
                        dependency.name()
                    )
                    .bright_red()
                );
                // Settle the popped task so it doesn't sit active forever.
                swarm.fail_task(&task_id);
                outcomes.push((role, PhaseOutcome::Blocked { dependency }));
                continue;
            }
        }

        let assigned = swarm.assign_task(&task_id);

        // Determine the lead agent for this sub-task
        let lead_agent_prompt = if let Some(agent_id) = assigned.first() {
            swarm
                .get_agent(agent_id)
                .map(|a| a.system_prompt().to_string())
                .unwrap_or_default()
        } else {
            // No idle agent matched; fall back to role-based prompt
            sub_task
                .required_roles
                .first()
                .map(|r| r.system_prompt().to_string())
                .unwrap_or_default()
        };

        cli_println!(
            "\n{} Phase {}/{}: {} ({})",
            "🐝".bright_cyan(),
            phase_num,
            phases.len(),
            sub_task.description.bright_white(),
            role_name.bright_yellow()
        );

        // Build a role-specific prompt that includes specialist guidance
        // Project-aware verification ask, same as the progress injections:
        // a swarm working on a non-Rust tree must not be told to run
        // cargo_check (finding 1a). The swarm executor is generic over the
        // agent type, so the probe uses the process cwd like the rest of the
        // project-type detection does.
        let cwd = crate::tools::workspace_root::current_path();
        let verify_ask = if super::verification_scope::cargo_applies_to_task(&cwd) {
            "After completing your work, verify with cargo_check if you made code changes."
        } else {
            "After completing your work, verify with your project's own test runner \
             (pytest/unittest/npm test or the project's test command) if you made code changes."
        };
        let role_prompt = format!(
            "{}\n\n\
             You are acting as the {} in a development swarm.\n\
             Previous phases have already contributed to the conversation context.\n\
             Focus specifically on your role's responsibilities.\n\
             {}\n\n\
             Task: {}",
            lead_agent_prompt, role_name, verify_ask, sub_task.description
        );

        let result = run_phase(agent, role_prompt).await;
        let phase_caveat = agent.phase_clean_success_caveat();
        let phase_clean = result.is_ok() && phase_caveat.is_none();

        // Record completion back in the swarm: `PhaseOutcome::Success` and
        // `"Phase completed successfully"` are earned ONLY when `phase_clean`
        // is true (`is_clean_success()`).
        let (phase_outcome, result_msg) = match &result {
            Ok(()) if phase_clean => (
                PhaseOutcome::Success,
                "Phase completed successfully".to_string(),
            ),
            Ok(()) => {
                let caveat = phase_caveat
                    .unwrap_or_else(|| "phase exited without clean-success verdict".to_string());
                let msg = format!("Phase completed with caveat: {caveat}");
                (PhaseOutcome::Partial(caveat), msg)
            }
            Err(e) => {
                let msg = e.to_string();
                (PhaseOutcome::Failed(msg.clone()), msg)
            }
        };

        for agent_id in &assigned {
            swarm.complete_task(&task_id, agent_id, &result_msg, phase_clean);
        }

        if let Some(role) = role {
            outcomes.push((role, phase_outcome));
        }

        if !phase_clean {
            warn!(
                "Swarm phase '{}' did not achieve clean success: {}; continuing with remaining phases",
                role_name, result_msg
            );
        }
    }
    outcomes
}

/// The live step signal sent to the TUI (status bar, log pane, header).
/// Carries the step number only — never the iteration cap as a denominator.
pub(crate) fn step_status_message(step: usize) -> String {
    format!("Step {step}")
}

/// The learner/telemetry record of a natural completion: the outcome and its
/// status text, decided by the SAME clean-success rule as the banner
/// ([`FailureMode::is_clean_success`]). A real edit whose banner withholds
/// ✅ (verification NOT PERFORMED, audit not performed, citations not
/// verified) is recorded `Partial` with the caveat named — never
/// `[green] [REAL_EDIT]` (AGENTS.md rule 3).
pub(super) fn natural_completion_record(fm: &FailureMode) -> (Outcome, String) {
    let tag = fm.kind.tag();
    match fm.clean_success_caveat() {
        None if fm.kind == FailureKind::Success => (Outcome::Success, format!("[green] [{tag}]")),
        // NoChange: completed cleanly but changed nothing — don't claim a
        // full success.
        None if fm.kind.is_nonfailure() => (Outcome::Partial, format!("no file changes [{tag}]")),
        Some(caveat) if fm.kind == FailureKind::Success => {
            (Outcome::Partial, format!("[not clean] [{tag}] {caveat}"))
        }
        Some(caveat) if fm.kind.is_nonfailure() => (
            Outcome::Partial,
            format!("no file changes [{tag}] {caveat}"),
        ),
        // A failure verdict on a natural completion (FakeComplete,
        // RequiredEditMissing): the loop ended, the task did not.
        _ => (Outcome::Failure, format!("{} [{tag}]", fm.evidence)),
    }
}

fn endpoint_scout_opted_in() -> bool {
    std::env::var("SELFWARE_FUNCTIONGEMMA_SCOUT")
        .or_else(|_| std::env::var("SELFWARE_ENDPOINT_FALLBACK"))
        .ok()
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

#[cfg(test)]
#[path = "../../tests/unit/agent/task_runner/task_runner_test.rs"]
mod tests;

#[cfg(test)]
mod mixed_verification_and_scout_tests {
    use super::*;
    use crate::testing::verification::{CustomCheck, VerificationConfig, VerificationGate};

    #[tokio::test]
    async fn mixed_ran_passed_and_not_run_gate_report_never_credits_verification_passed() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.rs");
        std::fs::write(&file, "pub fn ok() {}\n").unwrap();

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.task_verification_root = Some(tmp.path().to_path_buf());
        agent.verification_gate = VerificationGate::new(
            tmp.path(),
            VerificationConfig {
                check_on_edit: false,
                test_on_edit: true,
                lint_on_edit: false,
                format_on_edit: false,
                exclude_patterns: Vec::new(),
                custom_checks: vec![CustomCheck {
                    name: "always_pass".to_string(),
                    command: "true".to_string(),
                    args: Vec::new(),
                    run_on: vec!["*.rs".to_string()],
                }],
                ..Default::default()
            },
        );
        let report = agent
            .verification_gate
            .verify_change(&[file.display().to_string()], "file_write:a.rs")
            .await
            .unwrap();
        assert!(!report.overall_passed, "{report:?}");
        assert!(report.checks.iter().any(|c| c.passed && !c.not_run));
        assert!(report.checks.iter().any(|c| c.not_run));

        agent.mutation_sequence = 1;
        agent.post_edit_report_mutation_sequence = Some(1);
        assert_eq!(
            agent.credited_verification_summary(),
            Some((false, 1)),
            "mixed ran-pass + not_run report with overall_passed=false must never upgrade to passed"
        );
    }
}
