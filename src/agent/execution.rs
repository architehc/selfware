use anyhow::{bail, Result};
use tracing::{debug, info};

use super::task_policy::{policy_envelope, PolicyKind};
use super::*;
use crate::errors::AgentError;
use crate::hooks::HookContext;

// Re-export items used by this module from sibling modules
pub(super) use super::recovery::ActionPrompt;

// Re-export type from tool_collect so existing call sites keep working
pub(super) use super::tool_collect::CollectedToolCall;

/// Default deadline (in milliseconds) to wait for the ESC listener to
/// acknowledge a pause request before giving up.  Kept as a `pub` constant
/// so callers or config layers can reference/override it if needed.
pub(super) const ESC_PAUSE_DEADLINE_MS: u64 = 250;

/// Marker embedded in the FILES:-guard discard directive so the recovery
/// layer (`recovery::build_no_action_prompt_message`) can recognize a pending
/// edit re-issue from the message tail alone — the Agent struct carries no
/// extra field for it. Single source of truth for both the push site (the
/// guard's discard branch) and the recovery check.
pub(super) const FILES_GUARD_DISCARD_MARKER: &str = "<files_guard_discarded_write/>";

/// Everything needed to re-record one turn's artifact once the agent knows
/// what it actually did with the response.
struct TurnArtifactCtx {
    step: usize,
    meta: Option<crate::api::types::ChatMetadata>,
    parsed: Vec<crate::api::types::ToolCall>,
    content: String,
    reasoning: Option<String>,
    /// Parsed tool names in call order.
    tool_names: Vec<String>,
}

/// Read a line from stdin, temporarily pausing the ESC listener so it yields
/// raw mode and stops competing for stdin events.  This prevents the deadlock
/// where `io::stdin().read_line()` blocks forever because crossterm raw mode
/// is active on another thread.
///
/// Input-ownership contract: once the listener acknowledges the pause
/// (`esc_pause_ack`), it has drained every event it already captured and does
/// not touch stdin again until unpaused, so for the rest of this call the
/// confirmation prompt is the SOLE reader of the input stream — no keystroke
/// can be split between the listener's queue buffer and this prompt. Events
/// that raced the handoff are discarded by the listener (with a logged note)
/// instead of being replayed later as a fake queued user message.
///
/// Timeout policy: there is deliberately NO timeout on the user's answer.
/// This prompt is the human-in-the-loop gate for destructive tool calls;
/// while it is open no tokens burn and no tool runs, so an idle prompt costs
/// nothing. A silent timeout would have to default to approve (unsafe) or to
/// deny (fabricating a decision the user never made) — both worse than
/// waiting. Ctrl+C remains available: the REPL's Ctrl+C signal handler still sets the
/// cancel token while this prompt is open. The only deadline here is
/// [`ESC_PAUSE_DEADLINE_MS`], which bounds the listener-handshake wait, never
/// the human's thinking time.
#[cfg(test)]
pub(super) async fn read_line_pausing_esc(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::io::Result<String> {
    read_line_pausing_esc_with_deadline(
        esc_paused,
        esc_pause_ack,
        tokio::time::Duration::from_millis(ESC_PAUSE_DEADLINE_MS),
    )
    .await
}

/// Same as `read_line_pausing_esc` but with an explicit ESC-ack deadline,
/// allowing callers to tune the wait when 250 ms is too short or too long.
#[cfg(test)]
pub(super) async fn read_line_pausing_esc_with_deadline(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
) -> std::io::Result<String> {
    read_line_pausing_esc_bounded(esc_paused, esc_pause_ack, esc_deadline, None)
        .await
        .map(|line| line.unwrap_or_default())
}

/// Run the blocking `f` (e.g. a pager that reads the keyboard) with the
/// ESC listener paused and the terminal in cooked mode, like
/// [`read_line_pausing_esc_bounded`] does for a typed answer.
pub(super) async fn with_esc_listener_paused<T: Send + 'static>(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    f: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    use std::sync::atomic::Ordering;
    esc_paused.store(true, Ordering::Release);
    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
    }
    let _ = crossterm::terminal::disable_raw_mode();
    let result = crate::tools::workspace_root::spawn_blocking(f)
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    esc_paused.store(false, Ordering::Release);
    esc_pause_ack.store(false, Ordering::Release);
    result
}

/// Discard terminal input typed before a confirmation question is shown, so
/// a line the operator entered earlier (say, answering a yes/no question in
/// the model's prose) is not read as the answer to a prompt they have not
/// seen yet. In the REPL the ESC listener owns the keyboard and drains what
/// raced the handoff; a one-shot run (`run`, `-p`, `improve`, `batch`) has
/// no listener, the terminal stays in cooked mode for the whole run and the
/// tty queues every completed line for the next `read_line` — which is the
/// prompt's. Call this BEFORE printing the question: anything typed after
/// the question is on screen is a real answer and must be kept.
pub(super) fn discard_pending_stdin() {
    #[cfg(unix)]
    {
        // SAFETY: tcflush only takes a file descriptor and a queue selector;
        // on a non-terminal stdin it fails with ENOTTY and changes nothing.
        let _ = unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    }
}

/// `read_line_pausing_esc` with an optional bound on how long to wait for
/// the operator. `Ok(None)` means the bound elapsed with no answer. The ESC
/// listener is always unpaused afterwards (a timeout around the plain reader
/// would drop it mid-read and leave the listener paused). An abandoned read
/// may still consume a later line; callers only use the bound where no
/// further operator input is expected (one-shot runs).
pub(super) async fn read_line_pausing_esc_bounded(
    esc_paused: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_pause_ack: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    esc_deadline: tokio::time::Duration,
    answer_timeout: Option<tokio::time::Duration>,
) -> std::io::Result<Option<String>> {
    use std::sync::atomic::Ordering;
    use tokio::io::AsyncBufReadExt;

    // Signal the ESC listener to pause and release raw mode
    esc_paused.store(true, Ordering::Release);
    let deadline = tokio::time::Instant::now() + esc_deadline;
    while !esc_pause_ack.load(Ordering::Acquire) && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(tokio::time::Duration::from_millis(5)).await;
    }
    // The ack wait can time out with raw mode still active; reading then means
    // the user's keystrokes are not echoed and Enter never prints a newline, so
    // the next output glues onto the prompt line ("Execute? ...: ✓ ..."). Force
    // cooked mode before reading — idempotent, and the listener re-enables raw
    // mode itself after unpause.
    let _ = crossterm::terminal::disable_raw_mode();

    let result: std::io::Result<Option<String>> = match answer_timeout {
        // Bounded: read on a plain OS thread, not tokio's stdin. tokio's
        // stdin reads on a runtime blocking thread, and the runtime waits for
        // those at shutdown — an abandoned read would keep the process from
        // exiting until someone pressed Enter. A detached OS thread blocked
        // on stdin does not hold up the runtime or process exit.
        Some(limit) => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            std::thread::Builder::new()
                .name("confirm-read".into())
                .spawn(move || {
                    let mut line = String::new();
                    let read = std::io::stdin().read_line(&mut line).map(|_| line);
                    let _ = tx.send(read);
                })
                .map_err(std::io::Error::other)?;
            match tokio::time::timeout(limit, rx).await {
                Ok(Ok(read)) => read.map(Some),
                Ok(Err(_closed)) => Ok(None),
                Err(_elapsed) => Ok(None),
            }
        }
        None => {
            let mut response = String::new();
            let stdin = tokio::io::stdin();
            let mut reader = tokio::io::BufReader::new(stdin);
            reader
                .read_line(&mut response)
                .await
                .map(|_| Some(response))
        }
    };

    // Unpause — the listener will re-enter raw mode on its own
    esc_paused.store(false, Ordering::Release);
    esc_pause_ack.store(false, Ordering::Release);

    result
}

/// Count source files in the current workdir (up to `cap`, then early-return).
///
/// Used by the ESCALATED progress guard to decide whether the workdir is a
/// real existing codebase (in which case the Rust scaffold injection is the
/// wrong move) or an empty SAB-style scratch project (where scaffold is fine).
///
/// We only need to know whether *any* substantial source exists, so we cap
/// the count and skip well-known build / dependency / cache directories. The
/// scaffold target `src/lib.rs` itself is excluded so that an empty SAB
/// template still reports zero.
pub(super) async fn count_source_files_in_workdir(cap: usize) -> usize {
    use std::path::Path;

    const SOURCE_EXTS: &[&str] = &[
        "rs", "py", "go", "js", "ts", "jsx", "tsx", "java", "rb", "c", "cpp", "cc", "cxx", "h",
        "hpp", "kt", "swift", "scala", "ml", "fs", "cs", "php", "lua", "ex", "exs", "erl", "clj",
        "dart", "zig",
    ];
    const EXCLUDED_DIRS: &[&str] = &[
        "target",
        "node_modules",
        "vendor",
        ".git",
        "__pycache__",
        "dist",
        "build",
        ".venv",
        "venv",
        "env",
        "out",
        ".next",
        ".cache",
        "site-packages",
    ];

    let workdir = crate::tools::workspace_root::current_path();

    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        let walker = walkdir::WalkDir::new(&workdir)
            .max_depth(4)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                if e.depth() == 0 {
                    return !crate::safety::source_context::discovery_root_is_private(e.path());
                }
                crate::evolve::graph::retain_repository_entry(e)
                    && !EXCLUDED_DIRS.contains(&name.as_ref())
            });

        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();

            // Skip the scaffold target itself.
            if path.file_name() == Some(std::ffi::OsStr::new("lib.rs"))
                && path.parent().and_then(Path::file_name) == Some(std::ffi::OsStr::new("src"))
                && path.parent().and_then(Path::parent) == Some(workdir.as_path())
            {
                continue;
            }

            let ext = match path.extension().and_then(|e| e.to_str()) {
                Some(e) => e.to_ascii_lowercase(),
                None => continue,
            };
            if !SOURCE_EXTS.contains(&ext.as_str()) {
                continue;
            }
            count += 1;
            if count >= cap {
                return count;
            }
        }
        count
    })
    .await
    .unwrap_or(0)
}

/// Manifests that declare the workdir's home language as something other than
/// Rust. The ESCALATED progress guard consults these to stop the Rust scaffold
/// (`src/lib.rs` + `cargo test`) from being injected into a fresh Python / JS /
/// Go / ... project whose only sign of life is its manifest — writing a
/// foreign-language stub into it pollutes real work and points the agent at a
/// toolchain that cannot test its deliverable.
const NON_RUST_WORKDIR_MANIFESTS: &[&str] = &[
    // Python
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "poetry.lock",
    "uv.lock",
    // JS / TS
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "tsconfig.json",
    // Go
    "go.mod",
    "go.work",
    "Gopkg.toml",
    // JVM
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    // Ruby / PHP / Swift / Kotlin / Dart / Elixir / Haskell / C / C++
    "Gemfile",
    "composer.json",
    "Package.swift",
    "pubspec.yaml",
    "mix.exs",
    "stack.yaml",
    "cabal.project",
    "CMakeLists.txt",
    "meson.build",
];

/// Whether the ESCALATED progress guard may inject the Rust scaffold into the
/// current workdir. Rust is scaffolded only on POSITIVE evidence that Rust is
/// intended (P2 review finding): Cargo.toml present, or — when the workdir
/// carries no manifest at all — the task text itself names a `.rs` target or
/// cargo/rust vocabulary. Absence of a non-Rust manifest is NOT enough: an
/// empty directory with an explicit non-Rust request ("create hello.py",
/// "write a bash deploy script") must never receive a foreign-language stub
/// and a `cargo test` directive.
pub(super) async fn rust_scaffold_allowed(task_context: &str) -> bool {
    let workdir = crate::tools::workspace_root::current_path();
    if workdir.join("Cargo.toml").is_file() {
        return true;
    }
    if NON_RUST_WORKDIR_MANIFESTS
        .iter()
        .any(|name| workdir.join(name).is_file())
    {
        return false;
    }
    task_specifies_rust(task_context)
}

/// Does the task text positively indicate Rust — a `.rs` file target or
/// cargo / rustc / "rust" vocabulary? Boundary-checked so "trust"/"thrust"
/// never count as "rust".
fn task_specifies_rust(task_context: &str) -> bool {
    let lower = task_context.to_lowercase();
    if lower.contains(".rs") || lower.contains("cargo") || lower.contains("rustc") {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|word| word == "rust")
}

/// Try to extract a `base64_png` field from a JSON tool result string.
pub(super) fn try_extract_base64_png(result: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()?
        .get("base64_png")?
        .as_str()
        .map(String::from)
}

/// Build a text summary of a JSON tool result by removing the large `base64_png`
/// blob and adding an `"image_attached": true` marker.
pub(super) fn build_image_result_summary(result: &str) -> String {
    if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(result) {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("base64_png");
            obj.insert("image_attached".to_string(), serde_json::Value::Bool(true));
        }
        serde_json::to_string(&v).unwrap_or_else(|_| result.to_string())
    } else {
        result.to_string()
    }
}

impl Agent {
    fn note_mutation_no_tool_stall(&mut self, context: &str) -> Result<()> {
        if !(self.current_task_requires_mutation() && self.total_mutating_tool_calls() == 0) {
            return Ok(());
        }

        const MAX_MUTATION_NO_TOOL_STALLS: usize = 6;
        self.consecutive_no_action_prompts += 1;
        self.total_no_action_prompts += 1;
        if self.consecutive_no_action_prompts >= MAX_MUTATION_NO_TOOL_STALLS {
            bail!(
                "NONTERM_PROSE_NO_TOOL: mutation-required task produced {} consecutive no-tool turns with 0 mutating tools ({})",
                self.consecutive_no_action_prompts,
                context
            );
        }
        Ok(())
    }

