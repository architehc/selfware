//! Task Checkpointing & Persistence
//!
//! Enables resumable long-running tasks by saving state to disk.
//! Captures:
//! - Task description and status
//! - Conversation messages
//! - Tool call history with timing
//! - Git state for reproducibility
//! - Error logs for debugging
//!
//! Checkpoints are stored as JSON files and can be resumed with `Agent::resume()`.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;

use crate::api::types::Message;
use crate::safety::redact;

/// Envelope that wraps a checkpoint with an integrity checksum.
///
/// The `sha256` field holds the hex-encoded SHA-256 hash of `payload` (the
/// compact-JSON serialized checkpoint data).  On load, the hash is recomputed
/// and compared to detect corruption or tampering.
#[derive(Debug, Serialize, Deserialize)]
struct CheckpointEnvelope {
    /// SHA-256 hex digest of the `payload` string
    sha256: String,
    /// The checkpoint data serialized as a JSON value
    payload: serde_json::Value,
}

impl CheckpointEnvelope {
    fn hmac_key_default_path() -> PathBuf {
        dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("selfware")
            .join("checkpoint_hmac_key")
    }

    /// Load an existing 32-byte HMAC key from `path` or generate and atomically
    /// persist a new one under an advisory file lock.
    ///
    /// Never falls back to an unpersisted in-memory key: if acquiring the lock,
    /// reading an existing file, or persisting a newly generated key fails,
    /// returns `Err` so callers never write a checkpoint whose HMAC cannot be
    /// verified by a subsequent process.
    pub(crate) fn load_or_create_hmac_key_at(path: &std::path::Path) -> Result<[u8; 32]> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_checkpoint_dir(parent)
                .with_context(|| format!("Failed to secure HMAC key directory {:?}", parent))?;
        }
        let _key_lock = FileLock::acquire(path).with_context(|| {
            format!(
                "Failed to acquire the checkpoint HMAC key lock at {:?}",
                path
            )
        })?;

        match fs::symlink_metadata(path) {
            Ok(_) => {
                let key = Self::read_regular_hmac_key_bytes(path)?;
                let arr: [u8; 32] = key.as_slice().try_into().map_err(|_| {
                    anyhow::anyhow!(
                        "Corrupt checkpoint HMAC key at {:?} (expected 32 bytes, found {}); refusing to overwrite",
                        path,
                        key.len()
                    )
                })?;
                return Ok(arr);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("Failed to inspect checkpoint HMAC key at {:?}", path)
                });
            }
        }

        let mut key = [0u8; 32];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut key);
        Self::persist_hmac_key(path, &key)?;
        Ok(key)
    }

    fn read_regular_hmac_key_bytes(path: &std::path::Path) -> Result<Vec<u8>> {
        let file = open_regular_checkpoint_file(path, "checkpoint HMAC key")?;
        let mut key = Vec::with_capacity(33);
        file.take(33)
            .read_to_end(&mut key)
            .with_context(|| format!("Failed to read checkpoint HMAC key at {:?}", path))?;
        Ok(key)
    }

    pub(crate) fn verify_persisted_hmac_key(
        path: &std::path::Path,
        expected_key: &[u8],
    ) -> Result<()> {
        let read_back = Self::read_regular_hmac_key_bytes(path)?;
        if read_back.as_slice() != expected_key {
            bail!(
                "Durable checkpoint HMAC key read-back verification failed at {:?} (expected {} bytes matching generated key, found {} bytes)",
                path,
                expected_key.len(),
                read_back.len()
            );
        }
        Ok(())
    }

    /// Get or create the durable 32-byte HMAC key for checkpoint integrity
    /// verification. Caches the key in `OnceLock` ONLY after it has been
    /// durably read from or persisted to disk.
    fn get_hmac_key() -> Result<[u8; 32]> {
        static CACHED_KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
        if let Some(key) = CACHED_KEY.get() {
            return Ok(*key);
        }
        let key = Self::load_or_create_hmac_key_at(&Self::hmac_key_default_path())?;
        let _ = CACHED_KEY.set(key);
        Ok(*CACHED_KEY.get().unwrap_or(&key))
    }

    /// Persist the HMAC key to disk with appropriate permissions and verify durable read-back.
    fn persist_hmac_key(path: &std::path::Path, key: &[u8]) -> Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            ensure_private_checkpoint_dir(parent)
                .with_context(|| format!("Failed to secure HMAC key directory {:?}", parent))?;
        }
        write_bytes_atomically(path, key, 0o600)
            .with_context(|| format!("Failed to atomically persist HMAC key to {:?}", path))?;
        Self::verify_persisted_hmac_key(path, key)?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn wrap_with_key_path(
        payload: serde_json::Value,
        key_path: &std::path::Path,
    ) -> Result<Self> {
        let key = Self::load_or_create_hmac_key_at(key_path)?;
        Self::wrap_with_key(payload, &key)
    }

    fn wrap_with_key(payload: serde_json::Value, key: &[u8; 32]) -> Result<Self> {
        use hmac::{Hmac, Mac};
        let canonical =
            serde_json::to_string(&payload).context("Failed to serialize payload for hashing")?;

        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC can take key of any size");
        mac.update(canonical.as_bytes());
        let hash = hex::encode(mac.finalize().into_bytes());
        Ok(Self {
            sha256: hash,
            payload,
        })
    }

    /// Create a new envelope by computing the HMAC-SHA-256 hash of the payload.
    fn wrap(payload: serde_json::Value) -> Result<Self> {
        let key = Self::get_hmac_key()?;
        Self::wrap_with_key(payload, &key)
    }

    #[cfg(test)]
    pub(crate) fn verify_with_key_path(&self, key_path: &std::path::Path) -> Result<()> {
        let key = Self::load_or_create_hmac_key_at(key_path)?;
        self.verify_with_key(&key)
    }

    fn verify_with_key(&self, key: &[u8; 32]) -> Result<()> {
        use hmac::{Hmac, Mac};
        let provided_bytes = hex::decode(&self.sha256).map_err(|_| {
            anyhow::anyhow!("Checkpoint integrity check failed: invalid HMAC format")
        })?;
        let canonical = serde_json::to_string(&self.payload)
            .context("Failed to serialize payload for verification")?;

        let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC can take key of any size");
        mac.update(canonical.as_bytes());
        mac.verify_slice(&provided_bytes).map_err(|_| {
            anyhow::anyhow!("Checkpoint integrity check failed: HMAC verification mismatch")
        })?;
        Ok(())
    }

    /// Verify the integrity of the envelope by recomputing the HMAC.
    fn verify(&self) -> Result<()> {
        let key = Self::get_hmac_key()?;
        self.verify_with_key(&key)
    }
}

/// Current version of the checkpoint format
pub const CURRENT_CHECKPOINT_VERSION: u32 = 1;

fn default_version() -> u32 {
    0 // Legacy checkpoints have version 0
}

/// Status of a task checkpoint
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    InProgress,
    Completed,
    #[serde(rename = "completed_with_caveat")]
    CompletedWithCaveat,
    Failed,
    Paused,
}

/// A memory entry for serialization
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoryEntry {
    pub timestamp: String,
    pub role: String,
    pub content: String,
    pub token_estimate: usize,
}

/// Log of a tool execution
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCallLog {
    pub timestamp: DateTime<Utc>,
    pub tool_name: String,
    pub arguments: String,
    pub result: Option<String>,
    pub success: bool,
    pub duration_ms: Option<u64>,
}

/// Result of a visual verification check (used for verification results)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerificationResult {
    pub passed: bool,
    pub confidence: f32,         // VLM confidence score
    pub explanation: String,     // Why it passed/failed
    pub screenshot_hash: String, // For detecting stale screens
}

/// A persistent visual assertion that gates task progression.
/// Can be used both for pending assertions (to verify) and completed assertions (in history).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VisualAssertion {
    pub id: String,                       // Unique identifier for this assertion
    pub description: String,              // What to look for
    pub screenshot_path: Option<PathBuf>, // Path to reference screenshot
    pub verified: bool,                   // Whether this assertion has been verified
    pub verification_result: Option<VerificationResult>,
    pub created_at: DateTime<Utc>,
    pub verified_at: Option<DateTime<Utc>>,
    // Legacy fields for backward compatibility
    pub step: Option<usize>,
    pub tool_name: Option<String>,
    pub expected: Option<String>,
    pub observed: Option<String>,
    pub passed: Option<bool>,
    pub confidence: Option<f64>,
    pub screenshot_hash_legacy: Option<String>,
    pub timestamp: Option<DateTime<Utc>>,
}

/// Log of an error during execution
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ErrorLog {
    pub timestamp: DateTime<Utc>,
    pub step: usize,
    pub error: String,
    pub recovered: bool,
}

/// Git state at checkpoint time
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitCheckpointInfo {
    pub branch: String,
    pub commit_hash: String,
    pub dirty: bool,
    pub staged_files: Vec<String>,
    pub modified_files: Vec<String>,
}

/// Input/output/reasoning split of a checkpoint's `cumulative_tokens` (N7).
/// Only the total used to be persisted, so a resumed run restored `total`
/// while `input`/`output` restarted at 0 and the reported usage no longer
/// added up (b3_resume: total 1,828,444 vs input+output 1,502,325 — the gap
/// was exactly the first segment's 326,119).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CumulativeTokenSplit {
    #[serde(default)]
    pub input: usize,
    #[serde(default)]
    pub output: usize,
    /// Reasoning tokens, when the provider reported any.
    #[serde(default)]
    pub reasoning: Option<usize>,
}

/// Anti-thrash guard counters persisted across resume. These are in-memory on
/// the agent and otherwise reset to 0 on every restart — so a watchdog that
/// auto-resumes a crash-looping task would hand it fresh rope forever, turning
/// crash-loops into amnesiac infinite loops. Persisting them lets the guards
/// (prefill breaker, mutation-gate abort, no-action abort) fire ACROSS resumes.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct GuardCounters {
    #[serde(default)]
    pub consecutive_no_action_prompts: usize,
    #[serde(default)]
    pub mutation_gate_rejections: usize,
    #[serde(default)]
    pub prefill_400_count: usize,
    /// Verification ledger (external review finding: stale verification
    /// after resume). Without these, a resumed task restarted all three
    /// counters at 0 — `last_successful >= mutation_sequence` held
    /// immediately, so the completion gate treated UNVERIFIED pre-checkpoint
    /// edits as verified.
    #[serde(default)]
    pub mutation_sequence: usize,
    #[serde(default)]
    pub last_successful_verification_mutation_sequence: usize,
    #[serde(default)]
    pub last_failed_verification_mutation_sequence: usize,
    /// Summary of the most recent failed verification, for the gate's
    /// refusal message after resume.
    #[serde(default)]
    pub last_failed_verification_summary: Option<String>,
    /// Outstanding verification failures with the scope and check identity
    /// each concerned.
    ///
    /// The summary string above survived resume but the structure did not, so
    /// a resumed run could no longer tell a failure in its OWN project from one
    /// in an enclosing workspace — every restored failure blocked. Persisting
    /// the records keeps the scoped gate working across a resume.
    #[serde(default)]
    pub verification_failures: crate::agent::verification_scope::VerificationLedger,
    /// Workspace state the verification credit above was earned against:
    /// the repository HEAD plus a content hash of every file the task wrote,
    /// taken when the checkpoint was built. Resume recomputes it and revokes
    /// the credit on any difference — a pass recorded before a pause says
    /// nothing about code another process changed while the task was paused.
    /// `None` when no credit exists, and on checkpoints written before the
    /// field existed; resume then revokes a nonzero credit conservatively.
    #[serde(default)]
    pub verification_fingerprint: Option<WorkspaceFingerprint>,
    /// Mutation sequence at which every post-edit check was NOT-RUN (no
    /// verifier this host can run; 0.8.2 validation D9b). Without it a
    /// resumed run on a host without the toolchain lost the waiver and the
    /// completion gate refused with a StaleVerification demand for a check
    /// that cannot run. `0` on older checkpoints (no waiver — conservative).
    #[serde(default)]
    pub last_not_run_verification_mutation_sequence: usize,
    /// Lifetime count of successful mutating tool calls. Restarting it at 0
    /// on resume made a task that had already edited look untouched: the
    /// completion gate refused outside git with EmptyDiff, and the
    /// zero-edit stall guard and failure classification misfired. `None`
    /// on older checkpoints — resume then counts the persisted tool log.
    #[serde(default)]
    pub mutating_tool_call_count: Option<usize>,
    /// Lifetime count of all attempted tool calls (failure classification).
    /// `None` on older checkpoints — resume then counts the tool log.
    #[serde(default)]
    pub total_tool_call_count: Option<usize>,
    /// Consecutive StaleVerification refusals (drives the harness's own
    /// verification rescue).
    #[serde(default)]
    pub consecutive_stale_verification: usize,
    /// Lifetime progress-guard fires (abort threshold and classification).
    #[serde(default)]
    pub progress_guard_fire_count: usize,
    /// Careful mode: a failure auto-recovery could not fix makes completion
    /// require an explicit verification. A resume must not drop that demand.
    #[serde(default)]
    pub rigor_mode: bool,
    /// Citation-gate correction rounds already spent (bounded per task).
    #[serde(default)]
    pub citation_correction_rounds: usize,
    /// This run's measured call shapes and largest draft, the inputs of the
    /// wrap-up forecast (`agent::call_forecast`). Without them a resumed run
    /// re-forecast from the fallbacks.
    #[serde(default)]
    pub forecast: ForecastMeasurements,
    /// A code review's file-coverage ledger and recorded findings
    /// (`agent::review_coverage`), so a resumed review continues from the
    /// files it already read. Absent outside reviews.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_coverage: Option<serde_json::Value>,
}

/// Upper bound on the call shapes a checkpoint carries (see
/// [`ForecastMeasurements::bounded`]).
pub const FORECAST_CALL_SHAPES_MAX: usize = 128;

/// The measured inputs of the wrap-up forecast, persisted across resume.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ForecastMeasurements {
    /// Completed model calls, oldest first, at most
    /// [`FORECAST_CALL_SHAPES_MAX`].
    #[serde(default)]
    pub call_shapes: Vec<crate::api::usage::CallShape>,
    /// Largest completion size of a call that produced a draft.
    #[serde(default)]
    pub draft_completion_tokens: Option<u64>,
}

impl ForecastMeasurements {
    /// Keep at most [`FORECAST_CALL_SHAPES_MAX`] shapes: the newest ones,
    /// plus the slowest decode sample however old — the forecast's decode
    /// rate is the SLOWEST long call measured, and dropping it would make a
    /// resumed forecast optimistic. Order is preserved (the newest shape
    /// sets the prompt size).
    pub fn bounded(
        mut call_shapes: Vec<crate::api::usage::CallShape>,
        draft_completion_tokens: Option<u64>,
    ) -> Self {
        if call_shapes.len() > FORECAST_CALL_SHAPES_MAX {
            let min_completion = crate::agent::call_forecast::DECODE_SAMPLE_MIN_COMPLETION;
            let slowest = call_shapes
                .iter()
                .enumerate()
                .filter(|(_, c)| c.completion_tokens >= min_completion && c.elapsed_ms > 0)
                .min_by(|(_, a), (_, b)| {
                    let rate = |c: &crate::api::usage::CallShape| {
                        c.completion_tokens as f64 / c.elapsed_ms as f64
                    };
                    rate(a).total_cmp(&rate(b))
                })
                .map(|(i, _)| i);
            let cut = call_shapes.len() - FORECAST_CALL_SHAPES_MAX;
            match slowest {
                Some(i) if i < cut => {
                    let keep = call_shapes[i];
                    call_shapes.drain(..=cut);
                    call_shapes.insert(0, keep);
                }
                _ => {
                    call_shapes.drain(..cut);
                }
            }
        }
        Self {
            call_shapes,
            draft_completion_tokens,
        }
    }
}

/// Content identity of the files a task wrote, plus the repository HEAD, at
/// the moment a checkpoint carrying verification credit was built. See
/// [`GuardCounters::verification_fingerprint`].
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkspaceFingerprint {
    /// Full HEAD commit sha of the repository containing the workspace root,
    /// `None` outside a git repository (or with an unborn HEAD).
    #[serde(default)]
    pub head: Option<String>,
    /// `(path as recorded in the tool log, sha256 hex of its bytes)` in
    /// first-write order; the digest is [`WorkspaceFingerprint::ABSENT`] for
    /// a path that does not exist (deleted files are state too).
    #[serde(default)]
    pub files: Vec<(String, String)>,
}

impl WorkspaceFingerprint {
    /// Digest recorded for a written path that no longer exists.
    pub const ABSENT: &'static str = "absent";
    /// Digest recorded for a path that is not a regular file (symlink,
    /// directory, gitlink, special node) or could not be read. Never compares
    /// equal to any digest (including itself) in [`Self::differences`], so
    /// verification credit is always revoked when a path cannot be hashed.
    pub const UNREADABLE: &'static str = "unreadable";

    /// Whether `digest` is a content-verifiable state (a regular-file digest
    /// or [`Self::ABSENT`]), as opposed to [`Self::UNREADABLE`].
    pub fn is_verifiable_digest(digest: &str) -> bool {
        !digest.is_empty() && digest != Self::UNREADABLE && !digest.starts_with("unreadable:")
    }

    /// Fingerprint `written` (paths as the tool log recorded them, relative
    /// ones resolved against `root`) and the HEAD of the repository at
    /// `root`. Hashing streams each file, so large outputs cost IO, not RAM.
    pub fn capture(root: &std::path::Path, written: &[String]) -> Self {
        use sha2::Digest;
        let files = written
            .iter()
            .map(|recorded| {
                let path = std::path::Path::new(recorded);
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    root.join(path)
                };
                let digest = match fs::symlink_metadata(&path) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::ABSENT.to_string(),
                    Ok(meta) if meta.file_type().is_file() => {
                        #[cfg(unix)]
                        let open_res = {
                            use std::os::unix::fs::OpenOptionsExt;
                            fs::OpenOptions::new()
                                .read(true)
                                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                                .open(&path)
                        };
                        #[cfg(not(unix))]
                        let open_res = fs::File::open(&path);
                        match open_res {
                            Ok(mut file)
                                if file
                                    .metadata()
                                    .map(|m| m.file_type().is_file())
                                    .unwrap_or(false) =>
                            {
                                let mut hasher = Sha256::new();
                                match std::io::copy(&mut file, &mut hasher) {
                                    Ok(_) => hex::encode(hasher.finalize()),
                                    Err(_) => Self::UNREADABLE.to_string(),
                                }
                            }
                            _ => Self::UNREADABLE.to_string(),
                        }
                    }
                    _ => Self::UNREADABLE.to_string(),
                };
                (recorded.clone(), digest)
            })
            .collect();
        Self {
            head: capture_head_sha(root),
            files,
        }
    }

    /// Human-readable list of what differs between `self` (stored) and
    /// `current`, for the resume note. Empty only when every entry is
    /// verifiable and equal.
    pub fn differences(&self, current: &WorkspaceFingerprint) -> Vec<String> {
        let mut out = Vec::new();
        if self.head != current.head {
            out.push(format!(
                "git HEAD moved ({} -> {})",
                self.head.as_deref().unwrap_or("none"),
                current.head.as_deref().unwrap_or("none")
            ));
        }
        for (path, digest) in &current.files {
            match self.files.iter().find(|(p, _)| p == path) {
                Some((_, stored))
                    if Self::is_verifiable_digest(stored)
                        && Self::is_verifiable_digest(digest)
                        && stored == digest => {}
                Some((_, stored))
                    if !Self::is_verifiable_digest(stored)
                        || !Self::is_verifiable_digest(digest) =>
                {
                    out.push(format!(
                        "{path} cannot be content-verified (symlink, directory, gitlink, or unreadable)"
                    ));
                }
                Some(_) => out.push(format!("{path} changed")),
                None => out.push(format!("{path} was not covered by the fingerprint")),
            }
        }
        for (path, _) in &self.files {
            if !current.files.iter().any(|(p, _)| p == path) {
                out.push(format!("{path} is no longer on record"));
            }
        }
        out
    }
}

/// Represents the delta/diff between two checkpoints
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointDelta {
    pub task_id: String,
    pub base_version: u32,
    pub target_version: u32,

    // Updates
    pub updated_at: DateTime<Utc>,
    pub status: Option<TaskStatus>,
    pub current_step: Option<usize>,
    pub current_iteration: Option<usize>,

    /// Full ledger state at the delta's target version.
    ///
    /// Not a diff: the ledger is append-only but its satisfaction marks mutate
    /// in place, so a "new obligations" list would lose discharges. Carrying
    /// the whole value is small and correct. Without it, an incremental save
    /// resumed with stale evidence while the full-save path looked fine.
    #[serde(default)]
    pub evidence_ledger: Option<crate::phi::ledger::Ledger>,

    // Context additions (we only append messages in the context window)
    pub new_messages: Vec<Message>,
    pub new_memory_entries: Vec<MemoryEntry>,
    pub new_tool_calls: Vec<ToolCallLog>,
    pub new_errors: Vec<ErrorLog>,
    pub new_visual_assertions: Vec<VisualAssertion>,

    pub updated_tokens: Option<usize>,
    // Cumulative budget consumption — carried in the delta so incremental saves
    // don't lose it (otherwise resume reconstructs a stale budget and resets it).
    #[serde(default)]
    pub cumulative_tokens: Option<usize>,
    /// Input/output/reasoning split of `cumulative_tokens` (N7).
    #[serde(default)]
    pub cumulative_token_split: Option<CumulativeTokenSplit>,
    #[serde(default)]
    pub elapsed_wall_secs: Option<u64>,
    #[serde(default)]
    pub cumulative_cost_usd: Option<f64>,
    #[serde(default)]
    pub guard_counters: Option<GuardCounters>,
    // Adaptive iteration-budget state and the chain-wide iteration total —
    // carried in the delta for the same reason as the budget totals above:
    // a grant firing between full saves must still survive a resume.
    #[serde(default)]
    pub effective_max_iterations: Option<usize>,
    #[serde(default)]
    pub extensions_granted: Option<usize>,
    #[serde(default)]
    pub cumulative_iterations: Option<usize>,
    /// Auto-continue chain count. The full save writes it; without it here a
    /// chain that advanced between full saves resumed with the older count
    /// and re-earned continuations the task had already spent.
    #[serde(default)]
    pub auto_continue_count: Option<usize>,
    /// Chain-wide agent-loop turn count (`TaskCheckpoint::cumulative_turns`).
    /// Moves every turn, so without it a delta-only save followed by a
    /// resume restored the base file's older count.
    #[serde(default)]
    pub cumulative_turns: Option<usize>,
    /// Turn-artifact sequence high-water mark. Without it a delta-only save
    /// followed by a resume restarted numbering from the base file's value
    /// and the resumed process overwrote `.selfware/turns/turn_NNNN.json`
    /// files the earlier segment had written.
    #[serde(default)]
    pub turn_artifact_seq: Option<usize>,
    /// Hard budget caps. A resume that tightened a cap (`--max-cost-usd`
    /// lower than the persisted one) followed by delta-only saves used to
    /// reload the older, HIGHER cap from the base file on the next resume.
    /// `None` means "unchanged"; a cap being REMOVED (Some -> None) cannot be
    /// encoded here and forces a full write instead.
    #[serde(default)]
    pub max_budget_tokens: Option<usize>,
    #[serde(default)]
    pub max_wall_secs: Option<u64>,
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    pub git_checkpoint: Option<GitCheckpointInfo>,

    // Visual assertion state (changes are always recorded, None means no change)
    pub pending_visual_assertion: Option<Option<VisualAssertion>>,
}

