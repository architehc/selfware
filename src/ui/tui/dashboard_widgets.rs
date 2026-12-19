//! Dashboard Widgets for Selfware TUI
//!
//! Specialized widgets for the dashboard layout including status bar,
//! garden health, active tools, and log display.

use super::TuiPalette;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Gauge, List, ListItem, Paragraph},
    Frame,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Events sent from the agent to update the TUI dashboard
#[derive(Debug, Clone)]
pub enum TuiEvent {
    /// Agent started processing
    AgentStarted,
    /// Agent completed successfully
    AgentCompleted { message: String },
    /// Agent completed with a non-clean caveat (exit 0, not verified clean)
    AgentCompletedWithCaveat { message: String, caveat: String },
    /// Agent encountered an error
    AgentError { message: String },
    /// Tool execution started
    ToolStarted { name: String },
    /// Tool execution completed
    ToolCompleted {
        name: String,
        success: bool,
        duration_ms: u64,
    },
    /// Token usage update
    TokenUsage {
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    /// Complete provider-reported token usage update carrying explicit `total_tokens`
    TokenUsageWithTotal {
        prompt_tokens: u64,
        completion_tokens: u64,
        total_tokens: u64,
    },
    /// Token usage update containing omitted, partial, or fallback-estimated counts
    TokenUsageIncomplete {
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    /// Status message update
    StatusUpdate { message: String },
    /// Garden health update (from code analysis or other metrics)
    GardenHealthUpdate { health: f64 },
    /// Log message
    Log { level: LogLevel, message: String },
    /// Streaming content chunk from the assistant
    AssistantDelta { text: String },
    /// Streaming reasoning/thinking chunk
    ThinkingDelta { text: String },
    /// Reasoning phase finished
    ThinkingEnd,
    /// Tool execution progress update
    ToolProgress { name: String, status: String },
    /// Loading spinner started
    SpinnerStart { message: String },
    /// Loading spinner message changed
    SpinnerUpdate { message: String },
    /// Loading spinner finished
    SpinnerStop,
    /// User queued a message during generation
    InputQueued { message: String, position: usize },
    /// Permission requested for tool execution
    PermissionRequested {
        prompt: crate::safety::confirm_view::PermissionPrompt,
    },
    /// Active permission modal dismissed (e.g., settled via Device Mesh or timed out)
    PermissionDismissed,
    /// Mode change requested (e.g., user selected "Yolo" from permission prompt)
    ModeChangeRequested { mode: crate::config::ExecutionMode },
    /// End-of-task outcome: the failure-mode banner line and the run
    /// summary (the CLI prints the same after a task; the TUI showed
    /// nothing).
    RunOutcome { summary: String },
}

/// Coordinator status for UI display
#[derive(Debug, Clone, Default)]
pub struct CoordinatorUiStatus {
    /// Whether coordinator mode is active
    pub is_active: bool,
    /// Current workflow phase
    pub current_phase: String,
    /// Number of active workers
    pub active_workers: usize,
    /// Total workers
    pub total_workers: usize,
    /// Task ID
    pub task_id: Option<String>,
}

/// Dashboard state containing all widget data
#[derive(Debug, Clone)]
pub struct DashboardState {
    /// Model name being used
    pub model: String,
    /// Total tokens used in session
    pub tokens_used: u64,
    /// Session start time
    pub session_start: Instant,
    /// Garden health percentage (0.0 - 1.0): share of scanned files changed
    /// in the last 90 days. Meaningful only when `garden_health_measured`.
    pub garden_health: f64,
    /// Whether `garden_health` came from a scan (a `GardenHealthUpdate`).
    /// Until then the panel says "not measured" instead of a default 100%.
    pub garden_health_measured: bool,
    /// Active tools currently running
    pub active_tools: Vec<ActiveTool>,
    /// Cumulative completed tool calls in this session
    pub tool_calls: usize,
    /// Recent log entries
    pub logs: Vec<LogEntry>,
    /// Whether the agent is connected
    pub connected: bool,
    /// Current status message
    pub status_message: String,
    /// Current tool-approval execution mode (`Normal`, `AutoEdit`, `Yolo`, `Daemon`)
    pub execution_mode: crate::config::ExecutionMode,
    /// Measured process RSS in MiB (0 until first sample)
    pub process_rss_mb: u64,
    /// Measured system RAM usage percentage (0..=100)
    pub system_mem_pct: u8,
    /// Measured system RAM used in GiB
    pub system_mem_used_gb: f64,
    /// Measured system RAM total in GiB
    pub system_mem_total_gb: f64,
    /// Number of queued operator messages waiting to be injected
    pub queued_count: usize,
    /// Whether container sandbox isolation is enabled
    pub sandbox_enabled: bool,
    /// Last observed agent activity timestamp (for stall / unstuck hints)
    pub last_activity: Instant,
    /// Coordinator mode status
    pub coordinator_status: CoordinatorUiStatus,
    /// Animation tick counter for the Phi Fox companion in the dashboard
    pub fox_tick: usize,
    /// Scroll offset in the Logs / Terminal pane (0 = newest at top)
    pub log_scroll: usize,
    /// Last rendered inner viewport height of the Logs / Terminal pane (used to clamp scroll)
    pub log_viewport_height: usize,
    /// Measured available disk space in GiB on the workspace filesystem
    pub disk_free_gb: f64,
    /// Tick counter for periodic disk free space re-sampling in `refresh_memory_stats`
    pub mem_refresh_ticks: u64,
    /// Whether TUI mouse capture is enabled (`true` = UI pane clicking/scrolling,
    /// `false` = native terminal mouse text selection & drag-copy via `Ctrl+M` / `/mouse`).
    pub mouse_capture_enabled: bool,
}

impl Default for DashboardState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            model: "Unknown".to_string(),
            tokens_used: 0,
            session_start: now,
            garden_health: 1.0,
            garden_health_measured: false,
            active_tools: Vec::new(),
            tool_calls: 0,
            logs: Vec::new(),
            // Not connected until the model actually responds — set true on the
            // first response bytes/completion, false on an agent error.
            connected: false,
            status_message: "Ready".to_string(),
            execution_mode: crate::config::ExecutionMode::Yolo,
            process_rss_mb: 0,
            system_mem_pct: 0,
            system_mem_used_gb: 0.0,
            system_mem_total_gb: 0.0,
            queued_count: 0,
            sandbox_enabled: false,
            last_activity: now,
            coordinator_status: CoordinatorUiStatus::default(),
            fox_tick: 0,
            log_scroll: 0,
            log_viewport_height: 1,
            disk_free_gb: 0.0,
            mem_refresh_ticks: 0,
            mouse_capture_enabled: true,
        }
    }
}

