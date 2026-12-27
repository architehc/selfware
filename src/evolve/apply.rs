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
//! Compile & test gate: a verified diff is NOT enough — before a run becomes
//! `Staged` (and before [`commit_staged`] merges any Cargo candidate), BOTH
//! `cargo check` AND `cargo test` must pass inside the shadow worktree (bounded
//! to 10 minutes, killed on timeout, environment sanitized). This makes build
//! and unit-test verification authoritative instead of a prompt-level request
//! the agent can ignore. A shadow that fails to compile is
//! `Rejected("compile_failed: …")` and a shadow whose tests fail is
//! `Rejected("test_failed: …")` with a capped output excerpt.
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
use tokio::io::AsyncReadExt;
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

const MAX_VERIFIED_TEST_DIGESTS: usize = 512;
static VERIFIED_TEST_DIGESTS: LazyLock<
    std::sync::Mutex<std::collections::VecDeque<(PathBuf, String)>>,
> = LazyLock::new(|| std::sync::Mutex::new(std::collections::VecDeque::new()));

fn canonical_or_raw_shadow(shadow_path: &Path) -> PathBuf {
    std::fs::canonicalize(shadow_path).unwrap_or_else(|_| shadow_path.to_path_buf())
}

fn record_verified_test_digest(shadow_path: &Path, digest: &str) {
    let key = (canonical_or_raw_shadow(shadow_path), digest.to_string());
    let mut queue = VERIFIED_TEST_DIGESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if queue.iter().any(|existing| existing == &key) {
        return;
    }
    if queue.len() >= MAX_VERIFIED_TEST_DIGESTS {
        queue.pop_front();
    }
    queue.push_back(key);
}

fn has_verified_test_digest(shadow_path: &Path, digest: &str) -> bool {
    let canon = canonical_or_raw_shadow(shadow_path);
    VERIFIED_TEST_DIGESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(p, d)| p == &canon && d == digest)
}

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
        let cut = output.ceil_char_boundary(output.len() - MAX_OUTPUT);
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
    /// The staged diff compiled cleanly (`cargo check` passed) but failed the
    /// test gate (`cargo test` in the shadow); carries a capped output excerpt.
    TestFailed(String),
    /// The killswitch is active, rejecting autonomous mutation.
    Killswitch(String),
}

impl std::fmt::Display for RejectReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RejectReason::OutOfScope(path) => write!(f, "diff_out_of_scope: {path}"),
            RejectReason::Empty => write!(f, "empty_diff"),
            RejectReason::CompileFailed(stderr) => write!(f, "compile_failed: {stderr}"),
            RejectReason::TestFailed(output) => write!(f, "test_failed: {output}"),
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

/// Snapshot `Cargo.lock` inside `shadow_path` before spawning `cargo check` or
/// `cargo test` so Cargo's own lockfile generation/refresh never dirties the
/// shadow worktree (which `verify_staged_diff` requires to touch only `src/`
/// and `docs/`). Never follows symlinks.
struct ShadowLockfileGuard {
    lockfile_path: PathBuf,
    existed_before: bool,
    prior_regular_bytes: Option<Vec<u8>>,
}

impl ShadowLockfileGuard {
    fn capture(shadow_path: &Path) -> Self {
        let lockfile_path = shadow_path.join("Cargo.lock");
        match std::fs::symlink_metadata(&lockfile_path) {
            Ok(meta) => {
                let prior_regular_bytes = if meta.file_type().is_file() {
                    std::fs::read(&lockfile_path).ok()
                } else {
                    None
                };
                Self {
                    lockfile_path,
                    existed_before: true,
                    prior_regular_bytes,
                }
            }
            Err(_) => Self {
                lockfile_path,
                existed_before: false,
                prior_regular_bytes: None,
            },
        }
    }
}

impl Drop for ShadowLockfileGuard {
    fn drop(&mut self) {
        if !self.existed_before {
            if std::fs::symlink_metadata(&self.lockfile_path).is_ok_and(|m| m.file_type().is_file())
            {
                let _ = std::fs::remove_file(&self.lockfile_path);
            }
        } else if let Some(ref bytes) = self.prior_regular_bytes {
            if std::fs::symlink_metadata(&self.lockfile_path).is_ok_and(|m| m.file_type().is_file())
                && std::fs::read(&self.lockfile_path).ok().as_ref() != Some(bytes)
            {
                let _ = std::fs::write(&self.lockfile_path, bytes);
            }
        }
    }
}

fn finalize_shadow_gate_guard(
    gate_label: &str,
    pg_guard: &mut crate::tools::process_guard::ProcessGroupGuard,
) -> std::result::Result<(), CompileGate> {
    if pg_guard.has_active_job_processes_after_grace(std::time::Duration::from_millis(150)) {
        let _ = pg_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
        pg_guard.kill();
        return Err(CompileGate::Unavailable(format!(
            "{gate_label} left lingering descendant processes or unverified job accounting after exit; process tree terminated"
        )));
    }
    pg_guard.disarm();
    Ok(())
}

fn finalize_staged_apply_guard(
    pg_guard: &mut crate::tools::process_guard::ProcessGroupGuard,
    aborted_before_disarm: bool,
) -> bool {
    if aborted_before_disarm {
        pg_guard.kill();
        return false;
    }
    if pg_guard.has_active_job_processes_after_grace(std::time::Duration::from_millis(150)) {
        let _ = pg_guard.kill_and_wait_bounded(std::time::Duration::from_secs(1));
        pg_guard.kill();
        return true;
    }
    pg_guard.disarm();
    false
}

/// Authoritative compile gate: run `cargo check` inside the shadow worktree
/// with a sanitized environment, bounded to [`CARGO_CHECK_TIMEOUT`], before
/// running [`cargo_test_shadow`].
///
/// `CARGO_TARGET_DIR` points at the live checkout's `target/` so the check is
/// incremental (warm cache) and no `target/` directory is created inside the
/// shadow — build artifacts there would change the staged digest the commit
/// step re-verifies.
async fn cargo_check_shadow(shadow_path: &Path, project_root: &Path) -> CompileGate {
    let _lockfile_guard = ShadowLockfileGuard::capture(shadow_path);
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
    let mut pg_guard =
        match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
            Ok(guard) => guard,
            Err(e) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                return CompileGate::Unavailable(format!(
                    "compile gate failed process containment setup: {e}"
                ));
            }
        };
    let wait_fut = tokio::time::timeout(
        CARGO_CHECK_TIMEOUT,
        crate::tools::process_guard::wait_with_output_without_reaping(&mut child),
    );
    tokio::pin!(wait_fut);
    let wait_res = loop {
        if crate::is_shutdown_requested() {
            pg_guard.kill();
            return CompileGate::Unavailable(
                "compile gate aborted: shutdown requested".to_string(),
            );
        }
        tokio::select! {
            res = &mut wait_fut => break res,
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
        }
    };
    match wait_res {
        Ok(Ok(output)) => {
            if let Err(gate_err) = finalize_shadow_gate_guard("compile gate", &mut pg_guard) {
                return gate_err;
            }
            if output.status.success() {
                CompileGate::Passed
            } else {
                let raw_stderr = String::from_utf8_lossy(&output.stderr);
                let redacted = redact_stream_segment(&raw_stderr, true);
                let stderr: String = redacted.chars().take(MAX_COMPILE_STDERR).collect();
                CompileGate::Failed(RejectReason::CompileFailed(stderr))
            }
        }
        Ok(Err(e)) => {
            pg_guard.kill();
            CompileGate::Unavailable(format!("compile gate cargo wait failed: {e}"))
        }
        Err(_) => {
            pg_guard.kill();
            CompileGate::Unavailable(format!(
                "compile gate timed out after {}s (cargo killed)",
                CARGO_CHECK_TIMEOUT.as_secs()
            ))
        }
    }
}

/// Authoritative test gate: run `cargo test` inside the shadow worktree with a
/// sanitized environment, bounded to [`CARGO_CHECK_TIMEOUT`].
///
/// Runs unit tests for all crate targets present under `src/` (`--lib` and/or
/// `--bins`, falling back to default Cargo test targets if neither standard
/// layout path exists) while pointing `CARGO_TARGET_DIR` at `project_root/target`
/// so build artifacts never dirty the shadow worktree.
async fn cargo_test_shadow(shadow_path: &Path, project_root: &Path) -> CompileGate {
    let _lockfile_guard = ShadowLockfileGuard::capture(shadow_path);
    let mut cmd = Command::new(crate::tools::cargo::cargo_program());
    crate::safety::process_env::sanitize_command_env(&mut cmd);
    crate::safety::process_env::pin_rustup_toolchain(&mut cmd);
    cmd.arg("test");
    let has_lib = shadow_path.join("src/lib.rs").is_file();
    let has_bin = shadow_path.join("src/main.rs").is_file();
    if has_lib {
        cmd.arg("--lib");
    }
    if has_bin {
        cmd.arg("--bins");
    }
    cmd.current_dir(shadow_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("CARGO_TARGET_DIR", project_root.join("target"));
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            return CompileGate::Unavailable(format!("test gate failed to spawn cargo test: {e}"));
        }
    };
    let mut pg_guard =
        match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(&mut child) {
            Ok(guard) => guard,
            Err(e) => {
                let _ = child.kill().await;
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
                return CompileGate::Unavailable(format!(
                    "test gate failed process containment setup: {e}"
                ));
            }
        };
    let wait_fut = tokio::time::timeout(
        CARGO_CHECK_TIMEOUT,
        crate::tools::process_guard::wait_with_output_without_reaping(&mut child),
    );
    tokio::pin!(wait_fut);
    let wait_res = loop {
        if crate::is_shutdown_requested() {
            pg_guard.kill();
            return CompileGate::Unavailable("test gate aborted: shutdown requested".to_string());
        }
        tokio::select! {
            res = &mut wait_fut => break res,
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
        }
    };
    match wait_res {
        Ok(Ok(output)) => {
            if let Err(gate_err) = finalize_shadow_gate_guard("test gate", &mut pg_guard) {
                return gate_err;
            }
            if output.status.success() {
                CompileGate::Passed
            } else {
                let raw_stdout = String::from_utf8_lossy(&output.stdout);
                let raw_stderr = String::from_utf8_lossy(&output.stderr);
                let combined = if raw_stdout.trim().is_empty() {
                    raw_stderr.into_owned()
                } else if raw_stderr.trim().is_empty() {
                    raw_stdout.into_owned()
                } else {
                    format!("{}\n{}", raw_stdout.trim_end(), raw_stderr.trim_start())
                };
                let redacted = redact_stream_segment(&combined, true);
                let excerpt: String = redacted.chars().take(MAX_COMPILE_STDERR).collect();
                CompileGate::Failed(RejectReason::TestFailed(excerpt))
            }
        }
        Ok(Err(e)) => {
            pg_guard.kill();
            CompileGate::Unavailable(format!("test gate cargo wait failed: {e}"))
        }
        Err(_) => {
            pg_guard.kill();
            CompileGate::Unavailable(format!(
                "test gate timed out after {}s (cargo test killed)",
                CARGO_CHECK_TIMEOUT.as_secs()
            ))
        }
    }
}

async fn verify_shadow_compile_and_tests(shadow_path: &Path, project_root: &Path) -> CompileGate {
    match cargo_check_shadow(shadow_path, project_root).await {
        CompileGate::Passed => cargo_test_shadow(shadow_path, project_root).await,
        other => other,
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
/// the authoritative compile + test gate (`cargo check` + `cargo test`).
/// Separated from the exit watcher so tests can drive it directly (spawning the
/// agent subprocess is not test-viable).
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
            let gate = verify_shadow_compile_and_tests(shadow_path, project_root).await;
            if matches!(gate, CompileGate::Passed) {
                record_verified_test_digest(shadow_path, &diff.digest);
            }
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

    let mut pg_guard = match crate::tools::process_guard::ProcessGroupGuard::try_from_tokio_child(
        &mut child,
    ) {
        Ok(guard) => guard,
        Err(e) => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), child.wait()).await;
            let cleanup_err = cleanup_terminal_shadow(&project_root, &staged.shadow_path);
            if let Some(run) = registry.lock().await.get_mut(&id) {
                run.status = ApplyStatus::Failed;
                match &cleanup_err {
                    None => run.shadow_path = None,
                    Some(msg) => {
                        tracing::warn!(run_id = %id, error = %msg, "failed to clean up apply shadow after containment failure");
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
        let lingering_descendants =
            finalize_staged_apply_guard(&mut pg_guard, timed_out || wait_failed || drain_timed_out);
        if lingering_descendants {
            tracing::warn!(
                "staged apply run {rid}: child left lingering descendant processes or unverified job accounting; terminated process tree"
            );
            if let Some(run) = reg.lock().await.get_mut(&rid) {
                run.output.push_str(
                    "\n[process_containment_failed] child left lingering descendant processes or unverified job accounting after exit; process tree terminated\n",
                );
                cap_run_output(&mut run.output);
            }
        }
        let code = if timed_out || wait_failed || drain_timed_out || lingering_descendants {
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

/// Fixed-size read chunk for `pump_pipe` so newline-free single-line streams
/// never buffer unbounded memory before [`cap_run_output`] truncates.
const PIPE_READ_CHUNK_BYTES: usize = 8 * 1024;

fn split_utf8_chunk(buf: &[u8], eof: bool) -> (String, Vec<u8>) {
    if eof || buf.is_empty() {
        return (String::from_utf8_lossy(buf).into_owned(), Vec::new());
    }
    match std::str::from_utf8(buf) {
        Ok(valid) => (valid.to_string(), Vec::new()),
        Err(err) if err.error_len().is_none() => {
            let valid_end = err.valid_up_to();
            let prefix = std::str::from_utf8(&buf[..valid_end]).unwrap_or_default();
            (prefix.to_string(), buf[valid_end..].to_vec())
        }
        Err(_) => {
            let tail_check_start = buf.len().saturating_sub(3);
            let mut hold_from = buf.len();
            for idx in tail_check_start..buf.len() {
                if let Err(te) = std::str::from_utf8(&buf[idx..]) {
                    if te.error_len().is_none() && te.valid_up_to() == 0 {
                        hold_from = idx;
                        break;
                    }
                }
            }
            (
                String::from_utf8_lossy(&buf[..hold_from]).into_owned(),
                buf[hold_from..].to_vec(),
            )
        }
    }
}

/// Normal sliding raw carry window retained across `PIPE_READ_CHUNK_BYTES` (8 KiB)
/// reads so multi-KiB credentials (JWTs, Bearer headers, URLs, JSON secrets, PEM
/// blocks) straddling chunk boundaries are never prematurely split.
const STREAMING_REDACT_CARRY_BYTES: usize = 32 * 1024;

/// Maximum raw bytes buffered for an open `-----BEGIN ...-----` armored/PEM block
/// before fail-closed replacing the unterminated block with `[REDACTED_PEM_BLOCK]`.
const MAX_PEM_CARRY_BYTES: usize = 64 * 1024;

/// Maximum raw bytes buffered for a single uninterrupted continuous secret token
/// starting at byte 0 of `raw_carry` before fail-closed redacting and discarding
/// continuation token characters until the next delimiter.
const MAX_SINGLE_SECRET_CARRY_BYTES: usize = 128 * 1024;

const REDACTED_PEM_BLOCK: &str = "[REDACTED_PEM_BLOCK]";
const REDACTED_URL_USERINFO: &str = "[REDACTED_URL_USERINFO]";

static PEM_BEGIN_HEADER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"-----BEGIN ([A-Za-z0-9 _-]{0,64})-----")
        .size_limit(1 << 16)
        .build()
        .expect("valid PEM BEGIN header regex")
});

static PEM_END_HEADER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"-----END ([A-Za-z0-9 _-]{0,64})-----")
        .size_limit(1 << 16)
        .build()
        .expect("valid PEM END header regex")
});