/// A complete checkpoint of task state
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskCheckpoint {
    #[serde(default = "default_version")]
    pub version: u32,
    pub task_id: String,
    pub task_description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub status: TaskStatus,
    pub current_step: usize,
    #[serde(default)]
    pub current_iteration: usize,
    /// Auto-continuation ("chain") count consumed by this task so far, so the
    /// bounded auto-continue enforcement survives a process restart: a resumed
    /// run keeps counting against `agent::loop_control::MAX_AUTO_CONTINUES`
    /// instead of getting a fresh budget of 3 chains per restart.
    #[serde(default)]
    pub auto_continue_count: usize,
    /// Highest turn-artifact sequence number (`.selfware/turns/turn_NNNN.json`)
    /// this task has reserved across every segment. A resumed process
    /// continues numbering after it, so artifact history is append-only
    /// across resume instead of each process restarting at `turn_0001`.
    /// `0` on checkpoints written before the field existed.
    #[serde(default)]
    pub turn_artifact_seq: usize,

    // Context state
    pub messages: Vec<Message>,
    pub memory_entries: Vec<MemoryEntry>,
    pub estimated_tokens: usize,

    /// Shadow-mode evidence ledger. `#[serde(default)]` so checkpoints written
    /// before it existed still load — an absent ledger is an empty one, which
    /// is honest: those sessions recorded nothing.
    #[serde(default)]
    pub evidence_ledger: crate::phi::ledger::Ledger,

    // Execution log
    pub tool_calls: Vec<ToolCallLog>,
    pub errors: Vec<ErrorLog>,

    // Visual assertions
    #[serde(default)]
    pub visual_assertions: Vec<VisualAssertion>,
    #[serde(default)]
    pub pending_visual_assertion: Option<VisualAssertion>, // Current assertion to verify

    // Git state
    pub git_checkpoint: Option<GitCheckpointInfo>,

    // Cumulative budget consumed across ALL run segments, so resume/recovery
    // cannot reset it (otherwise N resumes = N× the configured budget).
    /// Total tokens consumed so far across every segment of this task.
    #[serde(default)]
    pub cumulative_tokens: usize,
    /// The input/output/reasoning split of `cumulative_tokens`, so a resumed
    /// run's usage counters add up. `None` on checkpoints written before the
    /// field existed — resume then restores only the total (N7).
    #[serde(default)]
    pub cumulative_token_split: Option<CumulativeTokenSplit>,
    /// Active wall-clock seconds consumed so far across every segment (excludes
    /// time the task was paused/not running).
    #[serde(default)]
    pub elapsed_wall_secs: u64,
    /// Total USD cost consumed so far across every segment, so a resumed run
    /// keeps counting against `max_cost_usd` instead of resetting the cap.
    #[serde(default)]
    pub cumulative_cost_usd: f64,
    /// Anti-thrash guard counters carried across resume so a crash-looping task
    /// can't reset its way out of the guards on every restart.
    #[serde(default)]
    pub guard_counters: GuardCounters,

    /// The EFFECTIVE iteration cap at checkpoint time: the configured cap
    /// plus any adaptive +25% grants earned so far (`AgentLoop::max_iterations`).
    /// Restored on resume so a productive run's earned budget survives a
    /// restart instead of silently shrinking back to the configured cap
    /// (2026-09-22 long-horizon finding). `None` on legacy checkpoints —
    /// resume then keeps the configured cap, the pre-field behavior.
    #[serde(default)]
    pub effective_max_iterations: Option<usize>,
    /// Adaptive budget grants consumed when this checkpoint was written (the
    /// +25%×4 ceiling accounting in `AgentLoop::extend_budget_once`).
    /// Persisted alongside `effective_max_iterations` so a resumed run
    /// cannot re-earn grants already spent.
    #[serde(default)]
    pub extensions_granted: usize,
    /// Chain-wide iteration count at checkpoint time: the initial run plus
    /// every auto-continue/resume segment accumulated. The per-segment loop
    /// counter resets on resume for budget fairness; THIS total powers the
    /// end-of-run summary so a chained/resumed run reports the whole task's
    /// work, not just the final segment.
    #[serde(default)]
    pub cumulative_iterations: usize,
    /// Chain-wide agent-loop turn count: one per `step_started` progress
    /// event across every segment of the task (initial run, auto-continue
    /// chains, resumes). Restored on resume so the headless `num_turns` and
    /// the run summary's `turns` report the whole task — the same scope as
    /// `cumulative_iterations`, tokens and cost. `0` on checkpoints written
    /// before the field existed (those resume counting from 0).
    #[serde(default)]
    pub cumulative_turns: usize,

    /// Hard budget caps themselves, carried across resume. `AgentConfig` marks
    /// these `#[serde(skip)]` (CLI-only), so without persisting them here a
    /// resume that doesn't re-pass `--max-budget-tokens`/`--max-wall-secs`/
    /// `--max-cost-usd` would run uncapped — even though the cumulative
    /// consumption above is restored. Restored on resume unless the CLI
    /// overrides them.
    #[serde(default)]
    pub max_budget_tokens: Option<usize>,
    #[serde(default)]
    pub max_wall_secs: Option<u64>,
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    /// Workspace identity: the canonical absolute working directory the task
    /// was created in. Startup auto-resume (`--autocontinue`) requires an
    /// exact match against the CURRENT working directory, so a task created
    /// in one repository can never be pulled into another. `None` on legacy
    /// checkpoints written before the field existed — those are never
    /// auto-resumed (their provenance cannot be validated), only resumed by
    /// explicit `resume <id>`.
    #[serde(default)]
    pub project_root: Option<String>,
    /// The repository HEAD commit (full sha) when this task STARTED. The
    /// completion gate attributes committed work to the task only for
    /// commits reachable from HEAD but not from this baseline
    /// (`git log <baseline>..HEAD`) -- never by a commit-time window, which
    /// credited a fixture the user committed seconds before starting
    /// selfware as the agent's work (c24/c40 false VerifierTainted).
    /// Set once at task creation and never changed; persisted so a resumed
    /// task keeps the original baseline. `None` on legacy checkpoints and
    /// outside a git repository -- the gate then counts no committed paths.
    #[serde(default)]
    pub task_start_head: Option<String>,
    /// The working tree at task start (tracked files as on disk plus
    /// untracked, non-ignored ones) as a git TREE object id, written through
    /// a temporary index before any tool ran. A failing check is re-run on a
    /// checkout of it to tell a failure the task caused from one that was
    /// already there (`agent::preexisting_failure`). Write-once, persisted
    /// so a resumed task keeps it; `None` outside a git repository and on
    /// older checkpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_start_tree: Option<String>,
    /// Which backend produced this task: the endpoint (scheme, host, port
    /// and path only; userinfo and query are never stored) and the model, set
    /// once at task creation. Resuming under a different endpoint or model
    /// used to mix two runs silently (history and cost carried over); resume
    /// now warns on a mismatch (review, 0.9.1). `None` on older checkpoints.
    #[serde(default)]
    pub run_endpoint: Option<String>,
    #[serde(default)]
    pub run_model: Option<String>,
    /// The description the task was started with, when the user edited it
    /// mid-run (Tasks pane); `task_description` is then the edited one.
    /// Set at the first edit and never changed after. `None` = never edited
    /// (and on checkpoints written before the field existed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_task_description: Option<String>,
    /// Monotonic capability-dropping session taint state (`ML-04`), carried across
    /// checkpoint saves and resumes until an interactive foreground prompt declassifies it.
    #[serde(default)]
    pub session_taint: crate::safety::taint_airlock::SessionTaintState,
}

/// The endpoint as a checkpoint may store it: scheme, host, port and path,
/// with any userinfo or query (which can carry credentials) dropped.
pub fn endpoint_identity(endpoint: &str) -> String {
    match url::Url::parse(endpoint) {
        Ok(url) => {
            let host = url.host_str().unwrap_or_default();
            let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
            format!(
                "{}://{host}{port}{}",
                url.scheme(),
                url.path().trim_end_matches('/')
            )
        }
        Err(_) => "<unparsable endpoint>".to_string(),
    }
}

impl TaskCheckpoint {
    fn touch(&mut self) {
        self.version = self.version.saturating_add(1);
        let now = Utc::now();
        self.updated_at = if now > self.updated_at {
            now
        } else {
            self.updated_at + chrono::Duration::nanoseconds(1)
        };
    }

    /// Clear `session_taint` upon a genuine interactive foreground user command
    /// and advance checkpoint generation (`version`) + monotonic `updated_at` so
    /// no older/equal delta can ever replay or resurrect pre-clear taint (`P0 #2a`).
    pub fn declassify_session_taint_by_interactive_user(&mut self) {
        self.session_taint.declassify_by_interactive_user();
        self.touch();
    }

    /// Computes a differential payload to reduce disk IO during saves
    pub fn compute_delta(&self, base: &TaskCheckpoint) -> Option<CheckpointDelta> {
        if self.task_id != base.task_id || self.version <= base.version {
            return None;
        }

        let status = (self.status != base.status).then_some(self.status.clone());
        let current_step = (self.current_step != base.current_step).then_some(self.current_step);
        let current_iteration =
            (self.current_iteration != base.current_iteration).then_some(self.current_iteration);
        let updated_tokens =
            (self.estimated_tokens != base.estimated_tokens).then_some(self.estimated_tokens);
        let cumulative_tokens =
            (self.cumulative_tokens != base.cumulative_tokens).then_some(self.cumulative_tokens);
        // A split that changed is always a new Some value (it only grows);
        // flatten keeps the delta field None when nothing moved.
        let cumulative_token_split = (self.cumulative_token_split != base.cumulative_token_split)
            .then_some(self.cumulative_token_split)
            .flatten();
        let elapsed_wall_secs =
            (self.elapsed_wall_secs != base.elapsed_wall_secs).then_some(self.elapsed_wall_secs);
        let cumulative_cost_usd = (self.cumulative_cost_usd != base.cumulative_cost_usd)
            .then_some(self.cumulative_cost_usd);
        let guard_counters =
            (self.guard_counters != base.guard_counters).then(|| self.guard_counters.clone());
        // The effective cap only ever GROWS in-task (grants add onto it), so
        // "changed" always means a new Some value; the flatten keeps the
        // delta field None when nothing moved.
        let effective_max_iterations = (self.effective_max_iterations
            != base.effective_max_iterations)
            .then_some(self.effective_max_iterations)
            .flatten();
        let extensions_granted =
            (self.extensions_granted != base.extensions_granted).then_some(self.extensions_granted);
        let cumulative_iterations = (self.cumulative_iterations != base.cumulative_iterations)
            .then_some(self.cumulative_iterations);
        let auto_continue_count = (self.auto_continue_count != base.auto_continue_count)
            .then_some(self.auto_continue_count);
        let cumulative_turns =
            (self.cumulative_turns != base.cumulative_turns).then_some(self.cumulative_turns);
        let turn_artifact_seq =
            (self.turn_artifact_seq != base.turn_artifact_seq).then_some(self.turn_artifact_seq);
        // Budget caps: a changed cap rides in the delta; a REMOVED cap (the
        // delta's `None` means "unchanged") forces a full write.
        if (self.max_budget_tokens.is_none() && base.max_budget_tokens.is_some())
            || (self.max_wall_secs.is_none() && base.max_wall_secs.is_some())
            || (self.max_cost_usd.is_none() && base.max_cost_usd.is_some())
        {
            return None;
        }
        let max_budget_tokens = (self.max_budget_tokens != base.max_budget_tokens)
            .then_some(self.max_budget_tokens)
            .flatten();
        let max_wall_secs = (self.max_wall_secs != base.max_wall_secs)
            .then_some(self.max_wall_secs)
            .flatten();
        let max_cost_usd = (self.max_cost_usd != base.max_cost_usd)
            .then_some(self.max_cost_usd)
            .flatten();
        // Force a full checkpoint write whenever session taint transitions so
        // resume always restores exact taint provenance.
        if self.session_taint != base.session_taint
            || self.task_start_head != base.task_start_head
            || self.task_start_tree != base.task_start_tree
            || self.run_endpoint != base.run_endpoint
            || self.run_model != base.run_model
            || self.task_description != base.task_description
            || self.original_task_description != base.original_task_description
            || self.project_root != base.project_root
            || self.created_at != base.created_at
        {
            // Write-once identity fields (set at task creation, never
            // changed in-task). The delta format does not carry them, so any
            // transition forces a full write rather than silently dropping
            // it on resume.
            return None;
        }
        if self.pending_visual_assertion.is_none() && base.pending_visual_assertion.is_some() {
            // `Some(None)` ("cleared") serializes to JSON `null`, which
            // deserializes back as `None` ("unchanged"): the clear would
            // survive only in memory and the persisted delta would resurrect
            // the old assertion on load. Force a full write instead.
            return None;
        }
        if self.git_checkpoint != base.git_checkpoint && self.git_checkpoint.is_none() {
            // Delta format cannot encode "explicitly clear git checkpoint".
            // Force a full checkpoint write for this transition.
            return None;
        }
        let git_checkpoint = (self.git_checkpoint != base.git_checkpoint)
            .then(|| self.git_checkpoint.clone())
            .flatten();

        // Only capture appended elements. If vectors shrank or changed in place, prefer full save.
        let new_messages = if self.messages.len() >= base.messages.len()
            && self.messages[..base.messages.len()] == base.messages[..]
        {
            self.messages[base.messages.len()..].to_vec()
        } else {
            return None;
        };
        let new_memory_entries = if self.memory_entries.len() >= base.memory_entries.len()
            && self.memory_entries[..base.memory_entries.len()] == base.memory_entries[..]
        {
            self.memory_entries[base.memory_entries.len()..].to_vec()
        } else {
            return None;
        };
        let new_tool_calls = if self.tool_calls.len() >= base.tool_calls.len()
            && self.tool_calls[..base.tool_calls.len()] == base.tool_calls[..]
        {
            self.tool_calls[base.tool_calls.len()..].to_vec()
        } else {
            return None;
        };
        let new_errors = if self.errors.len() >= base.errors.len()
            && self.errors[..base.errors.len()] == base.errors[..]
        {
            self.errors[base.errors.len()..].to_vec()
        } else {
            return None;
        };
        let new_visual_assertions = if self.visual_assertions.len() >= base.visual_assertions.len()
            && self.visual_assertions[..base.visual_assertions.len()] == base.visual_assertions[..]
        {
            self.visual_assertions[base.visual_assertions.len()..].to_vec()
        } else {
            return None;
        };

        // Check if pending visual assertion changed
        let pending_changed = self.pending_visual_assertion != base.pending_visual_assertion;
        let pending_visual_assertion =
            pending_changed.then_some(self.pending_visual_assertion.clone());

        let evidence_ledger_changed = self.evidence_ledger != base.evidence_ledger;

        let has_changes = status.is_some()
            || current_step.is_some()
            || current_iteration.is_some()
            || !new_messages.is_empty()
            || !new_memory_entries.is_empty()
            || !new_tool_calls.is_empty()
            || !new_errors.is_empty()
            || !new_visual_assertions.is_empty()
            || updated_tokens.is_some()
            || cumulative_tokens.is_some()
            || cumulative_token_split.is_some()
            || elapsed_wall_secs.is_some()
            || cumulative_cost_usd.is_some()
            || guard_counters.is_some()
            || effective_max_iterations.is_some()
            || extensions_granted.is_some()
            || cumulative_iterations.is_some()
            || auto_continue_count.is_some()
            || cumulative_turns.is_some()
            || turn_artifact_seq.is_some()
            || max_budget_tokens.is_some()
            || max_wall_secs.is_some()
            || max_cost_usd.is_some()
            || git_checkpoint.is_some()
            || pending_changed
            || evidence_ledger_changed;

        if !has_changes {
            return None;
        }

        Some(CheckpointDelta {
            evidence_ledger: Some(self.evidence_ledger.clone()),
            task_id: self.task_id.clone(),
            base_version: base.version,
            target_version: self.version,
            updated_at: self.updated_at,
            status,
            current_step,
            current_iteration,
            new_messages,
            new_memory_entries,
            new_tool_calls,
            new_errors,
            new_visual_assertions,
            updated_tokens,
            cumulative_tokens,
            cumulative_token_split,
            elapsed_wall_secs,
            cumulative_cost_usd,
            guard_counters,
            effective_max_iterations,
            extensions_granted,
            cumulative_iterations,
            auto_continue_count,
            cumulative_turns,
            turn_artifact_seq,
            max_budget_tokens,
            max_wall_secs,
            max_cost_usd,
            git_checkpoint,
            pending_visual_assertion,
        })
    }

    /// Applies a delta to an existing checkpoint to hydrate the full state
    pub fn apply_delta(&mut self, delta: &CheckpointDelta) -> Result<()> {
        if self.task_id != delta.task_id {
            return Err(anyhow::anyhow!("Delta task ID mismatch"));
        }
        if self.version != delta.base_version {
            return Err(anyhow::anyhow!(
                "Delta base version mismatch: expected {}, got {}",
                self.version,
                delta.base_version
            ));
        }

        self.version = delta.target_version;
        if let Some(ledger) = &delta.evidence_ledger {
            self.evidence_ledger = ledger.clone();
        }
        self.updated_at = delta.updated_at;

        if let Some(ref status) = delta.status {
            self.status = status.clone();
        }
        if let Some(step) = delta.current_step {
            self.current_step = step;
        }
        if let Some(iter) = delta.current_iteration {
            self.current_iteration = iter;
        }
        self.messages.extend(delta.new_messages.clone());
        self.memory_entries.extend(delta.new_memory_entries.clone());
        self.tool_calls.extend(delta.new_tool_calls.clone());
        self.errors.extend(delta.new_errors.clone());
        self.visual_assertions
            .extend(delta.new_visual_assertions.clone());

        if let Some(ref pending) = delta.pending_visual_assertion {
            self.pending_visual_assertion = pending.clone();
        }

        if let Some(tokens) = delta.updated_tokens {
            self.estimated_tokens = tokens;
        }
        if let Some(tokens) = delta.cumulative_tokens {
            self.cumulative_tokens = tokens;
        }
        if let Some(split) = delta.cumulative_token_split {
            self.cumulative_token_split = Some(split);
        }
        if let Some(secs) = delta.elapsed_wall_secs {
            self.elapsed_wall_secs = secs;
        }
        if let Some(cost) = delta.cumulative_cost_usd {
            self.cumulative_cost_usd = cost;
        }
        if let Some(ref gc) = delta.guard_counters {
            self.guard_counters = gc.clone();
        }
        if let Some(cap) = delta.effective_max_iterations {
            self.effective_max_iterations = Some(cap);
        }
        if let Some(grants) = delta.extensions_granted {
            self.extensions_granted = grants;
        }
        if let Some(iterations) = delta.cumulative_iterations {
            self.cumulative_iterations = iterations;
        }
        if let Some(count) = delta.auto_continue_count {
            self.auto_continue_count = count;
        }
        if let Some(turns) = delta.cumulative_turns {
            self.cumulative_turns = turns;
        }
        if let Some(seq) = delta.turn_artifact_seq {
            self.turn_artifact_seq = seq;
        }
        if let Some(cap) = delta.max_budget_tokens {
            self.max_budget_tokens = Some(cap);
        }
        if let Some(cap) = delta.max_wall_secs {
            self.max_wall_secs = Some(cap);
        }
        if let Some(cap) = delta.max_cost_usd {
            self.max_cost_usd = Some(cap);
        }
        if let Some(ref git) = delta.git_checkpoint {
            self.git_checkpoint = Some(git.clone());
        }

        Ok(())
    }
}

/// Summary of a task for listing
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSummary {
    pub task_id: String,
    pub task_description: String,
    pub status: TaskStatus,
    pub current_step: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub tool_call_count: usize,
    pub error_count: usize,
    /// Workspace the task was created in, when recorded (`None` for
    /// pre-feature checkpoints). Used by startup auto-resume to refuse tasks
    /// that do not belong to the current workspace.
    #[serde(default)]
    pub project_root: Option<String>,
    /// The original description when the task was edited mid-run
    /// (`task_description` is the edited one); `None` = never edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_task_description: Option<String>,
}

impl TaskSummary {
    /// `" (edited)"` when the description was edited mid-run (listings
    /// append it after the clipped description), `""` otherwise.
    pub fn edited_suffix(&self) -> &'static str {
        match &self.original_task_description {
            Some(original) if original.trim() != self.task_description.trim() => " (edited)",
            _ => "",
        }
    }
}

impl TaskCheckpoint {
    /// The task's description as edited mid-run, with the original; `None`
    /// when it was never edited (or edited back to the original text).
    pub fn edited_description(&self) -> Option<crate::lifecycle::control::EditedDescription> {
        let original = self.original_task_description.as_ref()?;
        (original.trim() != self.task_description.trim()).then(|| {
            crate::lifecycle::control::EditedDescription {
                description: self.task_description.clone(),
                original: original.clone(),
            }
        })
    }

    /// Create a new checkpoint for a task
    pub fn new(task_id: String, task_description: String) -> Self {
        let now = Utc::now();
        Self {
            evidence_ledger: crate::phi::ledger::Ledger::new(),
            version: CURRENT_CHECKPOINT_VERSION,
            task_id,
            task_description,
            created_at: now,
            updated_at: now,
            status: TaskStatus::InProgress,
            current_step: 0,
            current_iteration: 0,
            auto_continue_count: 0,
            turn_artifact_seq: 0,
            messages: Vec::new(),
            memory_entries: Vec::new(),
            estimated_tokens: 0,
            tool_calls: Vec::new(),
            errors: Vec::new(),
            visual_assertions: Vec::new(),
            pending_visual_assertion: None,
            git_checkpoint: None,
            cumulative_tokens: 0,
            cumulative_token_split: None,
            elapsed_wall_secs: 0,
            cumulative_cost_usd: 0.0,
            guard_counters: GuardCounters::default(),
            effective_max_iterations: None,
            extensions_granted: 0,
            cumulative_iterations: 0,
            cumulative_turns: 0,
            max_budget_tokens: None,
            max_wall_secs: None,
            max_cost_usd: None,
            // Record which workspace owns this task, canonicalized so a
            // symlinked path (e.g. /tmp → /private/tmp on macOS) compares
            // equal at selection time. None only when the cwd is unavailable.
            project_root: crate::tools::workspace_root::current_path()
                .canonicalize()
                .ok()
                .map(|cwd| cwd.to_string_lossy().into_owned()),
            task_start_head: None,
            task_start_tree: None,
            run_endpoint: None,
            run_model: None,
            original_task_description: None,
            session_taint: crate::safety::taint_airlock::SessionTaintState::default(),
        }
    }

    /// Create a summary of this checkpoint
    pub fn to_summary(&self) -> TaskSummary {
        TaskSummary {
            task_id: self.task_id.clone(),
            task_description: self.task_description.clone(),
            status: self.status.clone(),
            current_step: self.current_step,
            created_at: self.created_at,
            updated_at: self.updated_at,
            tool_call_count: self.tool_calls.len(),
            error_count: self.errors.len(),
            project_root: self.project_root.clone(),
            original_task_description: self.original_task_description.clone(),
        }
    }

    /// Add a tool call log entry
    pub fn log_tool_call(&mut self, log: ToolCallLog) {
        self.tool_calls.push(log);
        self.touch();
    }

    /// Add a visual assertion log entry
    pub fn log_visual_assertion(&mut self, assertion: VisualAssertion) {
        self.visual_assertions.push(assertion);
        self.touch();
    }

    /// Set a pending visual assertion that must be verified before continuing
    pub fn set_pending_visual_assertion(&mut self, assertion: VisualAssertion) {
        self.pending_visual_assertion = Some(assertion);
        self.touch();
    }

    /// Add an error log entry
    pub fn log_error(&mut self, step: usize, error: String, recovered: bool) {
        self.errors.push(ErrorLog {
            timestamp: Utc::now(),
            step,
            error,
            recovered,
        });
        self.touch();
    }

    /// Update the step
    pub fn set_step(&mut self, step: usize) {
        self.current_step = step;
        self.touch();
    }

    /// Update the loop iteration count
    pub fn set_iteration(&mut self, iteration: usize) {
        self.current_iteration = iteration;
        self.touch();
    }

    /// Update the status
    pub fn set_status(&mut self, status: TaskStatus) {
        self.status = status;
        self.touch();
    }

    /// Update messages
    pub fn set_messages(&mut self, messages: Vec<Message>) {
        self.messages = messages;
        self.touch();
    }

    /// Update token estimate and bump checkpoint version.
    pub fn set_estimated_tokens(&mut self, estimated_tokens: usize) {
        self.estimated_tokens = estimated_tokens;
        self.touch();
    }
}

/// Manager for saving and loading task checkpoints
pub struct CheckpointManager {
    checkpoints_dir: PathBuf,
    /// The last state this manager persisted, with the on-disk stamp that
    /// write left behind (W8a: checkpoint on every mutation). An incremental
    /// save used to re-read, HMAC-verify and re-parse the whole base file and
    /// replay the entire delta log just to learn what it had written itself a
    /// moment earlier — O(checkpoint size) per save, which made a per-mutation
    /// cadence expensive. When the files on disk still carry exactly the stamp
    /// our own last write produced, that state IS the hydrated base, so the
    /// delta is computed against it directly. Any mismatch (another process
    /// wrote, a torn tail was healed, a file vanished) falls back to the full
    /// load-and-replay path — the cache can only skip work, never change what
    /// is written.
    last_persisted: std::sync::Mutex<Option<PersistedBase>>,
}

/// On-disk identity of a task's checkpoint files: length + mtime of the base
/// file and of the delta log (absent log = `None`). Every append changes the
/// log length and every full write replaces the base, so a stamp match means
/// no write happened since the one that recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiskStamp {
    base: (u64, Option<std::time::SystemTime>),
    delta: Option<(u64, Option<std::time::SystemTime>)>,
    delta_bak: Option<(u64, Option<std::time::SystemTime>)>,
}

/// See [`CheckpointManager::last_persisted`].
#[derive(Debug, Clone)]
struct PersistedBase {
    checkpoint: TaskCheckpoint,
    stamp: DiskStamp,
}

/// Outcome of loading a checkpoint with explicit recovery semantics (review
/// finding: unrecoverable corruption was reported as a successful fresh
/// "resume", erasing the distinction between continuation and a new task).
#[derive(Debug)]
pub enum CheckpointLoad {
    /// Primary file (plus deltas) loaded cleanly.
    Clean(TaskCheckpoint),
    /// Primary was unreadable; restored from the `.json.bak` backup.
    RecoveredFromBackup(TaskCheckpoint),
    /// Primary and backup are both unreadable (or the task does not exist).
    /// A fresh start must be an explicit operator decision, never a silent
    /// substitute for the requested resume.
    RecoveryRequired { task_id: String, reason: String },
}

/// Maximum number of incremental deltas before forcing a compacted full write.
const MAX_DELTA_ENTRIES_BEFORE_COMPACT: usize = 24;
/// Maximum delta log size before forcing compaction.
const MAX_DELTA_FILE_BYTES: u64 = 512 * 1024;
/// Maximum number of checkpoint files to retain on disk.  Older checkpoints
/// (and their matching `.delta.jsonl`) are pruned best-effort after each save.
const MAX_CHECKPOINT_FILES: usize = 500;

/// Sanitize a `task_id` for safe use as a filename inside `checkpoints_dir`.
///
/// Returns `Ok(sanitized)` when the task_id is safe (possibly with unsafe
/// characters replaced), or `Err` when the result would still escape the
/// checkpoints directory after sanitization.
///
/// - Rejects `..` path-traversal segments.
/// - Replaces `/` and `\` with `_` so the task_id cannot contain path
///   separators.
/// - Trims leading/trailing dots and whitespace to avoid hidden files or
///   directory escape.
fn sanitize_task_id(task_id: &str) -> Result<String> {
    // Reject any ".." segment immediately — this is the primary traversal vector.
    if task_id.split('/').any(|seg| seg == "..")
        || task_id.split('\\').any(|seg| seg == "..")
        || task_id == ".."
    {
        bail!(
            "task_id contains a '..' traversal segment and is rejected: {:?}",
            task_id
        );
    }

    // Replace path separators with underscores.
    let sanitized = task_id.replace(['/', '\\'], "_");

    // Trim leading/trailing dots and whitespace to avoid hidden files or
    // degenerate names.
    let trimmed = sanitized
        .trim_matches(['.', ' ', '\t', '\n', '\r'])
        .to_string();

    if trimmed.is_empty() {
        bail!("task_id is empty after sanitization");
    }

    Ok(trimmed)
}

