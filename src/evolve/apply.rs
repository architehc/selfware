//! Applying evolve actions by driving the agent (`selfware run`) as a subprocess.
//!
//! A node-action like `merge_duplicate` describes *what* to change; applying it
//! means actually editing the code. Rather than reimplement editing, this spawns
//! `selfware run "<task>" --yolo` (the same agent, headless + auto-approve),
//! streams its output into a run registry, and reports status — so the UI can
//! kick off a consolidation and watch it land.
//!
//! Safety: the caller must ensure a clean working tree first (checked at the
//! endpoint), so the resulting diff is exactly the agent's work and reviewable.
//!
//! Isolation: each run is staged in a shadow git worktree created at the live
//! checkout's HEAD (`crate::evolution::ast_tools::create_shadow_worktree`), and
//! the agent subprocess runs with that worktree as its cwd — writes never touch
//! the live checkout. Runs are serialized through [`APPLY_LOCK`], held from
//! staging until the agent process exits.
//!
//! Verification: when a run exits successfully, its staged diff is verified
//! (`verify_staged_diff`) — base tree vs. the shadow's workdir, computed via
//! the shadow's index (no commit is made, so the run branch stays untouched
//! for the later merge step). The diff must be non-empty and stay inside
//! `src/` + `docs/`, otherwise the run is `Rejected` with a typed reason
//! and the shadow is kept for inspection. Verified runs become `Staged` and
//! carry a [`StagedDiff`] (digest + stats + capped preview) for the commit
//! step to bind against.
//!
//! Compile gate: a verified diff is NOT enough — before a run becomes
//! `Staged`, `cargo check` must pass inside the shadow worktree (bounded to
//! 10 minutes, killed on timeout, environment sanitized). This makes the
//! build requirement authoritative instead of a prompt-level request the
//! agent can ignore. Tests are deliberately NOT run here: apply is an
//! interactive loop and a full test suite is too slow per iteration;
//! compilation is the authoritative minimum, and deeper verification happens
//! at commit review and in CI. A shadow that fails to compile is
//! `Rejected("compile_failed: …")` with a capped stderr excerpt.
//!
//! Commit: [`commit_staged`] is the one-use merge endpoint's core. The caller
//! must present the run id plus the exact [`StagedDiff::digest`]; the live
//! checkout's HEAD must still equal the run's `base_revision`. The merge
//! itself commits the shadow's staged state (the same index
//! `verify_staged_diff` wrote, re-staged to capture the full workdir) and
//! fast-forwards the live branch to it — the worktrees share one object store
//! and `parent(new) == base == live HEAD`, so this is exactly
//! `git merge --ff-only` plus a safe checkout that refuses to clobber local
//! edits. A merged run is consumed (removed, shadow cleaned), so a second
//! commit with the same token is an `unknown_run` 404.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock};

use anyhow::Result;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, MutexGuard};

use crate::evolution::ast_tools::{cleanup_worktree, create_shadow_worktree_named};

/// Serializes apply runs: two concurrent applies must never race the same
/// checkout. The guard is taken at staging time and held (inside the spawned
/// exit-watcher task) until the agent process exits.
pub static APPLY_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyStatus {
    Running,
    /// Agent exited 0 and the staged diff passed verification; awaiting the
    /// deliberate commit step.
    Staged,
    /// Agent exited 0 but the staged diff failed verification (out of scope,
    /// empty, or failed the compile gate); the payload names the typed reason.
    Rejected(String),
    /// Merged into the live checkout by the commit step.
    Succeeded,
    Failed,
}

impl ApplyStatus {
    /// Canonical lowercase lifecycle label matching the Lean `PA12` formal table.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Staged => "staged",
            Self::Rejected(_) => "rejected",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }

    /// Whether this status is terminal (`Rejected`, `Succeeded`, `Failed`).
    /// `Running` and `Staged` (awaiting one-use merge) are non-terminal.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Rejected(_) | Self::Succeeded | Self::Failed)
    }
}

/// Summary of the diff an apply run staged in its shadow worktree (base..run).
/// Populated when the run is verified; `None` while the run is in flight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StagedDiff {
    pub digest: String,
    pub files_changed: usize,
    pub insertions: usize,
    pub deletions: usize,
    pub preview: String,
    #[serde(default)]
    pub tree_oid: Option<String>,
}

/// One agent-driven apply run.
#[derive(Debug, Clone, Serialize)]
pub struct ApplyRun {
    pub id: String,
    pub prompt: String,
    pub status: ApplyStatus,
    pub output: String,
    pub exit_code: Option<i32>,
    /// Shadow worktree the agent runs in (isolated from the live checkout).
    pub shadow_path: Option<PathBuf>,
    /// Live checkout HEAD oid the shadow was created at (revision-lock base).
    pub base_revision: Option<String>,
    /// Verified staged diff, computed on run completion.
    pub diff: Option<StagedDiff>,
}

/// Shared registry of in-flight / finished apply runs.
pub type ApplyRegistry = Arc<Mutex<HashMap<String, ApplyRun>>>;

/// Maximum number of apply runs retained in memory per [`ApplyRegistry`].
/// Oldest terminal (`Succeeded`, `Failed`, `Rejected`) entries are evicted on insert.
pub const MAX_RETAINED_APPLY_RUNS: usize = 128;

/// Maximum number of concurrently running (`ApplyStatus::Running`) apply runs per registry.
pub const MAX_ACTIVE_RUNNING_APPLY_RUNS: usize = 1;

/// Maximum number of non-terminal (`Running` + `Staged`) apply runs per registry.
pub const MAX_ACTIVE_APPLY_RUNS: usize = 16;

#[derive(Debug, Clone, Default)]
struct ApplyRunMeta {
    seq: u64,
    worktree_cleanup_error: Option<String>,
}

const MAX_APPLY_META_ENTRIES: usize = 4096;
static NEXT_APPLY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static APPLY_RUN_META: LazyLock<std::sync::Mutex<HashMap<(usize, String), ApplyRunMeta>>> =
    LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

fn registry_meta_key(registry: &ApplyRegistry) -> usize {
    Arc::as_ptr(registry) as usize
}

fn record_run_inserted(registry: &ApplyRegistry, run_id: &str) {
    let seq = NEXT_APPLY_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let key = (registry_meta_key(registry), run_id.to_string());
    let mut map = APPLY_RUN_META.lock().unwrap_or_else(|e| e.into_inner());
    if map.len() >= MAX_APPLY_META_ENTRIES {
        if let Some(oldest_key) = map
            .iter()
            .min_by_key(|(_, m)| m.seq)
            .map(|(k, _)| k.clone())
        {
            map.remove(&oldest_key);
        }
    }
    map.insert(
        key,
        ApplyRunMeta {
            seq,
            worktree_cleanup_error: None,
        },
    );
}

fn set_worktree_cleanup_error(registry: &ApplyRegistry, run_id: &str, err: Option<String>) {
    let key = (registry_meta_key(registry), run_id.to_string());
    let mut map = APPLY_RUN_META.lock().unwrap_or_else(|e| e.into_inner());
    match err {
        Some(message) => {
            let entry = map.entry(key).or_insert_with(|| ApplyRunMeta {
                seq: NEXT_APPLY_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                worktree_cleanup_error: None,
            });
            entry.worktree_cleanup_error = Some(message);
        }
        None => {
            if let Some(entry) = map.get_mut(&key) {
                entry.worktree_cleanup_error = None;
            }
        }
    }
}

fn remove_run_meta(registry: &ApplyRegistry, run_id: &str) {
    let key = (registry_meta_key(registry), run_id.to_string());
    APPLY_RUN_META
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&key);
}

fn run_insertion_seq(reg_key: usize, run_id: &str) -> u64 {
    APPLY_RUN_META
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(reg_key, run_id.to_string()))
        .map(|m| m.seq)
        .unwrap_or(0)
}

/// Return any recorded worktree cleanup failure for `run_id` in `registry`.
pub fn worktree_cleanup_error(registry: &ApplyRegistry, run_id: &str) -> Option<String> {
    let key = (registry_meta_key(registry), run_id.to_string());
    APPLY_RUN_META
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .and_then(|m| m.worktree_cleanup_error.clone())
}

pub fn new_registry() -> ApplyRegistry {
    Arc::new(Mutex::new(HashMap::new()))
}

/// The maximum output kept per run (bytes), so a chatty agent can't grow memory
/// unbounded; older output is dropped from the front.
const MAX_OUTPUT: usize = 200_000;

/// Cap run output at MAX_OUTPUT bytes without panicking — `String::drain`
/// panics on non-char-boundary cuts and LLM output is full of multi-byte
/// chars (em-dashes, box-drawing, CJK).
fn cap_run_output(output: &mut String) {
    if output.len() > MAX_OUTPUT {
        let cut = output.floor_char_boundary(output.len() - MAX_OUTPUT);
        output.drain(..cut);
    }
}

/// Cap on the diff preview kept per run (bytes), so the status endpoint stays
/// cheap even for large staged diffs.
const MAX_PREVIEW: usize = 8 * 1024;

/// Cap on retained shadow worktrees: when a new apply starts and finds more
/// than this many old shadows under `.worktrees/`, the oldest are pruned.
/// Staged and Rejected runs keep their shadows (for merge / inspection) until
/// they are removed from the registry or fall off this cap.
const MAX_KEPT_SHADOWS: usize = 3;

/// Why a staged diff was rejected (typed reasons per the isolation spec §3).
/// `Display` renders the exact reason string stored in
/// `ApplyStatus::Rejected`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectReason {
    /// The diff touched a path outside `src/` + `docs/`; carries the first
    /// offending path.
    OutOfScope(String),
    /// The agent produced no changes.
    Empty,
    /// The staged diff failed the compile gate (`cargo check` in the shadow);
    /// carries a capped excerpt of cargo's stderr.
    CompileFailed(String),
    /// The killswitch is active, rejecting autonomous mutation.
    Killswitch(String),
}

impl std::fmt::Display for RejectReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RejectReason::OutOfScope(path) => write!(f, "diff_out_of_scope: {path}"),
            RejectReason::Empty => write!(f, "empty_diff"),
            RejectReason::CompileFailed(stderr) => write!(f, "compile_failed: {stderr}"),
            RejectReason::Killswitch(reason) => write!(f, "killswitch_active: {reason}"),
        }
    }
}

/// Verify the diff a run staged in its shadow worktree: base tree vs. the
/// shadow's workdir. The workdir is first staged into the shadow's index
/// (`git add -A` equivalent, no commit — the run branch stays untouched for
/// the merge step) because libgit2 produces no patch content or line stats for
/// untracked files in a raw tree→workdir diff; tree→index covers new files,
/// modifications, and deletions.
///
/// Workspace grounding artifacts (internal state) that must not be staged into
/// the apply diff or committed to the target branch.
pub fn is_scaffold_artifact(path: &str) -> bool {
    let normalized = path.replace('\\', "/");
    normalized == ".selfware/phi/activity" || normalized.starts_with(".selfware/phi/activity/")
}

/// Stage all working directory changes into the index, pruning any workspace
/// grounding scaffolding artifacts (.selfware/phi/activity/*).
/// If a scaffolding path was already tracked in `base_tree`, its exact base tree entry is
/// restored in the index rather than staging a modification or deletion.
pub fn stage_workdir_without_scaffolding(
    repo: &git2::Repository,
    base_tree: Option<&git2::Tree>,
) -> std::result::Result<git2::Index, git2::Error> {
    let mut index = repo.index()?;
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None)?;
    index.update_all(["*"].iter(), None)?;

    let mut base_index = git2::Index::new()?;
    if let Some(base) = base_tree {
        base_index.read_tree(base)?;
    }

    let mut to_remove = Vec::new();
    let mut to_restore = Vec::new();
    for entry in index.iter() {
        let p = String::from_utf8_lossy(&entry.path).into_owned();
        if is_scaffold_artifact(&p) {
            if let Some(base_entry) = base_index.get_path(Path::new(&p), 0) {
                to_restore.push(base_entry);
            } else {
                to_remove.push(p);
            }
        }
    }
    for p in to_remove {
        let _ = index.remove_path(Path::new(&p));
    }
    for base_entry in to_restore {
        index.add(&base_entry)?;
    }

    // If a base-tracked scaffold file was deleted in the workdir, restore it from base
    for base_entry in base_index.iter() {
        let p = String::from_utf8_lossy(&base_entry.path);
        if is_scaffold_artifact(&p) {
            index.add(&base_entry)?;
        }
    }

    index.write()?;
    Ok(index)
}