impl DashboardState {
    /// Format all session logs as clean text (without TUI borders) for clipboard copy or export.
    pub fn format_logs_text(&self) -> String {
        if self.logs.is_empty() {
            return String::from("(No session logs recorded yet)");
        }
        self.logs
            .iter()
            .map(|entry| {
                let level_label = match entry.level {
                    LogLevel::Info => "INFO",
                    LogLevel::Success => "OK",
                    LogLevel::Warning => "WARN",
                    LogLevel::Error => "ERR",
                    LogLevel::Debug => "DBG",
                };
                format!("[{}] [{}] {}", entry.timestamp, level_label, entry.message)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Maximum valid `log_scroll` offset for a viewport of `max_logs` rows so the
    /// Logs / Terminal pane never scrolls past the oldest full page into blank space.
    pub fn max_log_scroll(&self, max_logs: usize) -> usize {
        self.logs.len().saturating_sub(max_logs.max(1))
    }

    /// Scroll logs UP toward newest entries at the top (`Up` / `k` / wheel-up).
    /// Because logs render newest-at-top (`.rev().skip(offset)`), moving up
    /// decrements `log_scroll` back toward `0`.
    pub fn scroll_logs_up(&mut self, amount: usize) {
        if self.logs.is_empty() {
            self.log_scroll = 0;
            return;
        }
        let max_scroll = self.max_log_scroll(self.log_viewport_height);
        let clamped = self.log_scroll.min(max_scroll);
        self.log_scroll = clamped.saturating_sub(amount.max(1));
    }

    /// Scroll logs DOWN to reveal older entries below the fold (`Down` / `j` / wheel-down).
    /// Increments `log_scroll`, clamped by `max_log_scroll(log_viewport_height)`.
    pub fn scroll_logs_down(&mut self, amount: usize) {
        if self.logs.is_empty() {
            self.log_scroll = 0;
            return;
        }
        let max_scroll = self.max_log_scroll(self.log_viewport_height);
        self.log_scroll = (self.log_scroll + amount.max(1)).min(max_scroll);
    }

    /// Sample current process + local `llama-server` RSS, system RAM footprint, and
    /// live available disk space.
    pub fn refresh_memory_stats(&mut self) {
        use sysinfo::{
            MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System,
        };
        let pid = Pid::from_u32(std::process::id());
        let mut sys = System::new_with_specifics(
            RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
        );
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        let (cg_total, cg_free, cg_rss) = sys
            .cgroup_limits()
            .map(|cg| (cg.total_memory, cg.free_memory, cg.rss))
            .unwrap_or((0, 0, 0));
        let (total_mb, avail_mb, mem_measured) = crate::engine::clamp_memory_to_cgroup(
            sys.total_memory(),
            sys.available_memory(),
            sys.used_memory(),
            cg_total,
            cg_free,
            cg_rss,
        );
        if mem_measured && total_mb > 0 {
            let used_mb = total_mb.saturating_sub(avail_mb);
            self.system_mem_total_gb = total_mb as f64 / 1024.0;
            self.system_mem_used_gb = used_mb as f64 / 1024.0;
            self.system_mem_pct = ((used_mb as f64 / total_mb as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8;
        } else {
            self.system_mem_total_gb = 0.0;
            self.system_mem_used_gb = 0.0;
            self.system_mem_pct = 0;
        }
        let mem_snap = crate::boot::model::measure_memory_snapshot();
        if mem_snap.combined_rss_mb > 0 {
            self.process_rss_mb = mem_snap.combined_rss_mb;
        } else if let Some(proc_info) = sys.process(pid) {
            self.process_rss_mb = proc_info.memory() / (1024 * 1024);
        }
        if self.disk_free_gb <= 0.0 || self.mem_refresh_ticks.is_multiple_of(5) {
            let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
            let (free_mb, measured) = crate::boot::detect_available_disk_measured(&cwd);
            if measured {
                self.disk_free_gb = free_mb as f64 / 1024.0;
            }
        }
        self.mem_refresh_ticks = self.mem_refresh_ticks.wrapping_add(1);
    }

    /// Create a new dashboard state with the given model
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_string(),
            ..Default::default()
        }
    }

    /// Get elapsed session time
    pub fn elapsed(&self) -> Duration {
        self.session_start.elapsed()
    }

    /// Format elapsed time as HH:MM:SS
    pub fn elapsed_formatted(&self) -> String {
        let secs = self.elapsed().as_secs();
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        let secs = secs % 60;
        format!("{:02}:{:02}:{:02}", hours, mins, secs)
    }

    /// Add a log entry (sanitized for single-line TUI display without raw ANSI/tabs/VS-16).
    pub fn log(&mut self, level: LogLevel, message: &str) {
        self.logs.push(LogEntry {
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            level,
            message: crate::ui::components::tui_safe_text(message),
        });
        // Keep only last 100 logs
        if self.logs.len() > 100 {
            self.logs.remove(0);
        }
    }

    /// Start tracking an active tool
    pub fn tool_start(&mut self, name: &str) {
        self.active_tools.push(ActiveTool {
            name: name.to_string(),
            progress: 0.0,
            started: Instant::now(),
        });
    }

    /// Update tool progress
    pub fn tool_progress(&mut self, name: &str, progress: f64) {
        if let Some(tool) = self.active_tools.iter_mut().find(|t| t.name == name) {
            tool.progress = progress.clamp(0.0, 1.0);
        }
    }

    /// Complete and remove a tool
    pub fn tool_complete(&mut self, name: &str) {
        self.active_tools.retain(|t| t.name != name);
    }

    /// Process a TUI event and update state accordingly
    pub fn process_event(&mut self, event: TuiEvent) {
        self.last_activity = Instant::now();
        match event {
            TuiEvent::AgentStarted => {
                self.status_message = "Agent working...".to_string();
                self.log(LogLevel::Info, "Agent started processing");
            }
            TuiEvent::AgentCompleted { message } => {
                self.connected = true;
                self.active_tools.clear();
                self.status_message = "Ready".to_string();
                self.log(LogLevel::Success, &format!("Completed: {}", message));
            }
            TuiEvent::AgentCompletedWithCaveat { message, caveat } => {
                self.connected = true;
                self.active_tools.clear();
                self.status_message = "Ready (caveated)".to_string();
                self.log(
                    LogLevel::Warning,
                    &format!("Completed with caveat ({}): {}", caveat, message),
                );
            }
            TuiEvent::AgentError { message } => {
                self.connected = false;
                self.active_tools.clear();
                self.status_message = format!("Error: {}", truncate_for_display(&message, 30));
                self.log(LogLevel::Error, &message);
            }
            TuiEvent::ToolStarted { name } => {
                self.tool_start(&name);
                self.status_message = format!("Running: {}", name);
            }
            TuiEvent::ToolCompleted {
                name,
                success,
                duration_ms,
            } => {
                self.tool_complete(&name);
                self.tool_calls = self.tool_calls.saturating_add(1);
                if success {
                    self.log(
                        LogLevel::Success,
                        &format!("{} completed ({}ms)", name, duration_ms),
                    );
                } else {
                    self.log(
                        LogLevel::Warning,
                        &format!("{} failed ({}ms)", name, duration_ms),
                    );
                }
            }
            TuiEvent::TokenUsage {
                prompt_tokens,
                completion_tokens,
            } => {
                // Token usage came back from the model — we're demonstrably connected.
                self.connected = true;
                // Honest total: prompt tokens are real billed usage too, not noise.
                self.tokens_used += prompt_tokens + completion_tokens;
                self.log(
                    LogLevel::Debug,
                    &format!(
                        "+{} tokens ({} prompt + {} completion)",
                        prompt_tokens + completion_tokens,
                        prompt_tokens,
                        completion_tokens
                    ),
                );
            }
            TuiEvent::TokenUsageWithTotal {
                prompt_tokens,
                completion_tokens,
                total_tokens,
            } => {
                self.connected = true;
                let effective_total =
                    total_tokens.max(prompt_tokens.saturating_add(completion_tokens));
                self.tokens_used += effective_total;
                self.log(
                    LogLevel::Debug,
                    &format!(
                        "+{} tokens ({} prompt + {} completion)",
                        effective_total, prompt_tokens, completion_tokens
                    ),
                );
            }
            TuiEvent::TokenUsageIncomplete {
                prompt_tokens,
                completion_tokens,
            } => {
                self.connected = true;
                self.tokens_used += prompt_tokens + completion_tokens;
                self.log(
                    LogLevel::Debug,
                    &format!(
                        "+~{} tokens ({} prompt + {} completion, incomplete/estimated)",
                        prompt_tokens + completion_tokens,
                        prompt_tokens,
                        completion_tokens
                    ),
                );
            }
            TuiEvent::StatusUpdate { message } => {
                self.status_message = message.clone();
                self.log(LogLevel::Info, &message);
            }
            TuiEvent::GardenHealthUpdate { health } => {
                self.garden_health = health.clamp(0.0, 1.0);
                self.garden_health_measured = true;
            }
            TuiEvent::Log { level, message } => {
                self.log(level, &message);
            }
            TuiEvent::AssistantDelta { text } => {
                self.connected = true;
                tracing::debug!("Assistant delta: {} chars", text.len());
            }
            TuiEvent::ThinkingDelta { text } => {
                self.connected = true;
                tracing::debug!("Thinking delta: {} chars", text.len());
            }
            TuiEvent::ThinkingEnd => {
                tracing::debug!("Thinking ended");
            }
            TuiEvent::ToolProgress { name, status } => {
                self.status_message = format!("{}: {}", name, status);
            }
            TuiEvent::SpinnerStart { message } => {
                self.status_message = message;
            }
            TuiEvent::SpinnerUpdate { message } => {
                self.status_message = message;
            }
            TuiEvent::SpinnerStop => {
                self.status_message = "Ready".to_string();
            }
            TuiEvent::InputQueued { message, position } => {
                self.log(
                    LogLevel::Info,
                    &format!("Queued ({}): {}", position, message),
                );
            }
            TuiEvent::PermissionRequested { prompt } => {
                self.status_message = format!("Permission needed: {}", prompt.tool_name);
                self.log(
                    LogLevel::Warning,
                    &format!("Permission requested: {}", prompt.summary()),
                );
            }
            TuiEvent::PermissionDismissed => {
                if self.status_message.starts_with("Permission needed:") {
                    self.status_message = "Running...".to_string();
                }
            }
            TuiEvent::RunOutcome { summary } => {
                self.active_tools.clear();
                let level = if summary.starts_with('✅') {
                    self.status_message = "Ready".to_string();
                    LogLevel::Success
                } else {
                    if let Some(first_line) = summary.lines().find(|l| !l.trim().is_empty()) {
                        self.status_message = truncate_for_display(first_line.trim(), 48);
                    }
                    LogLevel::Warning
                };
                for line in summary.lines().filter(|l| !l.trim().is_empty()) {
                    self.log(level, line);
                }
            }
            TuiEvent::ModeChangeRequested { mode } => {
                self.execution_mode = mode;
                self.status_message = format!("Mode: {}", mode);
                let level = match mode {
                    crate::config::ExecutionMode::Yolo | crate::config::ExecutionMode::Daemon => {
                        LogLevel::Warning
                    }
                    _ => LogLevel::Info,
                };
                self.log(level, &format!("Execution mode: {}", mode.description()));
            }
        }
    }
}

fn truncate_for_display(input: &str, max_chars: usize) -> String {
    let safe = crate::ui::components::tui_safe_text(input);
    crate::ui::components::truncate_to_display_width(&safe, max_chars)
}

/// Thread-safe wrapper for DashboardState
pub type SharedDashboardState = Arc<Mutex<DashboardState>>;

/// An active tool being tracked
#[derive(Debug, Clone)]
pub struct ActiveTool {
    /// Tool name
    pub name: String,
    /// Progress (0.0 - 1.0)
    pub progress: f64,
    /// When the tool started
    pub started: Instant,
}

impl ActiveTool {
    /// Get elapsed time for this tool
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

/// Log entry
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Timestamp string
    pub timestamp: String,
    /// Log level
    pub level: LogLevel,
    /// Message
    pub message: String,
}

/// Log levels
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Success,
    Warning,
    Error,
    Debug,
}

impl LogLevel {
    /// Get icon for this level
    pub fn icon(&self) -> &'static str {
        match self {
            LogLevel::Info => "ℹ",
            LogLevel::Success => "✓",
            LogLevel::Warning => "⚠",
            LogLevel::Error => "✗",
            LogLevel::Debug => "◇",
        }
    }

    /// Render-boundary icon respecting `--ascii` and Linux `Noto Color Emoji` cell widths.
    pub(crate) fn render_icon(&self) -> &'static str {
        if crate::ui::style::is_ascii_mode() {
            return match self {
                LogLevel::Info => "i",
                LogLevel::Success => "+",
                LogLevel::Warning => "!",
                LogLevel::Error => "x",
                LogLevel::Debug => ".",
            };
        }
        match self {
            LogLevel::Info => "ℹ",
            LogLevel::Success => "✓",
            // Avoid U+26A0 (`⚠`), which Linux Fontconfig often maps to 2-col Noto Color Emoji
            // while Ratatui measures 1 col.
            LogLevel::Warning => "▲",
            LogLevel::Error => "✗",
            LogLevel::Debug => "◇",
        }
    }