/// A process-wide advisory lock guarding the read→modify→write cycle of one
/// session file (a checkpoint, its delta log, a chat, …) against concurrent
/// CLI/daemon instances working on the same task.
///
/// The lock lives on a SIBLING `<target>.lock` file, never the target
/// itself: full-checkpoint writes RENAME the target (tmp → target and
/// target → `.bak`), so a lock held on the renamed inode would stop
/// protecting the file the moment its name moved. The sibling is created
/// once, is never renamed, and is intentionally never deleted — an unlinking
/// writer would strand blocked waiters on an orphaned inode while new
/// writers lock a fresh one, silently breaking mutual exclusion. Lock files
/// are tiny (usually empty) and are exempt from retention pruning.
///
/// Contract: the caller holds the guard for the WHOLE read→modify→atomic
/// write cycle; two concurrent writers for the same task serialize even when
/// one is mid-cycle.
///
/// Implementation notes: the standard library's cross-platform exclusive
/// file lock is held on the sibling descriptor. The descriptor is closed on
/// release, so a crashed process cannot leave a stale lock behind. On Unix
/// the lock file is also opened O_CLOEXEC and O_NOFOLLOW with mode 0o600.
///
/// Reentrancy: `flock` locks are per open-file-description, so a second
/// flock from the SAME thread on a fresh descriptor would block forever
/// against its own lock. A thread-local registry downgrades nested acquires
/// in the same thread to no-ops — required because e.g.
/// `recover_from_corruption` re-saves while `load_with_status` already holds
/// the lock, and `apply_deltas` locks when called from inside `save`'s lock.
pub(crate) struct FileLock {
    /// Path of the `<target>.lock` sibling file.
    lock_path: PathBuf,
    /// Whether this guard actually holds the OS lock (vs. a reentrant no-op).
    held: bool,
    /// The open descriptor pinning the lock; closed on release.
    _file: Option<std::fs::File>,
}

thread_local! {
    /// Lock files this THREAD currently holds (see reentrancy note above).
    /// `flock` would deadlock on a same-thread second acquisition, so it is
    /// only ever exercised across threads/processes.
    static HELD_LOCKS: std::cell::RefCell<std::collections::HashSet<PathBuf>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// Sibling lock path for `target` (e.g. `task.json` → `task.json.lock`).
fn lock_sibling_path(target: &std::path::Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".lock");
    PathBuf::from(os)
}

impl FileLock {
    /// Acquire the exclusive advisory lock for `target`, blocking until any
    /// other writer releases it. Must be held across the whole
    /// read→modify→atomic-write cycle.
    pub(crate) fn acquire(target: &std::path::Path) -> Result<Self> {
        Self::acquire_with(target, false)
    }

    /// Acquire the exclusive advisory lock without blocking; errors
    /// immediately (`WouldBlock`) when another writer holds it.
    pub(crate) fn try_acquire(target: &std::path::Path) -> Result<Self> {
        Self::acquire_with(target, true)
    }

    fn acquire_with(target: &std::path::Path, nonblocking: bool) -> Result<Self> {
        let lock_path = lock_sibling_path(target);

        // Reentrancy: this thread already holds the lock (nested no-op).
        if HELD_LOCKS.with(|held| held.borrow().contains(&lock_path)) {
            return Ok(Self {
                lock_path,
                held: false,
                _file: None,
            });
        }

        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let file = options
            .open(&lock_path)
            .with_context(|| format!("Failed to open advisory lock file {:?}", lock_path))?;
        if !file.metadata()?.file_type().is_file() {
            bail!(
                "refusing advisory lock path that is a symlink or non-regular file: {:?}",
                lock_path
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to secure advisory lock file {:?}", lock_path))?;
        }

        if nonblocking {
            file.try_lock()
                .map_err(|error| match error {
                    fs::TryLockError::Error(error) => error,
                    fs::TryLockError::WouldBlock => {
                        std::io::Error::from(std::io::ErrorKind::WouldBlock)
                    }
                })
                .with_context(|| format!("Failed to acquire advisory lock {:?}", lock_path))?;
        } else {
            file.lock()
                .with_context(|| format!("Failed to acquire advisory lock {:?}", lock_path))?;
        }

        HELD_LOCKS.with(|held| held.borrow_mut().insert(lock_path.clone()));
        Ok(Self {
            lock_path,
            held: true,
            _file: Some(file),
        })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        HELD_LOCKS.with(|held| held.borrow_mut().remove(&self.lock_path));
        if let Some(file) = &self._file {
            if let Err(error) = file.unlock() {
                tracing::warn!(
                    "Failed to release advisory lock {:?}: {}",
                    self.lock_path,
                    error
                );
            }
        }
    }
}

/// Replace `dst` with `src` (both on the same filesystem), preserving the
/// previous regular-file destination on every supported platform.
/// Non-regular destinations, including symlinks and directories, are
/// rejected. Unix uses one atomic rename; Windows uses `ReplaceFileW` (or
/// `MoveFileExW` for first publication) so the destination never disappears
/// in a preserve/install crash window.
///
/// This is the shared form of the fallback convention established in
/// [`CheckpointManager::save_final`]; chat saves and undo
/// restores use it so they survive Windows' rename restriction.
pub(crate) fn replace_atomically(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        return replace_atomically_windows(src, dst);
    }
    #[cfg(not(windows))]
    replace_atomically_direct_with(src, dst, |s, d| std::fs::rename(s, d))
}

/// Atomically rotate `src` -> `dst` (both regular files in the same directory)
/// WITHOUT deleting `src` on failure. Unlike [`replace_atomically`], which treats
/// `src` as a disposable `.tmp` file and unlinks it on error, delta-log rotation
/// in transactional `save_final` MUST preserve `src` untouched if rotation fails.
fn rotate_regular_file_preserving_source(
    src: &std::path::Path,
    dst: &std::path::Path,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        return replace_atomically_windows(src, dst);
    }
    #[cfg(not(windows))]
    {
        regular_file_source(src)?;
        let _ = regular_file_destination(dst)?;
        std::fs::rename(src, dst)
    }
}

/// Roll back a rotated `.delta.jsonl.bak` -> `.delta.jsonl` without ever
/// deleting `delta_bak_path` or clobbering an unexpected existing `delta_path`.
fn rollback_rotated_delta(
    delta_bak_path: &std::path::Path,
    delta_path: &std::path::Path,
) -> std::io::Result<()> {
    regular_file_source(delta_bak_path)?;
    match fs::symlink_metadata(delta_path) {
        Ok(metadata) if metadata.file_type().is_file() => Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!(
                "refusing to clobber existing delta log {:?} while rolling back {:?}",
                delta_path, delta_bak_path
            ),
        )),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to replace non-regular delta rollback target {:?}",
                delta_path
            ),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::rename(delta_bak_path, delta_path)
        }
        Err(error) => Err(error),
    }
}

fn sync_parent_dir_best_effort(path: &std::path::Path) {
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = fs::OpenOptions::new().read(true).open(parent) {
            let _ = dir.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Validate both paths and attempt exactly one atomic rename. Unix production
/// code uses this path: a failed rename must leave the old destination in
/// place instead of moving it aside for a second attempt.
fn replace_atomically_direct_with<F>(
    src: &std::path::Path,
    dst: &std::path::Path,
    mut rename: F,
) -> std::io::Result<()>
where
    F: FnMut(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
{
    regular_file_source(src)?;
    if let Err(error) = regular_file_destination(dst) {
        let _ = fs::remove_file(src);
        return Err(error);
    }
    let result = rename(src, dst);
    if result.is_err() {
        let _ = fs::remove_file(src);
    }
    result
}

/// Reserve a unique sibling temporary file for an atomic write.
///
/// The file is opened with `create_new`, so a pre-seeded symlink at a
/// predictable `.tmp` path cannot redirect the caller's write. The returned
/// path stays on the destination filesystem and can be passed to
/// [`replace_atomically`] after the file is written and synced.
#[cfg_attr(not(unix), allow(unused_variables))]
pub(crate) fn create_atomic_temp_file(
    destination: &std::path::Path,
    unix_mode: u32,
) -> std::io::Result<(PathBuf, fs::File)> {
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("state");

    for _ in 0..16 {
        let path = parent.join(format!(".{name}.tmp.{}", uuid::Uuid::new_v4().simple()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(unix_mode)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!(
            "failed to reserve a unique atomic temp file beside {:?}",
            destination
        ),
    ))
}

/// Write `bytes` to a securely reserved sibling and publish them atomically.
pub(crate) fn write_bytes_atomically(
    destination: &std::path::Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    let (temporary, mut file) = create_atomic_temp_file(destination, unix_mode)?;
    let write_result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        replace_atomically(&temporary, destination)?;
        #[cfg(unix)]
        {
            let parent = destination
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    write_result
}

/// Use the native atomic replacement primitives on Windows. The generic
/// rename-to-backup fallback has an unavoidable crash window where `dst` is
/// absent; `ReplaceFileW` publishes the complete replacement in one kernel
/// operation and `MoveFileExW` handles first publication durably.
#[cfg(windows)]
fn replace_atomically_windows(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, ReplaceFileW, MOVEFILE_WRITE_THROUGH,
    };

    regular_file_source(src)?;
    let destination_exists = regular_file_destination(dst)?;
    let src_wide: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
    let dst_wide: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
    let status = unsafe {
        if destination_exists {
            ReplaceFileW(
                dst_wide.as_ptr(),
                src_wide.as_ptr(),
                std::ptr::null(),
                // The replacement file is synced before publication.
                // Microsoft documents REPLACEFILE_WRITE_THROUGH as
                // unsupported, so do not pass it here.
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        } else {
            MoveFileExW(src_wide.as_ptr(), dst_wide.as_ptr(), MOVEFILE_WRITE_THROUGH)
        }
    };
    if status == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// [`replace_atomically`] with an injectable rename operation (test seam for
/// Windows-style destination conflicts and restore failures on any platform).
#[cfg(test)]
pub(crate) fn replace_atomically_with<F>(
    src: &std::path::Path,
    dst: &std::path::Path,
    mut rename: F,
) -> std::io::Result<()>
where
    F: FnMut(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
{
    // A symlink source may have already caused damage in a legacy caller that
    // opened it unsafely, but it must never be published under the trusted
    // destination name as if it were a completed temp file.
    regular_file_source(src)?;
    match regular_file_destination(dst) {
        Ok(_) => {}
        Err(error) => {
            let _ = fs::remove_file(src);
            return Err(error);
        }
    }

    match rename(src, dst) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            match regular_file_destination(dst) {
                Ok(true) => {}
                Ok(false) => {
                    let _ = fs::remove_file(src);
                    return Err(first_err);
                }
                Err(destination_err) => {
                    let _ = fs::remove_file(src);
                    return Err(std::io::Error::new(
                        destination_err.kind(),
                        format!(
                            "refusing fallback replacement of {:?}: {destination_err} (initial rename: {first_err})",
                            dst
                        ),
                    ));
                }
            }

            let backup = dst.with_extension(format!(
                "replace-backup.{}.{}",
                std::process::id(),
                uuid::Uuid::new_v4().simple()
            ));
            if let Err(backup_err) = rename(dst, &backup) {
                let _ = fs::remove_file(src);
                return Err(std::io::Error::new(
                    backup_err.kind(),
                    format!(
                        "failed to preserve existing destination {:?}: {backup_err} (initial rename: {first_err})",
                        dst
                    ),
                ));
            }

            match rename(src, dst) {
                Ok(()) => {
                    let _ = fs::remove_file(backup);
                    Ok(())
                }
                Err(retry_err) => match rename(&backup, dst) {
                    Ok(()) => {
                        let _ = fs::remove_file(src);
                        Err(std::io::Error::new(
                            retry_err.kind(),
                            format!("failed to install replacement {:?}: {retry_err}", dst),
                        ))
                    }
                    Err(restore_err) => {
                        let _ = fs::remove_file(src);
                        Err(std::io::Error::new(
                            restore_err.kind(),
                            format!(
                                "failed to install replacement {:?} ({retry_err}) or restore backup {:?} ({restore_err})",
                                dst, backup
                            ),
                        ))
                    }
                },
            }
        }
    }
}

fn regular_file_source(src: &std::path::Path) -> std::io::Result<()> {
    match fs::symlink_metadata(src) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(()),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing to publish non-regular source {:?}", src),
        )),
        Err(error) => Err(std::io::Error::new(
            error.kind(),
            format!("failed to inspect replacement source {:?}: {error}", src),
        )),
    }
}

/// Return whether `dst` exists as a regular file. The atomic-replace fallback
/// must never move a directory, symlink, or other special file out of the way.
fn regular_file_destination(dst: &std::path::Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(dst) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing to replace non-regular destination {:?}", dst),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(std::io::Error::new(
            error.kind(),
            format!(
                "failed to inspect replacement destination {:?}: {error}",
                dst
            ),
        )),
    }
}

#[derive(Debug, Clone)]
struct ParsedDeltaRecord {
    envelope_sha256: Option<String>,
    raw_payload_value: serde_json::Value,
    delta: CheckpointDelta,
    session_taint: Option<crate::safety::taint_airlock::SessionTaintState>,
}

impl ParsedDeltaRecord {
    /// Canonical equality across envelope integrity digest, raw JSON payload
    /// (every field, timestamp, message, step, ledger, and taint), and parsed
    /// delta + session taint structures (`P0 #2a`).
    fn is_canonically_identical(&self, other: &Self) -> bool {
        if self.envelope_sha256 != other.envelope_sha256
            || self.raw_payload_value != other.raw_payload_value
            || self.session_taint != other.session_taint
        {
            return false;
        }
        match (
            serde_json::to_value(&self.delta),
            serde_json::to_value(&other.delta),
        ) {
            (Ok(lhs), Ok(rhs)) => lhs == rhs,
            _ => false,
        }
    }
}

fn parse_delta_record(
    line: &str,
    path: &std::path::Path,
    line_no: usize,
) -> Result<ParsedDeltaRecord> {
    if let Ok(envelope) = serde_json::from_str::<CheckpointEnvelope>(line) {
        envelope.verify().with_context(|| {
            format!(
                "Checkpoint delta integrity check failed for {:?} line {}",
                path, line_no
            )
        })?;
        let raw_payload_value = envelope.payload.clone();
        let session_taint = envelope
            .payload
            .get("session_taint")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .with_context(|| {
                format!(
                    "Failed to deserialize checkpoint delta session_taint from {:?} line {}",
                    path, line_no
                )
            })?;
        let delta =
            serde_json::from_value::<CheckpointDelta>(envelope.payload).with_context(|| {
                format!(
                    "Failed to deserialize checkpoint delta from {:?} line {}",
                    path, line_no
                )
            })?;
        Ok(ParsedDeltaRecord {
            envelope_sha256: Some(envelope.sha256),
            raw_payload_value,
            delta,
            session_taint,
        })
    } else {
        let raw_value: serde_json::Value = serde_json::from_str(line).with_context(|| {
            format!(
                "Failed to deserialize legacy checkpoint delta from {:?} line {}",
                path, line_no
            )
        })?;
        if raw_value
            .as_object()
            .is_some_and(|obj| obj.contains_key("sha256") || obj.contains_key("payload"))
        {
            bail!(
                "Malformed checkpoint delta envelope in {:?} line {}",
                path,
                line_no
            );
        }
        let raw_payload_value = raw_value.clone();
        let session_taint = raw_value
            .get("session_taint")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .with_context(|| {
                format!(
                    "Failed to deserialize legacy checkpoint delta session_taint from {:?} line {}",
                    path, line_no
                )
            })?;
        let delta = serde_json::from_value::<CheckpointDelta>(raw_value).with_context(|| {
            format!(
                "Failed to deserialize legacy checkpoint delta from {:?} line {}",
                path, line_no
            )
        })?;
        Ok(ParsedDeltaRecord {
            envelope_sha256: None,
            raw_payload_value,
            delta,
            session_taint,
        })
    }
}

/// Parse one line of a delta log (new envelope format, falling back to a
/// legacy bare delta), verifying envelope integrity.
fn parse_delta_line(line: &str, path: &std::path::Path, line_no: usize) -> Result<CheckpointDelta> {
    parse_delta_record(line, path, line_no).map(|r| r.delta)
}

#[derive(Debug)]
struct InspectedDeltaBackup {
    valid_records: Vec<(usize, String, ParsedDeltaRecord)>,
    parse_errors: Vec<(usize, anyhow::Error)>,
}

impl InspectedDeltaBackup {
    /// True iff `.delta.jsonl.bak` is proven superseded by `primary_version`
    /// (empty/whitespace-only, or every non-empty line parses cleanly for this
    /// task and has `target_version <= primary_version`).
    fn is_proven_superseded_by(&self, primary_version: u32) -> bool {
        self.parse_errors.is_empty()
            && self
                .valid_records
                .iter()
                .all(|(_, _, rec)| rec.delta.target_version <= primary_version)
    }

    fn has_newer_records_than(&self, primary_version: u32) -> bool {
        self.valid_records
            .iter()
            .any(|(_, _, rec)| rec.delta.target_version > primary_version)
    }
}

fn ensure_regular_checkpoint_file(path: &std::path::Path, label: &str) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to inspect {label} {:?}", path))?;
    if !metadata.file_type().is_file() {
        bail!(
            "refusing {label} that is a symlink or non-regular file: {:?}",
            path
        );
    }
    Ok(())
}

/// Maximum allowed size of a persisted checkpoint or delta log file (64 MiB).
pub(crate) const MAX_CHECKPOINT_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Open a persisted checkpoint artifact without following a final symlink,
/// then validate the opened handle rather than trusting a prior path lookup.
pub(crate) fn open_regular_checkpoint_file(
    path: &std::path::Path,
    label: &str,
) -> Result<fs::File> {
    ensure_regular_checkpoint_file(path, label)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(path)
        .with_context(|| format!("Failed to securely open {label} {:?}", path))?;
    let metadata = file.metadata()?;
    if !metadata.file_type().is_file() {
        bail!(
            "refusing {label} that is a symlink or non-regular file: {:?}",
            path
        );
    }
    if metadata.len() > MAX_CHECKPOINT_FILE_BYTES {
        bail!(
            "refusing oversized {label} ({} bytes > {} byte limit): {:?}",
            metadata.len(),
            MAX_CHECKPOINT_FILE_BYTES,
            path
        );
    }
    Ok(file)
}

pub(crate) fn read_regular_checkpoint_file(path: &std::path::Path, label: &str) -> Result<String> {
    let file = open_regular_checkpoint_file(path, label)?;
    let mut content = String::new();
    file.take(MAX_CHECKPOINT_FILE_BYTES + 1)
        .read_to_string(&mut content)
        .with_context(|| format!("Failed to read {label} {:?}", path))?;
    if content.len() as u64 > MAX_CHECKPOINT_FILE_BYTES {
        bail!(
            "refusing oversized {label} (exceeded {} byte limit): {:?}",
            MAX_CHECKPOINT_FILE_BYTES,
            path
        );
    }
    Ok(content)
}

fn ensure_checkpoint_identity(
    checkpoint: &TaskCheckpoint,
    requested_task_id: &str,
    path: &std::path::Path,
) -> Result<()> {
    if checkpoint.task_id != requested_task_id {
        bail!(
            "checkpoint path {:?} holds task '{}', not requested task '{}'",
            path,
            checkpoint.task_id,
            requested_task_id
        );
    }
    Ok(())
}

fn is_macos_system_root_symlink(candidate: &std::path::Path, is_target_leaf: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        if is_target_leaf {
            return false;
        }
        (candidate == std::path::Path::new("/var")
            && fs::read_link(candidate).ok().as_deref()
                == Some(std::path::Path::new("private/var")))
            || (candidate == std::path::Path::new("/tmp")
                && fs::read_link(candidate).ok().as_deref()
                    == Some(std::path::Path::new("private/tmp")))
            || (candidate == std::path::Path::new("/etc")
                && fs::read_link(candidate).ok().as_deref()
                    == Some(std::path::Path::new("private/etc")))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (candidate, is_target_leaf);
        false
    }
}

fn inspect_no_symlink_dir_candidate(
    candidate: &std::path::Path,
    is_target_leaf: bool,
) -> std::io::Result<()> {
    match fs::symlink_metadata(candidate) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                if !is_macos_system_root_symlink(candidate, is_target_leaf) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing directory or ancestor that is a symlink or non-directory: {}",
                            candidate.display()
                        ),
                    ));
                }
            } else if !meta.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing directory or ancestor that is a symlink or non-directory: {}",
                        candidate.display()
                    ),
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

/// Walk every prefix component and every existing ancestor of `dir` using
/// `std::fs::symlink_metadata`, refusing any symlink or non-directory ancestor
/// before `std::fs::create_dir_all` can follow a symlink outside the intended tree.
pub(crate) fn validate_no_symlink_dir_and_ancestors(dir: &std::path::Path) -> std::io::Result<()> {
    if dir.as_os_str().is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "directory path must not be empty",
        ));
    }
    let full_dir = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(dir)
    };

    let mut cur = PathBuf::new();
    let comps: Vec<_> = dir.components().collect();
    for (idx, comp) in comps.iter().enumerate() {
        cur.push(comp.as_os_str());
        if cur.as_os_str() == "." || cur.as_os_str().is_empty() {
            continue;
        }
        let is_leaf = idx + 1 == comps.len();
        inspect_no_symlink_dir_candidate(&cur, is_leaf)?;
    }

    for (idx, anc) in full_dir.ancestors().enumerate() {
        if anc.as_os_str().is_empty() {
            continue;
        }
        inspect_no_symlink_dir_candidate(anc, idx == 0)?;
    }
    Ok(())
}

pub(crate) fn ensure_private_checkpoint_dir(path: &std::path::Path) -> Result<()> {
    validate_no_symlink_dir_and_ancestors(path)
        .with_context(|| format!("Invalid checkpoint directory path {:?}", path))?;
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_symlink() && metadata.file_type().is_dir() => {}
        Ok(_) => bail!(
            "refusing checkpoint directory that is a symlink or non-directory: {:?}",
            path
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path)
                .with_context(|| format!("Failed to create checkpoints directory: {:?}", path))?;
            validate_no_symlink_dir_and_ancestors(path)
                .with_context(|| format!("Invalid checkpoint directory path {:?}", path))?;
        }
        Err(error) => return Err(error).context("Failed to inspect checkpoints directory"),
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
        let directory = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .with_context(|| format!("Failed to securely open checkpoint directory {:?}", path))?;
        if directory.metadata()?.uid() != unsafe { libc::geteuid() } {
            bail!(
                "refusing checkpoint directory not owned by the current user: {:?}",
                path
            );
        }
        directory
            .set_permissions(fs::Permissions::from_mode(0o700))
            .with_context(|| format!("Failed to secure checkpoint directory {:?}", path))?;
    }
    Ok(())
}

impl CheckpointManager {
    /// Create a new checkpoint manager
    pub fn new(checkpoints_dir: PathBuf) -> Result<Self> {
        ensure_private_checkpoint_dir(&checkpoints_dir)?;
        Ok(Self::with_dir(checkpoints_dir))
    }

    /// Construct without touching the filesystem (the directory is created
    /// by [`Self::new`]).
    fn with_dir(checkpoints_dir: PathBuf) -> Self {
        Self {
            checkpoints_dir,
            last_persisted: std::sync::Mutex::new(None),
        }
    }

