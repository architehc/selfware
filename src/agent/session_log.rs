use anyhow::Result;
use chrono::{DateTime, Utc};
use colored::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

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
    if pid == my_pid || pid_is_alive(pid) {
        return false;
    }
    true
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

pub struct SessionLogger {
    tx: mpsc::UnboundedSender<SessionLogEvent>,
    session_id: String,
    path: PathBuf,
    recent: Arc<Mutex<VecDeque<SessionLogEvent>>>,
    dropped_events: Arc<AtomicUsize>,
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

            tokio::fs::create_dir_all(&dir).await.unwrap_or_else(|e| {
                warn!("Failed to create session log directory {:?}: {}", dir, e);
            });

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

    async fn new_in(session_id: &str, dir: PathBuf) -> Option<Self> {
        tokio::fs::create_dir_all(&dir).await.ok()?;

        let path = dir.join(format!("{}.jsonl", session_id));
        let (tx, rx) = mpsc::unbounded_channel();
        let recent = Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_EVENT_LIMIT)));
        let dropped_events = Arc::new(AtomicUsize::new(0));

        let writer_path = path.clone();
        let writer_recent = Arc::clone(&recent);
        let writer_dropped = Arc::clone(&dropped_events);
        tokio::spawn(async move {
            Self::writer_loop(rx, writer_path, writer_recent, writer_dropped).await;
        });

        info!("Session execution logging enabled at {:?}", path);

        Some(Self {
            tx,
            session_id: session_id.to_string(),
            path,
            recent,
            dropped_events,
        })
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

    /// Read recent events from a session log file.
    pub async fn read_recent(path: &Path, limit: usize) -> Result<Vec<SessionLogEvent>> {
        if !tokio::fs::try_exists(path).await.unwrap_or(false) {
            return Ok(Vec::new());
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
                Err(e) => warn!("Skipping malformed session log line in {:?}: {}", path, e),
            }
        }

        Ok(events)
    }

    pub fn log(&self, mut event: SessionLogEvent) {
        event.session_id = self.session_id.clone();
        // Every SessionLogEvent flows through here before it's kept in the
        // in-memory `recent` ring buffer (printed verbatim by
        // print_session_debug_log) and before it's persisted to the on-disk
        // JSONL file -- redact once, here, rather than relying on every
        // call site that builds a SessionLogEvent to remember to do it. A
        // tool `result` (e.g. reading a .env file, or a subprocess echoing
        // an Authorization header) would otherwise be persisted raw.
        redact_session_log_event(&mut event);
        let prior_failures = self.write_failures();
        apply_dropped_events_to_session_end(&mut event, prior_failures);
        if let Ok(mut recent) = self.recent.lock() {
            if recent.len() == RECENT_EVENT_LIMIT {
                recent.pop_front();
            }
            recent.push_back(event.clone());
        }
        if self.tx.send(event).is_err() {
            let total_dropped = self.dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
            mark_recent_session_end_failed(&self.recent, total_dropped);
        }
    }

    async fn writer_loop(
        mut rx: mpsc::UnboundedReceiver<SessionLogEvent>,
        path: PathBuf,
        recent: Arc<Mutex<VecDeque<SessionLogEvent>>>,
        dropped_events: Arc<AtomicUsize>,
    ) {
        use tokio::io::AsyncWriteExt;

        let mut open_options = tokio::fs::OpenOptions::new();
        open_options.create(true).append(true);
        #[cfg(unix)]
        open_options.mode(0o600);

        let mut file = match open_options.open(&path).await {
            Ok(file) => file,
            Err(e) => {
                warn!("Failed to open session log {:?}: {}", path, e);
                rx.close();
                let mut total_dropped = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                while rx.recv().await.is_some() {
                    total_dropped = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                }
                mark_recent_session_end_failed(&recent, total_dropped);
                return;
            }
        };

        while let Some(mut event) = rx.recv().await {
            if event.event_type == SessionEventType::SessionEnd {
                if let Err(e) = file.flush().await {
                    warn!(
                        "Failed to flush session log {:?} before SessionEnd: {}",
                        path, e
                    );
                    dropped_events.fetch_add(1, Ordering::SeqCst);
                }
                let dropped = dropped_events.load(Ordering::SeqCst);
                if dropped > 0 {
                    apply_dropped_events_to_session_end(&mut event, dropped);
                    mark_recent_session_end_failed(&recent, dropped);
                }
            }
            let is_session_end = event.event_type == SessionEventType::SessionEnd;
            match serde_json::to_vec(&event) {
                Ok(mut line) => {
                    line.push(b'\n');
                    if let Err(e) = file.write_all(&line).await {
                        warn!("Failed to write session log event to {:?}: {}", path, e);
                        let total = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                        mark_recent_session_end_failed(&recent, total);
                    } else if is_session_end {
                        if let Err(e) = file.flush().await {
                            warn!(
                                "Failed to flush session log {:?} after SessionEnd: {}",
                                path, e
                            );
                            let total = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                            mark_recent_session_end_failed(&recent, total);
                        }
                    }
                }
                Err(e) => {
                    warn!("Failed to serialize session log event: {}", e);
                    let total = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
                    mark_recent_session_end_failed(&recent, total);
                }
            }
        }

        if let Err(e) = file.flush().await {
            warn!("Failed to flush session log {:?} on shutdown: {}", path, e);
            let total = dropped_events.fetch_add(1, Ordering::SeqCst) + 1;
            mark_recent_session_end_failed(&recent, total);
        }

        debug!("Session log writer exited for {:?}", path);
    }
}