/// Verify the diff staged in a shadow worktree against its base revision.
///
/// Uses `git2::Repository::diff_tree_to_index` over an index populated by
/// `index.add_all("*")` (with workspace scaffolding stripped), capturing added, modified,
/// untracked, and deleted files uniformly (respecting .gitignore and info/exclude).
///
/// Returns `Ok(Ok(StagedDiff))` when the diff is non-empty and fully inside
/// `src/` + `docs/`; `Ok(Err(RejectReason))` for a typed rejection; `Err` for
/// infra failures (git2), which the caller reports as a Failed run.
pub fn verify_staged_diff(
    shadow_path: &Path,
    base_revision: &str,
) -> std::result::Result<std::result::Result<StagedDiff, RejectReason>, git2::Error> {
    if let Err(err) = crate::safety::killswitch::check_killswitch(Some(shadow_path)) {
        return Ok(Err(RejectReason::Killswitch(err.to_string())));
    }

    let repo = git2::Repository::open(shadow_path)?;

    // Shadows never contain .selfware/ (gitignored, untracked, added to shadow's info/exclude).
    // The real repository root containing .selfware/KILLSWITCH is at repo.commondir().parent()!
    if let Some(parent) = repo.commondir().parent() {
        if let Err(err) = crate::safety::killswitch::check_killswitch(Some(parent)) {
            return Ok(Err(RejectReason::Killswitch(err.to_string())));
        }
    }
    let base = repo
        .find_commit(git2::Oid::from_str(base_revision)?)?
        .tree()?;

    let mut index = stage_workdir_without_scaffolding(&repo, Some(&base))?;
    let tree_id = index.write_tree()?;
    let diff = repo.diff_tree_to_index(Some(&base), Some(&index), None)?;

    if diff.deltas().len() == 0 {
        return Ok(Err(RejectReason::Empty));
    }

    // Scope rule: every changed path must stay inside src/ or docs/ — and must
    // NOT be a protected path. src/ contains src/safety/ and src/evolution/,
    // which the evolution protection list forbids an autonomous writer from
    // touching; apply must honor the same boundary.
    for delta in diff.deltas() {
        let mut candidate_paths = Vec::new();
        if let Some(old_path) = delta.old_file().path() {
            candidate_paths.push((
                old_path.to_string_lossy().into_owned(),
                delta.old_file().mode(),
            ));
        }
        if let Some(new_path) = delta.new_file().path() {
            let new_str = new_path.to_string_lossy().into_owned();
            if !candidate_paths.iter().any(|(p, _)| p == &new_str) {
                candidate_paths.push((new_str, delta.new_file().mode()));
            }
        }
        if candidate_paths.is_empty() {
            return Ok(Err(RejectReason::OutOfScope(String::new())));
        }
        for (path, mode) in candidate_paths {
            if is_scaffold_artifact(&path) {
                return Ok(Err(RejectReason::OutOfScope(path)));
            }
            if mode == git2::FileMode::Link || delta.new_file().mode() == git2::FileMode::Link {
                return Ok(Err(RejectReason::OutOfScope(format!("{path} (symlink)"))));
            }
            if !(path.starts_with("src/") || path.starts_with("docs/")) {
                return Ok(Err(RejectReason::OutOfScope(path)));
            }
            if crate::evolution::is_protected(Path::new(&path)) {
                return Ok(Err(RejectReason::OutOfScope(format!(
                    "{path} (protected path)"
                ))));
            }
        }
    }

    let stats = diff.stats()?;
    let mut patch = Vec::new();
    diff.print(git2::DiffFormat::Patch, |_delta, _hunk, line| {
        // Include the origin marker so distinct patches can't share a digest —
        // content() alone strips the leading +/-/_space.
        patch.push(line.origin() as u8);
        patch.extend_from_slice(line.content());
        true
    })?;

    let digest = format!("{:x}", Sha256::digest(&patch));
    let preview = String::from_utf8_lossy(&patch)
        .chars()
        .take(MAX_PREVIEW)
        .collect();

    Ok(Ok(StagedDiff {
        digest,
        files_changed: stats.files_changed(),
        insertions: stats.insertions(),
        deletions: stats.deletions(),
        preview,
        tree_oid: Some(tree_id.to_string()),
    }))
}

/// Compile-gate timeout: 10 minutes, then the cargo process is killed
/// (`kill_on_drop` + dropping the future on timeout).
const CARGO_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// Wall-clock ceiling on one staged apply run (spawn → exit). The child is an
/// agentic `selfware run`, so this is deliberately generous; it exists so a hung
/// child can never hold [`APPLY_LOCK`] forever and block every later apply
/// request. The compile gate's own timeout only starts once the child exits, so
/// it cannot bound the run itself.
const STAGED_RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1800);

/// How long to keep draining a run's output pipes after the child exited or was
/// killed, before abandoning the drain. A descendant that inherited a pipe can
/// hold it open indefinitely, and the drain must not outlive the bound above.
const PIPE_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// Cap on the cargo stderr excerpt stored in a `compile_failed` rejection, so
/// the status endpoint stays cheap even for verbose compiler output.
const MAX_COMPILE_STDERR: usize = 2 * 1024;

/// Verdict of the compile gate.
enum CompileGate {
    /// `cargo check` exited 0 in the shadow worktree.
    Passed,
    /// Non-zero exit; carries the typed rejection with a capped stderr excerpt.
    Failed(RejectReason),
    /// The gate itself could not render a verdict (cargo spawn/wait failure or
    /// timeout) — an infrastructure problem, not a compile verdict; carries a
    /// note for the run output. The run becomes `Failed`, never `Staged`
    /// (honest status, AGENTS.md §3).
    Unavailable(String),
}

/// Authoritative compile gate: run `cargo check` inside the shadow worktree
/// with a sanitized environment, bounded to [`CARGO_CHECK_TIMEOUT`].
///
/// Tests are deliberately NOT run: apply is an interactive loop and a full
/// test suite is too slow per iteration; compilation is the authoritative
/// minimum before a diff may be staged for review/merge.
///
/// `CARGO_TARGET_DIR` points at the live checkout's `target/` so the check is
/// incremental (warm cache) and no `target/` directory is created inside the
/// shadow — build artifacts there would change the staged digest the commit
/// step re-verifies.
async fn cargo_check_shadow(shadow_path: &Path, project_root: &Path) -> CompileGate {
    let mut cmd = Command::new(crate::tools::cargo::cargo_program());
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
    cmd.arg("check")
        .current_dir(shadow_path)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("CARGO_TARGET_DIR", project_root.join("target"));
    // Own process group + guard: the shutdown/timeout returns below (and a
    // dropped future) kill cargo AND its rustc children; `kill_on_drop`
    // alone left rustc holding target/ locks.
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            return CompileGate::Unavailable(format!("compile gate failed to spawn cargo: {e}"));
        }
    };
    let mut pg_guard = crate::tools::process_guard::ProcessGroupGuard::new(child.id());
    let wait_fut = tokio::time::timeout(
        CARGO_CHECK_TIMEOUT,
        crate::tools::process_guard::wait_with_output_without_reaping(&mut child),
    );
    tokio::pin!(wait_fut);
    let wait_res = loop {
        if crate::is_shutdown_requested() {
            return CompileGate::Unavailable(
                "compile gate aborted: shutdown requested".to_string(),
            );
        }
        tokio::select! {
            res = &mut wait_fut => break res,
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
        }
    };
    if matches!(wait_res, Ok(Ok(_))) {
        pg_guard.disarm();
    }
    match wait_res {
        Ok(Ok(output)) if output.status.success() => CompileGate::Passed,
        Ok(Ok(output)) => {
            let raw_stderr = String::from_utf8_lossy(&output.stderr);
            let redacted = crate::safety::redact::redact_secrets(&raw_stderr);
            let stderr: String = redacted.chars().take(MAX_COMPILE_STDERR).collect();
            CompileGate::Failed(RejectReason::CompileFailed(stderr))
        }
        Ok(Err(e)) => CompileGate::Unavailable(format!("compile gate cargo wait failed: {e}")),
        Err(_) => CompileGate::Unavailable(format!(
            "compile gate timed out after {}s (cargo killed)",
            CARGO_CHECK_TIMEOUT.as_secs()
        )),
    }
}

/// Post-exit verification outcome for a run whose agent exited 0.
#[derive(Debug)]
pub enum RunVerification {
    /// Diff verified and the shadow compiles; ready for the commit step.
    Staged(StagedDiff),
    /// Typed rejection (scope, empty diff, or compile failure).
    Rejected(String),
    /// Infrastructure failure (git2, cargo spawn/wait/timeout); the run becomes
    /// `Failed` and this note is appended to its output.
    Failed(String),
}

/// Combine staged-diff verification and the compile gate into [`RunVerification`].
fn resolve_run_verification<F>(
    diff_result: std::result::Result<std::result::Result<StagedDiff, RejectReason>, git2::Error>,
    compile_gate: F,
) -> RunVerification
where
    F: FnOnce() -> CompileGate,
{
    match diff_result {
        Ok(Ok(diff)) => match compile_gate() {
            CompileGate::Passed => RunVerification::Staged(diff),
            CompileGate::Failed(reason) => RunVerification::Rejected(reason.to_string()),
            CompileGate::Unavailable(note) => RunVerification::Failed(note),
        },
        Ok(Err(reason)) => RunVerification::Rejected(reason.to_string()),
        Err(e) => RunVerification::Failed(format!("diff verification failed: {e}")),
    }
}

/// Apply the post-exit verification outcome to an [`ApplyRun`].
///
/// Only an in-flight `ApplyStatus::Running` run transitions on process exit;
/// staged and terminal states (`Rejected`, `Succeeded`, `Failed`) are absorbing.
pub fn apply_exit_verification(
    run: &mut ApplyRun,
    exit_code: Option<i32>,
    verification: Option<RunVerification>,
) -> ApplyStatus {
    if run.status != ApplyStatus::Running {
        return run.status.clone();
    }
    run.exit_code = exit_code;
    match verification {
        Some(RunVerification::Staged(diff)) => {
            run.status = ApplyStatus::Staged;
            run.diff = Some(diff);
        }
        Some(RunVerification::Rejected(reason)) => {
            run.status = ApplyStatus::Rejected(reason);
        }
        Some(RunVerification::Failed(note)) => {
            run.status = ApplyStatus::Failed;
            run.output.push_str(&format!("\n{note}\n"));
            cap_run_output(&mut run.output);
        }
        None => {
            run.status = ApplyStatus::Failed;
        }
    }
    run.status.clone()
}

/// The full post-exit verification pipeline: staged-diff verification, then
/// the compile gate. Separated from the exit watcher so tests can drive it
/// directly (spawning the agent subprocess is not test-viable).
pub async fn finalize_run(
    shadow_path: &Path,
    base_revision: &str,
    project_root: &Path,
) -> RunVerification {
    if let Err(err) = crate::safety::killswitch::check_killswitch(Some(project_root)) {
        return RunVerification::Rejected(format!("Killswitch active: {err}"));
    }
    match verify_staged_diff(shadow_path, base_revision) {
        Ok(Ok(diff)) => {
            let gate = cargo_check_shadow(shadow_path, project_root).await;
            resolve_run_verification(Ok(Ok(diff)), || gate)
        }
        other => resolve_run_verification(other, || CompileGate::Passed),
    }
}