    /// The current on-disk stamp of a task's base file + delta log, or `None`
    /// when the base file cannot be stat'ed.
    fn disk_stamp(&self, task_id: &str) -> Option<DiskStamp> {
        let base = fs::symlink_metadata(self.checkpoint_path(task_id).ok()?).ok()?;
        if !base.file_type().is_file() {
            return None;
        }
        let delta = match fs::symlink_metadata(self.checkpoint_delta_path(task_id).ok()?) {
            Ok(meta) if meta.file_type().is_file() => Some((meta.len(), meta.modified().ok())),
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        let delta_bak = match fs::symlink_metadata(self.checkpoint_delta_backup_path(task_id).ok()?)
        {
            Ok(meta) if meta.file_type().is_file() => Some((meta.len(), meta.modified().ok())),
            Ok(_) => return None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        Some(DiskStamp {
            base: (base.len(), base.modified().ok()),
            delta,
            delta_bak,
        })
    }

    /// Remember `checkpoint` as the state now on disk (called right after a
    /// successful write, under the task lock). A stat failure or any lingering
    /// `.delta.jsonl.bak` forgets the cache instead, so the next save takes the
    /// full load + `apply_deltas` path.
    fn remember_persisted(&self, checkpoint: &TaskCheckpoint) {
        let entry = self
            .disk_stamp(&checkpoint.task_id)
            .filter(|stamp| stamp.delta_bak.is_none())
            .map(|stamp| PersistedBase {
                checkpoint: checkpoint.clone(),
                stamp,
            });
        *self
            .last_persisted
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = entry;
    }

    /// How many tool calls of `task_id` this manager's last successful write
    /// put on disk, when it remembers one. Lets a caller tell "already
    /// persisted" apart from "pending" without tracking a second watermark.
    pub fn persisted_tool_call_count(&self, task_id: &str) -> Option<usize> {
        let guard = self
            .last_persisted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|cached| cached.checkpoint.task_id == task_id)
            .map(|cached| cached.checkpoint.tool_calls.len())
    }

    fn forget_persisted(&self) {
        *self
            .last_persisted
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Create a checkpoint manager with default directory
    pub fn default_path() -> Result<Self> {
        let home = dirs_home();
        let checkpoints_dir = home.join(".selfware").join("checkpoints");
        Self::new(checkpoints_dir)
    }

    /// Get the path for a checkpoint file.
    ///
    /// The `task_id` is sanitized via [`sanitize_task_id`] to prevent path
    /// traversal (e.g. `../evil` is rejected or neutralized).
    fn checkpoint_path(&self, task_id: &str) -> Result<PathBuf> {
        let safe_id = sanitize_task_id(task_id)?;
        let path = self.checkpoints_dir.join(format!("{}.json", safe_id));
        self.verify_path_in_dir(&path)?;
        Ok(path)
    }

    /// Get the path for a checkpoint delta log.
    ///
    /// The `task_id` is sanitized via [`sanitize_task_id`] to prevent path
    /// traversal.
    fn checkpoint_delta_path(&self, task_id: &str) -> Result<PathBuf> {
        let safe_id = sanitize_task_id(task_id)?;
        let path = self
            .checkpoints_dir
            .join(format!("{}.delta.jsonl", safe_id));
        self.verify_path_in_dir(&path)?;
        Ok(path)
    }

    fn checkpoint_delta_backup_path(&self, task_id: &str) -> Result<PathBuf> {
        let safe_id = sanitize_task_id(task_id)?;
        let path = self
            .checkpoints_dir
            .join(format!("{}.delta.jsonl.bak", safe_id));
        self.verify_path_in_dir(&path)?;
        Ok(path)
    }

    /// Defence in depth: verify (by lexical prefix check) that `path` is
    /// inside `checkpoints_dir`.  Uses canonicalize when the path exists,
    /// otherwise falls back to a starts_with check on the components.
    fn verify_path_in_dir(&self, path: &std::path::Path) -> Result<()> {
        // If both paths exist, use canonicalize for a robust check.
        if let (Ok(canon_dir), Ok(canon_path)) = (
            std::fs::canonicalize(&self.checkpoints_dir),
            std::fs::canonicalize(path),
        ) {
            if !canon_path.starts_with(&canon_dir) {
                bail!(
                    "checkpoint path {:?} escapes checkpoints_dir {:?}",
                    path,
                    self.checkpoints_dir
                );
            }
            return Ok(());
        }
        // Fallback: `path` may not exist yet (about to be created), so it can't
        // be canonicalized directly. Canonicalize its PARENT (which does exist)
        // and re-append the file name, so BOTH sides resolve symlinks — e.g. on
        // macOS a temp dir under /var canonicalizes to /private/var, and
        // comparing a canonicalized dir against a raw /var path spuriously fails.
        let dir = self
            .checkpoints_dir
            .canonicalize()
            .unwrap_or_else(|_| self.checkpoints_dir.clone());
        let resolved_path = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) => match parent.canonicalize() {
                Ok(canon_parent) => canon_parent.join(name),
                Err(_) => path.to_path_buf(),
            },
            _ => path.to_path_buf(),
        };
        if !resolved_path.starts_with(&dir) {
            bail!(
                "checkpoint path {:?} escapes checkpoints_dir {:?}",
                path,
                self.checkpoints_dir
            );
        }
        Ok(())
    }

    /// Save a checkpoint to disk (with secrets redacted and integrity hash).
    ///
    /// Security: The checkpoint data is run through
    /// `redact::redact_json_for_model()` before writing, which replaces API
    /// keys, passwords, bearer tokens and other secret VALUES in all string
    /// values with inline `[REDACTED:<kind>]` markers. It is the model-facing
    /// redactor (not the log one) because these messages are restored into
    /// the model's context on resume: the log redactor rewrote ordinary code.  The
    /// `TaskCheckpoint` struct intentionally does not include config-level
    /// secrets such as `api_key` -- those live only in `Config`.
    ///
    /// Integrity: An HMAC-SHA-256 digest is computed over the JSON payload and
    /// stored in a wrapper envelope so that `load()` can verify the file has
    /// not been corrupted or tampered with.
    pub fn save(&self, checkpoint: &TaskCheckpoint) -> Result<()> {
        let full_path = self.checkpoint_path(&checkpoint.task_id)?;

        // Advisory lock held across the WHOLE read → modify → atomic-write
        // cycle, so concurrent CLI/daemon instances on the same task
        // serialize instead of interleaving (delta appends, full-write
        // renames and delta-log truncation must never overlap).
        let _lock = FileLock::acquire(&full_path)?;

        // Fast path (W8a): the files on disk are exactly what this manager
        // last wrote, so the in-memory copy of that state is the hydrated
        // base — no re-read, re-verify or delta replay needed.
        match self.try_cached_delta_save(checkpoint) {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(
                    "Incremental checkpoint append failed ({}). Falling back to the full save path.",
                    e
                );
                self.forget_persisted();
            }
        }