    /// Lifetime abort for a mutation-required task that keeps producing tool-less
    /// turns with ZERO mutating tool calls — the model narrates "done" (or gets
    /// auto-recovered by the fallback) without ever editing. Both the
    /// ForceFallback path and the completion-gate-rejection path funnel through
    /// here so there is ONE owner: one counter (`mutation_gate_rejections`) and
    /// one threshold. Previously each path incremented the same counter but
    /// checked it against a different limit (8 vs 4), so the higher one was
    /// effectively dead and the abort point was hard to reason about. The counter
    /// is immune to the per-turn "fallback succeeded" reset — it clears only on a
    /// real mutating call (`note_mutating_tool_call`) — and aborts ~10× cheaper
    /// than letting the loop burn all iterations.
    fn note_mutation_zero_edit_stall(&mut self, diagnosis: &str) -> Result<()> {
        if !(self.current_task_requires_mutation() && self.total_mutating_tool_calls() == 0) {
            return Ok(());
        }
        const MAX_MUTATION_ZERO_EDIT_STALLS: usize = 4;
        const WRITE_EARLY_DIRECTIVE_AT: usize = 2;
        self.mutation_gate_rejections += 1;
        // Write-early directive: at the halfway point, before the abort, push
        // the model to commit — every zero-score probe run (27B on vero,
        // northcode's FAKE_COMPLETE_LOOP) read forever and never wrote. A
        // wrong first attempt it can fix beats perfect planning.
        if self.mutation_gate_rejections == WRITE_EARLY_DIRECTIVE_AT {
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 You have made NO edits yet on a task that requires changing files. \
                 Stop planning and make your FIRST concrete edit NOW: pick the most \
                 promising file and write the change, even if imperfect — a wrong \
                 attempt you can fix after verification beats more analysis. \
                 If you have not declared one yet, put a `FILES: <path>` line in the SAME \
                 response as your `file_edit`/`file_write` call — that combination is \
                 accepted; a bare write without it is discarded. Do NOT \
                 answer in prose without a tool call.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }
        if self.mutation_gate_rejections >= MAX_MUTATION_ZERO_EDIT_STALLS {
            bail!(
                "FAKE_COMPLETE_LOOP: {} no-tool turns on a mutation-required task with 0 mutating \
                 tool calls ({}) — the model is not converging to an edit; aborting early instead \
                 of burning iterations",
                self.mutation_gate_rejections,
                diagnosis
            );
        }
        Ok(())
    }

    /// P2.1 FILES: checklist guard. Returns true when a file-write tool call
    /// should be blocked because no files checklist has been seen and no prior
    /// write has succeeded. `has_file_write_intent` must only count calls that
    /// write file content (see `tool_call_is_file_write_intent`) — mutating
    /// shell commands like mkdir/npm install must not trip this guard. When
    /// force-mutation recovery is pending, the guard is bypassed once and the
    /// pending flag is consumed.
    fn check_files_guard(&mut self, has_file_write_intent: bool) -> bool {
        // Verified read-only task: no FILES: ceremony. The session intends
        // zero edits — if the model edits anyway, the block+discard only
        // burns turns re-issuing (qwen capstone: refused while complying on
        // a read-only session, and the "edit not applied" misfire).
        if self.current_task_is_read_only() {
            return false;
        }
        let blocked = has_file_write_intent
            && !self.has_written_any_file
            && !self.files_checklist_seen
            && !self.force_mutation_pending;
        if !blocked && has_file_write_intent && self.force_mutation_pending {
            self.force_mutation_pending = false;
        }
        blocked
    }

    /// True when the tool batch contains at least one write and EVERY write
    /// targets a file the agent has already read. Such an edit is not "blind"
    /// (the read established which file changes), so the FILES: checklist guard
    /// should not block it. Returns false if there are no writes, or any write
    /// targets a file that was never read (a genuinely blind edit / new file).
    fn writes_target_only_read_files(&self, tool_calls: &[CollectedToolCall]) -> bool {
        let mut saw_write = false;
        for (name, args_str, _) in tool_calls {
            if !tool_call_is_file_write_intent(name, args_str) {
                continue;
            }
            saw_write = true;
            // Every target the call writes — file_multi_edit's `edits[].path`
            // and patch_apply's diff headers included, not just a top-level
            // `path` (N1 Rule-5 sweep). No parseable target → blind. Looked
            // up by the tracker's canonical key.
            let targets = write_targets(name, args_str);
            let target_read = !targets.is_empty()
                && targets
                    .iter()
                    .all(|p| self.file_tracker.read_state_of(p).is_some());
            if !target_read {
                return false;
            }
        }
        saw_write
    }

    /// True when the batch contains at least one file-write-intent call and
    /// EVERY such call creates a NEW file — its `path` does not exist on disk.
    /// A creation cannot contradict or overwrite an existing file, which is
    /// the only thing the FILES: checklist guard protects against (blind edits
    /// of / overwrites of files the model never identified). On greenfield
    /// work there is nothing on disk to contradict, so the guard must not
    /// discard the write — doing so burned the model's (possibly minutes-long)
    /// reasoning call for zero progress. Shell writes have no reliably
    /// parseable target path, so they never qualify and stay gated.
    fn writes_target_only_new_files(&self, tool_calls: &[CollectedToolCall]) -> bool {
        let mut saw_write = false;
        for (name, args_str, _) in tool_calls {
            if !tool_call_is_file_write_intent(name, args_str) {
                continue;
            }
            saw_write = true;
            let targets = write_targets(name, args_str);
            let target_is_new = !targets.is_empty()
                && targets.iter().all(|p| {
                    // The path is model output probed BEFORE the safety
                    // check: only answer "new" for an anchored path the
                    // file-tool policy allows, so the guard's decision never
                    // reveals whether a file outside the workspace exists.
                    let anchored = self
                        .tools
                        .workspace_root()
                        .anchor_path(std::path::Path::new(p));
                    self.validate_context_path(&anchored).is_ok() && !anchored.exists()
                });
            if !target_is_new {
                return false;
            }
        }
        saw_write
    }

    /// True if `line` looks like a `FILES:` checklist header.
    ///
    /// Tolerant of leading markdown decoration and case, because capable hosted
    /// models (e.g. GLM-4.x/5.x) format the header as `**FILES:**`, `- Files:`,
    /// or `#### FILES:` rather than a bare `FILES:`. Without this tolerance the
    /// P2.1 edit guard never sees the checklist, blocks every edit, and the model
    /// loops emitting the (unrecognized) header as prose — surfacing as
    /// `NONTERM_PROSE_NO_TOOL`.
    fn is_files_checklist_line(line: &str) -> bool {
        let cleaned = line.trim_start().trim_start_matches(|c: char| {
            matches!(c, '*' | '#' | '`' | '-' | '>' | '_' | '•' | ' ' | '\t')
        });
        cleaned.to_ascii_lowercase().starts_with("files:")
    }

    /// Execute a step with tool call logging for checkpoints
    /// If `use_last_message` is true, process tool calls from the last assistant message
    /// instead of making a new API call (used after planning phase)
    pub(super) async fn execute_step_with_logging(
        &mut self,
        _task_description: &str,
    ) -> Result<bool> {
        // Done-check before the model turn (only when switched on, see
        // `done_check`): a requested (finish-stall / wrap-up) or near-cap
        // check whose verified DONE answer clears the completion gate
        // completes the step with that answer — the loop's normal completion
        // path finalizes it (and enforces the hard budgets after the step).
        let done_resolution = Box::pin(self.done_check_before_turn()).await;
        if self.is_cancelled() {
            return Err(AgentError::for_current_shutdown().into());
        }
        if done_resolution == Some(super::done_check::DoneResolution::Complete) {
            return Ok(true);
        }
        self.execute_step_internal(false).await
    }

    /// Execute tool calls from the last assistant message (after planning)
    pub(super) async fn execute_pending_tool_calls(
        &mut self,
        _task_description: &str,
    ) -> Result<bool> {
        self.execute_step_internal(true).await
    }

    /// Write a per-turn debug artifact for the current step.
    ///
    /// Called from within `execute_step_internal` once we know what the
    /// agent decided to do with the model's response.  Honours
    /// `agent.disable_turn_artifacts`; failures are logged, never returned.
    pub(super) async fn write_turn_artifact(
        &mut self,
        step: usize,
        chat_metadata: Option<&crate::api::types::ChatMetadata>,
        parsed_tool_calls: &[crate::api::types::ToolCall],
        decision: super::turn_artifacts::AgentDecision,
        response_text: &str,
        reasoning_content: Option<&str>,
    ) {
        // Surface a live progress event for turn decisions that would otherwise
        // be invisible (a refused / no-op / nudged / aborted turn currently
        // renders as step_started -> step_completed with nothing between). This
        // runs BEFORE the artifact-disabled guard so live visibility does not
        // depend on turn artifacts being enabled. Tool-executing and completed
        // turns are already visible via tool events / task_completed, so they
        // are intentionally not re-emitted here.
        {
            use super::turn_artifacts::AgentDecision as AD;
            let live: Option<(&str, String)> = match &decision {
                AD::NoToolCall => Some(("no_tool_call", String::new())),
                AD::NudgeInjected { reason } => {
                    Some(("nudge_injected", reason.chars().take(120).collect()))
                }
                AD::Aborted { reason } => Some(("aborted", reason.chars().take(120).collect())),
                AD::Refused { reason } => Some(("refused", reason.chars().take(120).collect())),
                AD::RejectedTools { rejected_tools } => Some((
                    "rejected_tools",
                    rejected_tools
                        .iter()
                        .map(|t| t.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                        .chars()
                        .take(120)
                        .collect(),
                )),
                AD::StoppedBeforeDispatch { reason, .. } => Some((
                    "stopped_before_dispatch",
                    reason.chars().take(120).collect(),
                )),
                AD::ExecutedTools { .. } | AD::Dispatched { .. } | AD::FinalAnswer { .. } => None,
            };
            if let Some((decision_name, detail)) = live {
                self.emit_progress(super::progress::ProgressEvent::TurnDecision {
                    decision: decision_name.to_string(),
                    detail,
                });
            }
        }

        // Only an artifact written by THIS call may be refined by a later
        // replayed step; a skipped write must not leave an older turn there.
        self.last_turn_artifact = None;
        if self.config.agent.disable_turn_artifacts {
            return;
        }
        // Skip when there's no fresh API call for this step — replays of
        // prior assistant messages (use_last_message=true) don't have a
        // request body to capture, and cache hits leave request_body empty.
        let Some(meta) = chat_metadata else {
            return;
        };
        let body_is_empty = meta.request_body.is_null()
            || meta
                .request_body
                .as_object()
                .map(|o| o.is_empty())
                .unwrap_or(true);
        if body_is_empty {
            return;
        }
        let mut request_body = meta.request_body.clone();
        super::turn_artifacts::sanitize_request_body(&mut request_body);

        // Reconstruct a minimal response_body from what we have. Streaming
        // never gives us back the original JSON — we build a faithful shape
        // that includes the assembled assistant message + reasoning_content
        // + parsed tool calls + reconciled usage so the artifact mirrors the on-the-wire format.
        let total_tokens = match (meta.prompt_tokens, meta.completion_tokens) {
            (Some(p), Some(c)) => Some(p.saturating_add(c)),
            (Some(p), None) => Some(p),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        let response_body = serde_json::json!({
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": response_text,
                    "reasoning_content": reasoning_content,
                    "tool_calls": parsed_tool_calls,
                },
                "finish_reason": meta.finish_reason,
            }],
            "usage": {
                "prompt_tokens": meta.prompt_tokens,
                "completion_tokens": meta.completion_tokens,
                "total_tokens": total_tokens,
            },
        });

