//! The append-only lifecycle event log (formal/DESIGN.md §7).
//!
//! One JSON object per line, one line per transition:
//! `{ts, entity, id, from, to, cause}` plus optional `event`, `owner`,
//! `task_type`, `pid`, `parent` (a forked task's original), `usage`
//! (measured token/cost usage at that moment) and `agent_type` (agent
//! records). `from` is `null` when an entity (or a new segment of
//! a task) is first recorded.
//!
//! Required lifecycle transitions propagate [`EventLog::try_append`] I/O errors
//! (via [`super::Tracked::try_record_created`] and [`super::ApplyError::Log`]) so a
//! failed durability write on an enabled log never reports clean completion;
//! infallible drop/cleanup paths use [`EventLog::append`], which logs the error and
//! latches [`EventLog::is_persistence_degraded`]. Each record is written with
//! a single `write` on an `O_APPEND` handle so concurrent selfware processes
//! do not interleave lines; only terminal records are `fsync`ed
//! ("fsync-light"). The file rotates once to `events.jsonl.1` past
//! [`MAX_LOG_BYTES`].

use super::Entity;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Environment override for the log location: a file path, or `off` to
/// disable the log.
pub const EVENT_LOG_ENV: &str = "SELFWARE_EVENT_LOG";

/// Size past which the log rotates to `<file>.1` (one generation kept).
pub const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

/// Longest `cause` kept in a record, in characters.
pub const MAX_CAUSE_CHARS: usize = 240;

/// One recorded transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionRecord {
    /// RFC 3339 UTC timestamp with milliseconds.
    pub ts: String,
    /// Which machine.
    pub entity: Entity,
    /// The entity id (a task's checkpoint `task_id`).
    pub id: String,
    /// The state before, or `None` when the entity / segment is first recorded.
    pub from: Option<String>,
    /// The state after.
    pub to: String,
    /// Why, in words (credential-scrubbed, at most [`MAX_CAUSE_CHARS`]).
    pub cause: String,
    /// The typed event that caused the transition (`None` on creation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// The owning entity (a resource's task, a task's agent), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The task type selfware classified the task as, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_type: Option<String>,
    /// The process that recorded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The task this one was forked from (an edit of a finished task
    /// creates a new task; the original's history is never rewritten).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The task's measured usage when this record was written (terminal
    /// transitions and edits carry it). Absent means not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<RecordedUsage>,
    /// What kind of agent (`main`, …), on agent records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
}

/// Token and cost usage as measured by the client (Rule 4): provider-reported
/// token counts, split into the main agent loop and side calls (audits,
/// summaries, classifiers), and the provider-reported cost when every call
/// reported one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RecordedUsage {
    /// All model calls of the task (main loop and side calls).
    pub total_tokens: usize,
    /// Main agent-loop calls; `None` when the split was not measured (a
    /// resumed segment carries earlier segments' totals without it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_tokens: Option<usize>,
    /// Side calls (`total_tokens - main_tokens`); `None` with `main_tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_tokens: Option<usize>,
    /// Provider-reported USD cost; `None` when no call reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// Every call reported its cost (otherwise `cost_usd` is a lower bound).
    #[serde(default)]
    pub cost_complete: bool,
}

impl Eq for RecordedUsage {}

impl TransitionRecord {
    /// A record stamped now, by this process. `cause` is scrubbed of
    /// credentials, reduced to its first line and capped.
    pub fn now(
        entity: Entity,
        id: &str,
        from: Option<&str>,
        to: &str,
        event: Option<&str>,
        cause: &str,
    ) -> Self {
        Self {
            ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            entity,
            id: id.to_string(),
            from: from.map(str::to_string),
            to: to.to_string(),
            cause: clean_cause(cause),
            event: event.map(str::to_string),
            owner: None,
            task_type: None,
            pid: Some(std::process::id()),
            parent: None,
            usage: None,
            agent_type: None,
        }
    }
}

fn clean_cause(cause: &str) -> String {
    let redacted = crate::observability::telemetry::redact_secrets(cause);
    let first = redacted.lines().next().unwrap_or("").trim();
    if first.chars().count() > MAX_CAUSE_CHARS {
        let mut s: String = first.chars().take(MAX_CAUSE_CHARS - 1).collect();
        s.push('…');
        s
    } else {
        first.to_string()
    }
}

#[derive(Debug, Default)]
struct EventLogHealth {
    persistence_degraded: AtomicBool,
    write_failures: AtomicUsize,
    last_write_error: Mutex<Option<String>>,
}