        // Prefer a compact delta write when possible to reduce SSD wear.
        if full_path.exists() {
            if let Ok(mut base) = self.try_load_from_path(&full_path) {
                ensure_checkpoint_identity(&base, &checkpoint.task_id, &full_path)?;
                if let Err(e) = self.apply_deltas(&checkpoint.task_id, &mut base) {
                    tracing::warn!(
                        "Failed to hydrate checkpoint with deltas before save ({}). Falling back to full save.",
                        e
                    );
                    self.save_full_and_clear_deltas_transactional(checkpoint, false)?;
                    self.remember_persisted(checkpoint);
                    self.prune_old_checkpoints();
                    return Ok(());
                }

                if let Some(delta) = checkpoint.compute_delta(&base) {
                    if self.delta_is_efficient(checkpoint, &delta)? {
                        match self.append_delta(&checkpoint.task_id, &delta) {
                            Ok(()) => {
                                if self.should_compact_deltas(&checkpoint.task_id)? {
                                    self.save_full_and_clear_deltas_transactional(
                                        checkpoint, false,
                                    )?;
                                }
                                self.remember_persisted(checkpoint);
                                self.prune_old_checkpoints();
                                return Ok(());
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to append checkpoint delta: {}. Falling back to full save.",
                                    e
                                );
                            }
                        }
                    }
                }
            }
        }

        // Fallback to full checkpoint write when no efficient delta exists.
        self.save_full_and_clear_deltas_transactional(checkpoint, false)?;
        self.remember_persisted(checkpoint);
        self.prune_old_checkpoints();
        Ok(())
    }

    /// The cached incremental save: when the task's files still carry the
    /// stamp of this manager's own last write, compute the delta against the
    /// remembered state and append it. Returns `Ok(false)` when the fast path
    /// does not apply (no cache, foreign write, nothing efficient to append)
    /// so the caller takes the full load-and-replay path. Caller holds the
    /// task lock.
    ///
    /// Cost: one delta serialization + one appended, fsynced line — no base
    /// read, no HMAC verification of the base, no delta-log replay, and no
    /// checkpoint-directory prune (an append adds no checkpoint file). The
    /// remembered state advances by `apply_delta`, which clones only the
    /// appended records.
    fn try_cached_delta_save(&self, checkpoint: &TaskCheckpoint) -> Result<bool> {
        let mut guard = self
            .last_persisted
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(cached) = guard.as_mut() else {
            return Ok(false);
        };
        let current_stamp = self.disk_stamp(&checkpoint.task_id);
        if cached.checkpoint.task_id != checkpoint.task_id
            || cached.stamp.delta_bak.is_some()
            || current_stamp
                .as_ref()
                .is_none_or(|stamp| stamp.delta_bak.is_some())
            || current_stamp.as_ref() != Some(&cached.stamp)
        {
            *guard = None;
            return Ok(false);
        }
        let Some(delta) = checkpoint.compute_delta(&cached.checkpoint) else {
            return Ok(false);
        };
        // Same "meaningfully smaller than a full write" rule as
        // `delta_is_efficient`, but sized against the bytes already on disk
        // (base + log) instead of re-serializing the whole checkpoint — that
        // serialization was the dominant cost of a per-mutation save.
        let on_disk = cached.stamp.base.0 + cached.stamp.delta.as_ref().map_or(0, |d| d.0);
        let delta_size = serde_json::to_vec(&delta)
            .context("Failed to estimate checkpoint delta size")?
            .len() as u64;
        if delta_size + 128 >= on_disk {
            return Ok(false);
        }
        self.append_delta(&checkpoint.task_id, &delta)?;
        if self.should_compact_deltas(&checkpoint.task_id)? {
            drop(guard);
            self.save_full_and_clear_deltas_transactional(checkpoint, false)?;
            self.remember_persisted(checkpoint);
            self.prune_old_checkpoints();
            return Ok(true);
        }
        cached.checkpoint.apply_delta(&delta)?;
        match self.disk_stamp(&checkpoint.task_id) {
            Some(stamp) if stamp.delta_bak.is_none() => cached.stamp = stamp,
            _ => *guard = None,
        }
        Ok(true)
    }

    /// Persist a terminal checkpoint as a FULL write (not a delta) and clear the
    /// delta log transactionally under `FileLock` (`P0 #2a`), so the base
    /// checkpoint file and delta log never diverge on disk.
    pub fn save_final(&self, checkpoint: &TaskCheckpoint) -> Result<()> {
        let path = self.checkpoint_path(&checkpoint.task_id)?;
        let _lock = FileLock::acquire(&path)?;
        self.save_full_and_clear_deltas_transactional(checkpoint, true)?;
        self.remember_persisted(checkpoint);
        self.prune_old_checkpoints();
        Ok(())
    }

    fn save_full_and_clear_deltas_transactional(
        &self,
        checkpoint: &TaskCheckpoint,
        validate_existing_primary: bool,
    ) -> Result<()> {
        self.save_full_and_clear_deltas_transactional_with(
            checkpoint,
            validate_existing_primary,
            rotate_regular_file_preserving_source,
            replace_atomically,
        )
    }

    fn save_full_and_clear_deltas_transactional_with<FRotate, FPublish>(
        &self,
        checkpoint: &TaskCheckpoint,
        validate_existing_primary: bool,
        mut rotate_delta: FRotate,
        mut publish_primary: FPublish,
    ) -> Result<()>
    where
        FRotate: FnMut(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
        FPublish: FnMut(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
    {
        let path = self.checkpoint_path(&checkpoint.task_id)?;
        let _lock = FileLock::acquire(&path)?;
        let primary_bak_path = path.with_extension("json.bak");
        let delta_path = self.checkpoint_delta_path(&checkpoint.task_id)?;
        let delta_bak_path = self.checkpoint_delta_backup_path(&checkpoint.task_id)?;

        // Step 1: Validate existing primary checkpoint, `.json.bak`, `.delta.jsonl`, and
        // `.delta.jsonl.bak` BEFORE mutating anything on disk.
        let (primary_existed, existing_primary_is_valid) = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() => {
                match self.try_load_from_path(&path) {
                    Ok(existing) => {
                        ensure_checkpoint_identity(&existing, &checkpoint.task_id, &path)?;
                        (true, true)
                    }
                    Err(err) => {
                        if validate_existing_primary {
                            return Err(err).with_context(|| {
                                format!(
                                    "refusing to overwrite unreadable existing checkpoint {:?}",
                                    path
                                )
                            });
                        }
                        tracing::warn!(
                        "Existing primary checkpoint {:?} is unreadable ({}); skipping backup staging so any healthy {:?} is preserved",
                        path,
                        err,
                        primary_bak_path
                    );
                        (true, false)
                    }
                }
            }
            Ok(_) => bail!(
                "refusing checkpoint that is a symlink or non-regular file: {:?}",
                path
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (false, false),
            Err(error) => return Err(error).context("Failed to inspect existing checkpoint"),
        };

        regular_file_destination(&primary_bak_path).with_context(|| {
            format!(
                "Refusing to replace non-regular checkpoint backup {:?}",
                primary_bak_path
            )
        })?;

        let inspected_delta =
            self.inspect_delta_file(&delta_path, &checkpoint.task_id, "checkpoint delta log")?;
        let delta_existed = inspected_delta.is_some();
        if inspected_delta
            .as_ref()
            .is_some_and(|d| d.has_newer_records_than(checkpoint.version))
        {
            bail!(
                "refusing to publish checkpoint '{}' at regressed version {} below committed on-disk delta log {:?}",
                checkpoint.task_id,
                checkpoint.version,
                delta_path
            );
        }

        let inspected_delta_bak = self.inspect_delta_backup(&checkpoint.task_id)?;
        let stale_delta_bak_existed = inspected_delta_bak.is_some();
        if inspected_delta_bak
            .as_ref()
            .is_some_and(|b| b.has_newer_records_than(checkpoint.version))
        {
            bail!(
                "refusing to publish checkpoint '{}' at regressed version {} below committed on-disk delta backup {:?}",
                checkpoint.task_id,
                checkpoint.version,
                delta_bak_path
            );
        }
        let prev_delta_bak_unprovable = inspected_delta_bak
            .as_ref()
            .is_some_and(|b| !b.is_proven_superseded_by(checkpoint.version));

        // Step 2: Serialize, write, and fsync the full checkpoint to a sibling staging file
        // (and stage `.json.bak` temp copy ONLY if `primary_existed && existing_primary_is_valid`),
        // without touching `path`.
        let mut json_value =
            serde_json::to_value(checkpoint).context("Failed to serialize checkpoint")?;
        redact::redact_json_for_model(&mut json_value);
        let envelope =
            CheckpointEnvelope::wrap(json_value).context("Failed to create checkpoint envelope")?;
        let json =
            serde_json::to_string_pretty(&envelope).context("Failed to format checkpoint JSON")?;

        let (tmp_path, mut tmp_file) = create_atomic_temp_file(&path, 0o600)
            .with_context(|| format!("Failed to create checkpoint temp file beside {:?}", path))?;
        let stage_primary_res = (|| -> Result<()> {
            tmp_file
                .write_all(json.as_bytes())
                .with_context(|| format!("Failed to write checkpoint temp file {:?}", tmp_path))?;
            tmp_file
                .sync_all()
                .with_context(|| format!("Failed to fsync checkpoint temp file {:?}", tmp_path))?;
            drop(tmp_file);
            Ok(())
        })();
        if let Err(err) = stage_primary_res {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        let staged_backup_tmp = if primary_existed && existing_primary_is_valid {
            let (backup_tmp, mut backup_file) =
                match create_atomic_temp_file(&primary_bak_path, 0o600) {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = fs::remove_file(&tmp_path);
                        return Err(err).with_context(|| {
                            format!(
                                "Failed to create checkpoint backup temp beside {:?}",
                                primary_bak_path
                            )
                        });
                    }
                };
            let copy_res = (|| -> Result<()> {
                let primary = open_regular_checkpoint_file(&path, "checkpoint")?;
                std::io::copy(
                    &mut primary.take(MAX_CHECKPOINT_FILE_BYTES),
                    &mut backup_file,
                )?;
                backup_file.sync_all()?;
                drop(backup_file);
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&backup_tmp);
                let _ = fs::remove_file(&tmp_path);
                return Err(err).with_context(|| {
                    format!("Failed to stage checkpoint backup {:?}", primary_bak_path)
                });
            }
            Some(backup_tmp)
        } else {
            None
        };

        let cleanup_early_temps = |tmp: &std::path::Path,
                                   bak: &Option<PathBuf>,
                                   prev_dbak: &Option<PathBuf>,
                                   merged_dbak: &Option<PathBuf>,
                                   rot_slot: &Option<PathBuf>| {
            let _ = fs::remove_file(tmp);
            if let Some(ref bt) = bak {
                let _ = fs::remove_file(bt);
            }
            if let Some(ref pbt) = prev_dbak {
                let _ = fs::remove_file(pbt);
            }
            if let Some(ref mbt) = merged_dbak {
                let _ = fs::remove_file(mbt);
            }
            if let Some(ref rslot) = rot_slot {
                let _ = fs::remove_file(rslot);
            }
        };

        // If both `.delta.jsonl` and an existing `.delta.jsonl.bak` exist before Step 3,
        // stage a preserved copy of `.delta.jsonl.bak` for rollback. Moreover, if the
        // existing `.delta.jsonl.bak` is NOT proven superseded (e.g. contains forensic
        // unparseable records), stage a combined `old_bak + cur_delta` backup and a
        // separate rotation target so `.delta.jsonl.bak` is NEVER overwritten with
        // only `.delta.jsonl` at any point!
        let preserved_prev_delta_bak = if delta_existed && stale_delta_bak_existed {
            let (bak_preserve_tmp, mut bak_preserve_file) =
                match create_atomic_temp_file(&delta_bak_path, 0o600) {
                    Ok(pair) => pair,
                    Err(err) => {
                        cleanup_early_temps(&tmp_path, &staged_backup_tmp, &None, &None, &None);
                        return Err(err).with_context(|| {
                            format!(
                                "Failed to stage preserved delta backup beside {:?}",
                                delta_bak_path
                            )
                        });
                    }
                };
            let copy_bak_res = (|| -> Result<()> {
                let prev_bak =
                    open_regular_checkpoint_file(&delta_bak_path, "checkpoint delta backup")?;
                std::io::copy(
                    &mut prev_bak.take(MAX_CHECKPOINT_FILE_BYTES),
                    &mut bak_preserve_file,
                )?;
                bak_preserve_file.sync_all()?;
                drop(bak_preserve_file);
                Ok(())
            })();
            if let Err(err) = copy_bak_res {
                let _ = fs::remove_file(&bak_preserve_tmp);
                cleanup_early_temps(&tmp_path, &staged_backup_tmp, &None, &None, &None);
                return Err(err).with_context(|| {
                    format!(
                        "Failed to preserve existing delta backup {:?}",
                        delta_bak_path
                    )
                });
            }
            Some(bak_preserve_tmp)
        } else {
            None
        };

        let (merged_unprovable_bak_tmp, rotated_delta_hold_tmp) =
            if delta_existed && prev_delta_bak_unprovable {
                let (merged_tmp, mut merged_file) =
                    match create_atomic_temp_file(&delta_bak_path, 0o600) {
                        Ok(pair) => pair,
                        Err(err) => {
                            cleanup_early_temps(
                                &tmp_path,
                                &staged_backup_tmp,
                                &preserved_prev_delta_bak,
                                &None,
                                &None,
                            );
                            return Err(err).with_context(|| {
                                format!(
                                    "Failed to stage merged delta backup beside {:?}",
                                    delta_bak_path
                                )
                            });
                        }
                    };
                let merge_stage_res = (|| -> Result<()> {
                    let prev_bak_str =
                        read_regular_checkpoint_file(&delta_bak_path, "checkpoint delta backup")?;
                    let cur_delta_str =
                        read_regular_checkpoint_file(&delta_path, "checkpoint delta log")?;
                    merged_file.write_all(prev_bak_str.as_bytes())?;
                    if !prev_bak_str.is_empty() && !prev_bak_str.ends_with('\n') {
                        merged_file.write_all(b"\n")?;
                    }
                    merged_file.write_all(cur_delta_str.as_bytes())?;
                    if !cur_delta_str.is_empty() && !cur_delta_str.ends_with('\n') {
                        merged_file.write_all(b"\n")?;
                    }
                    merged_file.sync_all()?;
                    drop(merged_file);
                    Ok(())
                })();
                if let Err(err) = merge_stage_res {
                    let _ = fs::remove_file(&merged_tmp);
                    cleanup_early_temps(
                        &tmp_path,
                        &staged_backup_tmp,
                        &preserved_prev_delta_bak,
                        &None,
                        &None,
                    );
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to combine unprovable delta backup {:?} with {:?}",
                            delta_bak_path, delta_path
                        )
                    });
                }

                let (hold_tmp, hold_file) = match create_atomic_temp_file(&delta_path, 0o600) {
                    Ok(pair) => pair,
                    Err(err) => {
                        let m_opt = Some(merged_tmp);
                        cleanup_early_temps(
                            &tmp_path,
                            &staged_backup_tmp,
                            &preserved_prev_delta_bak,
                            &m_opt,
                            &None,
                        );
                        return Err(err).with_context(|| {
                            format!(
                                "Failed to stage delta rotation slot beside {:?}",
                                delta_path
                            )
                        });
                    }
                };
                drop(hold_file);
                (Some(merged_tmp), Some(hold_tmp))
            } else {
                (None, None)
            };

        // Step 3: If `.delta.jsonl` exists, atomically rotate `.delta.jsonl` -> `.delta.jsonl.bak`
        // (or into `rotated_delta_hold_tmp` after atomically publishing `merged_unprovable_bak_tmp`
        // over `.delta.jsonl.bak` so unprovable `.delta.jsonl.bak` records are never overwritten!)
        // under the same `FileLock`.
        let rotated_delta_source_for_rollback = if delta_existed {
            if let (Some(merged_tmp), Some(hold_tmp)) =
                (&merged_unprovable_bak_tmp, &rotated_delta_hold_tmp)
            {
                if let Err(err) = replace_atomically(merged_tmp, &delta_bak_path) {
                    cleanup_early_temps(
                        &tmp_path,
                        &staged_backup_tmp,
                        &preserved_prev_delta_bak,
                        &merged_unprovable_bak_tmp,
                        &rotated_delta_hold_tmp,
                    );
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to atomically publish merged delta backup {:?}",
                            delta_bak_path
                        )
                    });
                }
                if let Err(err) = rotate_delta(&delta_path, hold_tmp) {
                    if let Some(ref pbt) = preserved_prev_delta_bak {
                        let _ = replace_atomically(pbt, &delta_bak_path);
                    }
                    cleanup_early_temps(
                        &tmp_path,
                        &staged_backup_tmp,
                        &preserved_prev_delta_bak,
                        &None,
                        &rotated_delta_hold_tmp,
                    );
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to rotate checkpoint delta log {:?} -> {:?}",
                            delta_path, hold_tmp
                        )
                    });
                }
                hold_tmp.clone()
            } else {
                if let Err(err) = rotate_delta(&delta_path, &delta_bak_path) {
                    cleanup_early_temps(
                        &tmp_path,
                        &staged_backup_tmp,
                        &preserved_prev_delta_bak,
                        &merged_unprovable_bak_tmp,
                        &rotated_delta_hold_tmp,
                    );
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to rotate checkpoint delta log {:?} -> {:?}",
                            delta_path, delta_bak_path
                        )
                    });
                }
                delta_bak_path.clone()
            }
        } else {
            delta_bak_path.clone()
        };

        // Step 4: Atomically publish the staged primary checkpoint over `path` and fsync the
        // parent directory. If Step 4 fails, restore rotated delta -> `.delta.jsonl` (and any
        // prior `.delta.jsonl.bak`) and clean up staged temp files so disk is 100% unchanged!
        if let Err(err) = publish_primary(&tmp_path, &path) {
            self.forget_persisted();
            let _ = fs::remove_file(&tmp_path);
            if let Some(ref bt) = staged_backup_tmp {
                let _ = fs::remove_file(bt);
            }
            if delta_existed {
                match rollback_rotated_delta(&rotated_delta_source_for_rollback, &delta_path) {
                    Ok(()) => {
                        if let Some(ref pbt) = preserved_prev_delta_bak {
                            if let Err(restore_prev_err) = replace_atomically(pbt, &delta_bak_path)
                            {
                                let _ = fs::remove_file(pbt);
                                return Err(anyhow::anyhow!(
                                    "Failed to atomically replace checkpoint {:?} from {:?}: {err}; \
                                     additionally failed to restore prior delta backup {:?}: {restore_prev_err}",
                                    path,
                                    tmp_path,
                                    delta_bak_path
                                ));
                            }
                        }
                    }
                    Err(rollback_err) => {
                        if let Some(ref pbt) = preserved_prev_delta_bak {
                            let _ = fs::remove_file(pbt);
                        }
                        if rotated_delta_source_for_rollback != delta_bak_path {
                            let _ = fs::remove_file(&rotated_delta_source_for_rollback);
                        }
                        tracing::error!(
                            "Primary checkpoint publish {:?} failed ({}) AND delta rollback {:?} -> {:?} failed ({}); preserving {:?} for generation-aware recovery",
                            path,
                            err,
                            rotated_delta_source_for_rollback,
                            delta_path,
                            rollback_err,
                            delta_bak_path
                        );
                        return Err(anyhow::anyhow!(
                            "Failed to atomically replace checkpoint {:?} from {:?}: {err}; \
                             additionally failed to roll back rotated delta backup {:?} -> {:?}: {rollback_err} \
                             (delta backup preserved at {:?} for recovery)",
                            path,
                            tmp_path,
                            rotated_delta_source_for_rollback,
                            delta_path,
                            delta_bak_path
                        ));
                    }
                }
            } else if let Some(ref pbt) = preserved_prev_delta_bak {
                let _ = fs::remove_file(pbt);
            }
            return Err(err).with_context(|| {
                format!(
                    "Failed to atomically replace checkpoint {:?} from {:?}",
                    path, tmp_path
                )
            });
        }

        #[cfg(unix)]
        let parent_sync_res: Result<()> = (|| {
            if let Some(parent) = path.parent() {
                let dir = fs::OpenOptions::new()
                    .read(true)
                    .open(parent)
                    .with_context(|| {
                        format!("Failed to open checkpoint directory for fsync {:?}", parent)
                    })?;
                dir.sync_all().with_context(|| {
                    format!("Failed to fsync checkpoint directory {:?}", parent)
                })?;
            }
            Ok(())
        })();
        #[cfg(not(unix))]
        let parent_sync_res: Result<()> = Ok(());

        if let Err(err) = parent_sync_res {
            self.forget_persisted();
            let mut rollback_failures: Vec<String> = Vec::new();
            if let Some(ref bt) = staged_backup_tmp {
                if let Err(restore_err) = replace_atomically(bt, &path) {
                    rollback_failures.push(format!(
                        "restoring primary checkpoint {:?} failed: {restore_err}",
                        path
                    ));
                }
            } else if !primary_existed {
                if let Err(rm_err) = fs::remove_file(&path) {
                    if rm_err.kind() != std::io::ErrorKind::NotFound {
                        rollback_failures.push(format!(
                            "unlinking newly published primary checkpoint {:?} failed: {rm_err}",
                            path
                        ));
                    }
                }
            }
            if delta_existed {
                match rollback_rotated_delta(&rotated_delta_source_for_rollback, &delta_path) {
                    Ok(()) => {
                        if let Some(ref pbt) = preserved_prev_delta_bak {
                            if let Err(restore_prev_err) = replace_atomically(pbt, &delta_bak_path)
                            {
                                let _ = fs::remove_file(pbt);
                                rollback_failures.push(format!(
                                    "restoring prior delta backup {:?} failed: {restore_prev_err}",
                                    delta_bak_path
                                ));
                            }
                        }
                    }
                    Err(rollback_err) => {
                        if let Some(ref pbt) = preserved_prev_delta_bak {
                            let _ = fs::remove_file(pbt);
                        }
                        if rotated_delta_source_for_rollback != delta_bak_path {
                            let _ = fs::remove_file(&rotated_delta_source_for_rollback);
                        }
                        rollback_failures.push(format!(
                            "rolling back rotated delta backup {:?} -> {:?} failed: {rollback_err} (backup preserved at {:?})",
                            rotated_delta_source_for_rollback, delta_path, delta_bak_path
                        ));
                    }
                }
            } else if let Some(ref pbt) = preserved_prev_delta_bak {
                let _ = fs::remove_file(pbt);
            }
            if let Some(ref bt) = staged_backup_tmp {
                let _ = fs::remove_file(bt);
            }
            if rollback_failures.is_empty() {
                return Err(err);
            }
            return Err(anyhow::anyhow!(
                "{err:#}; additionally rollback encountered failure(s): {}",
                rollback_failures.join("; ")
            ));
        }

        if let Some(pbt) = preserved_prev_delta_bak {
            let _ = fs::remove_file(&pbt);
        }
        if let Some(hold_tmp) = rotated_delta_hold_tmp {
            let _ = fs::remove_file(&hold_tmp);
        }

        if let Some(bt) = staged_backup_tmp {
            if let Err(err) = replace_atomically(&bt, &primary_bak_path) {
                let _ = fs::remove_file(&bt);
                tracing::warn!(
                    "Failed to publish staged checkpoint backup {:?}: {}",
                    primary_bak_path,
                    err
                );
            }
        }

        // Step 5: Remove `.delta.jsonl.bak` once proven superseded by the newly published
        // primary checkpoint (and fsync parent directory best-effort).
        if delta_existed || stale_delta_bak_existed {
            match self.inspect_delta_backup(&checkpoint.task_id) {
                Ok(Some(bak)) if bak.is_proven_superseded_by(checkpoint.version) => {
                    if let Err(err) = fs::remove_file(&delta_bak_path) {
                        if err.kind() != std::io::ErrorKind::NotFound {
                            tracing::warn!(
                                "Primary checkpoint {:?} published at v{}, but failed to unlink superseded delta backup {:?}: {} (will be cleaned up on next load)",
                                path,
                                checkpoint.version,
                                delta_bak_path,
                                err
                            );
                        }
                    }
                    sync_parent_dir_best_effort(&path);
                }
                Ok(Some(_)) => {
                    tracing::warn!(
                        "Preserving checkpoint delta backup {:?} after publishing {:?} at v{}: backup contains unparseable or newer records so supersession cannot be proven",
                        delta_bak_path,
                        path,
                        checkpoint.version
                    );
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(
                        "Preserving checkpoint delta backup {:?} after publishing {:?}: failed to inspect backup ({})",
                        delta_bak_path,
                        path,
                        err
                    );
                }
            }
        }

        Ok(())
    }

    fn delta_is_efficient(
        &self,
        checkpoint: &TaskCheckpoint,
        delta: &CheckpointDelta,
    ) -> Result<bool> {
        let full_size = serde_json::to_vec(checkpoint)
            .context("Failed to estimate full checkpoint size")?
            .len();
        let delta_size = serde_json::to_vec(delta)
            .context("Failed to estimate checkpoint delta size")?
            .len();

        // Require a meaningful reduction, not just a few bytes.
        Ok(delta_size + 128 < full_size)
    }

    fn append_delta(&self, task_id: &str, delta: &CheckpointDelta) -> Result<()> {
        self.append_delta_with_taint(task_id, delta, None)
    }

    fn append_delta_with_taint(
        &self,
        task_id: &str,
        delta: &CheckpointDelta,
        session_taint: Option<&crate::safety::taint_airlock::SessionTaintState>,
    ) -> Result<()> {
        let path = self.checkpoint_delta_path(task_id)?;
        let mut json_value =
            serde_json::to_value(delta).context("Failed to serialize checkpoint delta")?;
        if let Some(taint) = session_taint {
            if let Some(obj) = json_value.as_object_mut() {
                obj.insert(
                    "session_taint".to_string(),
                    serde_json::to_value(taint)
                        .context("Failed to serialize checkpoint delta session_taint")?,
                );
            }
        }
        redact::redact_json_for_model(&mut json_value);
        let envelope = CheckpointEnvelope::wrap(json_value)
            .context("Failed to create checkpoint delta envelope")?;
        let line = serde_json::to_string(&envelope)
            .context("Failed to serialize checkpoint delta envelope")?;

        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() => {}
            Ok(_) => bail!(
                "refusing checkpoint delta log that is a symlink or non-regular file: {:?}",
                path
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Failed to inspect checkpoint delta log"),
        }
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let mut file = options
            .open(&path)
            .with_context(|| format!("Failed to open checkpoint delta log {:?}", path))?;
        if !file.metadata()?.file_type().is_file() {
            bail!(
                "refusing checkpoint delta log that is a symlink or non-regular file: {:?}",
                path
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .with_context(|| format!("Failed to secure checkpoint delta log {:?}", path))?;
        }
        file.write_all(line.as_bytes())
            .with_context(|| format!("Failed to write checkpoint delta log {:?}", path))?;
        file.write_all(b"\n")
            .with_context(|| format!("Failed to write checkpoint delta newline {:?}", path))?;
        file.sync_all()
            .with_context(|| format!("Failed to fsync checkpoint delta log {:?}", path))?;
        Ok(())
    }

    fn should_compact_deltas(&self, task_id: &str) -> Result<bool> {
        let path = self.checkpoint_delta_path(task_id)?;
        if !path.exists() {
            return Ok(false);
        }

        ensure_regular_checkpoint_file(&path, "checkpoint delta log")?;

        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("Failed to stat checkpoint delta log {:?}", path))?;
        if metadata.len() > MAX_DELTA_FILE_BYTES {
            return Ok(true);
        }

        let content = read_regular_checkpoint_file(&path, "checkpoint delta log")?;
        let line_count = content
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count();
        Ok(line_count >= MAX_DELTA_ENTRIES_BEFORE_COMPACT)
    }

    fn clear_delta_log(&self, task_id: &str) -> Result<()> {
        let delta_path = self.checkpoint_delta_path(task_id)?;
        if delta_path.exists() {
            ensure_regular_checkpoint_file(&delta_path, "checkpoint delta log")?;
            fs::remove_file(&delta_path).with_context(|| {
                format!("Failed to delete checkpoint delta log {:?}", delta_path)
            })?;
        }
        Ok(())
    }

    /// Best-effort retention pruning: keep at most [`MAX_CHECKPOINT_FILES`]
    /// checkpoints (by mtime, most recent first) and delete the rest along
    /// with their matching `.delta.jsonl` and `.json.bak` files. A backup
    /// whose primary is gone counts as a checkpoint of its own.
    ///
    /// This is best-effort — any delete errors are logged and swallowed so a
    /// pruning failure never fails a `save`.
    fn prune_old_checkpoints(&self) {
        self.prune_old_checkpoints_with_cap(MAX_CHECKPOINT_FILES);
    }

    /// Best-effort retention pruning parameterized by `max_keep`.
    ///
    /// Acquires a non-blocking exclusive [`FileLock`] BEFORE unlinking a
    /// checkpoint's primary, delta, or backup files (skipping any checkpoint
    /// locked by another writer or reentrantly held by the current save), and
    /// intentionally leaves `*.json.lock` advisory lock files in place to
    /// preserve single-inode mutual exclusion across concurrent openers.
    pub(crate) fn prune_old_checkpoints_with_cap(&self, max_keep: usize) {
        // Prune the per-task subdirectories FIRST — they grow independently of
        // the flat `.json` files (one `<task_id>/failure_mode.json` dir per run)
        // and the `.json` logic below early-returns when few checkpoints exist,
        // which is exactly when the dirs still pile up (observed: thousands).
        self.prune_old_task_dirs();

        let entries = match fs::read_dir(&self.checkpoints_dir) {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!("prune_old_checkpoints: failed to read dir: {}", e);
                return;
            }
        };

        // Collect (primary path, mtime) per checkpoint: every `.json` primary,
        // plus every ORPHAN `<task>.json.bak` whose primary is gone (deleted
        // externally). An orphan backup is still a recoverable checkpoint —
        // `load` falls back to it — so it is not deleted on sight, but it
        // counts toward the retention cap by its own mtime; otherwise it
        // would never be pruned.
        let mut json_files: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
        for entry in entries.flatten() {
            if !entry
                .file_type()
                .map(|t| t.is_file() && !t.is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if let Some(task) = name.strip_suffix(".json.bak") {
                let primary = self.checkpoints_dir.join(format!("{task}.json"));
                if fs::symlink_metadata(&primary).is_err() {
                    let mtime = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    json_files.push((primary, mtime));
                }
                continue;
            }
            // Only consider .json files (not .json.tmp.*, .delta.jsonl, .json.lock).
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            // Skip backup/temp files.
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if stem.ends_with(".bak") || stem.ends_with(".tmp") {
                    continue;
                }
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            json_files.push((path, mtime));
        }

        if json_files.len() <= max_keep {
            return;
        }

        // Sort by mtime descending (most recent first).
        json_files.sort_by_key(|b| std::cmp::Reverse(b.1));

        let to_delete = &json_files[max_keep..];
        let mut pruned = 0usize;
        for (path, _) in to_delete {
            let Ok(lock) = FileLock::try_acquire(path) else {
                continue;
            };
            if !lock.held {
                continue;
            }

            // Derive the delta and backup paths from the checkpoint path.
            // The path is `checkpoints_dir/<task_id>.json`.
            // Delta:  `checkpoints_dir/<task_id>.delta.jsonl`
            // Backup: `checkpoints_dir/<task_id>.json.bak`
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();

            // Delete the checkpoint file (absent for an orphan backup) and any compressed `.chk.zst`.
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("prune_old_checkpoints: failed to delete {:?}: {}", path, e)
                }
            }
            let zst_path = path.with_extension("chk.zst");
            if fs::symlink_metadata(&zst_path).is_ok_and(|m| m.file_type().is_file()) {
                let _ = fs::remove_file(&zst_path);
            }

            // Delete matching delta log and any rotated delta backup.
            let delta_path = self.checkpoints_dir.join(format!("{}.delta.jsonl", stem));
            if fs::symlink_metadata(&delta_path).is_ok() {
                if let Err(e) = fs::remove_file(&delta_path) {
                    tracing::warn!(
                        "prune_old_checkpoints: failed to delete delta {:?}: {}",
                        delta_path,
                        e
                    );
                }
            }
            let delta_bak_path = self
                .checkpoints_dir
                .join(format!("{}.delta.jsonl.bak", stem));
            if fs::symlink_metadata(&delta_bak_path).is_ok_and(|m| m.file_type().is_file()) {
                let _ = fs::remove_file(&delta_bak_path);
            }

            // Delete matching backup.
            let bak_path = path.with_extension("json.bak");
            if fs::symlink_metadata(&bak_path).is_ok() {
                if let Err(e) = fs::remove_file(&bak_path) {
                    tracing::warn!(
                        "prune_old_checkpoints: failed to delete backup {:?}: {}",
                        bak_path,
                        e
                    );
                }
            }

            // Never unlink `lock_sibling_path(path)` (`*.json.lock`): unlinking an
            // advisory flock file while an fd is open splits the inode and breaks
            // mutual exclusion for blocked or racing writers.
            pruned += 1;
            drop(lock);
        }

        tracing::debug!(
            "prune_old_checkpoints: pruned {} checkpoint(s) exceeding cap of {}",
            pruned,
            max_keep,
        );
    }

    /// Cap the per-task subdirectories in the checkpoints dir at
    /// [`MAX_CHECKPOINT_FILES`], deleting the oldest (by mtime). Best-effort:
    /// errors are logged and swallowed.
    fn prune_old_task_dirs(&self) {
        let entries = match fs::read_dir(&self.checkpoints_dir) {
            Ok(e) => e,
            Err(_) => return,
        };
        let mut dirs: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
        for entry in entries.flatten() {
            if !entry
                .file_type()
                .map(|t| t.is_dir() && !t.is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            dirs.push((entry.path(), mtime));
        }
        if dirs.len() <= MAX_CHECKPOINT_FILES {
            return;
        }
        dirs.sort_by_key(|b| std::cmp::Reverse(b.1)); // most recent first
        for (path, _) in &dirs[MAX_CHECKPOINT_FILES..] {
            if let Err(e) = fs::remove_dir_all(path) {
                tracing::warn!("prune_old_task_dirs: failed to remove {:?}: {}", path, e);
            }
        }
    }

    #[cfg(test)]
    fn save_full_checkpoint(&self, checkpoint: &TaskCheckpoint) -> Result<()> {
        let path = self.checkpoint_path(&checkpoint.task_id)?;

        // Serialize to JSON value first so we can redact secrets
        let mut json_value =
            serde_json::to_value(checkpoint).context("Failed to serialize checkpoint")?;

        // Redact any secrets in the checkpoint data
        redact::redact_json_for_model(&mut json_value);

        // Wrap in an integrity envelope
        let envelope =
            CheckpointEnvelope::wrap(json_value).context("Failed to create checkpoint envelope")?;

        let json =
            serde_json::to_string_pretty(&envelope).context("Failed to format checkpoint JSON")?;

        // Atomic write: reserve a unique sibling with create_new, write and
        // sync it, then publish it with one replacement operation.
        let (tmp_path, mut tmp_file) = create_atomic_temp_file(&path, 0o600)
            .with_context(|| format!("Failed to create checkpoint temp file beside {:?}", path))?;
        tmp_file
            .write_all(json.as_bytes())
            .with_context(|| format!("Failed to write checkpoint temp file {:?}", tmp_path))?;
        tmp_file
            .sync_all()
            .with_context(|| format!("Failed to fsync checkpoint temp file {:?}", tmp_path))?;
        drop(tmp_file);
        // Snapshot the old primary to the backup without moving the primary
        // out of place. Moving it first creates a crash window where the
        // checkpoint name is absent, especially on Windows. Both backup and
        // primary are instead published with an atomic replacement.
        match regular_file_destination(&path) {
            Ok(false) => {}
            Ok(true) => {
                if self.try_load_from_path(&path).is_ok() {
                    let backup_path = path.with_extension("json.bak");
                    if let Err(error) = regular_file_destination(&backup_path) {
                        let _ = fs::remove_file(&tmp_path);
                        return Err(error).with_context(|| {
                            format!(
                                "Refusing to replace non-regular checkpoint backup {:?}",
                                backup_path
                            )
                        });
                    }
                    let (backup_tmp, mut backup_file) =
                        create_atomic_temp_file(&backup_path, 0o600).with_context(|| {
                            format!(
                                "Failed to create checkpoint backup temp beside {:?}",
                                backup_path
                            )
                        })?;
                    let backup_result = (|| -> Result<()> {
                        let primary = open_regular_checkpoint_file(&path, "checkpoint")?;
                        std::io::copy(
                            &mut primary.take(MAX_CHECKPOINT_FILE_BYTES),
                            &mut backup_file,
                        )?;
                        backup_file.sync_all()?;
                        drop(backup_file);
                        replace_atomically(&backup_tmp, &backup_path)?;
                        Ok(())
                    })();
                    if let Err(error) = backup_result {
                        let _ = fs::remove_file(&backup_tmp);
                        let _ = fs::remove_file(&tmp_path);
                        return Err(error).with_context(|| {
                            format!("Failed to refresh checkpoint backup {:?}", backup_path)
                        });
                    }
                }
            }
            Err(error) => {
                let _ = fs::remove_file(&tmp_path);
                return Err(error).with_context(|| {
                    format!(
                        "Refusing to replace non-regular checkpoint destination {:?}",
                        path
                    )
                });
            }
        }

        // Atomic replace (tmp → path), with a preserve/install/restore
        // fallback for Windows, where rename fails when the destination
        // exists. The caller holds the task's advisory lock across this
        // whole cycle.
        replace_atomically(&tmp_path, &path).with_context(|| {
            format!(
                "Failed to atomically replace checkpoint {:?} from {:?}",
                path, tmp_path
            )
        })?;
        #[cfg(unix)]
        {
            if let Some(parent) = path.parent() {
                let dir = fs::OpenOptions::new()
                    .read(true)
                    .open(parent)
                    .with_context(|| {
                        format!("Failed to open checkpoint directory for fsync {:?}", parent)
                    })?;
                dir.sync_all().with_context(|| {
                    format!("Failed to fsync checkpoint directory {:?}", parent)
                })?;
            }
        }
        Ok(())
    }

    /// Load a checkpoint from disk, verifying integrity.
    ///
    /// Supports both the new envelope format (with HMAC integrity digest) and the
    /// legacy bare-checkpoint format for backward compatibility.
    ///
    /// If the primary file is corrupted (invalid JSON, truncated, failed
    /// integrity check), this automatically attempts recovery via
    /// [`recover_from_corruption`](Self::recover_from_corruption).
    pub fn load(&self, task_id: &str) -> Result<TaskCheckpoint> {
        match self.load_with_status(task_id)? {
            CheckpointLoad::Clean(checkpoint) | CheckpointLoad::RecoveredFromBackup(checkpoint) => {
                Ok(checkpoint)
            }
            CheckpointLoad::RecoveryRequired { task_id, reason } => {
                // Honest status over optimistic success (AGENTS.md rule 3): a
                // fresh checkpoint is NOT a successful resume. The caller
                // decides whether to start a new task explicitly.
                Err(anyhow::anyhow!(
                    "checkpoint for task '{task_id}' is unrecoverable ({reason}); \
                     refusing to report a blank checkpoint as a resume — start a \
                     new task explicitly if you intend to"
                ))
            }
        }
    }

    /// Load a checkpoint with explicit recovery semantics (review finding:
    /// checkpoint loss was reported as a successful fresh "resume", erasing
    /// the distinction between continuation and a new task).
    pub fn load_with_status(&self, task_id: &str) -> Result<CheckpointLoad> {
        let path = self.checkpoint_path(task_id)?;
        // Reading may HEAL the delta log (truncating a torn tail), and
        // recovery re-saves the primary, so hold the task lock across the
        // whole load. Nested acquires (recovery → save) are no-ops via the
        // reentrancy registry.
        let _lock = FileLock::acquire(&path)?;

        // Load the PRIMARY file on its own. Only a genuine failure to read
        // or verify the primary itself may trigger backup recovery. A broken
        // DELTA log is NOT primary corruption: treating it as such used to
        // overwrite a healthy, newer primary with an older `.bak` copy and
        // discard every valid delta (crash-cascade bug — a power loss tearing
        // the final delta line cascaded into the PRIMARY being rolled back).
        let mut checkpoint = match self.try_load_from_path(&path) {
            Ok(checkpoint) => {
                ensure_checkpoint_identity(&checkpoint, task_id, &path)?;
                checkpoint
            }
            Err(primary_err) => {
                tracing::warn!(
                    "Primary checkpoint load failed for {:?}: {}. Attempting recovery.",
                    path,
                    primary_err
                );
                return match self.recover_from_corruption_with_reason(task_id)? {
                    Ok(checkpoint) => Ok(CheckpointLoad::RecoveredFromBackup(checkpoint)),
                    Err(recovery_reason) => Ok(CheckpointLoad::RecoveryRequired {
                        task_id: task_id.to_string(),
                        reason: format!("{primary_err}; {recovery_reason}"),
                    }),
                };
            }
        };

        // Strict delta replay (`P0 #2`): any corrupt/truncated line, I/O read
        // failure, conflicting same-version delta, or missing generation gap in
        // `.delta.jsonl` or `.delta.jsonl.bak` fails closed as `RecoveryRequired`
        // without consulting `.json.bak` or returning a partial `Ok(checkpoint)`.
        if let Err(delta_err) = self.apply_deltas(task_id, &mut checkpoint) {
            let rendered = format!("{delta_err:#}");
            if rendered.contains("holds task '") {
                return Err(delta_err);
            }
            return Ok(CheckpointLoad::RecoveryRequired {
                task_id: task_id.to_string(),
                reason: rendered,
            });
        }

        Ok(CheckpointLoad::Clean(checkpoint))
    }

    /// Inspect a checkpoint delta JSONL file, validating regular-file status and
    /// task identity on every parseable line.
    fn inspect_delta_file(
        &self,
        delta_file_path: &std::path::Path,
        task_id: &str,
        label: &str,
    ) -> Result<Option<InspectedDeltaBackup>> {
        match fs::symlink_metadata(delta_file_path) {
            Ok(metadata) if metadata.file_type().is_file() => {}
            Ok(_) => bail!(
                "refusing {label} that is a symlink or non-regular file: {:?}",
                delta_file_path
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("Failed to inspect {label}")),
        }

        let content = read_regular_checkpoint_file(delta_file_path, label)?;
        let mut valid_records = Vec::new();
        let mut parse_errors = Vec::new();
        for (idx, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let line_no = idx + 1;
            match parse_delta_record(line, delta_file_path, line_no) {
                Ok(record) => {
                    if record.delta.task_id != task_id {
                        bail!(
                            "{label} {:?} line {} holds task '{}', not requested task '{}'",
                            delta_file_path,
                            line_no,
                            record.delta.task_id,
                            task_id
                        );
                    }
                    valid_records.push((line_no, line.to_string(), record));
                }
                Err(err) => parse_errors.push((line_no, err)),
            }
        }
        Ok(Some(InspectedDeltaBackup {
            valid_records,
            parse_errors,
        }))
    }

    fn inspect_delta_backup(&self, task_id: &str) -> Result<Option<InspectedDeltaBackup>> {
        let delta_bak_path = self.checkpoint_delta_backup_path(task_id)?;
        self.inspect_delta_file(&delta_bak_path, task_id, "checkpoint delta backup")
    }

    fn apply_parsed_delta_record(
        checkpoint: &mut TaskCheckpoint,
        record: &ParsedDeltaRecord,
        path: &std::path::Path,
        line_no: usize,
    ) -> Result<()> {
        checkpoint.apply_delta(&record.delta).with_context(|| {
            format!(
                "Failed to apply checkpoint delta from {:?} line {}",
                path, line_no
            )
        })?;
        if let Some(ref taint) = record.session_taint {
            checkpoint.session_taint.merge(taint);
        }
        Ok(())
    }

    fn merge_recovered_backup_into_delta_log(
        delta_bak_path: &std::path::Path,
        delta_path: &std::path::Path,
        applied_raw_lines: &[String],
    ) -> Result<()> {
        if applied_raw_lines.is_empty() {
            if delta_path.exists() {
                ensure_regular_checkpoint_file(delta_path, "checkpoint delta log")?;
                let _ = fs::remove_file(delta_path);
            }
        } else {
            let (tmp_path, mut tmp_file) = create_atomic_temp_file(delta_path, 0o600)
                .with_context(|| {
                    format!(
                        "Failed to create merged delta temp file beside {:?}",
                        delta_path
                    )
                })?;
            let write_res = (|| -> Result<()> {
                for line in applied_raw_lines {
                    tmp_file.write_all(line.as_bytes())?;
                    tmp_file.write_all(b"\n")?;
                }
                tmp_file.sync_all()?;
                drop(tmp_file);
                replace_atomically(&tmp_path, delta_path).with_context(|| {
                    format!(
                        "Failed to atomically publish merged checkpoint delta log {:?}",
                        delta_path
                    )
                })?;
                sync_parent_dir_best_effort(delta_path);
                Ok(())
            })();
            if let Err(err) = write_res {
                let _ = fs::remove_file(&tmp_path);
                return Err(err);
            }
        }

        if let Err(err) = fs::remove_file(delta_bak_path) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(
                    "Merged checkpoint delta backup {:?} into {:?}, but failed to unlink {:?}: {}",
                    delta_bak_path,
                    delta_path,
                    delta_bak_path,
                    err
                );
            }
        }
        sync_parent_dir_best_effort(delta_bak_path);
        Ok(())
    }

    fn apply_deltas(&self, task_id: &str, checkpoint: &mut TaskCheckpoint) -> Result<()> {
        // Strict fail-closed delta inspection, canonical deduplication,
        // contiguous generation validation, and atomic replay (`P0 #2`).
        let _lock = FileLock::acquire(&self.checkpoint_path(task_id)?)?;
        let primary_version = checkpoint.version;
        let delta_bak_path = self.checkpoint_delta_backup_path(task_id)?;
        let path = self.checkpoint_delta_path(task_id)?;

        let bak_state = self.inspect_delta_backup(task_id)?;
        if let Some(ref bak) = bak_state {
            if !bak.parse_errors.is_empty() {
                let (first_line, first_err) = &bak.parse_errors[0];
                bail!(
                    "checkpoint delta backup {:?} contains {} corrupt or unparseable line(s) (first at line {}: {first_err:#}); refusing partial replay because supersession cannot be proven",
                    delta_bak_path,
                    bak.parse_errors.len(),
                    first_line
                );
            }
        }

        let live_state = self.inspect_delta_file(&path, task_id, "checkpoint delta log")?;
        if let Some(ref live) = live_state {
            if !live.parse_errors.is_empty() {
                let (first_line, first_err) = &live.parse_errors[0];
                bail!(
                    "checkpoint delta log {:?} contains {} corrupt or truncated line(s) (first at line {}: {first_err:#}); refusing partial checkpoint replay",
                    path,
                    live.parse_errors.len(),
                    first_line
                );
            }
        }

        if bak_state.is_none() && live_state.is_none() {
            return Ok(());
        }

        struct SourcedDeltaRecord<'a> {
            source_path: &'a std::path::Path,
            line_no: usize,
            raw_line: &'a str,
            record: &'a ParsedDeltaRecord,
        }

        let mut all_records: Vec<SourcedDeltaRecord<'_>> = Vec::new();
        if let Some(ref bak) = bak_state {
            for (line_no, raw_line, record) in &bak.valid_records {
                all_records.push(SourcedDeltaRecord {
                    source_path: &delta_bak_path,
                    line_no: *line_no,
                    raw_line: raw_line.as_str(),
                    record,
                });
            }
        }
        if let Some(ref live) = live_state {
            for (line_no, raw_line, record) in &live.valid_records {
                all_records.push(SourcedDeltaRecord {
                    source_path: &path,
                    line_no: *line_no,
                    raw_line: raw_line.as_str(),
                    record,
                });
            }
        }

        // 1. Validate individual version ordering and perform canonical-only deduplication
        //    by `target_version` across `.delta.jsonl.bak` and `.delta.jsonl` (`P0 #2a`).
        let mut by_target_version: std::collections::BTreeMap<u32, SourcedDeltaRecord<'_>> =
            std::collections::BTreeMap::new();
        for candidate in all_records {
            let base_ver = candidate.record.delta.base_version;
            let target_ver = candidate.record.delta.target_version;
            if target_ver <= base_ver {
                bail!(
                    "invalid checkpoint delta version range in {:?} line {}: base_version {} >= target_version {}",
                    candidate.source_path,
                    candidate.line_no,
                    base_ver,
                    target_ver
                );
            }
            match by_target_version.entry(target_ver) {
                std::collections::btree_map::Entry::Occupied(existing) => {
                    let existing = existing.get();
                    if !existing.record.is_canonically_identical(candidate.record) {
                        bail!(
                            "conflicting checkpoint delta records for target_version {} between {:?}:{} and {:?}:{}; refusing to pick one divergent delta history over another",
                            target_ver,
                            existing.source_path,
                            existing.line_no,
                            candidate.source_path,
                            candidate.line_no
                        );
                    }
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert(candidate);
                }
            }
        }

        // 2. Collect active delta records (`target_version > primary_version`) in version order,
        //    rejecting divergent branches from the same `base_version` and enforcing a strict
        //    contiguous gap-free generation sequence starting at `primary_version` (`P0 #2b`).
        let mut active_records: Vec<SourcedDeltaRecord<'_>> = Vec::new();
        let mut seen_active_bases: std::collections::BTreeMap<u32, (&std::path::Path, usize, u32)> =
            std::collections::BTreeMap::new();
        for (target_ver, entry) in by_target_version {
            if target_ver <= primary_version {
                tracing::info!(
                    "Skipping superseded checkpoint delta from {:?} line {} (delta target_version {} <= base checkpoint version {})",
                    entry.source_path,
                    entry.line_no,
                    target_ver,
                    primary_version
                );
                continue;
            }
            let base_ver = entry.record.delta.base_version;
            match seen_active_bases.entry(base_ver) {
                std::collections::btree_map::Entry::Occupied(prev) => {
                    let (prev_path, prev_line, prev_target) = *prev.get();
                    bail!(
                        "conflicting divergent checkpoint delta branches from base_version {} ({:?}:{} -> v{} vs {:?}:{} -> v{})",
                        base_ver,
                        prev_path,
                        prev_line,
                        prev_target,
                        entry.source_path,
                        entry.line_no,
                        target_ver
                    );
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    slot.insert((entry.source_path, entry.line_no, target_ver));
                }
            }
            active_records.push(entry);
        }

        let mut working = checkpoint.clone();
        let mut applied_raw_lines: Vec<String> = Vec::with_capacity(active_records.len());
        for entry in &active_records {
            let expected_base = working.version;
            let actual_base = entry.record.delta.base_version;
            let actual_target = entry.record.delta.target_version;
            if actual_base != expected_base {
                if actual_base > expected_base {
                    bail!(
                        "missing intermediate checkpoint delta generation gap before {:?} line {}: expected base_version {} (after v{}), found {} -> {}",
                        entry.source_path,
                        entry.line_no,
                        expected_base,
                        expected_base,
                        actual_base,
                        actual_target
                    );
                } else {
                    bail!(
                        "non-contiguous overlapping checkpoint delta generation at {:?} line {}: current version is {}, but delta spans {} -> {}",
                        entry.source_path,
                        entry.line_no,
                        expected_base,
                        actual_base,
                        actual_target
                    );
                }
            }
            Self::apply_parsed_delta_record(
                &mut working,
                entry.record,
                entry.source_path,
                entry.line_no,
            )?;
            applied_raw_lines.push(entry.raw_line.to_string());
        }

        // Commit hydrated checkpoint in memory ONLY after the entire chain validated and applied.
        *checkpoint = working;

        // 3. Reconcile on-disk `.delta.jsonl.bak` and `.delta.jsonl` after successful validation.
        let bak_existed = bak_state.is_some();
        let live_existed = live_state.is_some();
        let bak_had_newer = bak_state
            .as_ref()
            .is_some_and(|b| b.has_newer_records_than(primary_version));

        if bak_existed && !bak_had_newer {
            if let Err(err) = fs::remove_file(&delta_bak_path) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        "Failed to unlink superseded checkpoint delta backup {:?}: {}",
                        delta_bak_path,
                        err
                    );
                }
            }
            sync_parent_dir_best_effort(&delta_bak_path);
            if live_existed && active_records.is_empty() {
                let _ = self.clear_delta_log(task_id);
            }
        } else if bak_had_newer && !live_existed {
            match rotate_regular_file_preserving_source(&delta_bak_path, &path) {
                Ok(()) => {
                    sync_parent_dir_best_effort(&path);
                }
                Err(err) => {
                    tracing::warn!(
                        "Failed to restore checkpoint delta backup {:?} -> {:?}: {}; keeping backup on disk",
                        delta_bak_path,
                        path,
                        err
                    );
                }
            }
        } else if bak_had_newer && live_existed {
            if let Err(err) = Self::merge_recovered_backup_into_delta_log(
                &delta_bak_path,
                &path,
                &applied_raw_lines,
            ) {
                tracing::warn!(
                    "Failed to merge recovered checkpoint delta backup {:?} into {:?}: {}; preserving {:?} on disk",
                    delta_bak_path,
                    path,
                    err,
                    delta_bak_path
                );
            }
        } else if live_existed
            && active_records.is_empty()
            && live_state
                .as_ref()
                .is_some_and(|l| !l.valid_records.is_empty())
        {
            tracing::info!(
                "Checkpoint delta log {:?} contains only obsolete deltas from a prior compacted base; clearing obsolete delta log",
                path
            );
            let _ = self.clear_delta_log(task_id);
        }

        Ok(())
    }

    /// Attempt to load and verify a checkpoint from a specific path.
    fn try_load_from_path(&self, path: &std::path::Path) -> Result<TaskCheckpoint> {
        let json = if path.extension().and_then(|s| s.to_str()) == Some("zst") {
            let file = open_regular_checkpoint_file(path, "compressed checkpoint")?;
            let mut compressed = Vec::new();
            file.take(MAX_CHECKPOINT_FILE_BYTES + 1)
                .read_to_end(&mut compressed)
                .with_context(|| format!("Failed to read compressed checkpoint {:?}", path))?;
            if compressed.len() as u64 > MAX_CHECKPOINT_FILE_BYTES {
                bail!(
                    "Compressed checkpoint {:?} exceeds maximum size limit",
                    path
                );
            }
            let decompressed = zstd::decode_all(&compressed[..])
                .with_context(|| format!("Failed to decompress checkpoint {:?}", path))?;
            String::from_utf8(decompressed)
                .with_context(|| format!("Decompressed checkpoint {:?} is not valid UTF-8", path))?
        } else if !path.exists() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            let zst_path = path.with_extension("chk.zst");
            if zst_path.exists() {
                return self.try_load_from_path(&zst_path);
            }
            read_regular_checkpoint_file(path, "checkpoint")?
        } else {
            read_regular_checkpoint_file(path, "checkpoint")?
        };

        // Try to parse as an envelope first (new format with integrity check)
        if let Ok(envelope) = serde_json::from_str::<CheckpointEnvelope>(&json) {
            // Verify integrity before deserializing the payload
            envelope
                .verify()
                .with_context(|| format!("Checkpoint integrity check failed for {:?}", path))?;

            let checkpoint: TaskCheckpoint = serde_json::from_value(envelope.payload)
                .context("Failed to deserialize checkpoint from envelope payload")?;
            return Ok(checkpoint);
        }

        // Fall back to legacy format (bare checkpoint without envelope)
        let checkpoint: TaskCheckpoint =
            serde_json::from_str(&json).context("Failed to deserialize checkpoint")?;
        Ok(checkpoint)
    }

    /// Attempt to recover a corrupted checkpoint.
    ///
    /// Strategy:
    /// 0. FIRST re-check the primary: recovery must never prefer an older
    ///    backup over a healthy primary. The caller only reaches this after
    ///    a primary load failure, but that failure may have been transient
    ///    (or the file repaired meanwhile) — if the primary parses NOW, it
    ///    wins and no backup is consulted or written.
    /// 1. Then try the `.json.bak` backup (created by [`Self::save`]).
    /// 2. If the backup is also unusable, return `None` — the caller decides
    ///    how to surface recovery-required state. No fresh checkpoint is
    ///    created here: a blank checkpoint must never masquerade as a resume
    ///    (review finding), and creating one would overwrite the evidence.
    ///
    /// Only genuine PRIMARY parse/integrity failures reach this function:
    /// `load_with_status` never routes a delta-log failure here, so a broken
    /// delta log can no longer roll a healthy primary back to an older
    /// backup (crash-cascade fix).
    pub fn recover_from_corruption(&self, task_id: &str) -> Result<Option<TaskCheckpoint>> {
        Ok(self.recover_from_corruption_with_reason(task_id)?.ok())
    }

    fn recover_from_corruption_with_reason(
        &self,
        task_id: &str,
    ) -> Result<std::result::Result<TaskCheckpoint, String>> {
        let _lock = FileLock::acquire(&self.checkpoint_path(task_id)?)?;
        let primary_path = self.checkpoint_path(task_id)?;

        // Step 0: never prefer an older backup over a healthier primary.
        // Never return a partial `Ok(checkpoint)` when delta replay fails (`P0 #2c`).
        if let Ok(mut checkpoint) = self.try_load_from_path(&primary_path) {
            ensure_checkpoint_identity(&checkpoint, task_id, &primary_path)?;
            tracing::warn!(
                "Primary checkpoint {:?} is readable despite the earlier failure; keeping it over any backup.",
                primary_path
            );
            return match self.apply_deltas(task_id, &mut checkpoint) {
                Ok(()) => Ok(Ok(checkpoint)),
                Err(e) => {
                    let rendered = format!("{e:#}");
                    if rendered.contains("holds task '") {
                        return Err(e);
                    }
                    tracing::warn!(
                        "Failed to replay deltas onto readable primary {:?} during recovery: {}; refusing partial checkpoint recovery",
                        primary_path,
                        rendered
                    );
                    Ok(Err(format!("delta replay onto primary failed: {rendered}")))
                }
            };
        }

        let backup_path = primary_path.with_extension("json.bak");

        // Attempt 1: try the backup file
        if backup_path.exists() {
            match self.try_load_from_path(&backup_path) {
                Ok(mut checkpoint) => {
                    ensure_checkpoint_identity(&checkpoint, task_id, &backup_path)?;
                    tracing::info!(
                        "Recovered base checkpoint for task '{}' from backup {:?}",
                        task_id,
                        backup_path
                    );
                    // Replay any valid newer deltas (including `.delta.jsonl.bak`) BEFORE
                    // re-saving primary. If delta replay fails (corrupt delta, conflicting
                    // versions, or missing intermediate generation between `.json.bak` and
                    // `.delta.jsonl`), fail closed instead of returning a partial checkpoint!
                    return match self.apply_deltas(task_id, &mut checkpoint) {
                        Ok(()) => {
                            if let Err(e) = self.save(&checkpoint) {
                                tracing::warn!(
                                    "Failed to re-save recovered checkpoint for '{}': {}",
                                    task_id,
                                    e
                                );
                            }
                            Ok(Ok(checkpoint))
                        }
                        Err(e) => {
                            let rendered = format!("{e:#}");
                            if rendered.contains("holds task '") {
                                return Err(e);
                            }
                            tracing::warn!(
                                "Recovered base from backup {:?} for '{}', but delta replay failed ({}); refusing partial recovery and preserving on-disk evidence",
                                backup_path,
                                task_id,
                                rendered
                            );
                            Ok(Err(format!("backup delta replay failed: {rendered}")))
                        }
                    };
                }
                Err(e) => {
                    tracing::warn!("Backup checkpoint {:?} is also corrupt: {}", backup_path, e);
                }
            }
        }

        // Both primary and backup are unreadable. The task description, message
        // history, and audit trail are gone, and any filesystem changes made
        // before the crash are ORPHANED. Surface that loudly — and return Err(reason)
        // so the caller reports RecoveryRequired instead of a fake resume.
        tracing::warn!(
            "DATA LOSS: checkpoint for task '{}' and its backup are both unreadable. \
             Prior messages/audit are lost and any uncommitted file changes from \
             before the crash are now untracked — review the working tree manually.",
            task_id
        );
        Ok(Err(
            "primary and backup checkpoints are both unreadable".to_string()
        ))
    }

    /// Save a checkpoint with retry and exponential backoff.
    ///
    /// Attempts up to 3 saves with delays of 100 ms, 500 ms, and 2000 ms
    /// between failures.  Each failure is logged.  Returns the first success
    /// or the last error.
    pub fn save_with_retry(&self, checkpoint: &TaskCheckpoint) -> Result<()> {
        const DELAYS_MS: [u64; 3] = [100, 500, 2000];

        let mut last_err: Option<anyhow::Error> = None;

        for (attempt, delay_ms) in DELAYS_MS.iter().enumerate() {
            if attempt > 0 {
                if let Some(ref e) = last_err {
                    tracing::warn!(
                        "Checkpoint save attempt {}/3 failed for task '{}': {}. Retrying in {} ms.",
                        attempt,
                        checkpoint.task_id,
                        e,
                        delay_ms
                    );
                }
                std::thread::sleep(std::time::Duration::from_millis(*delay_ms));
            }

            match self.save(checkpoint) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        Err(last_err.map_or_else(
            || {
                anyhow::anyhow!(
                    "Checkpoint save failed: all {} retry attempts exhausted",
                    DELAYS_MS.len()
                )
            },
            |e| {
                anyhow::anyhow!(
                    "Checkpoint save failed after {} attempts: {}",
                    DELAYS_MS.len(),
                    e
                )
            },
        ))
    }

    /// List all saved tasks
    pub fn list_tasks(&self) -> Result<Vec<TaskSummary>> {
        let mut summaries = Vec::new();

        if !self.checkpoints_dir.exists() {
            return Ok(summaries);
        }

        for entry in fs::read_dir(&self.checkpoints_dir)? {
            let entry = entry?;
            let path = entry.path();
            let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if file_name.starts_with('.') {
                continue;
            }
            let stem_opt = file_name.strip_suffix(".json").or_else(|| {
                file_name
                    .strip_suffix(".chk.zst")
                    .filter(|&id| !self.checkpoints_dir.join(format!("{id}.json")).exists())
            });

            if let Some(stem) = stem_opt {
                let lock_target = self.checkpoints_dir.join(format!("{stem}.json"));
                let Ok(_lock) = FileLock::acquire(&lock_target) else {
                    tracing::warn!(
                        "Skipping checkpoint {:?}: failed to acquire advisory lock {:?}",
                        path,
                        lock_target
                    );
                    continue;
                };
                if let Ok(mut checkpoint) = self.try_load_from_path(&path) {
                    let real_task_id = checkpoint.task_id.clone();
                    if let Err(e) = self.apply_deltas(&real_task_id, &mut checkpoint) {
                        tracing::warn!(
                            "Skipping checkpoint {:?} due to invalid deltas: {}",
                            path,
                            e
                        );
                        continue;
                    }
                    summaries.push(checkpoint.to_summary());
                }
            }
        }

        // Sort by updated_at descending (most recent first)
        summaries.sort_by_key(|x| std::cmp::Reverse(x.updated_at));

        Ok(summaries)
    }

    /// Find the most recently updated checkpoint that is SAFE to auto-resume at
    /// startup — meaning it belongs to the CURRENT workspace and was left
    /// mid-run (or was stopped by the iteration cap while otherwise healthy).
    ///
    /// Two gates:
    /// - **Workspace**: `workspace` is the canonical absolute working
    ///   directory of the current process, and only checkpoints whose recorded
    ///   `project_root` matches it exactly are eligible. A task created in
    ///   another repository must never be pulled into this one — resuming
    ///   project A's instructions inside project B would execute A's file
    ///   edits against B's tree. Legacy checkpoints without a recorded
    ///   `project_root` cannot be validated and are skipped (they remain
    ///   reachable via explicit `resume <id>`).
    /// - **Status**: [`TaskStatus::InProgress`] qualifies (a crash or restart
    ///   leaves the status InProgress), and so does a [`TaskStatus::Failed`]
    ///   checkpoint whose terminal stop is the iteration/step-cap family —
    ///   see `terminal_stop_allows_autochain`. `Paused` tasks and every
    ///   other failure class stay explicit-`resume` territory: a crashed or
    ///   safety-stopped checkpoint must not auto-chain.
    /// - **User task**: the same gate `--continue` applies — session-exit
    ///   placeholders and checkpoints with no user message are never
    ///   auto-resumed (see [`TaskCheckpoint::implicit_resume_blocker`]).
    ///
    /// Ordering and hydration match [`Self::list_tasks`]: delta logs are
    /// replayed (so a delta that flips a task to Completed is visible even
    /// when the base file is stale), unreadable entries are skipped, and the
    /// result is the newest eligible checkpoint by hydrated `updated_at`.
    /// Returns `Ok(None)` when no eligible checkpoint exists.
    pub fn latest_autoresumable_task(&self, workspace: &str) -> Result<Option<TaskSummary>> {
        // Summaries are already newest-first. A Failed candidate needs its
        // terminal stop reason, which the summary does not carry — hydrate
        // the full checkpoint for those (rare, and only within the current
        // workspace). An unrecoverable checkpoint is skipped, never chained.
        for summary in self.list_tasks()? {
            if summary.project_root.as_deref() != Some(workspace) {
                continue;
            }
            // Same user-task gate as `--continue`: a session-exit placeholder
            // or a checkpoint with no user message has nothing to resume.
            if is_placeholder_task_description(&summary.task_description) {
                continue;
            }
            match summary.status {
                TaskStatus::InProgress => match self.load(&summary.task_id) {
                    Ok(checkpoint)
                        if checkpoint.status == TaskStatus::InProgress
                            && checkpoint.project_root.as_deref() == Some(workspace)
                            && checkpoint.implicit_resume_blocker().is_none() =>
                    {
                        return Ok(Some(checkpoint.to_summary()));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(
                            "auto-resume: skipping unrecoverable checkpoint '{}': {}",
                            summary.task_id,
                            e
                        );
                    }
                },
                TaskStatus::Failed => match self.load(&summary.task_id) {
                    Ok(checkpoint)
                        if checkpoint.status == TaskStatus::Failed
                            && checkpoint.project_root.as_deref() == Some(workspace)
                            && terminal_stop_allows_autochain(&checkpoint)
                            && checkpoint.implicit_resume_blocker().is_none() =>
                    {
                        return Ok(Some(checkpoint.to_summary()));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(
                            "auto-resume: skipping unrecoverable failed checkpoint '{}': {}",
                            summary.task_id,
                            e
                        );
                    }
                },
                _ => {}
            }
        }
        Ok(None)
    }

    fn verify_deletable_checkpoint_file(
        &self,
        path: &std::path::Path,
        requested_task_id: &str,
        label: &str,
    ) -> Result<()> {
        ensure_regular_checkpoint_file(path, label)?;
        match self.try_load_from_path(path) {
            Ok(checkpoint) => ensure_checkpoint_identity(&checkpoint, requested_task_id, path),
            Err(_) => {
                // Corrupt/torn primary or backup: allow deletion unless a readable JSON
                // `task_id` proves this file belongs to a colliding unsanitized `task_id`.
                let file = open_regular_checkpoint_file(path, label)?;
                let mut raw_bytes = Vec::new();
                file.take(MAX_CHECKPOINT_FILE_BYTES + 1)
                    .read_to_end(&mut raw_bytes)?;
                if raw_bytes.len() as u64 > MAX_CHECKPOINT_FILE_BYTES {
                    return Ok(());
                }
                let decoded = if path.extension().and_then(|s| s.to_str()) == Some("zst") {
                    zstd::decode_all(&raw_bytes[..]).unwrap_or(raw_bytes)
                } else {
                    raw_bytes
                };
                if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&decoded) {
                    let found_id = val.get("task_id").and_then(|v| v.as_str()).or_else(|| {
                        val.get("payload")
                            .and_then(|p| p.get("task_id"))
                            .and_then(|v| v.as_str())
                    });
                    if let Some(other_id) = found_id.filter(|&id| id != requested_task_id) {
                        bail!(
                            "checkpoint path {:?} holds task '{}', not requested task '{}'",
                            path,
                            other_id,
                            requested_task_id
                        );
                    }
                }
                Ok(())
            }
        }
    }

    fn verify_deletable_delta_file(
        path: &std::path::Path,
        requested_task_id: &str,
        label: &str,
    ) -> Result<()> {
        ensure_regular_checkpoint_file(path, label)?;
        let file = open_regular_checkpoint_file(path, label)?;
        let mut raw_bytes = Vec::new();
        file.take(MAX_CHECKPOINT_FILE_BYTES + 1)
            .read_to_end(&mut raw_bytes)?;
        let text = String::from_utf8_lossy(&raw_bytes);
        for (idx, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(delta) = parse_delta_line(line, path, idx + 1) {
                if delta.task_id != requested_task_id {
                    bail!(
                        "checkpoint delta path {:?} holds task '{}', not requested task '{}'",
                        path,
                        delta.task_id,
                        requested_task_id
                    );
                }
            } else if let Ok(val) = serde_json::from_str::<serde_json::Value>(line) {
                let found_id = val.get("task_id").and_then(|v| v.as_str()).or_else(|| {
                    val.get("payload")
                        .and_then(|p| p.get("task_id"))
                        .and_then(|v| v.as_str())
                });
                if let Some(other_id) = found_id.filter(|&id| id != requested_task_id) {
                    bail!(
                        "checkpoint delta path {:?} holds task '{}', not requested task '{}'",
                        path,
                        other_id,
                        requested_task_id
                    );
                }
            }
        }
        Ok(())
    }

    /// Delete a checkpoint and all associated compressed, backup, and delta files.
    pub fn delete(&self, task_id: &str) -> Result<()> {
        let path = self.checkpoint_path(task_id)?;
        // Primary + `.chk.zst` + backup + delta logs are removed as one unit under
        // the task's advisory lock so a concurrent writer observes either all or nothing.
        let _lock = FileLock::acquire(&path)?;
        let zst_path = path.with_extension("chk.zst");
        let backup_path = path.with_extension("json.bak");
        let delta_path = self.checkpoint_delta_path(task_id)?;
        let delta_bak_path = self.checkpoint_delta_backup_path(task_id)?;

        let path_exists = |p: &std::path::Path| -> Result<bool> {
            match fs::symlink_metadata(p) {
                Ok(_) => Ok(true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e).with_context(|| format!("Failed to inspect {:?}", p)),
            }
        };

        let primary_exists = path_exists(&path)?;
        let zst_exists = path_exists(&zst_path)?;
        let backup_exists = path_exists(&backup_path)?;
        let delta_exists = path_exists(&delta_path)?;
        let delta_bak_exists = path_exists(&delta_bak_path)?;

        // Validate the whole set before removing any member: reject symlinks/non-regular
        // files and colliding unsanitized task IDs while tolerating torn/corrupt bytes.
        if primary_exists {
            self.verify_deletable_checkpoint_file(&path, task_id, "checkpoint")?;
        }
        if zst_exists {
            self.verify_deletable_checkpoint_file(&zst_path, task_id, "compressed checkpoint")?;
        }
        if backup_exists {
            self.verify_deletable_checkpoint_file(&backup_path, task_id, "checkpoint backup")?;
        }
        if delta_exists {
            Self::verify_deletable_delta_file(&delta_path, task_id, "checkpoint delta log")?;
        }
        if delta_bak_exists {
            Self::verify_deletable_delta_file(&delta_bak_path, task_id, "checkpoint delta backup")?;
        }

        self.forget_persisted();

        let remove_if_present = |p: &std::path::Path, label: &str| -> Result<()> {
            match fs::remove_file(p) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e).with_context(|| format!("Failed to delete {label}: {:?}", p)),
            }
        };

        if primary_exists {
            remove_if_present(&path, "checkpoint")?;
        }
        if zst_exists {
            remove_if_present(&zst_path, "compressed checkpoint")?;
        }
        if backup_exists {
            remove_if_present(&backup_path, "checkpoint backup")?;
        }
        if delta_exists {
            remove_if_present(&delta_path, "checkpoint delta log")?;
        }
        if delta_bak_exists {
            remove_if_present(&delta_bak_path, "checkpoint delta backup")?;
        }
        sync_parent_dir_best_effort(&path);
        Ok(())
    }

    /// Check if any checkpoint artifact for `task_id` exists on disk.
    pub fn exists(&self, task_id: &str) -> bool {
        let Ok(path) = self.checkpoint_path(task_id) else {
            return false;
        };
        let zst_path = path.with_extension("chk.zst");
        let backup_path = path.with_extension("json.bak");
        let Ok(delta_path) = self.checkpoint_delta_path(task_id) else {
            return false;
        };
        let Ok(delta_bak_path) = self.checkpoint_delta_backup_path(task_id) else {
            return false;
        };
        [path, zst_path, backup_path, delta_path, delta_bak_path]
            .iter()
            .any(|candidate| fs::symlink_metadata(candidate).is_ok())
    }

    /// Get the checkpoints directory path (test helper)
    #[cfg(test)]
    pub fn checkpoints_dir(&self) -> &PathBuf {
        &self.checkpoints_dir
    }
}

