//! Dream System - Background Memory Consolidation
//!
//! The Dream System consolidates and cleans up episodic memory between sessions,
//! preventing memory bloat and contradictions. It runs as a background process
//! (autoDream) that merges similar memories, resolves conflicts, and prunes stale data.
//!
//! # Three-Gate System
//!
//! Dreams only run when ALL three gates pass:
//! 1. Minimum 24 hours since last dream
//! 2. Minimum 5 sessions since last dream
//! 3. Consolidation lock available (prevents concurrent dreams)
//!
//! # Four-Phase Process
//!
//! 1. **Orient**: Load recent sessions, identify memory files to process
//! 2. **Gather**: Collect all memories from last 5 sessions
//! 3. **Consolidate**: Merge similar memories, resolve conflicts, delete contradictions
//! 4. **Prune & Index**: Cap MEMORY.md size, remove stale memories, re-index

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, info, warn};

/// Default maximum lines for MEMORY.md
const MAX_MEMORY_LINES: usize = 200;
/// Default maximum size for MEMORY.md in bytes (~25KB)
const MAX_MEMORY_SIZE: usize = 25 * 1024;
/// Default stale memory threshold in days
const STALE_MEMORY_DAYS: u64 = 90;
/// Default minimum hours between dreams
const MIN_HOURS_BETWEEN_DREAMS: u64 = 24;
/// Default minimum sessions between dreams
const MIN_SESSIONS_BETWEEN_DREAMS: usize = 5;
/// Maximum lifetime (in seconds) a dream consolidation lock from another process
/// is treated as active before reclamation (prevents permanent wedging on PID reuse).
pub(crate) const MAX_DREAM_LOCK_AGE_SECS: u64 = 3600;

/// Dream trigger configuration (three-gate system)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamTrigger {
    /// Minimum hours since last dream (default: 24)
    pub min_hours_since_last: u64,
    /// Minimum sessions since last dream (default: 5)
    pub min_sessions_since_last: usize,
}

impl Default for DreamTrigger {
    fn default() -> Self {
        Self {
            min_hours_since_last: MIN_HOURS_BETWEEN_DREAMS,
            min_sessions_since_last: MIN_SESSIONS_BETWEEN_DREAMS,
        }
    }
}

impl DreamTrigger {
    /// Create a new dream trigger with default settings
    pub fn new() -> Self {
        Self::default()
    }

    /// Set minimum hours since last dream
    pub fn with_min_hours(mut self, hours: u64) -> Self {
        self.min_hours_since_last = hours;
        self
    }

    /// Set minimum sessions since last dream
    pub fn with_min_sessions(mut self, sessions: usize) -> Self {
        self.min_sessions_since_last = sessions;
        self
    }
}

/// Persisted dream state
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DreamState {
    /// Unix timestamp of last dream
    #[serde(default)]
    pub last_dream_timestamp: u64,
    /// Number of sessions since last dream
    #[serde(default)]
    pub sessions_since_last_dream: usize,
    /// Whether consolidation is currently running (lock)
    #[serde(skip)]
    pub consolidation_lock: bool,
    /// Whether this `DreamState` instance acquired the lock file and should delete it on drop
    #[serde(skip)]
    owns_lock: bool,
    /// Unique generation token of the lock file acquired by this `DreamState`
    #[serde(skip)]
    lock_generation: Option<String>,
    /// Total number of dreams run
    #[serde(default)]
    pub dream_count: usize,
    /// Lock file path for cross-process coordination
    #[serde(skip)]
    lock_file_path: Option<PathBuf>,
}

impl DreamState {
    /// Create a new dream state
    pub fn new() -> Self {
        Self::default()
    }

    /// Get the path to the dream state file
    pub(crate) fn state_file_path(base_dir: &Path) -> PathBuf {
        base_dir.join("dream_state.json")
    }

