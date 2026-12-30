//! Structured headless output protocol for machine-readable agent results.
//!
//! When `--output-format json` or `--output-format stream-json` is used, the
//! CLI emits JSON to stdout instead of human-readable text.  Diagnostics and
//! logs continue to go to stderr so stdout stays pure JSON.

use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::agent::progress::{ProgressEmitter, ProgressEvent};
use crate::agent::tui_events::{AgentEvent, EventEmitter};
use crate::config::ExecutionMode;
use crate::observability::dashboard::TokenUsage;

/// One-line notice for a headless run in `Normal` mode, or `None` when the
/// run is interactive or in another mode.
///
/// Normal mode runs read-only tools without asking (since 0.9.2), so a
/// headless read-only task — `selfware -p "review …"` — works there, and is
/// safer than `-m yolo`, which would grant writes to a "do not code" review.
/// With stdin not a terminal nobody can answer a confirmation, so the FIRST
/// call that would need one ends the run at once with the typed
/// `ConfirmationRequired` stop (exit code 6, `PERMISSION_REQUIRED`), before
/// that call executes — the run never burns tokens re-trying refused writes
/// until MAX_ITERATIONS. (Until 0.9.3 this mode refused to start headless.)
pub fn headless_normal_mode_notice(
    mode: ExecutionMode,
    stdin_is_terminal: bool,
) -> Option<&'static str> {
    (mode == ExecutionMode::Normal && !stdin_is_terminal).then_some(
        "note: headless `--mode normal`: read-only tools and read-only shell commands \
         (ls, grep, git log, ...) run without asking; the first call that needs confirmation \
         (a write, a build or test run, network or git change) stops the run before it \
         executes. Use `-m auto-edit` or `-m yolo` to allow edits.",
    )
}