    /// Get style for this level
    pub fn style(&self) -> Style {
        match self {
            LogLevel::Info => TuiPalette::muted_style(),
            LogLevel::Success => TuiPalette::success_style(),
            LogLevel::Warning => TuiPalette::warning_style(),
            LogLevel::Error => TuiPalette::error_style(),
            LogLevel::Debug => Style::default().fg(TuiPalette::SAGE),
        }
    }
}

/// Render the status bar widget
pub fn render_status_bar(frame: &mut Frame, area: Rect, state: &DashboardState) {
    let ascii = crate::ui::style::is_ascii_mode();
    let connection_icon = if ascii {
        if state.connected {
            "*"
        } else {
            "o"
        }
    } else if state.connected {
        "●"
    } else {
        "○"
    };
    let connection_style = if state.connected {
        TuiPalette::success_style()
    } else {
        TuiPalette::error_style()
    };

    // Format tokens with K suffix for large numbers
    let tokens_display = if state.tokens_used >= 1000 {
        format!("{}K", state.tokens_used / 1000)
    } else {
        state.tokens_used.to_string()
    };

    // Build coordinator indicator if active
    let coordinator_spans = if state.coordinator_status.is_active {
        let phase = crate::ui::components::tui_safe_text(&state.coordinator_status.current_phase);
        let workers = format!("{} workers", state.coordinator_status.active_workers);
        vec![
            Span::styled(" │ ", TuiPalette::muted_style()),
            Span::styled(
                if ascii { "[C] " } else { "👑 " },
                Style::default().fg(TuiPalette::AMBER),
            ),
            Span::styled(
                format!("Coordinator [{} | {}]", phase, workers),
                Style::default()
                    .fg(TuiPalette::AMBER)
                    .add_modifier(Modifier::BOLD),
            ),
        ]
    } else {
        vec![]
    };

    let (mode_badge, mode_style) = match state.execution_mode {
        crate::config::ExecutionMode::Normal => (
            if ascii { "[NORMAL]" } else { "🟢 NORMAL" },
            Style::default().fg(TuiPalette::BLOOM),
        ),
        crate::config::ExecutionMode::AutoEdit => (
            if ascii {
                "[AUTO-EDIT]"
            } else {
                "✎ AUTO-EDIT"
            },
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        crate::config::ExecutionMode::Yolo => (
            if ascii { "[YOLO]" } else { "⚡ YOLO" },
            Style::default()
                .fg(TuiPalette::WILT)
                .add_modifier(Modifier::BOLD),
        ),
        crate::config::ExecutionMode::Daemon => (
            if ascii { "[DAEMON]" } else { "🔄 DAEMON" },
            Style::default()
                .fg(TuiPalette::WILT)
                .add_modifier(Modifier::BOLD),
        ),
    };

    let status_lower = state.status_message.to_ascii_lowercase();
    let guardrail_failed = status_lower.contains("guardrail")
        && (status_lower.contains("failed")
            || status_lower.contains(" 0/")
            || status_lower.starts_with("0/")
            || status_lower.contains(": 0/"));
    let has_recent_error_log = state
        .logs
        .last()
        .is_some_and(|entry| entry.level == LogLevel::Error);
    let has_degraded_log = state.logs.iter().any(|entry| {
        let lower = entry.message.to_ascii_lowercase();
        lower.contains("incomplete/estimated") || lower.contains("degraded")
    });
    let has_warning_log = state
        .logs
        .iter()
        .any(|entry| entry.level == LogLevel::Warning);
    let has_degraded_status = status_lower.contains("degraded")
        || status_lower.contains("incomplete")
        || status_lower.contains("unmetered");
    let has_warning_status = status_lower.contains("warn")
        || status_lower.contains("caveat")
        || status_lower.contains("taint")
        || status_lower.contains("stale")
        || status_lower.contains("unverified");
    let fox_emotion = if status_lower.contains("error") || guardrail_failed || has_recent_error_log
    {
        "error"
    } else if has_degraded_status || has_degraded_log {
        "degraded"
    } else if has_warning_status || (state.active_tools.is_empty() && has_warning_log) {
        "warning"
    } else if !state.active_tools.is_empty()
        || status_lower.contains("agent working")
        || status_lower.contains("running")
        || status_lower.contains("working")
    {
        "working"
    } else if status_lower.contains("scout") || status_lower.contains("functiongemma") {
        "scouting"
    } else if status_lower.contains("permission") || status_lower.contains("guardrail") {
        "shield"
    } else {
        "curious"
    };
    let fox_badge = if ascii {
        match fox_emotion {
            "error" => "[fox:err]".to_string(),
            "degraded" => "[fox:deg]".to_string(),
            "warning" => "[fox:warn]".to_string(),
            _ => "[fox]".to_string(),
        }
    } else {
        super::phi_arena::compact_fox_status_badge(fox_emotion, state.fox_tick)
    };
    let inner_w = if area.height >= 3 {
        area.width.saturating_sub(2)
    } else {
        area.width
    };
    let is_narrow = inner_w < 100;
    let model_label = if is_narrow {
        truncate_for_display(&state.model, 16)
    } else {
        crate::ui::components::tui_safe_text(&state.model)
    };
    let status_slot_cols = if is_narrow { 20usize } else { 32usize };
    let status_trimmed = truncate_for_display(&state.status_message, status_slot_cols);
    let status_pad = status_slot_cols.saturating_sub(unicode_width::UnicodeWidthStr::width(
        status_trimmed.as_str(),
    ));
    let status_label = format!("{status_trimmed}{}", " ".repeat(status_pad));
    let status_style = if status_lower.contains("error")
        || guardrail_failed
        || fox_emotion == "error"
        || fox_emotion == "degraded"
    {
        TuiPalette::error_style()
    } else if status_lower.contains("agent asks")
        || status_lower.contains("permission")
        || fox_emotion == "warning"
    {
        TuiPalette::warning_style()
    } else {
        TuiPalette::muted_style()
    };
    let fox_style = match fox_emotion {
        "error" | "degraded" => TuiPalette::error_style(),
        "warning" => TuiPalette::warning_style(),
        _ => Style::default()
            .fg(TuiPalette::AMBER)
            .add_modifier(Modifier::BOLD),
    };

    let sep = if ascii { " | " } else { " │ " };
    let mut spans = vec![
        Span::styled(format!(" {} ", connection_icon), connection_style),
        Span::styled(
            if is_narrow {
                if ascii {
                    match fox_emotion {
                        "error" => "[f!] ".to_string(),
                        "degraded" => "[f~] ".to_string(),
                        "warning" => "[f?] ".to_string(),
                        _ => "[f] ".to_string(),
                    }
                } else {
                    "🦊 ".to_string()
                }
            } else {
                format!("{fox_badge} ")
            },
            fox_style,
        ),
        Span::styled(
            format!("{model_label} "),
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(sep, TuiPalette::muted_style()),
        Span::styled(mode_badge, mode_style),
        Span::styled(sep, TuiPalette::muted_style()),
        Span::styled(status_label, status_style),
    ];

    if !state.mouse_capture_enabled {
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            if ascii {
                "SELECT (Ctrl+M)"
            } else {
                "✦ SELECT (Ctrl+M)"
            },
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD),
        ));
    }

    if state.queued_count > 0 {
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            if ascii {
                format!("[Q:{}]", state.queued_count)
            } else {
                format!("📨 {} queued", state.queued_count)
            },
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD),
        ));
    }

    if state.sandbox_enabled {
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            if ascii { "[SANDBOX]" } else { "📦 SANDBOX" },
            Style::default()
                .fg(TuiPalette::BLOOM)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Add coordinator indicator if active
    spans.extend(coordinator_spans);

    if !is_narrow {
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled("Tokens: ", TuiPalette::muted_style()));
        spans.push(Span::styled(
            tokens_display,
            Style::default().fg(TuiPalette::COPPER),
        ));
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            if ascii { "T " } else { "◷ " },
            TuiPalette::muted_style(),
        ));
        spans.push(Span::styled(
            state.elapsed_formatted(),
            Style::default().fg(TuiPalette::SAGE),
        ));
    } else if state.tokens_used > 0 {
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            format!("Tok:{tokens_display}"),
            Style::default().fg(TuiPalette::COPPER),
        ));
    }

    if state.system_mem_total_gb > 0.0 || state.process_rss_mb > 0 {
        let mem_style = if state.system_mem_pct >= 90 {
            TuiPalette::error_style()
        } else if state.system_mem_pct >= 75 {
            TuiPalette::warning_style()
        } else {
            Style::default().fg(TuiPalette::SAGE)
        };
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(
            if is_narrow || state.system_mem_total_gb <= 0.0 {
                if ascii {
                    format!("MEM {}MB", state.process_rss_mb)
                } else {
                    format!("🧠 {}MB", state.process_rss_mb)
                }
            } else if ascii {
                format!(
                    "MEM {}MB ({}% RAM)",
                    state.process_rss_mb, state.system_mem_pct
                )
            } else {
                format!(
                    "🧠 {}MB ({}% RAM)",
                    state.process_rss_mb, state.system_mem_pct
                )
            },
            mem_style,
        ));
    }

    if state.disk_free_gb > 0.0 {
        let disk_style = if state.disk_free_gb < 2.0 {
            TuiPalette::error_style()
        } else if state.disk_free_gb < 5.0 {
            TuiPalette::warning_style()
        } else {
            Style::default().fg(TuiPalette::SAGE)
        };
        let disk_text = if ascii {
            if state.disk_free_gb < 10.0 {
                format!("DSK {:.1}GB", state.disk_free_gb)
            } else {
                format!("DSK {:.0}GB", state.disk_free_gb)
            }
        } else if state.disk_free_gb < 10.0 {
            format!("💾 {:.1}GB", state.disk_free_gb)
        } else {
            format!("💾 {:.0}GB", state.disk_free_gb)
        };
        spans.push(Span::styled(sep, TuiPalette::muted_style()));
        spans.push(Span::styled(disk_text, disk_style));
    }

    let paragraph = Paragraph::new(Line::from(spans));
    if area.height < 3 {
        frame.render_widget(paragraph, area);
        return;
    }

    let bar_icon = if ascii { "[f]" } else { "🦊" };
    let bar_title = if area.width >= 84 {
        format!(
            " {bar_icon} Selfware Dashboard (Ctrl+P Palette · /tips Guide · Ctrl+G Garden · ? Keys) "
        )
    } else if area.width >= 58 {
        format!(" {bar_icon} Selfware Dashboard (Ctrl+P · Ctrl+G · ? Keys) ")
    } else {
        format!(" {bar_icon} Selfware ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(TuiPalette::border_style())
        .title(Span::styled(bar_title, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(paragraph, inner);
}

/// Render the garden health widget
pub fn render_garden_health(frame: &mut Frame, area: Rect, state: &DashboardState) {
    render_garden_health_pane(frame, area, state, false);
}

/// Render the garden health widget with explicit pane focus state
pub fn render_garden_health_pane(
    frame: &mut Frame,
    area: Rect,
    state: &DashboardState,
    focused: bool,
) {
    let ascii = crate::ui::style::is_ascii_mode();
    let g_icon = if ascii { "[G]" } else { "🌱" };
    let border_style = if focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };
    let title = if focused {
        if area.width >= 66 {
            format!(" {g_icon} Garden Health [FOCUSED · Enter/Ctrl+G: Open Garden Tree] ")
        } else if area.width >= 44 {
            format!(" {g_icon} Garden Health [FOCUSED · Enter/Esc] ")
        } else {
            format!(" {g_icon} Garden [FOCUSED] ")
        }
    } else if area.width >= 24 {
        format!(" {g_icon} Garden Health ")
    } else {
        format!(" {g_icon} Garden ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(title, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Rule 3: never render a green 100% that nothing measured.
    if !state.garden_health_measured {
        let empty =
            Paragraph::new("  not measured (no files scanned)").style(TuiPalette::muted_style());
        frame.render_widget(empty, inner);
        return;
    }

    // Determine health stage
    let (stage, icon) = match (state.garden_health * 100.0) as u8 {
        0..=25 => ("Wilting", if ascii { "[!]" } else { "🥀" }),
        26..=50 => ("Recovering", if ascii { "[~]" } else { "🌿" }),
        51..=75 => ("Growing", if ascii { "[+]" } else { "🌳" }),
        76..=90 => ("Flourishing", if ascii { "[*]" } else { "🌲" }),
        _ => ("Thriving", if ascii { "[o]" } else { "🌸" }),
    };

    // Health bar
    let health_color = if state.garden_health > 0.75 {
        TuiPalette::BLOOM
    } else if state.garden_health > 0.5 {
        TuiPalette::GARDEN_GREEN
    } else if state.garden_health > 0.25 {
        TuiPalette::WILT
    } else {
        TuiPalette::FROST
    };

    let gauge = Gauge::default()
        .gauge_style(Style::default().fg(health_color))
        .ratio(state.garden_health)
        .label(format!(
            "{} {} — {:.0}% of files changed in the last 90 days",
            icon,
            stage,
            state.garden_health * 100.0
        ));

    frame.render_widget(gauge, inner);
}

/// Render the active tools widget
pub fn render_active_tools(frame: &mut Frame, area: Rect, state: &DashboardState) {
    render_active_tools_pane(frame, area, state, false);
}

/// Render the active tools widget with explicit pane focus state
pub fn render_active_tools_pane(
    frame: &mut Frame,
    area: Rect,
    state: &DashboardState,
    focused: bool,
) {
    let ascii = crate::ui::style::is_ascii_mode();
    let t_icon = if ascii { "[T]" } else { "🔧" };
    let border_style = if focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };
    let title = if focused {
        if area.width >= 78 {
            format!(
                " {t_icon} Active Tools [FOCUSED · Enter: Phi Fox Arena · z: Zoom · Esc: Chat] "
            )
        } else if area.width >= 48 {
            format!(" {t_icon} Active Tools [FOCUSED · Enter/z/Esc] ")
        } else {
            format!(" {t_icon} Tools [FOCUSED] ")
        }
    } else if area.width >= 22 {
        format!(" {t_icon} Active Tools ")
    } else {
        format!(" {t_icon} Tools ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(title, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if state.active_tools.is_empty() {
        let fox_badge = if ascii {
            "[fox]".to_string()
        } else {
            super::phi_arena::compact_fox_status_badge("curious", state.fox_tick)
        };
        let idle_copy = if state.connected {
            "Endpoint Connected — /fox · /survey · /endpoint · /guardrails"
        } else {
            "Idle — /fox · /survey · /endpoint · /guardrails"
        };
        let lines = vec![
            Line::from(Span::styled("  No active tools", TuiPalette::muted_style())),
            Line::from(vec![
                Span::styled(
                    format!("  {fox_badge} "),
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(idle_copy, TuiPalette::muted_style()),
            ]),
        ];
        let idle = Paragraph::new(lines);
        frame.render_widget(idle, inner);
        return;
    }

    let items: Vec<ListItem> = state
        .active_tools
        .iter()
        .take(inner.height as usize)
        .map(|tool| {
            let filled = (tool.progress * 5.0) as usize;
            let empty = 5 - filled;
            let progress_dots = if ascii {
                format!("{}{}", "*".repeat(filled), ".".repeat(empty))
            } else {
                format!("{}{}", "●".repeat(filled), "○".repeat(empty))
            };

            let elapsed = tool.elapsed().as_secs();
            let time_str = if elapsed >= 60 {
                format!("{}m{}s", elapsed / 60, elapsed % 60)
            } else {
                format!("{}s", elapsed)
            };
            let safe_tool_name = crate::ui::components::tui_safe_text(&tool.name);

            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("  {t_icon} "),
                    Style::default().fg(TuiPalette::COPPER),
                ),
                Span::styled(
                    safe_tool_name,
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(progress_dots, Style::default().fg(TuiPalette::GARDEN_GREEN)),
                Span::styled(format!(" {}", time_str), TuiPalette::muted_style()),
            ]))
        })
        .collect();

    let list = List::new(items);
    frame.render_widget(list, inner);
}

/// Render the logs widget
pub fn render_logs(frame: &mut Frame, area: Rect, state: &DashboardState) {
    render_logs_pane(frame, area, state, false);
}

/// Render the logs widget with explicit pane focus state and scroll support
pub fn render_logs_pane(frame: &mut Frame, area: Rect, state: &DashboardState, focused: bool) {
    let ascii = crate::ui::style::is_ascii_mode();
    let l_icon = if ascii { "[L]" } else { "📜" };
    let border_style = if focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };
    let probe_inner = Block::default().borders(Borders::ALL).inner(area);
    let max_logs = probe_inner.height as usize;
    let skip = state.log_scroll.min(state.max_log_scroll(max_logs));

    let title = if focused {
        if skip > 0 {
            if area.width >= 84 {
                format!(
                    " {l_icon} Logs [FOCUSED · +{skip} scrolled · ↑↓/jk scroll · c/y copy · z zoom · Esc chat] "
                )
            } else if area.width >= 54 {
                format!(" {l_icon} Logs [FOCUSED · +{skip} · ↑↓/jk · c/y · Esc] ")
            } else {
                format!(" {l_icon} Logs [+{skip} · FOCUSED] ")
            }
        } else if area.width >= 72 {
            format!(" {l_icon} Logs [FOCUSED · ↑↓/jk scroll · c/y copy · z zoom · Esc chat] ")
        } else if area.width >= 46 {
            format!(" {l_icon} Logs [FOCUSED · ↑↓/jk · c/y · Esc] ")
        } else {
            format!(" {l_icon} Logs [FOCUSED] ")
        }
    } else if skip > 0 {
        if area.width >= 32 {
            format!(" {l_icon} Logs (+{skip} scrolled) ")
        } else {
            format!(" {l_icon} Logs (+{skip}) ")
        }
    } else {
        format!(" {l_icon} Logs ")
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(title, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if state.logs.is_empty() {
        let empty = Paragraph::new("  No logs yet").style(TuiPalette::muted_style());
        frame.render_widget(empty, inner);
        return;
    }

    // Show most recent logs at top, clamped so we never scroll into blank space
    let items: Vec<ListItem> = state
        .logs
        .iter()
        .rev()
        .skip(skip)
        .take(max_logs)
        .map(|entry| {
            let icon_span = Span::styled(
                format!(" {} ", entry.level.render_icon()),
                entry.level.style(),
            );
            let time_span =
                Span::styled(format!("{} ", entry.timestamp), TuiPalette::muted_style());
            let safe_msg = crate::ui::components::tui_safe_text(&entry.message);
            let msg_span = Span::styled(safe_msg, entry.level.style());

            ListItem::new(Line::from(vec![icon_span, time_span, msg_span]))
        })
        .collect();

    let list = List::new(items);
    frame.render_widget(list, inner);
}

/// Render keyboard help overlay
pub fn render_help_overlay(frame: &mut Frame, area: Rect) {
    render_help_overlay_scrolled(frame, area, 0);
}

/// Render keyboard help overlay with vertical scroll offset for short terminals
pub fn render_help_overlay_scrolled(frame: &mut Frame, area: Rect, scroll: usize) {
    let shortcuts = [
        (
            "Enter / S-Enter",
            "Send message (Shift+Enter/Alt+Enter/Ctrl+J for newline)",
        ),
        ("Ctrl+P / /tips", "Command Palette · Tips & Tricks Playbook"),
        ("Ctrl+G", "Open / zoom interactive Garden View"),
        ("Ctrl+F", "Open Phi Fox Arena & Meta-Agent Hub"),
        ("Ctrl+T", "Tasks: open, edit, pause, cancel"),
        ("Ctrl+Y", "Toggle YOLO mode (auto-approve tools)"),
        ("Ctrl+K", "Toggle container sandbox isolation"),
        ("Ctrl+U", "Unstuck / nudge stalled running task"),
        ("Ctrl+Z", "Undo / rollback last file edit"),
        (
            "Ctrl+V / /paste",
            "Paste text, file path, or clipboard image",
        ),
        (
            "Ctrl+O / /copy",
            "Copy last reply, transcript, logs, or code",
        ),
        (
            "Ctrl+M / /mouse",
            "Toggle mouse UI clicks vs native text select",
        ),
        (
            "/export / /import",
            "Export or import transcript, logs, files, images",
        ),
        ("Ctrl+D / Ctrl+L", "Toggle Dashboard/Focus · Zoom Logs pane"),
        ("Tab / S-Tab", "Cycle focus between panes"),
        ("z / Alt+1-6", "Toggle pane zoom · Switch layout presets"),
        ("Space", "Hold / resume display updates"),
        ("Esc", "Cancel task / return to Chat / close overlay"),
        ("?", "Toggle this shortcuts overlay"),
        ("q / Ctrl+C", "Quit (press q twice or Ctrl+C)"),
    ];

    let desired_h = (shortcuts.len() as u16).saturating_add(2);
    let width = 74.min(area.width.saturating_sub(2)).max(area.width.min(20));
    let height = desired_h
        .min(area.height.saturating_sub(2))
        .max(area.height.min(6));
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;

    let help_area = Rect::new(x, y, width, height);
    frame.render_widget(Clear, help_area);

    let probe_inner_h = height.saturating_sub(2) as usize;
    let max_scroll = shortcuts.len().saturating_sub(probe_inner_h.max(1));
    let effective_scroll = scroll.min(max_scroll);

    let h_icon = if crate::ui::style::is_ascii_mode() {
        "[?]"
    } else {
        "❓"
    };
    let title = if max_scroll > 0 {
        if width >= 64 {
            format!(" {h_icon} Keyboard Shortcuts (↑/↓ scroll +{effective_scroll} · Esc/? close) ")
        } else {
            format!(" {h_icon} Shortcuts (↑/↓ · Esc) ")
        }
    } else if width >= 56 {
        format!(" {h_icon} Keyboard Shortcuts & Tips (Esc or ? to close) ")
    } else {
        format!(" {h_icon} Shortcuts (Esc/?) ")
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(TuiPalette::title_style())
        .style(Style::default().bg(TuiPalette::INK))
        .title(Span::styled(title, TuiPalette::title_style()));

    let inner = block.inner(help_area);
    frame.render_widget(block, help_area);

    let items: Vec<ListItem> = shortcuts
        .iter()
        .skip(effective_scroll)
        .take(inner.height as usize)
        .map(|(key, action)| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {:18} ", key),
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(*action, TuiPalette::muted_style()),
            ]))
        })
        .collect();

    let list = List::new(items);
    frame.render_widget(list, inner);
}