    /// Load dream state from disk without deleting an active lock file
    pub fn load(base_dir: &Path) -> Result<Self> {
        let path = Self::state_file_path(base_dir);
        let lock_path = base_dir.join("dream.lock");
        let lock_active = is_dream_lock_active(&lock_path);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    consolidation_lock: lock_active,
                    owns_lock: false,
                    lock_generation: None,
                    lock_file_path: Some(lock_path),
                    ..Self::default()
                });
            }
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }

        let content =
            crate::session::checkpoint::read_regular_checkpoint_file(&path, "dream state")?;
        let mut state: DreamState = serde_json::from_str(&content)?;
        state.consolidation_lock = lock_active;
        state.owns_lock = false;
        state.lock_generation = None;
        state.lock_file_path = Some(lock_path);

        Ok(state)
    }

    /// Save dream state to disk
    pub fn save(&self, base_dir: &Path) -> Result<()> {
        let path = Self::state_file_path(base_dir);
        crate::session::checkpoint::ensure_private_checkpoint_dir(base_dir)?;

        let json = serde_json::to_string_pretty(self)?;
        crate::session::checkpoint::write_bytes_atomically(&path, json.as_bytes(), 0o600)?;

        Ok(())
    }

    /// Acquire the consolidation lock (gate 3)
    ///
    /// Returns true if the lock was acquired, false if another dream is running
    pub fn acquire_consolidation_lock(&mut self) -> bool {
        if self.consolidation_lock {
            if let Some(ref lock_path) = self.lock_file_path {
                if is_dream_lock_active(lock_path) {
                    return false;
                }
                self.consolidation_lock = false;
                self.owns_lock = false;
                self.lock_generation = None;
            } else {
                return false;
            }
        }

        // Create or reclaim the lock file atomically under the reclaim flock.
        if let Some(ref lock_path) = self.lock_file_path {
            match acquire_dream_lock_at(lock_path) {
                Some(generation) => {
                    self.lock_generation = Some(generation);
                }
                None => return false,
            }
        }

        self.consolidation_lock = true;
        self.owns_lock = true;
        true
    }

    /// Transfer ownership of the consolidation lock to a background task so
    /// dropping this `DreamState` does not delete `dream.lock` prematurely.
    pub fn detach_consolidation_lock(&mut self) {
        self.owns_lock = false;
    }

    /// Transfer ownership of the acquired consolidation lock into a RAII guard
    /// that releases the lock once (generation-checked) when dropped.
    pub(crate) fn take_consolidation_lock_guard(&mut self) -> Option<DreamLockGuard> {
        self.owns_lock = false;
        let lock_path = self.lock_file_path.clone()?;
        let generation = self.lock_generation.take()?;
        Some(DreamLockGuard::new(lock_path, generation))
    }

    /// Release the consolidation lock if this `DreamState` owns it.
    pub fn release_consolidation_lock(&mut self) {
        self.consolidation_lock = false;
        self.owns_lock = false;

        // Only remove the lock file if this instance holds its generation token
        // and the on-disk file still matches that generation.
        if let (Some(lock_path), Some(generation)) =
            (self.lock_file_path.as_ref(), self.lock_generation.take())
        {
            release_dream_lock_with_generation(lock_path, &generation);
        }
    }

    /// Record that a session has ended
    pub fn record_session_end(&mut self) {
        self.sessions_since_last_dream += 1;
    }

    /// Check if the state indicates a dream should run (without checking lock)
    pub fn should_run_dream_check_gates(&self, trigger: &DreamTrigger) -> bool {
        // Gate 1: Check minimum hours since last dream.
        // If loaded from disk (`lock_file_path.is_some()`) and never run before
        // (`last_dream_timestamp == 0`), allow the first autoDream once enough
        // sessions have accumulated. For in-memory `DreamState::new()` (where
        // `lock_file_path.is_none()`), require `last_dream_timestamp > 0`.
        if self.last_dream_timestamp == 0 {
            if self.lock_file_path.is_none() {
                debug!("Dream gate 1 failed: no previous dream recorded");
                return false;
            }
        } else {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let hours_since_last = now.saturating_sub(self.last_dream_timestamp) / 3600;

            if hours_since_last < trigger.min_hours_since_last {
                debug!(
                    "Dream gate 1 failed: only {} hours since last dream (need {})",
                    hours_since_last, trigger.min_hours_since_last
                );
                return false;
            }
        }

        // Gate 2: Check minimum sessions since last dream
        if self.sessions_since_last_dream < trigger.min_sessions_since_last {
            debug!(
                "Dream gate 2 failed: only {} sessions since last dream (need {})",
                self.sessions_since_last_dream, trigger.min_sessions_since_last
            );
            return false;
        }

        true
    }

    /// Get hours until next dream based on trigger
    pub fn hours_until_next(&self, trigger: &DreamTrigger) -> u64 {
        if self.last_dream_timestamp == 0 {
            return 0;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let hours_since_last = now.saturating_sub(self.last_dream_timestamp) / 3600;

        trigger
            .min_hours_since_last
            .saturating_sub(hours_since_last)
    }

    /// Get sessions until next dream based on trigger
    pub fn sessions_until_next(&self, trigger: &DreamTrigger) -> usize {
        trigger
            .min_sessions_since_last
            .saturating_sub(self.sessions_since_last_dream)
    }
}