/// Whether a FAILED checkpoint's terminal stop is in the iteration/step-cap
/// family — the ONLY failure class `--autocontinue` may chain without
/// operator review. A cap stop means the run was bounded by budget
/// accounting while otherwise healthy, so chaining it continues productive
/// work; a crash leaves the status `InProgress` (already eligible), and
/// every other terminal failure — safety/killswitch stops, guard aborts
/// (READ_LOOP_NO_EDIT, WORKSPACE_STAGNATION, …), provider errors — must not
/// auto-chain. The typed `AUTO_CONTINUE_LIMIT` stop is also excluded: its
/// per-task chain budget is already spent, and re-chaining it on every
/// startup would defeat `MAX_AUTO_CONTINUES` (the bound exists to turn
/// exactly that pattern into a typed stop).
///
/// The terminal failure is the checkpoint's LAST error entry, logged
/// unrecovered by `fail_checkpoint` with the loop's reason verbatim.
fn terminal_stop_allows_autochain(checkpoint: &TaskCheckpoint) -> bool {
    checkpoint.errors.last().is_some_and(|entry| {
        !entry.recovered
            && entry.error.trim() == crate::agent::loop_control::MAX_ITERATIONS_STOP_REASON
    })
}

/// Task descriptions written by session-exit auto-saves rather than by a
/// user task — by this build or earlier ones. A journal entry carrying one
/// of these has no instruction to resume: continuing it runs an agent turn
/// with nothing to do, which in testing went on to mutate files.
pub const SESSION_EXIT_PLACEHOLDER_DESCRIPTIONS: &[&str] = &[
    "interactive session exit",
    "interactive basic session exit",
    "TUI session exit",
    "interactive session",
];