/// Hard-wrap `text` into rows of at most `width` display columns.
///
/// Explicit (not ratatui's word wrap) so the modal's computed height matches
/// what is drawn exactly: the footer can never be pushed out of the box.
fn wrap_to_width(text: &str, width: u16) -> Vec<String> {
    use unicode_width::UnicodeWidthChar;
    let width = usize::from(width.max(1));
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w > width && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        row.push(ch);
        used += w;
    }
    rows.push(row);
    rows
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn risk_style(risk: crate::safety::confirm_view::RiskTag) -> Style {
    use crate::safety::confirm_view::RiskTag;
    let color = match risk {
        RiskTag::Reads => TuiPalette::BLOOM,
        RiskTag::RunsCommand | RiskTag::WritesWorkspace => TuiPalette::AMBER,
        _ => TuiPalette::WILT,
    };
    Style::default().fg(color).add_modifier(Modifier::BOLD)
}

fn confirm_line_style(kind: crate::safety::confirm_view::LineKind) -> Style {
    use crate::safety::confirm_view::LineKind;
    match kind {
        LineKind::Header => Style::default()
            .fg(TuiPalette::PARCHMENT)
            .add_modifier(Modifier::BOLD),
        LineKind::Hunk => Style::default().fg(TuiPalette::SAGE),
        LineKind::Added => Style::default().fg(TuiPalette::BLOOM),
        LineKind::Removed => Style::default().fg(TuiPalette::WILT),
        LineKind::Context => TuiPalette::muted_style(),
        LineKind::Field => Style::default().fg(TuiPalette::PARCHMENT),
        LineKind::Note => TuiPalette::muted_style().add_modifier(Modifier::ITALIC),
    }
}

