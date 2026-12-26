use anyhow::Result;
use chrono::{DateTime, Utc};
use colored::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, error, info};

use super::*;

const DEBUG_LOG_PREVIEW_LINES: usize = 20;
const RECENT_EVENT_LIMIT: usize = 128;

/// Default maximum `.jsonl` session log files retained in `session_logs/`.
pub const DEFAULT_MAX_SESSION_LOG_FILES: usize = 200;

/// Default maximum cumulative byte budget (`64 MiB`) across `session_logs/*.jsonl`.
pub const DEFAULT_MAX_SESSION_LOGS_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(not(test))]
static SESSION_LOGS_PRUNED_ONCE: std::sync::Once = std::sync::Once::new();

#[cfg(test)]
static TEST_TEMP_DIRS_SWEPT_ONCE: std::sync::Once = std::sync::Once::new();

/// Prune oldest `.jsonl` files in `dir` so file count stays `<= max_files` and
/// cumulative size stays `<= max_total_bytes`, never following symlinks or
/// deleting `protect_file_name`.
pub fn prune_session_logs_dir(
    dir: &Path,
    max_files: usize,
    max_total_bytes: u64,
    protect_file_name: Option<&str>,
) -> (usize, u64) {
    crate::safety::audit::prune_audit_logs_dir(dir, max_files, max_total_bytes, protect_file_name)
}

#[cfg(test)]
const TEST_TEMP_DIR_PREFIXES: &[&str] = &[
    "selfware-test-session-logs-",
    "selfware-test-audit-",
    "selfware-test-state-",
    "selfware-test-learning-",
];

#[cfg(all(test, unix))]
fn pid_is_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: `kill(pid, 0)` delivers no signal and only probes whether `pid` exists.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc == 0 {
        true
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(all(test, not(unix)))]
fn pid_is_alive(pid: u32) -> bool {
    // Fail safe when `kill(pid, 0)` is unavailable: assume any non-zero PID may
    // still belong to a live parallel test runner rather than sweeping its temp dir.
    pid > 0
}

#[cfg(test)]
fn extract_test_temp_dir_pid(name: &str) -> Option<u32> {
    if let Some(prefix) = TEST_TEMP_DIR_PREFIXES
        .iter()
        .copied()
        .find(|p| name.starts_with(p))
    {
        let suffix = &name[prefix.len()..];
        return suffix
            .split(['-', '_'])
            .find_map(|tok| tok.parse::<u32>().ok().filter(|&p| p > 0));
    }
    if let Some(rest) = name.strip_prefix("selfware-test-") {
        let first = rest.split(['-', '_']).next()?;
        return first.parse::<u32>().ok().filter(|&p| p > 0);
    }
    None
}

#[cfg(test)]
fn should_sweep_test_temp_dir(name: &str, my_pid: u32, is_older_than_cutoff: bool) -> bool {
    if !is_older_than_cutoff {
        return false;
    }
    let Some(pid) = extract_test_temp_dir_pid(name) else {
        return false;
    };
    !(pid == my_pid || pid_is_alive(pid))
}