/// Handle on the event log file. Cheap to clone; `disabled()` records
/// nothing. Clones share degraded-persistence state when a write fails.
#[derive(Debug, Clone)]
pub struct EventLog {
    path: Option<PathBuf>,
    health: Arc<EventLogHealth>,
}

impl PartialEq for EventLog {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for EventLog {}

impl Default for EventLog {
    fn default() -> Self {
        Self::default_location()
    }
}

impl EventLog {
    /// A log at an explicit path (tests use a temp dir).
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
            health: Arc::new(EventLogHealth::default()),
        }
    }

    /// A log that records nothing and reads as empty.
    pub fn disabled() -> Self {
        Self {
            path: None,
            health: Arc::new(EventLogHealth::default()),
        }
    }

    /// `~/.selfware/state/events.jsonl`, or the [`EVENT_LOG_ENV`] override
    /// (`off` disables). Unit-test builds default to a per-process temp dir
    /// so tests never write the developer's real log.
    pub fn default_location() -> Self {
        match std::env::var(EVENT_LOG_ENV) {
            Ok(v) if v.eq_ignore_ascii_case("off") || v == "0" => return Self::disabled(),
            Ok(v) if !v.trim().is_empty() => return Self::at(v),
            _ => {}
        }
        #[cfg(test)]
        {
            Self::at(
                std::env::temp_dir()
                    .join(format!("selfware-test-state-{}", std::process::id()))
                    .join("events.jsonl"),
            )
        }
        #[cfg(not(test))]
        {
            match dirs::home_dir() {
                Some(home) => Self::at(home.join(".selfware").join("state").join("events.jsonl")),
                None => Self::disabled(),
            }
        }
    }

    /// The file this log writes, if enabled.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether any append/rotation/fsync failure occurred on this log handle.
    pub fn is_persistence_degraded(&self) -> bool {
        self.health.persistence_degraded.load(Ordering::Acquire)
    }

    /// Count of failed persistence attempts observed on this log handle.
    pub fn write_failures(&self) -> usize {
        self.health.write_failures.load(Ordering::Acquire)
    }

    /// Most recent persistence error message observed on this log handle, if any.
    pub fn last_write_error(&self) -> Option<String> {
        self.health
            .last_write_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn latch_write_failure(&self, path: &Path, err: &std::io::Error) {
        self.health.write_failures.fetch_add(1, Ordering::AcqRel);
        let msg = err.to_string();
        *self
            .health
            .last_write_error
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(msg);
        self.health
            .persistence_degraded
            .store(true, Ordering::Release);
        tracing::error!(
            path = %path.display(),
            error = %err,
            "lifecycle event log persistence failed"
        );
    }

    /// Append one record, returning any I/O or symlink-policy failure directly.
    /// Also latches [`Self::is_persistence_degraded`] and emits `tracing::error!`
    /// when writing to an enabled log fails.
    pub fn try_append(&self, record: &TransitionRecord, durable: bool) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Err(err) = append_line(path, record, durable) {
            self.latch_write_failure(path, &err);
            return Err(err);
        }
        Ok(())
    }

    /// Append one record where the caller signature is infallible. Failures are
    /// logged via `tracing::error!` and latched on [`Self::is_persistence_degraded`]
    /// so degraded persistence is never reported as clean durable history.
    pub fn append(&self, record: &TransitionRecord, durable: bool) {
        let _ = self.try_append(record, durable);
    }

    /// Durably sync the underlying lifecycle event log file via `sync_fn`,
    /// validating non-symlink parent directories and regular-file descriptors,
    /// and latching [`Self::is_persistence_degraded`] on any failure.
    pub(crate) fn try_sync_data_with<FSync>(&self, sync_fn: FSync) -> std::io::Result<()>
    where
        FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
    {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Err(err) = sync_event_log_file_with(path, sync_fn) {
            self.latch_write_failure(path, &err);
            return Err(err);
        }
        Ok(())
    }

    /// Every readable record, oldest first (the rotated generation, then the
    /// current file), the number of lines that did not parse, and any file
    /// open/read errors other than a missing generation (`ErrorKind::NotFound`).
    pub fn read_all_detailed(&self) -> (Vec<TransitionRecord>, usize, Vec<String>) {
        let Some(path) = &self.path else {
            return (Vec::new(), 0, Vec::new());
        };
        let mut records = Vec::new();
        let mut skipped = 0;
        let mut read_errors = Vec::new();
        match validate_log_parent_dirs(path, false) {
            Ok(true) => {}
            Ok(false) => return (records, skipped, read_errors),
            Err(err) => {
                read_errors.push(format!("{}: {err}", path.display()));
                return (records, skipped, read_errors);
            }
        }
        for p in [rotated_path(path), path.clone()] {
            match crate::tools::file::read_to_string_capped(&p, crate::tools::file::MAX_READ_SIZE) {
                Ok(text) => {
                    for line in text.lines().filter(|l| !l.trim().is_empty()) {
                        match serde_json::from_str::<TransitionRecord>(line) {
                            Ok(r) => records.push(r),
                            Err(_) => skipped += 1,
                        }
                    }
                }
                Err(err) => {
                    let is_not_found = err
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|ioe| ioe.kind() == std::io::ErrorKind::NotFound);
                    if !is_not_found {
                        read_errors.push(format!("{}: {err}", p.display()));
                    }
                }
            }
        }
        (records, skipped, read_errors)
    }

    /// Every readable record, oldest first (the rotated generation, then the
    /// current file), and the number of lines or unreadable generations that
    /// could not be loaded.
    pub fn read_all(&self) -> (Vec<TransitionRecord>, usize) {
        let (records, skipped, read_errors) = self.read_all_detailed();
        (records, skipped + read_errors.len())
    }

    /// Every record across rotated and current generations, failing closed
    /// (`Err`) whenever any generation had a non-`NotFound` open/read error,
    /// any non-empty JSONL line failed to parse, or an earlier write on this
    /// handle degraded persistence.
    pub fn read_all_strict(&self) -> Result<Vec<TransitionRecord>, String> {
        let (records, skipped, read_errors) = self.read_all_detailed();
        let mut reasons = Vec::new();
        if self.is_persistence_degraded() {
            let detail = self
                .last_write_error()
                .unwrap_or_else(|| "earlier lifecycle write failed".to_string());
            reasons.push(format!(
                "persistence degraded ({} failed write(s): {detail})",
                self.write_failures()
            ));
        }
        if !read_errors.is_empty() {
            reasons.push(read_errors.join("; "));
        }
        if skipped > 0 {
            reasons.push(format!(
                "{skipped} unparseable JSONL line(s) in lifecycle log"
            ));
        }
        if !reasons.is_empty() {
            let loc = self
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| format!("(disabled via {EVENT_LOG_ENV})"));
            return Err(format!(
                "Failed to read lifecycle event log {loc}: {}",
                reasons.join("; ")
            ));
        }
        Ok(records)
    }

    /// The last recorded state of `entity` `id`, if any, or `Err` when any
    /// non-`NotFound` open/read error or unparseable JSONL line prevented
    /// verifying the full history across rotated and current generations.
    pub fn last_state(&self, entity: Entity, id: &str) -> Result<Option<String>, String> {
        let records = self.read_all_strict()?;
        Ok(records
            .into_iter()
            .rev()
            .find(|r| r.entity == entity && r.id == id)
            .map(|r| r.to))
    }
}

fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".1");
    path.with_file_name(name)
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

fn validate_log_parent_dirs(path: &Path, create_missing: bool) -> std::io::Result<bool> {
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
                            "refusing symlink or non-directory lifecycle log ancestor {}",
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
                    "refusing symlink or non-directory lifecycle log ancestor {}",
                    anc.display()
                ),
            ));
        }
    }
    Ok(true)
}

fn append_line(path: &Path, record: &TransitionRecord, durable: bool) -> std::io::Result<()> {
    validate_log_parent_dirs(path, true)?;
    let rotated = rotated_path(path);
    match std::fs::symlink_metadata(&rotated) {
        Ok(rm) if rm.file_type().is_symlink() || !rm.is_file() => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing lifecycle event log with symlink or non-regular rotated sibling {}",
                    rotated.display()
                ),
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let should_rotate = match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to append to symlink or non-regular lifecycle event log {}",
                        path.display()
                    ),
                ));
            }
            meta.len() >= MAX_LOG_BYTES
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if should_rotate {
        // Propagate any non-NotFound rotation failure (`NotFound` means a
        // concurrent writer already rotated `path` to `rotated`).
        match std::fs::rename(path, &rotated) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::error!(
                    from = %path.display(),
                    to = %rotated.display(),
                    error = %e,
                    "lifecycle event log rotation failed"
                );
                return Err(e);
            }
        }
    }
    let mut line = serde_json::to_vec(record).map_err(std::io::Error::other)?;
    line.push(b'\n');
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = opts.open(path)?;
    let file_meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file_meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to append to reparse-point lifecycle event log {}",
                    path.display()
                ),
            ));
        }
    }
    if !file_meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to append to non-regular lifecycle event log {}",
                path.display()
            ),
        ));
    }
    file.write_all(&line)?;
    if durable {
        file.sync_data()?;
    }
    Ok(())
}