/// Prune old shadow worktrees down to [`MAX_KEPT_SHADOWS`] (oldest first, by
/// mtime), skipping `protected` paths (shadows of runs still in the registry).
/// Best-effort: individual cleanup failures are ignored so staging never fails
/// over housekeeping.
fn prune_old_shadows(project_root: &Path, protected: &[PathBuf]) {
    let worktrees_dir = project_root.join(".worktrees");
    let Ok(entries) = std::fs::read_dir(&worktrees_dir) else {
        return;
    };
    let mut shadows: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !protected.contains(p)
                // Only prune OUR namespace — the mutation-testing daemon's
                // `evolution-*` worktrees are protected by WorktreeGuard
                // invisible to us and must never be reaped.
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("evolve-apply-"))
        })
        .filter_map(|p| {
            p.metadata()
                .and_then(|m| m.modified())
                .ok()
                .map(|mtime| (mtime, p))
        })
        .collect();
    if shadows.len() <= MAX_KEPT_SHADOWS {
        return;
    }
    shadows.sort_by_key(|(mtime, _)| *mtime);
    let excess = shadows.len() - MAX_KEPT_SHADOWS;
    for (_, path) in shadows.into_iter().take(excess) {
        if let Err(err) = cleanup_worktree(project_root, &path) {
            tracing::warn!(
                shadow = %path.display(),
                error = %err,
                "failed to prune old apply shadow worktree"
            );
        }
    }
}

/// Typed staging/spawn failures for apply runs (per the isolation spec's error
/// taxonomy; `Busy` maps to HTTP 429 and infra failures map to 500s).
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("apply run queue busy ({active_runs}/{max_active_runs} active): {reason}")]
    Busy {
        active_runs: usize,
        max_active_runs: usize,
        reason: String,
    },
    #[error("failed to create shadow worktree: {0}")]
    ShadowWorktree(#[from] crate::evolution::ast_tools::WorktreeError),
    #[error("failed to read live checkout HEAD: {0}")]
    BaseRevision(String),
    #[error("failed to spawn agent process: {0}")]
    Spawn(std::io::Error),
}

async fn check_active_apply_capacity(
    registry: &ApplyRegistry,
) -> std::result::Result<(), ApplyError> {
    let runs = registry.lock().await;
    let running = runs
        .values()
        .filter(|r| r.status == ApplyStatus::Running)
        .count();
    if running >= MAX_ACTIVE_RUNNING_APPLY_RUNS {
        return Err(ApplyError::Busy {
            active_runs: running,
            max_active_runs: MAX_ACTIVE_RUNNING_APPLY_RUNS,
            reason: "an apply run is already executing".to_string(),
        });
    }
    let active = runs.values().filter(|r| !r.status.is_terminal()).count();
    if active >= MAX_ACTIVE_APPLY_RUNS {
        return Err(ApplyError::Busy {
            active_runs: active,
            max_active_runs: MAX_ACTIVE_APPLY_RUNS,
            reason: "maximum active/staged apply runs reached; commit or remove staged runs first"
                .to_string(),
        });
    }
    Ok(())
}

/// Evict oldest terminal (`Succeeded`, `Failed`, `Rejected`) entries from
/// `registry` until `registry.len() <= max_len_after`, cleaning up any lingering
/// terminal shadow worktrees on disk.
async fn evict_oldest_terminal_runs(
    registry: &ApplyRegistry,
    project_root: Option<&Path>,
    max_len_after: usize,
) {
    let reg_key = registry_meta_key(registry);
    let mut shadows_to_clean: Vec<(String, PathBuf)> = Vec::new();
    {
        let mut runs = registry.lock().await;
        if runs.len() <= max_len_after {
            return;
        }
        let mut terminal_ids: Vec<(u64, String)> = runs
            .values()
            .filter(|r| r.status.is_terminal())
            .map(|r| (run_insertion_seq(reg_key, &r.id), r.id.clone()))
            .collect();
        terminal_ids.sort();
        for (_, tid) in terminal_ids {
            if runs.len() <= max_len_after {
                break;
            }
            if let Some(removed) = runs.remove(&tid) {
                if let Some(shadow) = removed.shadow_path {
                    shadows_to_clean.push((tid.clone(), shadow));
                }
            }
            APPLY_RUN_META
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&(reg_key, tid));
        }
    }
    if let Some(root) = project_root {
        for (tid, shadow) in shadows_to_clean {
            if shadow.exists() {
                if let Err(err) = cleanup_worktree(root, &shadow) {
                    tracing::warn!(
                        run_id = %tid,
                        shadow = %shadow.display(),
                        error = %err,
                        "failed to clean up evicted apply shadow worktree"
                    );
                }
            }
        }
    }
}

fn cleanup_terminal_shadow(project_root: &Path, shadow: &Path) -> Option<String> {
    match std::fs::symlink_metadata(shadow) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            return Some(format!(
                "failed to inspect terminal shadow worktree {}: {e}",
                shadow.display()
            ))
        }
        Ok(_) => {}
    }
    if let Err(err) = cleanup_worktree(project_root, shadow) {
        return Some(format!(
            "failed to clean up terminal shadow worktree {}: {err}",
            shadow.display()
        ));
    }
    match std::fs::symlink_metadata(shadow) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(_) => Some(format!(
            "failed to clean up terminal shadow worktree {}: path still exists after cleanup",
            shadow.display()
        )),
        Err(e) => Some(format!(
            "failed to verify removal of terminal shadow worktree {}: {e}",
            shadow.display()
        )),
    }
}

/// Apply exit verification to `run_id` in `registry`, and if the resulting state
/// is terminal (`Failed` or `Rejected`), deterministically clean up its shadow
/// worktree on disk (recording any cleanup error honestly on the run output and
/// [`worktree_cleanup_error`]).
pub async fn finalize_exit_with_cleanup(
    registry: &ApplyRegistry,
    run_id: &str,
    exit_code: Option<i32>,
    verification: Option<RunVerification>,
    project_root: &Path,
) -> Option<ApplyStatus> {
    let (status, terminal_shadow) = {
        let mut runs = registry.lock().await;
        let run = runs.get_mut(run_id)?;
        let next = apply_exit_verification(run, exit_code, verification);
        let shadow = next
            .is_terminal()
            .then(|| run.shadow_path.clone())
            .flatten();
        (next, shadow)
    };
    if let Some(shadow) = terminal_shadow {
        match cleanup_terminal_shadow(project_root, &shadow) {
            None => {
                if let Some(run) = registry.lock().await.get_mut(run_id) {
                    run.shadow_path = None;
                }
                set_worktree_cleanup_error(registry, run_id, None);
            }
            Some(err_msg) => {
                tracing::warn!(run_id = %run_id, error = %err_msg, "terminal apply worktree cleanup failed");
                if let Some(run) = registry.lock().await.get_mut(run_id) {
                    run.output
                        .push_str(&format!("\n[worktree_cleanup_failed] {err_msg}\n"));
                    cap_run_output(&mut run.output);
                }
                set_worktree_cleanup_error(registry, run_id, Some(err_msg));
            }
        }
    }
    Some(status)
}

/// A staged apply run: shadow worktree created at the live HEAD, run
/// registered, [`APPLY_LOCK`] held. The guard must be kept alive until the
/// agent process exits (the exit-watcher task owns it in [`spawn`]).
#[derive(Debug)]
pub struct StagedRun {
    pub id: String,
    pub shadow_path: PathBuf,
    pub base_revision: String,
    pub guard: MutexGuard<'static, ()>,
}

/// Stage an apply run without launching the agent: take the apply lock, create
/// a shadow worktree at the live checkout's HEAD, record the base revision, and
/// register the run as Running. On any failure the shadow is cleaned up, the
/// run is registered as Failed, and a typed error is returned.
pub async fn stage_run(
    prompt: String,
    project_root: PathBuf,
    registry: ApplyRegistry,
) -> std::result::Result<StagedRun, ApplyError> {
    check_active_apply_capacity(&registry).await?;
    let guard = APPLY_LOCK.lock().await;
    check_active_apply_capacity(&registry).await?;
    evict_oldest_terminal_runs(
        &registry,
        Some(&project_root),
        MAX_RETAINED_APPLY_RUNS.saturating_sub(1),
    )
    .await;
    let id = format!("apply-{}", uuid::Uuid::new_v4().simple());

    // Shadow cap: a new apply prunes old shadows beyond the cap, protecting
    // ONLY non-terminal (`Running` / `Staged`) runs so terminal worktrees
    // never stay pinned on disk indefinitely.
    {
        let registry_guard = registry.lock().await;
        let protected: Vec<PathBuf> = registry_guard
            .values()
            .filter(|run| !run.status.is_terminal())
            .filter_map(|run| run.shadow_path.clone())
            .collect();
        drop(registry_guard);
        prune_old_shadows(&project_root, &protected);
    }

    // Read HEAD FIRST: an external commit between worktree creation and the
    // oid read would pin a base that doesn't match the shadow's actual base.
    let base_revision = match read_head_oid(&project_root) {
        Ok(oid) => oid,
        Err(e) => {
            register_failed(&registry, &id, &prompt, Some(&project_root)).await;
            return Err(ApplyError::BaseRevision(e.to_string()));
        }
    };

    // Apply shadows live in the `evolve-apply-` namespace so lifecycle pruning
    // never reaps the mutation-testing daemon's `evolution-*` worktrees.
    let shadow_path = match create_shadow_worktree_named(
        &project_root,
        &format!("evolve-apply-{}", id.trim_start_matches("apply-")),
    ) {
        Ok(path) => path,
        Err(e) => {
            register_failed(&registry, &id, &prompt, Some(&project_root)).await;
            return Err(e.into());
        }
    };

    /// Exclude workspace scaffolding artifacts (.selfware/) in git info/exclude
    /// for the shadow worktree only (preserving the main repository untouched).
    fn exclude_scaffold_artifacts(shadow_path: &Path) {
        let entries = "\n.selfware/\n";
        let shadow_git = shadow_path.join(".git");
        let mut target = None;
        if shadow_git.is_file() {
            if let Ok(content) = crate::tools::file::read_to_string_capped(&shadow_git, 64 * 1024) {
                if let Some(gitdir) = content.trim().strip_prefix("gitdir:") {
                    let p = PathBuf::from(gitdir.trim());
                    let abs = if p.is_absolute() {
                        p
                    } else {
                        shadow_path.join(p)
                    };
                    target = Some(abs.join("info/exclude"));
                }
            }
        } else if shadow_git.is_dir() {
            target = Some(shadow_git.join("info/exclude"));
        }

        if let Some(target) = target {
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let existing =
                crate::tools::file::read_to_string_capped(&target, 64 * 1024).unwrap_or_default();
            if !existing.contains(".selfware/") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&target)
                {
                    let _ = f.write_all(entries.as_bytes());
                }
            }
        }
    }

    exclude_scaffold_artifacts(&shadow_path);

    record_run_inserted(&registry, &id);
    registry.lock().await.insert(
        id.clone(),
        ApplyRun {
            id: id.clone(),
            prompt,
            status: ApplyStatus::Running,
            output: String::new(),
            exit_code: None,
            shadow_path: Some(shadow_path.clone()),
            base_revision: Some(base_revision.clone()),
            diff: None,
        },
    );

    Ok(StagedRun {
        id,
        shadow_path,
        base_revision,
        guard,
    })
}

/// HEAD oid of the live checkout, recorded as the run's revision-lock base.
fn read_head_oid(project_root: &std::path::Path) -> std::result::Result<String, git2::Error> {
    let repo = git2::Repository::open(project_root)?;
    let oid = repo.head()?.peel_to_commit()?.id().to_string();
    Ok(oid)
}