#[cfg(test)]
fn sweep_stale_test_temp_dirs_once() {
    TEST_TEMP_DIRS_SWEPT_ONCE.call_once(|| {
        let temp_root = std::env::temp_dir();
        let Ok(entries) = std::fs::read_dir(&temp_root) else {
            return;
        };
        let my_pid = std::process::id();
        let cutoff = std::time::SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(3600))
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let is_older = meta.modified().map(|m| m < cutoff).unwrap_or(false);
            if meta.file_type().is_dir() && should_sweep_test_temp_dir(name, my_pid, is_older) {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    });
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionEventType {
    SessionStart,
    SessionEnd,
    TaskStart,
    TaskEnd,
    TurnStart,
    TurnEnd,
    ContextTrim,
    ContextCompression,
    ProcessInventory,
    ProcessReconcile,
    ToolCall,
    ToolValidationFailed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionLogEvent {
    pub timestamp: DateTime<Utc>,
    pub session_id: String,
    pub event_type: SessionEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

pub(super) struct ContextCompressionLogDetails<'a> {
    pub strategy: &'a str,
    pub success: bool,
    pub before_messages: usize,
    pub after_messages: usize,
    pub before_tokens: usize,
    pub after_tokens: usize,
    pub threshold: usize,
    pub error: Option<&'a str>,
}

/// One-line, human- and grep-readable detail of a compaction for the
/// `context_compression` turn decision: method, message and (estimated)
/// token counts before/after, and the fallback reason when there is one.
pub(super) fn context_compression_detail(d: &ContextCompressionLogDetails<'_>) -> String {
    let mut detail = format!(
        "method={} success={} messages {}->{} tokens ~{}->~{} threshold={}",
        d.strategy,
        d.success,
        d.before_messages,
        d.after_messages,
        d.before_tokens,
        d.after_tokens,
        d.threshold
    );
    if let Some(reason) = d.error {
        let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ");
        let reason: String = reason.chars().take(240).collect();
        detail.push_str(&format!(" reason={reason}"));
    }
    detail
}

enum SessionWriterCommand {
    Event(SessionLogEvent),
    Flush(oneshot::Sender<Result<()>>),
}

pub struct SessionLogger {
    tx: mpsc::UnboundedSender<SessionWriterCommand>,
    session_id: String,
    path: PathBuf,
    recent: Arc<Mutex<VecDeque<SessionLogEvent>>>,
    dropped_events: Arc<AtomicUsize>,
    log_write_failed: Arc<AtomicBool>,
    last_write_error: Arc<Mutex<Option<String>>>,
}

impl SessionLogger {
    pub async fn new(session_id: &str) -> Option<Self> {
        let dir = Self::default_dir().await?;
        Self::new_in(session_id, dir).await
    }

    async fn default_dir() -> Option<PathBuf> {
        #[cfg(test)]
        {
            sweep_stale_test_temp_dirs_once();
            Some(
                std::env::temp_dir()
                    .join(format!("selfware-test-{}-session-logs", std::process::id())),
            )
        }
        #[cfg(not(test))]
        {
            let dir = Self::production_session_logs_dir()
                .unwrap_or_else(|| PathBuf::from(".").join("selfware").join("session_logs"));

            if let Err(e) = tokio::fs::create_dir_all(&dir).await {
                error!("Failed to create session log directory {:?}: {}", dir, e);
            }

            let prune_dir = dir.clone();
            SESSION_LOGS_PRUNED_ONCE.call_once(|| {
                let _ = prune_session_logs_dir(
                    &prune_dir,
                    DEFAULT_MAX_SESSION_LOG_FILES,
                    DEFAULT_MAX_SESSION_LOGS_TOTAL_BYTES,
                    None,
                );
            });

            Some(dir)
        }
    }

    pub fn production_session_logs_dir() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("selfware").join("session_logs"))
    }

    /// Fallibly initialize a [`SessionLogger`] inside `dir`, propagating any
    /// directory creation failure as `Result::Err`.
    pub async fn try_new_in(session_id: &str, dir: PathBuf) -> Result<Self> {
        if let Err(err) = tokio::fs::create_dir_all(&dir).await {
            error!(
                dir = %dir.display(),
                error = %err,
                "Failed to create session log directory"
            );
            return Err(anyhow::anyhow!(
                "Failed to create session log directory {}: {err}",
                dir.display()
            ));
        }

        let path = dir.join(format!("{}.jsonl", session_id));
        let (tx, rx) = mpsc::unbounded_channel();
        let recent = Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_EVENT_LIMIT)));
        let dropped_events = Arc::new(AtomicUsize::new(0));
        let log_write_failed = Arc::new(AtomicBool::new(false));
        let last_write_error = Arc::new(Mutex::new(None));

        let writer_path = path.clone();
        let writer_recent = Arc::clone(&recent);
        let writer_dropped = Arc::clone(&dropped_events);
        let writer_failed = Arc::clone(&log_write_failed);
        let writer_last_err = Arc::clone(&last_write_error);
        tokio::spawn(async move {
            Self::writer_loop(
                rx,
                writer_path,
                writer_recent,
                writer_dropped,
                writer_failed,
                writer_last_err,
            )
            .await;
        });

        info!("Session execution logging enabled at {:?}", path);

        Ok(Self {
            tx,
            session_id: session_id.to_string(),
            path,
            recent,
            dropped_events,
            log_write_failed,
            last_write_error,
        })
    }

    async fn new_in(session_id: &str, dir: PathBuf) -> Option<Self> {
        Self::try_new_in(session_id, dir).await.ok()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Number of session-log events that failed to serialize, write, or flush.
    pub fn write_failures(&self) -> usize {
        self.dropped_events.load(Ordering::SeqCst)
    }

    /// Whether any session-log open, write, serialize, or flush failure occurred.
    pub fn log_write_failed(&self) -> bool {
        self.log_write_failed.load(Ordering::Acquire) || self.write_failures() > 0
    }

    /// Alias matching lifecycle/arena persistence health vocabulary.
    pub fn is_persistence_degraded(&self) -> bool {
        self.log_write_failed()
    }

    /// Most recent persistence error message observed on this session logger, if any.
    pub fn last_write_error(&self) -> Option<String> {
        self.last_write_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn latch_failure(
        dropped_events: &Arc<AtomicUsize>,
        log_write_failed: &Arc<AtomicBool>,
        last_write_error: &Arc<Mutex<Option<String>>>,
        recent: &Arc<Mutex<VecDeque<SessionLogEvent>>>,
        message: String,
    ) -> usize {
        log_write_failed.store(true, Ordering::Release);
        *last_write_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(message.clone());
        let total = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
        mark_recent_session_end_failed(recent, total, Some(&message));
        total
    }

    pub fn recent_events(&self, limit: usize) -> Vec<SessionLogEvent> {
        self.recent
            .lock()
            .map(|events| {
                let len = events.len();
                let start = len.saturating_sub(limit);
                events.iter().skip(start).cloned().collect()
            })
            .unwrap_or_default()
    }

    /// Read recent events from a session log file, returning `Ok(Vec::new())` ONLY
    /// when `path` is genuinely absent (`ErrorKind::NotFound`), and propagating
    /// permission, symlink, non-regular-file, and I/O errors as `Err`.
    pub async fn read_recent(path: &Path, limit: usize) -> Result<Vec<SessionLogEvent>> {
        Self::read_recent_inner(path, limit, false).await
    }

    /// Strict variant of [`Self::read_recent`] that also fails closed if any JSONL
    /// line fails to deserialize.
    pub async fn read_recent_strict(path: &Path, limit: usize) -> Result<Vec<SessionLogEvent>> {
        Self::read_recent_inner(path, limit, true).await
    }

    async fn read_recent_inner(
        path: &Path,
        limit: usize,
        strict_lines: bool,
    ) -> Result<Vec<SessionLogEvent>> {
        match tokio::fs::symlink_metadata(path).await {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(anyhow::anyhow!(
                    "Failed to stat session log {}: {e}",
                    path.display()
                ))
            }
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => {
                return Err(anyhow::anyhow!(
                    "Refusing symlink or non-regular session log {}",
                    path.display()
                ))
            }
            Ok(_) => {}
        }

        let content = crate::tools::file::read_to_string_capped_async(
            path,
            crate::tools::file::MAX_READ_SIZE,
        )
        .await?;

        let mut lines: Vec<&str> = content
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        if lines.len() > limit {
            lines = lines.split_off(lines.len() - limit);
        }

        let mut events = Vec::with_capacity(lines.len());
        for line in lines {
            match serde_json::from_str::<SessionLogEvent>(line) {
                Ok(event) => events.push(event),
                Err(e) => {
                    error!("Malformed session log line in {:?}: {}", path, e);
                    if strict_lines {
                        return Err(anyhow::anyhow!(
                            "Malformed session log line in {}: {e}",
                            path.display()
                        ));
                    }
                }
            }
        }

        Ok(events)
    }

    /// Fallible event enqueue that returns `Err` whenever session-log persistence
    /// has already degraded or the background writer channel is closed.
    pub fn try_log(&self, mut event: SessionLogEvent) -> Result<()> {
        event.session_id = self.session_id.clone();
        redact_session_log_event(&mut event);
        let prior_failures = self.write_failures();
        let prior_err = self.last_write_error();
        if prior_failures > 0 || self.log_write_failed.load(Ordering::Acquire) {
            apply_dropped_events_to_session_end(
                &mut event,
                prior_failures.max(1),
                prior_err.as_deref(),
            );
        }
        if let Ok(mut recent) = self.recent.lock() {
            if recent.len() == RECENT_EVENT_LIMIT {
                recent.pop_front();
            }
            recent.push_back(event.clone());
        }
        if self.tx.send(SessionWriterCommand::Event(event)).is_err() {
            let msg = self
                .last_write_error()
                .unwrap_or_else(|| "session log writer channel closed".to_string());
            Self::latch_failure(
                &self.dropped_events,
                &self.log_write_failed,
                &self.last_write_error,
                &self.recent,
                msg.clone(),
            );
            error!(
                path = %self.path.display(),
                error = %msg,
                "Session log event dropped because writer is unavailable"
            );
            return Err(anyhow::anyhow!(
                "session log persistence failed ({}): {msg}",
                self.path.display()
            ));
        }
        if self.log_write_failed() {
            let msg = self
                .last_write_error()
                .unwrap_or_else(|| "earlier session log write failed".to_string());
            return Err(anyhow::anyhow!(
                "session log persistence degraded ({}): {msg}",
                self.path.display()
            ));
        }
        Ok(())
    }

    pub fn log(&self, event: SessionLogEvent) {
        let _ = self.try_log(event);
    }

    /// Flush all queued session-log events to disk and return `Err` if any prior
    /// or current open, write, serialize, or flush error occurred.
    pub async fn flush(&self) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.tx.send(SessionWriterCommand::Flush(reply_tx)).is_err() {
            let msg = self
                .last_write_error()
                .unwrap_or_else(|| "session log writer exited after failure".to_string());
            return Err(anyhow::anyhow!(
                "session log persistence failed ({}): {msg}",
                self.path.display()
            ));
        }
        match reply_rx.await {
            Ok(res) => res,
            Err(_) => {
                let msg = self
                    .last_write_error()
                    .unwrap_or_else(|| "session log writer dropped flush request".to_string());
                Err(anyhow::anyhow!(
                    "session log flush failed ({}): {msg}",
                    self.path.display()
                ))
            }
        }
    }

    async fn writer_loop(
        mut rx: mpsc::UnboundedReceiver<SessionWriterCommand>,
        path: PathBuf,
        recent: Arc<Mutex<VecDeque<SessionLogEvent>>>,
        dropped_events: Arc<AtomicUsize>,
        log_write_failed: Arc<AtomicBool>,
        last_write_error: Arc<Mutex<Option<String>>>,
    ) {
        use tokio::io::AsyncWriteExt;

        let mut open_options = tokio::fs::OpenOptions::new();
        open_options.create(true).append(true);
        #[cfg(unix)]
        {
            open_options.mode(0o600);
            open_options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }

        let mut file = match open_options.open(&path).await {
            Ok(file) => file,
            Err(e) => {
                let err_msg = format!("open failed: {e}");
                error!("Failed to open session log {:?}: {}", path, e);
                rx.close();
                log_write_failed.store(true, Ordering::Release);
                *last_write_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(err_msg.clone());
                let mut total_dropped = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                while let Some(cmd) = rx.recv().await {
                    match cmd {
                        SessionWriterCommand::Event(_) => {
                            total_dropped = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                        }
                        SessionWriterCommand::Flush(reply) => {
                            let _ = reply.send(Err(anyhow::anyhow!(
                                "session log open failed ({}): {err_msg}",
                                path.display()
                            )));
                        }
                    }
                }
                mark_recent_session_end_failed(&recent, total_dropped, Some(&err_msg));
                return;
            }
        };

        while let Some(cmd) = rx.recv().await {
            match cmd {
                SessionWriterCommand::Flush(reply) => {
                    if let Err(e) = file.flush().await {
                        let msg = format!("flush failed: {e}");
                        error!("Failed to flush session log {:?}: {}", path, e);
                        Self::latch_failure(
                            &dropped_events,
                            &log_write_failed,
                            &last_write_error,
                            &recent,
                            msg.clone(),
                        );
                        let _ = reply.send(Err(anyhow::anyhow!(
                            "session log flush failed ({}): {msg}",
                            path.display()
                        )));
                    } else if log_write_failed.load(Ordering::Acquire)
                        || dropped_events.load(Ordering::SeqCst) > 0
                    {
                        let msg = last_write_error
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .clone()
                            .unwrap_or_else(|| "session log dropped events".to_string());
                        let _ = reply.send(Err(anyhow::anyhow!(
                            "session log persistence degraded ({}): {msg}",
                            path.display()
                        )));
                    } else {
                        let _ = reply.send(Ok(()));
                    }
                }
                SessionWriterCommand::Event(mut event) => {
                    if event.event_type == SessionEventType::SessionEnd {
                        if let Err(e) = file.flush().await {
                            let msg = format!("flush before SessionEnd failed: {e}");
                            error!(
                                "Failed to flush session log {:?} before SessionEnd: {}",
                                path, e
                            );
                            Self::latch_failure(
                                &dropped_events,
                                &log_write_failed,
                                &last_write_error,
                                &recent,
                                msg,
                            );
                        }
                        let dropped = dropped_events.load(Ordering::SeqCst);
                        let degraded = log_write_failed.load(Ordering::Acquire) || dropped > 0;
                        if degraded {
                            let err_note = last_write_error
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .clone();
                            apply_dropped_events_to_session_end(
                                &mut event,
                                dropped.max(1),
                                err_note.as_deref(),
                            );
                            mark_recent_session_end_failed(
                                &recent,
                                dropped.max(1),
                                err_note.as_deref(),
                            );
                        }
                    }
                    match serde_json::to_vec(&event) {
                        Ok(mut line) => {
                            line.push(b'\n');
                            if let Err(e) = file.write_all(&line).await {
                                let msg = format!("write failed: {e}");
                                error!("Failed to write session log event to {:?}: {}", path, e);
                                Self::latch_failure(
                                    &dropped_events,
                                    &log_write_failed,
                                    &last_write_error,
                                    &recent,
                                    msg,
                                );
                            } else if let Err(e) = file.flush().await {
                                let msg = format!("flush failed: {e}");
                                error!("Failed to flush session log {:?}: {}", path, e);
                                Self::latch_failure(
                                    &dropped_events,
                                    &log_write_failed,
                                    &last_write_error,
                                    &recent,
                                    msg,
                                );
                            }
                        }
                        Err(e) => {
                            let msg = format!("serialize failed: {e}");
                            error!("Failed to serialize session log event: {}", e);
                            Self::latch_failure(
                                &dropped_events,
                                &log_write_failed,
                                &last_write_error,
                                &recent,
                                msg,
                            );
                        }
                    }
                }
            }
        }

        if let Err(e) = file.flush().await {
            let msg = format!("shutdown flush failed: {e}");
            error!("Failed to flush session log {:?} on shutdown: {}", path, e);
            Self::latch_failure(
                &dropped_events,
                &log_write_failed,
                &last_write_error,
                &recent,
                msg,
            );
        }

        debug!("Session log writer exited for {:?}", path);
    }
}