/// True when `description` is empty or a session-exit placeholder.
pub fn is_placeholder_task_description(description: &str) -> bool {
    let d = description.trim();
    d.is_empty() || SESSION_EXIT_PLACEHOLDER_DESCRIPTIONS.contains(&d)
}

/// Why a journal entry cannot be implicitly resumed (`--continue`,
/// `--autocontinue`). Explicit `selfware resume <id>` is unaffected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotResumableReason {
    /// Empty description or a session-exit placeholder.
    PlaceholderDescription,
    /// The saved conversation holds no non-empty user message (e.g. a
    /// step-0 save), so there is no instruction to continue.
    NoUserMessage,
}

impl NotResumableReason {
    /// Short human-readable reason for CLI output.
    pub fn describe(self) -> &'static str {
        match self {
            Self::PlaceholderDescription => "session-exit placeholder, no user task",
            Self::NoUserMessage => "no user message in the saved conversation",
        }
    }
}

impl TaskCheckpoint {
    /// `None` when this checkpoint carries a real user task an implicit
    /// resume can continue; otherwise why it cannot.
    pub fn implicit_resume_blocker(&self) -> Option<NotResumableReason> {
        if is_placeholder_task_description(&self.task_description) {
            return Some(NotResumableReason::PlaceholderDescription);
        }
        let has_user_message = self
            .messages
            .iter()
            .any(|m| m.role == "user" && !m.content.text_all().trim().is_empty());
        if !has_user_message {
            return Some(NotResumableReason::NoUserMessage);
        }
        None
    }
}

/// Result of picking the session `--continue` resumes.
#[derive(Debug, Default)]
pub struct ContinueSelection {
    /// Newest journal entry with a real user task, if any.
    pub selected: Option<TaskSummary>,
    /// Newer entries passed over on the way, with the reason, newest first.
    pub skipped: Vec<(TaskSummary, NotResumableReason)>,
}

impl CheckpointManager {
    /// Pick the newest journal entry `--continue` may resume: the most
    /// recent checkpoint that carries a real user task (see
    /// [`TaskCheckpoint::implicit_resume_blocker`]). Placeholder / step-0
    /// entries in front of it are reported in `skipped` so the caller can
    /// say what it passed over. Unreadable checkpoints are skipped with a
    /// warning (they remain visible to `selfware journal`).
    pub fn latest_continuable_task(&self) -> Result<ContinueSelection> {
        let mut selection = ContinueSelection::default();
        for summary in self.list_tasks()? {
            if is_placeholder_task_description(&summary.task_description) {
                selection
                    .skipped
                    .push((summary, NotResumableReason::PlaceholderDescription));
                continue;
            }
            match self.load(&summary.task_id) {
                Ok(checkpoint) => match checkpoint.implicit_resume_blocker() {
                    None => {
                        selection.selected = Some(checkpoint.to_summary());
                        break;
                    }
                    Some(reason) => selection.skipped.push((summary, reason)),
                },
                Err(e) => {
                    tracing::warn!(
                        "--continue: skipping unreadable checkpoint '{}': {}",
                        summary.task_id,
                        e
                    );
                }
            }
        }
        Ok(selection)
    }
}

/// Get home directory
fn dirs_home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// Full sha of the HEAD commit of the repository containing `path`
/// (discovered upward, like `git` itself). `None` outside a repository or on
/// an unborn HEAD. libgit2 -- no process spawn.
pub fn capture_head_sha(path: &std::path::Path) -> Option<String> {
    let repo = git2::Repository::discover(path).ok()?;
    let head = repo.head().ok()?;
    let commit = head.peel_to_commit().ok()?;
    Some(commit.id().to_string())
}

/// Capture current git state for checkpoint
pub fn capture_git_state(repo_path: &str) -> Option<GitCheckpointInfo> {
    let repo = git2::Repository::open(repo_path).ok()?;
    // A repository whose config relocates its work tree (`core.worktree`)
    // would list files outside the workspace.
    crate::safety::git_exec::ensure_work_tree_is_checkout(
        &repo,
        repo_path.as_ref(),
        crate::safety::git_exec::GitScope::Internal,
    )
    .ok()?;

    // Get current branch
    let head = repo.head().ok()?;
    let branch = head
        .shorthand()
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "HEAD".to_string());

    // Get current commit
    let commit = head.peel_to_commit().ok()?;
    let commit_hash = commit.id().to_string();

    // Check for dirty state
    let statuses = repo.statuses(None).ok()?;
    let mut staged_files = Vec::new();
    let mut modified_files = Vec::new();

    for entry in statuses.iter() {
        let status = entry.status();
        let path = entry.path().unwrap_or("").to_string();

        if status.is_index_new()
            || status.is_index_modified()
            || status.is_index_deleted()
            || status.is_index_renamed()
        {
            staged_files.push(path.clone());
        }

        if status.is_wt_new()
            || status.is_wt_modified()
            || status.is_wt_deleted()
            || status.is_wt_renamed()
        {
            modified_files.push(path);
        }
    }

    let dirty = !staged_files.is_empty() || !modified_files.is_empty();

    Some(GitCheckpointInfo {
        branch,
        commit_hash,
        dirty,
        staged_files,
        modified_files,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/session/checkpoint/checkpoint_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod slice10_ancestor_symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn ensure_private_checkpoint_dir_rejects_missing_leaf_under_symlinked_ancestor() {
        let tmp = tempfile::tempdir().unwrap();
        let confine = tmp.path().join("confine");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&confine).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let link = confine.join("link");
        symlink(&outside, &link).unwrap();

        let target = link.join("checkpoints");
        let err = ensure_private_checkpoint_dir(&target)
            .expect_err("missing leaf under symlinked ancestor must fail closed");
        assert!(
            err.to_string().contains("symlink") || format!("{err:#}").contains("symlink"),
            "expected symlink error, got: {err:#}"
        );
        assert!(
            !outside.join("checkpoints").exists(),
            "outside/checkpoints must NOT be created through a symlinked ancestor"
        );
    }
}

#[cfg(test)]
mod session_taint_checkpoint_tests {
    use super::*;
    use crate::safety::taint_airlock::TaintKind;

    #[test]
    fn task_checkpoint_persists_session_taint_and_defaults_legacy_payloads() {
        let mut cp = TaskCheckpoint::new("taint-task".to_string(), "test taint".to_string());
        assert!(!cp.session_taint.is_tainted());

        let base = cp.clone();
        cp.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://example.com)",
        );
        cp.set_step(1);

        // Taint transition forces a full checkpoint write (`compute_delta` -> `None`)
        // so taint provenance is never dropped across incremental delta saves.
        assert!(cp.compute_delta(&base).is_none());

        let encoded = serde_json::to_value(&cp).unwrap();
        let decoded: TaskCheckpoint = serde_json::from_value(encoded.clone()).unwrap();
        assert_eq!(decoded.session_taint, cp.session_taint);