fn sync_event_log_file_with<FSync>(path: &Path, sync_fn: FSync) -> std::io::Result<()>
where
    FSync: FnOnce(&std::fs::File) -> std::io::Result<()>,
{
    if !validate_log_parent_dirs(path, false)? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "lifecycle event log parent directory does not exist for {}",
                path.display()
            ),
        ));
    }
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to sync symlink or non-regular lifecycle event log {}",
                path.display()
            ),
        ));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = opts.open(path)?;
    let file_meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file_meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "refusing to sync reparse-point lifecycle event log {}",
                    path.display()
                ),
            ));
        }
    }
    if !file_meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to sync non-regular lifecycle event log {}",
                path.display()
            ),
        ));
    }
    sync_fn(&file)
}

#[cfg(test)]
#[path = "../../tests/unit/lifecycle/log_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod ancestor_symlink_tests {
    use super::*;

    #[test]
    fn lifecycle_log_refuses_symlinked_ancestor_above_selfware_on_read_and_append() {
        let dir = tempfile::tempdir().unwrap();
        let real_target = dir.path().join("real_target");
        std::fs::create_dir_all(&real_target).unwrap();
        let home_link = dir.path().join("home_link");
        std::os::unix::fs::symlink(&real_target, &home_link).unwrap();

        let record = TransitionRecord::now(Entity::Task, "t1", None, "queued", Some("start"), "ok");
        let log = EventLog::at(
            home_link
                .join(".selfware")
                .join("state")
                .join("events.jsonl"),
        );

        // 1. Neither `.selfware` nor `state` exists yet inside `real_target`.
        let (recs, _, errs) = log.read_all_detailed();
        assert!(recs.is_empty());
        assert!(
            !errs.is_empty(),
            "missing leaf under symlinked ancestor must record a read error, not empty success"
        );
        assert!(log.read_all_strict().is_err());
        assert!(log.last_state(Entity::Task, "t1").is_err());
        assert!(
            log.try_append(&record, false).is_err(),
            "try_append must refuse create_dir_all through a symlinked ancestor"
        );
        assert!(!real_target.join(".selfware").exists());

        // 2. Even when `real_target/.selfware` already exists as a real directory (so the nearest
        //    existing ancestor is real while `home_link` above it is a symlink), read and append
        //    must still fail closed without creating `state`.
        std::fs::create_dir_all(real_target.join(".selfware")).unwrap();
        assert!(log.read_all_strict().is_err());
        assert!(log.last_state(Entity::Task, "t1").is_err());
        assert!(log.try_append(&record, false).is_err());
        assert!(
            !real_target.join(".selfware").join("state").exists(),
            "state leaf must never be created inside real_target"
        );
    }
}

#[cfg(test)]
mod persistence_degradation_tests {
    use super::*;
    use crate::lifecycle::{
        agents_command_output, task_show_output, tasks_command_output, TaskMachine, TaskState,
        Tracked,
    };

    #[test]
    fn event_log_latches_persistence_degraded_across_clones_and_projections_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let log = EventLog::at(blocker.join("events.jsonl"));
        let log_clone = log.clone();
        assert!(!log.is_persistence_degraded());
        assert_eq!(log.write_failures(), 0);
        assert_eq!(log.last_write_error(), None);

        let tracked = Tracked::<TaskMachine>::new("t-deg", TaskState::Queued, log.clone());
        assert!(tracked.try_record_created("initial").is_err());
        assert!(tracked.is_persistence_degraded());
        assert!(log.is_persistence_degraded());
        assert!(log_clone.is_persistence_degraded());
        assert_eq!(log.write_failures(), 1);
        assert!(log.last_write_error().is_some());

        // Strict readers and projections on the degraded handle fail closed
        // instead of claiming clean empty durable history.
        assert!(log_clone.read_all_strict().is_err());
        let tasks_err = tasks_command_output(&log_clone, 10, false).unwrap_err();
        assert!(tasks_err.contains("persistence degraded"), "{tasks_err}");
        let show_err = task_show_output(&log_clone, "t-deg").unwrap_err();
        assert!(show_err.contains("persistence degraded"), "{show_err}");
        let agents_err = agents_command_output(&log_clone, &[], &|_| true, 10).unwrap_err();
        assert!(agents_err.contains("persistence degraded"), "{agents_err}");
    }
}