        let workdir = crate::tools::workspace_root::current_path();
        // Append-only history: the first write of a reserved step takes the
        // next slot no earlier process wrote; refinements of the same turn
        // reuse that slot. Numbering continues after a moved slot.
        let slot = match self.turn_artifact_slots.get(&step) {
            Some(slot) => *slot,
            None => {
                let slot = super::turn_artifacts::next_free_step(&workdir, step);
                if slot != step {
                    debug!(
                        "turn artifact {} already exists on disk; writing this turn as {}",
                        step, slot
                    );
                }
                self.turn_artifact_slots.insert(step, slot);
                self.turn_artifact_seq = self.turn_artifact_seq.max(slot);
                slot
            }
        };
        self.last_turn_artifact = Some((step, meta.clone()));
        let evidence = Some(self.evidence_snapshot());
        let artifact = super::turn_artifacts::TurnArtifact {
            step: slot,
            timestamp: chrono::Utc::now(),
            request_body,
            response_body,
            finish_reason: meta.finish_reason.clone(),
            completion_tokens: meta.completion_tokens,
            prompt_tokens: meta.prompt_tokens,
            reasoning_content: reasoning_content.map(|s| s.to_string()),
            parsed_tool_calls: parsed_tool_calls.to_vec(),
            agent_decision: decision,
            elapsed_ms: meta.elapsed_ms,
            time_to_headers_ms: meta.time_to_headers_ms,
            evidence,
            logprobs: meta.logprobs.clone(),
        };
        super::turn_artifacts::write_artifact(&workdir, &artifact).await;
    }

    /// Re-record the decision of the turn described by `ctx`.
    async fn refine_turn_artifact(
        &mut self,
        ctx: &TurnArtifactCtx,
        decision: super::turn_artifacts::AgentDecision,
    ) {
        self.write_turn_artifact(
            ctx.step,
            ctx.meta.as_ref(),
            &ctx.parsed,
            decision,
            &ctx.content,
            ctx.reasoning.as_deref(),
        )
        .await;
    }

    /// Record that the turn's parsed calls never reached dispatch.
    async fn record_stopped_before_dispatch(&mut self, ctx: &TurnArtifactCtx, reason: &str) {
        let decision = super::turn_artifacts::AgentDecision::StoppedBeforeDispatch {
            reason: reason.to_string(),
            tools: ctx.tool_names.clone(),
        };
        self.refine_turn_artifact(ctx, decision).await;
    }

    /// Record that the turn ended with an accepted final answer.
    async fn record_final_answer(&mut self, ctx: &TurnArtifactCtx, text: &str) {
        let decision = super::turn_artifacts::AgentDecision::FinalAnswer {
            text: text.to_string(),
        };
        self.refine_turn_artifact(ctx, decision).await;
    }

    /// Dispatch the model's batch while journaling what the dispatcher did
    /// with each call, then record the turn's real decision: executed calls
    /// with their outcomes, calls refused before execution with the reason,
    /// or a stop before dispatch (budget cap, progress guard, cancellation).
    ///
    /// `parse_rejections` are tool calls from the same response that no parser
    /// accepted: each is answered with a refusal tool-result BEFORE the batch
    /// runs, so the model is told it did not run and the artifact lists it in
    /// `rejected_tools` (the same funnel as every other pre-execution refusal).
    ///
    /// Fails with `TOOL_PROTOCOL_STALL` when this turn ran nothing because of
    /// the tool protocol and too many recent dispatched turns did the same
    /// (see `protocol_stall`).
    async fn dispatch_model_batch(
        &mut self,
        ctx: &TurnArtifactCtx,
        tool_calls: Vec<CollectedToolCall>,
        parse_rejections: &[crate::tool_parser::ParseRejection],
    ) -> Result<()> {
        self.dispatch_journal = Some(Vec::new());
        for rejection in parse_rejections {
            let name = rejection
                .tool_name
                .clone()
                .unwrap_or_else(|| "unparsed_tool_call".to_string());
            let call_id = format!("call_{}", uuid::Uuid::new_v4());
            self.push_tool_result_message(false, &call_id, &name, "{}", false, &rejection.reason)
                .await;
        }
        // Finish-stall watch over the model's own calls (parse rejections
        // above are protocol failures, not reads).
        let green = self.finish_stall_tree_green();
        self.finish_stall
            .begin_turn(ctx.step, green, self.mutation_sequence);
        let batch_result = if tool_calls.is_empty() {
            Ok(())
        } else {
            self.execute_tool_batch(tool_calls).await
        };
        self.finish_stall_end_turn();
        let journal = self.dispatch_journal.take().unwrap_or_default();
        let unanswered_reason = match &batch_result {
            Err(e) => format!("not dispatched: {}", e),
            Ok(()) if self.is_cancelled() => "not dispatched: cancelled".to_string(),
            Ok(()) => "not dispatched".to_string(),
        };
        self.insert_missing_latest_assistant_tool_results(&unanswered_reason);
        let decision =
            super::turn_artifacts::classify_dispatch(&ctx.tool_names, &journal, &unanswered_reason);
        // Every dispatched turn, text or native, passes here: this is the one
        // place that sees whether the turn ran anything or failed at the tool
        // protocol (unparseable, malformed native, unknown tool).
        let stall = self
            .protocol_stall
            .record(super::protocol_stall::protocol_failure_reasons(
                &decision,
                parse_rejections,
            ));
        self.refine_turn_artifact(ctx, decision).await;
        match stall {
            Some(message) if batch_result.is_ok() => {
                tracing::warn!("{}", message);
                Err(anyhow::anyhow!(message))
            }
            _ => batch_result,
        }
    }

    /// Insert synthetic error tool-result messages for any unanswered native
    /// `tool_calls` on the latest `assistant` turn, splicing them immediately
    /// after that assistant's contiguous `role == "tool"` run so they always
    /// precede any trailing `user` message (e.g. a stale-citations notice).
    pub(super) fn insert_missing_latest_assistant_tool_results(&mut self, reason: &str) {
        let Some(last_assistant_idx) = self.messages.iter().rposition(|m| m.role == "assistant")
        else {
            return;
        };
        let Some(calls) = self.messages[last_assistant_idx].tool_calls.clone() else {
            return;
        };
        if calls.is_empty() {
            return;
        }
        let mut insert_pos = last_assistant_idx + 1;
        while insert_pos < self.messages.len() && self.messages[insert_pos].role == "tool" {
            insert_pos += 1;
        }
        let mut answered: std::collections::HashSet<String> = self.messages
            [last_assistant_idx + 1..insert_pos]
            .iter()
            .filter_map(|m| m.tool_call_id.clone())
            .collect();
        let mut synthetic = Vec::new();
        for call in calls {
            if answered.insert(call.id.clone()) {
                let payload = serde_json::json!({
                    "error": format!(
                        "Tool '{}' was interrupted before completion ({}); re-run if needed.",
                        call.function.name, reason
                    )
                })
                .to_string();
                synthetic.push(crate::api::types::Message::tool(payload, &call.id));
            }
        }
        if !synthetic.is_empty() {
            self.messages.splice(insert_pos..insert_pos, synthetic);
        }
    }

    /// Internal execution logic
    /// If `use_last_message` is true, process tool calls from the last assistant message
    ///
    /// Wraps [`Self::execute_step_internal_inner`] so a `StepCompleted` progress
    /// event always fires after the step body returns — even on early returns
    /// from guards or error paths.  The inner function's many `return Ok(...)`
    /// branches still work; we just emit one trailing event when it unwinds.
    pub(crate) async fn execute_step_internal(&mut self, use_last_message: bool) -> Result<bool> {
        let step_at_entry = self.loop_control.current_step().saturating_add(1);
        let result = self
            .execute_step_internal_inner_boxed(use_last_message)
            .await;
        self.emit_progress(super::progress::ProgressEvent::StepCompleted {
            step: step_at_entry,
            mutating_tools_so_far: self.mutating_tool_call_count(),
        });
        result
    }

    #[inline(never)]
    fn execute_step_internal_inner_boxed(
        &mut self,
        use_last_message: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + '_>> {
        Box::pin(self.execute_step_internal_inner(use_last_message))
    }

    /// Update `consecutive_read_only_steps` and `seen_read_targets` based on
    /// the tool calls in the current step.
    ///
    /// When the step contains a write/edit/delete tool, both the counter and
    /// the seen-set are cleared (the agent made progress).
    ///
    /// When the step is read-only, the **investigation-progress reset** (bug
    /// #13) kicks in: if any read-only tool targets a *novel* file path / grep
    /// query (not yet in `seen_read_targets`), the counter is **decremented**
    /// because the agent is exploring new ground.  Only when every read target
    /// is redundant (already seen this streak) does the counter increment,
    /// ensuring true infinite re-read loops still climb to the threshold.
    pub(super) fn update_read_only_step_tracking(
        &mut self,
        tool_calls: &[super::execution::CollectedToolCall],
        has_write_tool: bool,
    ) {
        if has_write_tool {
            self.consecutive_read_only_steps = 0;
            self.seen_read_targets.clear();
            return;
        }

        let has_novel_target = tool_calls.iter().any(|(name, args_str, _)| {
            if !super::tool_dispatch::tool_call_is_observational(name, args_str) {
                return false;
            }
            match super::tool_dispatch::read_tool_target(name, args_str) {
                Some(target) => !self.seen_read_targets.contains(&target),
                None => false,
            }
        });

        for (name, args_str, _) in tool_calls {
            if super::tool_dispatch::tool_call_is_observational(name, args_str) {
                if let Some(target) = super::tool_dispatch::read_tool_target(name, args_str) {
                    self.seen_read_targets.insert(target);
                }
            }
        }

        // A re-read of a file whose earlier result was trimmed/compacted out
        // of the context restores lost content: it is not a redundant read,
        // so the step neither advances nor relieves the streak (bounded per
        // path by EVICTED_REREAD_EXEMPTION_CAP).
        let mut has_evicted_reread = false;
        if !has_novel_target {
            for (name, args_str, _) in tool_calls {
                if self.spend_evicted_reread_exemption(name, args_str, |b| &mut b.read_only_steps) {
                    has_evicted_reread = true;
                }
            }
        }

        if has_novel_target {
            self.consecutive_read_only_steps = self.consecutive_read_only_steps.saturating_sub(1);
        } else if !has_evicted_reread {
            self.consecutive_read_only_steps += 1;
        }
    }

    /// Pick the verification command to auto-run when the model keeps
    /// answering without re-verifying (the StaleVerification churn breaker).
    /// Re-run a failed check the edits have outdated; otherwise reuse the
    /// most recent verification call with its original arguments; otherwise
    /// prefer language manifests over generic directory heuristics.
    /// Returns `None` when there is no honest command to run.
    /// The tuple is `(tool_name, tool_args_json, display_command)`.
    fn stale_verification_rescue_call(&self) -> Option<(String, String, String)> {
        let display_for = |tool_name: &str, args: &str| {
            serde_json::from_str::<serde_json::Value>(args)
                .ok()
                .and_then(|args| {
                    args.get("command")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| tool_name.to_owned())
        };
        // A check that failed before the latest edit and has not run since is
        // what the gate is waiting on; re-running the most recent (different,
        // passing) check instead answers nothing and loops to the cap.
        if let Some(super::preexisting_failure::RerunSpec::Tool { name, args }) = self
            .verification_failures
            .stale_unresolved(&self.verification_task_root(), self.mutation_sequence)
            .and_then(|record| record.rerun.as_ref())
        {
            if self.tools.get(name).is_some() {
                return Some((name.clone(), args.clone(), display_for(name, args)));
            }
        }
        // A verifier the run already used is stronger evidence than a guessed
        // ecosystem default. Keep its full arguments (notably working_dir).
        if let Some(call) = self.current_checkpoint.as_ref().and_then(|checkpoint| {
            checkpoint.tool_calls.iter().rev().find(|call| {
                self.tools.get(&call.tool_name).is_some()
                    && super::tool_dispatch::tool_call_is_verification(
                        &call.tool_name,
                        &call.arguments,
                    )
            })
        }) {
            let display = display_for(&call.tool_name, &call.arguments);
            return Some((call.tool_name.clone(), call.arguments.clone(), display));
        }
        let root = super::current_project_root();
        // Lean 4 project: rescue with `lake build` (the proof check), never
        // cargo_check — a Lean repo treated as Rust fails spuriously and
        // wastes the recovery slot (gemini-3.8-flash vero probe finding).
        let is_lean = root.join("lakefile.toml").exists() || root.join("lakefile.lean").exists();
        if is_lean && self.tools.get("shell_exec").is_some() {
            return Some((
                "shell_exec".to_string(),
                serde_json::json!({"command": "lake build"}).to_string(),
                "lake build".to_string(),
            ));
        }
        let is_rust = root.join("Cargo.toml").exists()
            && super::verification_scope::cargo_applies_to_task(&self.verification_task_root());
        if is_rust && self.tools.get("cargo_check").is_some() {
            return Some((
                "cargo_check".to_string(),
                "{}".to_string(),
                "cargo_check".to_string(),
            ));
        }
        // Multi-ecosystem fallbacks (external review, TB4 production-planning
        // finding): without these, a Python/Node/Go/C++ project with no prior
        // model-run verification command deadlocks on StaleVerification —
        // the model completes in prose, the gate refuses, the run burns its
        // budget apologizing. Manifests take precedence over the generic
        // tests-directory fallback; `make test` remains a best-effort guess.
        if self.tools.get("shell_exec").is_some() {
            let ecosystem: Option<&str> = if root.join("go.mod").exists() {
                Some("go test ./...")
            } else if root.join("pyproject.toml").exists()
                || root.join("pytest.ini").exists()
                || root.join("setup.cfg").exists()
            {
                Some("python -m pytest")
            } else if root.join("package.json").exists() {
                Some("npm test")
            } else if root.join("Makefile").exists() {
                Some("make test")
            } else if root.join("tests").is_dir() {
                Some("python -m pytest")
            } else {
                None
            };
            if let Some(cmd) = ecosystem {
                return Some((
                    "shell_exec".to_string(),
                    serde_json::json!({"command": cmd}).to_string(),
                    cmd.to_string(),
                ));
            }
        }
        None
    }

    /// Edit-failure loop handling after a successful mutation: the FIRST time
    /// suppressions reach the threshold after a mutating call, recover (reset
    /// the counter, clear the failed-tool cache, force a fresh read) instead of
    /// killing the run — the old direct bail killed TB4 medical-claims at iter
    /// 37 after a SUCCESSFUL mutation with zero recovery chance (kimi-k3 +
    /// deepseek diagnoses). Only a recurrence after that recovery is fatal.
    fn handle_edit_failure_loop(&mut self) -> Result<()> {
        if !(self.current_task_requires_mutation()
            && self.mutating_tool_call_count() > 0
            && self.consecutive_suppressions >= 3)
        {
            return Ok(());
        }
        if self.edit_loop_recovery_used {
            bail!(
                "EDIT_FAILURE_LOOP_AFTER_EDIT: repeated stale edit retries after a successful mutation; stopping so the captured patch can be evaluated"
            );
        }
        info!(
            "Edit-failure loop after successful mutation — recovering once (reset + re-read directive) instead of bailing"
        );
        self.edit_loop_recovery_used = true;
        self.consecutive_suppressions = 0;
        self.clear_failed_tool_attempts();
        self.messages.push(crate::api::types::Message::user(
            "<selfware_system_directive>\n\
             Your last edit SUCCEEDED, but your subsequent tool calls were suppressed as \
             stale duplicates — you are retrying an old version of the file. STOP editing \
             from memory: RE-READ the current file state with file_read first, then make \
             only the remaining changes against what is actually on disk. If the task is \
             already complete, explain why in plain text instead of calling tools.\n\
             </selfware_system_directive>"
                .to_string(),
        ));
        Ok(())
    }

    /// Fire configured `Stop` hooks before accepting turn or task completion.
    ///
    /// Returns `None` when all `Stop` hooks allow completion. When a `Stop`
    /// hook fails or skips completion, invalidates green verification credit,
    /// optionally appends the `<selfware_system_directive>` refusal message to
    /// `self.messages`, and returns `Some(error_message)`.
    pub(super) async fn check_stop_hooks_before_completion(
        &mut self,
        push_directive: bool,
    ) -> Option<String> {
        let stop_ctx = HookContext::stop();
        match self.fire_hooks_attributed(&stop_ctx).await {
            crate::hooks::HookAction::Continue => None,
            crate::hooks::HookAction::Error { message }
            | crate::hooks::HookAction::Skip {
                reason: message, ..
            } => {
                warn!("Stop hook blocked turn completion: {}", message);
                self.last_green_verification = None;
                if self.last_successful_verification_mutation_sequence >= self.mutation_sequence {
                    self.mutation_sequence += 1;
                }
                if push_directive {
                    let refusal = format!(
                        "<selfware_system_directive>\n\
                         Turn completion blocked because a configured Stop hook failed:\n\
                         {message}\n\n\
                         Fix the reported failure, re-run verification to confirm it passes, \
                         and only then provide your final answer.\n\
                         </selfware_system_directive>"
                    );
                    self.messages
                        .push(crate::api::types::Message::user(refusal));
                }
                Some(message)
            }
        }
    }

    async fn execute_step_internal_inner(&mut self, use_last_message: bool) -> Result<bool> {
        // Emit a structured progress event at the top of every loop iteration.
        // Step is 1-based; tool count is the registry's current size.
        // Counted here, next to the event, so `num_turns` always equals the
        // number of `step_started` events a stream-json consumer saw.
        self.loop_control.record_turn();
        self.emit_progress(super::progress::ProgressEvent::StepStarted {
            step: self.loop_control.current_step().saturating_add(1),
            model: self.config.model.clone(),
            tools_available: self.tools.definitions().len(),
        });

        let response = self.get_assistant_step_response(use_last_message).await?;
        let content = response.content;
        let reasoning_chars = response.reasoning_chars;
        // Snapshot the per-call metadata before we move out of `response` —
        // the per-turn debug capture below uses it to write the artifact.
        let chat_metadata = response.metadata.clone();

        let (tool_calls, mut parse_rejections) = self.collect_tool_calls(
            &content,
            response.reasoning_content.as_deref(),
            response.native_tool_calls.as_ref(),
        );
        // Malformed native calls dropped before the history push: reported
        // like unparseable text calls, so the model learns they did not run
        // and the protocol-stall window counts them.
        parse_rejections.extend(std::mem::take(&mut self.pending_native_rejections));
        if !tool_calls.is_empty() {
            self.readonly_no_tool_streak = 0;
        } else {
            // A tool-less reply may be a completion claim the gate is about
            // to judge: first establish whether each blocking failure was
            // already there before the task (re-run once per check on the
            // pre-task tree, cached). A pre-existing failure then does not
            // block; a new one is named as new.
            self.attribute_blocking_failures().await;
        }

        // Detect a FILES: checklist in the assistant response. Small models often
        // jump straight to editing; requiring them to name the files first
        // reduces catastrophic edits on the wrong files.
        if super::recovery::strip_think_blocks(&content)
            .lines()
            .any(Self::is_files_checklist_line)
        {
            self.files_checklist_seen = true;
        }

        // Descriptive step line, printed now that the model's action for this step
        // is known (a plain "Step N Executing..." before the call is uninformative).
        // Shows the tool(s) being run with a hint of the first arg, or that the
        // turn is a final answer / narration with no tool call.
        {
            let step_no = self.loop_control.current_step().saturating_add(1);
            let desc = if let Some((name, args, _)) = tool_calls.first() {
                let hint = serde_json::from_str::<serde_json::Value>(args)
                    .ok()
                    .and_then(|v| {
                        ["path", "command", "query", "pattern", "file"]
                            .iter()
                            .find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(String::from))
                    })
                    .map(|s| {
                        let flat = crate::output::live::escape_controls_single_line(&s);
                        flat.chars().take(56).collect::<String>()
                    });
                let extra = if tool_calls.len() > 1 {
                    format!(" (+{} more)", tool_calls.len() - 1)
                } else {
                    String::new()
                };
                match hint {
                    Some(h) => format!("→ {} {}{}", name, h, extra),
                    None => format!("→ {}{}", name, extra),
                }
            } else if super::recovery::strip_think_blocks(&content).trim().len() >= 40 {
                "→ final answer".to_string()
            } else {
                "→ thinking (no tool call)".to_string()
            };
            output::step_start(step_no, &desc);
        }

        // Convert XML-extracted CollectedToolCall back to the structured
        // ToolCall shape that goes into the artifact.  Use a deterministic
        // synthetic id when the XML branch produced none.
        let parsed_tool_calls_for_artifact: Vec<crate::api::types::ToolCall> =
            response.native_tool_calls.clone().unwrap_or_else(|| {
                tool_calls
                    .iter()
                    .enumerate()
                    .map(|(i, (name, args, id))| crate::api::types::ToolCall {
                        id: id.clone().unwrap_or_else(|| format!("xml_{}", i)),
                        call_type: "function".to_string(),
                        function: crate::api::types::ToolFunction {
                            name: name.clone(),
                            arguments: args.clone(),
                        },
                    })
                    .collect()
            });
        // Tool names in dispatch order — recorded for the AgentDecision.
        let tool_names_for_artifact: Vec<String> =
            tool_calls.iter().map(|(n, _, _)| n.clone()).collect();
        // Reserve the next sequence number now so the file naming matches
        // the order calls happened, even when nested helpers also write.
        // A replayed step (no fresh API call) refines the artifact of the
        // turn that produced these calls — the planning turn — instead of
        // reserving a slot it can never write.
        let replayed = if use_last_message && chat_metadata.is_none() {
            self.last_turn_artifact.clone()
        } else {
            None
        };
        let (artifact_step, artifact_meta) = match replayed {
            Some((step, meta)) => (step, Some(meta)),
            None => {
                self.turn_artifact_seq += 1;
                (self.turn_artifact_seq, chat_metadata.clone())
            }
        };
        let artifact_ctx = TurnArtifactCtx {
            step: artifact_step,
            meta: artifact_meta,
            parsed: parsed_tool_calls_for_artifact.clone(),
            content: content.clone(),
            reasoning: response.reasoning_content.clone(),
            tool_names: tool_names_for_artifact.clone(),
        };

        debug!("Total tool calls to execute: {}", tool_calls.len());

        // Per-turn debug capture: write `<workdir>/.selfware/turns/turn_NNNN.json`
        // immediately after parsing, so it survives a panic or an unexpected
        // short-circuit. Tool calls are recorded as `pending_dispatch` (nothing
        // has run yet); the branches below refine the decision to what
        // actually happened — executed / rejected / stopped before dispatch /
        // final answer / refused.
        let initial_decision = if parsed_tool_calls_for_artifact.is_empty() && tool_calls.is_empty()
        {
            super::turn_artifacts::AgentDecision::NoToolCall
        } else {
            super::turn_artifacts::AgentDecision::ExecutedTools {
                tools: tool_names_for_artifact.clone(),
            }
        };
        self.refine_turn_artifact(&artifact_ctx, initial_decision)
            .await;

        // An empty response is a provider hiccup / dropped stream, not a valid
        // completion — never accept it as the final answer (that would paint a
        // ✅ banner with no content). Classified HERE, before the task-specific
        // guards below (the intent-without-action handler, the completion
        // gate): an empty answer on a mutation task must take the same bounded
        // non-streaming recovery, not fall into the no-tool / NONTERM path that
        // would retry the same streamed request forever.
        //
        // Any response that delivered content OR tool calls ends the streak, so
        // `empty → tool call → empty` is two separate incidents, not two
        // consecutive empties that trip the breaker.
        let clean_final = super::recovery::strip_think_blocks(&content)
            .trim()
            .to_string();
        // A response whose only call was rejected (e.g. a malformed native
        // call with empty content) delivered a call: not an empty response.
        if clean_final.is_empty() && tool_calls.is_empty() && parse_rejections.is_empty() {
            self.consecutive_empty_responses += 1;
            // Bounded recovery. The provider closed a stream that generated
            // tokens but delivered none (observed on llm.selfware.design: 74
            // generated, zero deltas, finish_reason present — which is why
            // `is_unexplained_empty_stream` deliberately stands down here).
            // Retry once through the non-streaming path, then stop with a
            // reason: nudging an endpoint that keeps answering empty burns
            // the turn budget one empty turn at a time and never says why.
            // Reasoning-only and truly-empty responses are different faults;
            // the message and nudge name which one this was (Rule 3).
            let reasoning_chars = response
                .reasoning_content
                .as_deref()
                .map(|r| r.trim().len())
                .unwrap_or(0)
                + content.trim().len();
            if self.consecutive_empty_responses >= super::recovery::MAX_CONSECUTIVE_EMPTY_RESPONSES
            {
                bail!(
                    "{}",
                    super::recovery::empty_response_loop_message(
                        self.consecutive_empty_responses,
                        reasoning_chars,
                    )
                );
            }
            if self.config.agent.streaming && !self.force_non_streaming && reasoning_chars == 0 {
                self.force_non_streaming = true;
                info!(
                    "Empty response — retrying the next turn with streaming disabled \
                     (the streamed request produced nothing)"
                );
            }
            info!("Rejected empty response as final answer — nudging for an actual answer");
            self.messages.push(crate::api::types::Message::user(
                super::recovery::empty_response_nudge(reasoning_chars).to_string(),
            ));
            return Ok(false);
        }
        // Any response that delivered content or a tool call ends the empty
        // streak — progress happened even if the next turn is empty again.
        self.consecutive_empty_responses = 0;
        self.force_non_streaming = false;

        // Every tool call in the response was malformed (no parser accepted
        // it): the turn is neither a final answer nor a no-action turn. Answer
        // each rejected call with a refusal so the model learns it did not run
        // and re-issues it, instead of believing it executed.
        if tool_calls.is_empty() && !parse_rejections.is_empty() {
            info!(
                "{} tool call(s) could not be parsed — reporting them as rejected",
                parse_rejections.len()
            );
            self.dispatch_model_batch(&artifact_ctx, Vec::new(), &parse_rejections)
                .await?;
            self.cognitive_state.episodic_memory.what_failed(
                "tool_format",
                "Malformed tool call detected — reported as rejected tool call(s)",
            );
            self.note_mutation_no_tool_stall("malformed tool XML")?;
            return Ok(false);
        }

        // Detect malformed tool calls and inject correction before treating as completion
        if self.detect_and_correct_malformed_tools(&content, &tool_calls) {
            self.note_mutation_no_tool_stall("malformed tool XML")?;
            // The turn attempted a tool call and ran nothing: a protocol
            // failure like a parse rejection. Without this the detector
            // branch escaped every read-only bound (review C5, 0.9.1).
            if let Some(message) = self.protocol_stall.record(Some(vec![
                "malformed tool-call markup that no parser accepted".to_string(),
            ])) {
                tracing::warn!("{}", message);
                return Err(anyhow::anyhow!(message));
            }
            return Ok(false);
        }

        // Gate-satisfied completion: if the completion gate is ALREADY satisfied
        // (for a mutation task: edits made + verification passed) and the model
        // returns a substantial, non-confused tool-less answer, accept it now.
        // The completion gate is the authority on "done"; without this, a valid
        // summary answer that happens to contain an intent phrase ("let me ...",
        // "I'll ...") gets re-classified by maybe_prompt_for_action as "describing
        // intent" → ForceFallback, and since edits are done no fake-complete guard
        // trips, so the loop spins empty steps to MAX_ITERATIONS even though the
        // code compiles and tests pass (observed on multi-file tasks).
        // A reply cut off by the output-token limit (finish_reason == "length")
        // is not a finished answer. The early acceptance paths below (gate,
        // read-only, read-only force-finalize, repeated response) used to
        // return before the length check further down, so a report truncated
        // mid-sentence was accepted with exit 0 (val090 b2_163840 / b2_350000).
        let truncated_by_length = chat_metadata
            .as_ref()
            .and_then(|m| m.finish_reason.as_deref())
            == Some("length");

        // A would-be final answer to a question about THIS workspace, when no
        // file content was read at all (a directory listing is not a read):
        // ask once to read and cite before answering — the execution-path
        // twin of the planning fast path's grounding check. One nudge per
        // task; after it the answer is judged normally. Stands aside once
        // the read-only no-tool streak is at its finalize threshold or a
        // required tool is missing: those bounded paths decide from there.
        if tool_calls.is_empty()
            && !truncated_by_length
            && self.readonly_no_tool_streak < 6
            && self.missing_required_task_tools().is_empty()
            && self.content_read_count() == 0
            && self.task_is_workspace_question()
        {
            let clean = super::recovery::strip_think_blocks(&content);
            if clean.trim().len() >= 40
                && !super::verification::is_incomplete_action_response(&content)
                && !super::verification::is_confused_response(&content)
                && self.push_ungrounded_answer_nudge_once()
            {
                info!(
                    "Workspace question answered with nothing read — asking to read first (once)"
                );
                self.last_assistant_response = clean.trim().to_string();
                return Ok(false);
            }
        }

        if tool_calls.is_empty() && !truncated_by_length {
            let clean = super::recovery::strip_think_blocks(&content)
                .trim()
                .to_string();
            if clean.len() >= 40
                && !super::verification::is_confused_response(&content)
                && !super::verification::is_incomplete_action_response(&content)
            {
                let gate = self.check_completion_gate().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none() {
                    if let Some(message) = self.check_stop_hooks_before_completion(true).await {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        self.last_assistant_response = clean;
                        return Ok(false);
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!("Completion gate satisfied — accepting substantial final answer");
                    output::final_answer(&clean);
                    self.record_final_answer(&artifact_ctx, &clean).await;
                    self.last_assistant_response = clean;
                    return Ok(true);
                }
            }
        }

        // Read-only completion gate. For a non-mutating task (code review /
        // analysis / question) that returns no tool call, accept a substantial
        // final answer immediately; and if the model instead keeps narrating
        // ("let me check ...") without answering, force-finalize after a few such
        // turns rather than spinning to MAX_ITERATIONS (observed: read-only
        // reviews looped 100 steps and were mislabeled FAKE_COMPLETE). This ONLY
        // adds an acceptance/finalize path — when neither condition holds it falls
        // through to the existing flow, so normal short/empty completions and all
        // mutation tasks are unaffected (the FAKE_COMPLETE edit gate stays intact).
        if tool_calls.is_empty() && !self.current_task_requires_mutation() {
            let clean = super::recovery::strip_think_blocks(&content)
                .trim()
                .to_string();
            let looks_final = clean.len() >= 40
                && !super::verification::is_incomplete_action_response(&content)
                && !super::verification::is_confused_response(&content);
            if looks_final && !truncated_by_length {
                let gate = self.check_completion_gate().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if gate.is_none() {
                    if let Some(message) = self.check_stop_hooks_before_completion(true).await {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {message}"),
                            },
                        )
                        .await;
                        self.last_assistant_response = clean;
                        return Ok(false);
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!("Read-only task: accepting substantial final answer");
                    output::final_answer(&clean);
                    self.record_final_answer(&artifact_ctx, &clean).await;
                    self.last_assistant_response = clean;
                    return Ok(true);
                }
            }
            // Track the LATEST substantial answer, not the longest ever seen — a
            // later corrected answer must not be discarded in favor of an earlier,
            // longer, wrong one (GATE-FORCE-FINALIZE).
            // A length-cut reply is neither tracked as the best answer nor
            // force-finalized: it falls through to the bounded length retries
            // below (review C1, 0.9.1 — this path shipped truncated text, exit 0).
            if clean.len() >= 40 && !truncated_by_length {
                self.last_assistant_response = clean.clone();
                self.readonly_best_answer = clean.clone();
            }
            self.readonly_no_tool_streak += 1;
            if self.readonly_no_tool_streak >= 6
                && !truncated_by_length
                && self.readonly_best_answer.len() >= 40
            {
                // What the gate judges is what gets emitted: the banked,
                // never-truncated answer, not whatever reply was stored last.
                self.last_assistant_response = self.readonly_best_answer.clone();
                // Prefer to force-finalize only when the completion gate is
                // satisfied — otherwise we would emit a capability-disclaimer or a
                // response missing a required tool as the "final answer" (found and
                // fixed by GLM-5.2's own cycle-2 self-improvement pass; folded in).
                // A hard cap guarantees termination, but cannot turn missing
                // required evidence into a successful completion.
                let rejection = self.check_completion_gate().await;
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                if rejection.is_none() {
                    let push_directive = self.readonly_no_tool_streak < 12;
                    if let Some(hook_err) = self
                        .check_stop_hooks_before_completion(push_directive)
                        .await
                    {
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        if self.readonly_no_tool_streak >= 12 {
                            return Err(AgentError::TaskFailed {
                                message: format!(
                                    "READ_ONLY_INCOMPLETE: completion requirements remain unsatisfied after 12 no-tool responses: Stop hook failed: {hook_err}"
                                ),
                            }
                            .into());
                        }
                        self.refine_turn_artifact(
                            &artifact_ctx,
                            super::turn_artifacts::AgentDecision::Refused {
                                reason: format!("Stop hook failed: {hook_err}"),
                            },
                        )
                        .await;
                        return Ok(false);
                    }
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    info!(
                        "Read-only task: finalizing after {} no-tool turns (gate passed)",
                        self.readonly_no_tool_streak
                    );
                    let best = self.readonly_best_answer.clone();
                    output::final_answer(&best);
                    self.record_final_answer(&artifact_ctx, &best).await;
                    return Ok(true);
                }
                if self.readonly_no_tool_streak >= 12 {
                    return Err(AgentError::TaskFailed {
                        message: format!(
                            "READ_ONLY_INCOMPLETE: completion requirements remain unsatisfied after 12 no-tool responses: {}",
                            rejection.unwrap_or_default()
                        ),
                    }.into());
                }
                // Gate rejected and under the hard cap — fall through so the gate's
                // rejection nudge is injected and the model can correct.
            }
            // else: fall through to the existing completion/fallback handling.
        }

        match self.maybe_prompt_for_action(
            &content,
            tool_calls.is_empty(),
            use_last_message,
            reasoning_chars,
        ) {
            Ok(ActionPrompt::Corrected) => return Ok(false),
            Ok(ActionPrompt::NotNeeded) => {}
            Ok(ActionPrompt::ForceFallback) => {
                let (tool_name, tool_args) = self.pick_smart_fallback(&content);

                // Lifetime stall accounting for mutation tasks. The fallback below
                // "succeeds" and resets the consecutive counter every turn, so a model
                // that keeps emitting tool-less final answers on a mutation task loops
                // to MAX_ITERATIONS (observed at $4–$22/run). This counter is immune
                // to that reset — it clears only on a real mutating call — and aborts
                // early with the same FAKE_COMPLETE diagnosis, ~10× cheaper.
                self.note_mutation_zero_edit_stall("no-tool turns auto-recovered by fallback")?;

                // If the only fallback is directory_tree (nothing new to load),
                // the model is stuck and should just answer with what it has.
                if tool_name == super::FALLBACK_TOOL_NAME {
                    if self.current_task_requires_mutation()
                        && self.total_mutating_tool_calls() == 0
                    {
                        bail!(
                            "NONTERM_PROSE_NO_TOOL: mutation-required task produced repeated prose-only turns with 0 mutating tools"
                        );
                    }
                    info!("No useful fallback available — prompting model to finalize");
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         You have been unable to call tools. You already have the codebase \
                         overview and any files you previously read in context.\n\
                         Provide your answer now based on what you already know. \
                         Do not describe what you would do — just give the answer.\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                    return Ok(false);
                }

                info!("Smart fallback: {} {}", tool_name, tool_args);
                output::smart_fallback_action(&tool_name, &tool_args);
                let fallback: Vec<CollectedToolCall> = vec![(tool_name.clone(), tool_args, None)];
                self.execute_tool_batch(fallback).await?;

                // Successful fallback = progress. Reset consecutive counter
                // so it doesn't accumulate toward abort. The total counter
                // still tracks lifetime attempts for the hard ceiling.
                self.consecutive_no_action_prompts = 0;

                // If a FILES:-guard edit re-issue is pending, the accepted next
                // action is the write itself — never leave the model with only
                // the (read-only) fallback as guidance.
                let reissue_hint = if self.files_guard_reissue_pending() {
                    "\nYour edit re-issue is still pending: call `file_edit`/`file_write` now \
                     — the write IS the next accepted action."
                } else {
                    ""
                };
                self.messages.push(crate::api::types::Message::user(format!(
                    "<selfware_system_directive>\n\
                     A `{}` was executed automatically because you did not call any tool.\n\
                     Use the result above to choose your next action. Call a tool now.{}\n\
                     </selfware_system_directive>",
                    tool_name, reissue_hint
                )));
                return Ok(false);
            }
            Err(error_msg) => {
                return Err(AgentError::TaskFailed { message: error_msg }.into());
            }
        }

        if tool_calls.is_empty() {
            if super::verification::is_incomplete_action_response(&content) {
                info!("Rejected incomplete planning response before completion");
                self.last_assistant_response = content.clone();
                self.messages.push(crate::api::types::Message::user(
                    super::verification::PROGRESS_NOTE_NUDGE.to_string(),
                ));
                return Ok(false);
            }

            // Detect repeated identical responses — the model is stuck producing
            // the same completion that keeps getting rejected by the gate.
            // Truncated repeats go to the length retries, not this acceptance.
            if content == self.last_assistant_response
                && !content.is_empty()
                && !truncated_by_length
            {
                self.consecutive_no_action_prompts += 1;
                if self.consecutive_no_action_prompts >= 5 {
                    // Model is repeating itself many times. Only accept if
                    // the completion gate passes — otherwise nudge it.
                    let gate = self.check_completion_gate().await;
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    if gate.is_none() {
                        if let Some(message) = self.check_stop_hooks_before_completion(true).await {
                            if self.is_cancelled() {
                                return Err(AgentError::for_current_shutdown().into());
                            }
                            self.consecutive_no_action_prompts = 5;
                            self.refine_turn_artifact(
                                &artifact_ctx,
                                super::turn_artifacts::AgentDecision::Refused {
                                    reason: format!("Stop hook failed: {message}"),
                                },
                            )
                            .await;
                            return Ok(false);
                        }
                        if self.is_cancelled() {
                            return Err(AgentError::for_current_shutdown().into());
                        }
                        info!(
                            "Accepting repeated completion after {} identical responses (gate passed)",
                            self.consecutive_no_action_prompts
                        );
                        let clean = super::recovery::strip_think_blocks(&content)
                            .trim()
                            .to_string();
                        output::final_answer(&clean);
                        self.record_final_answer(&artifact_ctx, &clean).await;
                        self.last_assistant_response = clean;
                        return Ok(true);
                    }
                    // Gate rejected — tell the model to keep working.
                    // Do NOT reset the counter to zero; keep it at the threshold so
                    // the next identical response immediately re-checks the gate
                    // instead of looping through five more identical turns.
                    info!(
                        "Completion gate rejected after {} identical responses — nudging",
                        self.consecutive_no_action_prompts
                    );
                    self.consecutive_no_action_prompts = 5;
                    // Lifetime stall accounting: the pin at 5 returns below and
                    // never reaches the FAKE_COMPLETE_LOOP machinery — measured on
                    // TB 3.0 cli-2ph-simplex (temp 0): 10 identical 3-minute turns
                    // to the task timeout. Pinned identical completions on a
                    // zero-edit mutation task must abort early.
                    self.note_mutation_zero_edit_stall(
                        "identical completion pinned past the completion gate",
                    )?;
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         You keep repeating the same response, but the task is NOT complete. \
                         You still need to verify your work. Call a tool now.\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                    return Ok(false);
                }
            } else {
                // Different response — store it for comparison.
                self.last_assistant_response = content.clone();
            }

            // Reject confused meta-reasoning before treating as completion
            if super::verification::is_confused_response(&content) {
                info!("Rejected confused meta-reasoning response");
                self.messages.push(crate::api::types::Message::user(
                    "<selfware_system_directive>\n\
                     Your response contained framework self-reference instead of a task result. \
                     Focus on the original task.\n\
                     </selfware_system_directive>"
                        .to_string(),
                ));
                return Ok(false);
            }

            if super::verification::is_capability_disclaimer_response(&content) {
                let has_successful_tool_calls = self
                    .current_checkpoint
                    .as_ref()
                    .map(|cp| cp.tool_calls.iter().any(|tc| tc.success))
                    .unwrap_or(false);
                if has_successful_tool_calls {
                    info!("Rejected false capability disclaimer after successful tool use");
                    // Read-only task: do NOT arm phase-2 synthesis — its
                    // consumer in task_runner auto-writes any extracted code
                    // to disk (forced mutation on a "do NOT edit" task), and
                    // the directive must not promise a pass that won't run.
                    let read_only = self.current_task_is_read_only();
                    if !read_only && self.pending_synthesis.is_none() {
                        let synthesis_task = self
                            .current_checkpoint
                            .as_ref()
                            .map(|cp| cp.task_description.clone())
                            .unwrap_or_else(|| self.learning_context().to_string());
                        self.pending_synthesis = Some(synthesis_task);
                    }
                    let synthesis_note = if read_only {
                        ""
                    } else {
                        " A synthesis pass will answer from the tool results if needed."
                    };
                    self.messages.push(crate::api::types::Message::user(format!(
                        "<selfware_system_directive>\n\
                         You already executed tools successfully in this session. \
                         Use the tool results that are already in context and answer the task directly. \
                         Do NOT claim you cannot access tools, files, or the local filesystem.{}\n\
                         </selfware_system_directive>",
                        synthesis_note
                    )));
                    return Ok(false);
                }
            }

            // Detect text responses that contain code — the model should
            // use file_write/file_edit tools, not output code as text.
            // Auto-writing assistant text was removed so that the completion
            // gate runs before any state mutation and cannot be bypassed by a
            // synthetic file_write that masks unverified code.
            // Not on a read-only analysis task: its answers legitimately
            // quote code (the completion gate exempts them from the same
            // check), and the nudge fired BEFORE the gate, so a review draft
            // quoting code got "use file_write" instead of the gate's
            // refusal naming what is still unread. The gate below decides.
            if self.current_task_requires_mutation() && contains_unwritten_code(&content) {
                info!("Rejected text response containing code — nudging to use tools");
                self.note_mutation_no_tool_stall("code-like text without extractable path")?;
                let target = self
                    .last_read_file
                    .as_deref()
                    .unwrap_or("PATH_YOU_ALREADY_READ");
                let target_whole = self
                    .last_read_file
                    .as_deref()
                    .is_some_and(|p| self.compressor.is_file_whole_in_context(p, &self.messages));
                let target_json = serde_json::to_string(target)
                    .unwrap_or_else(|_| "\"PATH_YOU_ALREADY_READ\"".into());
                let directive = if self.config.agent.native_function_calling {
                    if target_whole {
                        format!(
                            "<selfware_system_directive>\n\
                             You wrote code in your text response instead of using tools. \
                             DO NOT output code as text. Use file_edit on the existing target file you already read. \
                             Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                             Invoke `file_edit` with `{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}` \
                             (or `file_write` with `{{\"path\": {target_json}, \"content\": \"FULL UPDATED FILE CONTENT\"}}` since the full file is in context) via native function calling.\n\
                             </selfware_system_directive>"
                        )
                    } else {
                        format!(
                            "<selfware_system_directive>\n\
                             You wrote code in your text response instead of using tools. \
                             DO NOT output code as text, and do NOT overwrite the whole file with `file_write` unless you have read all of its lines in full. \
                             Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                             Invoke `file_edit` with `{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT FROM LINES IN CONTEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}` via native function calling \
                             (if the target lines were not in your earlier ranged/chunked read, call `file_read` with `line_range` on those lines first).\n\
                             </selfware_system_directive>"
                        )
                    }
                } else if target_whole {
                    format!(
                        "<selfware_system_directive>\n\
                         You wrote code in your text response instead of using tools. \
                         DO NOT output code as text. Use file_edit on the existing target file you already read. \
                         Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                         <tool>\n<name>file_edit</name>\n\
                         <arguments>{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}</arguments>\n\
                         </tool>\n\
                         </selfware_system_directive>"
                    )
                } else {
                    format!(
                        "<selfware_system_directive>\n\
                         You wrote code in your text response instead of using tools. \
                         DO NOT output code as text, and do NOT overwrite the whole file with `file_write` unless you have read all of its lines in full. \
                         Do NOT create src/lib.rs unless the repository already is a Rust crate.\n\n\
                         <tool>\n<name>file_edit</name>\n\
                         <arguments>{{\"path\": {target_json}, \"old_str\": \"EXACT ORIGINAL TEXT FROM LINES IN CONTEXT\", \"new_str\": \"REPLACEMENT TEXT\"}}</arguments>\n\
                         </tool>\n\
                         </selfware_system_directive>"
                    )
                };
                self.messages
                    .push(crate::api::types::Message::user(directive));
                return Ok(false);
            }

            // Check completion gate before accepting task as done
            let gate_verdict = self.check_completion_gate().await;
            if self.is_cancelled() {
                return Err(AgentError::for_current_shutdown().into());
            }
            if let Some(gate_msg) = gate_verdict {
                info!("Completion gate rejected: {}", gate_msg);
                // Visible one-line marker: the rejection is pushed as a user
                // message and the info! log is suppressed in run mode, so
                // without this a benchmark log cannot show the gate fired.
                output::gate_blocked(&gate_msg);
                // The same unchanged failure, not attributable to the task's
                // change, may refuse only a bounded number of times; then the
                // run ends as VERIFICATION_FAILED instead of MAX_ITERATIONS.
                self.note_unattributed_failure_block()?;
                // Early hard-stop for the fake-complete loop: on a mutation-required
                // task with zero mutating calls, the model alternating {final answer →
                // gate rejection → read-only tool} resets every consecutive counter and
                // previously burned all 100 iterations (observed: $4–$22 per run before
                // MAX_ITERATIONS). This lifetime counter is immune to those resets.
                self.note_mutation_zero_edit_stall("completion gate rejected the final answer")?;
                // Churn breaker: the edit is done but verification hasn't passed and
                // the model keeps answering instead of running the test
                // (StaleVerification). After a couple of these, run the verification
                // ourselves so the run converges instead of wasting turns/tokens.
                let is_stale_verification = tool_calls.is_empty()
                    && self.mutating_tool_call_count() > 0
                    && (gate_msg.contains("StaleVerification")
                        || gate_msg.contains("verification has not passed")
                        || gate_msg.contains("FailingTestsAccepted"));
                if is_stale_verification {
                    self.consecutive_stale_verification += 1;
                    // verify-after-every-edit cadence: profiles opting in get
                    // the rescue after ONE unverified edit — the build runs
                    // and errors come back immediately (measured as the
                    // gemini-3.8-flash winning cadence on vero).
                    let stale_threshold = if self.config.agent.verify_after_edit.unwrap_or(false) {
                        1
                    } else {
                        2
                    };
                    if self.consecutive_stale_verification >= stale_threshold {
                        if let Some((tool_name, tool_args, display_cmd)) =
                            self.stale_verification_rescue_call()
                        {
                            info!(
                                "Auto-running `{}` to break StaleVerification churn",
                                display_cmd
                            );
                            self.consecutive_stale_verification = 0;
                            self.tools.activate(&tool_name);
                            let batch: Vec<CollectedToolCall> = vec![(tool_name, tool_args, None)];
                            self.execute_tool_batch(batch).await?;
                            // The rescue command may not exist on this host
                            // (val090 ts_notsc: no node/npm, `npm test` exit 127
                            // re-run ~20 times until the 1500 s kill). A verifier
                            // that cannot run verifies nothing: record it as
                            // not-run (no credit, the D9 waiver) and let the run
                            // finish honestly instead of looping.
                            let rescue_output = self
                                .messages
                                .last()
                                .map(|m| m.content.text_all())
                                .unwrap_or_default();
                            // Same class: the interpreter could not start the
                            // runner (`python -m pytest` without pytest).
                            if rescue_command_could_not_run(&rescue_output)
                                || super::runner_invocation::detect(&display_cmd, &rescue_output)
                                    .is_some()
                            {
                                info!(
                                    "Rescue `{}` could not run on this host — verification not run",
                                    display_cmd
                                );
                                self.last_not_run_verification_mutation_sequence =
                                    self.mutation_sequence;
                                self.messages.push(crate::api::types::Message::user(format!(
                                    "<selfware_system_directive>\n\
                                     `{display_cmd}` could not run in this environment (the tool is \
                                     not installed or not configured), so nothing was verified and no \
                                     verification credit was recorded. Do not install tools to satisfy \
                                     it. Give your final answer now and state that verification could \
                                     not be run.\n\
                                     </selfware_system_directive>"
                                )));
                                return Ok(false);
                            }
                            self.messages.push(crate::api::types::Message::user(format!(
                                "<selfware_system_directive>\n\
                                 `{display_cmd}` was run automatically. If it passed, give your final \
                                 answer now; if it reported errors, fix them and re-verify.\n\
                                 </selfware_system_directive>"
                            )));
                            return Ok(false);
                        }
                        // No rescuable verification command was detected (non-Rust
                        // task containers: no cargo project, no recognizable test
                        // runner): the gate keeps refusing but the model cannot
                        // guess HOW to verify, so it narrates and gets refused
                        // again — TB4 production-planning spun 253 refused turns
                        // in exactly this deadlock. Name the path out explicitly.
                        info!(
                            "StaleVerification churn with no rescuable verification command — directing the model to run verification itself"
                        );
                        self.consecutive_stale_verification = 0;
                        self.messages.push(crate::api::types::Message::user(
                            "<selfware_system_directive>\n\
                             The completion gate requires a PASSING verification after your last edit, \
                             but no default verification command could be detected in this environment. \
                             Run the project's verification YOURSELF now with shell_exec: find the \
                             test/check command from the task description, README, Makefile, or tests/ \
                             directory (e.g. `cd /app && python -m pytest -x` or `make test`). If it \
                             passes, give your final answer; if it fails, fix the errors and re-run it. \
                             Do NOT answer in prose again without running it — that turn will be refused.\n\
                             </selfware_system_directive>"
                                .to_string(),
                        ));
                        return Ok(false);
                    }
                } else {
                    self.consecutive_stale_verification = 0;
                }
                // Refine the previously-written turn artifact: this turn ended
                // with a gate refusal, not a plain "no tool call".
                self.refine_turn_artifact(
                    &artifact_ctx,
                    super::turn_artifacts::AgentDecision::Refused {
                        reason: gate_msg.clone(),
                    },
                )
                .await;
                self.messages
                    .push(crate::api::types::Message::user(gate_msg));
                return Ok(false);
            }

            // NOTE: the empty-response classification now lives at the top of
            // this function (before the no-action handler and the completion
            // gate), so coding tasks recover the same way. `consecutive_empty_responses`
            // is bumped/reset there on every turn; nothing below this point
            // runs for a response that was empty and tool-less.

            // A response cut off by the token limit (finish_reason == "length") is
            // incomplete — don't accept the truncated text as the final answer; ask
            // the model to finish.
            // Ask for the COMPLETE answer again, more concisely: a "continue"
            // reply is only the tail and would then be accepted as the whole
            // answer. Bounded: after the retries the answer is accepted with an
            // explicit truncation note (Rule 3), never silently and never in a
            // loop.
            let mut content = content;
            let mut truncated_inside_reasoning = false;
            if truncated_by_length {
                if self.length_truncation_retries < MAX_LENGTH_TRUNCATION_RETRIES {
                    self.length_truncation_retries += 1;
                    info!("Rejected length-truncated response as final answer — asking for a complete, shorter answer");
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         Your previous response was cut off by the output length limit before \
                         it finished. Reply again with your COMPLETE final answer, more \
                         concisely so it fits: keep every section, shorten the prose.\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                    return Ok(false);
                }
                tracing::warn!("Final answer still length-truncated after retries — accepting with a truncation note");
                if super::recovery::leading_reasoning_unclosed(&content) {
                    // Cut off inside an unclosed reasoning block: the visible
                    // text may be the model's reasoning, not an answer. Say so
                    // FIRST (review finding, 0.9.1); the text itself is kept
                    // because Qwen3.5 writes real answers after an unclosed
                    // `<think>`.
                    truncated_inside_reasoning = true;
                } else {
                    content.push_str(
                        "\n\n[NOTE: this answer was cut off at the model's output length limit and \
                         may be incomplete.]",
                    );
                }
            }

            // Fire Stop hooks before completing; a failing Stop hook (e.g.
            // `test_on_stop_rust` running `cargo test`) blocks completion.
            if let Some(message) = self.check_stop_hooks_before_completion(true).await {
                if self.is_cancelled() {
                    return Err(AgentError::for_current_shutdown().into());
                }
                self.refine_turn_artifact(
                    &artifact_ctx,
                    super::turn_artifacts::AgentDecision::Refused {
                        reason: format!("Stop hook failed: {message}"),
                    },
                )
                .await;
                return Ok(false);
            }
            if self.is_cancelled() {
                return Err(AgentError::for_current_shutdown().into());
            }

            // Strip think blocks from the final answer — the content accumulator
            // includes raw <think>...</think> tags from models like Qwen3.5 that
            // emit inline thinking. Without stripping, "Final answer:" shows the
            // think block content instead of the actual response.
            let mut clean_content = super::recovery::strip_think_blocks(&content)
                .trim()
                .to_string();
            if truncated_inside_reasoning {
                clean_content = format!(
                    "[NOTE: the model's output was cut off at its length limit before its \
                     reasoning block closed — the text below may be reasoning, not a finished \
                     answer.]\n\n{clean_content}"
                );
            }
            output::final_answer(&clean_content);
            // Refine the artifact decision: this turn ended in a final answer.
            self.record_final_answer(&artifact_ctx, &clean_content)
                .await;
            self.last_assistant_response = clean_content;
            return Ok(true);
        }

        let context_target =
            (!self.current_task_context.is_empty()).then_some(self.current_task_context.as_str());
        let literal_target = self
            .current_checkpoint
            .as_ref()
            .map(|cp| cp.task_description.as_str())
            .or(context_target)
            .and_then(super::verification::exact_response_target);

        if let Some(target) = literal_target {
            info!("Rejected tool calls for exact-response task");
            self.record_stopped_before_dispatch(
                &artifact_ctx,
                "exact-response task: tool calls are not executed",
            )
            .await;
            self.messages.push(crate::api::types::Message::user(format!(
                "<selfware_system_directive>\n\
                 Do NOT use any tools for this task.\n\
                 Reply with exactly this text and nothing else:\n\
                 {}\n\
                 </selfware_system_directive>",
                target
            )));
            return Ok(false);
        }

        // Plan mode: show proposed tool calls without executing
        if self.plan_mode {
            let mut plan_summary =
                String::from("Plan mode — proposed tool calls (not executed):\n");
            for (i, (name, args_str, _)) in tool_calls.iter().enumerate() {
                let args_preview: String = args_str.chars().take(200).collect();
                plan_summary.push_str(&format!(
                    "\n{}. {} — {}{}\n",
                    i + 1,
                    name,
                    args_preview,
                    if args_str.len() > 200 { "..." } else { "" }
                ));
            }
            output::final_answer(&plan_summary);
            self.record_stopped_before_dispatch(
                &artifact_ctx,
                "plan mode: tool calls proposed, not executed",
            )
            .await;
            self.messages.push(crate::api::types::Message::user(
                "The above tool calls were proposed but NOT executed (plan mode is active). \
                 Review the plan and confirm, or adjust.",
            ));
            self.last_assistant_response = plan_summary;
            return Ok(false);
        }

        // Detect repetition loops before executing
        if let Some(loop_msg) = self.detect_repetition(&tool_calls) {
            self.record_stopped_before_dispatch(
                &artifact_ctx,
                "repetition guard: repeated tool calls were not executed",
            )
            .await;
            if self.current_task_requires_mutation()
                && self.mutating_tool_call_count() > 0
                && is_observational_shell_batch(&tool_calls)
            {
                self.post_edit_observational_shell_count += 1;
                if self.post_edit_observational_shell_count > 2 {
                    bail!(
                        "VERIFICATION_LOOP_AFTER_EDIT: repeated observational shell commands after a successful mutation; stopping so the captured patch can be evaluated"
                    );
                }
                info!(
                    "Post-edit observational shell loop detected ({}); injecting correction",
                    self.post_edit_observational_shell_count
                );
            } else {
                info!("Repetition loop detected, injecting correction");
            }
            self.messages
                .push(crate::api::types::Message::user(loop_msg));
            return Ok(false);
        }

        self.reset_no_action_prompt_state();

        // Track whether this step contains any write/modify tools
        let has_write_tool = tool_calls.iter().any(|(name, args_str, _)| {
            super::tool_dispatch::tool_call_counts_as_state_change(name, args_str)
        });
        self.update_read_only_step_tracking(&tool_calls, has_write_tool);
        // The turn that reads these results runs under this batch's workload
        // quota (reads only → mechanical; anything else → edit). Ignore
        // unregistered tool names when registered calls are present so a
        // hallucinated read helper alongside a valid read does not misclassify
        // the next turn as Edit.
        let any_registered = tool_calls
            .iter()
            .any(|(name, _, _)| self.tools.get(name).is_some() || name == "tool_search");
        self.pending_turn_workload = Some(super::turn_workload::workload_after_tool_batch(
            tool_calls
                .iter()
                .filter(|(name, _, _)| {
                    !any_registered || self.tools.get(name).is_some() || name == "tool_search"
                })
                .map(|(name, args, _)| (name.as_str(), args.as_str())),
        ));

        // The FILES: checklist guard exists to stop blind FILE EDITS. A shell
        // command can mutate plenty (mkdir, npm/pip installs, git ops, builds)
        // without writing file content — classifying those as "writes" made
        // the guard silently discard legitimate setup commands and burn turns
        // re-issuing them. Track file-write intent separately for the guard.
        let has_file_write_intent = tool_calls
            .iter()
            .any(|(name, args_str, _)| tool_call_is_file_write_intent(name, args_str));

        // A write to a file the agent has ALREADY READ is not a blind edit — the
        // read already established which file changes, so the FILES: checklist
        // ceremony is redundant. Treat such a write as satisfying the checklist.
        // Without this, the guard silently discarded a capable model's first
        // (correct) edit; the model then believed it had already edited and
        // stalled to FAKE_COMPLETE with 0 files changed (the "doable task" bug).
        if has_file_write_intent
            && !self.files_checklist_seen
            && self.writes_target_only_read_files(&tool_calls)
        {
            info!(
                "Allowing edit to already-read file(s) — FILES: checklist satisfied by prior read"
            );
            self.files_checklist_seen = true;
        }

        // Greenfield creation bypass: a batch whose writes are ALL new files
        // (nothing on disk at those paths) cannot contradict or overwrite an
        // existing file — the only thing the FILES: checklist guard protects
        // against. Discarding a greenfield first write throws away the model's
        // (possibly minutes-long) reasoning for zero progress, and the
        // follow-up no-action nudge then pointed at read-only tools.
        if has_file_write_intent
            && !self.files_checklist_seen
            && self.writes_target_only_new_files(&tool_calls)
        {
            info!(
                "Allowing first write to new file(s) — nothing on disk to contradict; FILES: checklist satisfied by creation"
            );
            self.files_checklist_seen = true;
        }

        // P2.1: require a FILES: checklist before the first mutating edit.
        // Force-mutation recovery bypasses this once: after the progress guard
        // has explicitly demanded an immediate edit, do not block the edit for
        // lacking a FILES: line.
        if self.check_files_guard(has_file_write_intent) {
            info!("Blocked premature edit: no FILES: checklist yet");
            // Correct the turn artifact: the whole batch was discarded before
            // dispatch, so nothing may be recorded as executed (ART-EXEC-MISLABEL).
            let rejected_tools = artifact_ctx
                .tool_names
                .iter()
                .map(|name| super::turn_artifacts::RejectedTool {
                    name: name.clone(),
                    reason: "discarded: no FILES: checklist before the first edit".to_string(),
                })
                .collect();
            self.refine_turn_artifact(
                &artifact_ctx,
                super::turn_artifacts::AgentDecision::RejectedTools { rejected_tools },
            )
            .await;
            // The directive MUST name exactly what will be accepted next: a
            // FILES: line and the re-issued write TOGETHER in the same
            // response. Telling the model to declare FILES: without saying the
            // write rides along sends it into a prose-only turn, where the
            // no-action nudge then contradicted this message with a
            // read-only-only tool list. The marker lets the recovery layer
            // recognize the pending re-issue without new Agent state.
            self.messages.push(crate::api::types::Message::user(format!(
                "Your edit was NOT applied and has been discarded — no FILES: checklist was \
                 provided yet. In your NEXT response do BOTH of these TOGETHER, in the SAME \
                 response: (1) output a line `FILES: <path>` naming the file(s) you will \
                 change, and (2) RE-ISSUE the exact same `file_edit`/`file_write` tool call \
                 (the previous one did not run). A write accompanied by its FILES: line IS \
                 accepted and executed — no read-only tool call is needed first. Do not \
                 claim the edit is done until a tool result confirms it.\n\
                 {FILES_GUARD_DISCARD_MARKER}"
            )));
            return Ok(false);
        }

        // The diagnostic artifact above is written BEFORE these tools run, so
        // its evidence necessarily omits this turn's changes. Record a second,
        // clearly-labelled snapshot afterwards -- and on the error path too,
        // since a batch that failed part-way still moved the tree.
        let batch_result = self
            .dispatch_model_batch(&artifact_ctx, tool_calls, &parse_rejections)
            .await;
        self.write_post_execution_evidence().await;
        batch_result?;
        self.apply_phi_turn_mediation(&content);

        // Check if the response contains code alongside tool calls.
        // Models often output file_read tool calls AND code text in the same
        // response. The tool calls get executed, but the code gets ignored.
        // If we detect code in the residual text, auto-write it.
        //
        // Deferred until AFTER `dispatch_model_batch` has pushed all `role="tool"`
        // result messages for the assistant's `tool_calls`: inserting a user
        // message between `assistant(tool_calls)` and `role="tool"` causes
        // `sanitize_api_messages` to strip `tool_calls` and drop all tool results.
        //
        // SAFETY GATE: when verification is required before completion, defer
        // the auto-write until the completion gate has passed. Writing
        // unverified code to disk before the gate runs means edits can persist
        // even when the task should be rejected. If the gate has not yet
        // passed, we nudge the model to use file_write/file_edit explicitly
        // instead, so the normal tool path (with verification) applies.
        // Never on a read-only task: quoted code in a review's narration is
        // not a file to write (same rule as the code-in-text nudge above).
        if self.current_task_requires_mutation() && contains_unwritten_code(&content) {
            if let Some((path, code)) = extract_code_and_path(&content).await {
                let gate_ok = if self.config.agent.require_verification_before_completion {
                    let gate = self.check_completion_gate().await;
                    if self.is_cancelled() {
                        return Err(AgentError::for_current_shutdown().into());
                    }
                    gate.is_none()
                } else {
                    true
                };
                if gate_ok {
                    info!(
                        "Response contains tool calls AND code text — auto-writing {} lines to {}",
                        code.lines().count(),
                        path
                    );
                    match self.execute_fence_auto_write_batch(&path, &code).await? {
                        Ok(()) => {
                            self.write_post_execution_evidence().await;
                            self.consecutive_read_only_steps = 0;
                            self.seen_read_targets.clear();
                            self.has_written_any_file = true;
                            self.terminal_guard_hits = 0;
                            self.messages.push(crate::api::types::Message::user(
                                "<selfware_system_directive>\n\
                                 Code from your response was automatically written to a file. \
                                 Now verify with cargo check or cargo test.\n\
                                 </selfware_system_directive>"
                                    .to_string(),
                            ));
                        }
                        Err(reason) => {
                            if !self.is_cancelled() {
                                warn!(
                                    "Auto-write from mixed response did not write file: {reason}"
                                );
                                self.messages.push(crate::api::types::Message::user(format!(
                                    "<selfware_system_directive>\n\
                                     Auto-writing the code from your response FAILED: {reason}. \
                                     Nothing was written to disk. Apply the change yourself with \
                                     file_edit (or file_read any missing line range first; use \
                                     file_write only for new files or files already read in full), \
                                     then verify with cargo check or cargo test.\n\
                                     </selfware_system_directive>"
                                )));
                            }
                        }
                    }
                } else {
                    info!(
                        "Response contains code text for {} but completion gate not yet passed — deferring auto-write, nudging to use tools",
                        path
                    );
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         Your response contains code that should be written to a file. \\\n\
                         Use the file_write or file_edit tool to write it, then verify with \\\n\
                         cargo check or cargo test. Do NOT output code as plain text.\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                }
            }
        }

        // After tool batch execution, check if all tool calls were suppressed.
        // When the model keeps emitting identical tool calls that are all
        // suppressed (retry suppressed / no-op), it is stuck in tool-calling
        // mode and cannot produce a final text response on its own.
        self.handle_edit_failure_loop()?;
        if self.consecutive_suppressions >= 10 {
            // After many suppressed calls, nudge the model to try a different approach.
            // Do NOT abort or force completion — the task may still need work.
            // Also clear the failed-tool cache so the agent gets fresh chances.
            info!(
                "Injecting strategy-change directive after {} consecutive suppressions — clearing failed-tool cache",
                self.consecutive_suppressions
            );
            self.consecutive_suppressions = 0; // reset so it can try again
            self.clear_failed_tool_attempts(); // give the agent a clean slate
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your last several tool calls were suppressed (duplicate or no-op). \
                 This does NOT mean the task is complete. Try a DIFFERENT approach:\n\
                 - Read a different file\n\
                 - Use a different tool\n\
                 - Break the problem into smaller steps\n\
                 - If you genuinely believe the task is done, explain why in plain text.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        } else if self.consecutive_suppressions >= 5 {
            info!(
                "Injecting nudge after {} consecutive suppressions",
                self.consecutive_suppressions
            );
            self.messages.push(crate::api::types::Message::user(
                "<selfware_system_directive>\n\
                 Your recent tool calls were suppressed because they were duplicates or no-ops. \
                 Try a different tool or different arguments. The task is NOT necessarily complete.\n\
                 </selfware_system_directive>"
                    .to_string(),
            ));
        }

        // TERMINAL PROGRESS GUARD: After N read-only steps, force synthesis.
        // Only a task that actually REQUIRES mutation may hit the
        // force-synthesis / scaffold machinery. A read-only task
        // (review/analysis/report — reading IS the work) never mutates by
        // design, and neither does a plain status/question query — both must
        // be spared (4-model read-only study: every agent was killed fighting
        // exactly this gate on a "do NOT edit" task; review finding: the
        // read-only check was false for status queries, so destructive
        // synthesis fired on them).
        if !self.current_task_requires_mutation() {
            return Ok(false);
        }
        // Use a relaxed threshold when the agent has already written source files —
        // verification loops (cargo check → cargo test → read output) are expected
        // after writing code and should not be punished.
        let has_any_file_write = self.has_written_any_file
            || self
                .messages
                .iter()
                .filter(|m| m.role == "assistant")
                .filter_map(|m| m.tool_calls.as_ref())
                .flatten()
                .any(|tc| super::tool_dispatch::tool_call_writes_file(&tc.function.name))
            || self.current_checkpoint.as_ref().is_some_and(|cp| {
                cp.tool_calls.iter().any(|tc| {
                    tc.success && super::tool_dispatch::tool_call_writes_file(&tc.tool_name)
                })
            });

        let terminal_threshold = if has_any_file_write { 20 } else { 8 };
        let warning_threshold = if has_any_file_write { 15 } else { 4 };

        if self.consecutive_read_only_steps >= terminal_threshold {
            self.terminal_guard_hits += 1;

            // After two terminal-guard hits without ever writing, give up.
            if self.terminal_guard_hits >= 2 && !has_any_file_write {
                info!(
                    "READ_LOOP_NO_EDIT: {} read-only steps, {} terminal-guard hits, 0 writes — aborting",
                    self.consecutive_read_only_steps, self.terminal_guard_hits
                );
                bail!(
                    "READ_LOOP_NO_EDIT: {} consecutive read-only steps without making an edit. \
                     The model was nudged twice but never modified a file.",
                    self.consecutive_read_only_steps
                );
            }

            if !has_any_file_write && self.pending_synthesis.is_some() {
                // Second time hitting terminal guard without any writes.
                // Check if src/lib.rs already has substantial content (template project).
                // If so, do NOT overwrite with scaffold — nudge targeted edits instead.
                // Relative to the agent's workspace root, not the process cwd.
                let anchored_lib = self.tools.workspace_root().anchor_str("src/lib.rs");
                let lib_path = std::path::PathBuf::from(&anchored_lib);
                let (lib_exists, lib_read_ok, meaningful_lines, _is_empty_placeholder) =
                    inspect_greenfield_lib_rs(&lib_path).await;

                if (lib_exists && !lib_read_ok)
                    || meaningful_lines > 0
                    || (lib_exists
                        && !self.is_existing_file_overwrite_allowed("src/lib.rs", &anchored_lib))
                {
                    // Existing src/lib.rs (substantial code, unreadable, or not whole in
                    // model context): never forge `created_files` or overwrite (`E3-1`).
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but src/lib.rs already exists (meaningful_lines={}, read_ok={}) and is not overwrite-authorized — nudging read/targeted edit instead of scaffold",
                        self.consecutive_read_only_steps, meaningful_lines, lib_read_ok
                    );
                    self.consecutive_read_only_steps = 0;
                    let directive = if meaningful_lines > 0 {
                        "<selfware_system_directive>\n\
                         src/lib.rs already has substantial code. Do NOT rewrite it from scratch.\n\
                         Make TARGETED edits to fix the specific bugs:\n\
                         1. Use file_edit to change only the buggy lines\n\
                         2. Keep all existing function signatures and module structure intact\n\
                         3. After editing, run cargo test to verify\n\
                         If you have not read src/lib.rs yet in this session, include a \
                         `FILES: src/lib.rs` line in the SAME response as your first edit — \
                         a bare write to an unread existing file is discarded.\n\
                         </selfware_system_directive>"
                    } else {
                        "<selfware_system_directive>\n\
                         src/lib.rs already exists on disk and its full contents are not in your context. \
                         Refusing automatic scaffold overwrite.\n\
                         1. Read src/lib.rs in full with file_read first\n\
                         2. Edit or replace src/lib.rs with your implementation\n\
                         3. Run cargo test to verify\n\
                         </selfware_system_directive>"
                    };
                    self.messages
                        .push(crate::api::types::Message::user(directive.to_string()));
                    return Ok(false);
                }

                // Before assuming this is a greenfield project that needs a Rust
                // scaffold dropped at src/lib.rs, check whether the workdir is in
                // fact an existing codebase — possibly in a different language.
                // Writing a Rust stub into a Go / JS / Python repo overwrites or
                // pollutes real code and produces nonsense `git diff` output that
                // looks like progress but isn't.
                let real_codebase_evidence = count_source_files_in_workdir(5).await;
                if real_codebase_evidence > 0 {
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but workdir has {} existing source file(s) outside src/lib.rs — refusing to inject Rust scaffold; nudging targeted edit",
                        self.consecutive_read_only_steps, real_codebase_evidence
                    );
                    self.consecutive_read_only_steps = 0;
                    // If we know the last file the model read, inject a concrete
                    // file_edit template instead of a generic nudge.
                    let nudge = if let Some(ref path) = self.last_read_file {
                        format!(
                            "<selfware_system_directive>\n\
                             You are working in an existing codebase that already has source files. \
                             Do NOT create a new src/lib.rs scaffold.\n\
                             You just read `{path}`. Based on your investigation, make a TARGETED edit to that file.\n\
                             Use the file_edit tool with this exact format:\n\n\
                             <tool>\n\
                             <name>file_edit</name>\n\
                             <arguments>{{\"path\": \"{path}\", \"old_str\": \"...the exact original lines...\", \"new_str\": \"...the replacement lines...\"}}</arguments>\n\
                             </tool>\n\n\
                             Then run the project's actual test command to verify.\n\
                             </selfware_system_directive>"
                        )
                    } else {
                        "<selfware_system_directive>\n\
                         You are working in an existing codebase that already has source files. \
                         Do NOT create a new src/lib.rs scaffold. Instead:\n\
                         1. Re-read the failing test or issue description to identify which \
                            existing function(s) need to change.\n\
                         2. Use file_edit on those specific lines — do NOT use file_write to \
                            replace whole files unless you have read them in full.\n\
                         3. Run the project's actual test command (cargo test / go test / \
                            pytest / npm test, depending on the project) to verify.\n\
                         </selfware_system_directive>"
                            .to_string()
                    };
                    self.messages.push(crate::api::types::Message::user(nudge));
                    return Ok(false);
                }

                // Greenfield project — src/lib.rs is minimal/empty AND the workdir
                // has no other source files. Write the Rust scaffold (the existing
                // SAB-style scratch-project behaviour).
                //
                // Language-blind scaffold guard (review finding): "no source
                // files" is not "no language". A fresh directory may declare
                // its home language by manifest alone (pyproject.toml,
                // package.json, go.mod, ...) before any source exists there,
                // or by the task itself ("create hello.py") with no manifest at
                // all; injecting a Rust stub into such a request pollutes it
                // with a foreign-language file and sends the agent down
                // `cargo test` for a deliverable it cannot test that way. Only
                // scaffold on POSITIVE Rust evidence: Cargo.toml in the
                // workdir, or (manifest-free dir) the task naming a .rs target.
                let task = self.current_task_prompt();
                if !rust_scaffold_allowed(&task).await {
                    info!(
                        "ESCALATED progress guard: {} read-only steps, but no positive Rust evidence (no Cargo.toml, matching manifest, or .rs/cargo in the task) — skipping the Rust scaffold; nudging targeted work",
                        self.consecutive_read_only_steps
                    );
                    self.consecutive_read_only_steps = 0;
                    self.messages.push(crate::api::types::Message::user(
                        "<selfware_system_directive>\n\
                         This project does not look like Rust (no Cargo.toml and nothing in the \
                         task names a Rust target). Do NOT create src/lib.rs.\n\
                         Implement the solution in the language the task requests and verify with \
                         the project's own test command (pytest / npm test / go test / ...).\n\
                         </selfware_system_directive>"
                            .to_string(),
                    ));
                    return Ok(false);
                }

                info!(
                    "ESCALATED progress guard: {} read-only steps, no writes ever — injecting scaffold",
                    self.consecutive_read_only_steps
                );

                let scaffold = format!(
                    "// AUTO-SCAFFOLD: fill in the implementation\n\
                     // Task: {}\n\n\
                     // TODO: implement the functions described in the task\n\
                     // Then run cargo test to verify\n",
                    task.lines().next().unwrap_or("implement")
                );
                let scaffold_res = self.execute_auto_write_batch("src/lib.rs", &scaffold).await;
                match scaffold_res {
                    Ok(Ok(())) => {
                        self.consecutive_read_only_steps = 0;
                        self.seen_read_targets.clear();
                        self.has_written_any_file = true;
                        self.terminal_guard_hits = 0;
                        self.messages.push(crate::api::types::Message::user(
                            "<selfware_system_directive>\n\
                             A scaffold file was written to src/lib.rs. Now implement the full solution:\n\
                             1. Use file_write to replace src/lib.rs with your complete implementation\n\
                             2. Include unit tests in a #[cfg(test)] mod tests block\n\
                             3. Run cargo test to verify\n\
                             </selfware_system_directive>"
                                .to_string(),
                        ));
                    }
                    Ok(Err(reason)) => {
                        if !self.is_cancelled() {
                            self.consecutive_read_only_steps = 0;
                            warn!("Scaffold write did not succeed: {}", reason);
                            self.messages.push(crate::api::types::Message::user(format!(
                                "<selfware_system_directive>\n\
                                     Writing the scaffold to src/lib.rs FAILED: {reason}. \
                                     Nothing was written to disk. Create src/lib.rs yourself with \
                                     file_write containing your complete implementation (including \
                                     a #[cfg(test)] mod tests block), then run cargo test to verify.\n\
                                     </selfware_system_directive>"
                            )));
                        }
                    }
                    Err(e) => {
                        if self.is_cancelled() || super::is_cancellation_or_hard_budget_error(&e) {
                            return Err(e);
                        }
                        self.consecutive_read_only_steps = 0;
                        // Honest status (AGENTS.md rule 3): the scaffold was NOT
                        // written — do not claim it was or credit a file write.
                        warn!("Scaffold write failed: {}", e);
                        self.messages.push(crate::api::types::Message::user(format!(
                            "<selfware_system_directive>\n\
                                 Writing the scaffold to src/lib.rs FAILED: {e}. \
                                 Nothing was written to disk. Create src/lib.rs yourself with \
                                 file_write containing your complete implementation (including \
                                 a #[cfg(test)] mod tests block), then run cargo test to verify.\n\
                                 </selfware_system_directive>"
                        )));
                    }
                }
                return Ok(false);
            }

            // A verified, unchanged tree has nothing to synthesize: forced
            // synthesis auto-writes extracted code over the verified
            // deliverable. The finish-stall directive/refusal owns that
            // endgame (see `finish_stall`).
            if self.finish_stall_tree_green() {
                info!(
                    "TERMINAL progress guard: {} read-only steps on a verified tree — no forced synthesis (finish stall handles it)",
                    self.consecutive_read_only_steps
                );
                self.consecutive_read_only_steps = 0;
                return Ok(false);
            }
            info!(
                "TERMINAL progress guard: {} read-only steps — forcing synthesis+write",
                self.consecutive_read_only_steps
            );
            // Force immediate synthesis for the CURRENT task (not the first
            // user message, which after compaction is a boundary note).
            let task = self.current_task_prompt();
            self.pending_synthesis = Some(task);
            self.consecutive_read_only_steps = 0;
            // The synthesis will fire at the top of the next step in task_runner
            return Ok(false);
        } else if self.consecutive_read_only_steps >= warning_threshold {
            info!(
                "Progress guard warning: {} read-only steps (threshold: {})",
                self.consecutive_read_only_steps, terminal_threshold
            );
            self.messages.push(crate::api::types::Message::user(policy_envelope(
                PolicyKind::ForceMutation,
                true,
                "read-only streak approaching forced synthesis",
                &format!(
                    "<selfware_system_directive>\n\
                     You have spent {} consecutive steps reading without writing. \
                     You have {} steps before forced synthesis. Write code NOW:\n\n\
                     Use file_edit or file_write on an existing file you already read. \
                     Do NOT create src/lib.rs unless this repository already has Cargo.toml.\n\n\
                     <tool>\n<name>file_edit</name>\n\
                     <arguments>{{\"path\": \"PATH_YOU_ALREADY_READ\", \"old_str\": \"EXACT OLD TEXT\", \"new_str\": \"EXACT NEW TEXT\"}}</arguments>\n\
                     </tool>\n\
                     </selfware_system_directive>",
                    self.consecutive_read_only_steps,
                    terminal_threshold - self.consecutive_read_only_steps
                ),
            )));
        }

        Ok(false)
    }
}