fn apply_dropped_events_to_session_end(
    event: &mut SessionLogEvent,
    dropped: usize,
    last_error: Option<&str>,
) {
    if event.event_type != SessionEventType::SessionEnd || dropped == 0 {
        return;
    }
    event.success = Some(false);
    match event.details.as_mut() {
        Some(serde_json::Value::Object(map)) => {
            map.insert("dropped_log_events".to_string(), json!(dropped));
            map.insert("log_write_failed".to_string(), json!(true));
            map.insert("persistence_degraded".to_string(), json!(true));
            if let Some(err) = last_error {
                map.insert("last_write_error".to_string(), json!(err));
            }
        }
        Some(existing) => {
            let prev = existing.take();
            let mut obj = serde_json::Map::new();
            obj.insert("previous_details".to_string(), prev);
            obj.insert("dropped_log_events".to_string(), json!(dropped));
            obj.insert("log_write_failed".to_string(), json!(true));
            obj.insert("persistence_degraded".to_string(), json!(true));
            if let Some(err) = last_error {
                obj.insert("last_write_error".to_string(), json!(err));
            }
            event.details = Some(serde_json::Value::Object(obj));
        }
        None => {
            let mut obj = serde_json::Map::new();
            obj.insert("dropped_log_events".to_string(), json!(dropped));
            obj.insert("log_write_failed".to_string(), json!(true));
            obj.insert("persistence_degraded".to_string(), json!(true));
            if let Some(err) = last_error {
                obj.insert("last_write_error".to_string(), json!(err));
            }
            event.details = Some(serde_json::Value::Object(obj));
        }
    }
}

fn mark_recent_session_end_failed(
    recent: &Arc<Mutex<VecDeque<SessionLogEvent>>>,
    dropped: usize,
    last_error: Option<&str>,
) {
    if dropped == 0 {
        return;
    }
    if let Ok(mut guard) = recent.lock() {
        for ev in guard.iter_mut().rev() {
            if ev.event_type == SessionEventType::SessionEnd {
                apply_dropped_events_to_session_end(ev, dropped, last_error);
            }
        }
    }
}

/// Redact likely-secret substrings from every text-bearing field of a
/// `SessionLogEvent` in place. See `SessionLogger::log`'s call site.
fn redact_session_log_event(event: &mut SessionLogEvent) {
    use crate::observability::telemetry::redact_secrets;

    if let Some(s) = event.input.as_mut() {
        *s = redact_secrets(s);
    }
    if let Some(s) = event.arguments.as_mut() {
        *s = redact_secrets(s);
    }
    if let Some(s) = event.result.as_mut() {
        *s = redact_secrets(s);
    }
    if let Some(details) = event.details.as_mut() {
        redact_json_value_strings(details);
    }
}

/// Recursively replace every leaf inside a sensitive JSON subtree with `"[REDACTED]"`,
/// preserving object/array structure and `null` sentinels.
fn redact_sensitive_json_subtree(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::Bool(_) => {
            *value = serde_json::Value::String("[REDACTED]".to_string());
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                redact_sensitive_json_subtree(item);
            }
        }
        serde_json::Value::Object(obj) => {
            for (_, val) in obj.iter_mut() {
                redact_sensitive_json_subtree(val);
            }
        }
        serde_json::Value::Null => {}
    }
}

/// Recursively redact every string leaf (plus sensitive JSON subtrees and split CLI argv pairs)
/// in a JSON value in place (`S-2`), while preserving JSON Schema definitions (`P1.6`).
fn redact_json_value_strings(value: &mut serde_json::Value) {
    redact_json_value_strings_with_scope(
        value,
        crate::safety::redact::JsonRedactionScope::RuntimeValue,
    );
}