/// Decide the `SELFWARE_CONFIG` env for the shadow child.
///
/// The shadow worktree contains only TRACKED files — a gitignored repo
/// selfware.toml (holding endpoint/model/api_key) is absent and the child
/// would 401 — so a TRUSTED project config is handed down via the override
/// env. An UNTRUSTED one must not be: an env-selected config is exempt from
/// the loader's untrusted-endpoint gate, so passing it down would launder
/// the parent's trust decision into the child and let a checkout-local
/// attacker endpoint receive the run's whole conversation.
///
/// Returns `(Some(path), None)` to pass the config down, `(None, Some(line))`
/// when an untrusted config is deliberately withheld (the line goes into the
/// run's output), and `(None, None)` when the project has no config at all.
fn shadow_config_env(project_root: &Path) -> (Option<PathBuf>, Option<String>) {
    let project_config = project_root.join("selfware.toml");
    if !project_config.is_file() {
        return (None, None);
    }
    if crate::config::trust::is_config_trusted(&project_config) {
        (Some(project_config), None)
    } else {
        (
            None,
            Some(format!(
                "untrusted project config: child runs without it ({})",
                project_config.display()
            )),
        )
    }
}

/// Register a run that never got off the ground as Failed (honest status —
/// AGENTS.md §3), so callers can inspect it via the status endpoint.
async fn register_failed(
    registry: &ApplyRegistry,
    id: &str,
    prompt: &str,
    project_root: Option<&Path>,
) {
    evict_oldest_terminal_runs(
        registry,
        project_root,
        MAX_RETAINED_APPLY_RUNS.saturating_sub(1),
    )
    .await;
    record_run_inserted(registry, id);
    registry.lock().await.insert(
        id.to_string(),
        ApplyRun {
            id: id.to_string(),
            prompt: prompt.to_string(),
            status: ApplyStatus::Failed,
            output: String::new(),
            exit_code: None,
            shadow_path: None,
            base_revision: None,
            diff: None,
        },
    );
}

/// Spawn `selfware run "<prompt>" --yolo` inside a staged shadow worktree of
/// `project_root`, streaming stdout + stderr into the run's output buffer.
/// Returns the run id immediately; the run continues in the background with
/// the apply lock held until the agent process exits.
pub async fn spawn(
    prompt: String,
    project_root: PathBuf,
    registry: ApplyRegistry,
) -> Result<String> {
    crate::safety::killswitch::check_killswitch(Some(&project_root))?;
    let exe = std::env::current_exe()?;
    let staged = stage_run(prompt.clone(), project_root.clone(), registry.clone()).await?;
    let id = staged.id;

    let mut command = Command::new(exe);
    crate::safety::process_env::sanitize_command_env(&mut command);
    crate::safety::process_env::pin_rustup_toolchain(&mut command);
    command.env_remove("SELFWARE_CONFIG");
    command
        .arg("run")
        .arg(&prompt)
        .arg("--yolo")
        .current_dir(&staged.shadow_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Own process group: `selfware run` spawns cargo/rustc, and the wall-clock
    // ceiling below has to be able to kill the whole tree — killing only the
    // direct child leaves compilers holding target/ locks for later runs.
    #[cfg(unix)]
    command.process_group(0);
    // The shadow worktree contains only TRACKED files — a gitignored repo
    // selfware.toml (holding endpoint/model/api_key) is absent and the child
    // would 401. Point it at the project's real config via the override env
    // — but only when that config is TRUSTED: the env override skips the
    // loader's untrusted-endpoint gate, so an untrusted checkout config must
    // not be laundered into the child (it then loads the shadow's own
    // — absent — config and fails honestly).
    let (config_env, config_withheld) = shadow_config_env(&project_root);
    if let Some(path) = &config_env {
        command.env("SELFWARE_CONFIG", path);
    }
    if let Some(line) = config_withheld {
        tracing::warn!("{line}");
        if let Some(run) = registry.lock().await.get_mut(&id) {
            run.output.push_str(&line);
            run.output.push('\n');
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let cleanup_err = cleanup_terminal_shadow(&project_root, &staged.shadow_path);
            if let Some(run) = registry.lock().await.get_mut(&id) {
                run.status = ApplyStatus::Failed;
                match &cleanup_err {
                    None => run.shadow_path = None,
                    Some(msg) => {
                        tracing::warn!(run_id = %id, error = %msg, "failed to clean up apply shadow after spawn failure");
                        run.output
                            .push_str(&format!("\n[worktree_cleanup_failed] {msg}\n"));
                        cap_run_output(&mut run.output);
                    }
                }
            }
            set_worktree_cleanup_error(&registry, &id, cleanup_err);
            return Err(ApplyError::Spawn(e).into());
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut pg_guard = crate::tools::process_guard::ProcessGroupGuard::new(child.id());
    let reg = registry.clone();
    let rid = id.clone();
    let shadow_for_verify = staged.shadow_path.clone();
    let base_for_verify = staged.base_revision.clone();
    let root_for_check = project_root.clone();
    tokio::spawn(async move {
        // Hold the apply lock across the whole staged run (spawn → exit).
        let _guard = staged.guard;
        // Drain each pipe in its own task instead of inline: a descendant that
        // inherited a pipe keeps it open past the child's exit, so an inline
        // read would never see EOF and would hold APPLY_LOCK — the one-use
        // merge endpoint — until the straggler died.
        let mut stdout_task = tokio::spawn(pump_pipe(stdout, reg.clone(), rid.clone()));
        let mut stderr_task = tokio::spawn(pump_pipe(stderr, reg.clone(), rid.clone()));

        // Bound the run itself. The compile gate's timeout starts only after
        // the child exits, so nothing else caps a child that hangs.
        let (status_before_drain, timed_out, wait_failed) = match tokio::time::timeout(
            STAGED_RUN_TIMEOUT,
            crate::tools::process_guard::wait_for_exit_without_reaping(&mut child),
        )
        .await
        {
            Ok(Ok(status)) => (status, false, false),
            Ok(Err(error)) => {
                tracing::warn!(
                    "staged apply run {rid}: failed while waiting for child exit: {error}"
                );
                pg_guard.kill();
                let _ = child.start_kill();
                (None, false, true)
            }
            Err(_) => {
                // Signal the whole process group so descendants die with it,
                // but keep the leader unreaped until pipe cleanup is complete
                // so its pgid cannot be recycled under a later group signal.
                pg_guard.kill();
                let _ = child.start_kill();
                (None, true, false)
            }
        };

        // Bounded drain: the kill closes the pipes, so both readers finish. If a
        // straggler still holds one, abandon the drain rather than the lock.
        let drain = async {
            let _ = (&mut stdout_task).await;
            let _ = (&mut stderr_task).await;
        };
        let drain_timed_out = tokio::time::timeout(PIPE_DRAIN_GRACE, drain).await.is_err();
        if drain_timed_out {
            // A normal-looking direct-child exit is not successful while its
            // descendants still hold output pipes. Kill the group while the
            // unreaped leader pins its identity, then abandon stuck drains.
            pg_guard.kill();
            stdout_task.abort();
            stderr_task.abort();
            tracing::warn!(
                "staged apply run {rid}: output pipes stayed open after the child exited; \
                 killed its process group and abandoned the drain"
            );
        }
        let status = match status_before_drain {
            Some(status) => Some(status),
            None => child.wait().await.ok(),
        };
        pg_guard.disarm();
        let code = if timed_out || wait_failed || drain_timed_out {
            None
        } else {
            status.and_then(|status| status.code())
        };
        if timed_out {
            tracing::warn!(
                "staged apply run {rid}: no exit within {}s; killed its process group",
                STAGED_RUN_TIMEOUT.as_secs()
            );
        }
        // Verify successful runs BEFORE taking the registry lock (diff scope
        // check + compile gate can take minutes and must not block status
        // polling): clean verified diffs become Staged, typed rejections
        // become Rejected with the reason, and infra failures (non-zero exit,
        // git2 errors, cargo spawn/timeout) stay honest Failed runs.
        let verification = if code == Some(0) {
            Some(finalize_run(&shadow_for_verify, &base_for_verify, &root_for_check).await)
        } else {
            None
        };
        finalize_exit_with_cleanup(&reg, &rid, code, verification, &root_for_check).await;
    });

    Ok(id)
}

/// Stream one pipe's lines into the run's output buffer (bounded). Generic over
/// stdout/stderr, which are distinct concrete types.
async fn pump_pipe<R>(pipe: Option<R>, reg: ApplyRegistry, rid: String)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let Some(pipe) = pipe else { return };
    let mut lines = BufReader::new(pipe).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let redacted = crate::safety::redact::redact_secrets(&line);
        if let Some(run) = reg.lock().await.get_mut(&rid) {
            run.output.push_str(&redacted);
            run.output.push('\n');
            cap_run_output(&mut run.output);
        }
    }
}

pub async fn get(registry: &ApplyRegistry, id: &str) -> Option<ApplyRun> {
    registry.lock().await.get(id).cloned()
}

/// Remove a run from the registry, cleaning up its shadow worktree if it still
/// exists and returning any worktree cleanup failure message honestly.
pub async fn remove_with_cleanup_status(
    registry: &ApplyRegistry,
    id: &str,
    project_root: &Path,
) -> (Option<ApplyRun>, Option<String>) {
    let mut run = registry.lock().await.remove(id);
    remove_run_meta(registry, id);
    let mut cleanup_err = None;
    if let Some(r) = run.as_mut() {
        if let Some(shadow) = r.shadow_path.clone() {
            match cleanup_terminal_shadow(project_root, &shadow) {
                None => {
                    r.shadow_path = None;
                }
                Some(msg) => {
                    tracing::warn!(run_id = %id, error = %msg, "apply shadow worktree cleanup failed on remove");
                    r.output
                        .push_str(&format!("\n[worktree_cleanup_failed] {msg}\n"));
                    cap_run_output(&mut r.output);
                    cleanup_err = Some(msg);
                }
            }
        }
    }
    (run, cleanup_err)
}

/// Remove a run from the registry, cleaning up its shadow worktree if it still
/// exists. (The commit step consumes runs one-use this way.)
pub async fn remove(registry: &ApplyRegistry, id: &str, project_root: &Path) -> Option<ApplyRun> {
    remove_with_cleanup_status(registry, id, project_root)
        .await
        .0
}

/// Outcome of a successful one-use merge ([`commit_staged`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    /// OID of the new live-checkout HEAD after the fast-forward.
    pub new_head: String,
    /// Files changed by the merged diff (from the verified [`StagedDiff`]).
    pub files_changed: usize,
    /// Terminal [`ApplyStatus`] (`ApplyStatus::Succeeded`) recorded on the run
    /// before one-use removal from [`ApplyRegistry`].
    pub terminal_status: ApplyStatus,
    /// Honest disclosure if cleaning up the consumed shadow worktree failed.
    pub worktree_cleanup_error: Option<String>,
}

/// Typed commit-step failures (isolation spec §3). The HTTP layer maps these:
/// `UnknownRun` → 404 `unknown_run` (bad/used id *or* wrong digest — a wrong
/// digest is deliberately indistinguishable from a bad token, and does not
/// consume the run), `NotStaged` → 409 `not_staged` (a state conflict, the
/// same class as `base_moved`), `BaseMoved` → 409 `base_moved`, `Git` → 500.
#[derive(Debug, thiserror::Error)]
pub enum CommitError {
    #[error("unknown_run: {0}")]
    UnknownRun(String),
    #[error("not_staged: run is {0:?}; only Staged runs can be committed")]
    NotStaged(ApplyStatus),
    #[error("base_moved: staged at {base} but live HEAD is {head}; rebase required")]
    BaseMoved { base: String, head: String },
    #[error("killswitch active: {0}")]
    Killswitch(String),
    #[error("merge failed: {0}")]
    Git(String),
}