/// The modal's content, pre-wrapped to `width`: (top rows, footer rows).
/// Top = tool + risk, why, blank, body. Footer = the standing options (only
/// those this prompt offers), then the always-present `[y] allow` /
/// `[n/Esc] deny` row LAST, so it is the bottom row of the box.
fn permission_modal_rows(
    prompt: &crate::safety::confirm_view::PermissionPrompt,
    width: u16,
) -> (Vec<Line<'static>>, Vec<Line<'static>>) {
    let key_style = Style::default()
        .fg(TuiPalette::AMBER)
        .add_modifier(Modifier::BOLD);
    let mut top: Vec<Line<'static>> = Vec::new();

    let safe_tool_name = crate::ui::components::tui_safe_text(&prompt.tool_name);
    top.push(Line::from(vec![
        Span::styled("Tool: ", TuiPalette::muted_style()),
        Span::styled(
            safe_tool_name.clone(),
            Style::default()
                .fg(TuiPalette::PARCHMENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(prompt.risk.label(), risk_style(prompt.risk)),
    ]));
    if let Some(why) = &prompt.reason {
        // Reason text may come from a safety gate that quotes a command:
        // sanitize like every other displayed argument.
        let why = crate::safety::confirm_view::sanitize_line(why, 600);
        for (i, row) in wrap_to_width(&format!("Why: {}", why), width)
            .into_iter()
            .enumerate()
        {
            if i == 0 {
                let rest = row.strip_prefix("Why: ").unwrap_or(&row).to_string();
                top.push(Line::from(vec![
                    Span::styled("Why: ", Style::default().fg(TuiPalette::AMBER)),
                    Span::styled(rest, TuiPalette::muted_style()),
                ]));
            } else {
                top.push(Line::from(Span::styled(row, TuiPalette::muted_style())));
            }
        }
    }
    // The full diff (`v`) replaces the bounded body while it is open,
    // from its scroll position on.
    let open_view = prompt.full_view.as_ref().filter(|v| v.open);
    let body: &[crate::safety::confirm_view::ConfirmLine] = match open_view {
        Some(view) => &view.lines[view.scroll.min(view.lines.len())..],
        None => &prompt.body,
    };
    if let Some(view) = open_view {
        top.push(Line::from(""));
        top.push(Line::from(Span::styled(
            format!(
                "Full diff — line {} of {}",
                (view.scroll + 1).min(view.lines.len()),
                view.lines.len()
            ),
            TuiPalette::muted_style(),
        )));
    }
    if !body.is_empty() {
        top.push(Line::from(""));
        for line in body {
            for row in wrap_to_width(&line.text, width) {
                top.push(Line::from(Span::styled(row, confirm_line_style(line.kind))));
            }
        }
    }

    let mut footer: Vec<Line<'static>> = Vec::new();
    match prompt.full_view.as_ref() {
        Some(view) if view.open => footer.push(Line::from(vec![
            Span::styled("[v/Esc]", key_style),
            Span::raw(" back   "),
            Span::styled("[↑↓ PgUp PgDn]", key_style),
            Span::raw(" scroll"),
        ])),
        Some(_) => footer.push(Line::from(vec![
            Span::styled("[v]", key_style),
            Span::raw(" view full diff"),
        ])),
        None => {}
    }
    if prompt.allow_always {
        let text = format!(" always allow {safe_tool_name} (session)   ");
        footer.push(Line::from(vec![
            Span::styled("[a]", key_style),
            Span::raw(text),
            Span::styled("[!]", key_style),
            Span::raw(" yolo (session)"),
        ]));
    }
    if let Some(rule) = &prompt.shell_rule {
        for (i, row) in wrap_to_width(&format!("[p] always allow {} (session)", rule), width)
            .into_iter()
            .enumerate()
        {
            if i == 0 {
                let rest = row.strip_prefix("[p]").unwrap_or(&row).to_string();
                footer.push(Line::from(vec![
                    Span::styled("[p]", key_style),
                    Span::raw(rest),
                ]));
            } else {
                footer.push(Line::from(row));
            }
        }
    }
    // While the full diff is open, Esc closes it instead of denying.
    let deny_keys = if open_view.is_some() {
        "[n]"
    } else {
        "[n/Esc]"
    };
    footer.push(Line::from(vec![
        Span::styled("[y]", key_style),
        Span::raw(" allow   "),
        Span::styled(deny_keys, key_style),
        Span::raw(" deny"),
    ]));
    (top, footer)
}

/// Renders a blocking permission-confirmation modal over the dashboard.
///
/// Sized to its content (not a fixed fraction of the screen): tool + risk
/// tag, the reason, the same readable argument / diff view the CLI prints,
/// and only the answers this prompt offers. When the terminal is too small
/// the body is clipped — the footer with the choices never is.
///
/// While this is shown, the main loop routes all key input to
/// `permission_key_answer` instead of chat/quit/pane navigation -- see
/// `run_tui_dashboard_with_events`.
pub fn render_permission_overlay(
    frame: &mut Frame,
    area: Rect,
    prompt: &crate::safety::confirm_view::PermissionPrompt,
) {
    let modal_area = permission_modal_area(area, prompt);
    if modal_area.width < 4 || modal_area.height < 4 {
        return;
    }

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(TuiPalette::AMBER))
        .style(Style::default().bg(TuiPalette::INK))
        .title(Span::styled(
            " Permission Required ",
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD),
        ));

    let inner = block.inner(modal_area);
    frame.render_widget(Clear, modal_area);
    frame.render_widget(block, modal_area);

    if inner.height < 3 || inner.width == 0 {
        return;
    }

    let (top, footer) = permission_modal_rows(prompt, inner.width);
    // Footer rows at the bottom (never clipped by the body); a spacer row
    // above them when there is room; the top section gets the rest.
    let footer_h = (footer.len() as u16).min(inner.height);
    let footer_area = Rect::new(
        inner.x,
        inner.y + inner.height - footer_h,
        inner.width,
        footer_h,
    );
    let top_h = inner.height.saturating_sub(footer_h + 1);
    let top_area = Rect::new(inner.x, inner.y, inner.width, top_h);

    frame.render_widget(Paragraph::new(top), top_area);
    frame.render_widget(Paragraph::new(footer), footer_area);
}