static PEM_TRUNCATED_TAIL_HEADER_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"-----BEGIN [A-Za-z0-9 _-]{0,64}\z")
        .size_limit(1 << 16)
        .build()
        .expect("valid truncated PEM BEGIN regex")
});

static JWT_MULTI_SEGMENT_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(
        r"eyJ[A-Za-z0-9_-]{8,}(?:(?:\.[A-Za-z0-9_-]{8,}){1,4}|(?:\.[A-Za-z0-9_-]*){1,3}\.[A-Za-z0-9_-]{8,})",
    )
    .size_limit(1 << 20)
    .build()
    .expect("valid multi-segment JWT regex")
});

static JWT_OPEN_TAIL_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(r"eyJ[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*){1,4}\z")
        .size_limit(1 << 20)
        .build()
        .expect("valid open-tail JWT regex")
});

static QUOTED_KV_CANDIDATE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(
        r#"(^|[^A-Za-z0-9_.'"=-])((?:"([A-Za-z0-9_.-]+)"|'([A-Za-z0-9_.-]+)'|([A-Za-z0-9_.-]+))\s*[:=]\s*)("(?:\\.|[^"\\\r\n]){6,}"|'(?:\\.|[^'\\\r\n]){6,}')"#,
    )
    .size_limit(1 << 20)
    .build()
    .expect("valid quoted kv candidate regex")
});

static UNCLOSED_TAIL_CANDIDATE_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::RegexBuilder::new(
        r#"(?:(^|[^A-Za-z0-9_.'"=-])((?:"([A-Za-z0-9_.-]+)"|'([A-Za-z0-9_.-]+)'|([A-Za-z0-9_.-]+))\s*[:=]\s*)(?:"(?:\\.|[^"\\\r\n]){8,}\\?|'(?:\\.|[^'\\\r\n]){8,}\\?|[A-Za-z0-9+/=._~%-]{16,})|(^|\s)(--?([A-Za-z0-9][A-Za-z0-9_-]*)\s+)(?:"(?:\\.|[^"\\\r\n]){8,}\\?|'(?:\\.|[^'\\\r\n]){8,}\\?|[A-Za-z0-9+/=._~%-]{16,})|(://[^/\s:@]+:)[A-Za-z0-9+/=._~%-]{16,})\z"#,
    )
    .size_limit(1 << 20)
    .build()
    .expect("valid unclosed tail candidate regex")
});

/// Token-boundary sensitive key classifier (`A-P2-19`): delegates to
/// [`crate::safety::redact::is_sensitive_subtree_key`] while excluding boolean
/// flag suffixes so benign keys (`"author"`, `"tokenizer"`, `"session_id"`,
/// `"bypass"`, `"token_count"`, `"auth_enabled"`, `"token_valid"`) never match.
fn is_apply_sensitive_kv_key(key: &str) -> bool {
    let trimmed = key.trim().trim_matches(|c| c == '"' || c == '\'');
    if trimmed.is_empty() {
        return false;
    }
    let last_seg = trimmed
        .rsplit(|c: char| !c.is_ascii_alphanumeric())
        .find(|seg| !seg.is_empty())
        .unwrap_or(trimmed);
    if matches!(
        last_seg.to_ascii_lowercase().as_str(),
        "enabled"
            | "disabled"
            | "valid"
            | "invalid"
            | "required"
            | "supported"
            | "present"
            | "active"
            | "configured"
            | "estimated"
    ) {
        return false;
    }
    crate::safety::redact::is_sensitive_subtree_key(trimmed)
}

fn is_non_secret_boolean_or_null_scalar(raw_val: &str) -> bool {
    let t = raw_val.trim();
    t.eq_ignore_ascii_case("true")
        || t.eq_ignore_ascii_case("false")
        || t.eq_ignore_ascii_case("null")
}

fn normalize_pem_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_uppercase()
}

fn is_sensitive_pem_label(label: &str) -> bool {
    let upper = normalize_pem_label(label);
    if upper.is_empty() {
        return true;
    }
    if upper == "OPENSSH PUBLIC KEY" {
        return false;
    }
    if [
        "PRIVATE",
        "SECRET",
        "AGE-SECRET",
        "PGP PRIVATE",
        "TOKEN",
        "OPENSSH",
        "ENCRYPTED",
    ]
    .iter()
    .any(|kw| upper.contains(kw))
    {
        return true;
    }
    if upper == "PUBLIC KEY" || upper.ends_with(" PUBLIC KEY") || upper == "PGP PUBLIC KEY BLOCK" {
        return false;
    }
    ["KEY", "PGP", "RSA", "EC", "DSA", "AGE"]
        .iter()
        .any(|kw| upper.contains(kw))
}

enum PemPairScan {
    /// Found `-----END <SAME_LABEL>-----` before any subsequent `-----BEGIN ...-----`.
    Closed { rel_end: usize },
    /// Another complete `-----BEGIN ...-----` header started before any matching `END`.
    InterruptedByNextBegin { rel_next_begin: usize },
    /// Neither a matching `END` nor another complete `BEGIN` appeared yet.
    Open,
}

fn scan_matching_pem_end_before_next_begin(
    after_begin: &str,
    expected_norm_label: &str,
) -> PemPairScan {
    let next_complete_begin = PEM_BEGIN_HEADER_RE.find(after_begin).map(|m| m.start());
    let next_any_begin = next_complete_begin.or_else(|| {
        PEM_TRUNCATED_TAIL_HEADER_RE
            .find(after_begin)
            .map(|m| m.start())
    });
    let search_limit = next_any_begin.unwrap_or(after_begin.len());
    let search_slice = &after_begin[..search_limit];

    for end_caps in PEM_END_HEADER_RE.captures_iter(search_slice) {
        let full_end = end_caps.get(0).expect("group 0");
        let end_label = end_caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if normalize_pem_label(end_label) == expected_norm_label {
            return PemPairScan::Closed {
                rel_end: full_end.end(),
            };
        }
    }

    if let Some(nb) = next_complete_begin {
        PemPairScan::InterruptedByNextBegin { rel_next_begin: nb }
    } else {
        PemPairScan::Open
    }
}

fn advance_past_header_line(text: &str, header_end: usize) -> usize {
    let rest = &text[header_end..];
    if let Some(after_crlf) = rest.strip_prefix("\r\n") {
        text.len() - after_crlf.len()
    } else if let Some(after_lf) = rest.strip_prefix('\n') {
        text.len() - after_lf.len()
    } else {
        header_end
    }
}

#[derive(Debug, Clone)]
enum OpenPemInfo {
    ActiveHeader {
        begin_start: usize,
        begin_end: usize,
        normalized_label: String,
    },
    TruncatedHeader {
        begin_start: usize,
    },
}

impl OpenPemInfo {
    fn begin_start(&self) -> usize {
        match self {
            Self::ActiveHeader { begin_start, .. } | Self::TruncatedHeader { begin_start } => {
                *begin_start
            }
        }
    }
}

/// Return information on the first sensitive `-----BEGIN ...-----` block in `text`
/// that has no matching `-----END <SAME_LABEL>-----` before any next `-----BEGIN`
/// (including a partial trailing `-----BEGIN ...` header whose closing `-----` has not arrived yet).
fn find_open_pem_info(text: &str) -> Option<OpenPemInfo> {
    if !text.contains("-----BEGIN") {
        return None;
    }
    let mut cursor = 0;
    while cursor < text.len() {
        let Some(caps) = PEM_BEGIN_HEADER_RE.captures(&text[cursor..]) else {
            if let Some(trunc_match) = PEM_TRUNCATED_TAIL_HEADER_RE.find(&text[cursor..]) {
                return Some(OpenPemInfo::TruncatedHeader {
                    begin_start: cursor + trunc_match.start(),
                });
            }
            return None;
        };
        let full_begin = caps.get(0).expect("group 0");
        let raw_label = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let norm_label = normalize_pem_label(raw_label);
        let b_start = cursor + full_begin.start();
        let b_end = cursor + full_begin.end();
        let sensitive = is_sensitive_pem_label(&norm_label);

        match scan_matching_pem_end_before_next_begin(&text[b_end..], &norm_label) {
            PemPairScan::Closed { rel_end } => {
                cursor = b_end + rel_end;
            }
            PemPairScan::InterruptedByNextBegin { rel_next_begin } => {
                if sensitive {
                    cursor = b_end + rel_next_begin;
                } else {
                    cursor = advance_past_header_line(text, b_end);
                }
            }
            PemPairScan::Open => {
                if sensitive {
                    return Some(OpenPemInfo::ActiveHeader {
                        begin_start: b_start,
                        begin_end: b_end,
                        normalized_label: norm_label,
                    });
                }
                cursor = advance_past_header_line(text, b_end);
            }
        }
    }
    None
}

fn find_unclosed_sensitive_value_start(text: &str) -> Option<usize> {
    let caps = UNCLOSED_TAIL_CANDIDATE_RE.captures(text)?;
    let full = caps.get(0)?;
    if let Some(kv_lead) = caps.get(1) {
        let key = caps
            .get(3)
            .or_else(|| caps.get(4))
            .or_else(|| caps.get(5))
            .map(|m| m.as_str())
            .unwrap_or("");
        if !is_apply_sensitive_kv_key(key) {
            return None;
        }
        return Some(full.start() + kv_lead.len());
    }
    if let Some(flag_lead) = caps.get(6) {
        let flag_key = caps.get(8).map(|m| m.as_str()).unwrap_or("");
        if !is_apply_sensitive_kv_key(flag_key) {
            return None;
        }
        return Some(full.start() + flag_lead.len());
    }
    if caps.get(9).is_some() {
        return Some(full.start());
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UnfinishedUrlAuthority {
    scheme_start: usize,
    scheme_end: usize,
    has_colon: bool,
}

fn is_url_token_terminator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')
}

fn is_host_port_authority_without_at(after_sep: &str) -> bool {
    if after_sep.contains('@') {
        return false;
    }
    if let Some(rest_ipv6) = after_sep.strip_prefix('[') {
        return match rest_ipv6.split_once(']') {
            Some((_ipv6, "")) => true,
            Some((_ipv6, port_s)) => port_s.strip_prefix(':').is_some_and(|p| {
                (1..=5).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())
            }),
            None => true,
        };
    }
    if let Some((host_s, port_s)) = after_sep.split_once(':') {
        !host_s.is_empty()
            && !port_s.contains(':')
            && (1..=5).contains(&port_s.len())
            && port_s.bytes().all(|b| b.is_ascii_digit())
    } else {
        false
    }
}