impl Drop for DreamState {
    fn drop(&mut self) {
        // Clean up lock on drop only if this instance still owns it
        if self.consolidation_lock && self.owns_lock {
            self.release_consolidation_lock();
        }
    }
}

/// RAII guard for an acquired `dream.lock` generation.
///
/// Releases the lock ONCE on drop, and ONLY when the on-disk lock file still
/// matches this guard's generation token.
#[derive(Debug)]
pub(crate) struct DreamLockGuard {
    lock_path: PathBuf,
    generation: String,
}

impl DreamLockGuard {
    pub(crate) fn new(lock_path: PathBuf, generation: String) -> Self {
        Self {
            lock_path,
            generation,
        }
    }

    #[cfg(test)]
    pub(crate) fn generation(&self) -> &str {
        &self.generation
    }
}

impl Drop for DreamLockGuard {
    fn drop(&mut self) {
        release_dream_lock_with_generation(&self.lock_path, &self.generation);
    }
}

fn dream_lock_op_mutex() -> &'static std::sync::Mutex<()> {
    static DREAM_LOCK_OP_MUTEX: std::sync::OnceLock<std::sync::Mutex<()>> =
        std::sync::OnceLock::new();
    DREAM_LOCK_OP_MUTEX.get_or_init(|| std::sync::Mutex::new(()))
}

fn active_dream_locks() -> &'static std::sync::Mutex<HashMap<PathBuf, String>> {
    static ACTIVE_DREAM_LOCKS: std::sync::OnceLock<std::sync::Mutex<HashMap<PathBuf, String>>> =
        std::sync::OnceLock::new();
    ACTIVE_DREAM_LOCKS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

fn normalize_dream_lock_key(lock_path: &Path) -> PathBuf {
    match (lock_path.parent(), lock_path.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf())
            .join(name),
        _ => lock_path.to_path_buf(),
    }
}

fn next_dream_lock_generation() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static DREAM_LOCK_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = DREAM_LOCK_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    let now_nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("gen-{}-{:x}-{}", std::process::id(), now_nanos, seq)
}

#[cfg(unix)]
struct ReclaimFlockGuard(#[allow(dead_code)] std::fs::File);

#[cfg(not(unix))]
struct ReclaimFlockGuard;

fn lock_reclaim_flock(lock_path: &Path) -> Option<ReclaimFlockGuard> {
    let guard_path = lock_path.with_file_name("dream.reclaim.flock");
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        let file = match std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&guard_path)
        {
            Ok(f) => f,
            Err(e) => {
                warn!("Failed to open dream reclaim guard: {}", e);
                return None;
            }
        };
        // SAFETY: `file` is a valid open file descriptor owned for `ReclaimFlockGuard`'s lifetime.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            warn!(
                "Failed to lock dream reclaim guard: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        Some(ReclaimFlockGuard(file))
    }
    #[cfg(not(unix))]
    {
        let _ = &guard_path;
        Some(ReclaimFlockGuard)
    }
}

pub(crate) fn acquire_dream_lock_guard(lock_path: &Path) -> Option<DreamLockGuard> {
    let generation = acquire_dream_lock_at(lock_path)?;
    Some(DreamLockGuard::new(lock_path.to_path_buf(), generation))
}