/// Final session result emitted once at the end of a headless run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionResult {
    pub session_id: String,
    pub exit_status: i32,
    /// The run's terminal classification tag: the failure-mode tag on an
    /// `Ok` exit (`REAL_EDIT`, or `NO_CHANGES` for a run that answered
    /// without editing — NOT a failure), `completed` when unclassified, or
    /// `error: <message>` on an error exit. Kept for compatibility; read
    /// `outcome` for success/failure.
    pub stop_reason: String,
    /// Agent-loop turns this run executed: one per `step_started` event in
    /// `stream-json` (the planning turn's tool batch included), and the
    /// same number as `turns` in the text run summary. Counts the whole
    /// task: in-process auto-continue segments and, on `--resume` /
    /// `--continue`, the turns earlier processes recorded in the checkpoint
    /// (`cumulative_turns`) — the same whole-task scope as the summary's
    /// iterations, tokens and cost. A resumed segment's `stream-json` shows
    /// only its own `step_started` events, so there `num_turns` is the prior
    /// count plus those.
    pub num_turns: usize,
    /// Size of THIS run's patch: the diff between the working tree at task
    /// start and at the end (see `patch_baseline`), so edits that were
    /// already in the workspace are not counted.
    pub patch_bytes: usize,
    pub patch_lines: usize,
    pub usage: TokenUsage,
    pub model: String,
    pub duration_ms: u64,
    pub failure_mode: Option<String>,
    pub artifact_dir: Option<PathBuf>,
    /// How the run ended, for consumers that must not parse `stop_reason`:
    /// `completed` (exit 0 — including an answer with no edits, whose
    /// `stop_reason` is `NO_CHANGES`), `failed`, `interrupted` (user
    /// Ctrl-C / cancel, exit 130) or `terminated` (SIGTERM, exit 143).
    /// Defaults to empty when reading a result written before 0.9.2.
    #[serde(default)]
    pub outcome: String,
    /// Files in this run's patch (the `diff --git` entries counted in
    /// `patch_bytes`).
    #[serde(default)]
    pub files_changed: usize,
    /// What the patch is measured against: `task_start` (the working tree
    /// when this run began — the patch is the run's own delta) or `head`
    /// (no task-start snapshot could be taken; the patch is the whole
    /// working tree vs `HEAD` and may include edits that predate the run).
    #[serde(default)]
    pub patch_baseline: String,
    /// True strictly when every LLM attempt in the run reported complete,
    /// reconciled provider token counts (including positive `total_tokens`)
    /// with zero fallback estimates or unattributed restored floors.
    #[serde(default)]
    pub token_accounting_complete: bool,
    /// What the agent concluded: the final assistant response, trimmed.
    ///
    /// `None` when the run ended without a text answer (never started, failed
    /// before answering, or completed with an empty terminal message). Omitted
    /// from the JSON when `None`, so pre-existing consumers keep seeing a
    /// byte-identical shape for runs without an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// Completion-time requirements audit outcome: the verdict label, or
    /// `NOT PERFORMED — <reason>` when the audit could not run (gateway
    /// timeout, side-call cap, unparseable answer). Omitted when the audit
    /// did not apply, so runs without one keep the pre-existing shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements_audit: Option<String>,
    /// Best progress of a run that hit its wall-clock deadline WITHOUT a
    /// final answer, labelled `PARTIAL — NOT A COMPLETED REVIEW` (or `TASK`).
    /// Present only on such TIMEOUT failures; `exit_status`, `stop_reason`
    /// and `failure_mode` still say failure. Omitted otherwise, so every
    /// other run keeps the pre-existing shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial: Option<crate::agent::deadline::PartialProgress>,
    /// What the run-end teardown did with the resources the task owned
    /// (containers, background processes, PTYs, browsers…): `released`,
    /// `leaked` (not confirmed gone — see `selfware resources`), `kept`
    /// and the run-summary `summary` line. Omitted when the task owned
    /// nothing, so such runs keep the pre-existing shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<crate::resources::teardown::TeardownOutcome>,
    /// The task description as edited mid-run (`description`) and the one
    /// it was started with (`original`). Present only for an edited task;
    /// omitted otherwise, so every other run keeps the pre-existing shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_edited: Option<crate::lifecycle::control::EditedDescription>,
    /// A code review's coverage: the inventory line, relevant files/lines,
    /// how many were read (delivered `file_read` line ranges), what was not
    /// read, and the summary `line` (`coverage: …` / `⚠️ coverage: PARTIAL
    /// …`). Omitted for every other run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_coverage: Option<crate::agent::ReviewCoverageReport>,
    /// Done-checks this run (`agent::done_check`): how many were asked, each
    /// one's turn, trigger and verified verdict, the turn a verified DONE
    /// ended the run at, and the summary `line`. Omitted when none ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_check: Option<crate::agent::DoneCheckReport>,
    /// Explicit structured backend transitions (`P1.1`) recorded during this run
    /// (startup or mid-run offline fallback, approved provider recovery, or `/restore-primary`).
    /// Omitted when no backend change occurred so unchanged runs preserve their byte-identical shape.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backend_changes: Vec<crate::boot::offline_fallback::BackendChangeEvent>,
    /// Deep-synthesis tasks queued while operating on Reflex offline fallback that remain pending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued_work_pending: Vec<String>,
    /// Deep-synthesis tasks explicitly restored when primary connectivity returned (`/restore-primary`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued_work_restored: Vec<String>,
    /// Positive completion evidence for clean read-only runs (`COMPLETED_READ_ONLY: ...`, `P1.1`),
    /// kept distinct from `failure_mode` (which is `None` on clean read-only success).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_detail: Option<String>,
    /// True strictly when a run timed out (`TIMEOUT` / `CALL_TIME_CAP`) *after* observing and
    /// reconciling filesystem mutations (`outcome == "partial_reconciled_timeout"`, `exit_status != 0`,
    /// `P0.5` & `P1.5`). Never set on clean completion or 0-mutation timeouts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_reconciled_timeout: Option<bool>,
    /// Latest turn's separated warm-prefix reuse, cold prefill evaluation, TTFT, decode
    /// throughput, and prefix-cache eviction telemetry (`P1.4`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_timing: Option<crate::agent::llm_wait::LlmTimingBreakdown>,
}

/// Individual event emitted in `--output-format stream-json` mode.
#[derive(Debug, Clone, Serialize)]
pub struct HeadlessEvent {
    pub event: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
}