/// Detect any trailing unfinished URL token starting with `[A-Za-z][A-Za-z0-9+.-]*://` (`P0 #5a`, `P0-G`).
///
/// - Restricts `token_floor` terminators to whitespace and `"'<>`` (matching `collect_url_userinfo_spans`).
/// - Allows `/`, `?`, `#`, `[`, `]`, `)` inside an unfinished password after `scheme://user:` when
///   a userinfo colon precedes the first `/`/`?`/`#` and no `@host` has closed into path/query/fragment yet.
/// - When `at_eof` is `true`, treats `scheme://host:port` (1–5 ASCII digits after single `:` with no `@`,
///   or IPv6 host literals) as `has_colon = false` so `http://127.0.0.1:3000` is not rewritten at EOF.
fn find_unfinished_url_authority_ext(text: &str, at_eof: bool) -> Option<UnfinishedUrlAuthority> {
    if !text.contains("://") {
        return None;
    }
    let token_floor = text.rfind(is_url_token_terminator).map_or(0, |idx| {
        idx + text[idx..].chars().next().map_or(1, char::len_utf8)
    });
    let tail = &text[token_floor..];

    let mut search_from = 0usize;
    let mut candidate: Option<UnfinishedUrlAuthority> = None;
    while let Some(rel_in_slice) = tail[search_from..].find("://") {
        let rel_sep = search_from + rel_in_slice;
        search_from = rel_sep + 3;

        let before_sep = &tail.as_bytes()[..rel_sep];
        let mut scheme_rel_start = rel_sep;
        while scheme_rel_start > 0 {
            let b = before_sep[scheme_rel_start - 1];
            if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
                scheme_rel_start -= 1;
            } else {
                break;
            }
        }
        while scheme_rel_start < rel_sep && !before_sep[scheme_rel_start].is_ascii_alphabetic() {
            scheme_rel_start += 1;
        }
        if scheme_rel_start >= rel_sep {
            continue;
        }

        let after_sep = &tail[rel_sep + 3..];
        let first_delim = after_sep.find(['/', '?', '#']);
        let before_delim = &after_sep[..first_delim.unwrap_or(after_sep.len())];
        let user_colon = if before_delim.starts_with('[') {
            None
        } else {
            before_delim.find(':')
        };

        if let Some(colon_idx) = user_colon {
            let after_colon_before_delim = &before_delim[colon_idx + 1..];
            let port_with_path = first_delim.is_some()
                && !before_delim.contains('@')
                && (1..=5).contains(&after_colon_before_delim.len())
                && after_colon_before_delim.bytes().all(|b| b.is_ascii_digit());
            if port_with_path {
                continue;
            }

            let at_host_closed = after_sep[colon_idx + 1..].rfind('@').is_some_and(|rel_at| {
                let after_at = &after_sep[colon_idx + 1 + rel_at + 1..];
                after_at
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '[')
                    && after_at.contains(['/', '?', '#', ')', ']'])
            });
            if at_host_closed {
                continue;
            }

            let has_colon = !(at_eof && is_host_port_authority_without_at(after_sep));
            return Some(UnfinishedUrlAuthority {
                scheme_start: token_floor + scheme_rel_start,
                scheme_end: token_floor + rel_sep,
                has_colon,
            });
        } else {
            if first_delim.is_some() {
                continue;
            }
            if !before_delim.starts_with('[') && after_sep.contains([')', ']']) {
                continue;
            }
            candidate = Some(UnfinishedUrlAuthority {
                scheme_start: token_floor + scheme_rel_start,
                scheme_end: token_floor + rel_sep,
                has_colon: false,
            });
        }
    }

    candidate
}

fn find_unfinished_url_authority(text: &str) -> Option<UnfinishedUrlAuthority> {
    find_unfinished_url_authority_ext(text, false)
}

fn find_oversized_pem_resume_offset(tail: &str, expected_norm_label: &str) -> Option<usize> {
    let next_begin = PEM_BEGIN_HEADER_RE.find(tail);
    let end_search_limit = next_begin.map_or(tail.len(), |m| m.start());
    for end_caps in PEM_END_HEADER_RE.captures_iter(&tail[..end_search_limit]) {
        let full_end = end_caps.get(0).expect("group 0");
        let end_label = end_caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if expected_norm_label.is_empty() || normalize_pem_label(end_label) == expected_norm_label {
            return Some(full_end.end());
        }
    }
    next_begin.map(|m| m.start())
}

/// Redact a buffered stream segment. When `finalize_unterminated` is `true`
/// (EOF or carry-cap overflow), any unterminated sensitive `-----BEGIN ...` block
/// or unclosed sensitive key/assignment value is replaced fail-closed so truncated
/// secret bodies can never leak.
fn redact_stream_segment(text: &str, finalize_unterminated: bool) -> String {
    if text.is_empty() {
        return String::new();
    }

    let pem_scrubbed: std::borrow::Cow<'_, str> = if text.contains("-----BEGIN") {
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        while cursor < text.len() {
            let Some(caps) = PEM_BEGIN_HEADER_RE.captures(&text[cursor..]) else {
                if finalize_unterminated {
                    if let Some(trunc_match) = PEM_TRUNCATED_TAIL_HEADER_RE.find(&text[cursor..]) {
                        out.push_str(&text[cursor..cursor + trunc_match.start()]);
                        out.push_str(REDACTED_PEM_BLOCK);
                        cursor = text.len();
                        break;
                    }
                }
                out.push_str(&text[cursor..]);
                break;
            };
            let full_begin = caps.get(0).expect("group 0");
            let label = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let norm_label = normalize_pem_label(label);
            let sensitive = is_sensitive_pem_label(&norm_label);
            let b_start = cursor + full_begin.start();
            let b_end = cursor + full_begin.end();
            out.push_str(&text[cursor..b_start]);

            match scan_matching_pem_end_before_next_begin(&text[b_end..], &norm_label) {
                PemPairScan::Closed { rel_end } => {
                    let block_end = b_end + rel_end;
                    if sensitive {
                        out.push_str("private_key=[REDACTED]");
                    } else {
                        out.push_str(&text[b_start..block_end]);
                    }
                    cursor = block_end;
                }
                PemPairScan::InterruptedByNextBegin { rel_next_begin } => {
                    if sensitive {
                        let next_begin_pos = b_end + rel_next_begin;
                        out.push_str(REDACTED_PEM_BLOCK);
                        if text[b_end..next_begin_pos].ends_with('\n') {
                            out.push('\n');
                        }
                        cursor = next_begin_pos;
                    } else {
                        let line_end = advance_past_header_line(text, b_end);
                        out.push_str(&text[b_start..line_end]);
                        cursor = line_end;
                    }
                }
                PemPairScan::Open => {
                    if sensitive {
                        if finalize_unterminated {
                            out.push_str(REDACTED_PEM_BLOCK);
                        } else {
                            out.push_str(&text[b_start..]);
                        }
                        cursor = text.len();
                        break;
                    } else {
                        let line_end = advance_past_header_line(text, b_end);
                        out.push_str(&text[b_start..line_end]);
                        cursor = line_end;
                    }
                }
            }
        }
        let _ = cursor;
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(text)
    };

    // Run multi-segment JWT/JWE redaction (2..=5 segments) BEFORE `redact_secrets`
    // so `jwt_partial` never strips only the `eyJ...` header while leaving
    // `.<payload>.<signature>` in plaintext.
    let mut pre_scrubbed: std::borrow::Cow<'_, str> = pem_scrubbed;
    if pre_scrubbed.contains("eyJ") {
        if JWT_MULTI_SEGMENT_RE.is_match(&pre_scrubbed) {
            pre_scrubbed = std::borrow::Cow::Owned(
                JWT_MULTI_SEGMENT_RE
                    .replace_all(&pre_scrubbed, "jwt=[REDACTED]")
                    .into_owned(),
            );
        }
        if !finalize_unterminated
            && pre_scrubbed.contains("eyJ")
            && JWT_OPEN_TAIL_RE.is_match(&pre_scrubbed)
        {
            pre_scrubbed = std::borrow::Cow::Owned(
                JWT_OPEN_TAIL_RE
                    .replace_all(&pre_scrubbed, "jwt=[REDACTED]")
                    .into_owned(),
            );
        }
    }

    if finalize_unterminated {
        if let Some(unfinished_url) = find_unfinished_url_authority_ext(&pre_scrubbed, true) {
            if unfinished_url.has_colon {
                let mut rewritten = String::with_capacity(
                    unfinished_url.scheme_start + 12 + REDACTED_URL_USERINFO.len(),
                );
                rewritten.push_str(&pre_scrubbed[..unfinished_url.scheme_end]);
                rewritten.push_str("://");
                rewritten.push_str(REDACTED_URL_USERINFO);
                pre_scrubbed = std::borrow::Cow::Owned(rewritten);
            }
        }
    }

    // Scrub quoted sensitive KV pairs (`"api_secret":"..."`, `password="..."`)
    // BEFORE `redact_secrets` so JSON/TOML structure and quotes stay intact
    // (`"api_secret":"[REDACTED]"` instead of bare `password=[REDACTED]`).
    if QUOTED_KV_CANDIDATE_RE.is_match(&pre_scrubbed) {
        pre_scrubbed = std::borrow::Cow::Owned(
            QUOTED_KV_CANDIDATE_RE
                .replace_all(&pre_scrubbed, |caps: &regex::Captures<'_>| {
                    let key = caps
                        .get(3)
                        .or_else(|| caps.get(4))
                        .or_else(|| caps.get(5))
                        .map(|m| m.as_str())
                        .unwrap_or("");
                    if !is_apply_sensitive_kv_key(key) {
                        return caps[0].to_string();
                    }
                    let quoted = &caps[6];
                    let inner = &quoted[1..quoted.len() - 1];
                    if is_non_secret_boolean_or_null_scalar(inner)
                        || crate::safety::redact::is_already_redacted_marker_value(inner)
                    {
                        return caps[0].to_string();
                    }
                    let q = if quoted.starts_with('\'') { '\'' } else { '"' };
                    format!("{}{}{q}[REDACTED]{q}", &caps[1], &caps[2])
                })
                .into_owned(),
        );
    }
    let mut redacted = crate::safety::redact::redact_secrets(&pre_scrubbed).into_owned();
    if finalize_unterminated && UNCLOSED_TAIL_CANDIDATE_RE.is_match(&redacted) {
        redacted = UNCLOSED_TAIL_CANDIDATE_RE
            .replace_all(&redacted, |caps: &regex::Captures<'_>| {
                let (lead, prefix) = if let Some(kv_prefix) = caps.get(2) {
                    let key = caps
                        .get(3)
                        .or_else(|| caps.get(4))
                        .or_else(|| caps.get(5))
                        .map(|m| m.as_str())
                        .unwrap_or("");
                    if !is_apply_sensitive_kv_key(key) {
                        return caps[0].to_string();
                    }
                    (
                        caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                        kv_prefix.as_str(),
                    )
                } else if let Some(flag_prefix) = caps.get(7) {
                    let flag_key = caps.get(8).map(|m| m.as_str()).unwrap_or("");
                    if !is_apply_sensitive_kv_key(flag_key) {
                        return caps[0].to_string();
                    }
                    (
                        caps.get(6).map(|m| m.as_str()).unwrap_or(""),
                        flag_prefix.as_str(),
                    )
                } else if let Some(url_prefix) = caps.get(9) {
                    ("", url_prefix.as_str())
                } else {
                    return caps[0].to_string();
                };
                let rest = &caps[0][lead.len() + prefix.len()..];
                let inner = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
                if is_non_secret_boolean_or_null_scalar(inner)
                    || inner.starts_with("[REDACTED")
                    || crate::safety::redact::is_already_redacted_marker_value(inner)
                {
                    return caps[0].to_string();
                }
                if let Some(first) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                    format!("{lead}{prefix}{first}[REDACTED]")
                } else {
                    format!("{lead}{prefix}[REDACTED]")
                }
            })
            .into_owned();
    }
    redacted
}

fn preferred_benign_boundary(text: &str, max_cut: usize) -> usize {
    let prefix = &text[..max_cut];
    if let Some(nl) = prefix.rfind('\n') {
        if nl + 1 > 0 {
            return nl + 1;
        }
    }
    if let Some(ws) = prefix.rfind([' ', '\t', '\r']) {
        if ws + 1 > 0 {
            return ws + 1;
        }
    }
    max_cut
}

fn push_unique_candidate(cands: &mut Vec<usize>, pos: usize, upper: usize) {
    if pos > 0 && pos <= upper && !cands.contains(&pos) {
        cands.push(pos);
    }
}

/// Per-stream stateful redactor for `pump_pipe`.
///
/// Retains an unredacted sliding `raw_carry` window (`>= 32 KiB`, expanding up
/// to `64 KiB` while an open `-----BEGIN ...-----` block is in flight) and only
/// commits prefixes into `ApplyRun::output` at split offsets proven to commute
/// with full-window redaction (`redact(left) + redact(right) == redact(whole)`).
/// Each pipe (`stdout` and `stderr`) owns a separate `StreamingOutputRedactor`
/// so interleaved writes never split a single stream's credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum OversizedTokenDiscardMode {
    #[default]
    UntilDelimiter,
    UntilClosingQuote {
        quote: char,
        escaped: bool,
    },
}

fn detect_unclosed_quote_at_tail(text: &str) -> Option<(char, bool)> {
    let scan_start = find_unclosed_sensitive_value_start(text)
        .unwrap_or_else(|| text.rfind(['\n', '\r']).map_or(0, |i| i + 1));
    let line = &text[scan_start..];
    let mut open_quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if let Some(q) = open_quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                open_quote = None;
            }
        } else if ch == '"' || ch == '\'' {
            open_quote = Some(ch);
            escaped = false;
        }
    }
    open_quote.map(|q| (q, escaped))
}

#[derive(Debug, Default)]
struct StreamingOutputRedactor {
    raw_carry: String,
    discarding_oversized_pem_tail: String,
    discarding_oversized_pem_label: Option<String>,
    discarding_oversized_pem: bool,
    discarding_oversized_token: bool,
    discarding_oversized_token_mode: OversizedTokenDiscardMode,
}

impl StreamingOutputRedactor {
    fn new() -> Self {
        Self::default()
    }

    fn enter_oversized_pem_discard(
        &mut self,
        begin_start: usize,
        begin_end: usize,
        normalized_label: String,
        output: &mut String,
    ) {
        if begin_start > 0 {
            let prefix_red = redact_stream_segment(&self.raw_carry[..begin_start], true);
            output.push_str(&prefix_red);
        }
        output.push_str(REDACTED_PEM_BLOCK);
        cap_run_output(output);

        const KEEP_TAIL: usize = 128;
        let body_after_begin = &self.raw_carry[begin_end..];
        let tail_start = if body_after_begin.len() > KEEP_TAIL {
            body_after_begin.floor_char_boundary(body_after_begin.len() - KEEP_TAIL)
        } else {
            0
        };
        let seeded_tail = body_after_begin[tail_start..].to_string();

        self.raw_carry.clear();
        self.discarding_oversized_token = false;
        self.discarding_oversized_token_mode = OversizedTokenDiscardMode::UntilDelimiter;
        self.discarding_oversized_pem = true;
        self.discarding_oversized_pem_label = Some(normalized_label);
        self.discarding_oversized_pem_tail = seeded_tail;
    }