pub(crate) fn acquire_dream_lock_at(lock_path: &Path) -> Option<String> {
    if let Some(parent) = lock_path.parent() {
        if let Err(e) = crate::session::checkpoint::ensure_private_checkpoint_dir(parent) {
            warn!("Failed to prepare dream lock directory: {}", e);
            return None;
        }
    }

    let _op_guard = dream_lock_op_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _flock_guard = lock_reclaim_flock(lock_path)?;

    let key = normalize_dream_lock_key(lock_path);
    {
        let active = active_dream_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active.contains_key(&key) {
            return None;
        }
    }

    match std::fs::symlink_metadata(lock_path) {
        Ok(_) => {
            if is_dream_lock_active(lock_path) {
                return None;
            }
            info!("Reclaiming stale dream consolidation lock {:?}", lock_path);
            if let Err(e) = std::fs::remove_file(lock_path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    warn!("Failed to remove stale dream lock {:?}: {}", lock_path, e);
                    return None;
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            warn!("Failed to inspect dream lock {:?}: {}", lock_path, e);
            return None;
        }
    }

    let generation = next_dream_lock_generation();
    // Register in ACTIVE_DREAM_LOCKS under the reclaim flock BEFORE publishing
    // the new lock file on disk so a concurrent reclaim check can never observe
    // our freshly-written own-PID file as stale.
    {
        let mut active = active_dream_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        active.insert(key.clone(), generation.clone());
    }

    if let Err(e) = write_new_dream_lock(lock_path, &generation) {
        let mut active = active_dream_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active.get(&key).map(String::as_str) == Some(generation.as_str()) {
            active.remove(&key);
        }
        debug!("Failed to create dream lock file {:?}: {}", lock_path, e);
        return None;
    }

    Some(generation)
}

pub(crate) fn release_dream_lock_with_generation(
    lock_path: &Path,
    expected_generation: &str,
) -> bool {
    let _op_guard = dream_lock_op_mutex()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _flock_guard = lock_path
        .parent()
        .filter(|p| p.exists())
        .and_then(|_| lock_reclaim_flock(lock_path));

    let key = normalize_dream_lock_key(lock_path);
    {
        let mut active = active_dream_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if active.get(&key).map(String::as_str) == Some(expected_generation) {
            active.remove(&key);
        }
    }

    let Some(payload) = read_dream_lock_payload(lock_path) else {
        return false;
    };
    if payload.generation.as_deref() != Some(expected_generation) {
        debug!(
            "Skipping release of {:?}: generation mismatch (expected {}, on disk {:?})",
            lock_path, expected_generation, payload.generation
        );
        return false;
    }
    std::fs::remove_file(lock_path).is_ok()
}

fn write_new_dream_lock(lock_path: &Path, generation: &str) -> std::io::Result<()> {
    use std::io::Write;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let payload = format!("{}\n{}\n{}\n", std::process::id(), now, generation);

    // Stage into a private temp file and publish via `hard_link` so `dream.lock`
    // is never observable on disk as a 0-byte file while still failing with
    // `AlreadyExists` if another process created `dream.lock` concurrently.
    let tmp_path = lock_path.with_file_name(format!(".dream.lock.tmp.{generation}"));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut tmp_file = opts.open(&tmp_path)?;
    if let Err(e) = tmp_file
        .write_all(payload.as_bytes())
        .and_then(|()| tmp_file.flush())
    {
        drop(tmp_file);
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    drop(tmp_file);

    let link_res = std::fs::hard_link(&tmp_path, lock_path);
    let _ = std::fs::remove_file(&tmp_path);
    link_res
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DreamLockPayload {
    pid: u32,
    timestamp_secs: Option<u64>,
    generation: Option<String>,
}

fn read_dream_lock_payload(lock_path: &Path) -> Option<DreamLockPayload> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(lock_path).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 1024 {
        return None;
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(lock_path)
            .ok()?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(lock_path).ok()?;
    let mut buf = String::new();
    file.take(1024).read_to_string(&mut buf).ok()?;
    let mut parts = buf.split_whitespace();
    let pid = parts.next()?.parse::<u32>().ok()?;
    if pid == 0 {
        return None;
    }
    let timestamp_secs = parts.next().and_then(|s| s.parse::<u64>().ok());
    let generation = parts.next().map(str::to_string);
    Some(DreamLockPayload {
        pid,
        timestamp_secs,
        generation,
    })
}

pub(crate) fn is_dream_lock_active(lock_path: &Path) -> bool {
    let Some(payload) = read_dream_lock_payload(lock_path) else {
        return false;
    };
    if payload.pid == std::process::id() {
        let guard = active_dream_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        return match (
            guard.get(&normalize_dream_lock_key(lock_path)),
            payload.generation.as_deref(),
        ) {
            (Some(active_gen), Some(file_gen)) => active_gen == file_gen,
            (Some(_), None) => true,
            _ => false,
        };
    }

    // Reclaim any external lock whose timestamp is missing or exceeds the
    // maximum dream duration — even if the PID is live (prevents permanent
    // wedging when an unrelated process reuses a crashed dream's PID).
    let Some(created_at) = payload.timestamp_secs else {
        return false;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if now.saturating_sub(created_at) >= MAX_DREAM_LOCK_AGE_SECS {
        return false;
    }

    #[cfg(unix)]
    {
        if payload.pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: kill(pid, 0) sends no signal; it probes process existence.
        let rc = unsafe { libc::kill(payload.pid as libc::pid_t, 0) };
        if rc == 0 {
            return true;
        }
        matches!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        )
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Check if a dream should run (all three gates)
///
/// Returns true only if all gates pass:
/// 1. Minimum hours since last dream
/// 2. Minimum sessions since last dream
/// 3. Consolidation lock available
pub fn should_run_dream(state: &mut DreamState, trigger: &DreamTrigger) -> bool {
    if crate::safety::killswitch::is_killswitch_active() {
        debug!("Dream gate failed: killswitch is active");
        return false;
    }

    // Check gates 1 and 2
    if !state.should_run_dream_check_gates(trigger) {
        return false;
    }

    // Gate 3: Try to acquire lock
    if !state.acquire_consolidation_lock() {
        debug!("Dream gate 3 failed: consolidation already in progress");
        return false;
    }

    info!("All dream gates passed - dream should run");
    true
}

/// Represents a section in MEMORY.md
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MemorySection {
    Facts,
    Preferences,
    ArchitectureDecisions,
    Unknown(String),
}

impl MemorySection {
    pub(crate) fn from_header(header: &str) -> Self {
        match header.trim() {
            "Facts" | "Facts (consolidated)" => MemorySection::Facts,
            "Preferences" | "Preferences (user-defined)" => MemorySection::Preferences,
            "Architecture Decisions" => MemorySection::ArchitectureDecisions,
            other => MemorySection::Unknown(other.to_string()),
        }
    }

    fn header(&self) -> &str {
        match self {
            MemorySection::Facts => "## Facts (consolidated)",
            MemorySection::Preferences => "## Preferences (user-defined)",
            MemorySection::ArchitectureDecisions => "## Architecture Decisions",
            MemorySection::Unknown(s) => s.as_str(),
        }
    }
}

/// A single memory entry
#[derive(Debug, Clone)]
pub struct MemoryEntry {
    pub date: Option<String>,
    pub content: String,
    pub section: MemorySection,
    pub raw_line: String,
}

impl MemoryEntry {
    /// Parse a memory entry from a line
    pub fn parse(line: &str, current_section: &MemorySection) -> Option<Self> {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }

        // Require an explicit markdown bullet prefix (- or *) so non-bullet
        // LLM prose or refusal text is never coerced into Facts (AGENTS.md Rule 3).
        let content_start = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))?;

        // Parse date if present: [YYYY-MM-DD] or [YYYY-MM-DD HH:MM]
        let (date, content) = if let Some(end_bracket) = content_start.find(']') {
            if content_start.starts_with('[') && end_bracket > 1 {
                let date_str = &content_start[1..end_bracket];
                let rest = content_start[end_bracket + 1..].trim().to_string();
                (Some(date_str.to_string()), rest)
            } else {
                (None, content_start.trim().to_string())
            }
        } else {
            (None, content_start.trim().to_string())
        };

        if content.is_empty() {
            return None;
        }

        Some(Self {
            date,
            content,
            section: current_section.clone(),
            raw_line: line.to_string(),
        })
    }

    /// Check if this memory is stale (older than threshold days)
    pub fn is_stale(&self, threshold_days: u64) -> bool {
        let Some(ref date_str) = self.date else {
            return false; // Undated memories are never stale
        };

        let parsed_date = chrono::NaiveDate::parse_from_str(date_str, "%Y-%m-%d").or_else(|_| {
            // Try parsing with time component
            chrono::NaiveDateTime::parse_from_str(date_str, "%Y-%m-%d %H:%M").map(|dt| dt.date())
        });

        let Ok(memory_date) = parsed_date else {
            return false;
        };

        let today = chrono::Local::now().date_naive();
        let age_days = today.signed_duration_since(memory_date).num_days();

        age_days > threshold_days as i64
    }
}

/// Parsed MEMORY.md content
#[derive(Debug, Clone)]
pub struct MemoryStore {
    pub entries: Vec<MemoryEntry>,
    pub sections: HashMap<MemorySection, Vec<usize>>, // section -> entry indices
}

impl MemoryStore {
    /// Parse MEMORY.md content
    pub fn parse(content: &str) -> Self {
        let mut entries = Vec::new();
        let mut sections: HashMap<MemorySection, Vec<usize>> = HashMap::new();
        let mut current_section = MemorySection::Facts;

        for line in content.lines() {
            // Check for section headers
            if let Some(header) = line.strip_prefix("## ") {
                current_section = MemorySection::from_header(header);
                continue;
            }

            // Parse memory entries
            if let Some(entry) = MemoryEntry::parse(line, &current_section) {
                let idx = entries.len();
                entries.push(entry);
                sections
                    .entry(current_section.clone())
                    .or_default()
                    .push(idx);
            }
        }

        Self { entries, sections }
    }

    /// Format back to MEMORY.md format
    pub fn format(&self) -> String {
        let mut output = String::from("# Project Memory\n\n");

        // Output sections in order
        let section_order = [
            MemorySection::Facts,
            MemorySection::Preferences,
            MemorySection::ArchitectureDecisions,
        ];

        for section in &section_order {
            if let Some(indices) = self.sections.get(section) {
                if !indices.is_empty() {
                    output.push_str(section.header());
                    output.push('\n');
                    for &idx in indices {
                        if let Some(entry) = self.entries.get(idx) {
                            output.push_str(&entry.raw_line);
                            output.push('\n');
                        }
                    }
                    output.push('\n');
                }
            }
        }

        // Handle unknown sections
        for (section, indices) in &self.sections {
            if matches!(section, MemorySection::Unknown(_)) {
                output.push_str(section.header());
                output.push('\n');
                for &idx in indices {
                    if let Some(entry) = self.entries.get(idx) {
                        output.push_str(&entry.raw_line);
                        output.push('\n');
                    }
                }
                output.push('\n');
            }
        }

        output
    }

    /// Remove stale memories
    pub fn prune_stale(&mut self, threshold_days: u64) -> usize {
        let mut removed = 0;
        let mut new_entries = Vec::new();
        let mut old_to_new: HashMap<usize, usize> = HashMap::new();

        for (old_idx, entry) in self.entries.iter().enumerate() {
            if entry.is_stale(threshold_days) {
                removed += 1;
            } else {
                let new_idx = new_entries.len();
                new_entries.push(entry.clone());
                old_to_new.insert(old_idx, new_idx);
            }
        }

        // Update section indices
        for indices in self.sections.values_mut() {
            let new_indices: Vec<usize> = indices
                .iter()
                .filter_map(|&old_idx| old_to_new.get(&old_idx).copied())
                .collect();
            *indices = new_indices;
        }

        self.entries = new_entries;
        removed
    }

    /// Cap memory size by removing oldest entries so `format()` fits within both
    /// `max_lines` and `max_bytes` whenever possible.
    ///
    /// Non-`Facts` entries (`Preferences`, `ArchitectureDecisions`, custom sections)
    /// are prioritized ahead of `Facts`, but if non-`Facts` entries alone exceed
    /// `max_lines` or `max_bytes`, the oldest non-`Facts` entries are also evicted
    /// until `format()` satisfies both caps (or no entries remain).
    pub fn cap_size(&mut self, max_lines: usize, max_bytes: usize) -> usize {
        let content = self.format();

        if content.lines().count() <= max_lines && content.len() <= max_bytes {
            return 0;
        }

        let original_len = self.entries.len();
        let fits_caps = |entries: &[MemoryEntry]| -> bool {
            let mut sections: HashMap<MemorySection, Vec<usize>> = HashMap::new();
            for (idx, entry) in entries.iter().enumerate() {
                sections.entry(entry.section.clone()).or_default().push(idx);
            }
            let candidate = MemoryStore {
                entries: entries.to_vec(),
                sections,
            }
            .format();
            candidate.lines().count() <= max_lines && candidate.len() <= max_bytes
        };

        // Keep non-Facts entries first (in original oldest->newest order).
        let mut kept_indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| !matches!(e.section, MemorySection::Facts))
            .map(|(i, _)| i)
            .collect();

        let build_entries = |indices: &[usize]| -> Vec<MemoryEntry> {
            let mut sorted = indices.to_vec();
            sorted.sort_unstable();
            sorted
                .into_iter()
                .map(|i| self.entries[i].clone())
                .collect()
        };

        if !fits_caps(&build_entries(&kept_indices)) {
            // Non-Facts alone exceed caps: drop oldest non-Facts entries first until within caps.
            while !kept_indices.is_empty() && !fits_caps(&build_entries(&kept_indices)) {
                kept_indices.remove(0);
            }
        } else {
            // Non-Facts fit: include Facts entries (preferring newest Facts first so recent
            // consolidated facts survive over older ones when capped).
            let fact_indices = self
                .sections
                .get(&MemorySection::Facts)
                .cloned()
                .unwrap_or_default();
            for idx in fact_indices.into_iter().rev() {
                if kept_indices.contains(&idx) {
                    continue;
                }
                let mut candidate_indices = kept_indices.clone();
                candidate_indices.push(idx);
                if fits_caps(&build_entries(&candidate_indices)) {
                    kept_indices.push(idx);
                }
            }
        }

        kept_indices.sort_unstable();
        let new_entries: Vec<MemoryEntry> = kept_indices
            .iter()
            .map(|&idx| self.entries[idx].clone())
            .collect();
        let mut old_to_new: HashMap<usize, usize> = HashMap::new();
        for (new_idx, &old_idx) in kept_indices.iter().enumerate() {
            old_to_new.insert(old_idx, new_idx);
        }

        for indices in self.sections.values_mut() {
            let new_indices: Vec<usize> = indices
                .iter()
                .filter_map(|&old_idx| old_to_new.get(&old_idx).copied())
                .collect();
            *indices = new_indices;
        }
        self.sections.retain(|_, v| !v.is_empty());

        let removed = original_len.saturating_sub(new_entries.len());
        self.entries = new_entries;
        removed
    }

    /// Get memory statistics
    pub fn stats(&self) -> MemoryStats {
        let total_entries = self.entries.len();
        let facts_count = self
            .sections
            .get(&MemorySection::Facts)
            .map(|v| v.len())
            .unwrap_or(0);
        let preferences_count = self
            .sections
            .get(&MemorySection::Preferences)
            .map(|v| v.len())
            .unwrap_or(0);
        let architecture_count = self
            .sections
            .get(&MemorySection::ArchitectureDecisions)
            .map(|v| v.len())
            .unwrap_or(0);

        let content = self.format();

        MemoryStats {
            total_entries,
            facts_count,
            preferences_count,
            architecture_count,
            total_lines: content.lines().count(),
            total_bytes: content.len(),
        }
    }
}

/// Memory statistics
#[derive(Debug, Clone, Copy)]
pub struct MemoryStats {
    pub total_entries: usize,
    pub facts_count: usize,
    pub preferences_count: usize,
    pub architecture_count: usize,
    pub total_lines: usize,
    pub total_bytes: usize,
}

/// Configuration for the dream process
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DreamConfig {
    /// Maximum lines for MEMORY.md
    pub max_memory_lines: usize,
    /// Maximum bytes for MEMORY.md
    pub max_memory_size: usize,
    /// Days after which memories are considered stale
    pub stale_memory_days: u64,
    /// Base directory for dream state
    pub base_dir: PathBuf,
    /// Optional global/custom session logs directory (e.g. `data_local_dir/selfware/session_logs`)
    #[serde(default)]
    pub session_logs_dir: Option<PathBuf>,
    /// Trigger configuration
    pub trigger: DreamTrigger,
}

impl Default for DreamConfig {
    fn default() -> Self {
        Self {
            max_memory_lines: MAX_MEMORY_LINES,
            max_memory_size: MAX_MEMORY_SIZE,
            stale_memory_days: STALE_MEMORY_DAYS,
            base_dir: Self::default_base_dir(),
            session_logs_dir: Self::default_session_logs_dir(),
            trigger: DreamTrigger::default(),
        }
    }
}

impl DreamConfig {
    /// Get the default base directory (~/.selfware/memory)
    fn default_base_dir() -> PathBuf {
        dirs::home_dir()
            .map(|h| h.join(".selfware").join("memory"))
            .unwrap_or_else(|| PathBuf::from(".selfware").join("memory"))
    }

    /// Get the default `SessionLogger` directory (`data_local_dir/selfware/session_logs`)
    fn default_session_logs_dir() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("selfware").join("session_logs"))
    }

    /// Create a new dream config
    pub fn new() -> Self {
        Self::default()
    }

    /// Set custom base directory (clears global `session_logs_dir` unless also set via
    /// [`Self::with_session_logs_dir`] so custom/isolated state roots stay hermetic).
    pub fn with_base_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.base_dir = path.into();
        self.session_logs_dir = None;
        self
    }

    /// Set an explicit session logs directory to scan during `orient_phase`.
    pub fn with_session_logs_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.session_logs_dir = Some(path.into());
        self
    }

    /// Get the path to MEMORY.md for a project
    pub fn memory_file_path(&self, project_key: &str) -> PathBuf {
        self.base_dir.join(format!("{}_MEMORY.md", project_key))
    }

    /// Get the path to dream state
    pub fn state_path(&self) -> PathBuf {
        self.base_dir.clone()
    }
}