fn redact_json_value_strings_with_scope(
    value: &mut serde_json::Value,
    scope: crate::safety::redact::JsonRedactionScope,
) {
    use crate::observability::telemetry::redact_secrets;
    use crate::safety::redact::{
        child_enters_json_schema_scope, is_json_schema_descriptor,
        is_json_schema_map_of_subschemas_keyword, is_json_schema_structural_unchanged_keyword,
        is_map_of_json_schemas, is_non_secret_standard_env_var, is_non_secret_standard_header,
        JsonRedactionScope,
    };

    let effective_scope = match (scope, value.as_object()) {
        (JsonRedactionScope::RuntimeValue, Some(obj)) if is_json_schema_descriptor(obj) => {
            JsonRedactionScope::JsonSchema
        }
        _ => scope,
    };

    if effective_scope == JsonRedactionScope::JsonSchema {
        match value {
            serde_json::Value::String(s) => *s = redact_secrets(s),
            serde_json::Value::Array(arr) => {
                for v in arr {
                    redact_json_value_strings_with_scope(v, JsonRedactionScope::JsonSchema);
                }
            }
            serde_json::Value::Object(obj) => {
                for (k, v) in obj.iter_mut() {
                    if is_json_schema_structural_unchanged_keyword(k) {
                        continue;
                    } else if is_json_schema_map_of_subschemas_keyword(k) {
                        if let serde_json::Value::Object(sub_map) = v {
                            for (_, sub_schema) in sub_map.iter_mut() {
                                redact_json_value_strings_with_scope(
                                    sub_schema,
                                    JsonRedactionScope::JsonSchema,
                                );
                            }
                        } else {
                            redact_json_value_strings_with_scope(v, JsonRedactionScope::JsonSchema);
                        }
                    } else if k == "dependencies" {
                        if let serde_json::Value::Object(dep_map) = v {
                            for (_, dep_val) in dep_map.iter_mut() {
                                if dep_val.is_object() {
                                    redact_json_value_strings_with_scope(
                                        dep_val,
                                        JsonRedactionScope::JsonSchema,
                                    );
                                }
                            }
                        }
                    } else {
                        redact_json_value_strings_with_scope(v, JsonRedactionScope::JsonSchema);
                    }
                }
            }
            _ => {}
        }
        return;
    }

    match value {
        serde_json::Value::String(s) => *s = redact_secrets(s),
        serde_json::Value::Array(arr) => {
            crate::safety::redact::redact_json_argv_for_logs(arr);
            for v in arr {
                redact_json_value_strings_with_scope(v, JsonRedactionScope::RuntimeValue);
            }
        }
        serde_json::Value::Object(obj) => {
            let parent_snapshot = obj.clone();
            let parent_is_access_set_fn = obj
                .get("name")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|n| n.eq_ignore_ascii_case("access_set"));

            for (k, v) in obj.iter_mut() {
                if child_enters_json_schema_scope(&parent_snapshot, k, v) {
                    redact_json_value_strings_with_scope(v, JsonRedactionScope::JsonSchema);
                } else if matches!(k.as_str(), "$defs" | "definitions") && is_map_of_json_schemas(v)
                {
                    if let serde_json::Value::Object(defs_map) = v {
                        for (_, sub_schema) in defs_map.iter_mut() {
                            redact_json_value_strings_with_scope(
                                sub_schema,
                                JsonRedactionScope::JsonSchema,
                            );
                        }
                    }
                } else if k == "arguments" {
                    match v {
                        serde_json::Value::String(s) => {
                            let trimmed = s.trim_start();
                            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                                if let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(s)
                                {
                                    let before = parsed.clone();
                                    if parent_is_access_set_fn {
                                        if let Some(v_field) =
                                            parsed.as_object_mut().and_then(|m| m.get_mut("value"))
                                        {
                                            redact_sensitive_json_subtree(v_field);
                                        }
                                    }
                                    redact_json_value_strings_with_scope(
                                        &mut parsed,
                                        JsonRedactionScope::RuntimeValue,
                                    );
                                    if parsed != before {
                                        if let Ok(encoded) = serde_json::to_string(&parsed) {
                                            *s = encoded;
                                        }
                                    }
                                    continue;
                                }
                            }
                            *s = redact_secrets(s);
                        }
                        serde_json::Value::Object(_) => {
                            if parent_is_access_set_fn {
                                if let Some(v_field) =
                                    v.as_object_mut().and_then(|m| m.get_mut("value"))
                                {
                                    redact_sensitive_json_subtree(v_field);
                                }
                            }
                            redact_json_value_strings_with_scope(
                                v,
                                JsonRedactionScope::RuntimeValue,
                            );
                        }
                        other => {
                            redact_json_value_strings_with_scope(
                                other,
                                JsonRedactionScope::RuntimeValue,
                            );
                        }
                    }
                } else if k.eq_ignore_ascii_case("env") || k.eq_ignore_ascii_case("environment") {
                    if let serde_json::Value::Object(env_map) = v {
                        for (ek, ev) in env_map.iter_mut() {
                            if ev.is_null() {
                                continue;
                            } else if is_non_secret_standard_env_var(ek) {
                                redact_json_value_strings_with_scope(
                                    ev,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            } else {
                                redact_sensitive_json_subtree(ev);
                            }
                        }
                    } else {
                        redact_sensitive_json_subtree(v);
                    }
                } else if k.eq_ignore_ascii_case("headers") {
                    if let serde_json::Value::Object(hdr_map) = v {
                        for (hk, hv) in hdr_map.iter_mut() {
                            if hv.is_null() {
                                continue;
                            } else if is_non_secret_standard_header(hk) {
                                redact_json_value_strings_with_scope(
                                    hv,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            } else {
                                redact_sensitive_json_subtree(hv);
                            }
                        }
                    } else {
                        redact_sensitive_json_subtree(v);
                    }
                } else if k.eq_ignore_ascii_case("access_set") {
                    if let serde_json::Value::Object(inner) = v {
                        for (ik, iv) in inner.iter_mut() {
                            if ik.eq_ignore_ascii_case("value") {
                                redact_sensitive_json_subtree(iv);
                            } else {
                                redact_json_value_strings_with_scope(
                                    iv,
                                    JsonRedactionScope::RuntimeValue,
                                );
                            }
                        }
                    } else {
                        redact_sensitive_json_subtree(v);
                    }
                } else if crate::safety::redact::is_sensitive_subtree_key(k) {
                    redact_sensitive_json_subtree(v);
                } else {
                    redact_json_value_strings_with_scope(v, JsonRedactionScope::RuntimeValue);
                }
            }
        }
        _ => {}
    }
}

fn print_log_text_block(label: &str, text: Option<&str>, full: bool) {
    println!("     {}:", label);
    let Some(text) = text else {
        println!("       <none>");
        return;
    };

    let lines: Vec<&str> = text.lines().collect();
    let show = if full {
        lines.len()
    } else {
        lines.len().min(DEBUG_LOG_PREVIEW_LINES)
    };
    for line in &lines[..show] {
        println!("       {}", line);
    }
    if !full && lines.len() > show {
        println!("       ... ({} more lines)", lines.len() - show);
    }
}

fn session_event_label(kind: &SessionEventType) -> &'static str {
    match kind {
        SessionEventType::SessionStart => "session_start",
        SessionEventType::SessionEnd => "session_end",
        SessionEventType::TaskStart => "task_start",
        SessionEventType::TaskEnd => "task_end",
        SessionEventType::TurnStart => "turn_start",
        SessionEventType::TurnEnd => "turn_end",
        SessionEventType::ContextTrim => "context_trim",
        SessionEventType::ContextCompression => "context_compression",
        SessionEventType::ProcessInventory => "process_inventory",
        SessionEventType::ProcessReconcile => "process_reconcile",
        SessionEventType::ToolCall => "tool_call",
        SessionEventType::ToolValidationFailed => "tool_validation_failed",
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Success => "success",
        Outcome::Partial => "partial",
        Outcome::Failure => "failure",
        Outcome::Abandoned => "abandoned",
    }
}