// get_assistant_step_response moved to assistant_response.rs
// collect_tool_calls, message_has_tool_calls moved to tool_collect.rs
// plan moved to plan_step.rs

/// Try to extract a target file path and code content from a model's text response.
/// Public so task_runner can use it for synthesis code extraction.
/// Returns Some((path, code)) if both can be identified.
pub(super) async fn extract_code_and_path(content: &str) -> Option<(String, String)> {
    let stripped = super::recovery::strip_think_blocks(content);

    // Extract path from mentions like "src/lib.rs", "src/main.rs", etc.
    static PATH_REGEX: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let path_re = PATH_REGEX.get_or_init(|| {
        regex::Regex::new(
            r#"(?:content for |file |in )?[`"]?((?:src|tests|examples)/[\w/]+\.rs)[`"]?"#,
        )
        .expect("Invalid path regex")
    });
    let explicit_path = path_re.captures(&stripped).map(|c| c[1].to_string());
    let path = if let Some(path) = explicit_path {
        path
    } else if tokio::fs::try_exists(crate::tools::workspace_root::anchor_path(
        std::path::Path::new("Cargo.toml"),
    ))
    .await
    .unwrap_or(false)
    {
        // Rust-only fallback for SAB-style scratch projects.
        if stripped.contains("fn main(") {
            "src/main.rs".to_string()
        } else {
            "src/lib.rs".to_string()
        }
    } else {
        return None;
    };

    // Extract code: prefer fenced code blocks, fall back to raw code
    let code = if stripped.contains("```") {
        // Extract content between first pair of ```
        let mut in_block = false;
        let mut code_lines = Vec::new();
        for line in stripped.lines() {
            if line.starts_with("```") {
                if in_block {
                    break; // end of first block
                }
                in_block = true;
                continue;
            }
            if in_block {
                code_lines.push(line);
            }
        }
        if code_lines.len() >= 5 {
            Some(code_lines.join("\n"))
        } else {
            None
        }
    } else {
        // Extract raw code lines (Rust-like patterns)
        let code_start_patterns = [
            "use ", "pub ", "fn ", "struct ", "enum ", "impl ", "mod ", "trait ", "async ", "#[",
            "//!", "///",
        ];
        let mut code_lines = Vec::new();
        let mut collecting = false;
        for line in stripped.lines() {
            let trimmed = line.trim();
            if !collecting {
                if code_start_patterns.iter().any(|p| trimmed.starts_with(p)) {
                    collecting = true;
                    code_lines.push(line);
                }
            } else {
                // Stop collecting when we hit a blank line followed by non-code
                if trimmed.is_empty() {
                    code_lines.push(line);
                } else if trimmed.starts_with("This ")
                    || trimmed.starts_with("The ")
                    || trimmed.starts_with("Note:")
                    || trimmed.starts_with("To run")
                {
                    break; // Hit explanatory text after code
                } else {
                    code_lines.push(line);
                }
            }
        }
        if code_lines.len() >= 5 {
            Some(code_lines.join("\n"))
        } else {
            None
        }
    };

    code.map(|c| (path, c))
}