/// Content-sized modal rectangle, centred and clamped to `area`.
fn permission_modal_area(
    area: Rect,
    prompt: &crate::safety::confirm_view::PermissionPrompt,
) -> Rect {
    let max_width = area.width.saturating_sub(2);
    let max_height = area.height.saturating_sub(2);

    // Natural width: the widest unwrapped content line (+2 for borders).
    let (top, footer) = permission_modal_rows(prompt, u16::MAX);
    let natural = top
        .iter()
        .chain(footer.iter())
        .map(|line| {
            line.spans
                .iter()
                .map(|span| display_width(&span.content))
                .sum::<usize>()
        })
        .max()
        .unwrap_or(0)
        .saturating_add(2);
    let natural = u16::try_from(natural).unwrap_or(u16::MAX);
    let width = natural.clamp(40.min(max_width), 120.min(max_width));

    // Height from the content wrapped at the chosen inner width: top rows +
    // spacer + footer rows + 2 borders.
    let inner_width = width.saturating_sub(2).max(1);
    let (top, footer) = permission_modal_rows(prompt, inner_width);
    let rows = top.len() + 1 + footer.len() + 2;
    let height = u16::try_from(rows)
        .unwrap_or(u16::MAX)
        .clamp(6.min(max_height), max_height);

    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/tui/dashboard_widgets/dashboard_widgets_test.rs"]
mod tests;