    fn force_flush_oversized_token(&mut self, output: &mut String) {
        let open_quote = detect_unclosed_quote_at_tail(&self.raw_carry);
        let mut forced = redact_stream_segment(&self.raw_carry, true);
        if let Some((q, escaped)) = open_quote {
            if !forced.ends_with(q) {
                forced.push(q);
            }
            self.discarding_oversized_token_mode =
                OversizedTokenDiscardMode::UntilClosingQuote { quote: q, escaped };
        } else {
            self.discarding_oversized_token_mode = OversizedTokenDiscardMode::UntilDelimiter;
        }
        output.push_str(&forced);
        cap_run_output(output);
        self.raw_carry.clear();
        self.discarding_oversized_token = true;
    }

    fn push_chunk(&mut self, chunk: &str, output: &mut String) {
        if chunk.is_empty() {
            return;
        }

        let owned_remainder: String;
        let mut active: &str = chunk;
        if self.discarding_oversized_pem {
            self.discarding_oversized_pem_tail.push_str(active);
            let expected_label = self.discarding_oversized_pem_label.as_deref().unwrap_or("");
            if let Some(resume_at) = find_oversized_pem_resume_offset(
                &self.discarding_oversized_pem_tail,
                expected_label,
            ) {
                owned_remainder = self.discarding_oversized_pem_tail[resume_at..].to_string();
                self.discarding_oversized_pem_tail.clear();
                self.discarding_oversized_pem_label = None;
                self.discarding_oversized_pem = false;
                if owned_remainder.is_empty() {
                    return;
                }
                active = &owned_remainder;
            } else {
                const KEEP_TAIL: usize = 128;
                if self.discarding_oversized_pem_tail.len() > KEEP_TAIL {
                    let keep_from = self
                        .discarding_oversized_pem_tail
                        .floor_char_boundary(self.discarding_oversized_pem_tail.len() - KEEP_TAIL);
                    self.discarding_oversized_pem_tail.drain(..keep_from);
                }
                return;
            }
        }

        if self.discarding_oversized_token {
            match self.discarding_oversized_token_mode {
                OversizedTokenDiscardMode::UntilDelimiter => {
                    match active.find(['\n', '\r', ' ', '\t', '"', '\'']) {
                        Some(delim_idx) => {
                            self.discarding_oversized_token = false;
                            active = &active[delim_idx..];
                        }
                        None => return,
                    }
                }
                OversizedTokenDiscardMode::UntilClosingQuote { quote, mut escaped } => {
                    let mut closed_after = None;
                    for (idx, ch) in active.char_indices() {
                        if escaped {
                            escaped = false;
                            continue;
                        }
                        if ch == '\\' {
                            escaped = true;
                            continue;
                        }
                        if ch == quote {
                            closed_after = Some(idx + ch.len_utf8());
                            break;
                        }
                    }
                    match closed_after {
                        Some(resume_idx) => {
                            self.discarding_oversized_token = false;
                            self.discarding_oversized_token_mode =
                                OversizedTokenDiscardMode::UntilDelimiter;
                            active = &active[resume_idx..];
                            if active.is_empty() {
                                return;
                            }
                        }
                        None => {
                            self.discarding_oversized_token_mode =
                                OversizedTokenDiscardMode::UntilClosingQuote { quote, escaped };
                            return;
                        }
                    }
                }
            }
        }

        self.raw_carry.push_str(active);
        self.flush_ready(output);
    }

    fn flush_ready(&mut self, output: &mut String) {
        loop {
            let open_pem = find_open_pem_info(&self.raw_carry);
            let trailing_hold_start = if open_pem.is_none() {
                match (
                    find_unclosed_sensitive_value_start(&self.raw_carry),
                    find_unfinished_url_authority(&self.raw_carry).map(|u| u.scheme_start),
                ) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                }
            } else {
                None
            };

            let mut max_cut = if let Some(ref pem_info) = open_pem {
                let pem_start = pem_info.begin_start();
                let open_pem_len = self.raw_carry.len() - pem_start;
                if pem_start == 0 {
                    if open_pem_len > MAX_PEM_CARRY_BYTES {
                        if let OpenPemInfo::ActiveHeader {
                            begin_end,
                            normalized_label,
                            ..
                        } = pem_info.clone()
                        {
                            self.enter_oversized_pem_discard(
                                0,
                                begin_end,
                                normalized_label,
                                output,
                            );
                        }
                    }
                    break;
                }
                if open_pem_len > MAX_PEM_CARRY_BYTES {
                    // Flush everything before `pem_start` so the oversized open PEM
                    // moves to index 0 and fails closed on the next iteration.
                    pem_start
                } else if self.raw_carry.len()
                    <= STREAMING_REDACT_CARRY_BYTES + PIPE_READ_CHUNK_BYTES
                {
                    break;
                } else {
                    self.raw_carry
                        .floor_char_boundary(self.raw_carry.len() - STREAMING_REDACT_CARRY_BYTES)
                        .min(pem_start)
                }
            } else {
                if self.raw_carry.len() <= STREAMING_REDACT_CARRY_BYTES + PIPE_READ_CHUNK_BYTES {
                    break;
                }
                self.raw_carry
                    .floor_char_boundary(self.raw_carry.len() - STREAMING_REDACT_CARRY_BYTES)
            };

            if let Some(sec_start) = trailing_hold_start {
                max_cut = max_cut.min(sec_start);
            }

            if max_cut == 0 {
                if let Some(pem_info) = open_pem {
                    if self.raw_carry.len() > MAX_SINGLE_SECRET_CARRY_BYTES {
                        match pem_info {
                            OpenPemInfo::ActiveHeader {
                                begin_start,
                                begin_end,
                                normalized_label,
                            } => {
                                self.enter_oversized_pem_discard(
                                    begin_start,
                                    begin_end,
                                    normalized_label,
                                    output,
                                );
                            }
                            OpenPemInfo::TruncatedHeader { begin_start } => {
                                if begin_start > 0 {
                                    let prefix_red =
                                        redact_stream_segment(&self.raw_carry[..begin_start], true);
                                    output.push_str(&prefix_red);
                                    cap_run_output(output);
                                    self.raw_carry.drain(..begin_start);
                                }
                            }
                        }
                    }
                } else if self.raw_carry.len() > MAX_SINGLE_SECRET_CARRY_BYTES {
                    self.force_flush_oversized_token(output);
                }
                break;
            }

            let whole_redacted = redact_stream_segment(&self.raw_carry, false);
            if whole_redacted == self.raw_carry {
                let cut = preferred_benign_boundary(&self.raw_carry, max_cut);
                output.push_str(&self.raw_carry[..cut]);
                cap_run_output(output);
                self.raw_carry.drain(..cut);
                continue;
            }

            let mut candidates: Vec<usize> = Vec::with_capacity(32);
            if let Some(ref pem_info) = open_pem {
                push_unique_candidate(&mut candidates, pem_info.begin_start(), max_cut);
            }
            if let Some(sec_start) = trailing_hold_start {
                push_unique_candidate(&mut candidates, sec_start, max_cut);
            }
            {
                let mut search_end = max_cut;
                for _ in 0..12 {
                    if let Some(nl) = self.raw_carry[..search_end].rfind('\n') {
                        push_unique_candidate(&mut candidates, nl + 1, max_cut);
                        search_end = nl;
                    } else {
                        break;
                    }
                }
            }
            {
                let mut search_end = max_cut;
                for _ in 0..12 {
                    if let Some(ws) = self.raw_carry[..search_end].rfind([' ', '\t', '\r']) {
                        push_unique_candidate(&mut candidates, ws + 1, max_cut);
                        search_end = ws;
                    } else {
                        break;
                    }
                }
            }
            push_unique_candidate(&mut candidates, max_cut, max_cut);
            for step in 1..=8 {
                let probe = self
                    .raw_carry
                    .floor_char_boundary(max_cut.saturating_sub(step * 1024));
                push_unique_candidate(&mut candidates, probe, max_cut);
            }

            let mut flushed = false;
            for cand in candidates {
                if self.try_commit_commuting_cut(cand, &whole_redacted, output) {
                    flushed = true;
                    break;
                }
            }
            if flushed {
                continue;
            }

            // If an oversized open PEM is waiting at `pem_start > 0` and no earlier
            // cut commuted (e.g. a quote/assignment glued right onto `-----BEGIN`),
            // fail-closed redact `0..pem_start` + `[REDACTED_PEM_BLOCK]` together.
            if let Some(ref pem_info) = open_pem {
                let pem_start = pem_info.begin_start();
                if self.raw_carry.len() - pem_start > MAX_PEM_CARRY_BYTES {
                    if let OpenPemInfo::ActiveHeader {
                        begin_end,
                        normalized_label,
                        ..
                    } = pem_info.clone()
                    {
                        self.enter_oversized_pem_discard(
                            pem_start,
                            begin_end,
                            normalized_label,
                            output,
                        );
                        break;
                    }
                }
            }

            // A single secret starts at byte 0 and spans past `max_cut`. Check if
            // it finishes at a delimiter later inside `self.raw_carry` (before any
            // open PEM or unclosed sensitive value).
            let upper_after = open_pem
                .as_ref()
                .map(|p| p.begin_start())
                .or(trailing_hold_start)
                .unwrap_or(self.raw_carry.len());
            if max_cut < upper_after {
                let tail = &self.raw_carry[max_cut..upper_after];
                let mut post_cands: Vec<usize> = Vec::with_capacity(4);
                if let Some(end_m) = PEM_END_HEADER_RE.find(tail) {
                    push_unique_candidate(&mut post_cands, max_cut + end_m.end(), upper_after);
                }
                if let Some(nl) = tail.find('\n') {
                    push_unique_candidate(&mut post_cands, max_cut + nl + 1, upper_after);
                }
                if let Some(ws) = tail.find([' ', '\t', '\r']) {
                    push_unique_candidate(&mut post_cands, max_cut + ws + 1, upper_after);
                }
                for cand in post_cands {
                    if self.try_commit_commuting_cut(cand, &whole_redacted, output) {
                        flushed = true;
                        break;
                    }
                }
                if flushed {
                    continue;
                }
            }

            if self.raw_carry.len() > MAX_SINGLE_SECRET_CARRY_BYTES {
                if let Some(pem_info) = open_pem {
                    match pem_info {
                        OpenPemInfo::ActiveHeader {
                            begin_start,
                            begin_end,
                            normalized_label,
                        } => {
                            self.enter_oversized_pem_discard(
                                begin_start,
                                begin_end,
                                normalized_label,
                                output,
                            );
                        }
                        OpenPemInfo::TruncatedHeader { begin_start } => {
                            if begin_start > 0 {
                                let prefix_red =
                                    redact_stream_segment(&self.raw_carry[..begin_start], true);
                                output.push_str(&prefix_red);
                                cap_run_output(output);
                                self.raw_carry.drain(..begin_start);
                            }
                        }
                    }
                } else {
                    self.force_flush_oversized_token(output);
                }
            }
            break;
        }
    }

    fn try_commit_commuting_cut(
        &mut self,
        cut: usize,
        whole_redacted: &str,
        output: &mut String,
    ) -> bool {
        if cut == 0 || cut >= self.raw_carry.len() || !self.raw_carry.is_char_boundary(cut) {
            return false;
        }
        let left_red = redact_stream_segment(&self.raw_carry[..cut], false);
        let right_red = redact_stream_segment(&self.raw_carry[cut..], false);
        if left_red.len() + right_red.len() == whole_redacted.len()
            && whole_redacted.starts_with(&left_red)
            && whole_redacted.ends_with(&right_red)
        {
            output.push_str(&left_red);
            cap_run_output(output);
            self.raw_carry.drain(..cut);
            true
        } else {
            false
        }
    }

    fn finish(&mut self, output: &mut String) {
        self.discarding_oversized_pem_tail.clear();
        self.discarding_oversized_pem_label = None;
        self.discarding_oversized_pem = false;
        self.discarding_oversized_token = false;
        self.discarding_oversized_token_mode = OversizedTokenDiscardMode::UntilDelimiter;
        if !self.raw_carry.is_empty() {
            let final_redacted = redact_stream_segment(&self.raw_carry, true);
            output.push_str(&final_redacted);
            cap_run_output(output);
            self.raw_carry.clear();
        }
    }
}