/// Detect when the model outputs code in text instead of using tools.
/// Returns true if the response contains substantial code that should have been
/// written to a file via file_write or file_edit.
/// Public so task_runner can use it for synthesis code detection.
pub(super) fn contains_unwritten_code(content: &str) -> bool {
    let stripped = super::recovery::strip_think_blocks(content);

    // Strategy 1: Check markdown fenced code blocks
    let code_block_count = stripped.matches("```").count() / 2;
    if code_block_count > 0 {
        let mut in_code_block = false;
        let mut code_lines = 0;
        for line in stripped.lines() {
            if line.starts_with("```") {
                in_code_block = !in_code_block;
                continue;
            }
            if in_code_block && !line.trim().is_empty() {
                code_lines += 1;
            }
        }
        if code_lines >= 10 {
            tracing::debug!(
                "Detected {} code lines in {} fenced code blocks",
                code_lines,
                code_block_count
            );
            return true;
        }
    }

    // Strategy 2: Detect raw unfenced code in the response.
    // Count lines that look like code (Rust-centric patterns).
    let code_indicators = [
        "pub fn ",
        "fn ",
        "pub struct ",
        "struct ",
        "impl ",
        "pub enum ",
        "enum ",
        "use ",
        "mod ",
        "#[",
        "let ",
        "pub mod ",
        "async fn ",
        "pub async fn ",
        "-> Result",
        "-> Option",
        "pub trait ",
        "trait ",
        "pub(crate)",
        "pub(super)",
    ];
    let mut raw_code_lines = 0;
    for line in stripped.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if code_indicators.iter().any(|ind| trimmed.starts_with(ind))
            || trimmed.ends_with('{')
            || trimmed == "}"
            || trimmed.ends_with(';')
        {
            raw_code_lines += 1;
        }
    }

    // Low threshold: 5+ code lines is substantial enough to auto-write
    if raw_code_lines >= 5 {
        tracing::debug!("Detected {} raw code lines in response", raw_code_lines);
        return true;
    }

    false
}