fn apply_dropped_events_to_session_end(event: &mut SessionLogEvent, dropped: usize) {
    if event.event_type != SessionEventType::SessionEnd || dropped == 0 {
        return;
    }
    event.success = Some(false);
    match event.details.as_mut() {
        Some(serde_json::Value::Object(map)) => {
            map.insert("dropped_log_events".to_string(), json!(dropped));
        }
        Some(existing) => {
            let prev = existing.take();
            event.details = Some(json!({
                "previous_details": prev,
                "dropped_log_events": dropped,
            }));
        }
        None => {
            event.details = Some(json!({
                "dropped_log_events": dropped,
            }));
        }
    }
}

fn mark_recent_session_end_failed(recent: &Arc<Mutex<VecDeque<SessionLogEvent>>>, dropped: usize) {
    if dropped == 0 {
        return;
    }
    if let Ok(mut guard) = recent.lock() {
        for ev in guard.iter_mut().rev() {
            if ev.event_type == SessionEventType::SessionEnd {
                apply_dropped_events_to_session_end(ev, dropped);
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

/// Recursively redact every string leaf in a JSON value in place.
fn redact_json_value_strings(value: &mut serde_json::Value) {
    use crate::observability::telemetry::redact_secrets;

    match value {
        serde_json::Value::String(s) => *s = redact_secrets(s),
        serde_json::Value::Array(arr) => {
            for v in arr {
                redact_json_value_strings(v);
            }
        }
        serde_json::Value::Object(obj) => {
            for v in obj.values_mut() {
                redact_json_value_strings(v);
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

impl Agent {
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

    pub(super) fn log_task_outcome_event(
        &self,
        task_prompt: &str,
        outcome: Outcome,
        error: Option<&str>,
    ) {
        let Some(logger) = &self.session_logger else {
            return;
        };

        let checkpoint = self.current_checkpoint.as_ref();
        logger.log(SessionLogEvent {
            timestamp: Utc::now(),
            session_id: String::new(),
            event_type: SessionEventType::TaskEnd,
            task_id: checkpoint.map(|cp| cp.task_id.clone()),
            tool_name: None,
            input: Some(task_prompt.to_string()),
            arguments: None,
            result: error.map(ToOwned::to_owned),
            success: Some(outcome.is_positive()),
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
        let events = {
            let recent = logger.recent_events(10);
            if recent.is_empty() {
                SessionLogger::read_recent(logger.path(), 10)
                    .await
                    .unwrap_or_default()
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