impl HeadlessEvent {
    pub fn step_started(step: usize, model: String) -> Self {
        Self {
            event: "step_started",
            step: Some(step),
            model: Some(model),
            tool: None,
            args: None,
            ok: None,
            outcome: None,
            reason: None,
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn tool_call_started(tool: String, args: String) -> Self {
        Self {
            event: "tool_call_started",
            step: None,
            model: None,
            tool: Some(tool),
            args: Some(args),
            ok: None,
            outcome: None,
            reason: None,
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn tool_call_completed(tool: String, ok: bool) -> Self {
        Self {
            event: "tool_call_completed",
            step: None,
            model: None,
            tool: Some(tool),
            args: None,
            ok: Some(ok),
            outcome: None,
            reason: None,
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn step_completed(step: usize) -> Self {
        Self {
            event: "step_completed",
            step: Some(step),
            model: None,
            tool: None,
            args: None,
            ok: None,
            outcome: None,
            reason: None,
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn task_completed(outcome: String) -> Self {
        Self {
            event: "task_completed",
            step: None,
            model: None,
            tool: None,
            args: None,
            ok: None,
            outcome: Some(outcome),
            reason: None,
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn task_completed_with_caveat(stop_reason: String, caveat: String) -> Self {
        Self {
            event: "task_completed_with_caveat",
            step: None,
            model: None,
            tool: None,
            args: None,
            ok: None,
            outcome: Some("completed_with_caveat".to_string()),
            reason: None,
            stop_reason: Some(stop_reason),
            caveat: Some(caveat),
        }
    }

    pub fn task_failed(reason: String) -> Self {
        Self {
            event: "task_failed",
            step: None,
            model: None,
            tool: None,
            args: None,
            ok: None,
            outcome: None,
            reason: Some(reason),
            stop_reason: None,
            caveat: None,
        }
    }

    pub fn turn_decision(decision: String, detail: String) -> Self {
        // Reuse the `reason` field for the decision name and `outcome` for the
        // detail so the JSON shape stays backward-compatible with existing
        // consumers (no new struct fields needed).
        Self {
            event: "turn_decision",
            step: None,
            model: None,
            tool: None,
            args: None,
            ok: None,
            outcome: if detail.is_empty() {
                None
            } else {
                Some(detail)
            },
            reason: Some(decision),
            stop_reason: None,
            caveat: None,
        }
    }
}

/// Emit a single headless event as JSON to stdout.
#[allow(dead_code)]
pub fn emit_event(event: &HeadlessEvent) {
    if let Some(json) = serde_json::to_string(event)
        .ok()
        .map(with_type_key)
        .and_then(validated_jsonl_line)
    {
        use std::io::Write;
        let stdout = std::io::stdout();
        let mut lock = stdout.lock();
        let _ = writeln!(lock, "{}", json);
    }
}

/// Emit the final session result as JSON to `writer`, returning `Err` if
/// serialization, validation, `writeln!`, or `flush()` fails.
pub fn try_emit_result_to<W: std::io::Write>(
    mut writer: W,
    result: &SessionResult,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
) -> anyhow::Result<String> {
    let json = session_result_json(result, grounding)
        .and_then(validated_jsonl_line)
        .ok_or_else(|| anyhow::anyhow!("failed to serialize headless structured session result"))?;
    writeln!(writer, "{json}").map_err(crate::errors::map_output_io_error)?;
    writer.flush().map_err(crate::errors::map_output_io_error)?;
    Ok(json)
}

/// Emit the final session result as JSON to stdout, returning `Err` on
/// serialization, `writeln!`, or `flush()` failure.
pub fn try_emit_result(
    result: &SessionResult,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
) -> anyhow::Result<String> {
    let stdout = std::io::stdout();
    try_emit_result_to(stdout.lock(), result, grounding)
}

/// Emit the final session result as JSON to stdout, with the citation
/// check attached as `grounding` when one ran (see [`session_result_json`]).
/// Returns `None` if serialization, `writeln!`, or `flush()` fails.
pub fn emit_result(
    result: &SessionResult,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
) -> Option<String> {
    try_emit_result(result, grounding).ok()
}

/// Serialize a [`SessionResult`] with the run's deterministic citation check
/// attached as a top-level `grounding` object (`total`, `verified`,
/// `location_verified` (line exists, content not checked), `unverified`
/// (wrong + not checkable), per-kind counts, `problems` naming actual
/// locations, and the summary's `Grounding:` line). Omitted when nothing was
/// checked, so runs without citations keep the pre-existing shape. When
/// citations remain wrong, `grounding.note` reads `citations: N of M could
/// not be verified (W wrong, K not checkable)`, N agreeing with `unverified`.
pub fn session_result_json(
    result: &SessionResult,
    grounding: Option<&crate::agent::citation_check::GroundingStatus>,
) -> Option<String> {
    // Serialize the struct directly (field order preserved) and append the
    // grounding object as the last key, so consumers see the existing
    // result byte-for-byte up to the new field.
    let base = serde_json::to_string(result).ok()?;
    let Some(g) = grounding else {
        return Some(base);
    };
    let mut gv = serde_json::to_value(g).ok()?;
    if let Some(gobj) = gv.as_object_mut() {
        gobj.insert("unverified".into(), g.unverified_count().into());
        gobj.insert("summary".into(), g.grounding_line().into());
        if let Some(note) = g.warning_note() {
            gobj.insert("note".into(), note.into());
        }
    }
    let head = base.strip_suffix('}')?;
    let sep = if head.ends_with('{') { "" } else { "," };
    Some(format!(
        "{head}{sep}\"grounding\":{}}}",
        serde_json::to_string(&gv).ok()?
    ))
}

/// Captures the agent's final answer for the structured [`SessionResult`].
///
/// The answer text lives in the agent's private `last_assistant_response`
/// field, which the CLI cannot read directly. The one public conduit is the
/// [`EventEmitter`] channel attached with `Agent::with_event_emitter`: the
/// run-end wrapper emits `AgentEvent::Completed { message }` whose `message`
/// IS `last_assistant_response.trim()` (see `run_execution_loop` in
/// `task_runner.rs`). Attach [`AnswerCapture::emitter`] to the agent before
/// the run and read [`AnswerCapture::take`] afterwards — the headless runner
/// then serializes exactly what the agent concluded as `SessionResult.answer`.
pub struct AnswerCapture {
    last: Arc<Mutex<Option<String>>>,
}

impl AnswerCapture {
    pub fn new() -> Self {
        Self {
            last: Arc::new(Mutex::new(None)),
        }
    }

    /// An emitter to wire into the agent via `Agent::with_event_emitter`.
    pub fn emitter(&self) -> AnswerCaptureEmitter {
        AnswerCaptureEmitter {
            last: Arc::clone(&self.last),
        }
    }

    /// Take the captured final answer (one-shot; `None` when the run never
    /// completed with a non-empty response, e.g. a failed run).
    pub fn take(&self) -> Option<String> {
        self.last.lock().ok().and_then(|mut guard| guard.take())
    }
}

impl Default for AnswerCapture {
    fn default() -> Self {
        Self::new()
    }
}

/// The [`EventEmitter`] half of [`AnswerCapture`] — see its docs.
pub struct AnswerCaptureEmitter {
    last: Arc<Mutex<Option<String>>>,
}

impl EventEmitter for AnswerCaptureEmitter {
    fn emit(&self, event: AgentEvent) {
        // Terminal `Completed` and `CompletedWithCaveat` events both carry the
        // assistant's answer on exit-0 runs; `Error` is the run's diagnostic,
        // not what the agent concluded, so it is not captured as an answer.
        if let AgentEvent::Completed { message } | AgentEvent::CompletedWithCaveat { message, .. } =
            event
        {
            let trimmed = message.trim().to_string();
            if !trimmed.is_empty() {
                if let Ok(mut guard) = self.last.lock() {
                    *guard = Some(trimmed);
                }
            }
        }
    }
}

/// Whether the repository in the current directory has a resolvable `HEAD`
/// (i.e. at least one commit). Used to tell a legitimately-empty repo (no HEAD)
/// from a genuine seeding failure.
fn head_exists() -> bool {
    std::process::Command::new("git")
        .sanitized_git(".", GitScope::Internal)
        .args(["rev-parse", "--verify", "HEAD"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// The git empty-tree object: the diff base of a repository with no commits.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Record the whole working tree (tracked edits AND untracked, non-ignored
/// files) as a git tree object and return its id, without touching the
/// user's real `.git/index`.
///
/// Changes are staged into a *temporary* index (`GIT_INDEX_FILE` redirects
/// `git add`/`git write-tree` at a throwaway index). A temp *directory* is
/// used (not a pre-created temp file) because git rejects a zero-byte
/// existing index file; the index file inside the dir does not pre-exist, so
/// git creates a fresh one. The `TempDir` deletes it on drop, leaving the
/// user's index (`git status` / `.git/index`) exactly as it was.
fn snapshot_worktree_tree() -> anyhow::Result<String> {
    let tmp_index_dir = tempfile::Builder::new()
        .prefix("selfware-index-")
        .tempdir()
        .map_err(|e| anyhow::anyhow!("creating temp dir for git index: {}", e))?;
    let tmp_index = tmp_index_dir.path().join("index");

    // Seed the temporary index from HEAD before staging. Without this the index
    // starts EMPTY, so `git add -A` — which skips paths matched by `.gitignore`
    // — never re-adds tracked-but-ignored files, and a diff against HEAD then
    // reports every one of them as a spurious deletion (the giant phantom
    // patch: files that exist and are committed, reported as removed). Seeding
    // from HEAD makes those files present in the temp index, so an unchanged
    // tracked-ignored file stays unchanged and only real working-tree edits
    // (modifications, new files, genuine deletions) appear in the patch.
    let read_tree = std::process::Command::new("git")
        .sanitized_git(".", GitScope::Internal)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["read-tree", "HEAD"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    // If seeding failed while a HEAD actually exists, the index would start
    // empty and every tracked-but-.gitignore'd file would show as a phantom
    // deletion — refuse rather than emit a bogus patch. A repo with no commits
    // legitimately has no HEAD; there the empty index is correct.
    let seed_ok = matches!(read_tree, Ok(ref s) if s.success());
    if !seed_ok && head_exists() {
        anyhow::bail!("git read-tree HEAD failed while seeding the patch index");
    }

    let add_status = std::process::Command::new("git")
        .sanitized_git(".", GitScope::Internal)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["add", "-A"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    if !matches!(add_status, Ok(ref s) if s.success()) {
        anyhow::bail!("git add -A failed while staging the patch");
    }

    let out = std::process::Command::new("git")
        .sanitized_git(".", GitScope::Internal)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["write-tree"])
        .output()
        .map_err(|e| anyhow::anyhow!("running git write-tree: {}", e))?;
    // The tree id is owned before the temp index is dropped & cleaned up.
    drop(tmp_index_dir);
    if !out.status.success() {
        anyhow::bail!(
            "git write-tree failed (status={:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let tree = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if tree.is_empty() {
        anyhow::bail!("git write-tree printed no tree id");
    }
    Ok(tree)
}

/// The working tree as it stood when a headless run started, so the final
/// `patch_bytes`/`patch_lines`/`files_changed` measure only what THIS run
/// changed.
///
/// Without it the patch was measured against `HEAD`: uncommitted edits
/// already in the workspace (another session's work, the user's own WIP)
/// were reported as this run's patch — a read-only question showed
/// `"patch_bytes": 8204, "patch_lines": 177` (0.9.1 field report).
#[derive(Debug, Clone, Default)]
pub struct PatchBaseline {
    /// Tree id of the task-start working tree; `None` when it could not be
    /// recorded (not a git repository, git failure).
    tree: Option<String>,
}

impl PatchBaseline {
    /// Snapshot the current working tree. A failure is not fatal: the result
    /// then falls back to diffing against `HEAD` and says so in
    /// `patch_baseline`.
    pub fn capture() -> Self {
        match snapshot_worktree_tree() {
            Ok(tree) => Self { tree: Some(tree) },
            Err(e) => {
                tracing::debug!("task-start patch baseline not recorded: {e}");
                Self { tree: None }
            }
        }
    }

    /// No baseline: the patch is measured against `HEAD`.
    pub fn none() -> Self {
        Self { tree: None }
    }

    /// The recorded task-start tree id, if any.
    pub fn tree(&self) -> Option<&str> {
        self.tree.as_deref()
    }
}

/// `SessionResult.patch_baseline` value when the patch is this run's delta
/// from the task-start working tree.
pub const PATCH_BASELINE_TASK_START: &str = "task_start";
/// `SessionResult.patch_baseline` value when no task-start snapshot exists
/// and the patch is the whole working tree measured against `HEAD` (it may
/// include edits that predate the run).
pub const PATCH_BASELINE_HEAD: &str = "head";

/// Number of files a unified git patch touches (one `diff --git` header per
/// file; content lines are always prefixed and base85 binary data contains
/// no spaces, so the header cannot be mistaken).
pub fn patch_file_count(patch: &str) -> usize {
    patch
        .lines()
        .filter(|l| l.starts_with("diff --git "))
        .count()
}

/// Capture `git diff` from the current working directory against `HEAD`,
/// including newly added files and excluding selfware-internal scratch
/// directories. See [`capture_patch_since`] for the per-run delta.
#[cfg(test)]
pub fn capture_patch() -> anyhow::Result<String> {
    capture_patch_since(None)
}

/// Capture the working-tree patch relative to `baseline_tree` (a tree id from
/// [`PatchBaseline`]), or relative to `HEAD` when `None`.
///
/// Both sides are whole-tree snapshots, so edits already present at the
/// baseline cancel out and only the run's own changes (including new files,
/// deletions and commits the run made) remain.
pub fn capture_patch_since(baseline_tree: Option<&str>) -> anyhow::Result<String> {
    let end_tree = snapshot_worktree_tree()?;
    // A freshly `git init`-ed repo has no HEAD: diff against the standard
    // empty-tree object instead, so a brand-new repo reports its files as
    // additions (or an empty patch when nothing exists) rather than erroring.
    let diff_base = match baseline_tree {
        Some(tree) => tree,
        None if head_exists() => "HEAD",
        None => EMPTY_TREE,
    };
    let out = std::process::Command::new("git")
        .sanitized_git(".", GitScope::Internal)
        .args([
            "diff",
            "--binary",
            diff_base,
            end_tree.as_str(),
            "--",
            ".",
            ":(exclude).selfware/**",
            ":(exclude).claude/**",
            ":(exclude)__pycache__/**",
            ":(exclude)**/__pycache__/**",
            ":(exclude)selfware.toml",
            ":(exclude)*.bak",
            ":(exclude)**/*.bak",
        ])
        .output()
        .map_err(|e| anyhow::anyhow!("running git diff: {}", e))?;

    if !out.status.success() {
        anyhow::bail!(
            "git diff failed (status={:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    String::from_utf8(out.stdout).map_err(|e| anyhow::anyhow!("non-UTF8 patch: {}", e))
}

/// Progress emitter that writes newline-delimited JSON to stdout.
///
/// Also owns the stream's pending assistant text: [`Self::text_emitter`]
/// hands out an [`EventEmitter`] that batches `AssistantDelta` chunks into
/// `text_delta` lines. Both halves write under the same lock and every
/// progress event flushes pending text FIRST, so a consumer sees the answer
/// text and the tool/step events in the order they happened.
pub struct JsonlProgressEmitter {
    /// Pending assistant text not yet written; the mutex also serializes
    /// every stdout write of this stream.
    text: Arc<Mutex<String>>,
    /// First stdout write/flush I/O error observed during streaming.
    io_error: Arc<Mutex<Option<std::io::Error>>>,
}

impl JsonlProgressEmitter {
    pub fn new() -> Self {
        Self {
            text: Arc::new(Mutex::new(String::new())),
            io_error: Arc::new(Mutex::new(None)),
        }
    }

    /// An [`EventEmitter`] that turns streamed assistant text into
    /// `{"event":"text_delta","type":"text_delta","text":…}` lines on this
    /// stream and forwards every event (deltas included) to `inner` (the
    /// answer capture), so the final result keeps its `answer`.
    pub fn text_emitter(&self, inner: Arc<dyn EventEmitter>) -> StreamJsonTextEmitter {
        StreamJsonTextEmitter {
            text: Arc::clone(&self.text),
            io_error: Arc::clone(&self.io_error),
            inner,
        }
    }

    /// Write any pending assistant text now (end of run, before the result
    /// object).
    pub fn flush_text(&self) {
        let mut pending = self.text.lock().unwrap_or_else(|e| e.into_inner());
        write_pending_text(&mut pending, true, &self.io_error);
    }

    /// Return and clear any stdout write or flush error latched during this run.
    pub fn take_io_error(&self) -> anyhow::Result<()> {
        let mut guard = self.io_error.lock().unwrap_or_else(|e| e.into_inner());
        match guard.take() {
            Some(err) => {
                Err(crate::errors::map_output_io_error(err)
                    .context("stream-json stdout write failed"))
            }
            None => Ok(()),
        }
    }

    #[cfg(test)]
    pub(crate) fn write_line_to_for_test<W: std::io::Write>(&self, writer: W, line: &str) {
        write_jsonl_line_latching_error(writer, line, &self.io_error);
    }
}

/// Batch threshold for `text_delta` lines: pending text is written at each
/// newline, or once this many bytes accumulate without one. Token-sized
/// deltas would otherwise produce one JSON line per token.
pub const TEXT_DELTA_BATCH_BYTES: usize = 256;

/// JSONL line for one batch of assistant text.
pub fn text_delta_line(text: &str) -> Option<String> {
    serde_json::to_string(&serde_json::json!({
        "event": "text_delta",
        "type": "text_delta",
        "text": text,
    }))
    .ok()
}

/// The prefix of `pending` that is ready to be written: everything up to
/// and including the last newline, or all of it once it reaches
/// [`TEXT_DELTA_BATCH_BYTES`] (or when `force`). Empty when nothing is due.
pub fn text_delta_ready(pending: &str, force: bool) -> usize {
    if pending.is_empty() {
        return 0;
    }
    if force || pending.len() >= TEXT_DELTA_BATCH_BYTES {
        return pending.len();
    }
    pending.rfind('\n').map(|i| i + 1).unwrap_or(0)
}

/// Write the due part of `pending` as one `text_delta` line (caller holds
/// the stream lock) and drop it from the buffer.
fn write_jsonl_line_latching_error<W: std::io::Write>(
    mut writer: W,
    line: &str,
    io_error: &Mutex<Option<std::io::Error>>,
) {
    {
        let guard = io_error.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_some() {
            return;
        }
    }
    if let Err(err) = writeln!(writer, "{line}").and_then(|()| writer.flush()) {
        let mut guard = io_error.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(err);
        }
    }
}

fn write_pending_text(pending: &mut String, force: bool, io_error: &Mutex<Option<std::io::Error>>) {
    let n = text_delta_ready(pending, force);
    if n == 0 {
        return;
    }
    let chunk: String = pending.drain(..n).collect();
    if let Some(line) = text_delta_line(&chunk).and_then(validated_jsonl_line) {
        let stdout = std::io::stdout();
        write_jsonl_line_latching_error(stdout.lock(), &line, io_error);
    }
}

/// The assistant-text half of the stream-json writer — see
/// [`JsonlProgressEmitter::text_emitter`]. Reasoning (`ThinkingDelta`) is
/// NOT surfaced: it is the model's scratchpad, not the answer, and would
/// double the stream's volume.
pub struct StreamJsonTextEmitter {
    text: Arc<Mutex<String>>,
    io_error: Arc<Mutex<Option<std::io::Error>>>,
    inner: Arc<dyn EventEmitter>,
}

impl EventEmitter for StreamJsonTextEmitter {
    fn emit(&self, event: AgentEvent) {
        {
            let mut pending = self.text.lock().unwrap_or_else(|e| e.into_inner());
            match &event {
                AgentEvent::AssistantDelta { text } => {
                    pending.push_str(text);
                    write_pending_text(&mut pending, false, &self.io_error);
                }
                // Anything else marks a boundary: the text so far is complete.
                _ => write_pending_text(&mut pending, true, &self.io_error),
            }
        }
        self.inner.emit(event);
    }

    fn emit_terminal(&self, event: AgentEvent) {
        {
            let mut pending = self.text.lock().unwrap_or_else(|e| e.into_inner());
            write_pending_text(&mut pending, true, &self.io_error);
        }
        self.inner.emit_terminal(event);
    }
}

/// Add a `"type"` key equal to `"event"` to a stream-json line: consumers
/// written against the common `{"type": …}` JSONL convention can dispatch
/// on it, while existing consumers keep reading `"event"` unchanged.
fn with_type_key(line: String) -> String {
    match serde_json::from_str::<serde_json::Value>(&line) {
        Ok(serde_json::Value::Object(mut obj)) if !obj.contains_key("type") => {
            if let Some(ev) = obj.get("event").cloned() {
                obj.insert("type".into(), ev);
                return serde_json::Value::Object(obj).to_string();
            }
            line
        }
        _ => line,
    }
}

impl Default for JsonlProgressEmitter {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonlProgressEmitter {
    /// Build the JSONL line for a progress event, or `None` if the event is not
    /// surfaced in stream-json. Split out from `emit` so it is unit-testable
    /// without capturing stdout.
    pub(crate) fn event_json_line(event: ProgressEvent) -> Option<String> {
        Self::event_json_line_untyped(event).map(with_type_key)
    }

    fn event_json_line_untyped(event: ProgressEvent) -> Option<String> {
        match event {
            ProgressEvent::StepStarted { step, model, .. } => {
                serde_json::to_string(&HeadlessEvent::step_started(step, model)).ok()
            }
            ProgressEvent::ToolCallStarted { tool, args_short } => {
                serde_json::to_string(&HeadlessEvent::tool_call_started(tool, args_short)).ok()
            }
            ProgressEvent::ToolCallCompleted { tool, ok, .. } => {
                serde_json::to_string(&HeadlessEvent::tool_call_completed(tool, ok)).ok()
            }
            ProgressEvent::StepCompleted { step, .. } => {
                serde_json::to_string(&HeadlessEvent::step_completed(step)).ok()
            }
            ProgressEvent::TaskCompleted { outcome } => {
                if let Some((stop_reason, caveat)) =
                    ProgressEvent::parse_caveated_completion(&outcome)
                {
                    serde_json::to_string(&HeadlessEvent::task_completed_with_caveat(
                        stop_reason.to_string(),
                        caveat.to_string(),
                    ))
                    .ok()
                } else {
                    serde_json::to_string(&HeadlessEvent::task_completed(outcome)).ok()
                }
            }
            ProgressEvent::TaskFailed { reason } => {
                serde_json::to_string(&HeadlessEvent::task_failed(reason)).ok()
            }
            ProgressEvent::TurnDecision { decision, detail } => {
                if decision == "backend_change" {
                    if let Ok(change) = serde_json::from_str::<
                        crate::boot::offline_fallback::BackendChangeEvent,
                    >(&detail)
                    {
                        let mut v = serde_json::to_value(&change).ok()?;
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("event".into(), "backend_change".into());
                            obj.insert("decision".into(), "backend_change".into());
                            obj.insert(
                                "backend_change".into(),
                                serde_json::to_value(&change).ok()?,
                            );
                        }
                        return Some(v.to_string());
                    }
                }
                // `reason`/`outcome` are the original (backward-compatible)
                // keys; `decision`/`detail` name the same values plainly.
                let mut v = serde_json::to_value(HeadlessEvent::turn_decision(
                    decision.clone(),
                    detail.clone(),
                ))
                .ok()?;
                let obj = v.as_object_mut()?;
                obj.insert("decision".into(), decision.into());
                if !detail.is_empty() {
                    obj.insert("detail".into(), detail.into());
                }
                Some(v.to_string())
            }
            ProgressEvent::LlmRequestSent { tokens } => Some(
                serde_json::json!({
                    "event": "llm_request_sent",
                    "prompt_tokens": tokens,
                })
                .to_string(),
            ),
            ProgressEvent::LlmResponseReceived {
                finish_reason,
                completion_tokens,
                elapsed_ms,
            } => Some(
                serde_json::json!({
                    "event": "llm_response_received",
                    "finish_reason": finish_reason,
                    "completion_tokens": completion_tokens,
                    "elapsed_ms": elapsed_ms,
                })
                .to_string(),
            ),
            ProgressEvent::LlmWaiting {
                elapsed_secs,
                phase,
                tokens_so_far,
                tokens_source,
            } => Some(
                serde_json::json!({
                    "event": "llm_waiting",
                    "elapsed_secs": elapsed_secs,
                    "phase": phase,
                    "tokens_so_far": tokens_so_far,
                    "tokens_source": tokens_source,
                })
                .to_string(),
            ),
            _ => None,
        }
    }
}

/// Guard the JSONL stream: refuse to write a line that is not self-contained
/// valid JSON. stdout under `--output-format stream-json` is a
/// machine-readable stream — a single partial or malformed line would
/// silently break every downstream JSONL consumer (2026-09-22 container e2e
/// finding). Failing LOUDLY on stderr instead of emitting the corrupt line
/// keeps the rest of the stream parseable.
///
/// Every line this module produces is valid by construction (`event_json_line`
/// / `emit_result` serialize with serde), so the guard is a tripwire for a
/// future bug, not a recovery path: when it fires the line is dropped and the
/// defect is called out rather than corrupting the stream.
fn validated_jsonl_line(line: String) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(&line) {
        Ok(_) => Some(line),
        Err(e) => {
            eprintln!(
                "stream-json internal error: refusing to emit non-JSON line ({}); \
                 the event is dropped to protect the stream",
                e
            );
            None
        }
    }
}

impl ProgressEmitter for JsonlProgressEmitter {
    fn emit(&self, event: ProgressEvent) {
        if let Some(line) = Self::event_json_line(event).and_then(validated_jsonl_line) {
            let mut pending = self.text.lock().unwrap_or_else(|e| e.into_inner());
            // Text streamed before this event belongs before it.
            write_pending_text(&mut pending, true, &self.io_error);
            let stdout = std::io::stdout();
            write_jsonl_line_latching_error(stdout.lock(), &line, &self.io_error);
        }
    }
}

#[cfg(test)]
mod audit18_io_error_tests {
    use super::*;

    struct FailingWriter;
    impl std::io::Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("simulated ENOSPC"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn jsonl_progress_emitter_and_try_emit_result_propagate_stdout_write_errors() {
        let emitter = JsonlProgressEmitter::new();
        assert!(emitter.take_io_error().is_ok());

        emitter.write_line_to_for_test(FailingWriter, r#"{"event":"step_started"}"#);
        let err = emitter
            .take_io_error()
            .expect_err("latched stdout error must surface");
        assert!(format!("{err:#}").contains("simulated ENOSPC"));
        assert!(emitter.take_io_error().is_ok());

        let result = SessionResult {
            session_id: "io-err-test".to_string(),
            exit_status: 0,
            stop_reason: "completed".to_string(),
            num_turns: 1,
            patch_bytes: 0,
            patch_lines: 0,
            usage: TokenUsage::default(),
            model: "test".to_string(),
            duration_ms: 1,
            failure_mode: None,
            artifact_dir: None,
            outcome: "completed".to_string(),
            files_changed: 0,
            patch_baseline: "head".to_string(),
            token_accounting_complete: true,
            answer: None,
            requirements_audit: None,
            partial: None,
            resources: None,
            task_edited: None,
            review_coverage: None,
            done_check: None,
            backend_changes: Vec::new(),
            queued_work_pending: Vec::new(),
            queued_work_restored: Vec::new(),
            completion_detail: None,
            partial_reconciled_timeout: None,
            llm_timing: None,
        };
        assert!(try_emit_result_to(FailingWriter, &result, None).is_err());
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/headless/headless_test.rs"]
mod tests;