/// The four phases of the dream process
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DreamPhase {
    Orient,
    Gather,
    Consolidate,
    PruneAndIndex,
}

impl std::fmt::Display for DreamPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DreamPhase::Orient => write!(f, "Orient"),
            DreamPhase::Gather => write!(f, "Gather Recent Signal"),
            DreamPhase::Consolidate => write!(f, "Consolidate"),
            DreamPhase::PruneAndIndex => write!(f, "Prune & Index"),
        }
    }
}

/// Result of a dream run
#[derive(Debug, Clone)]
pub struct DreamResult {
    pub success: bool,
    pub phases_completed: Vec<DreamPhase>,
    pub memories_consolidated: usize,
    pub memories_pruned: usize,
    pub errors: Vec<String>,
    pub duration_secs: u64,
}

impl DreamResult {
    /// Create a successful result
    pub fn success(phases: Vec<DreamPhase>) -> Self {
        Self {
            success: true,
            phases_completed: phases,
            memories_consolidated: 0,
            memories_pruned: 0,
            errors: Vec::new(),
            duration_secs: 0,
        }
    }

    /// Create a failed result
    pub fn failure(error: impl Into<String>) -> Self {
        Self {
            success: false,
            phases_completed: Vec::new(),
            memories_consolidated: 0,
            memories_pruned: 0,
            errors: vec![error.into()],
            duration_secs: 0,
        }
    }