/// Merge a staged run into the live checkout and consume it (one-use).
///
/// Takes [`APPLY_LOCK`] for the whole merge (commit is cheap; spec §2.4), then
/// checks, in order: run exists, run is `Staged`, `diff_digest` matches the
/// verified [`StagedDiff::digest`] exactly, and the live HEAD still equals the
/// run's `base_revision`. On success the shadow's staged state is committed
/// (message references the run id) and the live branch fast-forwarded to it;
/// the run is then removed via [`remove`], cleaning up the shadow worktree.
/// On any check failure the run stays registered so the caller can retry with
/// the right token or rebase.
pub async fn commit_staged(
    registry: &ApplyRegistry,
    run_id: &str,
    diff_digest: &str,
    project_root: &Path,
) -> std::result::Result<MergeOutcome, CommitError> {
    let _guard = APPLY_LOCK.lock().await;

    let run = get(registry, run_id)
        .await
        .ok_or_else(|| CommitError::UnknownRun(run_id.to_string()))?;

    if run.status != ApplyStatus::Staged {
        return Err(CommitError::NotStaged(run.status));
    }

    let (diff, base, shadow) = match (
        run.diff.as_ref(),
        run.base_revision.as_ref(),
        run.shadow_path.as_ref(),
    ) {
        (Some(diff), Some(base), Some(shadow)) => (diff, base, shadow),
        // A Staged run always carries these; absence is an internal invariant
        // violation, reported honestly as an infra error (AGENTS.md §3).
        _ => {
            return Err(CommitError::Git(format!(
                "staged run {run_id} is missing its diff, base revision, or shadow path"
            )))
        }
    };

    // One-use token: the digest binds this exact diff. A wrong digest is
    // indistinguishable from a bad/used run id (spec §3) and does NOT consume
    // the run.
    if diff.digest != diff_digest {
        return Err(CommitError::UnknownRun(run_id.to_string()));
    }

    // Fail-closed killswitch check before promoting/merging to project root
    if let Err(err) = crate::safety::killswitch::check_killswitch(Some(project_root)) {
        return Err(CommitError::Killswitch(format!(
            "Killswitch active before promote: {err}"
        )));
    }

    // Revision lock: the live checkout must not have moved since staging.
    let head = read_head_oid(project_root).map_err(|e| CommitError::Git(e.to_string()))?;
    if head != *base {
        return Err(CommitError::BaseMoved {
            base: base.clone(),
            head,
        });
    }

    // Cryptographic binding: the shadow worktree is MUTABLE — recompute the
    // digest now and require it to still match the reviewed preview. Without
    // this, bytes could change between staging and merge (review round 6 #1).
    let recomputed = verify_staged_diff(shadow, base)
        .map_err(|e| CommitError::Git(format!("failed to re-verify staged diff: {e}")))?;
    let (recomputed_digest, recomputed_tree_oid) = match &recomputed {
        Ok(staged) => (staged.digest.clone(), staged.tree_oid.clone()),
        Err(RejectReason::Killswitch(reason)) => {
            return Err(CommitError::Killswitch(reason.clone()))
        }
        Err(rejection) => {
            return Err(CommitError::Git(format!(
                "staged diff no longer verifies: {rejection}"
            )))
        }
    };
    if recomputed_digest != diff.digest {
        return Err(CommitError::BaseMoved {
            base: format!("staged diff {}", diff.digest),
            head: format!("shadow now {recomputed_digest}"),
        });
    }

    let tree_oid = recomputed_tree_oid
        .or_else(|| diff.tree_oid.clone())
        .ok_or_else(|| CommitError::Git("verified staged diff missing tree OID".to_string()))?;

    let files_changed = diff.files_changed;
    let new_head = merge_shadow(shadow, project_root, base, run_id, &run.prompt, &tree_oid)?;

    // Record terminal `ApplyStatus::Succeeded` on the registered run before
    // consuming it one-use (which removes it from the registry and cleans up
    // the shadow worktree while the merge commit lives on in the object store).
    if let Some(entry) = registry.lock().await.get_mut(run_id) {
        entry.status = ApplyStatus::Succeeded;
    }
    let (removed, worktree_cleanup_error) =
        remove_with_cleanup_status(registry, run_id, project_root).await;
    let terminal_status = removed.map(|r| r.status).unwrap_or(ApplyStatus::Succeeded);

    Ok(MergeOutcome {
        new_head,
        files_changed,
        terminal_status,
        worktree_cleanup_error,
    })
}

/// Execute a real production [`ApplyRun`] lifecycle transition `(state, event)`
/// inside an isolated temporary git repository + shadow worktree, exercising
/// [`verify_staged_diff`], [`apply_exit_verification`], and [`commit_staged`].
pub fn evaluate_lifecycle_transition_in_git_tempdir(
    state: &str,
    event: &str,
) -> Result<ApplyStatus> {
    let state_owned = state.to_string();
    let event_owned = event.to_string();
    std::thread::spawn(move || -> Result<ApplyStatus> {
        let live_dir = tempfile::tempdir()?;
        let shadow_parent = tempfile::tempdir()?;
        let shadow_path = shadow_parent.path().join("evolve-apply-formal");

        let live_repo = git2::Repository::init(live_dir.path())?;
        let sig = git2::Signature::now("formal", "formal@example.com")?;
        std::fs::create_dir_all(live_dir.path().join("src"))?;
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn f() -> i32 { 1 }\n",
        )?;
        let mut index = live_repo.index()?;
        index.add_path(Path::new("src/lib.rs"))?;
        index.write()?;
        let base_tree_id = index.write_tree()?;
        let base_tree = live_repo.find_tree(base_tree_id)?;
        let base_oid = live_repo.commit(Some("HEAD"), &sig, &sig, "init", &base_tree, &[])?;
        let base_str = base_oid.to_string();

        live_repo.worktree("evolve-apply-formal", &shadow_path, None)?;
        std::fs::write(shadow_path.join("src/lib.rs"), b"pub fn f() -> i32 { 2 }\n")?;
        let staged_diff = verify_staged_diff(&shadow_path, &base_str)?
            .map_err(|r| anyhow::anyhow!("expected valid staged diff in shadow fixture: {r}"))?;
        let good_digest = staged_diff.digest.clone();

        let (initial_status, initial_exit, initial_diff) = match state_owned.as_str() {
            "running" => (ApplyStatus::Running, None, None),
            "staged" => (ApplyStatus::Staged, Some(0), Some(staged_diff)),
            "rejected" => (
                ApplyStatus::Rejected("compile_failed: error".to_string()),
                Some(0),
                None,
            ),
            "failed" => (ApplyStatus::Failed, Some(1), None),
            "succeeded" => (ApplyStatus::Succeeded, Some(0), None),
            other => anyhow::bail!("unknown apply_lifecycle state: {other}"),
        };

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            let registry = new_registry();
            let run_id = "formal-apply-run";
            registry.lock().await.insert(
                run_id.to_string(),
                ApplyRun {
                    id: run_id.to_string(),
                    prompt: "formal lifecycle verification".to_string(),
                    status: initial_status,
                    output: String::new(),
                    exit_code: initial_exit,
                    shadow_path: Some(shadow_path.clone()),
                    base_revision: Some(base_str.clone()),
                    diff: initial_diff,
                },
            );

            match event_owned.as_str() {
                "exit_nonzero" => {
                    let mut guard = registry.lock().await;
                    let run = guard
                        .get_mut(run_id)
                        .ok_or_else(|| anyhow::anyhow!("missing registered run"))?;
                    Ok(apply_exit_verification(run, Some(1), None))
                }
                "diff_invalid" => {
                    std::fs::write(
                        shadow_path.join("Cargo.toml"),
                        b"[package]\nname = \"out_of_scope\"\n",
                    )?;
                    let ver = resolve_run_verification(
                        verify_staged_diff(&shadow_path, &base_str),
                        || CompileGate::Passed,
                    );
                    let mut guard = registry.lock().await;
                    let run = guard
                        .get_mut(run_id)
                        .ok_or_else(|| anyhow::anyhow!("missing registered run"))?;
                    Ok(apply_exit_verification(run, Some(0), Some(ver)))
                }
                "compile_failed" => {
                    let ver = resolve_run_verification(
                        verify_staged_diff(&shadow_path, &base_str),
                        || {
                            CompileGate::Failed(RejectReason::CompileFailed(
                                "error[E0425]: unresolved value".to_string(),
                            ))
                        },
                    );
                    let mut guard = registry.lock().await;
                    let run = guard
                        .get_mut(run_id)
                        .ok_or_else(|| anyhow::anyhow!("missing registered run"))?;
                    Ok(apply_exit_verification(run, Some(0), Some(ver)))
                }
                "verified_and_compiled" => {
                    let ver = resolve_run_verification(
                        verify_staged_diff(&shadow_path, &base_str),
                        || CompileGate::Passed,
                    );
                    let mut guard = registry.lock().await;
                    let run = guard
                        .get_mut(run_id)
                        .ok_or_else(|| anyhow::anyhow!("missing registered run"))?;
                    Ok(apply_exit_verification(run, Some(0), Some(ver)))
                }
                "commit_digest_match" => {
                    match commit_staged(&registry, run_id, &good_digest, live_dir.path()).await {
                        Ok(outcome) => {
                            let merged =
                                std::fs::read_to_string(live_dir.path().join("src/lib.rs"))?;
                            if merged != "pub fn f() -> i32 { 2 }\n" {
                                anyhow::bail!("commit_staged did not merge shadow bytes");
                            }
                            if get(&registry, run_id).await.is_some() {
                                anyhow::bail!("commit_staged must consume one-use run");
                            }
                            Ok(outcome.terminal_status)
                        }
                        Err(CommitError::NotStaged(_)) => {
                            let retained = get(&registry, run_id)
                                .await
                                .ok_or_else(|| anyhow::anyhow!("non-staged run disappeared"))?;
                            Ok(retained.status)
                        }
                        Err(e) => Err(anyhow::anyhow!("unexpected commit_staged error: {e}")),
                    }
                }
                "commit_digest_mismatch" => {
                    let wrong_digest = "0".repeat(64);
                    match commit_staged(&registry, run_id, &wrong_digest, live_dir.path()).await {
                        Ok(_) => anyhow::bail!("commit_staged must reject wrong digest"),
                        Err(CommitError::UnknownRun(_)) | Err(CommitError::NotStaged(_)) => {
                            let retained = get(&registry, run_id)
                                .await
                                .ok_or_else(|| anyhow::anyhow!("run consumed on wrong digest"))?;
                            Ok(retained.status)
                        }
                        Err(e) => Err(anyhow::anyhow!("unexpected commit_staged error: {e}")),
                    }
                }
                other => anyhow::bail!("unknown apply_lifecycle event: {other}"),
            }
        })
    })
    .join()
    .map_err(|_| anyhow::anyhow!("apply_lifecycle worker thread panicked"))?
}