pub(super) enum TaskOutcomeLogDetail<'a> {
    Typed(super::learning::OutcomeDetail<'a>),
    Raw(Option<&'a str>),
}

impl<'a> From<super::learning::OutcomeDetail<'a>> for TaskOutcomeLogDetail<'a> {
    fn from(detail: super::learning::OutcomeDetail<'a>) -> Self {
        Self::Typed(detail)
    }
}

impl<'a> From<Option<&'a str>> for TaskOutcomeLogDetail<'a> {
    fn from(raw: Option<&'a str>) -> Self {
        Self::Raw(raw)
    }
}

fn pending_outcome_detail_map() -> &'static std::sync::Mutex<std::collections::HashMap<usize, bool>>
{
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<usize, bool>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

impl Agent {
    pub(super) fn record_typed_task_outcome(
        &mut self,
        task_prompt: &str,
        outcome: Outcome,
        detail: super::learning::OutcomeDetail<'_>,
    ) {
        let key = std::sync::Arc::as_ptr(&self.esc_paused) as usize;
        let is_status = matches!(detail, super::learning::OutcomeDetail::Status(_));
        if let Ok(mut map) = pending_outcome_detail_map().lock() {
            map.insert(key, is_status);
        }
        self.record_task_outcome(task_prompt, outcome, detail);
        if let Ok(mut map) = pending_outcome_detail_map().lock() {
            map.remove(&key);
        }
    }
    pub(super) fn log_session_start_event(&self) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        let cwd = crate::tools::workspace_root::current_path()
            .display()
            .to_string();

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::SessionStart,
            task_id: None,
            tool_name: None,
            input: None,
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: None,
            details: Some(json!({
                "cwd": cwd,
                "model": self.config.model,
                "execution_mode": format!("{:?}", self.execution_mode()),
            })),
        });
    }

    pub(super) fn log_process_inventory_event(
        &self,
        stage: &str,
        inventory: crate::process_manager::ProcessInventory,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ProcessInventory,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: Some(stage.to_string()),
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: None,
            details: Some(json!({
                "stage": stage,
                "total": inventory.total,
                "running": inventory.running,
                "starting": inventory.starting,
                "restarting": inventory.restarting,
                "inactive": inventory.inactive,
                "reserved_ports": inventory.reserved_ports,
                "processes": inventory.processes,
            })),
        });
    }

    pub(super) fn log_process_reconcile_event(
        &self,
        stage: &str,
        report: crate::process_manager::ProcessReconcileReport,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ProcessReconcile,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: Some(stage.to_string()),
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: None,
            details: Some(json!({
                "stage": stage,
                "scanned": report.scanned,
                "orphaned_entries": report.orphaned_entries,
                "exited_processes": report.exited_processes,
                "handles_cleared": report.handles_cleared,
                "removed_inactive": report.removed_inactive,
                "reserved_ports": report.reserved_ports,
            })),
        });
    }

    pub(super) fn log_task_start_event(&self, task: &str) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::TaskStart,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: Some(task.to_string()),
            arguments: None,
            result: None,
            success: None,
            duration_ms: None,
            details: Some(json!({
                "message_count": self.messages.len(),
                "memory_entries": self.memory.len(),
                "estimated_tokens": self.memory.total_tokens(),
                "pending_messages": self.pending_messages.len(),
                "context_files": self.file_tracker.context_files.len(),
                "current_step": self.loop_control.current_step(),
                "current_iteration": self.loop_control.current_iteration(),
            })),
        });
    }

    pub(super) fn log_task_outcome_event<'a>(
        &self,
        task_prompt: &str,
        outcome: Outcome,
        detail: impl Into<TaskOutcomeLogDetail<'a>>,
    ) {
        let key = std::sync::Arc::as_ptr(&self.esc_paused) as usize;
        let latched_is_status = pending_outcome_detail_map()
            .lock()
            .ok()
            .and_then(|mut map| map.remove(&key));
        let Some(logger) = &self.session_logger else {
            return;
        };

        let (result_text, is_status_detail) = match detail.into() {
            TaskOutcomeLogDetail::Typed(typed) => (
                Some(typed.text().to_owned()),
                matches!(typed, super::learning::OutcomeDetail::Status(_)),
            ),
            TaskOutcomeLogDetail::Raw(raw) => {
                let status = latched_is_status.unwrap_or_else(|| {
                    self.last_run_failure_mode
                        .as_ref()
                        .is_none_or(|fm| fm.kind.is_nonfailure())
                        && raw.is_none_or(|s| {
                            s.contains("[NO_CHANGES]")
                                || s.contains("[REAL_EDIT]")
                                || s.starts_with("Task interrupted")
                                || s.starts_with("Task cancelled")
                                || s.starts_with("Task terminated")
                        })
                });
                (raw.map(ToOwned::to_owned), status)
            }
        };
        let task_succeeded = matches!(outcome, Outcome::Success)
            || self.is_clean_completed_task_outcome(
                outcome,
                result_text.as_deref(),
                is_status_detail,
            );

        let checkpoint = self.current_checkpoint.as_ref();
        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::TaskEnd,
            task_id: checkpoint.map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: Some(task_prompt.to_string()),
            arguments: None,
            result: result_text,
            success: Some(task_succeeded),
            duration_ms: None,
            details: Some(json!({
                "outcome": outcome_label(outcome),
                "message_count": self.messages.len(),
                "memory_entries": self.memory.len(),
                "estimated_tokens": self.memory.total_tokens(),
                "current_step": self.loop_control.current_step(),
                "current_iteration": self.loop_control.current_iteration(),
                "tool_calls": checkpoint.map(|cp| cp.tool_calls.len()).unwrap_or(0),
                "errors": checkpoint.map(|cp| cp.errors.len()).unwrap_or(0),
            })),
        });
    }

    pub(super) fn log_tool_validation_failure_event(
        &self,
        tool_name: &str,
        arguments: &str,
        error: &str,
        call_id: &str,
        use_native_fc: bool,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ToolValidationFailed,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: Some(tool_name.to_string()),
            input: None,
            arguments: Some(arguments.to_string()),
            result: Some(error.to_string()),
            success: Some(false),
            duration_ms: None,
            details: Some(json!({
                "call_id": call_id,
                "native_function_calling": use_native_fc,
            })),
        });
    }

    pub(super) fn log_turn_start_event(
        &self,
        phase: &str,
        use_last_message: bool,
        request_message_count: usize,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::TurnStart,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: None,
            arguments: None,
            result: None,
            success: None,
            duration_ms: None,
            details: Some(json!({
                "phase": phase,
                "loop_state": self.loop_control.current_state_label(),
                "use_last_message": use_last_message,
                "request_message_count": request_message_count,
                "message_count": self.messages.len(),
                "estimated_message_tokens": self.estimate_messages_tokens(),
                "memory_tokens": self.memory.total_tokens(),
                "context_window": self.memory.context_window(),
                "max_context_tokens": self.max_context_tokens,
                "pending_messages": self.pending_messages.len(),
                "context_files": self.file_tracker.context_files.len(),
                "current_step": self.loop_control.current_step(),
                "current_iteration": self.loop_control.current_iteration(),
            })),
        });
    }

    pub(super) fn log_turn_end_event(
        &self,
        phase: &str,
        use_last_message: bool,
        success: bool,
        duration_ms: u64,
        result: Option<String>,
        details: serde_json::Value,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        let mut details = details;
        if let Some(obj) = details.as_object_mut() {
            obj.insert("phase".to_string(), json!(phase));
            obj.insert(
                "loop_state".to_string(),
                json!(self.loop_control.current_state_label()),
            );
            obj.insert("use_last_message".to_string(), json!(use_last_message));
            obj.insert(
                "current_step".to_string(),
                json!(self.loop_control.current_step()),
            );
            obj.insert(
                "current_iteration".to_string(),
                json!(self.loop_control.current_iteration()),
            );
        }

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::TurnEnd,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: None,
            arguments: None,
            result,
            success: Some(success),
            duration_ms: Some(duration_ms),
            details: Some(details),
        });
    }

    pub(super) fn log_context_trim_event(
        &self,
        before_messages: usize,
        after_messages: usize,
        before_tokens: usize,
        after_tokens: usize,
        removed_messages: usize,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ContextTrim,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: None,
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: None,
            details: Some(json!({
                "loop_state": self.loop_control.current_state_label(),
                "before_messages": before_messages,
                "after_messages": after_messages,
                "before_tokens": before_tokens,
                "after_tokens": after_tokens,
                "removed_messages": removed_messages,
                "max_context_tokens": self.max_context_tokens,
            })),
        });
    }

    /// Hard-compress the history (no summarizer call) and record it as a
    /// compaction event with `strategy` and `reason`.
    pub(super) fn hard_compress_logged(&mut self, strategy: &str, reason: &str) {
        let before_messages = self.messages.len();
        let before_tokens = self.compressor.estimate_tokens(&self.messages);
        self.messages = self
            .compressor
            .hard_compress_with_task(&self.messages, self.current_task_text());
        self.rebase_summary_backoff();
        let after_tokens = self.compressor.estimate_tokens(&self.messages);
        self.log_context_compression_event(ContextCompressionLogDetails {
            strategy,
            success: after_tokens < before_tokens,
            before_messages,
            after_messages: self.messages.len(),
            before_tokens,
            after_tokens,
            threshold: self.compressor.compression_threshold(),
            error: Some(reason),
        });
    }

    /// Record an orchestrated (micro/auto/full) compaction from its metrics.
    pub(super) fn log_compaction_metrics(
        &self,
        strategy: &str,
        metrics: &super::compression::CompressionMetrics,
    ) {
        self.log_context_compression_event(ContextCompressionLogDetails {
            strategy,
            success: metrics.tokens_after < metrics.tokens_before,
            before_messages: metrics.messages_before,
            after_messages: metrics.messages_after,
            before_tokens: metrics.tokens_before,
            after_tokens: metrics.tokens_after,
            threshold: self.compressor.compression_threshold(),
            error: None,
        });
    }

    /// Record one compaction: a `turn_decision` progress event
    /// (`decision = "context_compression"`, the same channel as
    /// `context_trim`, so stream-json and the stderr progress log show it)
    /// and, when a session logger is installed, the session-log entry.
    pub(super) fn log_context_compression_event(&self, details: ContextCompressionLogDetails<'_>) {
        self.emit_progress(super::progress::ProgressEvent::TurnDecision {
            decision: "context_compression".to_string(),
            detail: context_compression_detail(&details),
        });
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ContextCompression,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: None,
            arguments: None,
            result: details.error.map(ToOwned::to_owned),
            success: Some(details.success),
            duration_ms: None,
            details: Some(json!({
                "strategy": details.strategy,
                "loop_state": self.loop_control.current_state_label(),
                "before_messages": details.before_messages,
                "after_messages": details.after_messages,
                "before_tokens": details.before_tokens,
                "after_tokens": details.after_tokens,
                "compression_threshold": details.threshold,
            })),
        });
    }

    pub(super) fn log_session_tool_call_event(
        &self,
        tool_name: &str,
        arguments: &str,
        result: &str,
        success: bool,
        duration_ms: u64,
        truncate_result: bool,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::ToolCall,
            task_id: self
                .current_checkpoint
                .as_ref()
                .map(|cp| cp.task_id.clone()),
            tool_name: Some(tool_name.to_string()),
            input: None,
            arguments: Some(arguments.to_string()),
            result: Some(result.to_string()),
            success: Some(success),
            duration_ms: Some(duration_ms),
            details: Some(json!({
                "checkpoint_result_truncated": truncate_result,
            })),
        });
    }

    pub(super) async fn print_session_debug_log(&self) {
        self.print_session_debug_log_with_options(false).await;
    }

    pub(super) async fn print_session_debug_log_with_options(&self, full: bool) {
        println!();
        println!("  {} Session Debug Log", ">>".bright_cyan());
        let Some(logger) = &self.session_logger else {
            println!("  Session logging is unavailable for this run.");
            println!();
            return;
        };

        println!("  Session: {}", logger.session_id().dimmed());
        println!("  File: {}", logger.path().display().to_string().dimmed());
        if logger.is_persistence_degraded() {
            let detail = logger
                .last_write_error()
                .unwrap_or_else(|| "write/flush failure".to_string());
            println!(
                "  {} session log persistence degraded ({} failed write(s): {detail}) — on-disk log is incomplete",
                "WARNING:".bright_red().bold(),
                logger.write_failures()
            );
        }
        let events = {
            let recent = logger.recent_events(10);
            if recent.is_empty() {
                match SessionLogger::read_recent(logger.path(), 10).await {
                    Ok(disk_events) => disk_events,
                    Err(err) => {
                        println!(
                            "  {} failed to read session log file {}: {err}",
                            "WARNING:".bright_red().bold(),
                            logger.path().display()
                        );
                        Vec::new()
                    }
                }
            } else {
                recent
            }
        };

        if events.is_empty() {
            println!("  No session log events recorded yet.");
        } else {
            if full {
                println!(
                    "  Showing {} recent event(s) with full details",
                    events.len()
                );
            } else {
                println!("  Showing {} recent event(s)", events.len());
            }
            for (index, event) in events.iter().enumerate() {
                let status = match event.success {
                    Some(true) => "success".bright_green(),
                    Some(false) => "failed".bright_red(),
                    None => "n/a".dimmed(),
                };
                println!(
                    "  {}. {} {} at {}",
                    index + 1,
                    session_event_label(&event.event_type).bright_white(),
                    status,
                    event
                        .timestamp
                        .with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                        .dimmed()
                );
                if let Some(task_id) = &event.task_id {
                    println!("     Task ID: {}", task_id.dimmed());
                }
                if let Some(tool_name) = &event.tool_name {
                    println!("     Tool: {}", tool_name);
                }
                if let Some(duration_ms) = event.duration_ms {
                    println!("     Duration: {}ms", duration_ms);
                }
                print_log_text_block("Input", event.input.as_deref(), full);
                print_log_text_block("Args", event.arguments.as_deref(), full);
                print_log_text_block("Result", event.result.as_deref(), full);
                if let Some(details) = &event.details {
                    println!("     Details:");
                    for line in serde_json::to_string_pretty(details)
                        .unwrap_or_else(|_| details.to_string())
                        .lines()
                    {
                        println!("       {}", line);
                    }
                }
            }
        }

        if let Some(inventory) = crate::tools::process::try_process_inventory(5) {
            println!("  Current Managed Processes");
            println!(
                "    total={} running={} starting={} restarting={} inactive={}",
                inventory.total,
                inventory.running,
                inventory.starting,
                inventory.restarting,
                inventory.inactive
            );
            if inventory.reserved_ports.is_empty() {
                println!("    reserved_ports: none");
            } else {
                println!("    reserved_ports: {:?}", inventory.reserved_ports);
            }
            for process in inventory.processes {
                println!(
                    "    - {} {:?} pid={:?} port={:?}",
                    process.id, process.status, process.pid, process.expected_port
                );
            }
        } else {
            println!("  Current Managed Processes");
            println!("    <inventory unavailable>");
        }
        println!();
    }
}