fn is_observational_shell_batch(tool_calls: &[CollectedToolCall]) -> bool {
    !tool_calls.is_empty()
        && tool_calls.iter().all(|(name, args_str, _)| {
            if name != "shell_exec" {
                return false;
            }
            let command = serde_json::from_str::<serde_json::Value>(args_str)
                .ok()
                .and_then(|v| {
                    v.get("command")
                        .and_then(|c| c.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            super::tool_dispatch::shell_command_is_observational(&command)
        })
}

/// True when a tool call is a file-WRITE intent for the FILES: checklist
/// guard — i.e. it can change the CONTENT of a file the way `file_edit` /
/// `file_write` would. Non-shell tools keep the existing state-change
/// classification (file_edit/file_write/patch_apply all count; read-only
/// tools don't). `shell_exec` is classified by command: only commands that
/// write file content (redirects, tee, in-place sed/perl, cp/mv/rsync,
/// patch/git apply, cargo fmt/fix) count. Mutating-but-not-file-writing
/// commands — mkdir, touch, rm, chmod, npm/pip installs, git add/commit,
/// builds — deliberately do NOT: the guard's job is to stop blind edits,
/// and dropping an `npm install` batch for lacking a FILES: line just burns
/// turns while the model re-issues the identical command.
/// Every path a file-write-intent call writes, via the shared extractor
/// (`written_paths_for_tool_call`). Empty for shell writes, whose targets are
/// not reliably parseable.
fn write_targets(name: &str, args_str: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(args_str)
        .map(|v| {
            super::tool_dispatch::written_paths_for_tool_call(name, &v)
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn tool_call_is_file_write_intent(name: &str, args_str: &str) -> bool {
    if name != "shell_exec" {
        return matches!(
            name,
            "file_edit" | "file_write" | "file_fim_edit" | "file_multi_edit" | "patch_apply"
        );
    }
    let command = serde_json::from_str::<serde_json::Value>(args_str)
        .ok()
        .and_then(|v| {
            v.get("command")
                .and_then(|c| c.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default();
    shell_command_is_file_write_intent(&command)
}

/// Classify a shell command by whether it writes file CONTENT. Defaults to
/// false (unlike `shell_command_is_observational`'s mutating markers, which
/// cover filesystem mutations like mkdir/rm that don't author file content).
fn shell_command_is_file_write_intent(command: &str) -> bool {
    let normalized = command.trim().to_lowercase();
    if normalized.is_empty() {
        return false;
    }

    // A redirect writes a file even without surrounding spaces (echo x>y).
    if super::tool_dispatch::has_file_redirect(&normalized) {
        return true;
    }

    let content_write_markers = [
        "| tee",
        " tee ",
        "sed -i",
        "sed --in-place",
        "perl -pi",
        "cp ",
        "mv ",
        "rsync ",
        "patch ",
        "git apply",
        "cargo fmt",
        "cargo fix",
    ];
    content_write_markers
        .iter()
        .any(|marker| super::tool_dispatch::contains_shell_command_marker(&normalized, marker))
}

#[cfg(test)]
#[path = "../../tests/unit/agent/execution/execution_test.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/agent/execution/turn_artifact_decision_test.rs"]
mod turn_artifact_decision_tests;

/// Length-truncated final answers sent back for a complete, shorter rewrite
/// before one is accepted with an explicit truncation note.
const MAX_LENGTH_TRUNCATION_RETRIES: u32 = 2;

/// Whether an auto-run verification command's tool result shows the command
/// could not run at all: the shell's "command not found" (127) or "found but
/// not executable" (126) exit — the same pair the verification ledger treats
/// as "no check ran" — or a spawn failure for a missing (`os error 2`) or
/// non-executable (`os error 13`) program. A command that ran and failed (any
/// other exit) is a real verification failure, not this.
pub(super) fn rescue_command_could_not_run(tool_result: &str) -> bool {
    use super::tool_dispatch::shell_exit_ran_nothing;
    // The same exit-status rule as the verification ledger: the JSON result
    // when it parses, else the `exit_code` / `exit code N` the text embeds.
    let code =
        Agent::shell_exit_code(tool_result.trim()).or_else(|| embedded_exit_code(tool_result));
    if code.is_some_and(shell_exit_ran_nothing) {
        return true;
    }
    let text = tool_result.to_ascii_lowercase();
    text.contains("command not found")
        || (text.contains("no such file or directory") && text.contains("os error 2"))
        || (text.contains("permission denied") && text.contains("os error 13"))
}

/// Probe `lib_path` for greenfield Rust scaffold injection.
/// Returns `(lib_exists, lib_read_ok, meaningful_lines, is_empty_placeholder)`:
/// - `symlink_metadata` counts symlinks and broken symlinks as `lib_exists = true`;
/// - if `lib_exists` is `true` and `read_to_string_capped_async` fails (symlink,
///   `nlink != 1`, >10 MiB, `EACCES`, etc.), fails closed with
///   `lib_read_ok = false` and `is_empty_placeholder = false` so the caller never
///   forges `note_session_created_file("src/lib.rs")` or overwrites `src/lib.rs`.
pub(crate) async fn inspect_greenfield_lib_rs(
    lib_path: &std::path::Path,
) -> (bool, bool, usize, bool) {
    let lib_exists = tokio::fs::symlink_metadata(lib_path).await.is_ok();
    if !lib_exists {
        return (false, true, 0, true);
    }
    let Ok(existing_content) = crate::tools::file::read_to_string_capped_async(
        lib_path,
        crate::tools::file::MAX_SOURCE_READ_SIZE,
    )
    .await
    else {
        return (true, false, 0, false);
    };
    let meaningful_lines = existing_content
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with("//") && !t.starts_with("/*")
        })
        .count();
    let is_empty_placeholder =
        meaningful_lines == 0 && existing_content.trim().lines().count() <= 1;
    (true, true, meaningful_lines, is_empty_placeholder)
}

/// The first exit status embedded in tool-result text that is not bare JSON
/// (`"exit_code": N` inside a wrapper, or `exit code N` in prose).
fn embedded_exit_code(text: &str) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    ["\"exit_code\":", "exit code "].iter().find_map(|marker| {
        let at = lower.find(marker)? + marker.len();
        let digits: String = lower[at..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        digits.parse().ok()
    })
}