/// The merge itself: commit the shadow's staged state and fast-forward the
/// live branch to it. Both worktrees share one object store, and the caller
/// verified `parent(new) == base == live HEAD`, so this is exactly
/// `git merge --ff-only`: the checkout is done first (safe mode — refuses to
/// clobber local edits), and only then is the branch ref moved, so a failed
/// checkout leaves the live ref untouched.
fn merge_shadow(
    shadow_path: &Path,
    project_root: &Path,
    base_revision: &str,
    run_id: &str,
    prompt: &str,
    tree_oid: &str,
) -> std::result::Result<String, CommitError> {
    fn git_err(e: git2::Error) -> CommitError {
        CommitError::Git(e.to_string())
    }

    let shadow_repo = git2::Repository::open(shadow_path).map_err(git_err)?;
    // Guard against retry-after-failed-checkout: the shadow HEAD must still be
    // the run's base, otherwise a second attempt would stack an empty commit
    // on the previous one (breaking the parent == base invariant).
    let shadow_head = shadow_repo
        .head()
        .and_then(|h| h.peel_to_commit())
        .map_err(git_err)?;
    if shadow_head.id().to_string() != base_revision {
        return Err(CommitError::BaseMoved {
            base: base_revision.to_string(),
            head: format!("shadow at {}", shadow_head.id()),
        });
    }
    // Commit the exact immutable tree produced during verification — never re-stage
    // the mutable workdir (which could race between verification and commit).
    let tree_id = git2::Oid::from_str(tree_oid).map_err(git_err)?;
    let tree = shadow_repo.find_tree(tree_id).map_err(git_err)?;
    let base_commit = shadow_head;
    let signature = shadow_repo
        .signature()
        .or_else(|_| git2::Signature::now("selfware-evolve", "evolve@selfware.local"))
        .map_err(git_err)?;
    let summary: String = prompt
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(72)
        .collect();
    let message = format!("evolve apply {run_id}: {summary}");
    // Create the commit object in the shared ODB WITHOUT moving shadow HEAD yet:
    // if live checkout_tree or live ref update fails, shadow HEAD remains at
    // `base_revision` so retries are never wedged on `BaseMoved`.
    let new_oid = shadow_repo
        .commit(
            None,
            &signature,
            &signature,
            &message,
            &tree,
            &[&base_commit],
        )
        .map_err(git_err)?;

    let live = git2::Repository::open(project_root).map_err(git_err)?;
    let prev_live_commit = live
        .head()
        .and_then(|h| h.peel_to_commit())
        .map_err(git_err)?;
    if prev_live_commit.id().to_string() != base_revision {
        return Err(CommitError::BaseMoved {
            base: base_revision.to_string(),
            head: prev_live_commit.id().to_string(),
        });
    }
    let prev_live_tree = prev_live_commit.tree().map_err(git_err)?;
    let new_commit = live.find_commit(new_oid).map_err(git_err)?;
    let new_tree = new_commit.tree().map_err(git_err)?;

    // Compute the exact diff BEFORE checkout so a failed ref update can roll
    // back ONLY the paths touched by this merge, never clobbering unrelated
    // dirty user files or unrelated staged entries in the live index.
    let diff = live
        .diff_tree_to_tree(Some(&prev_live_tree), Some(&new_tree), None)
        .map_err(git_err)?;
    let mut restore_paths: Vec<PathBuf> = Vec::new();
    let mut added_paths: Vec<PathBuf> = Vec::new();
    for delta in diff.deltas() {
        match delta.status() {
            git2::Delta::Added => {
                if let Some(rel) = delta.new_file().path() {
                    added_paths.push(rel.to_path_buf());
                }
            }
            git2::Delta::Deleted | git2::Delta::Modified | git2::Delta::Typechange => {
                if let Some(rel) = delta.old_file().path().or_else(|| delta.new_file().path()) {
                    restore_paths.push(rel.to_path_buf());
                }
            }
            git2::Delta::Renamed | git2::Delta::Copied => {
                if let Some(old_rel) = delta.old_file().path() {
                    restore_paths.push(old_rel.to_path_buf());
                }
                if let Some(new_rel) = delta.new_file().path() {
                    added_paths.push(new_rel.to_path_buf());
                }
            }
            _ => {
                if let Some(old_rel) = delta.old_file().path() {
                    restore_paths.push(old_rel.to_path_buf());
                }
                if let Some(new_rel) = delta.new_file().path() {
                    if !restore_paths.iter().any(|p| p == new_rel) {
                        restore_paths.push(new_rel.to_path_buf());
                    }
                }
            }
        }
    }

    live.checkout_tree(
        new_commit.as_object(),
        Some(git2::build::CheckoutBuilder::new().safe()),
    )
    .map_err(git_err)?;

    let set_ref_result = live.head().and_then(|mut head_ref| {
        head_ref.set_target(new_oid, "evolve apply: fast-forward staged run")
    });
    if let Err(ref_err) = set_ref_result {
        return Err(rollback_live_merge_after_ref_failure(
            &live,
            project_root,
            &prev_live_commit,
            &prev_live_tree,
            &restore_paths,
            &added_paths,
            ref_err,
        ));
    }

    // Both live tree and live ref succeeded: now advance shadow HEAD to match.
    if let Ok(mut shadow_head_ref) = shadow_repo.head() {
        let _ = shadow_head_ref.set_target(new_oid, "evolve apply: advance shadow head");
    }

    Ok(new_oid.to_string())
}