#[cfg(test)]
pub(super) async fn new_test_session_logger(
    session_id: &str,
    dir: PathBuf,
) -> Option<SessionLogger> {
    SessionLogger::new_in(session_id, dir).await
}

impl Drop for Agent {
    fn drop(&mut self) {
        let agent_key = std::sync::Arc::as_ptr(&self.esc_paused) as usize;
        super::context_management::clear_l1_tree_census(agent_key);
        super::session_usage::clear_agent_task_estimated_fallback(agent_key);
        self.lifecycle_stop_agent();
        if let Some(logger) = &self.audit_logger {
            logger.log_session_end();
        }
        if let Some(logger) = &self.session_logger {
            let process_inventory = crate::tools::process::try_process_inventory(5);
            let dropped = logger.write_failures();
            logger.log(SessionLogEvent {
                timestamp: Utc::now(),
                session_id: String::new(),
                event_type: SessionEventType::SessionEnd,
                task_id: self
                    .current_checkpoint
                    .as_ref()
                    .map(|cp| cp.task_id.clone()),
                tool_name: None,
                input: None,
                arguments: None,
                result: None,
                success: Some(dropped == 0),
                duration_ms: None,
                details: Some(json!({
                    "message_count": self.messages.len(),
                    "memory_entries": self.memory.len(),
                    "estimated_tokens": self.memory.total_tokens(),
                    "pending_messages": self.pending_messages.len(),
                    "process_inventory": process_inventory,
                })),
            });
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/agent/session_log/session_log_test.rs"]
mod tests;

#[cfg(test)]
mod task_end_outcome_tests {
    use super::*;
    use crate::agent::learning::OutcomeDetail;

    #[tokio::test]
    async fn task_end_logs_success_false_for_partial_failure_and_true_for_partial_status() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = Agent::new(cfg).await.unwrap();
        agent.session_logger =
            new_test_session_logger("task-end-test", tmp.path().to_path_buf()).await;

        agent.record_typed_task_outcome(
            "fix bug",
            Outcome::Partial,
            OutcomeDetail::Failure("Wall-clock timeout: 600s >= 600s"),
        );
        agent.record_typed_task_outcome(
            "inspect repo",
            Outcome::Partial,
            OutcomeDetail::Status("no file changes [NO_CHANGES]"),
        );
        agent.log_task_outcome_event(
            "budget stop",
            Outcome::Partial,
            OutcomeDetail::Failure("Token budget exhausted: 1000 >= 1000 tokens"),
        );
        agent.record_typed_task_outcome(
            "cancel",
            Outcome::Abandoned,
            OutcomeDetail::Status("Task interrupted by user"),
        );

        let events = agent.session_logger.as_ref().unwrap().recent_events(10);
        let wall_ev = events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("Wall-clock"))
            })
            .expect("wall partial event");
        assert_eq!(wall_ev.success, Some(false));
        assert_eq!(wall_ev.details.as_ref().unwrap()["outcome"], "partial");