/// Stream one pipe's bytes in fixed-size chunks into the run's bounded output
/// accumulator (`MAX_OUTPUT`), preventing newline-free streams from growing
/// unbounded memory while preserving multi-byte UTF-8 and multi-KiB cross-chunk
/// secret redaction.
async fn pump_pipe<R>(pipe: Option<R>, reg: ApplyRegistry, rid: String)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let Some(mut pipe) = pipe else { return };
    let mut chunk = [0u8; PIPE_READ_CHUNK_BYTES];
    let mut utf8_tail: Vec<u8> = Vec::with_capacity(4);
    let mut scratch: Vec<u8> = Vec::with_capacity(PIPE_READ_CHUNK_BYTES + 4);
    let mut redactor = StreamingOutputRedactor::new();

    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) => {
                let trailing = if utf8_tail.is_empty() {
                    None
                } else {
                    Some(split_utf8_chunk(&utf8_tail, true).0)
                };
                if let Some(run) = reg.lock().await.get_mut(&rid) {
                    if let Some(decoded) = trailing.as_deref() {
                        redactor.push_chunk(decoded, &mut run.output);
                    }
                    redactor.finish(&mut run.output);
                }
                break;
            }
            Ok(n) => {
                scratch.clear();
                scratch.extend_from_slice(&utf8_tail);
                scratch.extend_from_slice(&chunk[..n]);
                let (decoded, next_tail) = split_utf8_chunk(&scratch, false);
                utf8_tail = next_tail;
                if !decoded.is_empty() {
                    if let Some(run) = reg.lock().await.get_mut(&rid) {
                        redactor.push_chunk(&decoded, &mut run.output);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let trailing = if utf8_tail.is_empty() {
                    None
                } else {
                    Some(split_utf8_chunk(&utf8_tail, true).0)
                };
                if let Some(run) = reg.lock().await.get_mut(&rid) {
                    if let Some(decoded) = trailing.as_deref() {
                        redactor.push_chunk(decoded, &mut run.output);
                    }
                    redactor.finish(&mut run.output);
                }
                break;
            }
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

    // Defense-in-depth full test gate before merge: for any Cargo project whose
    // exact `recomputed_digest` was not already verified by `finalize_run`, run
    // `cargo check` + `cargo test` now and fail closed if compilation or tests fail.
    if (shadow.join("Cargo.toml").is_file() || project_root.join("Cargo.toml").is_file())
        && !has_verified_test_digest(shadow, &recomputed_digest)
    {
        match verify_shadow_compile_and_tests(shadow, project_root).await {
            CompileGate::Passed => {
                record_verified_test_digest(shadow, &recomputed_digest);
            }
            CompileGate::Failed(reason) => {
                let rejected_status = ApplyStatus::Rejected(reason.to_string());
                let shadow_to_clean = shadow.clone();
                if let Some(entry) = registry.lock().await.get_mut(run_id) {
                    entry.status = rejected_status.clone();
                    entry.diff = None;
                }
                match cleanup_terminal_shadow(project_root, &shadow_to_clean) {
                    None => {
                        if let Some(entry) = registry.lock().await.get_mut(run_id) {
                            entry.shadow_path = None;
                        }
                        set_worktree_cleanup_error(registry, run_id, None);
                    }
                    Some(err_msg) => {
                        if let Some(entry) = registry.lock().await.get_mut(run_id) {
                            entry
                                .output
                                .push_str(&format!("\n[worktree_cleanup_failed] {err_msg}\n"));
                            cap_run_output(&mut entry.output);
                        }
                        set_worktree_cleanup_error(registry, run_id, Some(err_msg));
                    }
                }
                return Err(CommitError::NotStaged(rejected_status));
            }
            CompileGate::Unavailable(note) => {
                return Err(CommitError::Git(format!(
                    "test verification unavailable before merge: {note}"
                )));
            }
        }
    }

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
        let mut path_err = false;
        for rel in restore_paths {
            if let Err(e) = cb.path(rel) {
                worktree_failures.push(format!(
                    "adding restore path '{}' to checkout builder failed: {e}",
                    rel.display()
                ));
                path_err = true;
            }
        }
        if !path_err {
            if let Err(e) = live.checkout_tree(prev_live_commit.as_object(), Some(&mut cb)) {
                worktree_failures.push(format!("reverse checkout_tree failed: {e}"));
            }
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

    #[tokio::test]
    async fn pump_pipe_caps_large_newline_free_stream_and_redacts_cross_chunk_secrets() {
        use tokio::io::AsyncWriteExt;

        let registry = new_registry();
        let run_id = "apply-newline-free".to_string();
        registry.lock().await.insert(
            run_id.clone(),
            ApplyRun {
                id: run_id.clone(),
                prompt: "stream test".to_string(),
                status: ApplyStatus::Running,
                output: String::new(),
                exit_code: None,
                shadow_path: None,
                base_revision: None,
                diff: None,
            },
        );

        let (mut writer, reader) = tokio::io::duplex(16 * 1024);
        let pump_reg = registry.clone();
        let pump_rid = run_id.clone();
        let pump_handle = tokio::spawn(async move {
            pump_pipe(Some(reader), pump_reg, pump_rid).await;
        });

        // Feed > 1.2 MiB (`6 * MAX_OUTPUT`) with ZERO `\n` bytes, including multi-byte UTF-8
        // characters (`🦀`, `—`) and a secret straddling an 8192-byte chunk boundary near the tail!
        let block = "x".repeat(7_000) + &"—🦀".repeat(200);
        for _ in 0..140 {
            writer.write_all(block.as_bytes()).await.unwrap();
        }
        // Force a secret token directly across an 8 KiB chunk boundary in the retained tail:
        let pad_to_boundary = "a".repeat(PIPE_READ_CHUNK_BYTES - 5);
        writer.write_all(pad_to_boundary.as_bytes()).await.unwrap();
        writer.write_all(b"sk-12").await.unwrap();
        writer.flush().await.unwrap();
        writer
            .write_all(b"34567890abcdef1234567890 TAIL_MARKER")
            .await
            .unwrap();
        drop(writer);

        pump_handle.await.unwrap();

        let captured = get(&registry, &run_id).await.unwrap().output;
        assert!(
            captured.len() <= MAX_OUTPUT,
            "newline-free stream must be strictly capped at MAX_OUTPUT ({MAX_OUTPUT}), got {}",
            captured.len()
        );
        assert!(
            captured.len() >= MAX_OUTPUT - 16,
            "retained tail must keep close to MAX_OUTPUT bytes, got {}",
            captured.len()
        );
        assert!(
            !captured.contains('\n'),
            "newline-free stream must not invent newline characters"
        );
        assert!(
            !captured.contains('\u{FFFD}'),
            "multi-byte UTF-8 split across 8 KiB chunk reads must reassemble without U+FFFD"
        );
        assert!(
            !captured.contains("34567890abcdef1234567890"),
            "secret straddling chunk boundary must be redacted: {captured}"
        );
        assert!(
            captured.ends_with(" TAIL_MARKER"),
            "latest tail bytes must be retained"
        );
    }

    fn build_synthetic_pem_private_key(
        label: &str,
        body_lines: usize,
        tag: &str,
    ) -> (String, Vec<String>) {
        let mut pem = format!("-----BEGIN {label}-----\n");
        let mut lines = Vec::with_capacity(body_lines);
        for idx in 0..body_lines {
            // 64-char base64-shaped lines carrying a unique verifiable marker per line.
            let line = format!(
                "MII{tag}Line{idx:04}SecretKeyMaterialBase64PayloadBlock{:014}==",
                idx * 7
            );
            lines.push(line.clone());
            pem.push_str(&line);
            pem.push('\n');
        }
        pem.push_str(&format!("-----END {label}-----\n"));
        (pem, lines)
    }

    fn build_synthetic_multi_kib_jwt(payload_bytes: usize, tag: &str) -> (String, String) {
        let header = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9";
        let claim_chunk = format!("eyJ{tag}SecretClaimSegment0123456789abcdef");
        let repeats = (payload_bytes / claim_chunk.len()).max(1) + 1;
        let payload = claim_chunk.repeat(repeats);
        let signature = format!("Sig{tag}9876543210fedcbaABCDEFGHIJKLMNOPQRSTUVWXYZ");
        let token = format!("{header}.{payload}.{signature}");
        (token, claim_chunk)
    }

    #[tokio::test]
    async fn streaming_redactor_redacts_multi_kib_pem_across_8kib_chunk_boundaries() {
        use tokio::io::AsyncWriteExt;

        let registry = new_registry();
        let run_id = "apply-pem-boundary".to_string();
        registry.lock().await.insert(
            run_id.clone(),
            ApplyRun {
                id: run_id.clone(),
                prompt: "pem boundary test".to_string(),
                status: ApplyStatus::Running,
                output: String::new(),
                exit_code: None,
                shadow_path: None,
                base_revision: None,
                diff: None,
            },
        );

        let (mut writer, reader) = tokio::io::duplex(4096);
        let pump_reg = registry.clone();
        let pump_rid = run_id.clone();
        let pump_handle = tokio::spawn(async move {
            pump_pipe(Some(reader), pump_reg, pump_rid).await;
        });

        // Build a ~6.6 KiB RSA PEM private key (100 lines * ~65 bytes).
        // Start it ~6,500 bytes before the first 8,192-byte chunk boundary (at offset 1,692),
        // well beyond the old 512-byte lookback, so `-----BEGIN RSA PRIVATE KEY-----` is in
        // chunk 1 and `-----END RSA PRIVATE KEY-----` arrives in chunk 2.
        let (pem, pem_lines) = build_synthetic_pem_private_key("RSA PRIVATE KEY", 100, "Rsa8k");
        assert!(pem.len() > 6_200, "expected ~6 KiB+ PEM, got {}", pem.len());

        let prefix = format!("PREFIX_MARKER {}\n", "p".repeat(1_670));
        assert_eq!(prefix.len(), 1_685);
        let split_in_pem = PIPE_READ_CHUNK_BYTES - prefix.len(); // ~6,507 bytes into PEM!
        assert!(split_in_pem > 6_000);

        let chunk1 = format!("{prefix}{}", &pem[..split_in_pem]);
        assert_eq!(chunk1.len(), PIPE_READ_CHUNK_BYTES);
        let chunk2 = format!("{}\nSUFFIX_MARKER_CLEAN\n", &pem[split_in_pem..]);

        writer.write_all(chunk1.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        tokio::task::yield_now().await;
        writer.write_all(chunk2.as_bytes()).await.unwrap();
        drop(writer);

        pump_handle.await.unwrap();

        let captured = get(&registry, &run_id).await.unwrap().output;
        assert!(
            captured.contains("PREFIX_MARKER"),
            "prefix log lost: {captured}"
        );
        assert!(
            captured.contains("SUFFIX_MARKER_CLEAN"),
            "suffix log lost: {captured}"
        );
        assert!(
            captured.contains("[REDACTED]"),
            "expected redaction placeholder in output: {captured}"
        );
        assert!(
            !captured.contains("-----BEGIN RSA PRIVATE KEY-----")
                && !captured.contains("-----END RSA PRIVATE KEY-----"),
            "PEM delimiters must be redacted: {captured}"
        );
        for (idx, line) in pem_lines.iter().enumerate() {
            assert!(
                !captured.contains(line.as_str()) && !captured.contains("SecretKeyMaterial"),
                "PEM body line {idx} leaked across 8 KiB chunk boundary: {captured}"
            );
        }
    }

    #[tokio::test]
    async fn streaming_redactor_redacts_multi_kib_jwt_and_bearer_across_8kib_boundaries() {
        use tokio::io::AsyncWriteExt;

        let registry = new_registry();
        let run_id = "apply-jwt-boundary".to_string();
        registry.lock().await.insert(
            run_id.clone(),
            ApplyRun {
                id: run_id.clone(),
                prompt: "jwt boundary test".to_string(),
                status: ApplyStatus::Running,
                output: String::new(),
                exit_code: None,
                shadow_path: None,
                base_revision: None,
                diff: None,
            },
        );

        let (mut writer, reader) = tokio::io::duplex(4096);
        let pump_reg = registry.clone();
        let pump_rid = run_id.clone();
        let pump_handle = tokio::spawn(async move {
            pump_pipe(Some(reader), pump_reg, pump_rid).await;
        });

        // Build a ~5.2 KiB `Authorization: Bearer eyJ...` header starting ~4,000 bytes
        // before the 8,192-byte chunk boundary (and also feed > 64 KiB of trailing logs
        // to exercise live incremental flushing as well as EOF flush!).
        let (jwt, claim_needle) = build_synthetic_multi_kib_jwt(5_100, "Bearer5k");
        let auth_header = format!("Authorization: Bearer {jwt}");
        assert!(auth_header.len() > 5_100);

        let prefix = format!("JWT_PROLOGUE_MARKER {}\n", "b".repeat(4_164));
        let split_in_jwt = PIPE_READ_CHUNK_BYTES - prefix.len(); // ~4,007 bytes into Bearer token
        assert!(split_in_jwt > 3_900);

        let chunk1 = format!("{prefix}{}", &auth_header[..split_in_jwt]);
        assert_eq!(chunk1.len(), PIPE_READ_CHUNK_BYTES);
        let trailing_logs = format!(
            "\nJWT_EPILOGUE_OK\n{}",
            "normal-progress-line-0123456789\n".repeat(1_600)
        );
        let chunk2 = format!("{}{trailing_logs}", &auth_header[split_in_jwt..]);

        writer.write_all(chunk1.as_bytes()).await.unwrap();
        writer.flush().await.unwrap();
        tokio::task::yield_now().await;
        writer.write_all(chunk2.as_bytes()).await.unwrap();
        drop(writer);

        pump_handle.await.unwrap();

        let captured = get(&registry, &run_id).await.unwrap().output;
        assert!(captured.contains("JWT_PROLOGUE_MARKER"));
        assert!(captured.contains("JWT_EPILOGUE_OK"));
        assert!(captured.contains("[REDACTED]"));
        assert!(
            !captured.contains(&claim_needle)
                && !captured.contains("Bearer5k")
                && !captured.contains("eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9"),
            "multi-KiB Bearer JWT leaked across 8 KiB chunk boundary: {captured}"
        );
    }

    #[tokio::test]
    async fn streaming_redactor_redacts_pem_and_jwt_straddling_max_output_boundary() {
        use tokio::io::AsyncWriteExt;

        async fn run_stream(chunks: Vec<Vec<u8>>) -> String {
            let registry = new_registry();
            let run_id = "apply-max-output-boundary".to_string();
            registry.lock().await.insert(
                run_id.clone(),
                ApplyRun {
                    id: run_id.clone(),
                    prompt: "max_output boundary test".to_string(),
                    status: ApplyStatus::Running,
                    output: String::new(),
                    exit_code: None,
                    shadow_path: None,
                    base_revision: None,
                    diff: None,
                },
            );
            let (mut writer, reader) = tokio::io::duplex(8 * 1024);
            let pump_reg = registry.clone();
            let pump_rid = run_id.clone();
            let handle = tokio::spawn(async move {
                pump_pipe(Some(reader), pump_reg, pump_rid).await;
            });
            for c in chunks {
                writer.write_all(&c).await.unwrap();
                writer.flush().await.unwrap();
            }
            drop(writer);
            handle.await.unwrap();
            get(&registry, &run_id).await.unwrap().output
        }

        // 197,000 bytes of normal log lines (3,940 lines * 50 bytes each).
        let log_line = "normal-apply-log-entry-0123456789abcdefghijklmno\n";
        assert_eq!(log_line.len(), 49);
        let base_logs = log_line.repeat(4_020); // 196,980 bytes (~197 KiB)
        assert!((196_900..197_100).contains(&base_logs.len()));

        // Case 1: ~6 KiB PEM private key spanning bytes ~197,000..203,500 across `MAX_OUTPUT = 200_000`.
        let (pem, pem_lines) = build_synthetic_pem_private_key("RSA PRIVATE KEY", 96, "MaxOutPem");
        assert!(base_logs.len() < MAX_OUTPUT && base_logs.len() + pem.len() > MAX_OUTPUT + 2_500);
        let mut pem_stream = base_logs.clone().into_bytes();
        pem_stream.extend_from_slice(pem.as_bytes());
        pem_stream.extend_from_slice(b"POST_PEM_TAIL\n");
        let pem_chunks: Vec<Vec<u8>> = pem_stream
            .chunks(PIPE_READ_CHUNK_BYTES)
            .map(|s| s.to_vec())
            .collect();
        let out_pem = run_stream(pem_chunks).await;
        assert!(
            out_pem.len() <= MAX_OUTPUT,
            "output must be capped at MAX_OUTPUT ({MAX_OUTPUT}), got {}",
            out_pem.len()
        );
        assert!(out_pem.contains("POST_PEM_TAIL"));
        for line in &pem_lines {
            assert!(
                !out_pem.contains(line.as_str()) && !out_pem.contains("MaxOutPem"),
                "PEM body straddling MAX_OUTPUT leaked: {out_pem}"
            );
        }

        // Case 2: ~5 KiB JWT straddling `MAX_OUTPUT = 200_000` (bytes ~197,000..202,200).
        let (jwt, jwt_needle) = build_synthetic_multi_kib_jwt(5_100, "MaxOutJwt");
        assert!(base_logs.len() + jwt.len() > MAX_OUTPUT + 2_000);
        let mut jwt_stream = base_logs.clone().into_bytes();
        jwt_stream.extend_from_slice(b"token=");
        jwt_stream.extend_from_slice(jwt.as_bytes());
        jwt_stream.extend_from_slice(b"\nPOST_JWT_TAIL\n");
        let jwt_chunks: Vec<Vec<u8>> = jwt_stream
            .chunks(PIPE_READ_CHUNK_BYTES)
            .map(|s| s.to_vec())
            .collect();
        let out_jwt = run_stream(jwt_chunks).await;
        assert!(
            out_jwt.len() <= MAX_OUTPUT,
            "output must be capped at MAX_OUTPUT ({MAX_OUTPUT}), got {}",
            out_jwt.len()
        );
        assert!(out_jwt.contains("POST_JWT_TAIL"));
        assert!(
            !out_jwt.contains(&jwt_needle)
                && !out_jwt.contains("MaxOutJwt")
                && !out_jwt.contains("eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9"),
            "JWT straddling MAX_OUTPUT leaked: {out_jwt}"
        );

        // Case 3: Unterminated `-----BEGIN OPENSSH PRIVATE KEY-----` near `MAX_OUTPUT` (no `-----END`).
        let (full_openssh_pem, openssh_lines) =
            build_synthetic_pem_private_key("OPENSSH PRIVATE KEY", 90, "UntermSsh");
        let unterminated_openssh = full_openssh_pem
            .split("-----END OPENSSH PRIVATE KEY-----")
            .next()
            .unwrap()
            .to_string();
        assert!(!unterminated_openssh.contains("-----END"));
        let mut unterm_stream = base_logs.into_bytes();
        unterm_stream.extend_from_slice(unterminated_openssh.as_bytes());
        let unterm_chunks: Vec<Vec<u8>> = unterm_stream
            .chunks(PIPE_READ_CHUNK_BYTES)
            .map(|s| s.to_vec())
            .collect();
        let out_unterm = run_stream(unterm_chunks).await;
        assert!(
            out_unterm.len() <= MAX_OUTPUT,
            "output must be capped at MAX_OUTPUT ({MAX_OUTPUT}), got {}",
            out_unterm.len()
        );
        assert!(
            out_unterm.contains(REDACTED_PEM_BLOCK) || out_unterm.contains("[REDACTED]"),
            "unterminated OpenSSH PEM must emit redaction placeholder"
        );
        assert!(!out_unterm.contains("-----BEGIN OPENSSH PRIVATE KEY-----"));
        for line in &openssh_lines {
            assert!(
                !out_unterm.contains(line.as_str()) && !out_unterm.contains("UntermSsh"),
                "unterminated OpenSSH PEM body leaked near MAX_OUTPUT"
            );
        }
    }

    #[test]
    fn audit02_streaming_redactor_hardening_covers_jwe_pem_pairing_overflow_quotes_and_cap() {
        // 1. `JWT_MULTI_SEGMENT_RE` (2..=5 segments, non-`eyJ` segment 2, 5-part JWE) runs BEFORE
        //    `redact_secrets` so `jwt_partial` never strips only the header leaving `.<payload>.<sig>`.
        let non_eyj_jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.NonEyjPayloadSecretSegment12345.SignatureSecretSegment67890";
        let five_part_jwe = "eyJhbGciOiJSU0EtT0FFUCIsImVuYyI6IkEyNTZHQ00ifQ.EncryptedKeySeg12345.InitVectorSeg12345.CiphertextSecretPayloadSeg12345.AuthTagSecretSeg12345";
        let two_part_trunc_jwt =
            "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.TruncatedPayloadSecretSegment98765";
        let scrubbed_jwts = redact_stream_segment(
            &format!("j1={non_eyj_jwt} j2={five_part_jwe} j3={two_part_trunc_jwt}"),
            true,
        );
        for leaked in [
            "NonEyjPayloadSecretSegment12345",
            "SignatureSecretSegment67890",
            "EncryptedKeySeg12345",
            "CiphertextSecretPayloadSeg12345",
            "AuthTagSecretSeg12345",
            "TruncatedPayloadSecretSegment98765",
        ] {
            assert!(
                !scrubbed_jwts.contains(leaked),
                "JWT/JWE segment `{leaked}` leaked in: {scrubbed_jwts}"
            );
        }

        // 2. Label-matched PEM pairing: unclosed `-----BEGIN PUBLIC KEY-----` before
        //    `-----BEGIN PGP PRIVATE KEY BLOCK-----` (or `AGE-SECRET-KEY`), AND decoy
        //    `-----END PUBLIC KEY-----` embedded inside a sensitive PEM block!
        let mismatched_pem = concat!(
            "-----BEGIN PUBLIC KEY-----\n",
            "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A_unclosed_public\n",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----\n",
            "lQdGBGZSuperSecretPgpPrivateBody1111==\n",
            "-----END PGP PRIVATE KEY BLOCK-----\n",
            "-----BEGIN AGE-SECRET-KEY-----\n",
            "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQ\n",
            "-----END PUBLIC KEY-----\n",
            "StillInsideAgeSecretBody2222\n",
            "-----END AGE-SECRET-KEY-----\n",
            "AFTER_PEMS_OK\n"
        );
        let mut redactor = StreamingOutputRedactor::new();
        let mut out = String::new();
        for chunk in mismatched_pem.as_bytes().chunks(37) {
            redactor.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out);
        }
        redactor.finish(&mut out);
        assert!(
            out.contains("MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A_unclosed_public"),
            "{out}"
        );
        assert!(out.contains("AFTER_PEMS_OK"), "{out}");
        assert!(!out.contains("SuperSecretPgpPrivateBody1111"), "{out}");
        assert!(!out.contains("AGE-SECRET-KEY-1QQQQ"), "{out}");
        assert!(!out.contains("StillInsideAgeSecretBody2222"), "{out}");

        // 3a. 64 KiB PEM overflow where `-----END RSA PRIVATE KEY-----` is split directly across
        //     the overflow chunk boundary (AND a decoy `-----END PUBLIC KEY-----` appears first):
        //     must seed `discarding_oversized_pem_tail`, ignore decoy `END PUBLIC KEY`, match the
        //     split `END RSA PRIVATE KEY`, and preserve subsequent stdout!
        let mut red64 = StreamingOutputRedactor::new();
        let mut out64 = String::new();
        let mut big_pem_prefix = String::from("-----BEGIN RSA PRIVATE KEY-----\n");
        while big_pem_prefix.len() <= MAX_PEM_CARRY_BYTES + 32 {
            big_pem_prefix
                .push_str("MIIOversizedPemSecretLine0123456789abcdefghijklmnopqrstuvwxyz==\n");
        }
        big_pem_prefix
            .push_str("-----END PUBLIC KEY-----\nStillSecretAfterDecoyEnd777\n-----END RSA PRIV");
        red64.push_chunk(&big_pem_prefix, &mut out64);
        assert!(
            red64.discarding_oversized_pem && !red64.discarding_oversized_token,
            "64 KiB PEM overflow must enter discarding_oversized_pem"
        );
        red64.push_chunk("ATE KEY-----\nRESUMED_STDOUT_AFTER_64K_PEM\n", &mut out64);
        red64.finish(&mut out64);
        assert!(out64.contains(REDACTED_PEM_BLOCK), "{out64}");
        assert!(
            out64.contains("RESUMED_STDOUT_AFTER_64K_PEM"),
            "split END footer across 64 KiB overflow must still match and resume stdout: {out64}"
        );
        assert!(!out64.contains("OversizedPemSecretLine"), "{out64}");
        assert!(!out64.contains("StillSecretAfterDecoyEnd777"), "{out64}");

        // 3b. 128 KiB overflow while an `open_pem` is active after a long non-commuting prefix:
        //     must transition into `discarding_oversized_pem` (NEVER `discarding_oversized_token`)!
        let mut red128 = StreamingOutputRedactor::new();
        let mut out128 = String::new();
        let glued_prefix = format!(
            "password={}-----BEGIN OPENSSH PRIVATE KEY-----\n",
            "p".repeat(100_000)
        );
        let pem_chunk_a = "b3BlbnNzaC1rZXktdjEAAAAASecret128kBodyLine\n".repeat(800); // ~35 KiB (< 64 KiB, total > 128 KiB)
        red128.push_chunk(
            &format!("{glued_prefix}{pem_chunk_a}-----END OPENSSH "),
            &mut out128,
        );
        assert!(
            red128.discarding_oversized_pem && !red128.discarding_oversized_token,
            "128 KiB overflow with open PEM must transition to discarding_oversized_pem, never discarding_oversized_token"
        );
        red128.push_chunk(
            "PRIVATE KEY-----\nNextPemLineMustNotBeDropped\n",
            &mut out128,
        );
        red128.finish(&mut out128);
        assert!(!out128.contains("Secret128kBodyLine"), "{out128}");
        assert!(out128.contains("NextPemLineMustNotBeDropped"), "{out128}");

        // 4a. Quote-delimited secret (`50 KiB`, between 32 KiB and 128 KiB): must NOT flush
        //     plaintext at 40 KiB before the closing quote arrives!
        let mut red_q50 = StreamingOutputRedactor::new();
        let mut out_q50 = String::new();
        red_q50.push_chunk("{\"status\":\"starting\"}\n{\"api_key\":\"", &mut out_q50);
        let secret_50k = "Q50SecretBlock0123456789+/=".repeat(2_000); // ~54 KiB
        for part in secret_50k.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_q50.push_chunk(std::str::from_utf8(part).unwrap(), &mut out_q50);
        }
        red_q50.push_chunk("\"}\nAFTER_50K_JSON_OK\n", &mut out_q50);
        red_q50.finish(&mut out_q50);
        assert!(out_q50.contains("{\"status\":\"starting\"}"), "{out_q50}");
        assert!(out_q50.contains("AFTER_50K_JSON_OK"), "{out_q50}");
        assert!(
            !out_q50.contains("Q50SecretBlock"),
            "50 KiB quoted api_key must not leak before closing quote: {out_q50}"
        );

        // 4b. `> 128 KiB` oversized secret containing `;`, `,`, `)`, `]`, `}`, `>`, `<` inside
        //     quotes: `discarding_oversized_token` must NOT stop early on punctuation!
        let mut red_q150 = StreamingOutputRedactor::new();
        let mut out_q150 = String::new();
        red_q150.push_chunk("{\"client_secret\":\"", &mut out_q150);
        let base_135k = "Oversized150kSecretChunkABCD".repeat(5_000); // 140 KiB (> 128 KiB)
        for part in base_135k.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_q150.push_chunk(std::str::from_utf8(part).unwrap(), &mut out_q150);
        }
        assert!(red_q150.discarding_oversized_token);
        red_q150.push_chunk(
            ";still_secret_after_semi,after_comma)after_paren]after_bracket}after_brace>after_gt<after_lt\"}\nAFTER_150K_SECRET_OK\n",
            &mut out_q150,
        );
        red_q150.finish(&mut out_q150);
        for leaked in [
            "Oversized150kSecretChunkABCD",
            "still_secret_after_semi",
            "after_comma",
            "after_paren",
            "after_bracket",
            "after_brace",
            "after_gt",
            "after_lt",
        ] {
            assert!(
                !out_q150.contains(leaked),
                "150 KiB token leaked `{leaked}` after interior punctuation: {out_q150}"
            );
        }
        assert!(out_q150.contains("AFTER_150K_SECRET_OK"), "{out_q150}");

        // 5. `cap_run_output` with multi-byte UTF-8 (`🦀`, 4 bytes) straddling `output.len() - MAX_OUTPUT`:
        //    `output.len() <= MAX_OUTPUT` MUST hold strictly for every 1..=4 byte offset!
        for extra in 1..=8 {
            let mut s = "🦀".repeat(MAX_OUTPUT / 4); // exactly 200,000 bytes (divisible by 4)
            assert_eq!(s.len(), MAX_OUTPUT);
            s.push_str(&"z".repeat(extra)); // `s.len() - MAX_OUTPUT == extra` (1, 2, 3 land mid-`🦀`!)
            cap_run_output(&mut s);
            assert!(
                s.len() <= MAX_OUTPUT,
                "cap_run_output exceeded MAX_OUTPUT ({MAX_OUTPUT}) for extra={extra}: got {}",
                s.len()
            );
        }
    }

    #[tokio::test]
    async fn p0_5a_streaming_redactor_holds_and_redacts_split_url_userinfo_across_chunks_eof_carry_cap_and_max_output(
    ) {
        // 1. Multi-KiB `https://user:supersecret...` (~52 KiB, including `:`, `!`, `$`, `*` and inner `@`)
        //    split across 8 KiB chunk boundaries BEFORE `@example.com/v1/push` arrives:
        //    zero bytes of `supersecret` may flush prematurely before `@example.com` completes the authority!
        let mut red_split = StreamingOutputRedactor::new();
        let mut out_split = String::new();
        let benign_head = "apply-progress-line-0123456789abcdef\n".repeat(1_200); // ~44.4 KiB
        let secret_core = "SuperSecretUrlPass!$:Part*0123456789".repeat(1_450); // ~52.2 KiB
        let full_cred_url = format!(
            "{benign_head}remote=https://deploy_user:{secret_core}@example.com/v1/push\nAFTER_CRED_URL_OK\n"
        );
        for chunk in full_cred_url.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_split.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out_split);
            assert!(
                !out_split.contains("SuperSecretUrlPass")
                    && !out_split.contains("deploy_user:Super"),
                "intermediate chunk flushed unresolved URL userinfo prefix in plaintext: {out_split}"
            );
        }
        red_split.finish(&mut out_split);
        assert!(out_split.contains("AFTER_CRED_URL_OK"), "{out_split}");
        assert!(
            out_split.contains("https://deploy_user:[REDACTED]@example.com/v1/push"),
            "expected complete URL userinfo redaction once @example.com arrived: {out_split}"
        );
        assert!(!out_split.contains("SuperSecretUrlPass"), "{out_split}");

        // 2. Unterminated URL authority containing `:` at `finish()` EOF (both multi-KiB across 8 KiB
        //    chunks AND short `< 16`-char password AND trailing `@` without host) fails closed to
        //    `scheme://[REDACTED_URL_USERINFO]`!
        for (scheme, unterm_tail, forbidden_needle) in [
            (
                "https",
                format!(
                    "https://ci_bot:{}",
                    "EofTruncatedUrlSecret987654!".repeat(1_800)
                ),
                "EofTruncatedUrlSecret",
            ),
            (
                "https",
                "https://admin:shortsec1!".to_string(),
                "shortsec1!",
            ),
            (
                "git+https",
                "git+https://token_user:TrailingAtNoHostSecret99@".to_string(),
                "TrailingAtNoHostSecret99",
            ),
        ] {
            let mut red_eof = StreamingOutputRedactor::new();
            let mut out_eof = String::new();
            let stream = format!("{benign_head}fetching {unterm_tail}");
            for chunk in stream.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
                red_eof.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out_eof);
                assert!(
                    !out_eof.contains(forbidden_needle),
                    "unterminated URL secret leaked mid-stream: {out_eof}"
                );
            }
            red_eof.finish(&mut out_eof);
            let expected_marker = format!("{scheme}://{REDACTED_URL_USERINFO}");
            assert!(
                out_eof.contains(&expected_marker),
                "expected `{expected_marker}` at finish() EOF, got: {out_eof}"
            );
            assert!(
                !out_eof.contains(forbidden_needle) && !out_eof.contains("ci_bot:"),
                "unterminated URL userinfo leaked at EOF: {out_eof}"
            );
        }

        // 3. Single-token carry cap (`> MAX_SINGLE_SECRET_CARRY_BYTES` = 128 KiB): unterminated
        //    URL authority containing `:` fails closed to `https://[REDACTED_URL_USERINFO]` and
        //    discards remaining secret token bytes until the next delimiter!
        let mut red_cap = StreamingOutputRedactor::new();
        let mut out_cap = String::new();
        let huge_pass = "CarryCapUrlSecretSegmentXYZ!".repeat(5_200); // ~145.6 KiB (> 128 KiB)
        let cap_stream = format!(
            "url=https://overflow_user:{huge_pass}@example.com/never_seen\nRESUMED_AFTER_URL_CAP\n"
        );
        for chunk in cap_stream.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_cap.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out_cap);
            assert!(
                !out_cap.contains("CarryCapUrlSecretSegmentXYZ")
                    && !out_cap.contains("overflow_user:"),
                "oversized URL userinfo leaked at carry cap: {out_cap}"
            );
        }
        red_cap.finish(&mut out_cap);
        assert!(
            out_cap.contains(&format!("https://{REDACTED_URL_USERINFO}")),
            "expected https://{REDACTED_URL_USERINFO} on carry-cap overflow: {out_cap}"
        );
        assert!(out_cap.contains("RESUMED_AFTER_URL_CAP"), "{out_cap}");
        assert!(
            !out_cap.contains("CarryCapUrlSecretSegmentXYZ"),
            "{out_cap}"
        );

        // 4. Multi-KiB URL userinfo straddling `MAX_OUTPUT` (`200_000` bytes) via real `pump_pipe`
        //    (both resolved `@example.com` past `MAX_OUTPUT` AND unterminated at EOF past `MAX_OUTPUT`):
        let log_line = "normal-apply-log-entry-0123456789abcdefghijklmno\n"; // 49 bytes
        let prefix_196k = log_line.repeat(4_000); // 196,000 bytes (< MAX_OUTPUT)
        assert!(prefix_196k.len() < MAX_OUTPUT);

        // 4a. Resolved past `MAX_OUTPUT`: spans ~196,000..216,000 across 8 KiB pipe reads.
        {
            let registry = new_registry();
            let run_id = "run-url-max-output-resolved".to_string();
            registry.lock().await.insert(
                run_id.clone(),
                ApplyRun {
                    id: run_id.clone(),
                    prompt: "url max_output resolved".into(),
                    status: ApplyStatus::Running,
                    output: String::new(),
                    exit_code: None,
                    shadow_path: None,
                    base_revision: None,
                    diff: None,
                },
            );
            let (mut tx, rx) = tokio::io::duplex(64 * 1024);
            let pump = tokio::spawn(pump_pipe(Some(rx), registry.clone(), run_id.clone()));
            let straddle_secret = "StraddleMaxOutResolvedSecret!".repeat(700); // ~20.3 KiB
            let mut payload = prefix_196k.clone().into_bytes();
            payload.extend_from_slice(
                format!(
                    "https://max_user:{straddle_secret}@example.com/hook\nPOST_STRADDLE_URL_OK\n"
                )
                .as_bytes(),
            );
            for part in payload.chunks(PIPE_READ_CHUNK_BYTES) {
                tokio::io::AsyncWriteExt::write_all(&mut tx, part)
                    .await
                    .unwrap();
            }
            drop(tx);
            pump.await.unwrap();
            let out = get(&registry, &run_id).await.unwrap().output;
            assert!(out.len() <= MAX_OUTPUT, "len={}", out.len());
            assert!(out.contains("POST_STRADDLE_URL_OK"), "{out}");
            assert!(
                out.contains("https://max_user:[REDACTED]@example.com/hook"),
                "{out}"
            );
            assert!(!out.contains("StraddleMaxOutResolvedSecret"), "{out}");
        }

        // 4b. Unterminated past `MAX_OUTPUT`: spans ~196,000..216,000 and hits EOF without `@host`.
        {
            let registry = new_registry();
            let run_id = "run-url-max-output-unterm".to_string();
            registry.lock().await.insert(
                run_id.clone(),
                ApplyRun {
                    id: run_id.clone(),
                    prompt: "url max_output unterm".into(),
                    status: ApplyStatus::Running,
                    output: String::new(),
                    exit_code: None,
                    shadow_path: None,
                    base_revision: None,
                    diff: None,
                },
            );
            let (mut tx, rx) = tokio::io::duplex(64 * 1024);
            let pump = tokio::spawn(pump_pipe(Some(rx), registry.clone(), run_id.clone()));
            let unterm_secret = "StraddleMaxOutUntermSecret!".repeat(750); // ~20.25 KiB
            let mut payload = prefix_196k.into_bytes();
            payload.extend_from_slice(format!("https://max_unterm:{unterm_secret}").as_bytes());
            for part in payload.chunks(PIPE_READ_CHUNK_BYTES) {
                tokio::io::AsyncWriteExt::write_all(&mut tx, part)
                    .await
                    .unwrap();
            }
            drop(tx);
            pump.await.unwrap();
            let out = get(&registry, &run_id).await.unwrap().output;
            assert!(out.len() <= MAX_OUTPUT, "len={}", out.len());
            assert!(
                out.contains(&format!("https://{REDACTED_URL_USERINFO}")),
                "expected fail-closed https://{REDACTED_URL_USERINFO} straddling MAX_OUTPUT: {out}"
            );
            assert!(
                !out.contains("StraddleMaxOutUntermSecret") && !out.contains("max_unterm:"),
                "{out}"
            );
        }

        // 5. Normal non-credential `https://example.com/long/path...` (> 72 KiB single-line path)
        //    streams cleanly incrementally BEFORE `finish()` is called once `/` terminates authority!
        let mut red_benign = StreamingOutputRedactor::new();
        let mut out_benign = String::new();
        let long_path = format!(
            "https://example.com/{}",
            "long/non_credential_path_segment/".repeat(2_400)
        ); // ~81.6 KiB
        for chunk in long_path.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_benign.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out_benign);
        }
        assert!(
            out_benign.starts_with("https://example.com/long/non_credential_path_segment/"),
            "non-credential URL must stream incrementally once `/` arrives before finish(), got len={}",
            out_benign.len()
        );
        red_benign.finish(&mut out_benign);
        assert_eq!(out_benign, long_path);
    }

    #[test]
    fn p0_g_streaming_redactor_url_special_chars_host_port_eof_until_closing_quote_and_8char_floor()
    {
        // 1. Password containing `/`, `?`, `#`, `[`, `]`, `)` after `scheme://user:` held across
        //    chunks until `@host` closes, never flushing secret prefix mid-stream!
        let mut red_url = StreamingOutputRedactor::new();
        let mut out_url = String::new();
        let head = "log-entry-0123456789abcdefghijklmnop\n".repeat(1_200);
        let special_pw = "Sec/ret?Part#One[Two]Three)Four99".repeat(600);
        let stream = format!(
            "{head}dsn=postgres://svc_user:{special_pw}@db.internal:5432/app\nAFTER_SPECIAL_URL\n"
        );
        for chunk in stream.as_bytes().chunks(4_096) {
            red_url.push_chunk(std::str::from_utf8(chunk).unwrap(), &mut out_url);
            assert!(
                !out_url.contains("Sec/ret?Part") && !out_url.contains("Three)Four99"),
                "special-char URL password leaked mid-stream: {out_url}"
            );
        }
        red_url.finish(&mut out_url);
        assert!(out_url.contains("AFTER_SPECIAL_URL"), "{out_url}");
        assert!(
            !out_url.contains("Sec/ret?Part") && !out_url.contains("Three)Four99"),
            "special-char URL password leaked after finish: {out_url}"
        );

        // 2. `http://127.0.0.1:3000` (and IPv6 `http://[::1]:3000`) at EOF is NOT rewritten to
        //    `http://[REDACTED_URL_USERINFO]`!
        for benign_eof in [
            "Server listening on http://127.0.0.1:3000",
            "Ready at https://localhost:8443",
            "Bound to http://[::1]:3000",
        ] {
            let mut r = StreamingOutputRedactor::new();
            let mut o = String::new();
            r.push_chunk(benign_eof, &mut o);
            r.finish(&mut o);
            assert_eq!(
                o, benign_eof,
                "benign host:port at EOF must not be rewritten: {o}"
            );
        }

        // 3. Oversized (> 128 KiB) space-containing quoted secret with `\"` escapes:
        //    `UntilClosingQuote` emits closing quote on forced 128 KiB flush and discards past
        //    spaces and `\"` escapes until the real unescaped closing quote!
        let mut red_qspace = StreamingOutputRedactor::new();
        let mut out_qspace = String::new();
        red_qspace.push_chunk("{\"api_secret\":\"", &mut out_qspace);
        let huge_with_spaces = "ChunkSecretWith Spaces And \\\"EscapedQuote\\\" ".repeat(3_200); // ~140 KiB
        assert!(huge_with_spaces.len() > MAX_SINGLE_SECRET_CARRY_BYTES + 4_096);
        for part in huge_with_spaces.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            red_qspace.push_chunk(std::str::from_utf8(part).unwrap(), &mut out_qspace);
        }
        assert!(red_qspace.discarding_oversized_token);
        // Split a `\"` escape directly across a chunk boundary!
        red_qspace.push_chunk("still secret before split backslash \\", &mut out_qspace);
        red_qspace.push_chunk(
            "\" and secret after escaped quote until real close\",\"ok\":true}\nAFTER_SPACE_QUOTE_OK\n",
            &mut out_qspace,
        );
        red_qspace.finish(&mut out_qspace);
        assert!(
            out_qspace.contains("{\"api_secret\":\"[REDACTED]\",\"ok\":true}"),
            "expected well-formed closed quote JSON after >128 KiB space secret: {out_qspace}"
        );
        assert!(out_qspace.contains("AFTER_SPACE_QUOTE_OK"), "{out_qspace}");
        for forbidden in [
            "ChunkSecretWith",
            "EscapedQuote",
            "still secret before split",
            "secret after escaped quote",
        ] {
            assert!(
                !out_qspace.contains(forbidden),
                "oversized space-containing quoted secret leaked `{forbidden}`: {out_qspace}"
            );
        }

        // 4. `UNCLOSED_SENSITIVE_VALUE_RE` quoted-value floor lowered to `{8,}` with `\.` escapes at EOF.
        for (eof_unclosed, leaked) in [
            ("password=\"Short8Ch", "Short8Ch"),
            ("api_key='NineChars", "NineChars"),
            ("secret=\"Esc\\\"Quo99", "Quo99"),
        ] {
            let mut r = StreamingOutputRedactor::new();
            let mut o = String::new();
            r.push_chunk(eof_unclosed, &mut o);
            r.finish(&mut o);
            assert!(
                !o.contains(leaked) && o.contains("[REDACTED]"),
                "8+ char unclosed quoted secret `{eof_unclosed}` leaked at EOF: {o}"
            );
        }

        // 5. `P1 #3`: Short and oversized (> 128 KiB) bracketed quoted sensitive values (`[` / `]`)
        //    never bypass `QUOTED_SENSITIVE_KV_RE` / `UNCLOSED_SENSITIVE_VALUE_RE`, never leak up to
        //    128 KiB of prefix secret bytes before `UntilClosingQuote`, and stay strictly idempotent!
        let short_bracket_json = "{\"api_secret\":\"ABCDEFGH[IJKLMNOPQRSTUVWX\",\"ok\":true}\n";
        let mut r_short = StreamingOutputRedactor::new();
        let mut o_short = String::new();
        r_short.push_chunk(short_bracket_json, &mut o_short);
        r_short.finish(&mut o_short);
        assert!(
            !o_short.contains("ABCDEFGH[IJKLMNOPQRSTUVWX") && o_short.contains("[REDACTED]"),
            "short bracketed secret leaked in apply redactor: {o_short}"
        );
        // Second pass idempotency on `redact_stream_segment`.
        let o_short_again = redact_stream_segment(&o_short, true);
        assert_eq!(
            o_short_again, o_short,
            "redact_stream_segment must remain idempotent after bracketed secret redaction"
        );

        let mut r_big_bracket = StreamingOutputRedactor::new();
        let mut o_big_bracket = String::new();
        r_big_bracket.push_chunk(
            "[warn] couldn't auth: {\"api_secret\":\"",
            &mut o_big_bracket,
        );
        let big_bracket_secret = "BracketSecretPrefix[Chunk99]WithSpaces ".repeat(3_800); // ~148 KiB (> 128 KiB)
        assert!(big_bracket_secret.len() > MAX_SINGLE_SECRET_CARRY_BYTES + 8_192);
        for part in big_bracket_secret.as_bytes().chunks(PIPE_READ_CHUNK_BYTES) {
            r_big_bracket.push_chunk(std::str::from_utf8(part).unwrap(), &mut o_big_bracket);
            assert!(
                !o_big_bracket.contains("BracketSecretPrefix")
                    && !o_big_bracket.contains("[Chunk99]"),
                "oversized bracketed secret leaked prefix bytes before UntilClosingQuote: {o_big_bracket}"
            );
        }
        assert!(r_big_bracket.discarding_oversized_token);
        r_big_bracket.push_chunk(
            "tail[still_secret]until_quote\",\"after\":1}\nAFTER_BIG_BRACKET_OK\n",
            &mut o_big_bracket,
        );
        r_big_bracket.finish(&mut o_big_bracket);
        assert!(
            !o_big_bracket.contains("BracketSecretPrefix")
                && !o_big_bracket.contains("still_secret")
                && o_big_bracket.contains("AFTER_BIG_BRACKET_OK"),
            "oversized bracketed secret leaked: {o_big_bracket}"
        );
    }

    #[tokio::test]
    async fn compiling_candidate_with_failing_unit_test_is_rejected_before_stage_and_merge() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join("src")).unwrap();
        std::fs::write(
            project.path().join("Cargo.toml"),
            "[package]\nname = \"apply-test-gate-fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let initial_lib = "pub fn compute() -> u32 { 42 }\n";
        std::fs::write(project.path().join("src/lib.rs"), initial_lib).unwrap();

        let repo = git2::Repository::init(project.path()).unwrap();
        let sig = git2::Signature::now("Apply Test", "apply@example.test").unwrap();
        let mut idx = repo.index().unwrap();
        idx.add_path(Path::new("Cargo.toml")).unwrap();
        idx.add_path(Path::new("src/lib.rs")).unwrap();
        idx.write().unwrap();
        let tree_id = idx.write_tree().unwrap();
        let tree = repo.find_tree(tree_id).unwrap();
        let base_oid = repo
            .commit(Some("HEAD"), &sig, &sig, "init crate", &tree, &[])
            .unwrap()
            .to_string();

        // 1. `finalize_run` rejects a diff that compiles (`cargo check` passes)
        //    but fails a unit test (`#[test] fn fail() { panic!() }`) with `test_failed:`.
        let registry = new_registry();
        let staged = stage_run(
            "introduce failing test".to_string(),
            project.path().to_path_buf(),
            registry.clone(),
        )
        .await
        .expect("stage_run must succeed");
        let broken_test_src = concat!(
            "pub fn compute() -> u32 { 42 }\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    #[test]\n",
            "    fn fail() {\n",
            "        panic!(\"unit_test_gate_canary_panic\");\n",
            "    }\n",
            "}\n",
        );
        std::fs::write(staged.shadow_path.join("src/lib.rs"), broken_test_src).unwrap();

        // Confirm `cargo check` alone passes on this candidate!
        assert!(matches!(
            cargo_check_shadow(&staged.shadow_path, project.path()).await,
            CompileGate::Passed
        ));

        let verification =
            finalize_run(&staged.shadow_path, &staged.base_revision, project.path()).await;
        match verification {
            RunVerification::Rejected(ref reason) => {
                assert!(
                    reason.starts_with("test_failed: "),
                    "expected test_failed rejection, got: {reason}"
                );
                assert!(
                    reason.contains("fail"),
                    "expected failing test details in rejection, got: {reason}"
                );
            }
            other => panic!("expected Rejected(test_failed), got: {other:?}"),
        }
        let shadow1 = staged.shadow_path.clone();
        drop(staged.guard);
        finalize_exit_with_cleanup(
            &registry,
            &staged.id,
            Some(0),
            Some(verification),
            project.path(),
        )
        .await;
        assert!(!shadow1.exists());

        // 2. Defense-in-depth at `commit_staged` (`:2505`): even if a caller manually marks
        //    an unverified `Staged` run in `registry` bypassing `finalize_run`, `commit_staged`
        //    executes the test gate and REJECTS the candidate before `merge_shadow`!
        let staged2 = stage_run(
            "bypass finalize_run attempt".to_string(),
            project.path().to_path_buf(),
            registry.clone(),
        )
        .await
        .expect("second stage_run must succeed");
        std::fs::write(staged2.shadow_path.join("src/lib.rs"), broken_test_src).unwrap();
        let raw_diff = verify_staged_diff(&staged2.shadow_path, &staged2.base_revision)
            .unwrap()
            .unwrap();
        let bypass_digest = raw_diff.digest.clone();
        let bypass_id = staged2.id.clone();
        if let Some(run) = registry.lock().await.get_mut(&bypass_id) {
            run.status = ApplyStatus::Staged;
            run.exit_code = Some(0);
            run.diff = Some(raw_diff);
        }
        drop(staged2.guard);

        let merge_err = commit_staged(&registry, &bypass_id, &bypass_digest, project.path())
            .await
            .expect_err("commit_staged must reject candidate failing unit tests before merge");
        match merge_err {
            CommitError::NotStaged(ApplyStatus::Rejected(reason)) => {
                assert!(
                    reason.starts_with("test_failed: "),
                    "expected test_failed rejection from commit_staged, got: {reason}"
                );
            }
            other => {
                panic!("expected CommitError::NotStaged(Rejected(test_failed)), got: {other:?}")
            }
        }
        assert_eq!(
            std::fs::read_to_string(project.path().join("src/lib.rs")).unwrap(),
            initial_lib,
            "live checkout src/lib.rs must remain untouched when test gate rejects merge"
        );
        assert_eq!(read_head_oid(project.path()).unwrap(), base_oid);
    }

    #[test]
    fn apply_redactor_uses_token_boundary_key_matching_and_preserves_non_secret_booleans() {
        let benign_payload = concat!(
            "{\"author\":\"Jane Developer\",\"co_author\":\"Alex Builder\",",
            "\"tokenizer\":\"cl100k_base_ calibrated\",\"session_id\":\"session-9876543210\",",
            "\"bypass\":\"fast_local_route_enabled\",\"token_count\":4096,",
            "\"auth_enabled\":true,\"token_valid\":false,\"has_credentials\":false}\n"
        );
        let mut redactor = StreamingOutputRedactor::new();
        let mut out = String::new();
        redactor.push_chunk(benign_payload, &mut out);
        redactor.finish(&mut out);
        assert_eq!(
            out, benign_payload,
            "benign token-boundary keys and boolean flags must never be replaced with [REDACTED]: {out}"
        );

        let mixed = "{\"author\":\"Jane Developer\",\"api_secret\":\"SuperSecretValue9988\",\"auth_enabled\":true,\"access_token\":\"tok_live_abcdefghijklmnop\"}\n";
        let scrubbed = redact_stream_segment(mixed, true);
        assert!(
            scrubbed.contains("\"author\":\"Jane Developer\""),
            "{scrubbed}"
        );
        assert!(scrubbed.contains("\"auth_enabled\":true"), "{scrubbed}");
        assert!(
            scrubbed.contains("\"api_secret\":\"[REDACTED]\""),
            "{scrubbed}"
        );
        assert!(!scrubbed.contains("SuperSecretValue9988"), "{scrubbed}");
        assert!(
            !scrubbed.contains("tok_live_abcdefghijklmnop"),
            "{scrubbed}"
        );
    }

    #[test]
    fn apply_guard_finalizers_fail_closed_and_kill_on_lingering_descendants_or_unknown_accounting()
    {
        // 1. Clean shadow gate guard disarms cleanly.
        let mut clean_gate = crate::tools::process_guard::ProcessGroupGuard::new(None);
        assert!(finalize_shadow_gate_guard("compile gate", &mut clean_gate).is_ok());
        assert!(!clean_gate.is_armed());
        assert!(clean_gate.was_disarmed_cleanly_for_test());
        assert!(!clean_gate.was_killed_for_test());

        // 2. Shadow gate guard with simulated active descendants kills instead of disarming and returns Unavailable.
        let mut active_gate = crate::tools::process_guard::ProcessGroupGuard::new(None);
        active_gate.set_simulated_active_job_processes_for_test(true);
        match finalize_shadow_gate_guard("compile gate", &mut active_gate) {
            Err(CompileGate::Unavailable(msg)) => {
                assert!(msg.contains("lingering descendant processes"), "{msg}");
            }
            _ => panic!("expected CompileGate::Unavailable"),
        }
        assert!(!active_gate.is_armed());
        assert!(active_gate.was_killed_for_test());
        assert!(!active_gate.was_disarmed_cleanly_for_test());

        // 3. Shadow gate guard with simulated job-accounting failure ALSO kills and returns Unavailable.
        let mut unknown_gate = crate::tools::process_guard::ProcessGroupGuard::new(None);
        unknown_gate.set_simulated_job_accounting_unknown_for_test(true);
        match finalize_shadow_gate_guard("test gate", &mut unknown_gate) {
            Err(CompileGate::Unavailable(msg)) => {
                assert!(msg.contains("unverified job accounting"), "{msg}");
            }
            _ => panic!("expected CompileGate::Unavailable"),
        }
        assert!(!unknown_gate.is_armed());
        assert!(unknown_gate.was_killed_for_test());
        assert!(!unknown_gate.was_disarmed_cleanly_for_test());

        // 4. Staged apply guard finalizer kills and flags failure on both active descendants and unknown accounting.
        let mut staged_clean = crate::tools::process_guard::ProcessGroupGuard::new(None);
        assert!(!finalize_staged_apply_guard(&mut staged_clean, false));
        assert!(staged_clean.was_disarmed_cleanly_for_test());
        assert!(!staged_clean.was_killed_for_test());

        let mut staged_active = crate::tools::process_guard::ProcessGroupGuard::new(None);
        staged_active.set_simulated_active_job_processes_for_test(true);
        assert!(finalize_staged_apply_guard(&mut staged_active, false));
        assert!(staged_active.was_killed_for_test());
        assert!(!staged_active.was_disarmed_cleanly_for_test());

        let mut staged_unknown = crate::tools::process_guard::ProcessGroupGuard::new(None);
        staged_unknown.set_simulated_job_accounting_unknown_for_test(true);
        assert!(finalize_staged_apply_guard(&mut staged_unknown, false));
        assert!(staged_unknown.was_killed_for_test());
        assert!(!staged_unknown.was_disarmed_cleanly_for_test());
    }
}