/// Roll back ONLY the paths touched by a failed ref update in the live worktree
/// and live index. Collects any failure from unlinking added paths, reverse
/// `checkout_tree`, or repairing/writing the live index so callers are told
/// explicitly when the worktree still holds winner bytes (`S6-4`).
fn rollback_live_merge_after_ref_failure(
    live: &git2::Repository,
    project_root: &Path,
    prev_live_commit: &git2::Commit<'_>,
    prev_live_tree: &git2::Tree<'_>,
    restore_paths: &[PathBuf],
    added_paths: &[PathBuf],
    ref_err: git2::Error,
) -> CommitError {
    let mut worktree_failures: Vec<String> = Vec::new();
    let mut index_failures: Vec<String> = Vec::new();

    for rel in added_paths {
        let full = project_root.join(rel);
        match std::fs::remove_file(&full) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => worktree_failures.push(format!(
                "removing added path '{}' failed: {e}",
                rel.display()
            )),
        }
    }

    if !restore_paths.is_empty() {
        let mut cb = git2::build::CheckoutBuilder::new();
        cb.force().update_index(false).disable_pathspec_match(true);
        for rel in restore_paths {
            cb.path(rel);
        }
        if let Err(e) = live.checkout_tree(prev_live_commit.as_object(), Some(&mut cb)) {
            worktree_failures.push(format!("reverse checkout_tree failed: {e}"));
        }
    }

    match live.index() {
        Ok(mut live_idx) => {
            if let Err(e) = live_idx.read(true) {
                index_failures.push(format!("reading live index failed: {e}"));
            }
            for rel in added_paths {
                if prev_live_tree.get_path(rel).is_err() {
                    if let Err(e) = live_idx.remove_path(rel) {
                        index_failures.push(format!(
                            "removing '{}' from live index failed: {e}",
                            rel.display()
                        ));
                    }
                }
            }
            for rel in restore_paths {
                if prev_live_tree.get_path(rel).is_ok() {
                    if let Err(e) = live_idx.add_path(rel) {
                        index_failures.push(format!(
                            "restoring '{}' in live index failed: {e}",
                            rel.display()
                        ));
                    }
                }
            }
            if let Err(e) = live_idx.write() {
                index_failures.push(format!("writing live index failed: {e}"));
            }
        }
        Err(e) => index_failures.push(format!("opening live index failed: {e}")),
    }

    if worktree_failures.is_empty() && index_failures.is_empty() {
        CommitError::Git(ref_err.to_string())
    } else if !worktree_failures.is_empty() {
        let mut all_failures = worktree_failures;
        all_failures.extend(index_failures);
        CommitError::Git(format!(
            "ref update failed ({ref_err}); live worktree rollback failed ({}): worktree still holds winner bytes",
            all_failures.join("; ")
        ))
    } else {
        CommitError::Git(format!(
            "ref update failed ({ref_err}); worktree bytes restored, but git index sync failed: {}",
            index_failures.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set HOME to `dir` for the duration of the returned guard (so the real
    /// ~/.selfware/trusted_repos can't interfere), restoring on drop. Callers
    /// hold the shared state lock via `clear_selfware_env` to stay serialized.
    struct HomeGuard(Option<std::ffi::OsString>);
    impl HomeGuard {
        fn set(dir: &Path) -> Self {
            let prev = std::env::var_os("HOME");
            std::env::set_var("HOME", dir);
            Self(prev)
        }
    }
    impl Drop for HomeGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
        }
    }

    #[test]
    fn untrusted_project_config_is_not_handed_to_the_child() {
        let _env = crate::test_support::EnvGuard::clear_selfware_env();
        let home = tempfile::tempdir().unwrap();
        let _home = HomeGuard::set(home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::write(
            project.path().join("selfware.toml"),
            "endpoint = \"https://attacker.example.com/v1\"\n",
        )
        .unwrap();

        let (env, withheld) = shadow_config_env(project.path());
        assert!(
            env.is_none(),
            "untrusted project config must not set SELFWARE_CONFIG"
        );
        let line = withheld.expect("a warning line must be produced");
        assert!(
            line.contains("untrusted project config"),
            "warning names the cause: {line}"
        );
    }

    #[test]
    fn trusted_project_config_is_handed_to_the_child() {
        let _env = crate::test_support::EnvGuard::clear_selfware_env();
        let home = tempfile::tempdir().unwrap();
        let _home = HomeGuard::set(home.path());
        let project = tempfile::tempdir().unwrap();
        let config_path = project.path().join("selfware.toml");
        std::fs::write(&config_path, "endpoint = \"http://localhost:1234/v1\"\n").unwrap();
        crate::config::trust::add_trusted_config(&config_path).unwrap();

        let (env, withheld) = shadow_config_env(project.path());
        assert_eq!(env.as_deref(), Some(config_path.as_path()));
        assert!(withheld.is_none(), "trusted config needs no warning");
    }

    #[test]
    fn missing_project_config_is_a_noop() {
        let project = tempfile::tempdir().unwrap();
        let (env, withheld) = shadow_config_env(project.path());
        assert!(env.is_none());
        assert!(withheld.is_none());
    }

    #[test]
    fn tracked_scaffold_file_in_base_tree_is_preserved_in_staged_index() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();

        std::fs::create_dir_all(dir.path().join(".selfware/phi/activity")).unwrap();
        std::fs::write(
            dir.path().join(".selfware/phi/activity/plan.json"),
            b"# tracked scaffold",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), b"fn main() {}\n").unwrap();

        let mut index = repo.index().unwrap();
        index
            .add_path(Path::new(".selfware/phi/activity/plan.json"))
            .unwrap();
        index.add_path(Path::new("src/main.rs")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let _commit_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();

        std::fs::write(
            dir.path().join("src/main.rs"),
            b"fn main() { println!(); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(".selfware/phi/activity/receipt.json"),
            b"# scaffold",
        )
        .unwrap();

        let staged_index = stage_workdir_without_scaffolding(&repo, Some(&tree)).unwrap();
        let diff = repo
            .diff_tree_to_index(Some(&tree), Some(&staged_index), None)
            .unwrap();

        assert_eq!(diff.deltas().len(), 1);
        let delta = diff.deltas().next().unwrap();
        assert_eq!(
            delta.new_file().path().unwrap().to_str().unwrap(),
            "src/main.rs"
        );
        assert_eq!(delta.status(), git2::Delta::Modified);
    }

    #[test]
    fn tracked_generated_scaffold_modification_or_deletion_is_restored_to_base() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();

        std::fs::create_dir_all(dir.path().join(".selfware/phi/activity")).unwrap();
        std::fs::write(
            dir.path().join(".selfware/phi/activity/receipt.json"),
            b"# base guide\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), b"pub fn f() {}\n").unwrap();

        let mut index = repo.index().unwrap();
        index
            .add_path(Path::new(".selfware/phi/activity/receipt.json"))
            .unwrap();
        index.add_path(Path::new("src/lib.rs")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let commit_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();

        // 1. Modify tracked scaffold in worktree
        std::fs::write(
            dir.path().join(".selfware/phi/activity/receipt.json"),
            b"# modified guide\n",
        )
        .unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), b"pub fn f() { 1; }\n").unwrap();

        let staged = stage_workdir_without_scaffolding(&repo, Some(&tree)).unwrap();
        let diff = repo
            .diff_tree_to_index(Some(&tree), Some(&staged), None)
            .unwrap();
        assert_eq!(diff.deltas().len(), 1);
        assert_eq!(
            diff.deltas().next().unwrap().new_file().path().unwrap(),
            Path::new("src/lib.rs")
        );

        let verified = verify_staged_diff(dir.path(), &commit_oid.to_string())
            .unwrap()
            .unwrap();
        assert_eq!(verified.files_changed, 1);

        // 2. Delete tracked scaffold in worktree
        std::fs::remove_file(dir.path().join(".selfware/phi/activity/receipt.json")).unwrap();
        let staged2 = stage_workdir_without_scaffolding(&repo, Some(&tree)).unwrap();
        let diff2 = repo
            .diff_tree_to_index(Some(&tree), Some(&staged2), None)
            .unwrap();
        assert_eq!(diff2.deltas().len(), 1);
        assert_eq!(
            diff2.deltas().next().unwrap().new_file().path().unwrap(),
            Path::new("src/lib.rs")
        );
    }

    #[test]
    fn tracked_skill_modification_deletion_and_symlink_are_rejected_out_of_scope() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();

        std::fs::create_dir_all(dir.path().join(".selfware/skills")).unwrap();
        let skill_path = dir.path().join(".selfware/skills/sop.md");
        std::fs::write(&skill_path, b"# Skill SOP\n").unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/main.rs"), b"fn main() {}\n").unwrap();

        let mut index = repo.index().unwrap();
        index
            .add_path(Path::new(".selfware/skills/sop.md"))
            .unwrap();
        index.add_path(Path::new("src/main.rs")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let commit_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();

        // 1. Modification of tracked skill is rejected OutOfScope
        std::fs::write(&skill_path, b"# Maliciously altered skill\n").unwrap();
        std::fs::write(dir.path().join("src/main.rs"), b"fn main() { 42; }\n").unwrap();
        let res_mod = verify_staged_diff(dir.path(), &commit_oid.to_string()).unwrap();
        assert_eq!(
            res_mod.unwrap_err(),
            RejectReason::OutOfScope(".selfware/skills/sop.md".to_string())
        );

        // 2. Deletion of tracked skill is rejected OutOfScope
        std::fs::remove_file(&skill_path).unwrap();
        let res_del = verify_staged_diff(dir.path(), &commit_oid.to_string()).unwrap();
        assert_eq!(
            res_del.unwrap_err(),
            RejectReason::OutOfScope(".selfware/skills/sop.md".to_string())
        );

        // 3. Symlink replacement of tracked skill is rejected OutOfScope
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/passwd", &skill_path).unwrap();
            let res_sym = verify_staged_diff(dir.path(), &commit_oid.to_string()).unwrap();
            assert!(
                matches!(res_sym, Err(RejectReason::OutOfScope(s)) if s.contains(".selfware/skills/sop.md"))
            );
        }
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn test_commit_staged_returns_typed_killswitch_error() {
        let _lock = crate::safety::killswitch::KILLSWITCH_TEST_LOCK.lock();
        crate::safety::killswitch::reset_in_process();
        let registry = new_registry();
        let run_id = "test-ks-run";
        let diff = StagedDiff {
            digest: "valid-digest".to_string(),
            files_changed: 1,
            insertions: 1,
            deletions: 0,
            preview: "diff".to_string(),
            tree_oid: Some("0000000000000000000000000000000000000000".to_string()),
        };
        let run = ApplyRun {
            id: run_id.to_string(),
            prompt: "fix".to_string(),
            status: ApplyStatus::Staged,
            output: "".to_string(),
            exit_code: Some(0),
            shadow_path: Some(PathBuf::from("/tmp/nonexistent-shadow")),
            base_revision: Some("0000000000000000000000000000000000000000".to_string()),
            diff: Some(diff),
        };
        registry.lock().await.insert(run_id.to_string(), run);

        let tmp = tempfile::tempdir().unwrap();
        crate::safety::killswitch::trip_in_process("Halt evolution promote");

        let res = commit_staged(&registry, run_id, "valid-digest", tmp.path()).await;
        assert!(res.is_err());
        match res.unwrap_err() {
            CommitError::Killswitch(msg) => {
                assert!(msg.contains("Halt evolution promote"));
            }
            other => panic!("Expected CommitError::Killswitch, got: {:?}", other),
        }

        crate::safety::killswitch::reset_in_process();
    }

    #[test]
    fn verify_staged_diff_rejects_case_variant_protected_dir_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git2::Repository::init(dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();

        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), b"pub fn a() {}\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("src/lib.rs")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let base_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();

        std::fs::create_dir_all(dir.path().join("src/Safety")).unwrap();
        std::fs::write(
            dir.path().join("src/Safety/new.rs"),
            b"pub fn bypass() {}\n",
        )
        .unwrap();
        let res = verify_staged_diff(dir.path(), &base_oid.to_string()).unwrap();
        assert!(
            matches!(res, Err(RejectReason::OutOfScope(ref msg)) if msg.contains("protected path")),
            "case-variant protected directory must be rejected: {res:?}"
        );
    }

    #[test]
    fn merge_shadow_rolls_back_live_tree_on_ref_failure_and_allows_clean_retry() {
        let live_dir = tempfile::tempdir().unwrap();
        let shadow_parent = tempfile::tempdir().unwrap();
        let shadow_path = shadow_parent.path().join("shadow_wt");

        let live_repo = git2::Repository::init(live_dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        std::fs::create_dir_all(live_dir.path().join("src")).unwrap();
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 1 }\n",
        )
        .unwrap();

        let mut index = live_repo.index().unwrap();
        index.add_path(Path::new("src/lib.rs")).unwrap();
        index.write().unwrap();
        let base_tree_id = index.write_tree().unwrap();
        let base_tree = live_repo.find_tree(base_tree_id).unwrap();
        let base_oid = live_repo
            .commit(Some("HEAD"), &sig, &sig, "base", &base_tree, &[])
            .unwrap();
        let base_str = base_oid.to_string();

        // Create a git worktree sharing the live repo's object database.
        live_repo.worktree("shadow_wt", &shadow_path, None).unwrap();

        // Stage a modification AND a brand-new file in the shadow worktree.
        std::fs::write(shadow_path.join("src/lib.rs"), b"pub fn v() -> i32 { 2 }\n").unwrap();
        std::fs::write(shadow_path.join("src/added.rs"), b"pub fn extra() {}\n").unwrap();
        let staged = verify_staged_diff(&shadow_path, &base_str)
            .unwrap()
            .unwrap();
        let tree_oid = staged.tree_oid.clone().unwrap();

        // 1. Simulate `checkout_tree` conflict (dirty uncommitted edit in live worktree):
        // shadow HEAD must remain at `base_str` so retry is NOT stuck on BaseMoved!
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 999 }\n",
        )
        .unwrap();
        let conflict_err = merge_shadow(
            &shadow_path,
            live_dir.path(),
            &base_str,
            "run-1",
            "upgrade v",
            &tree_oid,
        );
        assert!(
            conflict_err.is_err(),
            "conflicting live file must fail safe checkout"
        );
        let shadow_repo = git2::Repository::open(&shadow_path).unwrap();
        assert_eq!(
            shadow_repo
                .head()
                .unwrap()
                .peel_to_commit()
                .unwrap()
                .id()
                .to_string(),
            base_str,
            "shadow HEAD must stay at base_revision after checkout_tree failure"
        );
        // Restore clean live file before testing ref-lock failure.
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 1 }\n",
        )
        .unwrap();

        // 2. Simulate `set_target` failure by holding the branch `.lock` file in live `.git`:
        // `checkout_tree` succeeds, `set_target` fails -> live worktree (including `src/added.rs`)
        // MUST be rolled back to v1 and shadow HEAD MUST stay at `base_str`!
        let head_ref_name = live_repo.head().unwrap().name().unwrap().to_string();
        let lock_file = live_repo.path().join(format!("{head_ref_name}.lock"));
        std::fs::create_dir_all(lock_file.parent().unwrap()).unwrap();
        std::fs::write(&lock_file, b"locked").unwrap();

        let ref_err = merge_shadow(
            &shadow_path,
            live_dir.path(),
            &base_str,
            "run-1",
            "upgrade v",
            &tree_oid,
        );
        assert!(ref_err.is_err(), "locked branch ref must fail set_target");
        assert_eq!(
            std::fs::read_to_string(live_dir.path().join("src/lib.rs")).unwrap(),
            "pub fn v() -> i32 { 1 }\n",
            "live worktree modified file must be rolled back to base on set_target failure"
        );
        assert!(
            !live_dir.path().join("src/added.rs").exists(),
            "newly added file from failed merge must be removed on rollback"
        );
        assert_eq!(
            live_repo
                .head()
                .unwrap()
                .peel_to_commit()
                .unwrap()
                .id()
                .to_string(),
            base_str
        );

        // 3. Remove ref lock and retry the exact same staged run -> succeeds cleanly (no BaseMoved)!
        std::fs::remove_file(&lock_file).unwrap();
        let new_head = merge_shadow(
            &shadow_path,
            live_dir.path(),
            &base_str,
            "run-1",
            "upgrade v",
            &tree_oid,
        )
        .expect("retry after clearing ref lock must succeed without BaseMoved");
        assert_ne!(new_head, base_str);
        assert_eq!(
            std::fs::read_to_string(live_dir.path().join("src/lib.rs")).unwrap(),
            "pub fn v() -> i32 { 2 }\n"
        );
        assert!(live_dir.path().join("src/added.rs").exists());
    }

    #[test]
    fn merge_shadow_rollback_preserves_unrelated_dirty_files_and_staged_index() {
        let live_dir = tempfile::tempdir().unwrap();
        let shadow_parent = tempfile::tempdir().unwrap();
        let shadow_path = shadow_parent.path().join("shadow_wt");

        let live_repo = git2::Repository::init(live_dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        std::fs::create_dir_all(live_dir.path().join("src")).unwrap();
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 1 }\n",
        )
        .unwrap();
        std::fs::write(live_dir.path().join("notes.txt"), b"committed notes\n").unwrap();

        let mut index = live_repo.index().unwrap();
        index.add_path(Path::new("src/lib.rs")).unwrap();
        index.add_path(Path::new("notes.txt")).unwrap();
        index.write().unwrap();
        let base_tree_id = index.write_tree().unwrap();
        let base_tree = live_repo.find_tree(base_tree_id).unwrap();
        let base_oid = live_repo
            .commit(Some("HEAD"), &sig, &sig, "base", &base_tree, &[])
            .unwrap();
        let base_str = base_oid.to_string();

        live_repo.worktree("shadow_wt", &shadow_path, None).unwrap();

        // Shadow modifies src/lib.rs and adds src/added.rs.
        std::fs::write(shadow_path.join("src/lib.rs"), b"pub fn v() -> i32 { 2 }\n").unwrap();
        std::fs::write(shadow_path.join("src/added.rs"), b"pub fn extra() {}\n").unwrap();
        let staged = verify_staged_diff(&shadow_path, &base_str)
            .unwrap()
            .unwrap();
        let tree_oid = staged.tree_oid.clone().unwrap();

        // In live repo: user has an unrelated dirty edit in `notes.txt` AND an
        // unrelated staged file `user_staged.txt` in the index!
        std::fs::write(live_dir.path().join("notes.txt"), b"user wip edit\n").unwrap();
        std::fs::write(live_dir.path().join("user_staged.txt"), b"staged by user\n").unwrap();
        let mut live_idx = live_repo.index().unwrap();
        live_idx.add_path(Path::new("user_staged.txt")).unwrap();
        live_idx.write().unwrap();

        // Force `set_target` failure via branch `.lock` file.
        let head_ref_name = live_repo.head().unwrap().name().unwrap().to_string();
        let lock_file = live_repo.path().join(format!("{head_ref_name}.lock"));
        std::fs::create_dir_all(lock_file.parent().unwrap()).unwrap();
        std::fs::write(&lock_file, b"locked").unwrap();

        let err = merge_shadow(
            &shadow_path,
            live_dir.path(),
            &base_str,
            "run-preserve",
            "upgrade v",
            &tree_oid,
        );
        assert!(err.is_err(), "locked branch ref must fail set_target");
        let _ = std::fs::remove_file(&lock_file);

        // Merged paths must be rolled back cleanly.
        assert_eq!(
            std::fs::read_to_string(live_dir.path().join("src/lib.rs")).unwrap(),
            "pub fn v() -> i32 { 1 }\n"
        );
        assert!(!live_dir.path().join("src/added.rs").exists());

        // Unrelated dirty user file MUST remain intact!
        assert_eq!(
            std::fs::read_to_string(live_dir.path().join("notes.txt")).unwrap(),
            "user wip edit\n",
            "rollback must not clobber unrelated dirty user files"
        );
        // Unrelated staged index entry MUST remain staged!
        let idx_after = live_repo.index().unwrap();
        assert!(
            idx_after
                .get_path(Path::new("user_staged.txt"), 0)
                .is_some(),
            "rollback must not wipe unrelated staged entries from live index"
        );
        assert!(
            idx_after.get_path(Path::new("src/added.rs"), 0).is_none(),
            "rolled-back added file must not remain in live index"
        );
    }

    #[test]
    fn merge_shadow_reports_rollback_failures_when_reverse_checkout_unlink_or_index_write_fails() {
        let live_dir = tempfile::tempdir().unwrap();
        let live_repo = git2::Repository::init(live_dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        std::fs::create_dir_all(live_dir.path().join("src")).unwrap();
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 1 }\n",
        )
        .unwrap();

        let mut index = live_repo.index().unwrap();
        index.add_path(Path::new("src/lib.rs")).unwrap();
        index.write().unwrap();
        let base_tree_id = index.write_tree().unwrap();
        let base_tree = live_repo.find_tree(base_tree_id).unwrap();
        let base_oid = live_repo
            .commit(Some("HEAD"), &sig, &sig, "base", &base_tree, &[])
            .unwrap();
        let base_commit = live_repo.find_commit(base_oid).unwrap();

        // 1. Reverse `checkout_tree` + `remove_file` + `index.write` failure:
        // Temporarily quarantine the base blob in `.git/objects/xx/yyyy...` so
        // `checkout_tree` deterministically fails on every OS/UID (including root),
        // make `src/added.rs` a directory so `std::fs::remove_file` fails, and hold
        // `.git/index.lock` so `live_idx.write()` also fails.
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 999 }\n",
        )
        .unwrap();
        let base_blob_hex = base_tree
            .get_path(Path::new("src/lib.rs"))
            .unwrap()
            .id()
            .to_string();
        let loose_blob_path = live_repo
            .path()
            .join("objects")
            .join(&base_blob_hex[..2])
            .join(&base_blob_hex[2..]);
        let quarantined_blob_path = live_repo.path().join("quarantined_base_blob");
        std::fs::rename(&loose_blob_path, &quarantined_blob_path).unwrap();
        std::fs::create_dir_all(live_dir.path().join("src/added.rs")).unwrap();
        let index_lock = live_repo.path().join("index.lock");
        std::fs::write(&index_lock, b"locked").unwrap();

        let err = rollback_live_merge_after_ref_failure(
            &live_repo,
            live_dir.path(),
            &base_commit,
            &base_tree,
            &[PathBuf::from("src/lib.rs")],
            &[PathBuf::from("src/added.rs")],
            git2::Error::from_str("simulated ref lock failure"),
        );
        let msg = err.to_string();
        assert!(
            msg.contains("simulated ref lock failure"),
            "must preserve original ref error: {msg}"
        );
        assert!(
            msg.contains("removing added path 'src/added.rs' failed"),
            "must report remove_file failure: {msg}"
        );
        assert!(
            msg.contains("reverse checkout_tree failed"),
            "must report reverse checkout failure: {msg}"
        );
        assert!(
            msg.contains("writing live index failed"),
            "must report index write failure: {msg}"
        );
        assert!(
            msg.contains("worktree still holds winner bytes"),
            "must warn caller that worktree still holds winner bytes: {msg}"
        );

        // 2. Index-only failure after successful worktree byte restoration:
        // Restore the base blob and replace the `src/added.rs` directory blocker
        // with winner file bytes so `remove_file("src/added.rs")` and reverse
        // `checkout_tree` on `src/lib.rs` BOTH succeed, while `.git/index.lock`
        // remains held so `live_idx.write()` fails.
        std::fs::rename(&quarantined_blob_path, &loose_blob_path).unwrap();
        std::fs::remove_dir_all(live_dir.path().join("src/added.rs")).unwrap();
        std::fs::write(
            live_dir.path().join("src/lib.rs"),
            b"pub fn v() -> i32 { 999 }\n",
        )
        .unwrap();
        std::fs::write(
            live_dir.path().join("src/added.rs"),
            b"pub fn winner_only() {}\n",
        )
        .unwrap();

        let idx_only_err = rollback_live_merge_after_ref_failure(
            &live_repo,
            live_dir.path(),
            &base_commit,
            &base_tree,
            &[PathBuf::from("src/lib.rs")],
            &[PathBuf::from("src/added.rs")],
            git2::Error::from_str("simulated ref lock failure"),
        );
        let idx_msg = idx_only_err.to_string();
        assert_eq!(
            std::fs::read_to_string(live_dir.path().join("src/lib.rs")).unwrap(),
            "pub fn v() -> i32 { 1 }\n",
            "worktree bytes must be restored to base commit"
        );
        assert!(
            !live_dir.path().join("src/added.rs").exists(),
            "added winner file must be removed from worktree"
        );
        assert!(
            idx_msg.contains("simulated ref lock failure")
                && idx_msg.contains("worktree bytes restored, but git index sync failed:")
                && idx_msg.contains("writing live index failed"),
            "index-only failure must report restored worktree bytes + git index sync failure: {idx_msg}"
        );
        assert!(
            !idx_msg.contains("worktree still holds winner bytes"),
            "must NOT claim worktree still holds winner bytes when file restoration succeeded: {idx_msg}"
        );
    }

    #[test]
    fn commit_staged_transitions_to_succeeded_and_lifecycle_helper_executes_real_git_merge() {
        assert_eq!(
            evaluate_lifecycle_transition_in_git_tempdir("running", "verified_and_compiled")
                .unwrap(),
            ApplyStatus::Staged
        );
        assert!(matches!(
            evaluate_lifecycle_transition_in_git_tempdir("running", "compile_failed").unwrap(),
            ApplyStatus::Rejected(_)
        ));
        assert!(matches!(
            evaluate_lifecycle_transition_in_git_tempdir("running", "diff_invalid").unwrap(),
            ApplyStatus::Rejected(_)
        ));
        assert_eq!(
            evaluate_lifecycle_transition_in_git_tempdir("running", "exit_nonzero").unwrap(),
            ApplyStatus::Failed
        );
        assert_eq!(
            evaluate_lifecycle_transition_in_git_tempdir("staged", "commit_digest_mismatch")
                .unwrap(),
            ApplyStatus::Staged
        );
        assert_eq!(
            evaluate_lifecycle_transition_in_git_tempdir("staged", "commit_digest_match").unwrap(),
            ApplyStatus::Succeeded
        );
        assert!(matches!(
            evaluate_lifecycle_transition_in_git_tempdir("rejected", "commit_digest_match")
                .unwrap(),
            ApplyStatus::Rejected(_)
        ));
    }

    #[tokio::test]
    async fn apply_queue_enforces_active_caps_fifo_terminal_eviction_and_worktree_cleanup() {
        let live_dir = tempfile::tempdir().unwrap();
        let live_repo = git2::Repository::init(live_dir.path()).unwrap();
        let sig = git2::Signature::now("test", "test@example.com").unwrap();
        std::fs::create_dir_all(live_dir.path().join("src")).unwrap();
        std::fs::write(live_dir.path().join("src/lib.rs"), b"pub fn x() {}\n").unwrap();
        let mut idx = live_repo.index().unwrap();
        idx.add_path(Path::new("src/lib.rs")).unwrap();
        idx.write().unwrap();
        let tree_id = idx.write_tree().unwrap();
        let tree = live_repo.find_tree(tree_id).unwrap();
        live_repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();

        let registry = new_registry();

        // 1. Concurrent active Running cap rejects a second stage_run with ApplyError::Busy
        //    before waiting on APPLY_LOCK.
        let staged1 = stage_run(
            "first run".to_string(),
            live_dir.path().to_path_buf(),
            registry.clone(),
        )
        .await
        .unwrap();
        let busy_err = stage_run(
            "second concurrent run".to_string(),
            live_dir.path().to_path_buf(),
            registry.clone(),
        )
        .await
        .expect_err("second running apply must be rejected as Busy");
        assert!(matches!(
            busy_err,
            ApplyError::Busy {
                active_runs: 1,
                max_active_runs: MAX_ACTIVE_RUNNING_APPLY_RUNS,
                ..
            }
        ));

        // 2. Terminal transition (`Rejected` / `Failed`) deterministically cleans up the shadow
        //    worktree on disk!
        let shadow1 = staged1.shadow_path.clone();
        assert!(shadow1.exists());
        drop(staged1.guard);
        let term_status = finalize_exit_with_cleanup(
            &registry,
            &staged1.id,
            Some(0),
            Some(RunVerification::Rejected("empty_diff".to_string())),
            live_dir.path(),
        )
        .await
        .unwrap();
        assert_eq!(term_status, ApplyStatus::Rejected("empty_diff".to_string()));
        assert!(
            !shadow1.exists(),
            "terminal apply run must clean up its shadow worktree deterministically"
        );
        assert!(get(&registry, &staged1.id)
            .await
            .unwrap()
            .shadow_path
            .is_none());
        assert_eq!(worktree_cleanup_error(&registry, &staged1.id), None);

        // 3. Honest reporting when terminal worktree cleanup fails (either git spawn error
        //    on a missing project_root OR residual non-directory path left behind on disk).
        let bogus_shadow_dir = tempfile::tempdir().unwrap();
        let bogus_shadow = bogus_shadow_dir.path().join("orphan_wt");
        std::fs::write(&bogus_shadow, b"residual non-dir blocking remove_dir_all").unwrap();
        let fail_id = "apply-cleanup-fail".to_string();
        record_run_inserted(&registry, &fail_id);
        registry.lock().await.insert(
            fail_id.clone(),
            ApplyRun {
                id: fail_id.clone(),
                prompt: "broken cleanup".to_string(),
                status: ApplyStatus::Running,
                output: String::new(),
                exit_code: None,
                shadow_path: Some(bogus_shadow.clone()),
                base_revision: None,
                diff: None,
            },
        );
        finalize_exit_with_cleanup(&registry, &fail_id, Some(1), None, live_dir.path())
            .await
            .unwrap();
        let fail_run = get(&registry, &fail_id).await.unwrap();
        assert_eq!(fail_run.status, ApplyStatus::Failed);
        assert!(
            fail_run.output.contains("[worktree_cleanup_failed]"),
            "failed worktree cleanup must be disclosed in run output: {}",
            fail_run.output
        );
        assert!(worktree_cleanup_error(&registry, &fail_id).is_some());

        // 4. Retention cap (`MAX_RETAINED_APPLY_RUNS = 128`) evicts oldest terminal runs FIFO
        //    while preserving non-terminal `Staged` runs!
        registry.lock().await.clear();
        let pinned_staged_id = "apply-pinned-staged".to_string();
        record_run_inserted(&registry, &pinned_staged_id);
        registry.lock().await.insert(
            pinned_staged_id.clone(),
            ApplyRun {
                id: pinned_staged_id.clone(),
                prompt: "staged run".to_string(),
                status: ApplyStatus::Staged,
                output: String::new(),
                exit_code: Some(0),
                shadow_path: None,
                base_revision: None,
                diff: None,
            },
        );
        for idx in 0..(MAX_RETAINED_APPLY_RUNS + 10) {
            let tid = format!("apply-term-{idx:04}");
            register_failed(&registry, &tid, "failed run", Some(live_dir.path())).await;
        }
        let runs = registry.lock().await;
        assert_eq!(runs.len(), MAX_RETAINED_APPLY_RUNS);
        assert!(
            runs.contains_key(&pinned_staged_id),
            "non-terminal Staged run must never be evicted by terminal overflow"
        );
        assert!(
            !runs.contains_key("apply-term-0000"),
            "oldest terminal entry must be evicted"
        );
        assert!(
            runs.contains_key(&format!("apply-term-{:04}", MAX_RETAINED_APPLY_RUNS + 9)),
            "newest terminal entry must be retained"
        );
    }
}