        let tok_ev = events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("Token budget"))
            })
            .expect("token partial event");
        assert_eq!(tok_ev.success, Some(false));

        let status_ev = events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("NO_CHANGES"))
            })
            .expect("clean partial status event");
        assert_eq!(status_ev.success, Some(true));

        let cancel_ev = events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("interrupted"))
            })
            .expect("cancelled event");
        assert_eq!(cancel_ev.success, Some(false));

        // Caveated Partial + Status completions (e.g. verification not performed or unverified
        // citations) must log TaskEnd.success == Some(false) without feeding error_learner.
        agent.last_run_failure_mode = Some(crate::agent::failure_mode::FailureMode {
            kind: crate::agent::failure_mode::FailureKind::Success,
            evidence: format!(
                "edited src/lib.rs; {}",
                crate::agent::failure_mode::VERIFICATION_NOT_PERFORMED_NOTE
            ),
            advice: String::new(),
            restored_files: Vec::new(),
        });
        agent.record_typed_task_outcome(
            "edit without verification",
            Outcome::Partial,
            OutcomeDetail::Status(
                "[not clean] [REAL_EDIT] edits landed, but verification NOT PERFORMED",
            ),
        );
        agent.last_run_failure_mode = None;
        agent.record_typed_task_outcome(
            "ungrounded review",
            Outcome::Partial,
            OutcomeDetail::Status(
                "no file changes [NO_CHANGES] some citations could not be verified",
            ),
        );

        let updated_events = agent.session_logger.as_ref().unwrap().recent_events(15);
        let unverified_edit_ev = updated_events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("[not clean] [REAL_EDIT]"))
            })
            .expect("caveated real-edit event");
        assert_eq!(
            unverified_edit_ev.success,
            Some(false),
            "caveated Partial + Status edit must not log TaskEnd.success = true"
        );

        let ungrounded_nochange_ev = updated_events
            .iter()
            .find(|e| {
                e.result
                    .as_deref()
                    .is_some_and(|r| r.contains("some citations could not be verified"))
            })
            .expect("caveated no-change event");
        assert_eq!(
            ungrounded_nochange_ev.success,
            Some(false),
            "caveated NoChange Partial + Status must not log TaskEnd.success = true"
        );
    }

    #[tokio::test]
    async fn session_logger_propagates_flush_try_log_and_read_recent_persistence_failures() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Clean logger flushes durably with `log_write_failed() == false`.
        let clean = SessionLogger::try_new_in("clean-flush", dir.path().to_path_buf())
            .await
            .unwrap();
        clean
            .try_log(SessionLogEvent {
                timestamp: Utc::now(),
                session_id: String::new(),
                event_type: SessionEventType::SessionStart,
                task_id: None,
                tool_name: None,
                input: None,
                arguments: None,
                result: None,
                success: Some(true),
                duration_ms: None,
                details: None,
            })
            .unwrap();
        clean.flush().await.unwrap();
        assert!(!clean.log_write_failed());
        assert!(!clean.is_persistence_degraded());
        assert_eq!(clean.last_write_error(), None);
        assert_eq!(
            SessionLogger::read_recent_strict(clean.path(), 10)
                .await
                .unwrap()
                .len(),
            1
        );

        // 2. Directory creation failure propagates `Err` from `try_new_in`.
        let file_blocker = dir.path().join("not_a_dir");
        std::fs::write(&file_blocker, b"file").unwrap();
        assert!(
            SessionLogger::try_new_in("blocked-dir", file_blocker.join("logs"))
                .await
                .is_err(),
            "try_new_in must propagate create_dir_all failure"
        );

        // 3. Unwritable target JSONL (occupied by a directory) latches `log_write_failed` +
        //    `is_persistence_degraded` + `last_write_error`, and `flush()` + `try_log()` return `Err`!
        let bad_jsonl = dir.path().join("unwritable.jsonl");
        std::fs::create_dir(&bad_jsonl).unwrap();
        let degraded = SessionLogger::try_new_in("unwritable", dir.path().to_path_buf())
            .await
            .unwrap();
        assert!(
            degraded.flush().await.is_err(),
            "flush() on failed session log open must return Err"
        );
        assert!(degraded.log_write_failed());
        assert!(degraded.is_persistence_degraded());
        assert!(degraded.last_write_error().is_some());
        assert!(
            degraded
                .try_log(SessionLogEvent {
                    timestamp: Utc::now(),
                    session_id: String::new(),
                    event_type: SessionEventType::SessionEnd,
                    task_id: None,
                    tool_name: None,
                    input: None,
                    arguments: None,
                    result: None,
                    success: Some(true),
                    duration_ms: None,
                    details: None,
                })
                .is_err(),
            "try_log() must propagate degraded persistence error"
        );
        let end_ev = degraded
            .recent_events(10)
            .into_iter()
            .find(|e| e.event_type == SessionEventType::SessionEnd)
            .unwrap();
        assert_eq!(end_ev.success, Some(false));
        assert_eq!(
            end_ev.details.as_ref().unwrap()["log_write_failed"],
            json!(true)
        );
        assert_eq!(
            end_ev.details.as_ref().unwrap()["persistence_degraded"],
            json!(true)
        );

        // 4. `read_recent` returns `Ok(vec![])` ONLY on genuine `NotFound`, and propagates `Err`
        //    on non-regular files / symlinks (instead of `try_exists().unwrap_or(false)` hiding errors).
        assert!(
            SessionLogger::read_recent(&dir.path().join("missing.jsonl"), 10)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            SessionLogger::read_recent(&bad_jsonl, 10).await.is_err(),
            "read_recent on a directory must fail instead of returning Ok([])"
        );
        #[cfg(unix)]
        {
            let sym_log = dir.path().join("sym.jsonl");
            std::os::unix::fs::symlink(clean.path(), &sym_log).unwrap();
            assert!(
                SessionLogger::read_recent(&sym_log, 10).await.is_err(),
                "read_recent must refuse symlinked session log files"
            );
        }
    }

    #[test]
    fn s2_session_log_redacts_pass_and_passphrase_across_text_and_json_details() {
        let mut ev = SessionLogEvent {
            timestamp: Utc::now(),
            session_id: "s2-test".into(),
            event_type: SessionEventType::ToolCall,
            task_id: None,
            tool_name: Some("shell_exec".into()),
            input: Some("DB_PASS=Sup3rDbPass1 REDIS_PASS=\"RedisSecret[Pass2\"".into()),
            arguments: Some("SMTP_PASS='SmtpSecret3' PASS=BarePassSecret4".into()),
            result: Some(
                "SSH_PASSPHRASE=MySshPassphrase5 PGP_PASSPHRASE=\"PgpPassphrase6\" passphrase: YamlPassphrase7"
                    .into(),
            ),
            success: Some(true),
            duration_ms: Some(1),
            details: Some(json!({
                "DB_PASS": "ObjDbPass8",
                "PASS": "ObjBarePass9",
                "SSH_PASSPHRASE": "ObjSshPassphrase10",
                "passphrase": "ObjPassphrase11",
                "argv": ["app", "--db-pass", "ArgvDbPass12", "--ssh-passphrase", "ArgvSshPass13"]
            })),
        };
        redact_session_log_event(&mut ev);
        let dumped = serde_json::to_string(&ev).unwrap();
        for leak in [
            "Sup3rDbPass1",
            "RedisSecret[Pass2",
            "SmtpSecret3",
            "BarePassSecret4",
            "MySshPassphrase5",
            "PgpPassphrase6",
            "YamlPassphrase7",
            "ObjDbPass8",
            "ObjBarePass9",
            "ObjSshPassphrase10",
            "ObjPassphrase11",
            "ArgvDbPass12",
            "ArgvSshPass13",
        ] {
            assert!(
                !dumped.contains(leak),
                "session_log leaked `{leak}` in: {dumped}"
            );
        }
    }

    #[test]
    fn session_log_redacts_nested_objects_arrays_numbers_and_bools_under_sensitive_keys_while_preserving_diagnostics(
    ) {
        let mut ev = SessionLogEvent {
            timestamp: Utc::now(),
            session_id: "nested-sensitive-json-test".into(),
            event_type: SessionEventType::TurnEnd,
            task_id: None,
            tool_name: Some("http_request".into()),
            input: None,
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: Some(12),
            details: Some(json!({
                "password": 123456,
                "secret": true,
                "api_key": ["KeyElemOne", 778899],
                "access_token": {"raw": "AccessTokVal", "rotations": [111, 222]},
                "credentials": {
                    "pin": 9876,
                    "items": ["abc", "def"],
                    "nested": {"active": true, "backup_code": 543210}
                },
                "authorization": {"scheme": "Bearer", "token_part": "AuthSubVal"},
                "db_pass": 654321,
                // Benign diagnostic & word-boundary keys must NOT be over-redacted:
                "token_count": 42,
                "prompt_tokens": 512,
                "completion_tokens": 128,
                "total_tokens": 640,
                "max_tokens": 4096,
                "token_budget": 16384,
                "estimated_tokens": 900,
                "bypass": "enabled",
                "compass": "north",
                "nested_list": [
                    {"client_secret": {"id": 333, "vals": ["sec_a"]}},
                    {"bypass": "still_enabled"}
                ]
            })),
        };

        redact_session_log_event(&mut ev);
        let details = ev.details.expect("details present");

        assert_eq!(details["password"], json!("[REDACTED]"));
        assert_eq!(details["secret"], json!("[REDACTED]"));
        assert_eq!(details["api_key"], json!(["[REDACTED]", "[REDACTED]"]));
        assert_eq!(
            details["access_token"],
            json!({"raw": "[REDACTED]", "rotations": ["[REDACTED]", "[REDACTED]"]})
        );
        assert_eq!(
            details["credentials"],
            json!({
                "pin": "[REDACTED]",
                "items": ["[REDACTED]", "[REDACTED]"],
                "nested": {"active": "[REDACTED]", "backup_code": "[REDACTED]"}
            })
        );
        assert_eq!(
            details["authorization"],
            json!({"scheme": "[REDACTED]", "token_part": "[REDACTED]"})
        );
        assert_eq!(details["db_pass"], json!("[REDACTED]"));
        assert_eq!(
            details["nested_list"][0]["client_secret"],
            json!({"id": "[REDACTED]", "vals": ["[REDACTED]"]})
        );

        // Verify diagnostic metrics and `bypass` / `compass` stay completely intact.
        assert_eq!(details["token_count"], json!(42));
        assert_eq!(details["prompt_tokens"], json!(512));
        assert_eq!(details["completion_tokens"], json!(128));
        assert_eq!(details["total_tokens"], json!(640));
        assert_eq!(details["max_tokens"], json!(4096));
        assert_eq!(details["token_budget"], json!(16384));
        assert_eq!(details["estimated_tokens"], json!(900));
        assert_eq!(details["bypass"], json!("enabled"));
        assert_eq!(details["compass"], json!("north"));
        assert_eq!(details["nested_list"][1]["bypass"], json!("still_enabled"));
    }

    #[test]
    fn p1_6_session_log_preserves_json_schema_definitions_while_redacting_runtime_secrets() {
        use crate::safety::redact::schema_types_are_replayable;
        use crate::tools::http::HttpRequest;
        use crate::tools::shell_exec::ShellExec;
        use crate::tools::Tool;

        let tools = json!([
            {"type": "function", "function": {"name": ShellExec.name(), "description": ShellExec.description(), "parameters": ShellExec.schema()}},
            {"type": "function", "function": {"name": HttpRequest.name(), "description": HttpRequest.description(), "parameters": HttpRequest.schema()}}
        ]);
        let expected_tools = serde_json::to_string(&tools).unwrap();

        let mut ev = SessionLogEvent {
            timestamp: Utc::now(),
            session_id: "p1-6-schema-test".into(),
            event_type: SessionEventType::ToolCall,
            task_id: None,
            tool_name: Some("shell_exec".into()),
            input: None,
            arguments: None,
            result: None,
            success: Some(true),
            duration_ms: Some(5),
            details: Some(json!({
                "tools": tools,
                "api_key": "sk-live-SessionLogSecretKey1234567890",
                "env": {"AWS_SECRET_ACCESS_KEY": "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"},
                "headers": {"Authorization": "Bearer SessionLogBearerSecret999"}
            })),
        };

        redact_session_log_event(&mut ev);
        let details = ev.details.unwrap();
        assert!(schema_types_are_replayable(&details["tools"]));
        assert_eq!(
            serde_json::to_string(&details["tools"]).unwrap(),
            expected_tools
        );
        let dumped = details.to_string();
        assert!(!dumped.contains("sk-live-SessionLogSecretKey1234567890"));
        assert!(!dumped.contains("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"));
        assert!(!dumped.contains("SessionLogBearerSecret999"));
    }
}