        let mut legacy = encoded;
        legacy.as_object_mut().unwrap().remove("session_taint");
        let legacy_decoded: TaskCheckpoint = serde_json::from_value(legacy).unwrap();
        assert!(!legacy_decoded.session_taint.is_tainted());
    }

    #[test]
    fn checkpoint_manager_persists_both_taint_axes_and_provenance_across_full_and_delta_saves() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");

        // 1. Save clean initial checkpoint.
        let mut cp = TaskCheckpoint::new(
            "taint-disk-roundtrip".to_string(),
            "verify taint persistence".to_string(),
        );
        cp.set_messages(vec![Message::user("start task")]);
        manager.save(&cp).expect("initial save");

        // 2. Latch external untrusted taint + save incrementally (forces full base rewrite).
        cp.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/feed)",
        );
        cp.set_step(1);
        manager.save(&cp).expect("external taint save");

        // 3. Latch personal outside-workspace taint + save incrementally.
        cp.session_taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/private_notes.txt)",
        );
        cp.set_step(2);
        manager.save(&cp).expect("combined taint save");

        // 4. Advance step without changing taint so a `.delta.jsonl` append runs on top.
        cp.set_messages(vec![
            Message::user("start task"),
            Message::assistant("continuing after taint"),
        ]);
        cp.set_step(3);
        manager.save(&cp).expect("post-taint delta save");

        // 5. Inspect raw JSON envelope on disk and reload through a fresh CheckpointManager.
        let raw_disk = std::fs::read_to_string(dir.path().join("taint-disk-roundtrip.json"))
            .expect("checkpoint file on disk");
        let envelope: serde_json::Value = serde_json::from_str(&raw_disk).expect("envelope json");
        let disk_taint = &envelope["payload"]["session_taint"];
        assert_eq!(disk_taint["untrusted_external_ingested"], true);
        assert_eq!(disk_taint["personal_outside_workspace_ingested"], true);
        let disk_prov = disk_taint["provenance"]
            .as_array()
            .expect("provenance array");
        assert_eq!(disk_prov.len(), 2);
        assert!(disk_prov
            .iter()
            .any(|v| v.as_str() == Some("http_request(https://untrusted.example/feed)")));
        assert!(disk_prov
            .iter()
            .any(|v| v.as_str() == Some("file_read(/Users/alice/private_notes.txt)")));

        let fresh_manager = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        let loaded = fresh_manager
            .load("taint-disk-roundtrip")
            .expect("load checkpoint");
        assert_eq!(loaded.current_step, 3);
        assert!(loaded
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(loaded.session_taint.provenance, cp.session_taint.provenance);
    }

    #[test]
    fn transactional_save_final_rolls_back_on_delta_or_publish_failure_and_never_resurrects_old_delta_taint(
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "transactional-save-final";

        // 1. Persist a tainted base checkpoint + incremental delta `.delta.jsonl`.
        let mut tainted_cp =
            TaskCheckpoint::new(task_id.to_string(), "tainted task with deltas".to_string());
        tainted_cp.set_messages(vec![
            Message::user("fetch external page"),
            Message::assistant("padding ".repeat(64)),
        ]);
        tainted_cp.session_taint.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://evil.example/payload)",
        );
        manager.save(&tainted_cp).expect("initial tainted save");

        tainted_cp.set_step(2);
        tainted_cp.set_messages(vec![
            Message::user("fetch external page"),
            Message::assistant("padding ".repeat(64)),
            Message::assistant("step 2 delta"),
        ]);
        manager.save(&tainted_cp).expect("delta save");

        let primary_path = manager.checkpoint_path(task_id).unwrap();
        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();
        assert!(primary_path.exists(), "primary checkpoint must exist");
        assert!(delta_path.exists(), "delta log must exist");

        let orig_primary_bytes = std::fs::read(&primary_path).expect("read orig primary");
        let orig_delta_bytes = std::fs::read(&delta_path).expect("read orig delta");

        let mut clean_cp = tainted_cp.clone();
        clean_cp.declassify_session_taint_by_interactive_user();
        assert!(!clean_cp.session_taint.is_tainted());
        assert!(clean_cp.version > tainted_cp.version);

        // 2. Fault-inject Step 3 (delta rotation failure): primary and delta log MUST stay 100% untouched.
        let rot_err = manager
            .save_full_and_clear_deltas_transactional_with(
                &clean_cp,
                true,
                |_src, _dst| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "injected delta rotation failure",
                    ))
                },
                replace_atomically,
            )
            .expect_err("delta rotation failure must fail save_final");
        assert!(
            format!("{rot_err:#}").contains("injected delta rotation failure"),
            "unexpected error: {rot_err:#}"
        );
        assert_eq!(std::fs::read(&primary_path).unwrap(), orig_primary_bytes);
        assert_eq!(std::fs::read(&delta_path).unwrap(), orig_delta_bytes);
        assert!(!delta_bak_path.exists());

        // 3. Fault-inject Step 4 (primary publish failure AFTER Step 3 rotated `.delta.jsonl` -> `.delta.jsonl.bak`):
        //    MUST restore `.delta.jsonl.bak` -> `.delta.jsonl`, remove staged `.tmp`, and leave primary untouched!
        let pub_err = manager
            .save_full_and_clear_deltas_transactional_with(
                &clean_cp,
                true,
                rotate_regular_file_preserving_source,
                |_src, _dst| Err(std::io::Error::other("injected primary publish failure")),
            )
            .expect_err("primary publish failure must fail save_final and roll back delta log");
        assert!(
            format!("{pub_err:#}").contains("injected primary publish failure"),
            "unexpected error: {pub_err:#}"
        );
        assert_eq!(
            std::fs::read(&primary_path).unwrap(),
            orig_primary_bytes,
            "primary checkpoint must remain byte-for-byte unchanged on Step 4 failure"
        );
        assert_eq!(
            std::fs::read(&delta_path).unwrap(),
            orig_delta_bytes,
            "delta log must be atomically restored from .delta.jsonl.bak on Step 4 failure"
        );
        assert!(
            !delta_bak_path.exists(),
            ".delta.jsonl.bak must not remain after rollback"
        );
        for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            assert!(
                !fname.contains(".tmp."),
                "no staging temp file may remain after rollback: {fname}"
            );
        }

        // Reloading after rolled-back save_final MUST still observe tainted state at step 2.
        let still_tainted = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("load after rollback");
        assert!(still_tainted.session_taint.is_tainted());
        assert_eq!(still_tainted.current_step, 2);

        // 4. Non-regular `.delta.jsonl` (directory) MUST fail BEFORE mutating primary checkpoint!
        std::fs::remove_file(&delta_path).unwrap();
        std::fs::create_dir(&delta_path).unwrap();
        let non_reg_err = manager
            .save_final(&clean_cp)
            .expect_err("directory at .delta.jsonl must fail closed before mutating primary");
        assert!(
            format!("{non_reg_err:#}")
                .contains("refusing checkpoint delta log that is a symlink or non-regular file"),
            "unexpected error: {non_reg_err:#}"
        );
        assert_eq!(
            std::fs::read(&primary_path).unwrap(),
            orig_primary_bytes,
            "primary checkpoint must not be overwritten when .delta.jsonl is unremovable directory"
        );
        std::fs::remove_dir(&delta_path).unwrap();
        std::fs::write(&delta_path, &orig_delta_bytes).unwrap();

        // 5. Commit `clear -> save_final`: `.delta.jsonl` and `.delta.jsonl.bak` are gone,
        //    and `load()` returns the clean declassified checkpoint.
        manager
            .save_final(&clean_cp)
            .expect("transactional save_final succeeds");
        assert!(!delta_path.exists());
        assert!(!delta_bak_path.exists());

        // Even if a crash left a stale `.delta.jsonl.bak` OR an older `.delta.jsonl` behind,
        // `load()` ignores `.delta.jsonl.bak` and skips older/equal deltas so taint never resurrects!
        std::fs::write(&delta_bak_path, &orig_delta_bytes).unwrap();
        let loaded_with_stale_bak = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("load with stale .delta.jsonl.bak");
        assert!(!loaded_with_stale_bak.session_taint.is_tainted());
        assert!(loaded_with_stale_bak.session_taint.provenance.is_empty());
        assert!(
            !delta_bak_path.exists(),
            "stale .delta.jsonl.bak should be ignored and cleaned up"
        );

        std::fs::write(&delta_path, &orig_delta_bytes).unwrap();
        let loaded_with_old_delta = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("load with superseded old .delta.jsonl");
        assert!(
            !loaded_with_old_delta.session_taint.is_tainted(),
            "superseded delta older than/at full checkpoint generation/timestamp must never downgrade or resurrect state"
        );
        assert!(!delta_path.exists(), "obsolete delta log should be cleared");
    }

    #[test]
    fn pre_publication_crash_restores_and_replays_newer_backup_deltas_and_taint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "pre-pub-crash-restore";

        // 1. Write full checkpoint v1 (clean).
        let mut cp_v1 = TaskCheckpoint::new(task_id.to_string(), "pre-pub crash task".to_string());
        cp_v1.messages = vec![
            Message::user("start task"),
            Message::assistant("padding ".repeat(64)),
        ];
        assert_eq!(cp_v1.version, 1);
        manager
            .save_full_and_clear_deltas_transactional(&cp_v1, false)
            .expect("save full v1");

        // 2. Append delta v2 (progress: message + tool call + step 1).
        let mut cp_v2 = cp_v1.clone();
        cp_v2.messages.push(Message::assistant("step 1 progress"));
        cp_v2.tool_calls.push(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: "file_read".to_string(),
            arguments: r#"{"path":"src/lib.rs"}"#.to_string(),
            result: Some("ok".to_string()),
            success: true,
            duration_ms: Some(12),
        });
        cp_v2.set_step(1);
        assert_eq!(cp_v2.version, 2);
        let delta_v2 = cp_v2.compute_delta(&cp_v1).expect("delta v2");
        manager
            .append_delta(task_id, &delta_v2)
            .expect("append delta v2");

        // 3. Append delta v3 (progress + session_taint tainted with full provenance).
        let mut cp_v3 = cp_v2.clone();
        cp_v3
            .messages
            .push(Message::assistant("ingested external feed"));
        cp_v3.set_step(2);
        assert_eq!(cp_v3.version, 3);
        let delta_v3 = cp_v3
            .compute_delta(&cp_v2)
            .expect("delta v3 structural fields");
        let mut tainted_state = crate::safety::taint_airlock::SessionTaintState::default();
        tainted_state.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://untrusted.example/payload)",
        );
        tainted_state.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/secrets.txt)",
        );
        manager
            .append_delta_with_taint(task_id, &delta_v3, Some(&tainted_state))
            .expect("append delta v3 with taint");

        // 4. Simulate crash right after Step 3 (`rotate_delta` `.delta.jsonl` -> `.delta.jsonl.bak`)
        //    before Step 4 (`publish_primary`) could update primary `.json`!
        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();
        std::fs::rename(&delta_path, &delta_bak_path).expect("simulate Step 3 rotation");
        assert!(!delta_path.exists());
        assert!(delta_bak_path.exists());

        // 5. Real `CheckpointManager::load()` must restore `.delta.jsonl` and replay v2..v3!
        let fresh_manager = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        let loaded = fresh_manager
            .load(task_id)
            .expect("load after pre-pub crash");
        assert_eq!(loaded.version, 3);
        assert_eq!(loaded.current_step, 2);
        assert_eq!(loaded.messages.len(), 4);
        assert_eq!(loaded.tool_calls.len(), 1);
        assert_eq!(loaded.tool_calls[0].tool_name, "file_read");
        assert!(loaded
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(loaded.session_taint.provenance, tainted_state.provenance);
        assert!(
            delta_path.exists(),
            ".delta.jsonl must be atomically restored from .delta.jsonl.bak"
        );
        assert!(
            !delta_bak_path.exists(),
            ".delta.jsonl.bak must be consumed into .delta.jsonl"
        );

        // Subsequent reload must remain idempotent and at v3.
        let reloaded = fresh_manager.load(task_id).expect("second load");
        assert_eq!(reloaded.version, 3);
        assert_eq!(reloaded.messages.len(), 4);
        assert_eq!(reloaded.session_taint, tainted_state);
    }

    #[test]
    fn pre_publication_crash_with_subsequent_new_delta_replays_both_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "pre-pub-crash-both-logs";

        // Primary at v1.
        let mut cp_v1 = TaskCheckpoint::new(task_id.to_string(), "split delta logs".to_string());
        cp_v1.messages = vec![
            Message::user("initial prompt"),
            Message::assistant("padding ".repeat(64)),
        ];
        assert_eq!(cp_v1.version, 1);
        manager
            .save_full_and_clear_deltas_transactional(&cp_v1, false)
            .expect("save v1");

        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();

        // `.delta.jsonl.bak` holds v2 (with taint).
        let mut cp_v2 = cp_v1.clone();
        cp_v2.messages.push(Message::assistant("v2 tainted turn"));
        cp_v2.set_step(1);
        assert_eq!(cp_v2.version, 2);
        let delta_v2 = cp_v2.compute_delta(&cp_v1).expect("delta v2");
        let mut taint_v2 = crate::safety::taint_airlock::SessionTaintState::default();
        taint_v2.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://attacker.example/feed)",
        );
        manager
            .append_delta_with_taint(task_id, &delta_v2, Some(&taint_v2))
            .expect("write v2");
        std::fs::rename(&delta_path, &delta_bak_path).expect("move v2 to .delta.jsonl.bak");

        // `.delta.jsonl` subsequently receives v3 (progress on top of v2).
        let mut cp_v3 = cp_v2.clone();
        cp_v3.messages.push(Message::assistant("v3 progress turn"));
        cp_v3.tool_calls.push(ToolCallLog {
            timestamp: Utc::now(),
            tool_name: "cargo_check".to_string(),
            arguments: "{}".to_string(),
            result: Some("clean".to_string()),
            success: true,
            duration_ms: Some(45),
        });
        cp_v3.set_step(2);
        assert_eq!(cp_v3.version, 3);
        let delta_v3 = cp_v3.compute_delta(&cp_v2).expect("delta v3");
        manager
            .append_delta(task_id, &delta_v3)
            .expect("write v3 to .delta.jsonl");

        assert!(delta_bak_path.exists());
        assert!(delta_path.exists());

        // `load()` must replay v2 from `.delta.jsonl.bak` FIRST, then v3 from `.delta.jsonl`,
        // preserving v2's taint and reaching v3, and merge both durably before unlinking `.bak`!
        let fresh_manager = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        let loaded = fresh_manager
            .load(task_id)
            .expect("load across split backup + active delta");
        assert_eq!(loaded.version, 3);
        assert_eq!(loaded.current_step, 2);
        assert_eq!(loaded.messages.len(), 4);
        assert_eq!(loaded.tool_calls.len(), 1);
        assert!(loaded.session_taint.is_tainted());
        assert_eq!(loaded.session_taint.provenance, taint_v2.provenance);
        assert!(
            !delta_bak_path.exists(),
            ".delta.jsonl.bak should be unlinked after durable merge into .delta.jsonl"
        );
        assert!(delta_path.exists());

        // Reloading again from disk must still hydrate v1 + merged(v2, v3) -> v3 with taint intact!
        let loaded_again = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("second load after merge");
        assert_eq!(loaded_again.version, 3);
        assert_eq!(loaded_again.current_step, 2);
        assert_eq!(loaded_again.messages.len(), 4);
        assert_eq!(loaded_again.session_taint, taint_v2);
    }

    #[test]
    fn post_publication_crash_discards_proven_superseded_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "post-pub-crash-superseded";

        // Build v1 + deltas v2..v4.
        let mut cp = TaskCheckpoint::new(task_id.to_string(), "post-pub crash".to_string());
        cp.messages = vec![
            Message::user("hello"),
            Message::assistant("padding ".repeat(64)),
        ];
        assert_eq!(cp.version, 1);
        manager.save(&cp).expect("save v1");

        for step in 1..=3 {
            cp.messages.push(Message::assistant(format!("step {step}")));
            cp.version += 1;
            cp.current_step = step;
            cp.updated_at = Utc::now();
            manager.save(&cp).expect("append delta");
        }
        assert_eq!(cp.version, 4);

        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();
        let saved_bak_bytes = std::fs::read(&delta_path).expect("read v2..v4 delta log");

        // Publish primary at v4 and simulate crash right before Step 5 unlink of `.delta.jsonl.bak`.
        manager.save_final(&cp).expect("publish primary v4");
        std::fs::write(&delta_bak_path, &saved_bak_bytes).expect("leave .delta.jsonl.bak on disk");
        assert!(delta_bak_path.exists());
        assert!(!delta_path.exists());

        let expected_msg_count = cp.messages.len();
        let loaded = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("load v4 with superseded .delta.jsonl.bak");
        assert_eq!(loaded.version, 4);
        assert_eq!(
            loaded.messages.len(),
            expected_msg_count,
            "superseded backup deltas must NEVER be double-applied"
        );
        assert!(
            !delta_bak_path.exists(),
            "proven-superseded .delta.jsonl.bak must be deleted"
        );

        // Changed contract (P0 #2c audit sign-off): if `.delta.jsonl.bak` contains
        // corrupt/unparseable bytes such that supersession CANNOT be proven, `load()`
        // and `load_with_status()` must fail closed as `RecoveryRequired` (never resume
        // cleanly with unreadable/corrupt evidence) AND preserve `.delta.jsonl.bak` on disk.
        std::fs::write(&delta_bak_path, b"{{{corrupt unparseable delta line\n")
            .expect("write corrupt backup");
        let fresh_mgr = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
        match fresh_mgr.load_with_status(task_id).unwrap() {
            CheckpointLoad::RecoveryRequired { reason, .. } => {
                assert!(
                    reason.contains("corrupt or unparseable"),
                    "expected unparseable backup reason, got: {reason}"
                );
            }
            other => {
                panic!("expected RecoveryRequired for corrupt .delta.jsonl.bak, got {other:?}")
            }
        }
        assert!(
            fresh_mgr.load(task_id).is_err(),
            "load() must fail closed when .delta.jsonl.bak cannot be parsed to prove supersession"
        );
        assert!(
            delta_bak_path.exists(),
            "unprovable corrupt .delta.jsonl.bak must be preserved rather than silently unlinked"
        );
    }

    #[test]
    fn primary_publish_and_rollback_failure_surfaces_error_and_recovers_on_reload() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "publish-and-rollback-fail";

        // 1. Save base v1, then append deltas v2 and v3.
        let mut cp = TaskCheckpoint::new(task_id.to_string(), "rollback failure test".to_string());
        cp.messages = vec![
            Message::user("run task"),
            Message::assistant("padding ".repeat(64)),
        ];
        assert_eq!(cp.version, 1);
        manager.save(&cp).expect("save v1");

        cp.messages.push(Message::assistant("v2 message"));
        cp.version = 2;
        cp.current_step = 1;
        cp.updated_at = Utc::now();
        manager.save(&cp).expect("save delta v2");

        cp.messages.push(Message::assistant("v3 message"));
        cp.version = 3;
        cp.current_step = 2;
        cp.updated_at = Utc::now();
        manager.save(&cp).expect("save delta v3");

        let primary_path = manager.checkpoint_path(task_id).unwrap();
        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();
        assert!(primary_path.exists());
        assert!(delta_path.exists());

        // 2. Attempt full transactional publish of v4 where Step 4 (`publish_primary`) fails
        //    AND rollback `.delta.jsonl.bak` -> `.delta.jsonl` is blocked by a non-regular target
        //    at `delta_path`.
        let mut cp_v4 = cp.clone();
        cp_v4.set_status(TaskStatus::Completed);
        assert_eq!(cp_v4.version, 4);

        let delta_path_for_hook = delta_path.clone();
        let err = manager
            .save_full_and_clear_deltas_transactional_with(
                &cp_v4,
                true,
                rotate_regular_file_preserving_source,
                move |_src, _dst| {
                    // Block rollback target after Step 3 rotated `.delta.jsonl` -> `.delta.jsonl.bak`.
                    std::fs::create_dir(&delta_path_for_hook)
                        .expect("create blocker dir at delta_path");
                    Err(std::io::Error::other("injected primary publish failure"))
                },
            )
            .expect_err("must fail when primary publish and rollback both fail");

        let err_msg = format!("{err:#}");
        assert!(
            err_msg.contains("injected primary publish failure"),
            "must report primary publish failure: {err_msg}"
        );
        assert!(
            err_msg.contains("failed to roll back rotated delta backup"),
            "must surface rollback failure rather than swallowing it: {err_msg}"
        );
        assert!(
            delta_bak_path.exists(),
            ".delta.jsonl.bak must remain untouched on disk after rollback failure"
        );

        // 3. Clear the rollback blockage and verify reload recovers v2..v3 from `.delta.jsonl.bak`
        //    with zero data loss!
        std::fs::remove_dir(&delta_path).expect("clear blocker dir");
        let recovered = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task_id)
            .expect("reload after clearing blockage");
        assert_eq!(recovered.version, 3);
        assert_eq!(recovered.current_step, 2);
        assert_eq!(recovered.messages.len(), 4);
        assert!(
            delta_path.exists(),
            ".delta.jsonl must be restored once blockage clears"
        );
        assert!(
            !delta_bak_path.exists(),
            ".delta.jsonl.bak must be cleaned up after successful restore"
        );
    }

    #[test]
    fn audit01_checkpoint_crash_recovery_and_sibling_hardening_regressions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");

        // 1 & 2. Unprovable `.delta.jsonl.bak` (forensic corrupt line) + active `.delta.jsonl`:
        //        - non-None `delta_bak` disables `remember_persisted` / `try_cached_delta_save` bypass;
        //        - version inversion (`checkpoint.version < delta.target_version`) fails closed;
        //        - valid `save_final` merges `.delta.jsonl.bak` + `.delta.jsonl` without losing
        //          the forensic line (and rolls back byte-for-byte on Step 4 failure!).
        let task1 = "audit01-unprovable-bak";
        let mut cp1 = TaskCheckpoint::new(task1.to_string(), "unprovable bak test".to_string());
        cp1.messages = vec![
            Message::user("start"),
            Message::assistant("padding ".repeat(64)),
        ];
        manager.save(&cp1).expect("save v1");

        let delta1_path = manager.checkpoint_delta_path(task1).unwrap();
        let delta1_bak_path = manager.checkpoint_delta_backup_path(task1).unwrap();
        let forensic_line = "{{{forensic_unparseable_delta_record_do_not_destroy\n";
        std::fs::write(&delta1_bak_path, forensic_line).unwrap();

        // `remember_persisted` and `try_cached_delta_save` must NOT cache/hit while `.delta.jsonl.bak` exists,
        // and `load()` / `load_with_status()` fail closed (`RecoveryRequired`) while corrupt `.delta.jsonl.bak` lingers.
        manager.remember_persisted(&cp1);
        assert!(
            manager.last_persisted.lock().unwrap().is_none(),
            "remember_persisted must not cache when delta_bak exists on disk"
        );
        assert!(
            matches!(
                manager.load_with_status(task1).unwrap(),
                CheckpointLoad::RecoveryRequired { .. }
            ),
            "corrupt .delta.jsonl.bak must fail closed as RecoveryRequired"
        );

        let base_cp1 = cp1.clone();
        cp1.set_step(1); // v2
        let delta1_v2 = cp1.compute_delta(&base_cp1).expect("delta v1->v2");
        manager
            .append_delta(task1, &delta1_v2)
            .expect("append delta v2");
        assert!(delta1_path.exists());
        assert!(
            manager.last_persisted.lock().unwrap().is_none(),
            "cached bypass must remain empty while delta_bak lingers"
        );

        // Version inversion guard: publishing regressed v1 below committed v2 delta MUST fail closed!
        let mut regressed = cp1.clone();
        regressed.version = 1;
        let inv_err = manager
            .save_final(&regressed)
            .expect_err("version inversion below committed delta must fail closed");
        assert!(
            format!("{inv_err:#}").contains("regressed version"),
            "unexpected error: {inv_err:#}"
        );

        // Step 4 failure when merging unprovable `.delta.jsonl.bak` + `.delta.jsonl` must restore both!
        let orig_delta1 = std::fs::read_to_string(&delta1_path).unwrap();
        let mut cp1_v3 = cp1.clone();
        cp1_v3.set_step(2); // v3
        assert!(manager
            .save_full_and_clear_deltas_transactional_with(
                &cp1_v3,
                true,
                rotate_regular_file_preserving_source,
                |_s, _d| Err(std::io::Error::other("injected step 4 failure")),
            )
            .is_err());
        assert_eq!(
            std::fs::read_to_string(&delta1_bak_path).unwrap(),
            forensic_line
        );
        assert_eq!(std::fs::read_to_string(&delta1_path).unwrap(), orig_delta1);

        // Clean `save_final(&cp1_v3)` clears `.delta.jsonl` and preserves forensic line in `.delta.jsonl.bak`!
        manager.save_final(&cp1_v3).expect("save_final v3");
        assert!(!delta1_path.exists());
        assert!(delta1_bak_path.exists());
        let merged_bak = std::fs::read_to_string(&delta1_bak_path).unwrap();
        assert!(
            merged_bak.contains("forensic_unparseable_delta_record_do_not_destroy"),
            "forensic backup line must never be overwritten or unlinked: {merged_bak}"
        );

        // 3 & 4. Contiguous `merge_recovered_backup_into_delta_log` chain + monotonic `session_taint.merge`
        //        (Changed contract, P0 #2b: active records above `base.version` must form a strict contiguous
        //        chain `2 -> 3 -> 4`, while superseded `(1 -> 2)` <= `base.version` (`2`) is skipped):
        let task3 = "audit01-contiguous-merge";
        let mut cp3_v1 = TaskCheckpoint::new(task3.to_string(), "contiguous merge".to_string());
        cp3_v1.messages = vec![
            Message::user("hello"),
            Message::assistant("padding ".repeat(64)),
        ];
        let mut base = cp3_v1.clone();
        base.set_step(1); // v2
        let stale_delta_1_2 = base.compute_delta(&cp3_v1).unwrap();
        manager.save_final(&base).expect("save base v2");

        let delta3_path = manager.checkpoint_delta_path(task3).unwrap();
        let delta3_bak_path = manager.checkpoint_delta_backup_path(task3).unwrap();

        // `.delta.jsonl.bak` holds superseded `(1 -> 2)` PLUS active `(2 -> 3)` with external taint,
        // and `.delta.jsonl` holds active `(3 -> 4)` with personal taint.
        manager.append_delta(task3, &stale_delta_1_2).unwrap();
        let mut fresh_v3 = base.clone();
        fresh_v3.set_step(2); // (base=2 -> target=3)
        let delta_2_3 = fresh_v3.compute_delta(&base).unwrap();
        let mut taint_ext = crate::safety::taint_airlock::SessionTaintState::default();
        taint_ext.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://ext.example/a)",
        );
        manager
            .append_delta_with_taint(task3, &delta_2_3, Some(&taint_ext))
            .unwrap();
        std::fs::rename(&delta3_path, &delta3_bak_path).unwrap();

        let mut fresh_v4 = fresh_v3.clone();
        fresh_v4.set_step(3); // (base=3 -> target=4)
        let delta_3_4 = fresh_v4.compute_delta(&fresh_v3).unwrap();
        let mut taint_pers = crate::safety::taint_airlock::SessionTaintState::default();
        taint_pers.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/id_rsa)",
        );
        manager
            .append_delta_with_taint(task3, &delta_3_4, Some(&taint_pers))
            .unwrap();

        // First load merges `.delta.jsonl.bak` and `.delta.jsonl`; second load MUST succeed cleanly
        // and preserve BOTH taint axes + provenance monotonically!
        let loaded_once = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task3)
            .expect("first load");
        assert_eq!(loaded_once.version, 4);
        assert!(loaded_once
            .session_taint
            .has_combined_external_and_personal_taint());
        assert_eq!(loaded_once.session_taint.provenance.len(), 2);

        let loaded_twice = CheckpointManager::new(dir.path().to_path_buf())
            .unwrap()
            .load(task3)
            .expect("second load after merge must not fail on conflicting base_version=1");
        assert_eq!(loaded_twice.version, 4);
        assert!(loaded_twice
            .session_taint
            .has_combined_external_and_personal_taint());

        // 5. `recover_from_corruption` must NOT overwrite healthy `.json.bak` with corrupt primary bytes!
        let task5 = "audit01-preserve-healthy-bak";
        let mut cp5 = TaskCheckpoint::new(task5.to_string(), "healthy backup".to_string());
        cp5.set_step(1);
        manager.save_final(&cp5).unwrap();
        cp5.set_step(2);
        manager.save_final(&cp5).unwrap(); // `.json.bak` now holds valid step-1 checkpoint

        let primary5 = manager.checkpoint_path(task5).unwrap();
        let bak5 = primary5.with_extension("json.bak");
        assert!(manager.try_load_from_path(&bak5).is_ok());
        std::fs::write(&primary5, b"{{{CORRUPT PRIMARY BYTES").unwrap();

        let recovered5 = manager.load(task5).expect("recover from .json.bak");
        assert_eq!(recovered5.current_step, 1);
        assert!(
            manager.try_load_from_path(&bak5).is_ok(),
            "recover_from_corruption re-save must NEVER overwrite healthy .json.bak with corrupt primary bytes"
        );

        // 6. `list_tasks` with slash-containing `task_id` (`"ns/subtask"`) + delta log, and
        //    `latest_autoresumable_task` re-checking `InProgress` status!
        let slash_id = "ns/subtask";
        let mut cp_slash = TaskCheckpoint::new(slash_id.to_string(), "slash task".to_string());
        cp_slash.project_root = Some("/tmp/ws-audit01".to_string());
        cp_slash.messages = vec![
            Message::user("run slash task"),
            Message::assistant("padding ".repeat(64)),
        ];
        manager.save(&cp_slash).unwrap();
        cp_slash.set_step(7);
        manager.save(&cp_slash).unwrap();
        assert!(
            manager.checkpoint_delta_path(slash_id).unwrap().exists(),
            "slash task should have an incremental delta log"
        );

        let listed = manager.list_tasks().unwrap();
        let slash_summary = listed
            .iter()
            .find(|s| s.task_id == slash_id)
            .expect("list_tasks must not drop slash task_id with delta log");
        assert_eq!(slash_summary.current_step, 7);

        let autoresume = manager
            .latest_autoresumable_task("/tmp/ws-audit01")
            .unwrap()
            .expect("autoresumable slash task");
        assert_eq!(autoresume.task_id, slash_id);
        assert_eq!(autoresume.status, TaskStatus::InProgress);

        // 7. `exists` & `delete` handle `.chk.zst`, `.json.bak`, `.delta.jsonl`, `.delta.jsonl.bak`,
        //    clear `last_persisted`, and tolerate corrupt/torn primary & delta files while still
        //    refusing unsanitized `task_id` collisions!
        assert!(
            manager.delete("ns_subtask").is_err(),
            "colliding sanitized ID must still be refused on healthy slash task"
        );
        let zst_only_id = "audit01-zst-only";
        let zst_primary = manager.checkpoint_path(zst_only_id).unwrap();
        let zst_file = zst_primary.with_extension("chk.zst");
        std::fs::write(&zst_file, b"corrupt zst bytes").unwrap();
        assert!(
            manager.exists(zst_only_id),
            "exists() must detect .chk.zst artifact"
        );
        manager
            .delete(zst_only_id)
            .expect("delete() must remove corrupt .chk.zst artifact");
        assert!(!manager.exists(zst_only_id));

        // Corrupt primary + torn delta on `task1` (+ forensic `.delta.jsonl.bak`): `delete` cleans all!
        let primary1 = manager.checkpoint_path(task1).unwrap();
        std::fs::write(&primary1, b"{{{torn primary").unwrap();
        std::fs::write(&delta1_path, b"{{{torn delta").unwrap();
        assert!(manager.exists(task1));
        manager
            .delete(task1)
            .expect("delete() must tolerate torn/corrupt primary and delta files");
        assert!(!manager.exists(task1));
        assert!(!primary1.exists());
        assert!(!delta1_path.exists());
        assert!(!delta1_bak_path.exists());
    }

    #[test]
    fn p0_2_conflicting_same_version_live_vs_backup_delta_records_rejected_as_recovery_required() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "p0-2-conflicting-same-version";

        let mut cp_v1 = TaskCheckpoint::new(task_id.to_string(), "conflict test".to_string());
        cp_v1.messages = vec![
            Message::user("initial prompt"),
            Message::assistant("padding ".repeat(64)),
        ];
        manager.save_final(&cp_v1).expect("save v1");

        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();

        // Branch A (`1 -> 2` untainted, step 1) in `.delta.jsonl.bak`.
        let mut branch_a = cp_v1.clone();
        branch_a
            .messages
            .push(Message::assistant("branch A message"));
        branch_a.set_step(1);
        assert_eq!(branch_a.version, 2);
        let delta_a = branch_a.compute_delta(&cp_v1).expect("delta A");
        manager
            .append_delta(task_id, &delta_a)
            .expect("write delta A");
        std::fs::rename(&delta_path, &delta_bak_path).expect("move branch A to .bak");

        // Branch B (`1 -> 2` tainted, step 9) in live `.delta.jsonl`.
        let mut branch_b = cp_v1.clone();
        branch_b.messages = branch_a.messages.clone();
        branch_b.current_step = 9;
        branch_b.version = 2;
        branch_b.updated_at = branch_a.updated_at;
        let delta_b = branch_b.compute_delta(&cp_v1).expect("delta B");
        let mut taint_b = crate::safety::taint_airlock::SessionTaintState::default();
        taint_b.mark(
            TaintKind::UntrustedExternalIngested,
            "http_request(https://evil.example/live)",
        );
        manager
            .append_delta_with_taint(task_id, &delta_b, Some(&taint_b))
            .expect("write delta B");

        let fresh = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        match fresh.load_with_status(task_id).expect("load_with_status") {
            CheckpointLoad::RecoveryRequired {
                task_id: id,
                reason,
            } => {
                assert_eq!(id, task_id);
                assert!(
                    reason.contains("conflicting checkpoint delta records for target_version 2"),
                    "expected conflict diagnostic, got: {reason}"
                );
            }
            other => panic!("expected RecoveryRequired on conflicting v2 deltas, got {other:?}"),
        }
        let err = fresh
            .load(task_id)
            .expect_err("load() must fail closed on conflicting live vs backup delta");
        assert!(err.to_string().contains("unrecoverable"), "{err}");
        assert!(
            delta_bak_path.exists(),
            "evidence in .bak must remain untouched"
        );
        assert!(
            delta_path.exists(),
            "evidence in live delta must remain untouched"
        );
    }

    #[test]
    fn p0_2_byte_identical_duplicate_same_version_delta_accepted_idempotently() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "p0-2-identical-dedup";

        let mut cp_v1 = TaskCheckpoint::new(task_id.to_string(), "idempotent dedup".to_string());
        cp_v1.messages = vec![
            Message::user("initial prompt"),
            Message::assistant("padding ".repeat(64)),
        ];
        manager.save_final(&cp_v1).expect("save v1");

        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        let delta_bak_path = manager.checkpoint_delta_backup_path(task_id).unwrap();

        let mut cp_v2 = cp_v1.clone();
        cp_v2.messages.push(Message::assistant("v2 exactly once"));
        cp_v2.current_step = 1;
        cp_v2.version = 2;
        cp_v2.updated_at = Utc::now();
        let delta_v2 = cp_v2.compute_delta(&cp_v1).expect("delta v2");
        let mut taint = crate::safety::taint_airlock::SessionTaintState::default();
        taint.mark(
            TaintKind::PersonalOutsideWorkspaceIngested,
            "file_read(/Users/alice/.ssh/config)",
        );
        manager
            .append_delta_with_taint(task_id, &delta_v2, Some(&taint))
            .expect("write v2");

        let raw_v2_line = std::fs::read_to_string(&delta_path).expect("read v2 line");
        // Write exact duplicate in `.delta.jsonl.bak` AND twice in `.delta.jsonl`, followed by v3.
        std::fs::write(&delta_bak_path, &raw_v2_line).expect("seed identical v2 in .bak");

        let mut cp_v3 = cp_v2.clone();
        cp_v3.messages.push(Message::assistant("v3 step"));
        cp_v3.current_step = 2;
        cp_v3.version = 3;
        cp_v3.updated_at = Utc::now();
        let delta_v3 = cp_v3.compute_delta(&cp_v2).expect("delta v3");
        std::fs::write(&delta_path, format!("{raw_v2_line}{raw_v2_line}")).expect("dup v2 in live");
        manager.append_delta(task_id, &delta_v3).expect("append v3");

        let fresh = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        let loaded = fresh
            .load(task_id)
            .expect("byte-identical duplicate same-version record must replay idempotently");
        assert_eq!(loaded.version, 3);
        assert_eq!(loaded.current_step, 2);
        assert_eq!(
            loaded.messages.len(),
            4,
            "duplicate v2 record must NOT double-append messages"
        );
        assert_eq!(loaded.session_taint, taint);
    }

    #[test]
    fn p0_2_missing_intermediate_generation_gap_rejected_in_load_and_backup_recovery() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");
        let task_id = "p0-2-generation-gap";

        let mut cp_v1 = TaskCheckpoint::new(task_id.to_string(), "gap test".to_string());
        cp_v1.messages = vec![
            Message::user("start"),
            Message::assistant("padding ".repeat(64)),
        ];
        manager.save_final(&cp_v1).expect("save v1");

        // Build v1->v2, v2->v3, v3->v4, but only persist v1->v2 and v3->v4 (missing v2->v3!).
        let mut cp_v2 = cp_v1.clone();
        cp_v2.current_step = 1;
        cp_v2.version = 2;
        cp_v2.updated_at = Utc::now();
        let delta_1_2 = cp_v2.compute_delta(&cp_v1).expect("1->2");

        let mut cp_v3 = cp_v2.clone();
        cp_v3.current_step = 2;
        cp_v3.version = 3;
        cp_v3.updated_at = Utc::now();

        let mut cp_v4 = cp_v3.clone();
        cp_v4.current_step = 3;
        cp_v4.version = 4;
        cp_v4.updated_at = Utc::now();
        let delta_3_4 = cp_v4.compute_delta(&cp_v3).expect("3->4");

        manager.append_delta(task_id, &delta_1_2).unwrap();
        manager.append_delta(task_id, &delta_3_4).unwrap();

        let fresh = CheckpointManager::new(dir.path().to_path_buf()).expect("fresh mgr");
        match fresh.load_with_status(task_id).expect("load_with_status") {
            CheckpointLoad::RecoveryRequired { reason, .. } => {
                assert!(
                    reason.contains("missing intermediate checkpoint delta generation gap"),
                    "expected generation gap error, got: {reason}"
                );
            }
            other => panic!("expected RecoveryRequired on missing v2->v3 gap, got {other:?}"),
        }
        assert!(fresh.load(task_id).is_err());

        // Also test backup recovery (`.json` corrupt, `.json.bak` at v1, `.delta.jsonl` only has `3->4`):
        // `recover_from_corruption` must return `Ok(None)` (`RecoveryRequired`), NEVER partial `Ok(Some(v1))`!
        let primary_path = manager.checkpoint_path(task_id).unwrap();
        let backup_path = primary_path.with_extension("json.bak");
        let delta_path = manager.checkpoint_delta_path(task_id).unwrap();
        std::fs::copy(&primary_path, &backup_path).unwrap();
        std::fs::write(&primary_path, b"{{{CORRUPT PRIMARY").unwrap();
        std::fs::remove_file(&delta_path).unwrap();
        manager.append_delta(task_id, &delta_3_4).unwrap();

        assert!(
            fresh
                .recover_from_corruption(task_id)
                .expect("recover_from_corruption result")
                .is_none(),
            "recover_from_corruption must never return partial .json.bak when delta replay has a gap"
        );
        assert!(matches!(
            fresh.load_with_status(task_id).unwrap(),
            CheckpointLoad::RecoveryRequired { .. }
        ));
        assert!(fresh.load(task_id).is_err());
    }

    #[test]
    fn p0_2_corrupt_trailing_or_middle_delta_line_rejected_without_partial_checkpoint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manager = CheckpointManager::new(dir.path().to_path_buf()).expect("manager");

        for (case_name, corrupt_middle) in [
            ("p0-2-corrupt-trailing", false),
            ("p0-2-corrupt-middle", true),
        ] {
            let mut cp_v1 = TaskCheckpoint::new(case_name.to_string(), "corrupt line".to_string());
            cp_v1.messages = vec![
                Message::user("hello"),
                Message::assistant("padding ".repeat(64)),
            ];
            manager.save_final(&cp_v1).expect("save v1");

            let mut cp_v2 = cp_v1.clone();
            cp_v2.current_step = 1;
            cp_v2.version = 2;
            cp_v2.updated_at = Utc::now();
            let d2 = cp_v2.compute_delta(&cp_v1).unwrap();
            manager.append_delta(case_name, &d2).unwrap();

            let mut cp_v3 = cp_v2.clone();
            cp_v3.current_step = 2;
            cp_v3.version = 3;
            cp_v3.updated_at = Utc::now();
            let d3 = cp_v3.compute_delta(&cp_v2).unwrap();
            manager.append_delta(case_name, &d3).unwrap();

            let delta_path = manager.checkpoint_delta_path(case_name).unwrap();
            let raw = std::fs::read_to_string(&delta_path).unwrap();
            let lines: Vec<&str> = raw.lines().collect();
            assert_eq!(lines.len(), 2);

            let mutated = if corrupt_middle {
                format!("{}\n{{{{corrupt-middle-line\n{}\n", lines[0], lines[1])
            } else {
                // Corrupt trailing line WITHOUT trailing newline (torn/truncated record).
                let second = lines[1];
                format!("{}\n{}", lines[0], &second[..second.len() / 2])
            };
            std::fs::write(&delta_path, &mutated).unwrap();

            let fresh = CheckpointManager::new(dir.path().to_path_buf()).unwrap();
            match fresh.load_with_status(case_name).unwrap() {
                CheckpointLoad::RecoveryRequired { reason, .. } => {
                    assert!(
                        reason.contains("corrupt or truncated line"),
                        "unexpected reason for {case_name}: {reason}"
                    );
                }
                other => panic!("expected RecoveryRequired for {case_name}, got {other:?}"),
            }
            assert!(
                fresh.load(case_name).is_err(),
                "load() must not return partial checkpoint for {case_name}"
            );
            assert_eq!(
                std::fs::read_to_string(&delta_path).unwrap(),
                mutated,
                "corrupt delta file must be preserved untouched on disk for {case_name}"
            );
        }
    }
}