    /// Add a completed phase
    pub fn with_phase(mut self, phase: DreamPhase) -> Self {
        self.phases_completed.push(phase);
        self
    }

    /// Set consolidation count
    pub fn with_consolidated(mut self, count: usize) -> Self {
        self.memories_consolidated = count;
        self
    }

    /// Set prune count
    pub fn with_pruned(mut self, count: usize) -> Self {
        self.memories_pruned = count;
        self
    }
}

/// Generate LLM prompt for memory consolidation
pub fn generate_consolidation_prompt(memories: &[MemoryEntry]) -> String {
    let memory_text = memories
        .iter()
        .map(|m| {
            if let Some(ref date) = m.date {
                format!("- [{}] {}", date, m.content)
            } else {
                format!("- {}", m.content)
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"You are a memory consolidation assistant. Your task is to:

1. Merge similar memories into single, more comprehensive entries
2. Convert relative dates to absolute dates (YYYY-MM-DD format)
3. Delete or flag contradicted facts (keep the most recent)
4. Resolve conflicts by keeping the most specific and accurate information

Input memories:
{}

Consolidation rules:
- Group related facts together
- Remove duplicates
- Update outdated information
- Keep user preferences intact
- Preserve architecture decisions

Output format:
## Facts (consolidated)
- [YYYY-MM-DD] Consolidated fact here
- [YYYY-MM-DD] Another consolidated fact

## Preferences (user-defined)
- Preference 1
- Preference 2

## Architecture Decisions
- Decision 1 with rationale

Only output the consolidated memory content, no explanations."#,
        memory_text
    )
}

/// Dream status for UI display
#[derive(Debug, Clone)]
pub struct DreamStatus {
    pub last_dream_timestamp: Option<u64>,
    pub sessions_since_last_dream: usize,
    pub dream_count: usize,
    pub hours_until_next: u64,
    pub sessions_until_next: usize,
    pub is_running: bool,
}

#[cfg(test)]
#[path = "../../tests/unit/cognitive/dream/dream_test.rs"]
mod tests;
