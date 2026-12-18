//! Selfware Terminal UI
//!
//! Rich TUI built on ratatui with split panes, status bar, and command palette.

// Feature-gated module - dead_code lint disabled at crate level

pub mod animation;
pub mod app;
pub mod dashboard_widgets;
pub mod garden_view;
pub mod layout;
mod markdown;
pub mod multichat;
pub mod palette;
pub mod phi_arena;
pub mod status_line;
pub mod tasks_view;
mod widgets;

pub use app::{App, AppState, ChatMessage, MessageRole, PasteTarget, TaskProgress};
pub use dashboard_widgets::{
    render_active_tools, render_active_tools_pane, render_garden_health, render_garden_health_pane,
    render_help_overlay, render_help_overlay_scrolled, render_logs, render_logs_pane,
    render_permission_overlay, render_status_bar, ActiveTool, DashboardState, LogEntry, LogLevel,
    SharedDashboardState, TuiEvent,
};
pub use garden_view::{render_garden_view, GardenAction, GardenFocus, GardenItem, GardenView};
pub use layout::{LayoutEngine, LayoutNode, LayoutPreset, Pane, PaneId, PaneType, SplitDirection};
pub use markdown::MarkdownRenderer;
pub use multichat::{handle_key as handle_multichat_key, MultiChatKeyAction, MultiChatTuiState};
pub use palette::CommandPalette;
pub use phi_arena::{
    render_phi_arena, render_phi_arena_modal, PhiArenaAction, PhiArenaPane, PhiArenaProfile,
};
pub use status_line::{StatusLine, StatusMode};
pub use tasks_view::{
    agents_from, build_view as build_tasks_view, compact_timeline, fmt_duration,
    render as render_tasks_view, resource_rows_from_registry, AgentRow, EditTarget, Item, Level,
    Nav, NavFrame, PaneAction, ResourceRow, TaskEditor, TasksInputs, TasksPane, TasksView,
};
pub use widgets::{GardenSpinner, GrowthGauge, StatusIndicator, StatusType, ToolOutput};

// Re-export animation components for convenience
pub use animation::{
    agent_avatar::{ActivityLevel, AgentAvatar, AgentRole},
    message_flow::{MessageFlow, MessageFlowManager, MessageType},
    particles::{EmitConfig, Particle, ParticleSystem},
    progress::AnimatedProgressBar,
    token_stream::{TokenSize, TokenStream},
    Animation, AnimationManager,
};

use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use anyhow::Result;
use crossterm::{
    cursor::{Hide as HideCursor, Show as ShowCursor},
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode, KeyModifiers, MouseEventKind,
    },
    execute, queue,
    terminal::{
        disable_raw_mode, enable_raw_mode, BeginSynchronizedUpdate, EndSynchronizedUpdate,
        EnterAlternateScreen, LeaveAlternateScreen,
    },
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    Frame, Terminal,
};
use std::io::{self, Stdout, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Global flag indicating a termination signal has been received.
/// Shared between the signal handler and the TUI event loops.
static SIGNAL_RECEIVED: AtomicBool = AtomicBool::new(false);

/// Check if a termination signal (SIGINT/SIGTERM) has been received.
pub fn signal_received() -> bool {
    SIGNAL_RECEIVED.load(Ordering::Relaxed) || crate::is_shutdown_requested()
}

/// Restore terminal to its normal state.
/// This is the same logic used in the panic hook and TuiTerminal::restore().
/// Exposed as a standalone function so signal handlers can call it.
pub fn restore_terminal_state() {
    let _ = disable_raw_mode();
    let _ = execute!(
        io::stdout(),
        EndSynchronizedUpdate,
        LeaveAlternateScreen,
        DisableMouseCapture,
        DisableBracketedPaste,
        ShowCursor
    );
    crate::output::set_tui_active(false);
}

/// Signal handlers are installed centrally in `main.rs` (`tokio::signal::ctrl_c` + Unix
/// `SIGTERM`/`SIGHUP`), which sets the process-wide shutdown flag and calls
/// `crate::output::restore_terminal_before_exit()`. This function is retained
/// as a no-op for API compatibility so TUI initialization never overwrites
/// the process-wide SIGTERM/SIGINT signal handlers.
pub fn install_signal_handlers() {}

/// The Selfware color palette for TUI
///
/// Colors are derived from the current UI theme. Use the static methods
/// to get theme-appropriate styles, or the const colors for the default
/// amber theme when performance is critical.
pub struct TuiPalette;

impl TuiPalette {
    // Default colors (Amber theme) - used for const contexts
    pub const AMBER: Color = Color::Rgb(212, 163, 115);
    pub const GARDEN_GREEN: Color = Color::Rgb(96, 108, 56);
    pub const SOIL_BROWN: Color = Color::Rgb(188, 108, 37);
    pub const INK: Color = Color::Rgb(40, 54, 24);
    pub const PARCHMENT: Color = Color::Rgb(254, 250, 224);

    // Accent colors (default theme)
    pub const RUST: Color = Color::Rgb(139, 69, 19);
    pub const COPPER: Color = Color::Rgb(184, 115, 51);
    pub const SAGE: Color = Color::Rgb(143, 151, 121);
    pub const STONE: Color = Color::Rgb(128, 128, 128);

    // Status colors (default theme)
    pub const BLOOM: Color = Color::Rgb(144, 190, 109);
    pub const WILT: Color = Color::Rgb(188, 108, 37);
    pub const FROST: Color = Color::Rgb(100, 100, 120);

    /// Convert a colored::CustomColor to a ratatui Color
    fn to_ratatui_color(c: colored::CustomColor) -> Color {
        Color::Rgb(c.r, c.g, c.b)
    }

    /// Get the current theme's primary color
    pub fn primary() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.primary)
    }

    /// Get the current theme's success color
    pub fn success() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.success)
    }

    /// Get the current theme's warning color
    pub fn warning() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.warning)
    }

    /// Get the current theme's error color
    pub fn error() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.error)
    }

    /// Get the current theme's muted color
    pub fn muted() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.muted)
    }

    /// Get the current theme's accent color
    pub fn accent() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.accent)
    }

    /// Get the current theme's tool color
    pub fn tool() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.tool)
    }

    /// Get the current theme's path color
    pub fn path() -> Color {
        let theme = crate::ui::theme::current_theme();
        Self::to_ratatui_color(theme.path)
    }

    /// Style for titles (uses current theme)
    pub fn title_style() -> Style {
        Style::default()
            .fg(Self::primary())
            .add_modifier(Modifier::BOLD)
    }

    /// Style for selected items
    pub fn selected_style() -> Style {
        Style::default()
            .bg(Self::success())
            .fg(Self::PARCHMENT)
            .add_modifier(Modifier::BOLD)
    }

    /// Style for success messages
    pub fn success_style() -> Style {
        Style::default().fg(Self::success())
    }

    /// Style for warning messages
    pub fn warning_style() -> Style {
        Style::default().fg(Self::warning())
    }

    /// Style for error messages
    pub fn error_style() -> Style {
        Style::default().fg(Self::error())
    }

    /// Style for muted text
    pub fn muted_style() -> Style {
        Style::default().fg(Self::muted())
    }

    /// Style for paths
    pub fn path_style() -> Style {
        Style::default()
            .fg(Self::path())
            .add_modifier(Modifier::ITALIC)
    }

    /// Border style
    pub fn border_style() -> Style {
        Style::default().fg(Self::path())
    }
}

/// 64 KiB buffered stdout writer that coalesces an entire synchronized TUI
/// frame (including cursor hide/move/show and DECSET `?2026h`/`?2026l`) into a
/// single flush so Linux PTYs never display mid-frame cursor teleportation.
pub struct SyncBufferedStdout {
    inner: io::BufWriter<Stdout>,
    defer_flush: std::sync::Arc<AtomicBool>,
}

impl io::Write for SyncBufferedStdout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.defer_flush.load(Ordering::Relaxed) {
            Ok(())
        } else {
            self.inner.flush()
        }
    }
}

/// Terminal wrapper for TUI operations
pub struct TuiTerminal {
    terminal: Terminal<CrosstermBackend<SyncBufferedStdout>>,
    defer_flush: std::sync::Arc<AtomicBool>,
}

impl TuiTerminal {
    /// Create and initialize the terminal
    pub fn new() -> Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(e) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableBracketedPaste,
            HideCursor
        ) {
            let _ = disable_raw_mode();
            return Err(e.into());
        }
        crate::output::set_tui_active(true);

        // Install a panic hook (once per process) that restores the terminal
        // to normal state BEFORE printing the panic message. Without this, a
        // panic leaves the terminal in raw mode with the alternate screen
        // active, making the error invisible and the shell unusable.
        static PANIC_HOOK_ONCE: std::sync::Once = std::sync::Once::new();
        PANIC_HOOK_ONCE.call_once(|| {
            let original_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic_info| {
                // Best-effort restore — ignore errors since we're already panicking
                restore_terminal_state();
                original_hook(panic_info);
            }));
        });

        let defer_flush = std::sync::Arc::new(AtomicBool::new(false));
        let buffered = SyncBufferedStdout {
            inner: io::BufWriter::with_capacity(64 * 1024, stdout),
            defer_flush: std::sync::Arc::clone(&defer_flush),
        };
        let backend = CrosstermBackend::new(buffered);
        let terminal = match Terminal::new(backend) {
            Ok(terminal) => terminal,
            Err(e) => {
                restore_terminal_state();
                return Err(e.into());
            }
        };

        Ok(Self {
            terminal,
            defer_flush,
        })
    }

    /// Get mutable reference to terminal
    pub fn terminal(&mut self) -> &mut Terminal<CrosstermBackend<SyncBufferedStdout>> {
        &mut self.terminal
    }

    /// Render a frame atomically inside `BeginSynchronizedUpdate` /
    /// `EndSynchronizedUpdate` (`CSI ?2026h` / `?2026l`) with the cursor hidden
    /// before drawing and flushed in one buffered write.
    pub fn draw_synchronized<F>(&mut self, f: F) -> Result<()>
    where
        F: FnOnce(&mut Frame),
    {
        struct DeferReset<'a>(&'a AtomicBool);
        impl Drop for DeferReset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Relaxed);
            }
        }

        self.defer_flush.store(true, Ordering::Relaxed);
        let reset = DeferReset(&self.defer_flush);
        queue!(
            self.terminal.backend_mut(),
            BeginSynchronizedUpdate,
            HideCursor
        )?;
        let draw_res = self.terminal.draw(f).map(|_| ());
        let end_res = queue!(self.terminal.backend_mut(), EndSynchronizedUpdate);
        drop(reset);
        let flush_res = self.terminal.backend_mut().flush();
        draw_res?;
        end_res?;
        flush_res?;
        Ok(())
    }

    /// Get terminal size
    pub fn size(&self) -> Result<Rect> {
        Ok(self.terminal.size()?.into())
    }

    /// Enable or disable TUI mouse capture at runtime (`Ctrl+M` / `/mouse`).
    /// When disabled (`false`), the user can natively drag-select and copy text
    /// anywhere on screen using their terminal's mouse cursor.
    pub fn set_mouse_capture(&mut self, enabled: bool) -> Result<()> {
        self.defer_flush.store(false, Ordering::Relaxed);
        if enabled {
            execute!(self.terminal.backend_mut(), EnableMouseCapture)?;
        } else {
            execute!(self.terminal.backend_mut(), DisableMouseCapture)?;
        }
        Ok(())
    }

    /// Restore terminal to normal state
    pub fn restore(&mut self) -> Result<()> {
        crate::output::set_tui_active(false);
        self.defer_flush.store(false, Ordering::Relaxed);
        disable_raw_mode()?;
        execute!(
            self.terminal.backend_mut(),
            EndSynchronizedUpdate,
            LeaveAlternateScreen,
            DisableMouseCapture,
            DisableBracketedPaste
        )?;
        self.terminal.show_cursor()?;
        self.terminal.backend_mut().flush()?;
        Ok(())
    }
}

impl Drop for TuiTerminal {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Create a standard layout with header, main content, and status bar
pub fn standard_layout(area: Rect) -> Vec<Rect> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // Header
            Constraint::Min(10),   // Main content
            Constraint::Length(1), // Status bar
        ])
        .split(area)
        .to_vec()
}

/// Create a split layout for chat and file explorer
pub fn split_layout(area: Rect, left_percent: u16) -> (Rect, Rect) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(left_percent),
            Constraint::Percentage(100 - left_percent),
        ])
        .split(area);

    (chunks[0], chunks[1])
}

/// True for high-frequency terminal events that carry no actionable state in TUI
/// loops (Windows key-release events and Linux `?1003h` mouse motion/drag/release).
#[inline]
pub(crate) fn is_ignorable_terminal_event(ev: &Event) -> bool {
    match ev {
        Event::Key(k) => k.kind == crossterm::event::KeyEventKind::Release,
        Event::Mouse(m) => matches!(
            m.kind,
            MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Up(_)
        ),
        _ => false,
    }
}

/// Read next terminal event with timeout:
/// - drops key-release events and high-frequency `?1003h` mouse motion/drag/up
///   events immediately without starving keyboard/wheel input
/// - coalesces back-to-back `Event::Resize` bursts into the latest size while
///   preserving any subsequent actionable event for the next call
pub fn read_event(timeout_ms: u64) -> Result<Option<Event>> {
    static PENDING_EVENT: std::sync::Mutex<Option<Event>> = std::sync::Mutex::new(None);

    if let Ok(mut pending) = PENDING_EVENT.lock() {
        if let Some(ev) = pending.take() {
            return Ok(Some(ev));
        }
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !event::poll(remaining)? {
            return Ok(None);
        }
        let ev = event::read()?;
        if is_ignorable_terminal_event(&ev) {
            continue;
        }
        if let Event::Resize(mut w, mut h) = ev {
            while event::poll(Duration::ZERO)? {
                let next = event::read()?;
                if is_ignorable_terminal_event(&next) {
                    continue;
                }
                if let Event::Resize(nw, nh) = next {
                    w = nw;
                    h = nh;
                } else {
                    if let Ok(mut pending) = PENDING_EVENT.lock() {
                        *pending = Some(next);
                    }
                    break;
                }
            }
            return Ok(Some(Event::Resize(w, h)));
        }
        return Ok(Some(ev));
    }
}

/// Check for specific key press
pub fn is_key(event: &Event, key: KeyCode, modifiers: KeyModifiers) -> bool {
    matches!(
        event,
        Event::Key(k)
            if k.kind != crossterm::event::KeyEventKind::Release
                && k.code == key
                && k.modifiers == modifiers
    )
}

/// Check for quit keys (q, Ctrl+C) or if a termination signal was received
/// Note: Ctrl+D is reserved for dashboard toggle
pub fn is_quit(event: &Event) -> bool {
    signal_received()
        || is_key(event, KeyCode::Char('q'), KeyModifiers::NONE)
        || is_key(event, KeyCode::Char('c'), KeyModifiers::CONTROL)
}

enum QuitDecision {
    None,
    Armed,
    Quit,
}

fn evaluate_quit_key(
    key: &crossterm::event::KeyEvent,
    allow_q: bool,
    quit_armed_at: &mut Option<Instant>,
) -> QuitDecision {
    if key.kind == crossterm::event::KeyEventKind::Release {
        return QuitDecision::None;
    }
    if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
        return QuitDecision::Quit;
    }

    if key.code == KeyCode::Char('q') && key.modifiers == KeyModifiers::NONE && allow_q {
        let now = Instant::now();
        let timeout = Duration::from_secs(2);
        if let Some(armed_at) = *quit_armed_at {
            if now.duration_since(armed_at) <= timeout {
                *quit_armed_at = None;
                return QuitDecision::Quit;
            }
        }
        *quit_armed_at = Some(now);
        return QuitDecision::Armed;
    }

    *quit_armed_at = None;
    QuitDecision::None
}

fn with_dashboard_state<R>(
    shared_state: &SharedDashboardState,
    f: impl FnOnce(&mut DashboardState) -> R,
) -> R {
    let mut state = shared_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut state)
}

fn dashboard_state_snapshot(shared_state: &SharedDashboardState) -> DashboardState {
    shared_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

fn truncate_for_display(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

/// Apply one agent event to the chat/progress view (`app`).
///
/// Extracted from the event loop so events HELD while the display is paused
/// replay through exactly the same path as live events.
fn apply_agent_event(
    app: &mut App,
    pending_permission: &mut Option<crate::safety::confirm_view::PermissionPrompt>,
    event: &TuiEvent,
) {
    // Connect agent responses to the chat pane
    match event {
        TuiEvent::AgentCompleted { message }
        | TuiEvent::AgentCompletedWithCaveat { message, .. } => {
            // Finalize the final turn's live stream (what the user
            // watched) into a committed message. Only fall back to
            // the terminal event's `message` when nothing streamed
            // this turn (e.g. a synthesized/replayed answer) — this
            // avoids showing the answer twice or a placeholder line.
            let had_live = app
                .streaming_assistant
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty());
            app.commit_streaming();
            if !had_live && !message.trim().is_empty() {
                app.add_assistant_message(message);
            }
            app.clear_progress();
            *pending_permission = None;
        }
        TuiEvent::AgentError { message } => {
            app.clear_streaming();
            app.add_system_message(&format!("Error: {}", message));
            app.clear_progress();
            *pending_permission = None;
        }
        TuiEvent::AgentStarted => {
            app.set_progress(TaskProgress {
                description: "Processing...".into(),
                current_step: 0,
                total_steps: None,
                current_action: "Thinking".into(),
                elapsed_secs: 0,
            });
        }
        TuiEvent::ToolStarted { name } => {
            // The prose that led to this tool call is a complete
            // turn — commit it as its own message before the tool.
            app.commit_streaming();
            app.add_tool_message(name, "started");
        }
        TuiEvent::StatusUpdate { message } if message.starts_with("Step ") => {
            // A new step began — finalize the previous turn's
            // streamed prose so turns render as separate messages
            // instead of one ever-growing block.
            app.commit_streaming();
            // Drive the header's step counter from "Step {cur}" so it
            // advances during a run instead of sitting at 0.
            if let Some(cur) = parse_step_status(message) {
                app.update_step_progress(cur);
            }
        }
        TuiEvent::ToolCompleted {
            name,
            success,
            duration_ms,
        } => {
            let status = if *success { "completed" } else { "failed" };
            app.add_tool_message(name, &format!("{} ({}ms)", status, duration_ms));
        }
        TuiEvent::PermissionRequested { prompt } => {
            *pending_permission = Some(prompt.clone());
        }
        TuiEvent::PermissionDismissed => {
            *pending_permission = None;
        }
        TuiEvent::AssistantDelta { text } => {
            app.append_streaming(text);
        }
        TuiEvent::RunOutcome { summary } => {
            app.commit_streaming();
            app.add_system_message(summary);
            app.clear_progress();
            *pending_permission = None;
        }
        _ => {}
    }
}

/// Map a key press on the permission modal to an answer. `None` keeps the
/// modal open: unrelated keys, and standing answers the prompt did not offer
/// (`a` without `allow_always`, `p` without a shell rule) — an un-offered
/// option must never be silently taken as a yes.
pub(crate) fn permission_key_answer(
    prompt: &crate::safety::confirm_view::PermissionPrompt,
    code: KeyCode,
) -> Option<crate::safety::confirm_view::PermissionAnswer> {
    use crate::safety::confirm_view::PermissionAnswer;
    match code {
        KeyCode::Char('y') | KeyCode::Char('Y') => Some(PermissionAnswer::Once),
        KeyCode::Char('a') | KeyCode::Char('A') if prompt.allow_always => {
            Some(PermissionAnswer::AlwaysTool)
        }
        KeyCode::Char('!') if prompt.allow_always => Some(PermissionAnswer::EnableYolo),
        KeyCode::Char('p') | KeyCode::Char('P') if prompt.shell_rule.is_some() => {
            Some(PermissionAnswer::ShellRule)
        }
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc | KeyCode::Enter => {
            Some(PermissionAnswer::Deny)
        }
        _ => None,
    }
}

/// Keys that page the prompt's full diff (`v` = view full diff) instead of
/// answering it. Returns whether the key was consumed. `v` toggles the full
/// diff when the prompt offers one; while it is open, Esc closes it (it does
/// not deny) and ↑/↓/k/j, PgUp/PgDn, Home/End scroll. Viewing never answers
/// the prompt: `y`/`n`/`a`/`p` still go to [`permission_key_answer`].
pub(crate) fn permission_view_key(
    prompt: &mut crate::safety::confirm_view::PermissionPrompt,
    code: KeyCode,
) -> bool {
    let Some(view) = prompt.full_view.as_mut() else {
        return false;
    };
    match code {
        KeyCode::Char('v') | KeyCode::Char('V') => {
            view.open = !view.open;
            view.scroll = 0;
            true
        }
        KeyCode::Esc if view.open => {
            view.open = false;
            true
        }
        KeyCode::Up | KeyCode::Char('k') if view.open => {
            view.scroll_by(-1);
            true
        }
        KeyCode::Down | KeyCode::Char('j') if view.open => {
            view.scroll_by(1);
            true
        }
        KeyCode::PageUp if view.open => {
            view.scroll_by(-10);
            true
        }
        KeyCode::PageDown if view.open => {
            view.scroll_by(10);
            true
        }
        KeyCode::Home if view.open => {
            view.scroll = 0;
            true
        }
        KeyCode::End if view.open => {
            view.scroll_by(isize::MAX);
            true
        }
        _ => false,
    }
}

/// Display session variables preserved when spawning X11/Wayland clipboard helpers.
const CLIPBOARD_SESSION_ENV: &[&str] = &[
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
];

/// Whether OS clipboard subprocesses (`pbcopy`, `wl-copy`, `xclip`, `clip.exe`, `pbpaste`)
/// should be bypassed in favor of local `.selfware/` mirror files (always true under `#[cfg(test)]`
/// or when `SELFWARE_CLIPBOARD_MIRROR_ONLY=1` so tests never clobber the developer's clipboard).
pub(crate) fn is_clipboard_mirror_only() -> bool {
    cfg!(test)
        || std::env::var("SELFWARE_CLIPBOARD_MIRROR_ONLY")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
}

/// Validate parent directory ancestors for symlinks (`symlink_metadata`), create
/// any missing directories safely, write `bytes` via an `O_NOFOLLOW` exclusive
/// sibling temp file + atomic replace (refusing any symlink destination), and
/// verify canonical containment inside `parent` before returning `Ok(())`.
pub(crate) fn write_tui_file_safely(
    target: &std::path::Path,
    bytes: &[u8],
    unix_mode: u32,
) -> std::io::Result<()> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;

    match std::fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing to write through symlink or non-regular destination: {}",
                        target.display()
                    ),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "refusing to overwrite multi-linked destination (nlink={}): {}",
                            meta.nlink(),
                            target.display()
                        ),
                    ));
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    std::fs::create_dir_all(parent)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;
    let canonical_parent = std::fs::canonicalize(parent)?;

    crate::session::checkpoint::write_bytes_atomically(target, bytes, unix_mode)?;

    let post_meta = std::fs::symlink_metadata(target)?;
    if post_meta.file_type().is_symlink() || !post_meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("written target is not a regular file: {}", target.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if post_meta.nlink() != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "written target must be single-link (nlink={}): {}",
                    post_meta.nlink(),
                    target.display()
                ),
            ));
        }
    }
    let canonical_target = std::fs::canonicalize(target)?;
    if canonical_target.parent() != Some(canonical_parent.as_path()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "written target {} escaped canonical directory {}",
                target.display(),
                canonical_parent.display()
            ),
        ));
    }
    Ok(())
}

/// Write a local clipboard mirror at `<cwd>/.selfware/clipboard/last-clipboard.txt`
/// (refusing symlinks), returning the relative display path if written.
pub(crate) fn write_clipboard_mirror_file(
    cwd: &std::path::Path,
    text: &str,
) -> Option<&'static str> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(cwd).ok()?;
    let target = cwd
        .join(".selfware")
        .join("clipboard")
        .join("last-clipboard.txt");
    write_tui_file_safely(&target, text.as_bytes(), 0o600).ok()?;
    let canonical_clip_dir = std::fs::canonicalize(cwd)
        .ok()?
        .join(".selfware")
        .join("clipboard");
    if std::fs::canonicalize(&target).ok()?.parent() != Some(canonical_clip_dir.as_path()) {
        return None;
    }
    Some(".selfware/clipboard/last-clipboard.txt")
}

pub(crate) const CLIPBOARD_INVALID_UTF8_MSG: &str =
    "📋 System clipboard contains non-UTF-8 bytes; paste rejected without modifying input.";

pub(crate) fn decode_clipboard_stdout(
    stdout: Vec<u8>,
) -> std::result::Result<Option<String>, &'static str> {
    let text = String::from_utf8(stdout).map_err(|_| CLIPBOARD_INVALID_UTF8_MSG)?;
    Ok((!text.is_empty()).then_some(text))
}

/// Read plain text from the OS clipboard, distinguishing invalid UTF-8 bytes
/// (`Err`) from an empty/unavailable clipboard (`Ok(None)`).
pub(crate) fn read_system_clipboard_checked() -> std::result::Result<Option<String>, &'static str> {
    if is_clipboard_mirror_only() {
        return Ok(None);
    }
    #[cfg(target_os = "macos")]
    let candidates: &[(&str, &[&str])] = &[("pbpaste", &[])];
    #[cfg(target_os = "windows")]
    let candidates: &[(&str, &[&str])] = &[(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", "Get-Clipboard"],
    )];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let candidates: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ];

    let mut saw_invalid_utf8 = false;
    for (bin, args) in candidates {
        let mut cmd = std::process::Command::new(bin);
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            CLIPBOARD_SESSION_ENV,
        );
        if let Ok(output) = cmd.args(*args).output() {
            if output.status.success() {
                match decode_clipboard_stdout(output.stdout) {
                    Ok(Some(text)) => return Ok(Some(text)),
                    Ok(None) => {}
                    Err(_) => saw_invalid_utf8 = true,
                }
            }
        }
    }
    if saw_invalid_utf8 {
        Err(CLIPBOARD_INVALID_UTF8_MSG)
    } else {
        Ok(None)
    }
}

/// Read plain text from the OS clipboard as a fallback when the terminal
/// emulator intercepts or does not emit bracketed paste events (`Ctrl+V`).
pub(crate) fn read_system_clipboard() -> Option<String> {
    read_system_clipboard_checked().ok().flatten()
}

/// Format an OSC 52 terminal clipboard escape sequence (`\x1b]52;c;<base64>\x07`)
/// so terminals (Windows Terminal, WezTerm, Alacritty, kitty, iTerm2, SSH/tmux)
/// can copy directly to the host clipboard.
pub(crate) fn encode_osc52_clipboard(text: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let encoded = STANDARD.encode(text.as_bytes());
    format!("\x1b]52;c;{encoded}\x07")
}

/// Write plain text to the OS clipboard across Windows (`clip.exe` / PowerShell),
/// macOS (`pbcopy`), and Linux/WSL (`wl-copy`, `xclip`, `xsel`, `clip.exe`),
/// plus OSC 52 when running inside an active TUI terminal.
pub(crate) fn write_system_clipboard(text: &str) -> std::result::Result<&'static str, String> {
    use std::io::Write;
    use std::process::Stdio;

    if is_clipboard_mirror_only() {
        return Err("OS clipboard disabled in mirror-only/test mode".into());
    }

    #[cfg(target_os = "macos")]
    let candidates: &[(&str, &[&str])] = &[("pbcopy", &[])];
    #[cfg(target_os = "windows")]
    let candidates: &[(&str, &[&str])] = &[
        ("clip.exe", &[]),
        (
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$input | Set-Clipboard",
            ],
        ),
    ];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("clip.exe", &[]),
    ];

    let mut wrote_native: Option<&'static str> = None;
    for (bin, args) in candidates {
        let mut cmd = std::process::Command::new(bin);
        crate::safety::process_env::sanitize_std_command_env_preserve(
            &mut cmd,
            CLIPBOARD_SESSION_ENV,
        );
        cmd.args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(mut child) = cmd.spawn() {
            let mut ok = false;
            if let Some(mut stdin) = child.stdin.take() {
                ok = stdin.write_all(text.as_bytes()).is_ok();
            }
            if ok && child.wait().is_ok_and(|s| s.success()) {
                wrote_native = Some(*bin);
                break;
            }
        }
    }

    // Only emit and report OSC 52 when TUI is genuinely active and writing/flushing succeeded
    let mut wrote_osc52 = false;
    if crate::output::is_tui_active() && text.len() <= 64 * 1024 {
        let seq = encode_osc52_clipboard(text);
        let mut out = std::io::stdout();
        if out.write_all(seq.as_bytes()).is_ok() && out.flush().is_ok() {
            wrote_osc52 = true;
        }
    }

    if let Some(bin) = wrote_native {
        Ok(bin)
    } else if wrote_osc52 {
        Ok("osc52")
    } else {
        Err("No system clipboard utility available (tried pbcopy/clip.exe/wl-copy/xclip)".into())
    }
}

/// Detect if `text` is a path to an existing image file on disk (`.png`, `.jpg`, `.jpeg`,
/// `.webp`, `.gif`, `.bmp`, `.svg`, `.tiff`).
/// Strips surrounding quotes or `file://` URI prefixes from drag-and-drop terminal pastes,
/// and returns `Some` **only** when the resolved file exists as a regular file on disk
/// (`candidate.is_file()` or `cwd.join(candidate).is_file()`).
pub(crate) fn detect_image_path_in_text(text: &str, cwd: &std::path::Path) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains(['\n', '\r']) || trimmed.len() > 1024 {
        return None;
    }
    let unquoted_raw = trimmed.trim_matches('"').trim_matches('\'').trim();
    let stripped_scheme = match unquoted_raw.strip_prefix("file://") {
        Some(rest) => {
            let bytes = rest.as_bytes();
            if bytes.len() >= 4
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
                && matches!(bytes[3], b'/' | b'\\')
            {
                &rest[1..]
            } else {
                rest
            }
        }
        None => unquoted_raw,
    };
    let unquoted = stripped_scheme.trim();
    let lower = unquoted.to_ascii_lowercase();
    let is_img_ext = [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".svg", ".tiff",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext));
    if !is_img_ext {
        return None;
    }

    let normalized = unquoted.replace('\\', "/");
    let candidate = std::path::Path::new(unquoted);
    let norm_candidate = std::path::Path::new(&normalized);
    if candidate.is_file()
        || cwd.join(candidate).is_file()
        || norm_candidate.is_file()
        || cwd.join(norm_candidate).is_file()
    {
        Some(normalized)
    } else {
        None
    }
}

/// Prune older `.png` files inside `dir`, keeping at most `max_keep` newest `.png` captures.
pub(crate) fn prune_clipboard_pngs(dir: &std::path::Path, max_keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("png") {
                let mtime = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                Some((mtime, p))
            } else {
                None
            }
        })
        .collect();
    if files.len() > max_keep {
        files.sort_by_key(|(t, _)| *t);
        let remove_count = files.len().saturating_sub(max_keep);
        for (_, old_path) in files.into_iter().take(remove_count) {
            let _ = std::fs::remove_file(old_path);
        }
    }
}

pub(crate) fn capture_clipboard_image_with<F>(
    cwd: &std::path::Path,
    dest_filename: &str,
    capture_into_stage: F,
) -> Option<std::path::PathBuf>
where
    F: FnOnce(&std::path::Path) -> std::io::Result<()>,
{
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(cwd).ok()?;
    let dir = cwd.join(".selfware").join("clipboard");
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&dir).ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(&dir).ok()?;

    let canonical_cwd = std::fs::canonicalize(cwd).ok()?;
    let canonical_dir = std::fs::canonicalize(&dir).ok()?;
    if canonical_dir != canonical_cwd.join(".selfware").join("clipboard") {
        return None;
    }

    let rel_path = std::path::PathBuf::from(".selfware")
        .join("clipboard")
        .join(dest_filename);
    let dest = cwd.join(&rel_path);
    match std::fs::symlink_metadata(&dest) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return None;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return None;
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }

    let stage_dest = dir.join(format!(
        ".clipboard-stage-{}.png",
        uuid::Uuid::new_v4().simple()
    ));
    if !matches!(
        std::fs::symlink_metadata(&stage_dest),
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound
    ) {
        return None;
    }

    if capture_into_stage(&stage_dest).is_err() {
        let _ = std::fs::remove_file(&stage_dest);
        return None;
    }

    let stage_valid = match std::fs::symlink_metadata(&stage_dest) {
        Ok(meta) => {
            let ok = !meta.file_type().is_symlink() && meta.file_type().is_file() && meta.len() > 0;
            #[cfg(unix)]
            let ok = {
                use std::os::unix::fs::MetadataExt;
                ok && meta.nlink() == 1
            };
            ok
        }
        Err(_) => false,
    };
    if !stage_valid {
        let _ = std::fs::remove_file(&stage_dest);
        return None;
    }

    if crate::session::checkpoint::replace_atomically(&stage_dest, &dest).is_err() {
        let _ = std::fs::remove_file(&stage_dest);
        return None;
    }

    let post_meta = std::fs::symlink_metadata(&dest).ok()?;
    if post_meta.file_type().is_symlink()
        || !post_meta.file_type().is_file()
        || post_meta.len() == 0
    {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if post_meta.nlink() != 1 {
            return None;
        }
    }
    if std::fs::canonicalize(&dest).ok()?.parent() != Some(canonical_dir.as_path()) {
        return None;
    }

    prune_clipboard_pngs(&dir, 10);
    Some(rel_path)
}

/// Capture a bitmap image from the OS clipboard into `<cwd>/.selfware/clipboard/clipboard-<ts>.png`.
/// Automatically prunes older clipboard captures (keeping at most 10 files) ONLY after a new
/// non-empty image file has been created.
pub(crate) fn capture_clipboard_image_to_file(cwd: &std::path::Path) -> Option<std::path::PathBuf> {
    if is_clipboard_mirror_only() {
        return None;
    }
    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let filename = format!("clipboard-{ts}.png");
    capture_clipboard_image_with(cwd, &filename, |stage_dest| {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let dest_str = stage_dest.to_string_lossy().to_string();

        #[cfg(target_os = "macos")]
        {
            let mut cmd = std::process::Command::new("pngpaste");
            crate::safety::process_env::sanitize_std_command_env_preserve(
                &mut cmd,
                CLIPBOARD_SESSION_ENV,
            );
            let _ = cmd.arg(&dest_str).output();
            let captured = std::fs::symlink_metadata(stage_dest)
                .map(|m| !m.file_type().is_symlink() && m.file_type().is_file() && m.len() > 0)
                .unwrap_or(false);
            if !captured {
                let script = format!(
                    "try\n\
                     set png_data to (the clipboard as «class PNGf»)\n\
                     set fp to open for access POSIX file \"{}\" with write permission\n\
                     set eof fp to 0\n\
                     write png_data to fp\n\
                     close access fp\n\
                     end try",
                    dest_str.replace('\\', "\\\\").replace('"', "\\\"")
                );
                let mut osa = std::process::Command::new("osascript");
                crate::safety::process_env::sanitize_std_command_env_preserve(
                    &mut osa,
                    CLIPBOARD_SESSION_ENV,
                );
                let _ = osa.arg("-e").arg(script).output();
            }
            Ok(())
        }

        #[cfg(target_os = "windows")]
        {
            let ps_script = format!(
                "Add-Type -AssemblyName System.Windows.Forms; \
                 Add-Type -AssemblyName System.Drawing; \
                 $img = [System.Windows.Forms.Clipboard]::GetImage(); \
                 if ($img -ne $null) {{ $img.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png); exit 0 }} else {{ exit 1 }}",
                dest_str.replace('\'', "''")
            );
            let mut ps = std::process::Command::new("powershell");
            crate::safety::process_env::sanitize_std_command_env_preserve(
                &mut ps,
                CLIPBOARD_SESSION_ENV,
            );
            let _ = ps
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Sta",
                    "-Command",
                    &ps_script,
                ])
                .output();
            Ok(())
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            for (bin, args) in [
                ("wl-paste", &["--type", "image/png"][..]),
                (
                    "xclip",
                    &["-selection", "clipboard", "-t", "image/png", "-o"][..],
                ),
            ] {
                let mut cmd = std::process::Command::new(bin);
                crate::safety::process_env::sanitize_std_command_env_preserve(
                    &mut cmd,
                    CLIPBOARD_SESSION_ENV,
                );
                if let Ok(out) = cmd.args(args).output() {
                    if out.status.success() && !out.stdout.is_empty() {
                        write_tui_file_safely(stage_dest, &out.stdout, 0o600)?;
                        return Ok(());
                    }
                }
            }
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no clipboard image data",
            ))
        }
    })
}

/// Format the entire chat transcript as clean Markdown without TUI box-drawing borders.
pub(crate) fn format_transcript_for_export(app: &App) -> String {
    let mut out = format!("# Selfware Chat Transcript (`{}`)\n\n", app.model);
    for msg in &app.messages {
        let role = match msg.role {
            MessageRole::User => "You",
            MessageRole::Assistant => "🦊 Assistant",
            MessageRole::System => "📋 System",
            MessageRole::Tool => "🔧 Tool",
        };
        out.push_str(&format!(
            "### [{}] {}\n\n{}\n\n",
            msg.timestamp, role, msg.content
        ));
    }
    if let Some(live) = app.streaming_assistant.as_ref().filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "### [live] 🦊 Assistant (streaming)\n\n{live}\n\n"
        ));
    }
    out
}

/// Format all session logs as clean text without TUI box-drawing borders.
pub(crate) fn format_logs_for_export(state: &DashboardState) -> String {
    state.format_logs_text()
}

/// Extract the most recent closed fenced code block (` ```...``` `) from chat history,
/// parsing fences in matched opener/closer pairs from the top of each message so a
/// trailing unclosed ```` ``` ```` never returns prose before it.
pub(crate) fn extract_last_code_block(app: &App) -> Option<String> {
    fn extract_last_closed_block_in_text(text: &str) -> Option<String> {
        let mut in_block = false;
        let mut current_lines: Vec<&str> = Vec::new();
        let mut last_closed: Option<String> = None;

        for line in text.lines() {
            let trimmed = line.trim_start();
            if !in_block {
                if let Some(after_fence) = trimmed.strip_prefix("```") {
                    if let Some((inline_body, _)) = after_fence.split_once("```") {
                        let inline = inline_body.trim();
                        if !inline.is_empty() && inline != "..." {
                            last_closed = Some(inline.to_string());
                        }
                    } else {
                        in_block = true;
                        current_lines.clear();
                    }
                }
            } else if trimmed.starts_with("```") {
                in_block = false;
                let joined = current_lines.join("\n");
                let cleaned = joined.trim_matches('\n').trim_end();
                if !cleaned.is_empty() {
                    last_closed = Some(cleaned.to_string());
                }
                current_lines.clear();
            } else {
                current_lines.push(line);
            }
        }
        last_closed
    }

    if let Some(live) = app.streaming_assistant.as_deref() {
        if let Some(block) = extract_last_closed_block_in_text(live) {
            return Some(block);
        }
    }
    for msg in app.messages.iter().rev() {
        if let Some(block) = extract_last_closed_block_in_text(&msg.content) {
            return Some(block);
        }
    }
    None
}

/// Resolve forgiving slash commands (common typos and natural aliases) so the
/// TUI does not reject fast operator input with a hard "Unknown command" error.
/// Returns `(canonical_cmd, Option<correction_note>)`.
pub(crate) fn resolve_forgiving_slash_command(cmd: &str) -> (&str, Option<&'static str>) {
    match cmd {
        "/h" | "/?" | "/halp" | "/hepl" | "/commands" => ("/help", Some("/help")),
        "/stat" | "/stauts" | "/staus" | "/info" => ("/status", Some("/status")),
        "/yol" | "/y" | "/ylo" | "/auto" => ("/yolo", Some("/yolo")),
        "/mod" | "/modes" | "/m" => ("/mode", Some("/mode")),
        "/cls" | "/clr" | "/reset" => ("/clear", Some("/clear")),
        "/und" | "/u" => ("/undo", Some("/undo")),
        "/red" => ("/redo", Some("/redo")),
        "/rb" | "/revert" | "/rolback" | "/roll" | "/checkpoint" => {
            ("/rollback", Some("/rollback"))
        }
        "/stuck" | "/unstuk" | "/nudge" | "/poke" | "/recover" | "/unblock" => {
            ("/unstuck", Some("/unstuck"))
        }
        "/container" | "/contaner" | "/docker" | "/podman" | "/box" | "/isolate" => {
            ("/sandbox", Some("/sandbox"))
        }
        "/qlist" | "/queued" | "/que" | "/pending" => ("/queue", Some("/queue")),
        "/wf" | "/flow" | "/pipeline" | "/workflows" | "/swl" => ("/workflow", Some("/workflow")),
        "/mem" | "/ram" | "/rss" | "/footprint" => ("/memory", Some("/memory")),
        "/cmp" | "/compress" => ("/compact", Some("/compact")),
        "/context" => ("/ctx", Some("/ctx")),
        "/tokens" | "/usage" => ("/cost", Some("/cost")),
        "/fox" | "/meta" | "/phi-fox" | "/phifox" => ("/phi", Some("/phi")),
        "/guardrail" | "/guard" | "/security" | "/unwanted" => ("/guardrails", Some("/guardrails")),
        "/morph" | "/fit" | "/rco" | "/q4" | "/lfm" | "/lfm3" | "/bonsai" | "/27b" | "/ptq1"
        | "/inkling" | "/inkling2" => ("/survey", Some("/survey")),
        "/ep" | "/endpoints" | "/failover" | "/scout" | "/gemma" | "/functiongemma" => {
            ("/endpoint", Some("/endpoint"))
        }
        "/tip" | "/tricks" | "/guide" | "/quickstart" | "/onboarding" | "/tutorial" | "/how" => {
            ("/tips", Some("/tips"))
        }
        "/tree" | "/beds" | "/plants" => ("/garden", Some("/garden")),
        "/cp" | "/yank" | "/clipboard" | "/clip" => ("/copy", Some("/copy")),
        "/image" | "/img" | "/screenshot" => ("/paste", Some("/paste")),
        "/save" | "/dump" | "/out" => ("/export", Some("/export")),
        "/load" | "/ingest" | "/in" | "/attach" => ("/import", Some("/import")),
        "/select" | "/selection" | "/cursor" => ("/mouse", Some("/mouse")),
        "/orch" => ("/orchestrate", Some("/orchestrate")),
        "/subagents" => ("/subagent", Some("/subagent")),
        _ => (cmd, None),
    }
}

/// Resolve the effective survey answer / model upgrade target for `/survey`, `/upgrade`,
/// and intuitive bare model aliases (`/q4`, `/lfm3`, `/bonsai`, `/inkling`).
/// `/survey 1` ("stay on base model") intentionally returns `None` so no spurious
/// `/endpoint upgrade` is triggered.
pub(crate) fn resolve_survey_upgrade_target(
    raw_cmd: &str,
    arg: &str,
) -> (Option<&'static str>, Option<String>) {
    let raw_lower = raw_cmd.trim().to_ascii_lowercase();
    let implied_arg = if arg.trim().is_empty() {
        match raw_lower.as_str() {
            "/q4" | "/rco" => Some("q4".to_string()),
            "/lfm" | "/lfm3" => Some("lfm3".to_string()),
            "/bonsai" | "/27b" | "/ptq1" => Some("bonsai".to_string()),
            "/inkling" | "/inkling2" => Some("inkling".to_string()),
            _ => None,
        }
    } else {
        Some(arg.trim().to_string())
    };

    let Some(ref sub) = implied_arg else {
        return (None, None);
    };
    let sub_lower = sub.to_ascii_lowercase();
    let is_explicit_upgrade = raw_lower == "/upgrade";

    let target = match sub_lower.as_str() {
        // Survey option 1 = stay on base model (no upgrade command dispatched)
        "1" | "basic" | "base" | "stay" | "gemma" | "270m" | "boot-assistant"
            if !is_explicit_upgrade =>
        {
            None
        }
        "1" | "gemma" | "270m" | "base" | "functiongemma" | "boot-assistant" => {
            Some("functiongemma-270m-it")
        }
        "2" | "q4" | "rco" | "lfm" | "lfm3" | "1gb" | "2gb" | "64k" => Some("lfm3-1.7b-gsq-1gb"),
        "128k" | "lfm3-128k" => Some("lfm3-1.7b-gsq-128k"),
        "3" | "256k" | "lfm3-256k" | "long" => Some("lfm3-1.7b-gsq-256k"),
        "slq" | "q6" | "lfm3-slq" => Some("lfm3-1.7b-gsq-slq"),
        "4" | "bonsai" | "27b" | "8gb" | "ptq1" | "ternary-bonsai-2.5-27b-ptq1" => {
            Some("ternary-bonsai-2.5-27b-ptq1")
        }
        "5" | "inkling" | "inkling2" | "largest" | "flagship" | "inkling-2-mini-gsq-rco-q2k-xl" => {
            Some("inkling-2-mini-gsq-rco-q2k-xl")
        }
        _ => None,
    };
    (target, implied_arg)
}

/// Whether `sub_lower` under `/phi <sub_verb>` is a model-fit survey or upgrade alias.
pub(crate) fn is_phi_survey_or_upgrade_subcommand(sub_lower: &str) -> bool {
    matches!(
        sub_lower,
        "survey"
            | "upgrade"
            | "fit"
            | "morph"
            | "rco"
            | "q4"
            | "lfm"
            | "lfm3"
            | "bonsai"
            | "27b"
            | "ptq1"
            | "inkling"
            | "inkling2"
    )
}

/// Shared execution path for `/survey`, `/upgrade`, bare model aliases (`/q4`, `/lfm3`,
/// `/bonsai`, `/inkling`), and `/phi survey|upgrade|q4|lfm3|bonsai|inkling`.
///
/// Honest status (`AGENTS.md` Rule 3):
/// - Dispatches `/endpoint upgrade {target_model}` (via `enqueue_user_message` when a task
///   is running, or `user_input_tx.send` when idle) BEFORE rendering any `"Selected ..."`
///   banner, and withholds `"Selected ..."` if dispatch fails.
/// - For Option 1 / `boot-assistant` (`upgrade_target == None`), reports staying on the
///   base model without claiming an upgrade.
/// - Returns `true` iff an `/endpoint upgrade {target_model}` command was dispatched.
pub(crate) fn execute_survey_or_upgrade_command(
    raw_cmd: &str,
    arg: &str,
    app: &mut App,
    task_control: &crate::lifecycle::control::TaskControl,
    user_input_tx: &std::sync::mpsc::Sender<String>,
    shared_state: &SharedDashboardState,
) -> bool {
    let raw_trimmed = raw_cmd.trim();
    let raw_lower = raw_trimmed.to_ascii_lowercase();
    let canon = resolve_forgiving_slash_command(&raw_lower).0;
    let (effective_raw_cmd, effective_arg) = if matches!(canon, "/phi" | "/arena") {
        let sub = arg.trim();
        let (sub_verb, sub_rest) = sub.split_once(' ').unwrap_or((sub, ""));
        (
            format!("/{}", sub_verb.to_ascii_lowercase()),
            sub_rest.trim(),
        )
    } else {
        (raw_trimmed.to_string(), arg.trim())
    };

    let (upgrade_target, effective_sub) =
        resolve_survey_upgrade_target(&effective_raw_cmd, effective_arg);

    let task_running = app.state == AppState::RunningTask
        && !task_control
            .snapshot()
            .is_some_and(|live| live.state.is_terminal());

    if let Some(target_model) = upgrade_target {
        let upgrade_cmd = format!("/endpoint upgrade {target_model}");
        let spec_detail = crate::boot::find_boot_model_spec(target_model)
            .map(|s| format!(" (`{}`)", s.file_name))
            .unwrap_or_default();

        if task_running {
            let queued_total = task_control.enqueue_user_message(upgrade_cmd);
            let guide =
                crate::boot::format_model_fit_survey_and_upgrade_guide(effective_sub.as_deref());
            app.add_system_message(&guide);
            app.add_system_message(&format!(
                "🦊 Queued model upgrade `/endpoint upgrade {target_model}`{spec_detail} (#{queued_total} in `/queue`)."
            ));
            with_dashboard_state(shared_state, |state| {
                state.queued_count = queued_total;
                state.log(
                    LogLevel::Info,
                    &format!("Queued model upgrade `{target_model}` (#{queued_total})"),
                );
            });
            true
        } else if user_input_tx.send(upgrade_cmd).is_ok() {
            let guide =
                crate::boot::format_model_fit_survey_and_upgrade_guide(effective_sub.as_deref());
            app.add_system_message(&guide);
            app.add_system_message(&format!(
                "🦊 Upgrading local harness model to `{target_model}`{spec_detail} → check Logs panel for download & boot progress."
            ));
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Info,
                    &format!("Dispatched `/endpoint upgrade {target_model}`"),
                );
            });
            true
        } else {
            // Channel disconnected: never render "Selected ..." when dispatch failed.
            let guide = crate::boot::format_model_fit_survey_and_upgrade_guide(None);
            app.add_system_message(&guide);
            app.add_system_message(&format!(
                "⚠️ Could not dispatch `/endpoint upgrade {target_model}` — agent input channel is closed."
            ));
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Warning,
                    &format!(
                        "Failed to dispatch `/endpoint upgrade {target_model}` (channel closed)"
                    ),
                );
            });
            false
        }
    } else {
        let non_upgrade_answer = match effective_sub
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("1" | "basic" | "base" | "stay" | "gemma" | "270m" | "boot-assistant") => {
                Some("1")
            }
            Some("6" | "remote" | "lan" | "hf") => Some("6"),
            _ => None,
        };
        let guide = crate::boot::format_model_fit_survey_and_upgrade_guide(non_upgrade_answer);
        app.add_system_message(&guide);
        with_dashboard_state(shared_state, |state| {
            state.log(LogLevel::Info, "Displayed Model Fit Survey & Upgrade Guide");
        });
        false
    }
}

/// Compute the next `mouse_capture_enabled` state for `/mouse` and `/select`.
/// `/select` (or `/selection`) with an empty argument deterministically disables
/// mouse capture (`false`) for native text selection instead of toggling.
pub(crate) fn next_mouse_capture_for_command(raw_cmd: &str, arg: &str, current: bool) -> bool {
    let raw_lower = raw_cmd.trim().to_ascii_lowercase();
    let sub = arg.trim().to_ascii_lowercase();
    if sub.is_empty() && matches!(raw_lower.as_str(), "/select" | "/selection") {
        return false;
    }
    match sub.as_str() {
        "select" | "text" | "off" | "disable" | "native" => false,
        "ui" | "click" | "on" | "enable" => true,
        _ => !current,
    }
}

/// Validate `/workflow init <name>`, explicitly rejecting `..` path traversal,
/// path separators, and non-`[A-Za-z0-9_-]` characters.
pub(crate) fn validate_workflow_init_name(
    raw_arg: &str,
) -> std::result::Result<String, &'static str> {
    let trimmed = raw_arg.trim();
    if trimmed.is_empty() {
        return Err("Usage: `/workflow init <name>` (e.g. `/workflow init ci_audit`)");
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || std::path::Path::new(trimmed).components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return Err(
            "⚠️ Invalid workflow name: path separators and `..` path traversal are not allowed. Use a plain name like `/workflow init ci_audit`.",
        );
    }
    let stem = trimmed.strip_suffix(".swl").unwrap_or(trimmed);
    if stem.is_empty()
        || !stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(
            "⚠️ Invalid workflow name: use only ASCII letters, digits, `_`, or `-` (e.g. `/workflow init ci_audit`).",
        );
    }
    Ok(stem.to_string())
}

/// Execute the built-in unwanted-action guardrail suite and record honest status
/// (`LogLevel::Success` ONLY when `passed == total`, else `LogLevel::Error` with
/// `{passed}/{total}`, and speak the real verdict into `arena_pane` if provided).
pub(crate) fn run_and_record_guardrail_suite(
    app: &mut App,
    shared_state: &SharedDashboardState,
    arena_pane: Option<&mut phi_arena::PhiArenaPane>,
) -> (usize, usize) {
    let (passed, total, report_md) = crate::safety::run_builtin_unwanted_action_test_suite();
    app.add_system_message(&report_md);
    let all_passed = total > 0 && passed == total;
    let status_msg = if all_passed {
        format!("Guardrail Shield: {passed}/{total} passed")
    } else {
        format!(
            "Guardrail Shield: {passed}/{total} passed ({} failed)",
            total.saturating_sub(passed)
        )
    };
    let log_level = if all_passed {
        LogLevel::Success
    } else {
        LogLevel::Error
    };
    let log_msg = if all_passed {
        format!("Guardrail suite verified ({passed}/{total} scenarios passed)")
    } else {
        format!("Guardrail suite FAILED ({passed}/{total} scenarios passed)")
    };
    if let Some(pane) = arena_pane {
        let emo = if all_passed { "shield" } else { "error" };
        pane.speak(&log_msg, emo, None);
    }
    with_dashboard_state(shared_state, |state| {
        state.status_message = status_msg;
        state.log(log_level, &log_msg);
    });
    (passed, total)
}

/// Probe whether a responsive `docker` or `podman` runtime is available on the
/// host for container sandbox isolation.
pub(crate) fn detect_container_runtime() -> Option<&'static str> {
    crate::tools::shell_exec::detect_container_runtime()
}

/// Shared session supervision handle passed from `run_live_agent_tui` so
/// `/subagent` and `/agents` execute immediately and non-blockingly in the
/// TUI even while `agent.run_task()` is running.
#[derive(Clone)]
pub struct TuiSupervisorHandle {
    pub supervisor: std::sync::Arc<crate::supervision::RunSupervisor>,
    pub config: crate::config::Config,
}

/// Run the TUI dashboard with shared state and event receiver
///
/// This version allows external code (like the Agent) to send events that
/// update the dashboard in real-time. The event_rx is polled non-blocking
/// on each frame.
///
/// `cancel_token` is shared with the agent run (see `run_live_agent_tui`):
/// Esc latches it to request cancellation of the in-flight task; the bridge
/// resets it before each new task. `task_control` is the agent's shared
/// task control, which the Tasks pane (Ctrl+T) pauses, edits and cancels
/// through.
pub fn run_tui_dashboard_with_events(
    model: &str,
    shared_state: SharedDashboardState,
    event_rx: std::sync::mpsc::Receiver<TuiEvent>,
    user_input_tx: std::sync::mpsc::Sender<String>,
    permission_response_tx: std::sync::mpsc::Sender<crate::safety::confirm_view::PermissionAnswer>,
    cancel_token: std::sync::Arc<AtomicBool>,
    task_control: crate::lifecycle::control::TaskControl,
) -> Result<()> {
    run_tui_dashboard_with_events_and_supervisor(
        model,
        shared_state,
        event_rx,
        user_input_tx,
        permission_response_tx,
        cancel_token,
        task_control,
        None,
    )
}

/// Run the TUI dashboard with shared state, event receiver, and optional
/// session [`TuiSupervisorHandle`] for non-blocking `/subagent` & `/agents`.
#[allow(clippy::too_many_arguments)]
pub fn run_tui_dashboard_with_events_and_supervisor(
    model: &str,
    shared_state: SharedDashboardState,
    event_rx: std::sync::mpsc::Receiver<TuiEvent>,
    user_input_tx: std::sync::mpsc::Sender<String>,
    permission_response_tx: std::sync::mpsc::Sender<crate::safety::confirm_view::PermissionAnswer>,
    cancel_token: std::sync::Arc<AtomicBool>,
    task_control: crate::lifecycle::control::TaskControl,
    supervisor_handle: Option<TuiSupervisorHandle>,
) -> Result<()> {
    let mut terminal = TuiTerminal::new()?;
    task_control.set_tui_clarification_enabled(true);
    struct TuiClarificationGuard(crate::lifecycle::control::TaskControl);
    impl Drop for TuiClarificationGuard {
        fn drop(&mut self) {
            self.0.set_tui_clarification_enabled(false);
            self.0.clear_clarification();
        }
    }
    let _clarification_guard = TuiClarificationGuard(task_control.clone());

    let mut app = App::new(model);
    let mut layout_engine = LayoutEngine::new();
    let mut garden_view = garden_view::GardenView::new();
    // Set while a tool's `AgentEvent::PermissionRequested` is awaiting a
    // y/n answer. While this is `Some`, normal key handling is suspended
    // and a modal is rendered instead (see the permission-modal block below).
    let mut pending_permission: Option<crate::safety::confirm_view::PermissionPrompt> = None;
    let mut show_help = false;
    let mut help_scroll: usize = 0;
    let mut paused = false;
    // Display events received while `paused` are held here and replayed on
    // resume (permission prompts are never held — see the drain loop).
    let mut held_events: Vec<TuiEvent> = Vec::new();
    let mut quit_armed_at: Option<Instant> = None;
    // The Tasks pane (Ctrl+T): navigation state, and the inputs it shows,
    // refreshed about once a second while it is open.
    let mut tasks_pane: Option<tasks_view::TasksPane> = None;
    let mut tasks_inputs = tasks_view::TasksInputs::default();
    let mut tasks_refreshed = Instant::now();
    let (reap_tx, reap_rx) = std::sync::mpsc::channel::<String>();
    // The Phi Fox Arena & Debt Slayer pane (Ctrl+F or /phi, plus inline pane).
    let mut phi_arena_pane: Option<phi_arena::PhiArenaPane> = None;
    let mut inline_arena_pane: Option<phi_arena::PhiArenaPane> = None;
    let mut phi_arena_refreshed = Instant::now();

    // Discover user skills
    let skill_registry = crate::skills::SkillRegistry::discover();
    if !skill_registry.is_empty() {
        with_dashboard_state(&shared_state, |state| {
            state.log(
                LogLevel::Info,
                &format!("Discovered {} skill(s)", skill_registry.len()),
            );
        });
    }
    app.skill_registry = Some(skill_registry);

    // Channel for receiving background git command results
    let (git_cmd_tx, git_cmd_rx) = std::sync::mpsc::channel::<String>();
    // Channel for receiving non-blocking /subagent and /agents command results
    let (subagent_cmd_tx, subagent_cmd_rx) = std::sync::mpsc::channel::<String>();

    // Scan current directory for garden view in the background so Frame 1 renders in <20ms.
    // Track `garden_scan_gen` so if the user runs `/garden rescan` or `GardenAction::Rescan`
    // before the initial background thread finishes, the stale initial snapshot is ignored.
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut garden_scan_gen: u64 = 0;
    let (garden_tx, garden_rx) =
        std::sync::mpsc::channel::<(u64, crate::ui::garden::DigitalGarden)>();
    let scan_cwd = cwd.clone();
    let initial_scan_gen = garden_scan_gen;
    std::thread::spawn(move || {
        let _ = garden_tx.send((
            initial_scan_gen,
            crate::ui::garden::scan_directory(&scan_cwd),
        ));
    });

    // Apply dashboard layout preset
    layout_engine.apply_preset(LayoutPreset::Dashboard);
    with_dashboard_state(&shared_state, |state| {
        state.refresh_memory_stats();
        state.sandbox_enabled = task_control.is_sandbox_enabled();
        state.log(LogLevel::Info, "Dashboard initialized");
        // Honest status: state the configured model rather than asserting a live
        // connection — no request has been sent yet, so "Connected" would be a lie.
        state.log(LogLevel::Info, &format!("Model: {model}"));
        state.log(
            LogLevel::Info,
            &format!(
                "Execution mode: {} (Ctrl+Y or /yolo to toggle)",
                state.execution_mode
            ),
        );
    });

    // Throttle redraws to ~30fps to avoid wasting CPU
    let min_draw_interval = Duration::from_millis(33);
    let mut last_draw = Instant::now() - min_draw_interval;
    let mut mem_refreshed = Instant::now();
    let mut needs_redraw = true;

    loop {
        // SIGINT/SIGTERM: the installed handler latched SIGNAL_RECEIVED
        // (Ctrl+C also already restored the terminal). Without this check the
        // loop ran on forever — orphaned dashboards kept drawing raw ANSI
        // into a restored terminal and burned >1 day of CPU each on the host.
        // Latch the agent cancel token too so an in-flight task stops billing.
        if signal_received() {
            cancel_token.store(true, Ordering::Relaxed);
            with_dashboard_state(&shared_state, |state| {
                state.log(
                    LogLevel::Warning,
                    "Termination signal received — shutting down",
                );
            });
            break;
        }

        // Drain background git command results (non-blocking)
        while let Ok(msg) = git_cmd_rx.try_recv() {
            app.add_system_message(&msg);
            needs_redraw = true;
        }

        // Drain non-blocking /subagent & /agents results
        while let Ok(msg) = subagent_cmd_rx.try_recv() {
            app.add_system_message(&msg);
            with_dashboard_state(&shared_state, |state| {
                state.log(LogLevel::Info, &msg);
            });
            needs_redraw = true;
        }

        // Drain background workspace garden scan result (non-blocking), ignoring stale generations
        while let Ok((scan_gen, garden)) = garden_rx.try_recv() {
            if !should_accept_background_garden_scan(scan_gen, garden_scan_gen) {
                continue;
            }
            let tended = garden.tended_fraction();
            let total_plants = garden.total_plants;
            garden_view.set_garden(garden);
            garden_view.ensure_any_expanded();
            with_dashboard_state(&shared_state, |state| {
                state.log(
                    LogLevel::Info,
                    &format!("Scanned garden: {total_plants} plants"),
                );
                if let Some(health) = tended {
                    state.process_event(TuiEvent::GardenHealthUpdate { health });
                }
            });
            needs_redraw = true;
        }

        // Poll pending `ask_user` clarification requests from the running agent
        if poll_tui_clarification(&task_control, &mut app, &shared_state) {
            needs_redraw = true;
        }

        // Periodic memory footprint, queue count, sandbox badge, and stall check (~every 2s).
        if mem_refreshed.elapsed() >= Duration::from_secs(2) {
            let q_count = task_control.queued_message_count();
            let sb_on = task_control.is_sandbox_enabled();
            let running = app.state == AppState::RunningTask;
            let awaiting_clarification = task_control.has_pending_clarification();
            with_dashboard_state(&shared_state, |state| {
                state.refresh_memory_stats();
                state.queued_count = q_count;
                state.sandbox_enabled = sb_on;
                if running && !awaiting_clarification {
                    let idle_secs = state.last_activity.elapsed().as_secs();
                    if idle_secs >= 45 {
                        state.status_message = format!(
                            "⏳ Step running ({}s) — type to queue next message, Ctrl+U (/unstuck) to nudge, Esc to cancel",
                            idle_secs
                        );
                    }
                }
            });
            mem_refreshed = Instant::now();
            needs_redraw = true;
        }

        // Tasks pane: reap results, and a periodic refresh while open.
        while let Ok(msg) = reap_rx.try_recv() {
            with_dashboard_state(&shared_state, |state| state.log(LogLevel::Info, &msg));
            if let Some(pane) = tasks_pane.as_mut() {
                pane.status = Some(msg);
            }
            tasks_refreshed = Instant::now() - Duration::from_secs(5);
            needs_redraw = true;
        }
        if tasks_pane.is_some() && tasks_refreshed.elapsed() >= Duration::from_secs(1) {
            let warn = refresh_tasks_inputs(&mut tasks_inputs, &task_control, false);
            if let Some(pane) = tasks_pane.as_mut() {
                pane.log_warning = warn;
            }
            tasks_refreshed = Instant::now();
            needs_redraw = true;
        }
        if phi_arena_refreshed.elapsed() >= Duration::from_millis(250) {
            phi_arena_refreshed = Instant::now();
            let has_active_tools = shared_state
                .lock()
                .map(|s| !s.active_tools.is_empty())
                .unwrap_or(false);
            let animate = !paused
                && (app.state == AppState::RunningTask
                    || app.streaming_assistant.is_some()
                    || has_active_tools
                    || phi_arena_pane.is_some()
                    || inline_arena_pane.is_some());
            if animate {
                with_dashboard_state(&shared_state, |state| {
                    state.fox_tick = state.fox_tick.wrapping_add(1);
                });
                if let Some(pane) = phi_arena_pane.as_mut() {
                    pane.refresh();
                }
                if let Some(pane) = inline_arena_pane.as_mut() {
                    pane.refresh();
                }
                needs_redraw = true;
            }
        }

        // Process any pending events from the agent (non-blocking)
        loop {
            match event_rx.try_recv() {
                Ok(event) => {
                    // While the display is paused, hold pure display events
                    // and replay them on resume. Permission prompts and
                    // terminal run events (AgentCompleted, AgentError,
                    // RunOutcome) are NEVER held behind pause — holding them
                    // would either deadlock a permission prompt or leave a
                    // finished/aborted task looking frozen on screen.
                    let is_terminal_event = matches!(
                        event,
                        TuiEvent::AgentCompleted { .. }
                            | TuiEvent::AgentCompletedWithCaveat { .. }
                            | TuiEvent::AgentError { .. }
                            | TuiEvent::RunOutcome { .. }
                    );
                    if paused && is_terminal_event {
                        paused = false;
                        for held in held_events.drain(..) {
                            apply_agent_event(&mut app, &mut pending_permission, &held);
                            with_dashboard_state(&shared_state, |state| state.process_event(held));
                        }
                    } else if paused
                        && !matches!(
                            event,
                            TuiEvent::PermissionRequested { .. } | TuiEvent::PermissionDismissed
                        )
                    {
                        held_events.push(event);
                        continue;
                    }
                    apply_agent_event(&mut app, &mut pending_permission, &event);
                    with_dashboard_state(&shared_state, |state| state.process_event(event));
                    needs_redraw = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // Sender dropped, log and continue
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Warning, "Event channel disconnected");
                    });
                    needs_redraw = true;
                    break;
                }
            }
        }

        // Self-heal if the task lifecycle already reached a terminal state
        // (e.g. TimedOut / CALL_TIME_CAP / Failed / Cancelled / Succeeded)
        // while `app.state` was still `RunningTask`.
        if app.state == AppState::RunningTask
            && task_control
                .snapshot()
                .is_some_and(|live| live.state.is_terminal())
        {
            app.clear_progress();
            pending_permission = None;
            needs_redraw = true;
        }

        // Only redraw if enough time has passed and something changed
        if needs_redraw && last_draw.elapsed() >= min_draw_interval {
            if let Ok(term_rect) = terminal.size() {
                let layouts = layout_engine.calculate_layout(term_rect);
                if let Some(logs_h) = layouts.iter().find_map(|(id, r)| {
                    layout_engine
                        .get_pane(*id)
                        .filter(|p| matches!(p.pane_type, PaneType::Logs | PaneType::Terminal))
                        .map(|_| r.height.saturating_sub(2).max(1) as usize)
                }) {
                    with_dashboard_state(&shared_state, |state| {
                        state.log_viewport_height = logs_h;
                        state.log_scroll = state.log_scroll.min(state.max_log_scroll(logs_h));
                    });
                }
                if let Some(chat_rect) = layouts.iter().find_map(|(id, r)| {
                    layout_engine
                        .get_pane(*id)
                        .filter(|p| p.pane_type == PaneType::Chat)
                        .map(|_| *r)
                }) {
                    let chat_inner = ratatui::widgets::Block::default()
                        .borders(ratatui::widgets::Borders::ALL)
                        .inner(chat_rect);
                    let in_h = app::multiline_input_box_height(
                        &app.input,
                        chat_inner.width,
                        chat_inner.height,
                    );
                    let chat_chunks = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Min(3), Constraint::Length(in_h)])
                        .split(chat_inner);
                    app.sync_chat_viewport(
                        chat_chunks[0].width as usize,
                        chat_chunks[0].height as usize,
                    );
                }
            }
            // Get a copy of the dashboard state for rendering
            let dashboard_state = dashboard_state_snapshot(&shared_state);

            // Render the dashboard atomically with synchronized output
            let modal_blocks_chat_cursor = app.state == AppState::Palette
                || show_help
                || pending_permission.is_some()
                || tasks_pane.is_some()
                || phi_arena_pane.is_some();
            terminal.draw_synchronized(|frame| {
                let area = frame.area();
                let pane_layouts = layout_engine.calculate_layout(area);

                for (pane_id, pane_area) in &pane_layouts {
                    if let Some(pane) = layout_engine.get_pane(*pane_id) {
                        match pane.pane_type {
                            PaneType::StatusBar => {
                                render_status_bar(frame, *pane_area, &dashboard_state);
                            }
                            PaneType::Chat => {
                                render_chat_pane(
                                    frame,
                                    *pane_area,
                                    &app,
                                    pane.focused && !modal_blocks_chat_cursor,
                                );
                            }
                            PaneType::GardenHealth => {
                                render_garden_health_pane(
                                    frame,
                                    *pane_area,
                                    &dashboard_state,
                                    pane.focused,
                                );
                            }
                            PaneType::ActiveTools => {
                                render_active_tools_pane(
                                    frame,
                                    *pane_area,
                                    &dashboard_state,
                                    pane.focused,
                                );
                            }
                            PaneType::Logs => {
                                render_logs_pane(frame, *pane_area, &dashboard_state, pane.focused);
                            }
                            PaneType::GardenView => {
                                render_garden_view(
                                    frame,
                                    *pane_area,
                                    &mut garden_view,
                                    pane.focused,
                                );
                            }
                            PaneType::PhiArena => {
                                let inline_arena = inline_arena_pane.get_or_insert_with(|| {
                                    phi_arena::PhiArenaPane::new(cwd.clone())
                                });
                                phi_arena::render_phi_arena(
                                    frame,
                                    *pane_area,
                                    inline_arena,
                                    pane.focused,
                                );
                            }
                            PaneType::Editor => {
                                render_editor_pane(frame, *pane_area, pane);
                            }
                            PaneType::Terminal => {
                                render_terminal_pane(frame, *pane_area, pane, &dashboard_state);
                            }
                            PaneType::Explorer => {
                                render_explorer_pane(frame, *pane_area, pane);
                            }
                            PaneType::Diff => {
                                render_diff_pane(frame, *pane_area, pane, &dashboard_state);
                            }
                            PaneType::Debug => {
                                render_debug_pane(frame, *pane_area, pane, &dashboard_state);
                            }
                            PaneType::Help => {
                                render_help_pane(frame, *pane_area, pane);
                            }
                        }
                    }
                }

                if app.state == AppState::Palette {
                    app.render_palette(frame, area);
                }

                if show_help {
                    render_help_overlay_scrolled(frame, area, help_scroll);
                }

                if paused {
                    render_pause_indicator(frame, area);
                }

                if let Some(pane) = tasks_pane.as_mut() {
                    let view = tasks_view::build_view(&tasks_inputs, &pane.nav);
                    pane.sync_viewport(area, &view);
                    let mut synced_view = tasks_view::build_view(&tasks_inputs, &pane.nav);
                    synced_view.log_warning = pane.log_warning.clone();
                    tasks_view::render(
                        frame,
                        area,
                        &synced_view,
                        pane.editor.as_ref(),
                        pane.status.as_deref(),
                    );
                }

                if let Some(pane) = phi_arena_pane.as_mut() {
                    phi_arena::render_phi_arena_modal(frame, area, pane);
                }

                if let Some(prompt) = &pending_permission {
                    render_permission_overlay(frame, area, prompt);
                }
            })?;
            last_draw = Instant::now();
            needs_redraw = false;
        } // end redraw throttle

        // Handle events (resize + bracketed paste + mouse + keyboard)
        let next_event = read_event(100)?;
        if let Some(Event::Resize(_, _)) = next_event {
            let _ = terminal.terminal().autoresize();
            needs_redraw = true;
            last_draw = Instant::now() - min_draw_interval;
            continue;
        }
        if let Some(Event::Paste(pasted)) = next_event {
            let chat_focused = layout_engine
                .focused()
                .and_then(|id| layout_engine.get_pane(id))
                .is_some_and(|p| p.pane_type == PaneType::Chat);
            if dispatch_tui_paste_event(
                &pasted,
                &cwd,
                show_help,
                pending_permission.is_some(),
                phi_arena_pane.is_some(),
                tasks_pane.as_mut(),
                chat_focused,
                &mut app,
                &shared_state,
            ) {
                needs_redraw = true;
            }
            continue;
        }
        if let Some(Event::Mouse(mouse)) = next_event {
            if should_accept_dashboard_mouse_event(
                show_help,
                pending_permission.is_some(),
                tasks_pane.is_some(),
                phi_arena_pane.is_some(),
                &app.state,
            ) {
                let term_area = terminal.size().unwrap_or_else(|_| Rect::new(0, 0, 120, 40));
                if handle_dashboard_mouse_event_with_gen(
                    mouse,
                    term_area,
                    &cwd,
                    &mut layout_engine,
                    &mut garden_view,
                    &mut garden_scan_gen,
                    &mut app,
                    &shared_state,
                ) {
                    needs_redraw = true;
                }
            }
            continue;
        }
        if let Some(Event::Key(key)) = next_event {
            if key.kind == crossterm::event::KeyEventKind::Release {
                continue;
            }
            needs_redraw = true;

            // Top-level exit confirmation modal (`AppState::Confirming`) takes precedence
            // over ALL overlays, global shortcuts (`Ctrl+F`, `Ctrl+T`, `?`, ` `, `q`),
            // pane focus cycling (`Tab`/`BackTab`, `Alt+1..6`), and character typing.
            if let Some(outcome) = classify_confirming_modal_key(&key, &mut quit_armed_at, &mut app)
            {
                if outcome == ConfirmModalOutcome::ConfirmQuit {
                    cancel_token.store(true, Ordering::Relaxed);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Shutting down...");
                    });
                    break;
                }
                continue;
            }

            // A permission modal takes over all key input until answered --
            // it must never fall through to chat input, quit handling, etc.
            if let Some(mut prompt) = pending_permission.take() {
                use crate::safety::confirm_view::PermissionAnswer;
                // Paging the full diff keeps the modal open, unanswered.
                if permission_view_key(&mut prompt, key.code) {
                    pending_permission = Some(prompt);
                    continue;
                }
                match permission_key_answer(&prompt, key.code) {
                    Some(answer) => {
                        let _ = permission_response_tx.send(answer);
                        let (level, verb) = match answer {
                            PermissionAnswer::Deny => (LogLevel::Warning, "Denied"),
                            PermissionAnswer::Once => (LogLevel::Info, "Allowed once"),
                            PermissionAnswer::AlwaysTool => {
                                (LogLevel::Info, "Always allowed (session)")
                            }
                            PermissionAnswer::ShellRule => {
                                (LogLevel::Info, "Shell rule added (session)")
                            }
                            PermissionAnswer::EnableYolo => {
                                (LogLevel::Warning, "YOLO mode enabled (session)")
                            }
                        };
                        with_dashboard_state(&shared_state, |state| {
                            if answer == PermissionAnswer::EnableYolo {
                                state.execution_mode = crate::config::ExecutionMode::Yolo;
                                state.status_message = "Mode: yolo".to_string();
                            }
                            state.log(level, &format!("{}: {}", verb, prompt.tool_name));
                        });
                    }
                    None => {
                        // Any other key (or an option this prompt did not
                        // offer): keep the modal open, no decision yet.
                        pending_permission = Some(prompt);
                    }
                }
                continue;
            }

            // Ctrl+F opens / closes the Phi Fox Arena & Debt Slayer modal.
            if key.code == KeyCode::Char('f') && key.modifiers == KeyModifiers::CONTROL {
                if phi_arena_pane.take().is_none() {
                    phi_arena_refreshed = Instant::now();
                    phi_arena_pane = Some(phi_arena::PhiArenaPane::new(cwd.clone()));
                }
                continue;
            }
            if let Some(pane) = phi_arena_pane.as_mut() {
                let ctrl_c =
                    key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL;
                if !ctrl_c {
                    match pane.on_key(key) {
                        Some(phi_arena::PhiArenaAction::Close) => phi_arena_pane = None,
                        Some(phi_arena::PhiArenaAction::Log(msg)) => {
                            with_dashboard_state(&shared_state, |state| {
                                state.log(LogLevel::Info, &msg);
                            });
                        }
                        Some(phi_arena::PhiArenaAction::LaunchMission { label, prompt }) => {
                            phi_arena_pane = None;
                            let task_terminal = task_control
                                .snapshot()
                                .is_some_and(|live| live.state.is_terminal());
                            if app.state != AppState::RunningTask || task_terminal {
                                app.add_system_message(&format!(
                                    "🦊 Launching {label} (visual screen + PTY terminals + container tools pre-activated)..."
                                ));
                                app.add_user_message(&prompt);
                                app.state = AppState::RunningTask;
                                let _ = user_input_tx.send(prompt);
                            } else {
                                let queued_total = task_control.enqueue_user_message(prompt);
                                with_dashboard_state(&shared_state, |state| {
                                    state.queued_count = queued_total;
                                    state.log(
                                        LogLevel::Info,
                                        &format!("Queued {label} (#{queued_total})"),
                                    );
                                });
                                app.add_system_message(&format!(
                                    "🦊 Queued {label} (#{queued_total} in `/queue`)."
                                ));
                            }
                        }
                        Some(phi_arena::PhiArenaAction::ScoutEndpoint) => {
                            phi_arena_pane = None;
                            let task_terminal = task_control
                                .snapshot()
                                .is_some_and(|live| live.state.is_terminal());
                            if app.state != AppState::RunningTask || task_terminal {
                                app.add_system_message(
                                    "🦊 Phi Fox loading FunctionGemma 270M to scout and switch to a live endpoint...",
                                );
                                let _ = user_input_tx.send("/endpoint scout".to_string());
                                with_dashboard_state(&shared_state, |state| {
                                    state.log(
                                        LogLevel::Info,
                                        "Phi Arena: launched FunctionGemma endpoint scout",
                                    );
                                });
                            } else {
                                let queued_total =
                                    task_control.enqueue_user_message("/endpoint scout");
                                with_dashboard_state(&shared_state, |state| {
                                    state.queued_count = queued_total;
                                    state.log(
                                        LogLevel::Info,
                                        &format!(
                                            "Phi Arena: queued FunctionGemma endpoint scout (#{queued_total})"
                                        ),
                                    );
                                });
                                app.add_system_message(&format!(
                                    "🦊 Queued `/endpoint scout` (#{queued_total} in `/queue`)."
                                ));
                            }
                        }
                        Some(phi_arena::PhiArenaAction::RunGuardrailSuite) => {
                            run_and_record_guardrail_suite(&mut app, &shared_state, Some(pane));
                        }
                        None => {}
                    }
                    continue;
                }
            }

            // Ctrl+T opens / closes the Tasks pane.
            if key.code == KeyCode::Char('t') && key.modifiers == KeyModifiers::CONTROL {
                if tasks_pane.take().is_none() {
                    let warn = refresh_tasks_inputs(&mut tasks_inputs, &task_control, true);
                    tasks_refreshed = Instant::now();
                    let mut pane = tasks_view::TasksPane::default();
                    pane.log_warning = warn;
                    tasks_pane = Some(pane);
                }
                continue;
            }
            // While the Tasks pane is open it owns the keyboard (Ctrl+C
            // still quits).
            if let Some(pane) = tasks_pane.as_mut() {
                let ctrl_c =
                    key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL;
                if !ctrl_c {
                    if key.code == KeyCode::Char('v')
                        && key.modifiers == KeyModifiers::CONTROL
                        && pane.editor.is_some()
                    {
                        match read_system_clipboard_checked() {
                            Ok(Some(clip)) => {
                                let _ = pane.on_paste(&clip);
                            }
                            Err(err_msg) => {
                                with_dashboard_state(&shared_state, |state| {
                                    state.log(LogLevel::Warning, err_msg);
                                });
                            }
                            Ok(None) => {}
                        }
                        continue;
                    }
                    match pane.on_key(key, &tasks_inputs, &task_control) {
                        Some(tasks_view::PaneAction::Close) => tasks_pane = None,
                        Some(tasks_view::PaneAction::SubmitTask(task)) => {
                            app.add_user_message(&task);
                            let _ = user_input_tx.send(task.clone());
                            with_dashboard_state(&shared_state, |state| {
                                state.log(
                                    LogLevel::Info,
                                    &format!("Fork queued: {}", truncate_for_display(&task, 50)),
                                );
                            });
                        }
                        Some(tasks_view::PaneAction::Reap(ids)) => {
                            spawn_pane_reap(ids, reap_tx.clone());
                        }
                        None => {}
                    }
                    // A request may have changed what the pane shows.
                    tasks_refreshed = Instant::now() - Duration::from_secs(5);
                    continue;
                }
            }

            // While the Help overlay (`?`) is open, handle scroll/close keys cleanly
            // without leaking keystrokes into panes or Chat input.
            if show_help {
                if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
                    cancel_token.store(true, Ordering::Relaxed);
                    break;
                }
                match key.code {
                    KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') => {
                        show_help = false;
                        help_scroll = 0;
                    }
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                        help_scroll = help_scroll.saturating_add(1);
                    }
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                        help_scroll = help_scroll.saturating_sub(1);
                    }
                    KeyCode::PageDown => {
                        help_scroll = help_scroll.saturating_add(8);
                    }
                    KeyCode::PageUp => {
                        help_scroll = help_scroll.saturating_sub(8);
                    }
                    KeyCode::Home => {
                        help_scroll = 0;
                    }
                    _ => {}
                }
                continue;
            }

            let focused_pane_type = layout_engine
                .focused()
                .and_then(|id| layout_engine.get_pane(id))
                .map(|p| p.pane_type);
            let garden_focused = matches!(
                focused_pane_type,
                Some(PaneType::GardenView | PaneType::GardenHealth)
            );
            let chat_focused = matches!(focused_pane_type, Some(PaneType::Chat) | None);

            // Gate `q`-to-quit on `app.input.is_empty()` across ALL panes (not only Chat!)
            // so switching focus to Logs/Garden never discards an unsent Chat draft on `q`.
            let in_input_mode = ((app.is_input_editable() && chat_focused)
                || app.state == AppState::Palette)
                && !show_help;
            let allow_q_quit = app.state != AppState::Palette
                && app.input.is_empty()
                && focused_pane_type != Some(PaneType::PhiArena);

            match evaluate_quit_key(&key, allow_q_quit, &mut quit_armed_at) {
                QuitDecision::Quit => {
                    cancel_token.store(true, Ordering::Relaxed);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Shutting down...");
                    });
                    break;
                }
                QuitDecision::Armed => {
                    with_dashboard_state(&shared_state, |state| {
                        state.log(
                            LogLevel::Warning,
                            "Press q again within 2s to quit (or Ctrl+C to force quit).",
                        )
                    });
                    continue;
                }
                QuitDecision::None => {}
            }

            // route navigation and action keys directly to `garden_view` and NEVER let unhandled
            // plain character keys fall through into `app.on_char`.
            if garden_focused
                && app.state != AppState::Palette
                && !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
            {
                if focused_pane_type == Some(PaneType::GardenHealth) {
                    if let Some(fid) = layout_engine.focused() {
                        if let Some(pane) = layout_engine.get_pane_mut(fid) {
                            pane.pane_type = PaneType::GardenView;
                        }
                    }
                    garden_view.ensure_any_expanded();
                }
                if let Some(action) = garden_view.on_key(key) {
                    apply_garden_action_with_gen(
                        action,
                        &cwd,
                        &mut garden_view,
                        &mut garden_scan_gen,
                        &mut layout_engine,
                        &mut app,
                        &shared_state,
                    );
                    continue;
                }
                if !matches!(
                    key.code,
                    KeyCode::Tab
                        | KeyCode::BackTab
                        | KeyCode::Char('?')
                        | KeyCode::Char('+')
                        | KeyCode::Char('=')
                        | KeyCode::Char('-')
                        | KeyCode::Char('_')
                ) {
                    continue;
                }
            }

            // When a non-Chat dashboard/workspace pane (`Logs`, `Terminal`, `ActiveTools`,
            // `PhiArena`, `Explorer`, `Editor`, `Diff`, `Debug`, `Help`) has focus via `Tab`,
            // handle its navigation, scrolling, zoom, and action keys cleanly without leaking
            // unhandled plain keys into `app.on_char`.
            if !chat_focused
                && !garden_focused
                && app.state != AppState::Palette
                && !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
            {
                if focused_pane_type == Some(PaneType::PhiArena) {
                    let inline_arena = inline_arena_pane
                        .get_or_insert_with(|| phi_arena::PhiArenaPane::new(cwd.clone()));
                    if let Some(action) = inline_arena.on_key(key) {
                        let task_terminal = task_control
                            .snapshot()
                            .is_some_and(|live| live.state.is_terminal());
                        match action {
                            phi_arena::PhiArenaAction::Close => {
                                focus_chat_pane(&mut layout_engine);
                            }
                            phi_arena::PhiArenaAction::Log(msg) => {
                                with_dashboard_state(&shared_state, |state| {
                                    state.log(LogLevel::Info, &msg);
                                });
                            }
                            phi_arena::PhiArenaAction::LaunchMission { label, prompt } => {
                                focus_chat_pane(&mut layout_engine);
                                if app.state != AppState::RunningTask || task_terminal {
                                    app.add_system_message(&format!(
                                        "🦊 Launching {label} from inline Phi Arena..."
                                    ));
                                    app.add_user_message(&prompt);
                                    app.state = AppState::RunningTask;
                                    let _ = user_input_tx.send(prompt);
                                } else {
                                    let queued_total = task_control.enqueue_user_message(prompt);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.queued_count = queued_total;
                                        state.log(
                                            LogLevel::Info,
                                            &format!("Queued {label} (#{queued_total})"),
                                        );
                                    });
                                    app.add_system_message(&format!(
                                        "🦊 Queued {label} (#{queued_total} in `/queue`)."
                                    ));
                                }
                            }
                            phi_arena::PhiArenaAction::ScoutEndpoint => {
                                focus_chat_pane(&mut layout_engine);
                                if app.state != AppState::RunningTask || task_terminal {
                                    app.add_system_message(
                                        "🦊 Phi Fox loading FunctionGemma 270M to scout and switch to a live endpoint...",
                                    );
                                    let _ = user_input_tx.send("/endpoint scout".to_string());
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Info,
                                            "Inline Phi Arena: launched FunctionGemma endpoint scout",
                                        );
                                    });
                                } else {
                                    let queued_total =
                                        task_control.enqueue_user_message("/endpoint scout");
                                    with_dashboard_state(&shared_state, |state| {
                                        state.queued_count = queued_total;
                                        state.log(
                                            LogLevel::Info,
                                            &format!(
                                                "Inline Phi Arena: queued FunctionGemma endpoint scout (#{queued_total})"
                                            ),
                                        );
                                    });
                                    app.add_system_message(&format!(
                                        "🦊 Queued `/endpoint scout` (#{queued_total} in `/queue`)."
                                    ));
                                }
                            }
                            phi_arena::PhiArenaAction::RunGuardrailSuite => {
                                run_and_record_guardrail_suite(
                                    &mut app,
                                    &shared_state,
                                    Some(inline_arena),
                                );
                            }
                        }
                        continue;
                    }
                }
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            with_dashboard_state(&shared_state, |state| state.scroll_logs_up(1));
                        }
                        continue;
                    }
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            with_dashboard_state(&shared_state, |state| state.scroll_logs_down(1));
                        }
                        continue;
                    }
                    KeyCode::PageUp => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            with_dashboard_state(&shared_state, |state| state.scroll_logs_up(8));
                        }
                        continue;
                    }
                    KeyCode::PageDown => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            with_dashboard_state(&shared_state, |state| state.scroll_logs_down(8));
                        }
                        continue;
                    }
                    KeyCode::Home => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            with_dashboard_state(&shared_state, |state| state.log_scroll = 0);
                        }
                        continue;
                    }
                    KeyCode::Enter => {
                        if focused_pane_type == Some(PaneType::ActiveTools) {
                            phi_arena_refreshed = Instant::now();
                            phi_arena_pane = Some(phi_arena::PhiArenaPane::new(cwd.clone()));
                        } else {
                            layout_engine.toggle_zoom();
                        }
                        continue;
                    }
                    KeyCode::Char('c')
                    | KeyCode::Char('C')
                    | KeyCode::Char('y')
                    | KeyCode::Char('Y') => {
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            copy_target_to_clipboard(
                                "logs",
                                &cwd,
                                &mut app,
                                &garden_view,
                                &shared_state,
                            );
                        }
                        continue;
                    }
                    KeyCode::Char('z') | KeyCode::Char('Z') => {
                        layout_engine.toggle_zoom();
                        continue;
                    }
                    KeyCode::Char('i') | KeyCode::Char('I') | KeyCode::Esc => {
                        focus_chat_pane(&mut layout_engine);
                        with_dashboard_state(&shared_state, |state| {
                            state.status_message = "Ready".to_string();
                        });
                        continue;
                    }
                    KeyCode::Tab
                    | KeyCode::BackTab
                    | KeyCode::Char('?')
                    | KeyCode::Char(' ')
                    | KeyCode::Char('+')
                    | KeyCode::Char('=')
                    | KeyCode::Char('-')
                    | KeyCode::Char('_') => {}
                    _ => {
                        continue;
                    }
                }
            }

            match key.code {
                KeyCode::Char('?')
                    if !in_input_mode
                        || (app.state != AppState::Palette && app.input.is_empty()) =>
                {
                    show_help = !show_help;
                }
                KeyCode::Char('v')
                    if key.modifiers == KeyModifiers::CONTROL
                        && should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    paste_clipboard_or_image("", &cwd, &mut app, &shared_state);
                }
                KeyCode::Char('o') if key.modifiers == KeyModifiers::CONTROL => {
                    let target =
                        if matches!(focused_pane_type, Some(PaneType::Logs | PaneType::Terminal)) {
                            "logs"
                        } else if garden_focused {
                            "garden"
                        } else {
                            "last"
                        };
                    copy_target_to_clipboard(target, &cwd, &mut app, &garden_view, &shared_state);
                }
                KeyCode::Char('m') if key.modifiers == KeyModifiers::CONTROL => {
                    let next_capture = with_dashboard_state(&shared_state, |state| {
                        state.mouse_capture_enabled = !state.mouse_capture_enabled;
                        state.mouse_capture_enabled
                    });
                    let _ = terminal.set_mouse_capture(next_capture);
                    let msg = if next_capture {
                        "🖱️ Mouse mode: **INTERACTIVE UI (`MouseCapture ON`)** — Left-click focuses panes & Garden items, scroll wheel scrolls, **Right-click copies any pane's text to clipboard**. Press `Ctrl+M` (or `/mouse select`) for native mouse drag-selection."
                    } else {
                        "🖱️ Mouse mode: **NATIVE TEXT SELECT (`MouseCapture OFF`)** — Drag with your mouse cursor to highlight & copy text anywhere on screen (Windows Terminal / PowerShell / macOS / Linux). Press `Ctrl+M` (or `/mouse ui`) to restore TUI pane clicking."
                    };
                    app.add_system_message(msg);
                    with_dashboard_state(&shared_state, |state| {
                        state.status_message = if next_capture {
                            "Mouse: UI Clicks + Right-Click Copy".to_string()
                        } else {
                            "Mouse: Native Text Select (Ctrl+M)".to_string()
                        };
                        state.log(
                            LogLevel::Info,
                            if next_capture {
                                "Mouse capture enabled (UI click mode)"
                            } else {
                                "Mouse capture disabled (native text selection mode)"
                            },
                        );
                    });
                }
                KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                    let nudge = "STOP repeating the current approach. Diagnose why you are stuck, summarize what failed in 2 lines, and switch to a simpler, direct strategy or ask the user for clarification.";
                    if app.state == AppState::RunningTask {
                        let n = task_control.enqueue_user_message(nudge);
                        with_dashboard_state(&shared_state, |state| {
                            state.queued_count = n;
                            state.log(LogLevel::Warning, "⚡ Unstuck nudge queued for next step");
                        });
                        app.add_system_message(
                            "⚡ Unstuck directive queued — will steer the agent at the next step boundary (press Esc to abort current step immediately).",
                        );
                    } else {
                        let _ = user_input_tx.send("/unstuck".to_string());
                        app.add_system_message(
                            "⚡ Unstuck recovery: cleared transient stall state. Type your next instruction or use /rollback to revert recent changes.",
                        );
                    }
                }
                KeyCode::Char('z') if key.modifiers == KeyModifiers::CONTROL => {
                    let _ = user_input_tx.send("/undo".to_string());
                    app.add_system_message(
                        "⏪ Rollback (/undo) requested — reverting last agent file edit (see Logs panel). Use `/rollback status` or `/rollback stash` for git-level recovery.",
                    );
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Warning, "Rollback (/undo) triggered via Ctrl+Z");
                    });
                }
                KeyCode::Char('k') if key.modifiers == KeyModifiers::CONTROL => {
                    let next_sb = !task_control.is_sandbox_enabled();
                    task_control.set_sandbox_enabled(next_sb);
                    let runtime = detect_container_runtime();
                    with_dashboard_state(&shared_state, |state| {
                        state.sandbox_enabled = next_sb;
                        state.log(
                            LogLevel::Info,
                            &format!(
                                "Container sandbox isolation: {} (runtime: {})",
                                if next_sb { "ON" } else { "OFF" },
                                runtime.unwrap_or("none detected")
                            ),
                        );
                    });
                    let _ = user_input_tx
                        .send(format!("/sandbox {}", if next_sb { "on" } else { "off" }));
                    let msg = if next_sb {
                        match runtime {
                            Some(rt) => format!(
                                "📦 Container sandbox enabled ({rt}) — `!cmd` and `/sandbox run <cmd>` run isolated (`--rm --network none --memory 4g --cpus 2 --cap-drop ALL --security-opt no-new-privileges`)."
                            ),
                            None => "📦 Container sandbox flag enabled, but no `docker` or `podman` binary was found on PATH. Install Docker/Podman to execute isolated container commands.".to_string(),
                        }
                    } else {
                        "📦 Container sandbox disabled — commands run on host workspace."
                            .to_string()
                    };
                    app.add_system_message(&msg);
                }
                KeyCode::Char('y') if key.modifiers == KeyModifiers::CONTROL => {
                    let next_mode = with_dashboard_state(&shared_state, |state| {
                        let next = match state.execution_mode {
                            crate::config::ExecutionMode::Yolo => {
                                crate::config::ExecutionMode::Normal
                            }
                            _ => crate::config::ExecutionMode::Yolo,
                        };
                        state.execution_mode = next;
                        state.status_message = format!("Mode: {}", next);
                        let level = if next == crate::config::ExecutionMode::Yolo {
                            LogLevel::Warning
                        } else {
                            LogLevel::Info
                        };
                        state.log(level, &format!("Toggled mode via Ctrl+Y: {}", next));
                        next
                    });
                    let _ = user_input_tx.send(format!("/mode {}", next_mode));
                    let msg = match next_mode {
                        crate::config::ExecutionMode::Yolo => {
                            "⚡ YOLO mode enabled — all tools auto-approved (hard safety floor still active). Press Ctrl+Y or /yolo off to return to normal mode."
                        }
                        _ => "🟢 Normal mode restored — mutating tools will ask for confirmation.",
                    };
                    app.add_system_message(msg);
                }
                KeyCode::Char('d') if key.modifiers == KeyModifiers::CONTROL => {
                    if layout_engine.current_preset() == LayoutPreset::Dashboard {
                        layout_engine.apply_preset(LayoutPreset::Focus);
                        with_dashboard_state(&shared_state, |state| {
                            state.log(LogLevel::Info, "Switched to focus mode");
                        });
                    } else {
                        layout_engine.apply_preset(LayoutPreset::Dashboard);
                        with_dashboard_state(&shared_state, |state| {
                            state.log(LogLevel::Info, "Switched to dashboard mode");
                        });
                    }
                }
                KeyCode::Char('g') if key.modifiers == KeyModifiers::CONTROL => {
                    let already_in_garden = garden_focused && layout_engine.is_zoomed();
                    if already_in_garden {
                        layout_engine.toggle_zoom();
                        for pane_id in layout_engine.pane_ids() {
                            if layout_engine
                                .get_pane(pane_id)
                                .is_some_and(|p| p.pane_type == PaneType::Chat)
                            {
                                layout_engine.set_focus(pane_id);
                                break;
                            }
                        }
                        with_dashboard_state(&shared_state, |state| {
                            state.log(LogLevel::Info, "Returned from Garden View to Chat");
                        });
                    } else {
                        if !layout_engine.pane_ids().iter().any(|id| {
                            layout_engine
                                .get_pane(*id)
                                .is_some_and(|p| p.pane_type == PaneType::GardenView)
                        }) {
                            layout_engine.apply_preset(LayoutPreset::Dashboard);
                        }
                        for pane_id in layout_engine.pane_ids() {
                            if let Some(pane) = layout_engine.get_pane(pane_id) {
                                if pane.pane_type == PaneType::GardenView {
                                    layout_engine.set_focus(pane_id);
                                    if !layout_engine.is_zoomed() {
                                        layout_engine.toggle_zoom();
                                    }
                                    garden_view.expand_selected();
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Info,
                                            "Opened Garden View (↑↓/jk move, Enter expand, a all, i inspect, Esc/Ctrl+G chat)",
                                        );
                                    });
                                    break;
                                }
                            }
                        }
                    }
                }
                KeyCode::Char('l') if key.modifiers == KeyModifiers::CONTROL => {
                    for pane_id in layout_engine.pane_ids() {
                        if let Some(pane) = layout_engine.get_pane(pane_id) {
                            if pane.pane_type == PaneType::Logs {
                                layout_engine.set_focus(pane_id);
                                layout_engine.toggle_zoom();
                                with_dashboard_state(&shared_state, |state| {
                                    state.log(LogLevel::Info, "Toggled logs view");
                                });
                                break;
                            }
                        }
                    }
                }
                // Display pause: incoming display events are held (see the
                // drain loop) and replayed here on resume. The agent itself
                // keeps running — the log line says exactly that.
                KeyCode::Char(' ') if app.state != AppState::Palette && app.input.is_empty() => {
                    paused = !paused;
                    if paused {
                        with_dashboard_state(&shared_state, |state| {
                            state.log(
                                LogLevel::Warning,
                                "Display paused — agent keeps running; updates held",
                            );
                        });
                    } else {
                        // Replay held events through the normal path.
                        for event in held_events.drain(..) {
                            apply_agent_event(&mut app, &mut pending_permission, &event);
                            with_dashboard_state(&shared_state, |state| state.process_event(event));
                        }
                        needs_redraw = true;
                        with_dashboard_state(&shared_state, |state| {
                            state.log(LogLevel::Info, "Display resumed");
                        });
                    }
                }
                KeyCode::Char('z') if !in_input_mode => {
                    layout_engine.toggle_zoom();
                }
                // Animation speed controls — only when NOT typing, so these
                // characters reach the input editor while the chat has focus.
                KeyCode::Char('+') | KeyCode::Char('=') if !in_input_mode => {
                    app.on_plus();
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, &app.status);
                    });
                }
                KeyCode::Char('-') | KeyCode::Char('_') if !in_input_mode => {
                    app.on_minus();
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, &app.status);
                    });
                }
                KeyCode::Tab => {
                    layout_engine.focus_next();
                    on_pane_focus_changed(&layout_engine, &mut garden_view, &shared_state);
                }
                KeyCode::BackTab => {
                    layout_engine.focus_prev();
                    on_pane_focus_changed(&layout_engine, &mut garden_view, &shared_state);
                }
                KeyCode::Char('1') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::Focus);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Focus");
                    });
                }
                KeyCode::Char('2') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::Coding);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Coding");
                    });
                }
                KeyCode::Char('3') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::Debugging);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Debugging");
                    });
                }
                KeyCode::Char('4') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::Review);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Review");
                    });
                }
                KeyCode::Char('5') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::Explore);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Explore");
                    });
                }
                KeyCode::Char('6') if key.modifiers == KeyModifiers::ALT => {
                    layout_engine.apply_preset(LayoutPreset::FullWorkspace);
                    with_dashboard_state(&shared_state, |state| {
                        state.log(LogLevel::Info, "Layout: Full Workspace");
                    });
                }
                KeyCode::Enter
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help)
                        && app.state != AppState::Palette
                        && app.is_input_editable()
                        && key
                            .modifiers
                            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                {
                    app.on_char('\n');
                }
                KeyCode::Char('j')
                    if key.modifiers == KeyModifiers::CONTROL
                        && should_route_key_to_chat_input(chat_focused, &app.state, show_help)
                        && app.state != AppState::Palette
                        && app.is_input_editable() =>
                {
                    app.on_char('\n');
                }
                KeyCode::Enter
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help)
                        || (!show_help && matches!(app.state, AppState::Confirming(_))) =>
                {
                    let submitted = app.on_enter();
                    if app.should_quit {
                        cancel_token.store(true, Ordering::Relaxed);
                        with_dashboard_state(&shared_state, |state| {
                            state.log(LogLevel::Info, "Shutting down...");
                        });
                        break;
                    }
                    if let Some(input) = submitted {
                        let treat_as_slash = should_treat_tui_input_as_slash(
                            &input,
                            task_control.has_pending_clarification(),
                            app.skill_registry.as_ref(),
                        );
                        if !treat_as_slash && task_control.has_pending_clarification() {
                            app.add_user_message(&input);
                            if task_control.submit_clarification_answer(&input) {
                                app.add_system_message("📨 Sent clarification reply to agent.");
                                with_dashboard_state(&shared_state, |state| {
                                    state.status_message = "Agent working...".to_string();
                                    state.log(
                                        LogLevel::Info,
                                        &format!(
                                            "Submitted clarification reply: {}",
                                            truncate_for_display(&input, 50)
                                        ),
                                    );
                                });
                                continue;
                            }
                        }
                        if treat_as_slash {
                            // Handle slash commands locally (with forgiving typo/alias resolution)
                            let parts: Vec<&str> = input.trim_start().splitn(2, ' ').collect();
                            let raw_cmd = parts[0];
                            let arg = parts.get(1).copied().unwrap_or("");
                            let (cmd, corrected_to) = resolve_forgiving_slash_command(raw_cmd);
                            if let Some(canon) = corrected_to {
                                with_dashboard_state(&shared_state, |state| {
                                    state.log(
                                        LogLevel::Info,
                                        &format!("Auto-resolved '{raw_cmd}' → '{canon}'"),
                                    );
                                });
                            }
                            let forwarded_input = if arg.is_empty() {
                                if matches!(
                                    raw_cmd,
                                    "/scout" | "/gemma" | "/functiongemma" | "/failover"
                                ) {
                                    "/endpoint scout".to_string()
                                } else {
                                    cmd.to_string()
                                }
                            } else {
                                format!("{cmd} {arg}")
                            };
                            match cmd {
                                "/tips" => {
                                    let guide = App::format_tips_guide(arg);
                                    app.add_system_message(&guide);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Displayed Tips & Tricks guide");
                                    });
                                }
                                "/copy" => {
                                    copy_target_to_clipboard(
                                        arg,
                                        &cwd,
                                        &mut app,
                                        &garden_view,
                                        &shared_state,
                                    );
                                }
                                "/paste" => {
                                    let effective_arg =
                                        if matches!(raw_cmd, "/image" | "/img" | "/screenshot")
                                            && arg.trim().is_empty()
                                        {
                                            "image"
                                        } else {
                                            arg
                                        };
                                    paste_clipboard_or_image(
                                        effective_arg,
                                        &cwd,
                                        &mut app,
                                        &shared_state,
                                    );
                                }
                                "/export" => {
                                    export_session_data(
                                        arg,
                                        &cwd,
                                        &mut app,
                                        &garden_view,
                                        &shared_state,
                                    );
                                }
                                "/import" => {
                                    import_data_into_chat(arg, &cwd, &mut app, &shared_state);
                                }
                                "/mouse" => {
                                    let next_capture =
                                        with_dashboard_state(&shared_state, |state| {
                                            let next = next_mouse_capture_for_command(
                                                raw_cmd,
                                                arg,
                                                state.mouse_capture_enabled,
                                            );
                                            state.mouse_capture_enabled = next;
                                            next
                                        });
                                    let _ = terminal.set_mouse_capture(next_capture);
                                    let msg = if next_capture {
                                        "🖱️ Mouse mode: **INTERACTIVE UI (`MouseCapture ON`)** — Left-click focuses panes & Garden items, scroll wheel scrolls, **Right-click copies any pane's text to clipboard**. Press `Ctrl+M` or `/mouse select` for native mouse text selection."
                                    } else {
                                        "🖱️ Mouse mode: **NATIVE TEXT SELECT (`MouseCapture OFF`)** — Drag with your mouse cursor to highlight & copy text anywhere on screen. Press `Ctrl+M` or `/mouse ui` to restore TUI pane clicking."
                                    };
                                    app.add_system_message(msg);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.status_message = if next_capture {
                                            "Mouse: UI Clicks + Right-Click Copy".to_string()
                                        } else {
                                            "Mouse: Native Text Select (Ctrl+M)".to_string()
                                        };
                                        state.log(
                                            LogLevel::Info,
                                            if next_capture {
                                                "Mouse capture enabled (UI click mode)"
                                            } else {
                                                "Mouse capture disabled (native text selection mode)"
                                            },
                                        );
                                    });
                                }
                                "/garden" => {
                                    let sub = arg.trim().to_ascii_lowercase();
                                    match sub.as_str() {
                                        "status" | "summary" | "report" => {
                                            app.add_system_message(&garden_view.summary_report());
                                            with_dashboard_state(&shared_state, |state| {
                                                state.log(
                                                    LogLevel::Info,
                                                    "Displayed Garden View status report",
                                                );
                                            });
                                        }
                                        "rescan" | "scan" | "refresh" => {
                                            garden_scan_gen = garden_scan_gen.wrapping_add(1);
                                            let scanned = crate::ui::garden::scan_directory(&cwd);
                                            let tended = scanned.tended_fraction();
                                            garden_view.set_garden(scanned);
                                            garden_view.ensure_any_expanded();
                                            if let Some(health) = tended {
                                                with_dashboard_state(&shared_state, |state| {
                                                    state.process_event(
                                                        TuiEvent::GardenHealthUpdate { health },
                                                    );
                                                });
                                            }
                                            app.add_system_message(&garden_view.summary_report());
                                            with_dashboard_state(&shared_state, |state| {
                                                state.log(
                                                    LogLevel::Info,
                                                    "Rescanned workspace garden",
                                                );
                                            });
                                        }
                                        _ => {
                                            if sub == "expand" || sub == "all" {
                                                garden_view.toggle_expand_all();
                                            } else {
                                                garden_view.expand_selected();
                                            }
                                            if !layout_engine.pane_ids().iter().any(|id| {
                                                layout_engine.get_pane(*id).is_some_and(|p| {
                                                    p.pane_type == PaneType::GardenView
                                                })
                                            }) {
                                                layout_engine.apply_preset(LayoutPreset::Dashboard);
                                            }
                                            for pane_id in layout_engine.pane_ids() {
                                                if layout_engine.get_pane(pane_id).is_some_and(
                                                    |p| p.pane_type == PaneType::GardenView,
                                                ) {
                                                    layout_engine.set_focus(pane_id);
                                                    if !layout_engine.is_zoomed() {
                                                        layout_engine.toggle_zoom();
                                                    }
                                                    break;
                                                }
                                            }
                                            app.add_system_message(
                                                "🌳 Opened interactive Garden Explorer (`↑/↓/j/k` navigate · `Enter` expand/collapse · `a` expand all · `i` inspect in chat · `r` rescan · `Esc`/`Ctrl+G` return to chat). Run `/garden status` for a text report.",
                                            );
                                            with_dashboard_state(&shared_state, |state| {
                                                state.log(
                                                    LogLevel::Info,
                                                    "Opened interactive Garden View",
                                                );
                                            });
                                        }
                                    }
                                }
                                "/clear" => {
                                    app.clear_chat();
                                    // Also reset the Agent's model conversation so a
                                    // cleared chat truly starts fresh, not just the view.
                                    let _ = user_input_tx.send("/clear".to_string());
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Chat cleared");
                                    });
                                }
                                c if crate::input::command_registry::is_exit_command(c) => {
                                    // Same as the q-key quit: cancel the
                                    // in-flight agent task before leaving so
                                    // it cannot keep billing after exit.
                                    cancel_token.store(true, Ordering::Relaxed);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Quit requested via command");
                                    });
                                    let _ = user_input_tx.send("quit".to_string());
                                    break;
                                }
                                "/help" => {
                                    app.add_system_message(
                                            "Available commands:\n\
                                             \n\
                                             Session & Data I/O:\n  \
                                               /help                    -- Show this help\n  \
                                               /tips [data|chat|garden|phi|safety] -- Interactive Tips & Tricks Playbook\n  \
                                               /garden [open|status|rescan|expand] -- Interactive Codebase Garden Explorer (Ctrl+G)\n  \
                                               /copy [last|transcript|logs|code|garden] -- Copy clean text to clipboard (Ctrl+O / Right-Click)\n  \
                                               /paste [text|image|<path>] -- Paste text, file path, or clipboard screenshot (Ctrl+V)\n  \
                                               /export [transcript|json|logs|garden|all] [path] -- Export session to disk & clipboard\n  \
                                               /import <path>           -- Import file, session JSON, or image into chat\n  \
                                               /mouse [select|ui|toggle] -- Toggle native mouse drag-select vs UI clicking (Ctrl+M)\n  \
                                               /quit, /exit, /q         -- Quit the TUI\n  \
                                               /clear                   -- Clear chat history\n  \
                                               /status                  -- Show agent, memory & sandbox status\n  \
                                               /stats                   -- Show session & memory statistics\n  \
                                               /queue [list|clear|drop] -- Manage messages queued while agent is running\n  \
                                               /cost                    -- Show session token usage\n  \
                                               /ctx                     -- Show context usage\n\
                                             \n\
                                             Recovery, Safety & Isolation:\n  \
                                               /yolo [on|off]           -- Toggle or set YOLO mode (default: ON; Ctrl+Y)\n  \
                                               /mode [mode]             -- Cycle or set mode (normal|yolo|auto-edit|daemon)\n  \
                                               /unstuck [nudge|reset]   -- Nudge or recover a stuck/looping agent (Ctrl+U)\n  \
                                               /rollback [edit|stash|status] -- Undo last edit or git stash recovery (Ctrl+Z)\n  \
                                               /sandbox [on|off|status|run <cmd>] -- Safe container isolation for code dev (Ctrl+K)\n  \
                                               /endpoint [status|scout|gemma|<url>] -- Scout & failover to live endpoint via FunctionGemma\n  \
                                               /model [<name>]          -- Show or hot-switch model profile\n  \
                                               /phi [hunt|screen|terminal|endpoint|arena|status] -- Phi Fox visual & multi-terminal meta-agent (Ctrl+F)\n\
                                             \n\
                                             Plan Mode:\n  \
                                               /plan                    -- Enter plan mode (read-only tools only)\n  \
                                               /execute                 -- Approve plan and start execution\n  \
                                               /modify                  -- Exit plan mode without executing\n\
                                             \n\
                                             Git & Skills:\n  \
                                               /diff                    -- Show git diff --stat\n  \
                                               /git                     -- Show git status\n  \
                                               /skills                  -- List available skills (/<skill> to run)\n\
                                             \n\
                                             Keyboard: Enter (send/queue), Ctrl+O (/copy), Ctrl+V (/paste text/image), Ctrl+M (mouse select toggle), Ctrl+Y (YOLO), Ctrl+U (unstuck), Ctrl+Z (rollback), Ctrl+K (sandbox), Ctrl+F (Phi Fox), Ctrl+G (Garden), Esc (cancel), Ctrl+T (tasks), Tab (cycle panes)"
                                        );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Displayed help text");
                                    });
                                }
                                "/status" => {
                                    let status_msg = with_dashboard_state(&shared_state, |state| {
                                        state.refresh_memory_stats();
                                        let mode = if app.verbose { "verbose" } else { "compact" };
                                        let exec_mode = state.execution_mode;
                                        let msg_count = app.messages.len();
                                        let tokens = state.tokens_used;
                                        let connected = if state.connected {
                                            "connected"
                                        } else {
                                            "disconnected"
                                        };
                                        let sandbox = if task_control.is_sandbox_enabled() {
                                            "sandbox: ON"
                                        } else {
                                            "sandbox: off"
                                        };
                                        let queued = task_control.queued_message_count();
                                        let disk_fmt = if state.disk_free_gb < 10.0 {
                                            format!("{:.1}GB", state.disk_free_gb)
                                        } else {
                                            format!("{:.0}GB", state.disk_free_gb)
                                        };
                                        format!(
                                            "Status: {} mode, {} output, {} messages, {} queued, {} tokens used, RSS {}MB ({}% RAM), {} disk free, {}, {}",
                                            exec_mode, mode, msg_count, queued, tokens, state.process_rss_mb, state.system_mem_pct, disk_fmt, sandbox, connected
                                        )
                                    });
                                    app.add_system_message(&status_msg);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Displayed status");
                                    });
                                }
                                "/stats" => {
                                    let stats_msg = with_dashboard_state(&shared_state, |state| {
                                        state.refresh_memory_stats();
                                        let elapsed = state.elapsed_formatted();
                                        let tokens = state.tokens_used;
                                        let msg_count = app.messages.len();
                                        let tool_count = state.tool_calls;
                                        format!(
                                            "Session statistics:\n  \
                                                 Elapsed time:  {}\n  \
                                                 Messages:      {} ({} queued)\n  \
                                                 Tokens used:   {}\n  \
                                                 Tool calls:    {}\n  \
                                                 Memory (RSS):  {} MB (System: {:.1}/{:.1} GB, {}%)\n  \
                                                 Disk free:     {:.1} GB\n  \
                                                 Sandbox:       {}\n  \
                                                 Mode:          {}\n  \
                                                 Model:         {}",
                                            elapsed,
                                            msg_count,
                                            task_control.queued_message_count(),
                                            tokens,
                                            tool_count,
                                            state.process_rss_mb,
                                            state.system_mem_used_gb,
                                            state.system_mem_total_gb,
                                            state.system_mem_pct,
                                            state.disk_free_gb,
                                            if task_control.is_sandbox_enabled() {
                                                "ON (container isolated)"
                                            } else {
                                                "OFF (host workspace)"
                                            },
                                            state.execution_mode,
                                            state.model
                                        )
                                    });
                                    app.add_system_message(&stats_msg);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Displayed session stats");
                                    });
                                }
                                "/queue" => {
                                    let sub_parts: Vec<&str> = arg.trim().splitn(2, ' ').collect();
                                    let sub = sub_parts.first().copied().unwrap_or("");
                                    let sub_arg = sub_parts.get(1).copied().unwrap_or("").trim();
                                    match sub {
                                        "" | "list" | "ls" => {
                                            let items = task_control.list_queued_messages();
                                            if items.is_empty() {
                                                app.add_system_message(
                                                    "📨 Message queue is empty. Type and press Enter while the agent is processing to queue follow-up requests.",
                                                );
                                            } else {
                                                let mut lines = vec![format!(
                                                    "📨 Queued messages ({}) — will be injected at the next step:",
                                                    items.len()
                                                )];
                                                for (i, item) in items.iter().enumerate() {
                                                    lines.push(format!("  {}. {}", i + 1, item));
                                                }
                                                lines.push(
                                                    "Use `/queue drop <n>` or `/queue clear` to remove.".to_string(),
                                                );
                                                app.add_system_message(&lines.join("\n"));
                                            }
                                        }
                                        "clear" | "flush" => {
                                            let removed = task_control.clear_queued_messages();
                                            with_dashboard_state(&shared_state, |state| {
                                                state.queued_count = 0;
                                                state.log(
                                                    LogLevel::Info,
                                                    &format!("Cleared {removed} queued message(s)"),
                                                );
                                            });
                                            app.add_system_message(&format!(
                                                "🧹 Cleared {removed} queued message(s)."
                                            ));
                                        }
                                        "drop" | "rm" | "del" => {
                                            if let Ok(idx1) = sub_arg.parse::<usize>() {
                                                if idx1 >= 1 {
                                                    if let Some(dropped) =
                                                        task_control.drop_queued_message(idx1 - 1)
                                                    {
                                                        let rem =
                                                            task_control.queued_message_count();
                                                        with_dashboard_state(
                                                            &shared_state,
                                                            |state| {
                                                                state.queued_count = rem;
                                                            },
                                                        );
                                                        app.add_system_message(&format!(
                                                            "🗑️ Dropped queued message #{idx1}: {dropped}"
                                                        ));
                                                    } else {
                                                        app.add_system_message(&format!(
                                                            "No queued message at index #{idx1}."
                                                        ));
                                                    }
                                                } else {
                                                    app.add_system_message(
                                                        "Usage: /queue drop <1-based-index>",
                                                    );
                                                }
                                            } else {
                                                app.add_system_message(
                                                    "Usage: /queue drop <1-based-index>",
                                                );
                                            }
                                        }
                                        _ => {
                                            let msg = arg.trim();
                                            let count = task_control.enqueue_user_message(msg);
                                            with_dashboard_state(&shared_state, |state| {
                                                state.queued_count = count;
                                                state.log(
                                                    LogLevel::Info,
                                                    &format!(
                                                        "Queued message #{count}: {}",
                                                        truncate_for_display(msg, 48)
                                                    ),
                                                );
                                            });
                                            app.add_system_message(&format!(
                                                "📨 Queued (#{count}): {msg}"
                                            ));
                                        }
                                    }
                                }
                                "/unstuck" => {
                                    let sub = arg.trim().to_ascii_lowercase();
                                    match sub.as_str() {
                                        "reset" | "abort" | "hard" => {
                                            cancel_token.store(true, Ordering::Relaxed);
                                            let _ =
                                                user_input_tx.send("/unstuck reset".to_string());
                                            app.clear_streaming();
                                            app.clear_progress();
                                            app.state = AppState::Chatting;
                                            with_dashboard_state(&shared_state, |state| {
                                                state.status_message =
                                                    "Unstuck (reset)".to_string();
                                                state.log(
                                                    LogLevel::Warning,
                                                    "Hard unstuck reset: cancelled active step and restored input state",
                                                );
                                            });
                                            app.add_system_message(
                                                "🛠️ Hard unstuck complete — cancelled active step, compacted stale state, and restored chat input.",
                                            );
                                        }
                                        _ => {
                                            let custom = arg.trim();
                                            let directive = if custom.is_empty()
                                                || custom == "nudge"
                                            {
                                                "STOP repeating the current approach. Diagnose why you are stuck, summarize what failed in 2 lines, and switch to a simpler, direct strategy or ask the user for clarification."
                                            } else {
                                                custom
                                            };
                                            if app.state == AppState::RunningTask {
                                                let count =
                                                    task_control.enqueue_user_message(directive);
                                                with_dashboard_state(&shared_state, |state| {
                                                    state.queued_count = count;
                                                    state.log(
                                                        LogLevel::Warning,
                                                        "Queued unstuck recovery directive",
                                                    );
                                                });
                                                app.add_system_message(
                                                    "⚡ Unstuck directive queued for the next step boundary. Use `/unstuck reset` (or Esc) to abort the current step immediately.",
                                                );
                                            } else {
                                                let _ = user_input_tx
                                                    .send(format!("/unstuck {directive}"));
                                                app.add_system_message(
                                                    "⚡ Unstuck directive recorded in conversation context and compacted stale turns.",
                                                );
                                            }
                                        }
                                    }
                                }
                                "/rollback" => {
                                    let sub = arg.trim();
                                    let cmd_to_send = if sub.is_empty() {
                                        "/rollback edit".to_string()
                                    } else {
                                        format!("/rollback {sub}")
                                    };
                                    let _ = user_input_tx.send(cmd_to_send);
                                    app.add_system_message(
                                        "⏪ Executing rollback (results in Logs panel). Modes: `/rollback edit` (undo last agent edit), `/rollback stash` (stash uncommitted git changes cleanly), `/rollback status` (inspect working tree & checkpoints).",
                                    );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Warning,
                                            &format!("Rollback requested: /rollback {sub}"),
                                        );
                                    });
                                }
                                "/sandbox" => {
                                    let sub = arg.trim();
                                    let sub_lower = sub.to_ascii_lowercase();
                                    match sub_lower.as_str() {
                                        "" | "status" => {
                                            let enabled = task_control.is_sandbox_enabled();
                                            let runtime = detect_container_runtime();
                                            app.add_system_message(&format!(
                                                "📦 Container Sandbox Status:\n  \
                                                 Active:   {} (toggle with `/sandbox on|off` or Ctrl+K)\n  \
                                                 Runtime:  {}\n  \
                                                 Profile:  `--rm --network none --memory 4g --cpus 2 --cap-drop ALL --security-opt no-new-privileges -v <cwd>:/workspace:rw`\n  \
                                                 Run cmd:  `/sandbox run <cmd>` (or `!<cmd>` when sandbox is ON)",
                                                if enabled { "ON" } else { "OFF" },
                                                runtime.unwrap_or("not detected (install docker or podman)")
                                            ));
                                        }
                                        "on" | "true" | "1" | "enable" => {
                                            task_control.set_sandbox_enabled(true);
                                            let runtime = detect_container_runtime();
                                            with_dashboard_state(&shared_state, |state| {
                                                state.sandbox_enabled = true;
                                                state.log(
                                                    LogLevel::Info,
                                                    "Container sandbox enabled",
                                                );
                                            });
                                            let _ = user_input_tx.send("/sandbox on".to_string());
                                            app.add_system_message(&format!(
                                                "📦 Container sandbox ENABLED (runtime: {}). `!cmd` and `/sandbox run <cmd>` will execute inside an isolated container.",
                                                runtime.unwrap_or("docker/podman not found on PATH")
                                            ));
                                        }
                                        "off" | "false" | "0" | "disable" => {
                                            task_control.set_sandbox_enabled(false);
                                            with_dashboard_state(&shared_state, |state| {
                                                state.sandbox_enabled = false;
                                                state.log(
                                                    LogLevel::Info,
                                                    "Container sandbox disabled",
                                                );
                                            });
                                            let _ = user_input_tx.send("/sandbox off".to_string());
                                            app.add_system_message(
                                                "📦 Container sandbox DISABLED — commands run on host workspace.",
                                            );
                                        }
                                        _ if sub_lower.starts_with("run ") => {
                                            let _ = user_input_tx.send(format!("/sandbox {sub}"));
                                            app.add_system_message(&format!(
                                                "📦 Running in isolated container sandbox: `{}` (output → Logs panel)",
                                                sub.strip_prefix("run ").unwrap_or(sub).trim()
                                            ));
                                        }
                                        _ => {
                                            app.add_system_message(
                                                "Usage: /sandbox [on|off|status|run <cmd>] (or press Ctrl+K to toggle)",
                                            );
                                        }
                                    }
                                }
                                "/workflow" => {
                                    let sub = arg.trim();
                                    let (verb, rest) = sub.split_once(' ').unwrap_or((sub, ""));
                                    let verb_lower = verb.to_ascii_lowercase();
                                    match verb_lower.as_str() {
                                        "" | "list" | "status" => {
                                            let mut swl_files = Vec::new();
                                            let workflows_dir = cwd.join("workflows");
                                            if let Ok(entries) = std::fs::read_dir(&workflows_dir) {
                                                for entry in entries.flatten() {
                                                    let p = entry.path();
                                                    if p.extension()
                                                        .and_then(|e| e.to_str())
                                                        .is_some_and(|e| {
                                                            matches!(e, "swl" | "yml" | "yaml")
                                                        })
                                                    {
                                                        if let Some(name) =
                                                            p.file_name().and_then(|n| n.to_str())
                                                        {
                                                            swl_files
                                                                .push(format!("workflows/{name}"));
                                                        }
                                                    }
                                                }
                                            }
                                            swl_files.sort();
                                            let files_list = if swl_files.is_empty() {
                                                "none in workflows/ (create one with `/workflow init <name>`)".to_string()
                                            } else {
                                                swl_files.join(", ")
                                            };
                                            app.add_system_message(&format!(
                                                "🔁 Agentic Workflow Manager (`/workflow` | `/wf`):\n  \
                                                 • Built-in multi-stage presets (auto-queued into live pipeline):\n    \
                                                   `/workflow tdd <goal>`           — Stage 1: Failing test → Stage 2: Implement → Stage 3: Verify\n    \
                                                   `/workflow bugfix <goal>`        — Stage 1: Reproduce & root-cause → Stage 2: Fix → Stage 3: Regression test\n    \
                                                   `/workflow contained-dev <goal>` — Enables 📦 Container Sandbox (`--network none --cap-drop ALL`) + Plan → Code → Verify\n    \
                                                   `/workflow redteam <goal>`       — Stage 1: Threat surface → Stage 2: Exploit/Safety check → Stage 3: Harden\n    \
                                                   `/workflow phi <goal>`           — 🦊 Phi Fox Meta-Agent: Visual Screen + Multi-Terminal + Cross-Environment Bug Hunt\n    \
                                                   `/workflow ship <goal>`          — Stage 1: fmt/clippy/test gate → Stage 2: Docs/changelog → Stage 3: Release check\n  \
                                                 • Workspace SWL/YAML workflows: {}\n  \
                                                 • Scaffold new SWL workflow: `/workflow init <name>`\n  \
                                                 • CLI workflow runner: `selfware workflow run <file.swl> [--resume <run_id>]`",
                                                files_list
                                            ));
                                        }
                                        "init" => match validate_workflow_init_name(rest) {
                                            Err(err_msg) => {
                                                app.add_system_message(err_msg);
                                                with_dashboard_state(&shared_state, |state| {
                                                    state.log(LogLevel::Warning, err_msg);
                                                });
                                            }
                                            Ok(safe_name) => {
                                                let dir = cwd.join("workflows");
                                                let target = dir.join(format!("{safe_name}.swl"));
                                                let template = format!(
                                                    "version: \"2.0\"\nname: {safe_name}\ndescription: \"Multi-stage agentic workflow generated from TUI\"\n\nagents:\n  planner:\n    model: default\n    role: \"Scope and plan the task\"\n  builder:\n    model: default\n    role: \"Implement and verify changes\"\n\nworkflows:\n  main:\n    type: sequential\n    steps:\n      - name: plan\n        agent: planner\n        prompt: \"Analyze workspace and produce a concise implementation plan.\"\n      - name: implement\n        agent: builder\n        prompt: \"Execute the plan and verify with tests.\"\n"
                                                );
                                                match write_tui_file_safely(
                                                    &target,
                                                    template.as_bytes(),
                                                    0o644,
                                                ) {
                                                    Ok(()) => {
                                                        app.add_system_message(&format!(
                                                            "✨ Scaffolded SWL workflow at `workflows/{safe_name}.swl`. Run with `selfware workflow validate workflows/{safe_name}.swl` or `selfware workflow run workflows/{safe_name}.swl`."
                                                        ));
                                                    }
                                                    Err(e) => {
                                                        app.add_system_message(&format!(
                                                            "⚠️ Failed to write workflow file: {e}"
                                                        ));
                                                    }
                                                }
                                            }
                                        },
                                        "tdd" | "bugfix" | "contained-dev" | "redteam" | "phi"
                                        | "ship" | "preset" => {
                                            let (preset_name, goal) = if verb_lower == "preset" {
                                                rest.trim()
                                                    .split_once(' ')
                                                    .unwrap_or((rest.trim(), ""))
                                            } else {
                                                (verb_lower.as_str(), rest.trim())
                                            };
                                            if goal.is_empty() && preset_name != "phi" {
                                                app.add_system_message(&format!(
                                                    "Usage: `/workflow {preset_name} <goal>` — e.g. `/workflow {preset_name} fix timeout handling in client`"
                                                ));
                                            } else {
                                                let effective_goal = if goal.is_empty() {
                                                    "find cross-environment bugs across terminals, visual screen capture, and container sandboxes"
                                                } else {
                                                    goal
                                                };
                                                if preset_name == "contained-dev" {
                                                    task_control.set_sandbox_enabled(true);
                                                    with_dashboard_state(&shared_state, |state| {
                                                        state.sandbox_enabled = true;
                                                        state.log(LogLevel::Info, "Container sandbox auto-enabled for contained-dev workflow");
                                                    });
                                                }
                                                let stages: Vec<String> = match preset_name {
                                                    "tdd" => vec![
                                                        format!("[Workflow: TDD — Stage 1/3 (Red)] Write or identify a focused failing test for: {effective_goal}"),
                                                        format!("[Workflow: TDD — Stage 2/3 (Green)] Implement the minimal code change to make the test pass for: {effective_goal}"),
                                                        format!("[Workflow: TDD — Stage 3/3 (Refactor & Verify)] Run tests, check edge cases, and summarize verification for: {effective_goal}"),
                                                    ],
                                                    "bugfix" => vec![
                                                        format!("[Workflow: Bugfix — Stage 1/3 (Diagnose)] Locate the root cause and cite exact file:line for: {effective_goal}"),
                                                        format!("[Workflow: Bugfix — Stage 2/3 (Fix)] Apply the minimal fix and sweep sibling files for the same bug class: {effective_goal}"),
                                                        format!("[Workflow: Bugfix — Stage 3/3 (Verify)] Run unit tests and confirm no regressions for: {effective_goal}"),
                                                    ],
                                                    "contained-dev" => vec![
                                                        format!("[Workflow: Contained-Dev (📦 Container Sandbox ON) — Stage 1/3 (Plan)] Inspect files and design a safe implementation plan for: {effective_goal}"),
                                                        format!("[Workflow: Contained-Dev (📦 Container Sandbox ON) — Stage 2/3 (Implement)] Implement changes and run shell verification inside the isolated container for: {effective_goal}"),
                                                        format!("[Workflow: Contained-Dev (📦 Container Sandbox ON) — Stage 3/3 (Audit)] Verify git diff and summarize changes (use `/rollback` if needed) for: {effective_goal}"),
                                                    ],
                                                    "redteam" => vec![
                                                        format!("[Workflow: Red-Team — Stage 1/3 (Surface)] Map trust boundaries, inputs, and safety gates for: {effective_goal}"),
                                                        format!("[Workflow: Red-Team — Stage 2/3 (Probe)] Test boundary conditions, injection vectors, and denied paths for: {effective_goal}"),
                                                        format!("[Workflow: Red-Team — Stage 3/3 (Harden)] Propose or apply hardening fixes and regression tests for: {effective_goal}"),
                                                    ],
                                                    "phi" => vec![
                                                        phi_arena::build_phi_meta_agent_mission("hunt", Some(effective_goal)).1,
                                                        format!("Phi Fox Meta-Agent — Stage 2/3 (Cross-Environment Fix & Hardening): Apply fixes or regression tests for any cross-environment issues discovered for: {effective_goal}"),
                                                        format!("Phi Fox Meta-Agent — Stage 3/3 (Visual & Multi-Terminal Verification): Verify terminal state via `pty_shell` (`list`/`status`), run targeted unit tests, and summarize grounded findings for: {effective_goal}"),
                                                    ],
                                                    _ => vec![
                                                        format!("[Workflow: Ship — Stage 1/3 (Gate)] Verify formatting, clippy, and unit tests for: {effective_goal}"),
                                                        format!("[Workflow: Ship — Stage 2/3 (Polish)] Check docs, config examples, and edge cases for: {effective_goal}"),
                                                        format!("[Workflow: Ship — Stage 3/3 (Summary)] Provide a concise release readiness summary for: {effective_goal}"),
                                                    ],
                                                };
                                                let mut iter = stages.into_iter();
                                                if app.state != AppState::RunningTask {
                                                    if let Some(first) = iter.next() {
                                                        app.add_user_message(&first);
                                                        app.state = AppState::RunningTask;
                                                        let _ = user_input_tx.send(first);
                                                    }
                                                }
                                                let mut queued_total =
                                                    task_control.queued_message_count();
                                                for stage in iter {
                                                    queued_total =
                                                        task_control.enqueue_user_message(stage);
                                                }
                                                with_dashboard_state(&shared_state, |state| {
                                                    state.queued_count = queued_total;
                                                    state.log(
                                                        LogLevel::Info,
                                                        &format!("Launched 3-stage '{preset_name}' workflow ({queued_total} stage(s) queued)"),
                                                    );
                                                });
                                                app.add_system_message(&format!(
                                                    "🔁 Started 3-stage `{preset_name}` workflow! Stage 1 is running and remaining stages are queued (`{queued_total}` in `/queue`). Use `/queue` to inspect, `/unstuck` if stalled, or `/rollback` to revert."
                                                ));
                                            }
                                        }
                                        _ => {
                                            app.add_system_message(
                                                "Usage: `/workflow [list | init <name> | tdd <goal> | bugfix <goal> | contained-dev <goal> | redteam <goal> | ship <goal>]`",
                                            );
                                        }
                                    }
                                }
                                "/yolo" => {
                                    let arg_norm = arg.trim().to_ascii_lowercase();
                                    let target_mode = match arg_norm.as_str() {
                                        "" | "toggle" => {
                                            Some(with_dashboard_state(&shared_state, |state| {
                                                match state.execution_mode {
                                                    crate::config::ExecutionMode::Yolo => {
                                                        crate::config::ExecutionMode::Normal
                                                    }
                                                    _ => crate::config::ExecutionMode::Yolo,
                                                }
                                            }))
                                        }
                                        "on" | "true" | "1" | "enable" => {
                                            Some(crate::config::ExecutionMode::Yolo)
                                        }
                                        "off" | "false" | "0" | "disable" | "normal" => {
                                            Some(crate::config::ExecutionMode::Normal)
                                        }
                                        _ => None,
                                    };
                                    match target_mode {
                                        Some(next_mode) => {
                                            with_dashboard_state(&shared_state, |state| {
                                                state.execution_mode = next_mode;
                                                state.status_message =
                                                    format!("Mode: {}", next_mode);
                                                let level = if next_mode
                                                    == crate::config::ExecutionMode::Yolo
                                                {
                                                    LogLevel::Warning
                                                } else {
                                                    LogLevel::Info
                                                };
                                                state.log(
                                                    level,
                                                    &format!("Execution mode set to {}", next_mode),
                                                );
                                            });
                                            let _ =
                                                user_input_tx.send(format!("/mode {}", next_mode));
                                            let msg = match next_mode {
                                                crate::config::ExecutionMode::Yolo => {
                                                    "⚡ YOLO mode enabled — all tools auto-approved (hard safety floor still active). Use /yolo off or Ctrl+Y to return to normal mode."
                                                }
                                                _ => {
                                                    "🟢 Normal mode restored — mutating tools will ask for confirmation."
                                                }
                                            };
                                            app.add_system_message(msg);
                                        }
                                        None => {
                                            app.add_system_message(
                                                "Usage: /yolo [on|off] — toggle or set YOLO mode",
                                            );
                                        }
                                    }
                                }
                                "/mode" => {
                                    let target_mode = if arg.trim().is_empty() {
                                        Some(with_dashboard_state(&shared_state, |state| {
                                            state.execution_mode.next_mode()
                                        }))
                                    } else {
                                        crate::config::ExecutionMode::parse_user_arg(arg)
                                    };
                                    match target_mode {
                                        Some(next_mode) => {
                                            with_dashboard_state(&shared_state, |state| {
                                                state.execution_mode = next_mode;
                                                state.status_message =
                                                    format!("Mode: {}", next_mode);
                                                let level = matches!(
                                                    next_mode,
                                                    crate::config::ExecutionMode::Yolo
                                                        | crate::config::ExecutionMode::Daemon
                                                )
                                                .then_some(LogLevel::Warning)
                                                .unwrap_or(LogLevel::Info);
                                                state.log(
                                                    level,
                                                    &format!("Execution mode set to {}", next_mode),
                                                );
                                            });
                                            let _ =
                                                user_input_tx.send(format!("/mode {}", next_mode));
                                            app.add_system_message(&format!(
                                                "🔄 Mode switched to: {}\n(Use /mode <normal|auto-edit|yolo|daemon> or Ctrl+Y to change)",
                                                next_mode.description()
                                            ));
                                        }
                                        None => {
                                            app.add_system_message(&format!(
                                                "Unknown mode '{}'. Valid modes: normal, auto-edit, yolo, daemon",
                                                arg.trim()
                                            ));
                                        }
                                    }
                                }
                                "/compact" => {
                                    app.verbose = false;
                                    let _ = user_input_tx.send(input.clone());
                                    app.add_system_message(
                                        "Output mode: compact (context compaction requested)",
                                    );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Switched to compact output");
                                    });
                                }
                                "/verbose" => {
                                    app.verbose = true;
                                    app.add_system_message("Output mode: verbose");
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Switched to verbose output");
                                    });
                                }
                                "/cost" => {
                                    // The agent loop owns the measured
                                    // session fold (every task, main loop +
                                    // side calls, provider-reported cost
                                    // only). This handler used to invent
                                    // "$0.00001 per token" from the dashboard
                                    // counter (0.9.1 field test).
                                    let _ = user_input_tx.send("/cost".to_string());
                                    app.add_system_message(
                                        "Session token usage → log panel (cost shown only when the provider reports it)",
                                    );
                                }
                                "/ctx" => {
                                    // The agent loop owns the measured
                                    // context (conversation tokens of the
                                    // model's window + compaction threshold).
                                    // This handler used to divide the
                                    // session's cumulative token count by a
                                    // hard-coded 128K (0.9.1 field test).
                                    let _ = user_input_tx.send("/ctx".to_string());
                                    app.add_system_message("Context usage → log panel");
                                }
                                "/diff" => {
                                    app.add_system_message("Running git diff --stat...");
                                    let tx = git_cmd_tx.clone();
                                    std::thread::spawn(move || {
                                        let msg = match std::process::Command::new("git")
                                            .sanitized_git(".", GitScope::Internal)
                                            .args(["diff", "--stat"])
                                            .output()
                                        {
                                            Ok(result) => {
                                                let stdout =
                                                    String::from_utf8_lossy(&result.stdout);
                                                let stderr =
                                                    String::from_utf8_lossy(&result.stderr);
                                                if !result.status.success() {
                                                    if !stderr.is_empty() {
                                                        format!(
                                                            "git diff error: {}",
                                                            stderr.trim_end()
                                                        )
                                                    } else {
                                                        format!(
                                                            "git diff failed with {}",
                                                            result.status
                                                        )
                                                    }
                                                } else if stdout.is_empty() {
                                                    "No changes (working tree clean).".to_string()
                                                } else {
                                                    format!(
                                                        "git diff --stat:\n{}",
                                                        stdout.trim_end()
                                                    )
                                                }
                                            }
                                            Err(e) => format!("Failed to run git diff: {}", e),
                                        };
                                        let _ = tx.send(msg);
                                    });
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Ran git diff --stat");
                                    });
                                }
                                "/git" => {
                                    app.add_system_message("Running git status...");
                                    let tx = git_cmd_tx.clone();
                                    std::thread::spawn(move || {
                                        let msg = match std::process::Command::new("git")
                                            .sanitized_git(".", GitScope::Internal)
                                            .args(["status", "--short", "--branch"])
                                            .output()
                                        {
                                            Ok(result) => {
                                                let stdout =
                                                    String::from_utf8_lossy(&result.stdout);
                                                let stderr =
                                                    String::from_utf8_lossy(&result.stderr);
                                                if !result.status.success() {
                                                    if !stderr.is_empty() {
                                                        format!("git error: {}", stderr.trim_end())
                                                    } else {
                                                        format!(
                                                            "git status failed with {}",
                                                            result.status
                                                        )
                                                    }
                                                } else if !stdout.is_empty() {
                                                    format!("git status:\n{}", stdout.trim_end())
                                                } else {
                                                    "git status returned no output.".to_string()
                                                }
                                            }
                                            Err(e) => {
                                                format!("Failed to run git status: {}", e)
                                            }
                                        };
                                        let _ = tx.send(msg);
                                    });
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Ran git status");
                                    });
                                }
                                "/skills" => {
                                    let msg = if let Some(ref registry) = app.skill_registry {
                                        if registry.is_empty() {
                                            "No skills discovered.\n\nPlace skill markdown files in:\n  ~/.selfware/skills/\n  ./.selfware/skills/".to_string()
                                        } else {
                                            let mut lines = vec!["Available skills:".to_string()];
                                            for skill in registry.list() {
                                                let unverified_suffix = if skill.verified {
                                                    ""
                                                } else {
                                                    " (UNVERIFIED)"
                                                };
                                                lines.push(format!(
                                                    "  /{}{} -- {}",
                                                    skill.name,
                                                    unverified_suffix,
                                                    skill.description
                                                ));
                                            }
                                            lines.join("\n")
                                        }
                                    } else {
                                        "Skill registry not initialized.".to_string()
                                    };
                                    app.add_system_message(&msg);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Listed available skills");
                                    });
                                }
                                "/plan" => {
                                    // Send command to agent to enter plan mode
                                    let _ = user_input_tx.send("/plan".to_string());
                                    app.add_system_message(
                                            "🔍 Entering plan mode. The agent will analyze the codebase using only read-only tools.\n\
                                             \n\
                                             Available tools in plan mode:\n  \
                                               • file_read - Read file contents\n  \
                                               • grep_search - Search for patterns\n  \
                                               • glob_find - Find files by pattern\n  \
                                               • directory_tree - Explore directory structure\n  \
                                               • symbol_search - Search for code symbols\n\
                                             \n\
                                             Type your request to generate a plan.\n\
                                             Use /execute to approve the plan, or /modify to cancel."
                                        );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Entered plan mode");
                                    });
                                }
                                "/workers" => {
                                    // Show coordinator worker status
                                    let workers_msg =
                                        with_dashboard_state(&shared_state, |state| {
                                            if state.coordinator_status.is_active {
                                                let phase = &state.coordinator_status.current_phase;
                                                let active =
                                                    state.coordinator_status.active_workers;
                                                let total = state.coordinator_status.total_workers;
                                                if let Some(ref task_id) =
                                                    state.coordinator_status.task_id
                                                {
                                                    format!(
                                                        "👑 Coordinator Mode Active\n\
                                                         Task ID: {}\n\
                                                         Phase: {}\n\
                                                         Workers: {}/{} active",
                                                        task_id, phase, active, total
                                                    )
                                                } else {
                                                    format!(
                                                        "👑 Coordinator Mode Active\n\
                                                         Phase: {}\n\
                                                         Workers: {}/{} active",
                                                        phase, active, total
                                                    )
                                                }
                                            } else {
                                                "Coordinator mode is not available in the TUI.\n\
                                                 The --coordinator flag only applies to the\n\
                                                 `selfware multi-chat` CLI subcommand."
                                                    .to_string()
                                            }
                                        });
                                    app.add_system_message(&workers_msg);
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Displayed worker status");
                                    });
                                }
                                "/guardrails" => {
                                    run_and_record_guardrail_suite(
                                        &mut app,
                                        &shared_state,
                                        phi_arena_pane.as_mut().or(inline_arena_pane.as_mut()),
                                    );
                                }
                                "/survey" | "/upgrade" => {
                                    execute_survey_or_upgrade_command(
                                        raw_cmd,
                                        arg,
                                        &mut app,
                                        &task_control,
                                        &user_input_tx,
                                        &shared_state,
                                    );
                                }
                                "/phi" | "/arena" => {
                                    let sub = arg.trim();
                                    let (sub_verb, sub_rest) =
                                        sub.split_once(' ').unwrap_or((sub, ""));
                                    let sub_lower = sub_verb.to_ascii_lowercase();
                                    if matches!(
                                        sub_lower.as_str(),
                                        "animate" | "animation" | "preview" | "fox" | "showcase"
                                    ) || (raw_cmd == "/fox" && sub_lower.is_empty())
                                    {
                                        app.add_system_message(
                                            &phi_arena::render_fox_animation_showcase(),
                                        );
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(
                                                LogLevel::Info,
                                                "Displayed Phi Fox animation showcase",
                                            );
                                        });
                                    } else if matches!(
                                        sub_lower.as_str(),
                                        "guardrails" | "guardrail" | "security"
                                    ) {
                                        run_and_record_guardrail_suite(
                                            &mut app,
                                            &shared_state,
                                            phi_arena_pane.as_mut().or(inline_arena_pane.as_mut()),
                                        );
                                    } else if is_phi_survey_or_upgrade_subcommand(&sub_lower) {
                                        execute_survey_or_upgrade_command(
                                            raw_cmd,
                                            arg,
                                            &mut app,
                                            &task_control,
                                            &user_input_tx,
                                            &shared_state,
                                        );
                                    } else if matches!(
                                        sub_lower.as_str(),
                                        "providers" | "harness" | "compute"
                                    ) {
                                        app.add_system_message(
                                            &crate::boot::endpoint_scout::format_cross_platform_provider_commands(
                                                "http://localhost:8000/v1",
                                                &app.model,
                                            ),
                                        );
                                    } else if cmd == "/arena" || sub_lower == "arena" {
                                        phi_arena_refreshed = Instant::now();
                                        phi_arena_pane =
                                            Some(phi_arena::PhiArenaPane::new(cwd.clone()));
                                        app.add_system_message(
                                            "🦊 Opened Phi Fox Arena & Meta-Agent Hub (Keys: [m] Meta-Hunt, [s] Screen Audit, [t] Multi-Terminal, [b] Boss Drill, [v] Proof Drill, Esc to close).",
                                        );
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(LogLevel::Info, "Opened Phi Fox Arena");
                                        });
                                    } else if sub_lower == "status" || sub_lower == "help" {
                                        let runtime =
                                            detect_container_runtime().unwrap_or("unavailable");
                                        app.add_system_message(&format!(
                                            "🦊 Phi Fox Meta-Agent (`/phi` | `/fox` | `/meta` | `Ctrl+F`):\n  \
                                             • Visual & Screen Tools: `screen_capture`, `vision_analyze`, `vision_compare`, `computer_screen`, `computer_window`\n  \
                                             • Multi-Terminal Tools:  `pty_shell` (`list`/`start`/`send`/`read`/`status`/`close`), `process_start`, `process_list`, `process_logs`\n  \
                                             • Container Runtime:     {runtime} (`container_run`, `container_exec`, `/sandbox on`)\n  \
                                             • Active Model:          `{}` (run `/endpoint status` or `/endpoint scout` to inspect/switch)\n  \
                                             • Commands:\n    \
                                               `/phi hunt [focus]`     — Launch Cross-Environment Visual & Terminal Bug Hunt\n    \
                                               `/phi screen [focus]`   — Capture screen & run visual window/UI audit\n    \
                                               `/phi terminal [focus]` — Enumerate & orchestrate PTY terminal sessions\n    \
                                               `/phi endpoint`         — Load FunctionGemma 270M to scout & switch to a live endpoint\n    \
                                               `/phi arena`            — Open interactive Phi Fox Arena (`Ctrl+F`)",
                                            app.model,
                                        ));
                                    } else if matches!(
                                        sub_lower.as_str(),
                                        "endpoint"
                                            | "endpoints"
                                            | "scout"
                                            | "gemma"
                                            | "functiongemma"
                                            | "failover"
                                    ) {
                                        let task_terminal = task_control
                                            .snapshot()
                                            .is_some_and(|live| live.state.is_terminal());
                                        if app.state != AppState::RunningTask || task_terminal {
                                            app.add_system_message(
                                                "🦊 Phi Fox loading FunctionGemma 270M to scout and switch to a live endpoint...",
                                            );
                                            let _ =
                                                user_input_tx.send("/endpoint scout".to_string());
                                            with_dashboard_state(&shared_state, |state| {
                                                state.log(
                                                    LogLevel::Info,
                                                    "Phi Fox launched FunctionGemma endpoint scout",
                                                );
                                            });
                                        } else {
                                            let queued_total = task_control
                                                .enqueue_user_message("/endpoint scout");
                                            with_dashboard_state(&shared_state, |state| {
                                                state.queued_count = queued_total;
                                                state.log(
                                                    LogLevel::Info,
                                                    &format!(
                                                        "Phi Fox queued FunctionGemma endpoint scout (#{queued_total})"
                                                    ),
                                                );
                                            });
                                            app.add_system_message(&format!(
                                                "🦊 Queued `/endpoint scout` (#{queued_total} in `/queue`)."
                                            ));
                                        }
                                    } else if sub_lower.is_empty() {
                                        phi_arena_refreshed = Instant::now();
                                        phi_arena_pane =
                                            Some(phi_arena::PhiArenaPane::new(cwd.clone()));
                                        app.add_system_message(
                                            "🦊 Opened Phi Fox Arena & Meta-Agent Hub (`Ctrl+F`). Press `[m]` for Cross-Environment Bug Hunt, `[s]` for Visual Screen Audit, `[t]` for Multi-Terminal Orchestrator, or run `/phi hunt`, `/phi screen`, `/phi terminal`, `/phi status`.",
                                        );
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(LogLevel::Info, "Opened Phi Fox Arena");
                                        });
                                    } else {
                                        let (mode, focus) = match sub_lower.as_str() {
                                            "hunt" | "bugs" | "env" => ("hunt", Some(sub_rest)),
                                            "screen" | "visual" | "vision" => {
                                                ("screen", Some(sub_rest))
                                            }
                                            "terminal" | "terminals" | "pty" => {
                                                ("terminal", Some(sub_rest))
                                            }
                                            _ => ("hunt", Some(sub)),
                                        };
                                        let (label, prompt) =
                                            phi_arena::build_phi_meta_agent_mission(mode, focus);
                                        let task_terminal = task_control
                                            .snapshot()
                                            .is_some_and(|live| live.state.is_terminal());
                                        if app.state != AppState::RunningTask || task_terminal {
                                            app.add_system_message(&format!(
                                                "🦊 Launching {label} (visual screen + PTY terminals + container tools pre-activated)..."
                                            ));
                                            app.add_user_message(&prompt);
                                            app.state = AppState::RunningTask;
                                            let _ = user_input_tx.send(prompt);
                                        } else {
                                            let queued_total =
                                                task_control.enqueue_user_message(prompt);
                                            with_dashboard_state(&shared_state, |state| {
                                                state.queued_count = queued_total;
                                                state.log(
                                                    LogLevel::Info,
                                                    &format!("Queued {label} (#{queued_total})"),
                                                );
                                            });
                                            app.add_system_message(&format!(
                                                "🦊 Queued {label} (#{queued_total} in `/queue`)."
                                            ));
                                        }
                                    }
                                }
                                "/execute" => {
                                    let _ = user_input_tx.send("/execute".to_string());
                                    app.add_system_message(
                                        "✅ Plan approved. Executing modifications...",
                                    );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Plan approved for execution");
                                    });
                                }
                                "/modify" => {
                                    let _ = user_input_tx.send("/modify".to_string());
                                    app.add_system_message(
                                            "📝 Plan mode cancelled. You can now request changes or enter /plan again."
                                        );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(LogLevel::Info, "Plan mode cancelled");
                                    });
                                }
                                "/subagent" => {
                                    match crate::cli::subagent_cmd::parse_subagent_slash(
                                        &forwarded_input,
                                    ) {
                                        Ok(action) => {
                                            if let Some(ref handle) = supervisor_handle {
                                                if let Ok(rt) =
                                                    tokio::runtime::Handle::try_current()
                                                {
                                                    let sup = handle.supervisor.clone();
                                                    let cfg = handle.config.clone();
                                                    let tx = subagent_cmd_tx.clone();
                                                    rt.spawn(async move {
                                                        let out = crate::cli::subagent_cmd::execute_subagent_slash_command(
                                                            action,
                                                            &sup,
                                                            &cfg,
                                                        )
                                                        .await;
                                                        let _ = tx.send(out);
                                                    });
                                                } else {
                                                    let _ =
                                                        user_input_tx.send(forwarded_input.clone());
                                                }
                                            } else {
                                                let _ = user_input_tx.send(forwarded_input.clone());
                                            }
                                        }
                                        Err(e) => {
                                            app.add_system_message(&format!("❌ {e}"));
                                            with_dashboard_state(&shared_state, |state| {
                                                state.log(
                                                    LogLevel::Warning,
                                                    &format!("Invalid /subagent command: {e}"),
                                                );
                                            });
                                        }
                                    }
                                }
                                "/agents" => {
                                    if let Some(ref handle) = supervisor_handle {
                                        if let Ok(rt) = tokio::runtime::Handle::try_current() {
                                            let sup = handle.supervisor.clone();
                                            let tx = subagent_cmd_tx.clone();
                                            rt.spawn(async move {
                                                let out = crate::cli::subagent_cmd::agents_and_subagents_status_text(&sup).await;
                                                let _ = tx.send(out);
                                            });
                                        } else {
                                            let _ = user_input_tx.send(forwarded_input.clone());
                                        }
                                    } else {
                                        let _ = user_input_tx.send(forwarded_input.clone());
                                    }
                                }
                                "/orchestrate" | "/swarm" => {
                                    if arg.trim().is_empty() {
                                        app.add_system_message(&format!(
                                            "Usage: {cmd} <task> (spawns supervised tool-bearing subagents)"
                                        ));
                                    } else {
                                        app.add_user_message(&forwarded_input);
                                        let _ = user_input_tx.send(forwarded_input.clone());
                                        app.add_system_message(&format!(
                                            "🎛️ {} → multi-agent orchestrator",
                                            cmd
                                        ));
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(
                                                LogLevel::Info,
                                                &format!(
                                                    "Forwarded orchestration command: {}",
                                                    cmd
                                                ),
                                            );
                                        });
                                    }
                                }
                                // Agent-bridged slash commands handled in run_live_agent_tui
                                "/doctor" | "/model" | "/endpoint" | "/undo" | "/redo"
                                | "/resume" | "/review" | "/analyze" | "/explain" | "/scan"
                                | "/mcp" | "/mobile" | "/guide" | "/permissions" | "/bug"
                                | "/journal" | "/memory" | "/tools" => {
                                    if cmd == "/endpoint"
                                        && matches!(
                                            arg.trim().to_ascii_lowercase().as_str(),
                                            "providers" | "harness" | "compute" | "setup"
                                        )
                                    {
                                        app.add_system_message(
                                            &crate::boot::endpoint_scout::format_cross_platform_provider_commands(
                                                "http://localhost:8000/v1",
                                                &app.model,
                                            ),
                                        );
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(
                                                LogLevel::Info,
                                                "Displayed cross-platform provider harness guide",
                                            );
                                        });
                                        continue;
                                    }
                                    let _ = user_input_tx.send(forwarded_input.clone());
                                    if cmd == "/endpoint" {
                                        if forwarded_input == "/endpoint"
                                            || forwarded_input
                                                .eq_ignore_ascii_case("/endpoint status")
                                        {
                                            app.add_system_message(
                                                "🔌 Checking endpoint & model profiles → chat & log panel (run `/endpoint providers` for cross-platform setup commands)",
                                            );
                                        } else {
                                            app.add_system_message(
                                                "🦊 Scouting / switching endpoints → chat & log panel",
                                            );
                                        }
                                    } else {
                                        app.add_system_message(&format!("{} → log panel", cmd));
                                    }
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Info,
                                            &format!("Forwarded command: {}", cmd),
                                        );
                                    });
                                }
                                // CLI-only commands that don't apply in TUI
                                "/spawn" | "/delegate" | "/pipe" | "/batch" | "/schedule"
                                | "/cron" | "/webhook" => {
                                    app.add_system_message(
                                            &format!("{}: This command is only available in CLI interactive mode.", cmd)
                                        );
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Warning,
                                            &format!("CLI-only command attempted: {}", cmd),
                                        );
                                    });
                                }
                                // Dynamic skill execution: /<skill_name>
                                cmd if cmd.starts_with('/') => {
                                    let skill_name = &cmd[1..];
                                    let skill_opt = app
                                        .skill_registry
                                        .as_ref()
                                        .and_then(|r| r.get(skill_name).cloned());
                                    if let Some(skill) = skill_opt {
                                        let prompt = skill.render_with_trust_gate(arg);
                                        let skill_name = skill.name.clone();
                                        let unverified_suffix =
                                            if skill.verified { "" } else { " (UNVERIFIED)" };
                                        app.add_system_message(&format!(
                                            "Activated skill: /{skill_name}{unverified_suffix}",
                                        ));
                                        let user_display = if arg.is_empty() {
                                            format!("/{}", skill_name)
                                        } else {
                                            format!("/{} {}", skill_name, arg)
                                        };
                                        app.add_user_message(&user_display);
                                        let _ = user_input_tx.send(prompt);
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(
                                                LogLevel::Info,
                                                &format!(
                                                    "Activated skill: /{skill_name}{unverified_suffix}"
                                                ),
                                            );
                                        });
                                    } else {
                                        app.add_system_message(&format!(
                                                "Unknown command: {}. Type /help for available commands.",
                                                cmd
                                            ));
                                        with_dashboard_state(&shared_state, |state| {
                                            state.log(
                                                LogLevel::Warning,
                                                &format!("Unknown command: {}", cmd),
                                            );
                                        });
                                    }
                                }
                                _ => {
                                    app.add_system_message(&format!(
                                        "Unknown command: {}. Type /help for available commands.",
                                        cmd
                                    ));
                                    with_dashboard_state(&shared_state, |state| {
                                        state.log(
                                            LogLevel::Warning,
                                            &format!("Unknown command: {}", cmd),
                                        );
                                    });
                                }
                            }
                        } else if app.state == AppState::RunningTask
                            && !task_control
                                .snapshot()
                                .is_some_and(|live| live.state.is_terminal())
                        {
                            // Non-blocking message queue while the agent is processing!
                            app.add_user_message(&input);
                            let count = task_control.enqueue_user_message(&input);
                            app.add_system_message(&format!(
                                "📨 Queued (#{count}) — will be injected into the active run at the next step (or executed right after). Use `/queue list` or `/queue clear` to manage."
                            ));
                            with_dashboard_state(&shared_state, |state| {
                                state.queued_count = count;
                                state.log(
                                    LogLevel::Info,
                                    &format!(
                                        "Queued message #{count}: {}",
                                        truncate_for_display(&input, 50)
                                    ),
                                );
                            });
                        } else {
                            if app.state == AppState::RunningTask {
                                app.clear_progress();
                            }
                            app.add_user_message(&input);
                            let _ = user_input_tx.send(input.clone());
                            with_dashboard_state(&shared_state, |state| {
                                state.log(
                                    LogLevel::Info,
                                    &format!("User: {}", truncate_for_display(&input, 50)),
                                );
                            });
                        }
                    }
                }
                KeyCode::Char('p') if key.modifiers == KeyModifiers::CONTROL => {
                    app.toggle_palette();
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                        && should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_char(c);
                }
                KeyCode::Backspace
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_backspace();
                }
                KeyCode::Delete
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_delete();
                }
                KeyCode::Left
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_left();
                }
                KeyCode::Right
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_right();
                }
                KeyCode::Up
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_up();
                }
                KeyCode::Down
                    if should_route_key_to_chat_input(chat_focused, &app.state, show_help) =>
                {
                    app.on_down();
                }
                KeyCode::Esc => {
                    if show_help {
                        show_help = false;
                        help_scroll = 0;
                    } else if matches!(app.state, AppState::Confirming(_)) {
                        quit_armed_at = None;
                        app.on_escape();
                    } else if layout_engine.is_zoomed() {
                        layout_engine.toggle_zoom();
                    } else if !chat_focused && app.state != AppState::Palette {
                        focus_chat_pane(&mut layout_engine);
                        with_dashboard_state(&shared_state, |state| {
                            state.status_message = "Ready".to_string();
                        });
                    } else if app.state == AppState::RunningTask {
                        if !app.input.is_empty() {
                            app.clear_input();
                            app.status = "Input cleared".into();
                        } else {
                            // Cancel the in-flight agent task for real: the token
                            // is shared with the Agent (wired in
                            // `run_live_agent_tui`) and every cancellation check
                            // in the agent/tool/streaming paths observes it. The
                            // bridge resets it before the next task.
                            cancel_token.store(true, Ordering::Relaxed);
                            if task_control
                                .snapshot()
                                .is_some_and(|live| live.state.is_terminal())
                            {
                                app.clear_progress();
                            }
                            app.add_system_message("⏹ Cancelling current task…");
                            with_dashboard_state(&shared_state, |state| {
                                state.log(LogLevel::Warning, "Task cancellation requested (Esc)");
                            });
                        }
                    } else {
                        quit_armed_at = None;
                        app.on_escape();
                    }
                }
                _ => {}
            }
        }
    }

    cancel_token.store(true, Ordering::Relaxed);
    task_control.set_tui_clarification_enabled(false);
    terminal.restore()?;
    Ok(())
}

/// Whether a background workspace garden scan result for `scan_gen` is still current
/// (ignored if the user triggered a newer `/garden rescan` or `GardenAction::Rescan`).
pub(crate) fn should_accept_background_garden_scan(scan_gen: u64, current_gen: u64) -> bool {
    scan_gen == current_gen
}

/// Whether keyboard typing / editing keys should be routed into `app` (`Chat` input or `Palette`).
pub(crate) fn should_route_key_to_chat_input(
    chat_focused: bool,
    app_state: &AppState,
    show_help: bool,
) -> bool {
    !show_help && (chat_focused || *app_state == AppState::Palette)
}

/// Check if `first_token` (beginning with `/`) is a recognized TUI slash command or skill,
/// so answering an `ask_user` clarification with a Unix file path like `/etc/hosts` routes
/// to `submit_clarification_answer` instead of failing as an unknown slash command.
pub(crate) fn is_known_tui_slash_command(
    first_token: &str,
    skill_registry: Option<&crate::skills::SkillRegistry>,
) -> bool {
    if first_token.contains(['\n', '\r']) || !first_token.starts_with('/') {
        return false;
    }
    let (canon, resolved) = resolve_forgiving_slash_command(first_token);
    if resolved.is_some() || crate::input::command_registry::is_exit_command(canon) {
        return true;
    }
    if matches!(
        canon,
        "/tips"
            | "/copy"
            | "/paste"
            | "/export"
            | "/import"
            | "/mouse"
            | "/garden"
            | "/clear"
            | "/help"
            | "/status"
            | "/stats"
            | "/queue"
            | "/unstuck"
            | "/rollback"
            | "/sandbox"
            | "/workflow"
            | "/yolo"
            | "/mode"
            | "/compact"
            | "/verbose"
            | "/cost"
            | "/ctx"
            | "/diff"
            | "/git"
            | "/skills"
            | "/plan"
            | "/workers"
            | "/guardrails"
            | "/survey"
            | "/upgrade"
            | "/phi"
            | "/arena"
            | "/execute"
            | "/modify"
            | "/doctor"
            | "/model"
            | "/endpoint"
            | "/undo"
            | "/redo"
            | "/resume"
            | "/review"
            | "/analyze"
            | "/explain"
            | "/scan"
            | "/mcp"
            | "/mobile"
            | "/guide"
            | "/permissions"
            | "/bug"
            | "/agents"
            | "/orchestrate"
            | "/swarm"
            | "/subagent"
            | "/journal"
            | "/memory"
            | "/tools"
    ) {
        return true;
    }
    skill_registry.is_some_and(|r| r.get(&canon[1..]).is_some())
}

/// Decide whether an expanded TUI chat input submitted on `Enter` should be
/// routed as a local slash command rather than forwarded as a chat/clarification
/// message. Multiline inputs (including expanded `[Pasted text ...]` chips) and
/// Unix paths like `/tmp/foo.rs` or `/etc/hosts` are never treated as slash
/// commands.
pub(crate) fn should_treat_tui_input_as_slash(
    input: &str,
    has_pending_clarification: bool,
    skill_registry: Option<&crate::skills::SkillRegistry>,
) -> bool {
    if input.contains(['\n', '\r']) {
        return false;
    }
    let trimmed = input.trim_start();
    if !crate::agent::interactive::looks_like_slash_command(trimmed) {
        return false;
    }
    if !has_pending_clarification {
        return true;
    }
    let first_token = trimmed.split_whitespace().next().unwrap_or("");
    is_known_tui_slash_command(first_token, skill_registry)
}

/// Poll `task_control` for an unnotified `ask_user` clarification question and surface
/// it in both Chat and the Dashboard status bar. Returns `true` if a prompt was displayed.
pub(crate) fn poll_tui_clarification(
    task_control: &crate::lifecycle::control::TaskControl,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> bool {
    let Some(question) = task_control.take_unnotified_clarification() else {
        return false;
    };
    let prompt_msg = format!("❓ Agent asks: {question} (reply in chat or type skip)");
    app.add_system_message(&prompt_msg);
    with_dashboard_state(shared_state, |state| {
        state.status_message = truncate_for_display(&prompt_msg, 64);
        state.log(LogLevel::Warning, &prompt_msg);
    });
    true
}

/// Focus the primary `Chat` pane (and unzoom if currently zoomed).
pub(crate) fn focus_chat_pane(layout_engine: &mut LayoutEngine) {
    if layout_engine.is_zoomed() {
        layout_engine.toggle_zoom();
    }
    for pane_id in layout_engine.pane_ids() {
        if layout_engine
            .get_pane(pane_id)
            .is_some_and(|p| p.pane_type == PaneType::Chat)
        {
            layout_engine.set_focus(pane_id);
            break;
        }
    }
}

/// Update `garden_view` and dashboard status when `Tab` / `BackTab` / mouse changes pane focus.
pub(crate) fn on_pane_focus_changed(
    layout_engine: &LayoutEngine,
    garden_view: &mut GardenView,
    shared_state: &SharedDashboardState,
) {
    let Some(fid) = layout_engine.focused() else {
        return;
    };
    let Some(pane) = layout_engine.get_pane(fid) else {
        return;
    };
    match pane.pane_type {
        PaneType::GardenView | PaneType::GardenHealth => {
            garden_view.ensure_any_expanded();
            with_dashboard_state(shared_state, |state| {
                state.status_message =
                    "Garden focused (↑↓/jk move · Enter open/expand · a all · z zoom · Esc chat)"
                        .to_string();
            });
        }
        PaneType::Logs | PaneType::Terminal => {
            with_dashboard_state(shared_state, |state| {
                state.status_message =
                    "Logs focused (↑↓/jk scroll · z zoom · Tab next · Esc chat)".to_string();
            });
        }
        PaneType::ActiveTools => {
            with_dashboard_state(shared_state, |state| {
                state.status_message =
                    "Active Tools focused (Enter: Phi Fox Arena · z zoom · Tab next · Esc chat)"
                        .to_string();
            });
        }
        PaneType::Chat => {
            with_dashboard_state(shared_state, |state| {
                state.status_message = "Ready".to_string();
            });
        }
        other => {
            with_dashboard_state(shared_state, |state| {
                state.status_message =
                    format!("{} focused (z zoom · Tab next · Esc chat)", other.title());
            });
        }
    }
}

/// Outcome of intercepting a key event while `AppState::Confirming` is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfirmModalOutcome {
    /// Exit confirmed (`Enter`, `y`, `Y` without `CONTROL`/`ALT`, or global `Ctrl+C`).
    ConfirmQuit,
    /// Exit confirmation cancelled (`Esc`, `n`, `N` without `CONTROL`/`ALT`).
    Cancel,
    /// Unrelated key/shortcut swallowed while the confirmation modal owns keyboard focus.
    Swallow,
}

/// Whether dashboard mouse events should be processed in the current modal/overlay state.
pub(crate) fn should_accept_dashboard_mouse_event(
    show_help: bool,
    has_pending_permission: bool,
    has_tasks_pane: bool,
    has_phi_arena_modal: bool,
    app_state: &AppState,
) -> bool {
    !show_help
        && !has_pending_permission
        && !has_tasks_pane
        && !has_phi_arena_modal
        && !matches!(app_state, AppState::Confirming(_))
}

/// Classify and apply a key event while `AppState::Confirming` is active.
///
/// Modal across ALL panes (including `Chat` focus) and regardless of `CONTROL`/`ALT`
/// modifiers (except `Ctrl+C` immediate quit):
/// - `Enter`, `'y'`, `'Y'` (with no `CONTROL`/`ALT`), or `Ctrl+C`: `ConfirmModalOutcome::ConfirmQuit`
/// - `Esc`, `'n'`, `'N'` (with no `CONTROL`/`ALT`): `ConfirmModalOutcome::Cancel`
/// - Every other key (`?`, `' '`, `'q'`, `Tab`, `BackTab`, `Ctrl+T`, `Ctrl+F`, `Ctrl+G`,
///   `Ctrl+L`, `Alt+1..6`, character typing): `ConfirmModalOutcome::Swallow`
pub(crate) fn classify_confirming_modal_key(
    key: &crossterm::event::KeyEvent,
    quit_armed_at: &mut Option<Instant>,
    app: &mut App,
) -> Option<ConfirmModalOutcome> {
    if !matches!(app.state, AppState::Confirming(_)) {
        return None;
    }
    if key.kind == crossterm::event::KeyEventKind::Release {
        return Some(ConfirmModalOutcome::Swallow);
    }
    *quit_armed_at = None;
    if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
        let _ = app.on_enter();
        return Some(ConfirmModalOutcome::ConfirmQuit);
    }
    let no_ctrl_alt = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    match key.code {
        KeyCode::Enter | KeyCode::Char('y' | 'Y') if no_ctrl_alt => {
            let _ = app.on_enter();
            Some(ConfirmModalOutcome::ConfirmQuit)
        }
        KeyCode::Esc | KeyCode::Char('n' | 'N') if no_ctrl_alt => {
            app.on_escape();
            Some(ConfirmModalOutcome::Cancel)
        }
        _ => Some(ConfirmModalOutcome::Swallow),
    }
}

/// Handle modal exit-confirmation keys (`AppState::Confirming`) BEFORE all overlays and pane routing.
///
/// Returns:
/// - `Some(true)` when exit is confirmed (`ConfirmModalOutcome::ConfirmQuit`),
/// - `Some(false)` when the key cancelled confirmation or was swallowed by the modal
///   (`ConfirmModalOutcome::Cancel | ConfirmModalOutcome::Swallow`),
/// - `None` when not in `AppState::Confirming`.
#[cfg(test)]
pub(crate) fn handle_confirming_modal_key(
    key: &crossterm::event::KeyEvent,
    _chat_focused: bool,
    quit_armed_at: &mut Option<Instant>,
    app: &mut App,
) -> Option<bool> {
    classify_confirming_modal_key(key, quit_armed_at, app)
        .map(|outcome| outcome == ConfirmModalOutcome::ConfirmQuit)
}

/// Inspect a selected Garden file or directory in Chat:
/// - Refuses to overwrite `app.input` while `AppState::Confirming` is active
/// - Unzooms and focuses `Chat`
/// - Reads a bounded preview of the file (up to 16 lines) or directory summary
/// - Pre-fills `/analyze <path>` in the Chat input buffer so pressing `Enter` runs analysis
pub(crate) fn inspect_garden_item_in_chat(
    cwd: &std::path::Path,
    path: &str,
    is_bed: bool,
    app: &mut App,
    layout_engine: &mut LayoutEngine,
) {
    if matches!(app.state, AppState::Confirming(_)) {
        return;
    }
    focus_chat_pane(layout_engine);
    let clean_path = if path.is_empty() { "." } else { path };
    app.input = format!("/analyze {clean_path}");
    app.cursor = app.input.chars().count();

    let full_path = cwd.join(clean_path);
    let preview_note = if is_bed || full_path.is_dir() {
        format!(
            "🌱 **Garden Directory Selected: `{clean_path}`**\n  \
             • Action: Input pre-filled with `/analyze {clean_path}` — press **Enter** to analyze with your endpoint, or edit the prompt."
        )
    } else if let Ok(content) = crate::tools::file::read_to_string_capped(&full_path, 32 * 1024) {
        let total_lines = content.lines().count();
        let preview_lines: Vec<String> = content
            .lines()
            .take(12)
            .enumerate()
            .map(|(idx, line)| format!("    {:>3} │ {}", idx + 1, truncate_for_display(line, 88)))
            .collect();
        let more = if total_lines > 12 {
            format!("\n    ... ({} more lines)", total_lines - 12)
        } else {
            String::new()
        };
        format!(
            "🌱 **Garden File Inspector: `{clean_path}`** ({total_lines} lines):\n{}{}\n  \
             • Action: Input pre-filled with `/analyze {clean_path}` — press **Enter** to analyze with your endpoint, or type a question.",
            preview_lines.join("\n"),
            more
        )
    } else {
        format!(
            "🌱 **Selected `{clean_path}` from Garden View** — press **Enter** to run `/analyze {clean_path}` or type your question."
        )
    };
    app.add_system_message(&preview_note);
}

/// Apply a `GardenAction` produced by keyboard or mouse interaction in `GardenView`.
#[cfg(test)]
pub(crate) fn apply_garden_action(
    action: GardenAction,
    cwd: &std::path::Path,
    garden_view: &mut GardenView,
    layout_engine: &mut LayoutEngine,
    app: &mut App,
    shared_state: &SharedDashboardState,
) {
    let mut dummy_gen = 0u64;
    apply_garden_action_with_gen(
        action,
        cwd,
        garden_view,
        &mut dummy_gen,
        layout_engine,
        app,
        shared_state,
    );
}

/// Apply a `GardenAction`, bumping `garden_scan_gen` on `GardenAction::Rescan` so any
/// in-flight initial background scan will not overwrite the fresh scan.
pub(crate) fn apply_garden_action_with_gen(
    action: GardenAction,
    cwd: &std::path::Path,
    garden_view: &mut GardenView,
    garden_scan_gen: &mut u64,
    layout_engine: &mut LayoutEngine,
    app: &mut App,
    shared_state: &SharedDashboardState,
) {
    match action {
        GardenAction::Moved { .. } | GardenAction::ToggledBed { .. } | GardenAction::ToggledAll => {
        }
        GardenAction::Rescan => {
            *garden_scan_gen = garden_scan_gen.wrapping_add(1);
            let scanned = crate::ui::garden::scan_directory(cwd);
            let tended = scanned.tended_fraction();
            let total_plants = scanned.total_plants;
            garden_view.set_garden(scanned);
            garden_view.ensure_any_expanded();
            with_dashboard_state(shared_state, |state| {
                if let Some(health) = tended {
                    state.process_event(TuiEvent::GardenHealthUpdate { health });
                }
                state.log(
                    LogLevel::Info,
                    &format!("Rescanned garden: {} files", total_plants),
                );
            });
        }
        GardenAction::InspectItem { path, is_bed } => {
            inspect_garden_item_in_chat(cwd, &path, is_bed, app, layout_engine);
            with_dashboard_state(shared_state, |state| {
                state.log(LogLevel::Info, &format!("Selected `{path}` from Garden"));
            });
        }
        GardenAction::CopySelected { path } => {
            let mirror_path = write_clipboard_mirror_file(cwd, &path);
            match write_system_clipboard(&path) {
                Ok(backend) => {
                    app.add_system_message(&format!(
                        "📋 Copied Garden path `{path}` to clipboard ({backend})."
                    ));
                    with_dashboard_state(shared_state, |state| {
                        state.status_message = format!("Copied `{path}`");
                        state.log(
                            LogLevel::Success,
                            &format!("Copied Garden path `{path}` to clipboard ({backend})"),
                        );
                    });
                }
                Err(err) => {
                    let mirror_note = mirror_path
                        .map(|m| format!(" (mirrored to `{m}`)"))
                        .unwrap_or_default();
                    let warn_msg = format!(
                        "⚠️ OS clipboard unavailable ({err}) — Garden path `{path}` not copied to OS clipboard{mirror_note}."
                    );
                    app.add_system_message(&warn_msg);
                    with_dashboard_state(shared_state, |state| {
                        state.status_message = format!("Clipboard unavailable{mirror_note}");
                        state.log(
                            LogLevel::Warning,
                            &format!("OS clipboard unavailable for `{path}` ({err}){mirror_note}"),
                        );
                    });
                }
            }
        }
        GardenAction::ToggleZoom => {
            layout_engine.toggle_zoom();
        }
        GardenAction::ReturnToChat => {
            if matches!(app.state, AppState::Confirming(_)) {
                app.on_escape();
            }
            focus_chat_pane(layout_engine);
            with_dashboard_state(shared_state, |state| {
                state.status_message = "Ready".to_string();
            });
        }
    }
}

/// Copy a requested target (`last`, `transcript`, `logs`, `code`, `garden`) to the system clipboard
/// and save mirror files in `<cwd>/.selfware/exports/last-clipboard.txt` and `.selfware/clipboard/`.
pub(crate) fn copy_target_to_clipboard(
    target: &str,
    cwd: &std::path::Path,
    app: &mut App,
    garden_view: &GardenView,
    shared_state: &SharedDashboardState,
) -> String {
    let sub = target.trim().to_ascii_lowercase();
    let (label, payload) = match sub.as_str() {
        "" | "last" | "reply" | "assistant" | "response" => {
            let content = app
                .streaming_assistant
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .or_else(|| {
                    app.messages
                        .iter()
                        .rev()
                        .find(|m| m.role == MessageRole::Assistant)
                        .map(|m| m.content.clone())
                })
                .or_else(|| app.messages.last().map(|m| m.content.clone()))
                .unwrap_or_default();
            ("last message", content)
        }
        "transcript" | "all" | "chat" | "history" | "full" => {
            ("full transcript", format_transcript_for_export(app))
        }
        "logs" | "log" | "terminal" => {
            let logs_text = with_dashboard_state(shared_state, |s| format_logs_for_export(s));
            ("session logs", logs_text)
        }
        "code" | "snippet" | "block" => match extract_last_code_block(app) {
            Some(code) => ("code block", code),
            None => {
                let msg = "📋 No fenced code block (```...```) found in recent messages. Try `/copy last` or `/copy transcript`.".to_string();
                app.add_system_message(&msg);
                return msg;
            }
        },
        "garden" | "tree" => ("Garden report", garden_view.summary_report()),
        _ => ("full transcript", format_transcript_for_export(app)),
    };

    let export_mirror_path = cwd
        .join(".selfware")
        .join("exports")
        .join("last-clipboard.txt");
    let export_mirror_ok = (|| -> Option<&'static str> {
        crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(cwd).ok()?;
        write_tui_file_safely(&export_mirror_path, payload.as_bytes(), 0o600).ok()?;
        let expected_parent = std::fs::canonicalize(cwd)
            .ok()?
            .join(".selfware")
            .join("exports");
        if std::fs::canonicalize(&export_mirror_path).ok()?.parent()
            != Some(expected_parent.as_path())
        {
            return None;
        }
        Some(".selfware/exports/last-clipboard.txt")
    })();
    let clip_mirror = write_clipboard_mirror_file(cwd, &payload);

    let line_count = payload.lines().count().max(1);
    let char_count = payload.chars().count();

    match write_system_clipboard(&payload) {
        Ok(backend) => {
            let mirror_suffix = match export_mirror_ok.or(clip_mirror) {
                Some(path) => format!(" · mirror: `{path}`"),
                None => " · local mirror skipped (symlink/untrusted path)".to_string(),
            };
            let msg = format!(
                "📋 Copied **{label}** to clipboard ({char_count} chars, {line_count} lines via `{backend}`{mirror_suffix})."
            );
            app.add_system_message(&msg);
            with_dashboard_state(shared_state, |state| {
                state.status_message = format!("Copied {label} ({char_count} chars)");
                state.log(
                    LogLevel::Success,
                    &format!(
                        "Copied {label} ({char_count} chars, {line_count} lines via {backend})"
                    ),
                );
            });
            msg
        }
        Err(err) => {
            if let Some(mirror_label) = clip_mirror.or(export_mirror_ok) {
                let extra = if clip_mirror.is_some() && export_mirror_ok.is_some() {
                    " (and `.selfware/exports/last-clipboard.txt`)"
                } else {
                    ""
                };
                let msg = format!(
                    "⚠️ OS clipboard unavailable ({err}) — saved **{label}** ({char_count} chars, {line_count} lines) to `{mirror_label}`{extra}."
                );
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.status_message = format!("Saved {label} -> {mirror_label}");
                    state.log(
                        LogLevel::Warning,
                        &format!(
                            "OS clipboard unavailable ({err}); mirrored {label} ({char_count} chars) to {mirror_label}"
                        ),
                    );
                });
                msg
            } else {
                let msg = format!(
                    "⚠️ Failed to copy **{label}**: OS clipboard unavailable ({err}) and local mirror write was refused (symlink or invalid path)."
                );
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.status_message = format!("Copy {label} failed");
                    state.log(LogLevel::Warning, &msg);
                });
                msg
            }
        }
    }
}

/// Route an `Event::Paste` cleanly with modal/pane isolation:
/// - Blocked when `show_help`, `pending_permission`, or `phi_arena_modal` is active.
/// - Routed to `TasksPane` (`TaskEditor`) when `tasks_pane` is open.
/// - Routed to chat/palette only when `should_route_key_to_chat_input` is true.
#[allow(clippy::too_many_arguments)]
pub(crate) fn dispatch_tui_paste_event(
    pasted: &str,
    cwd: &std::path::Path,
    show_help: bool,
    has_pending_permission: bool,
    has_phi_arena_modal: bool,
    tasks_pane: Option<&mut tasks_view::TasksPane>,
    chat_focused: bool,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> bool {
    if show_help
        || has_pending_permission
        || has_phi_arena_modal
        || matches!(app.state, AppState::Confirming(_))
    {
        return false;
    }
    if let Some(pane) = tasks_pane {
        return pane.on_paste(pasted);
    }
    if !should_route_key_to_chat_input(chat_focused, &app.state, show_help) {
        return false;
    }
    handle_bracketed_paste(pasted, cwd, app, shared_state)
}

/// Handle bracketed terminal paste (`Event::Paste`), distinguishing Command Palette
/// filter pastes (`AppState::Palette`) from Chat input pastes so image attachment is
/// NEVER announced unless `[Image: ...]` actually entered `app.input`.
/// Returns `true` if UI state changed and requires a redraw.
pub(crate) fn handle_bracketed_paste(
    pasted: &str,
    cwd: &std::path::Path,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> bool {
    if app.state == AppState::Palette {
        if let PasteTarget::PaletteFilter(inserted) = app.on_paste_target(pasted) {
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Info,
                    &format!("📋 Pasted {inserted} filter char(s) into Command Palette"),
                );
            });
            return true;
        }
        return false;
    }

    if !app.accepts_chat_input_paste() {
        return false;
    }

    if let Some(img_path) = detect_image_path_in_text(pasted, cwd) {
        let token = format!("[Image: {img_path}] ");
        if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
            app.add_system_message(&format!(
                "🖼️ Attached pasted image `{img_path}` to Chat input!"
            ));
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Info,
                    &format!("🖼️ Attached pasted image `{img_path}`"),
                );
            });
            return true;
        }
        return false;
    }

    if let PasteTarget::ChatInput(inserted) = app.on_paste_target(pasted) {
        if inserted > 0 {
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Info,
                    &format!("📋 Pasted {inserted} char(s) into Chat input"),
                );
            });
            return true;
        }
    }
    false
}

/// Paste text, a file path, or a clipboard bitmap image into the Chat input buffer
/// (or filter text into the Command Palette when `AppState::Palette` is open).
pub(crate) fn paste_clipboard_or_image(
    arg: &str,
    cwd: &std::path::Path,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> String {
    let trimmed = arg.trim();
    let lower = trimmed.to_ascii_lowercase();

    // Honest Palette routing (`AGENTS.md` Rule 3): while `AppState::Palette` is open,
    // `on_paste_target` writes into the Command Palette filter, NEVER `app.input` —
    // never detect/attach `[Image: ...]` or claim "Attached image ... to Chat input"!
    if app.state == AppState::Palette {
        if !trimmed.is_empty() && !matches!(lower.as_str(), "text" | "image" | "img" | "screenshot")
        {
            let inserted = match app.on_paste_target(trimmed) {
                PasteTarget::PaletteFilter(n) => n,
                _ => 0,
            };
            let msg = format!(
                "📋 Pasted {inserted} filter char(s) into Command Palette (press `Esc` to return to Chat input)."
            );
            with_dashboard_state(shared_state, |state| {
                state.log(LogLevel::Info, &msg);
            });
            return msg;
        }
        if matches!(lower.as_str(), "image" | "img" | "screenshot") {
            let msg =
                "📋 Command Palette is open — press `Esc` before attaching an image to Chat input."
                    .to_string();
            with_dashboard_state(shared_state, |state| {
                state.log(LogLevel::Warning, &msg);
            });
            return msg;
        }
        match read_system_clipboard_checked() {
            Ok(Some(clip)) => {
                if let PasteTarget::PaletteFilter(inserted) = app.on_paste_target(&clip) {
                    if inserted > 0 {
                        let msg =
                            format!("📋 Pasted {inserted} filter char(s) into Command Palette.");
                        with_dashboard_state(shared_state, |state| {
                            state.log(LogLevel::Info, &msg);
                        });
                        return msg;
                    }
                }
            }
            Err(err_msg) => {
                with_dashboard_state(shared_state, |state| {
                    state.log(LogLevel::Warning, err_msg);
                });
                return err_msg.to_string();
            }
            Ok(None) => {}
        }
        let msg = "📋 System clipboard is empty (Command Palette filter unchanged).".to_string();
        with_dashboard_state(shared_state, |state| {
            state.log(LogLevel::Info, &msg);
        });
        return msg;
    }

    if !app.accepts_chat_input_paste() {
        let msg = "📋 Chat input is not editable in the current view — press `Esc` to return to Chat input.".to_string();
        with_dashboard_state(shared_state, |state| {
            state.log(LogLevel::Warning, &msg);
        });
        return msg;
    }

    // 1. Explicit image path passed to `/paste <path>` or `/image <path>`
    if !trimmed.is_empty() && !matches!(lower.as_str(), "text" | "image" | "img" | "screenshot") {
        if let Some(img_path) = detect_image_path_in_text(trimmed, cwd) {
            let token = format!("[Image: {img_path}] ");
            if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
                let msg = format!(
                    "🖼️ Attached image `{img_path}` to Chat input. Type your prompt and press **Enter**!"
                );
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.log(LogLevel::Info, &format!("Attached image `{img_path}`"));
                });
                return msg;
            }
        }
        let clean_arg = trimmed
            .trim_matches('"')
            .trim_matches('\'')
            .replace('\\', "/");
        let msg = format!(
            "⚠️ Image file not found (or unsupported image extension): `{clean_arg}` — nothing attached."
        );
        app.add_system_message(&msg);
        with_dashboard_state(shared_state, |state| {
            state.log(
                LogLevel::Warning,
                &format!("Paste image skipped — file not found or not an image: `{clean_arg}`"),
            );
        });
        return msg;
    }

    // 2. Explicit `/paste image` / `/image`
    if matches!(lower.as_str(), "image" | "img" | "screenshot") {
        if let Some(rel_path) = capture_clipboard_image_to_file(cwd) {
            let norm = rel_path.to_string_lossy().replace('\\', "/");
            let token = format!("[Image: {norm}] ");
            if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
                let msg = format!(
                    "🖼️ Captured clipboard image to `{norm}` and attached `[Image: {norm}]` to Chat input!"
                );
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.log(
                        LogLevel::Success,
                        &format!("Captured clipboard image -> {norm}"),
                    );
                });
                return msg;
            }
        }
        if let Some(clip_text) = read_system_clipboard() {
            if let Some(img_path) = detect_image_path_in_text(&clip_text, cwd) {
                let token = format!("[Image: {img_path}] ");
                if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
                    let msg =
                        format!("🖼️ Attached clipboard image path `{img_path}` to Chat input!");
                    app.add_system_message(&msg);
                    return msg;
                }
            }
        }
        let msg = "🖼️ No bitmap image or image path found on the system clipboard. Tip: copy a screenshot (`Win+Shift+S` / `Cmd+Ctrl+Shift+4`) or pass a path (`/image path/to/screenshot.png`).".to_string();
        app.add_system_message(&msg);
        return msg;
    }

    // 3. Default (`Ctrl+V` or `/paste` or `/paste text`): check text clipboard first, then image clipboard
    let clip_checked = read_system_clipboard_checked();
    if let Ok(Some(clip)) = &clip_checked {
        if let Some(img_path) = detect_image_path_in_text(clip, cwd) {
            let token = format!("[Image: {img_path}] ");
            if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
                let msg = format!("🖼️ Attached image `{img_path}` from clipboard into Chat input!");
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.log(
                        LogLevel::Info,
                        &format!("Attached image `{img_path}` from clipboard"),
                    );
                });
                return msg;
            }
        }
        if let PasteTarget::ChatInput(inserted) = app.on_paste_target(clip) {
            if inserted > 0 {
                let msg =
                    format!("📋 Pasted {inserted} char(s) from system clipboard into Chat input.");
                with_dashboard_state(shared_state, |state| {
                    state.log(LogLevel::Info, &msg);
                });
                return msg;
            }
        }
    }

    if lower != "text" {
        if let Some(rel_path) = capture_clipboard_image_to_file(cwd) {
            let norm = rel_path.to_string_lossy().replace('\\', "/");
            let token = format!("[Image: {norm}] ");
            if matches!(app.on_paste_target(&token), PasteTarget::ChatInput(n) if n > 0) {
                let msg = format!(
                    "🖼️ Captured clipboard screenshot to `{norm}` and attached `[Image: {norm}]` to Chat input!"
                );
                app.add_system_message(&msg);
                with_dashboard_state(shared_state, |state| {
                    state.log(
                        LogLevel::Success,
                        &format!("Captured clipboard screenshot -> {norm}"),
                    );
                });
                return msg;
            }
        }
    }

    if let Err(err_msg) = clip_checked {
        app.add_system_message(err_msg);
        with_dashboard_state(shared_state, |state| {
            state.log(LogLevel::Warning, err_msg);
        });
        return err_msg.to_string();
    }

    let msg = "📋 System clipboard is empty (or try terminal paste `Ctrl+Shift+V` / `Cmd+V` / `/import <path>`).".to_string();
    app.add_system_message(&msg);
    msg
}

/// Export session data (`transcript`, `json`, `logs`, `garden`, `all`) to disk and clipboard.
pub(crate) fn export_session_data(
    arg: &str,
    cwd: &std::path::Path,
    app: &mut App,
    garden_view: &GardenView,
    shared_state: &SharedDashboardState,
) -> String {
    let parts: Vec<&str> = arg.trim().splitn(2, ' ').collect();
    let first = parts.first().copied().unwrap_or("");
    let second = parts.get(1).copied().unwrap_or("").trim();

    let (kind, custom_path) = match first.to_ascii_lowercase().as_str() {
        "" | "transcript" | "chat" | "md" | "markdown" => ("transcript", second),
        "json" | "session" => ("json", second),
        "logs" | "log" => ("logs", second),
        "garden" | "tree" => ("garden", second),
        "all" => ("all", second),
        other => {
            if other.ends_with(".json") {
                ("json", arg.trim())
            } else if other.ends_with(".log") {
                ("logs", arg.trim())
            } else {
                ("transcript", arg.trim())
            }
        }
    };

    let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");

    let default_filename = match kind {
        "json" => format!("selfware-session-{ts}.json"),
        "logs" => format!("selfware-logs-{ts}.log"),
        "garden" => format!("selfware-garden-{ts}.md"),
        "all" => format!("selfware-bundle-{ts}.md"),
        _ => format!("selfware-transcript-{ts}.md"),
    };

    let rel_target = if custom_path.is_empty() {
        std::path::PathBuf::from(".selfware")
            .join("exports")
            .join(&default_filename)
    } else {
        std::path::PathBuf::from(custom_path)
    };
    let full_target = if rel_target.is_absolute() {
        rel_target.clone()
    } else {
        cwd.join(&rel_target)
    };

    let content = match kind {
        "json" => {
            let logs_vec = with_dashboard_state(shared_state, |state| {
                state
                    .logs
                    .iter()
                    .map(|l| {
                        serde_json::json!({
                            "timestamp": l.timestamp,
                            "level": format!("{:?}", l.level),
                            "message": l.message,
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let msgs_vec: Vec<_> = app
                .messages
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "role": format!("{:?}", m.role),
                        "timestamp": m.timestamp,
                        "content": m.content,
                    })
                })
                .collect();
            let mut doc = serde_json::json!({
                "model": app.model,
                "exported_at": chrono::Local::now().to_rfc3339(),
                "messages": msgs_vec,
                "logs": logs_vec,
            });
            crate::safety::redact::redact_json(&mut doc);
            serde_json::to_string_pretty(&doc).unwrap_or_default()
        }
        "logs" => {
            let raw = with_dashboard_state(shared_state, |s| format_logs_for_export(s));
            crate::safety::redact::redact_secrets(&raw).into_owned()
        }
        "garden" => {
            crate::safety::redact::redact_secrets(&garden_view.summary_report()).into_owned()
        }
        "all" => {
            let logs_text = with_dashboard_state(shared_state, |s| format_logs_for_export(s));
            let bundle = format!(
                "{}\n---\n\n## Session Logs\n\n```text\n{}\n```\n\n---\n\n{}\n",
                format_transcript_for_export(app),
                logs_text,
                garden_view.summary_report()
            );
            crate::safety::redact::redact_secrets(&bundle).into_owned()
        }
        _ => crate::safety::redact::redact_secrets(&format_transcript_for_export(app)).into_owned(),
    };

    let write_res = (|| -> std::io::Result<()> {
        if !rel_target.is_absolute() {
            crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(cwd)?;
        }
        write_tui_file_safely(&full_target, content.as_bytes(), 0o600)?;
        if custom_path.is_empty() {
            let expected_export_dir = std::fs::canonicalize(cwd)?
                .join(".selfware")
                .join("exports");
            if std::fs::canonicalize(&full_target)?.parent() != Some(expected_export_dir.as_path())
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "export path {} escaped canonical export directory {}",
                        full_target.display(),
                        expected_export_dir.display()
                    ),
                ));
            }
        }
        Ok(())
    })();

    match write_res {
        Ok(()) => {
            let display_path = rel_target.to_string_lossy().replace('\\', "/");
            let clip_res = write_system_clipboard(&content);
            let msg = match clip_res {
                Ok(backend) => format!(
                    "💾 Exported **{kind}** ({} bytes, {} lines, secrets redacted) to `{display_path}` and copied to clipboard ({backend})!",
                    content.len(),
                    content.lines().count()
                ),
                Err(_) => format!(
                    "💾 Exported **{kind}** ({} bytes, {} lines, secrets redacted) to `{display_path}`.",
                    content.len(),
                    content.lines().count()
                ),
            };
            app.add_system_message(&msg);
            with_dashboard_state(shared_state, |state| {
                state.status_message = format!("Exported -> {display_path}");
                state.log(
                    LogLevel::Success,
                    &format!("Exported {kind} to {display_path}"),
                );
            });
            msg
        }
        Err(e) => {
            let msg = format!("⚠️ Failed to export {kind}: {e}");
            app.add_system_message(&msg);
            msg
        }
    }
}

/// Import a file (`.md`, `.rs`, `.txt`, `.log`, exported session `.json`, or image `.png`/`.jpg`)
/// directly into the TUI Chat session.
pub(crate) fn import_data_into_chat(
    arg: &str,
    cwd: &std::path::Path,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> String {
    let raw = arg.trim().trim_matches('"').trim_matches('\'');
    if raw.is_empty() {
        let msg = "📥 Usage: `/import <path>` — import a code/text/log file, an exported session `.json`, or an image (`.png`/`.jpg`/`.webp`).".to_string();
        app.add_system_message(&msg);
        return msg;
    }

    let candidate = std::path::Path::new(raw);
    let full_path = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        cwd.join(candidate)
    };
    let display_path = raw.replace('\\', "/");

    if !full_path.exists() {
        let msg = format!("⚠️ File not found: `{display_path}`");
        app.add_system_message(&msg);
        return msg;
    }

    // 1. Check if it is an image file
    if let Some(img_path) = detect_image_path_in_text(&display_path, cwd) {
        if app.state == AppState::Palette {
            app.palette.reset();
        }
        if !app.is_input_editable() {
            app.state = AppState::Chatting;
        }
        let size_bytes = full_path.metadata().map(|m| m.len()).unwrap_or(0);
        let token = format!("[Image: {img_path}] ");
        let _ = app.on_paste_target(&token);
        let msg = format!(
            "🖼️ Imported image `{img_path}` ({size_bytes} bytes) and attached `[Image: {img_path}]` to Chat input!"
        );
        app.add_system_message(&msg);
        with_dashboard_state(shared_state, |state| {
            state.log(
                LogLevel::Success,
                &format!("Imported image `{img_path}` ({size_bytes} bytes)"),
            );
        });
        return msg;
    }

    // 2. Read file content (10 MiB cap for exported session `.json`, 256 KiB cap for code/text imports)
    let is_json = display_path.to_ascii_lowercase().ends_with(".json");
    let read_cap = if is_json {
        crate::tools::file::MAX_SOURCE_READ_SIZE
    } else {
        256 * 1024
    };
    match crate::tools::file::read_to_string_capped(&full_path, read_cap) {
        Ok(content) => {
            // Check if it is an exported Selfware session JSON
            if is_json {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&content) {
                    if let Some(arr) = val.get("messages").and_then(|v| v.as_array()) {
                        let mut imported_count = 0usize;
                        for item in arr {
                            let role_str =
                                item.get("role").and_then(|r| r.as_str()).unwrap_or("User");
                            let text = item
                                .get("content")
                                .and_then(|c| c.as_str())
                                .unwrap_or_default();
                            let ts = item
                                .get("timestamp")
                                .and_then(|t| t.as_str())
                                .unwrap_or("imported");
                            if !text.is_empty() {
                                let role = match role_str {
                                    "Assistant" => MessageRole::Assistant,
                                    "System" => MessageRole::System,
                                    "Tool" => MessageRole::Tool,
                                    _ => MessageRole::User,
                                };
                                app.messages.push(ChatMessage {
                                    role,
                                    content: text.to_string(),
                                    timestamp: ts.to_string(),
                                });
                                imported_count += 1;
                            }
                        }
                        if imported_count > 0 {
                            let msg = format!(
                                "📥 Restored **{imported_count}** UI display message(s) from `{display_path}` (UI display history only — live agent model context was not modified)."
                            );
                            app.add_system_message(&msg);
                            with_dashboard_state(shared_state, |state| {
                                state.log(
                                    LogLevel::Info,
                                    &format!(
                                        "Loaded {imported_count} UI display message(s) from {display_path} (agent context unchanged)"
                                    ),
                                );
                            });
                            return msg;
                        }
                    }
                }
            }

            let lines = content.lines().count();
            let chars = content.chars().count();
            let ext = full_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("text");
            app.clear_input();
            app.input = format!(
                "Analyze the imported file `{display_path}`:\n```{ext}\n{}\n```",
                content.trim_end()
            );
            app.cursor = app.input.chars().count();
            let msg = format!(
                "📥 Imported `{display_path}` ({lines} lines, {chars} chars) into Chat input! Press **Enter** to send the imported content to the agent, or edit the prompt first."
            );
            app.add_system_message(&msg);
            with_dashboard_state(shared_state, |state| {
                state.log(
                    LogLevel::Success,
                    &format!("Imported `{display_path}` ({lines} lines) into input buffer"),
                );
            });
            msg
        }
        Err(e) => {
            let msg = format!("⚠️ Could not import `{display_path}`: {e}");
            app.add_system_message(&msg);
            msg
        }
    }
}

/// Handle mouse click and scroll wheel events across the TUI dashboard (Windows, macOS, Linux).
/// Returns `true` if the event mutated UI state and requires a redraw.
#[cfg(test)]
pub(crate) fn handle_dashboard_mouse_event(
    mouse: crossterm::event::MouseEvent,
    term_area: Rect,
    cwd: &std::path::Path,
    layout_engine: &mut LayoutEngine,
    garden_view: &mut GardenView,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> bool {
    let mut dummy_gen = 0u64;
    handle_dashboard_mouse_event_with_gen(
        mouse,
        term_area,
        cwd,
        layout_engine,
        garden_view,
        &mut dummy_gen,
        app,
        shared_state,
    )
}

/// Handle mouse click and scroll wheel events with `garden_scan_gen` tracking.
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_dashboard_mouse_event_with_gen(
    mouse: crossterm::event::MouseEvent,
    term_area: Rect,
    cwd: &std::path::Path,
    layout_engine: &mut LayoutEngine,
    garden_view: &mut GardenView,
    garden_scan_gen: &mut u64,
    app: &mut App,
    shared_state: &SharedDashboardState,
) -> bool {
    use crossterm::event::{MouseButton, MouseEventKind};

    if matches!(app.state, AppState::Confirming(_)) {
        return false;
    }

    let target = layout_engine.pane_at(term_area, mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some((pane_id, pane_rect)) = target {
                let was_focused = layout_engine.focused() == Some(pane_id);
                let pane_type = layout_engine.get_pane(pane_id).map(|p| p.pane_type);
                if matches!(
                    pane_type,
                    Some(PaneType::GardenView | PaneType::GardenHealth)
                ) {
                    if pane_type == Some(PaneType::GardenHealth) {
                        if let Some(pane) = layout_engine.get_pane_mut(pane_id) {
                            pane.pane_type = PaneType::GardenView;
                        }
                    }
                    layout_engine.set_focus(pane_id);
                    with_dashboard_state(shared_state, |state| {
                        state.status_message =
                            "Garden focused (↑↓/jk move · Enter open/expand · a all · z zoom · Esc chat)"
                                .to_string();
                    });
                    // Hit-test BEFORE any focus-transition auto-expand so clicking a collapsed
                    // bed opens it cleanly instead of auto-expanding and immediately collapsing!
                    if let Some(action) =
                        garden_view.on_mouse_click(pane_rect, mouse.column, mouse.row)
                    {
                        apply_garden_action_with_gen(
                            action,
                            cwd,
                            garden_view,
                            garden_scan_gen,
                            layout_engine,
                            app,
                            shared_state,
                        );
                    } else if !was_focused {
                        garden_view.ensure_any_expanded();
                    }
                    return true;
                }
                if pane_type != Some(PaneType::StatusBar) {
                    layout_engine.set_focus(pane_id);
                    on_pane_focus_changed(layout_engine, garden_view, shared_state);
                }
                return true;
            }
            false
        }
        MouseEventKind::Down(MouseButton::Right) => {
            // Right-clicking any pane immediately copies that pane's clean text to the system clipboard!
            let pane_type = target
                .and_then(|(id, _)| layout_engine.get_pane(id))
                .or_else(|| {
                    layout_engine
                        .focused()
                        .and_then(|id| layout_engine.get_pane(id))
                })
                .map(|p| p.pane_type);
            match pane_type {
                Some(PaneType::Logs | PaneType::Terminal) => {
                    copy_target_to_clipboard("logs", cwd, app, garden_view, shared_state);
                }
                Some(PaneType::GardenView | PaneType::GardenHealth) => {
                    if let Some(path) = garden_view.selected_path().map(str::to_string) {
                        let mirror_path = write_clipboard_mirror_file(cwd, &path);
                        match write_system_clipboard(&path) {
                            Ok(backend) => {
                                app.add_system_message(&format!(
                                    "📋 Right-click copied Garden path `{path}` to clipboard ({backend})."
                                ));
                                with_dashboard_state(shared_state, |state| {
                                    state.status_message = format!("Copied `{path}`");
                                    state.log(
                                        LogLevel::Success,
                                        &format!("Copied `{path}` to clipboard ({backend})"),
                                    );
                                });
                            }
                            Err(err) => {
                                let mirror_note = mirror_path
                                    .map(|m| format!(" (mirrored to `{m}`)"))
                                    .unwrap_or_default();
                                app.add_system_message(&format!(
                                    "⚠️ OS clipboard unavailable ({err}) — Garden path `{path}` not copied{mirror_note}."
                                ));
                                with_dashboard_state(shared_state, |state| {
                                    state.status_message =
                                        format!("Clipboard unavailable{mirror_note}");
                                    state.log(
                                        LogLevel::Warning,
                                        &format!(
                                            "OS clipboard unavailable for `{path}` ({err}){mirror_note}"
                                        ),
                                    );
                                });
                            }
                        }
                    } else {
                        copy_target_to_clipboard("garden", cwd, app, garden_view, shared_state);
                    }
                }
                _ => {
                    copy_target_to_clipboard("transcript", cwd, app, garden_view, shared_state);
                }
            }
            true
        }
        MouseEventKind::ScrollUp => {
            let pane_type = target
                .and_then(|(id, _)| layout_engine.get_pane(id))
                .or_else(|| {
                    layout_engine
                        .focused()
                        .and_then(|id| layout_engine.get_pane(id))
                })
                .map(|p| p.pane_type);
            match pane_type {
                Some(PaneType::GardenView | PaneType::GardenHealth) => {
                    garden_view.page_up(1);
                    true
                }
                Some(PaneType::Logs | PaneType::Terminal) => {
                    let vh = target
                        .map(|(_, r)| r.height.saturating_sub(2).max(1) as usize)
                        .unwrap_or(1);
                    with_dashboard_state(shared_state, |state| {
                        state.log_viewport_height = vh;
                        state.scroll_logs_up(2);
                    });
                    true
                }
                _ => {
                    app.on_up();
                    true
                }
            }
        }
        MouseEventKind::ScrollDown => {
            let pane_type = target
                .and_then(|(id, _)| layout_engine.get_pane(id))
                .or_else(|| {
                    layout_engine
                        .focused()
                        .and_then(|id| layout_engine.get_pane(id))
                })
                .map(|p| p.pane_type);
            match pane_type {
                Some(PaneType::GardenView | PaneType::GardenHealth) => {
                    garden_view.page_down(1);
                    true
                }
                Some(PaneType::Logs | PaneType::Terminal) => {
                    let vh = target
                        .map(|(_, r)| r.height.saturating_sub(2).max(1) as usize)
                        .unwrap_or(1);
                    with_dashboard_state(shared_state, |state| {
                        state.log_viewport_height = vh;
                        state.scroll_logs_down(2);
                    });
                    true
                }
                _ => {
                    app.on_down();
                    true
                }
            }
        }
        _ => false,
    }
}

/// Reload what the Tasks pane shows: the event log, the resource registry
/// (read-only listing), the in-process live task and, when `journal`, the
/// task descriptions from the checkpoint journal (slower; on open only).
/// Returns an optional warning string when reading or parsing the event log
/// encountered errors so the Tasks pane surfaces the failure instead of
/// claiming `" (nothing recorded yet)"`.
fn refresh_tasks_inputs(
    inputs: &mut tasks_view::TasksInputs,
    control: &crate::lifecycle::control::TaskControl,
    journal: bool,
) -> Option<String> {
    refresh_tasks_inputs_from_log(
        &crate::lifecycle::EventLog::default_location(),
        inputs,
        control,
        journal,
    )
}

pub(crate) fn refresh_tasks_inputs_from_log(
    log: &crate::lifecycle::EventLog,
    inputs: &mut tasks_view::TasksInputs,
    control: &crate::lifecycle::control::TaskControl,
    journal: bool,
) -> Option<String> {
    let (records, skipped, read_errors) = log.read_all_detailed();
    inputs.records = records;
    let log_warning = if !read_errors.is_empty() && skipped > 0 {
        Some(format!(
            "{}; {} corrupt line(s) skipped",
            read_errors.join("; "),
            skipped
        ))
    } else if !read_errors.is_empty() {
        Some(read_errors.join("; "))
    } else if skipped > 0 {
        Some(format!("{skipped} corrupt/unparseable record line(s)"))
    } else {
        None
    };
    inputs.resources =
        tasks_view::resource_rows_from_registry(crate::resources::ResourceRegistry::global());
    inputs.live = control.snapshot();
    inputs.this_pid = std::process::id();
    // Which other processes that recorded agents still run (the agent list
    // shows a live state from an ended process as such).
    let mut pids: std::collections::HashSet<u32> = inputs
        .records
        .iter()
        .filter(|r| r.entity == crate::lifecycle::Entity::Agent)
        .filter_map(|r| r.pid)
        .collect();
    pids.remove(&inputs.this_pid);
    inputs.live_pids = pids
        .into_iter()
        .filter(|&pid| {
            crate::resources::driver::probe_pid(pid, None) != crate::resources::Probe::Gone
        })
        .collect();
    inputs.now = chrono::Utc::now();
    if journal {
        let tasks = crate::agent::Agent::list_tasks().unwrap_or_default();
        inputs.original_descriptions = tasks
            .iter()
            .filter(|t| !t.edited_suffix().is_empty())
            .filter_map(|t| {
                t.original_task_description
                    .clone()
                    .map(|o| (t.task_id.clone(), o))
            })
            .collect();
        inputs.descriptions = tasks
            .into_iter()
            .map(|t| (t.task_id, t.task_description))
            .collect();
    }
    log_warning
}

/// Drain the resources the Tasks pane asked to reap through the teardown
/// engine (the same path as `selfware resources reap`), off the UI thread,
/// and report the outcome on `done`.
fn spawn_pane_reap(ids: Vec<String>, done: std::sync::mpsc::Sender<String>) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        let _ = done.send("reap not started: no async runtime in this thread".into());
        return;
    };
    handle.spawn(async move {
        let registry = crate::resources::ResourceRegistry::global();
        let targets: Vec<_> = ids.iter().filter_map(|id| registry.get(id)).collect();
        let driver = crate::resources::SystemDriver::default();
        let report = crate::resources::teardown::drain(
            registry,
            &driver,
            targets,
            crate::resources::TeardownPolicy::default(),
        )
        .await;
        let mut msg = format!(
            "reap: {} released, {} still not confirmed gone",
            report.released.len(),
            report.leaked.len()
        );
        if let Some(r) = report.leaked.first() {
            msg.push_str(&format!(
                " ({}{})",
                r.describe(),
                r.note
                    .as_deref()
                    .map(|n| format!(": {n}"))
                    .unwrap_or_default()
            ));
        }
        let _ = done.send(msg);
    });
}

/// Create a channel pair for sending events to the TUI dashboard
///
/// Returns (sender, receiver) tuple. Pass the receiver to `run_tui_dashboard_with_events`
/// and keep the sender to send events from your agent code.
pub fn create_event_channel() -> (
    std::sync::mpsc::Sender<TuiEvent>,
    std::sync::mpsc::Receiver<TuiEvent>,
) {
    std::sync::mpsc::channel()
}

/// Build a multi-line `ListItem` that wraps a chat message to fit within `width` columns.
///
/// The first line carries the timestamp + role prefix; continuation lines are indented
/// to align with the message body.  Splits are always placed on character boundaries
/// so UTF-8 text is never broken mid-codepoint.
/// Compute the rendered text of each wrapped line for a chat message.
///
/// Splits `content` on embedded newlines FIRST so multi-line content (e.g.
/// `/help`) keeps its intended line breaks, then wraps each logical line to the
/// pane `width`. The first segment of the first logical line carries
/// `prefix_str` (e.g. "12:00 🦊 "); every other segment/line is indented to
/// match the prefix width. Returns one `String` per rendered terminal row.
///
/// Returns plain rows so the wrapping logic is unit testable without
/// inspecting an opaque `ListItem`; [`chat_rows_chronological`] turns them
/// into one list item per row.
pub(crate) fn wrap_chat_message_lines(
    prefix_str: &str,
    content: &str,
    width: usize,
) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;

    fn split_at_display_width(s: &str, max_width: usize) -> (&str, &str) {
        if max_width == 0 || s.is_empty() {
            return ("", s);
        }
        let head = crate::ui::components::truncate_to_display_width(s, max_width);
        if !head.is_empty() {
            let end = head.len();
            return (&s[..end], &s[end..]);
        }
        // Single wide glyph wider than `max_width` (e.g. `max_width == 1` with 2-col emoji):
        // advance by at least 1 char so wrapping always makes forward progress.
        let end = s.chars().next().map_or(s.len(), char::len_utf8);
        (&s[..end], &s[end..])
    }

    // Guard against extremely narrow panes
    if width == 0 {
        return Vec::new();
    }

    let safe_prefix = crate::ui::components::tui_safe_text(prefix_str);
    let prefix_width = UnicodeWidthStr::width(safe_prefix.as_str());
    let indent: String = " ".repeat(prefix_width);
    let cont_width = width.saturating_sub(prefix_width).max(1);

    let mut lines: Vec<String> = Vec::new();

    // Normalize CR/LF and sanitize raw ANSI, tabs, and VS-16 per logical line while
    // preserving intentional blank lines between paragraphs.
    for (li, raw_logical) in content.split('\n').enumerate() {
        let logical = crate::ui::components::tui_safe_text(raw_logical.trim_end_matches('\r'));
        let first_lead = if li == 0 {
            safe_prefix.as_str()
        } else {
            indent.as_str()
        };
        let first_avail = if li == 0 {
            width.saturating_sub(prefix_width).max(1)
        } else {
            cont_width
        };

        if logical.is_empty() {
            lines.push(first_lead.to_string());
            continue;
        }

        let mut remaining = logical.as_str();
        let mut is_first_seg = true;
        while !remaining.is_empty() {
            let (lead, avail) = if is_first_seg {
                (first_lead, first_avail)
            } else {
                (indent.as_str(), cont_width)
            };
            let (chunk, rest) = split_at_display_width(remaining, avail);
            lines.push(format!("{}{}", lead, chunk));
            remaining = rest;
            is_first_seg = false;
        }
    }

    lines
}

/// The visible chat rows, oldest at the top and NEWEST AT THE BOTTOM, like
/// every chat UI: the last `height` wrapped rows of `entries` (given in
/// chronological order).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn chat_rows_chronological<T: Clone>(
    entries: &[(String, String, T)],
    width: usize,
    height: usize,
) -> Vec<(String, T)> {
    chat_rows_chronological_scrolled(entries, width, height, 0)
}

/// Chronological chat rows with a wrapped-row scroll offset (`row_scroll` rows
/// up from the newest bottom row), clamped so scrolling past the top row keeps
/// the oldest `height` rows visible instead of blanking the pane.
pub(crate) fn chat_rows_chronological_scrolled<T: Clone>(
    entries: &[(String, String, T)],
    width: usize,
    height: usize,
    row_scroll: usize,
) -> Vec<(String, T)> {
    if width == 0 || height == 0 || entries.is_empty() {
        return Vec::new();
    }

    if row_scroll == 0 {
        let mut rows: Vec<(String, T)> = Vec::new();
        for (prefix, content, style) in entries.iter().rev() {
            if rows.len() >= height {
                break;
            }
            let wrapped = wrap_chat_message_lines(prefix, content, width);
            for row in wrapped.into_iter().rev() {
                rows.push((row, style.clone()));
            }
        }
        rows.truncate(height);
        rows.reverse();
        return rows;
    }

    let mut all_rows: Vec<(String, T)> = Vec::new();
    for (prefix, content, style) in entries {
        for row in wrap_chat_message_lines(prefix, content, width) {
            all_rows.push((row, style.clone()));
        }
    }
    let total = all_rows.len();
    let max_scroll = total.saturating_sub(height);
    let effective_scroll = row_scroll.min(max_scroll);
    let end = total.saturating_sub(effective_scroll);
    let start = end.saturating_sub(height);
    all_rows[start..end].to_vec()
}

/// Chat entries `(prefix, content, style)` of `app` in chronological order,
/// including any in-progress streaming assistant turn with a unified 9-column
/// `"HH:MM 🦊 "` prefix so committing a turn never shifts columns or re-wraps.
pub(crate) fn chat_entries(app: &App) -> Vec<(String, String, Style)> {
    let mut entries: Vec<(String, String, Style)> = app
        .messages
        .iter()
        .map(|msg| {
            let style = match msg.role {
                MessageRole::User => Style::default().fg(TuiPalette::AMBER),
                MessageRole::Assistant => Style::default().fg(TuiPalette::GARDEN_GREEN),
                MessageRole::System => TuiPalette::muted_style(),
                MessageRole::Tool => Style::default().fg(TuiPalette::COPPER),
            };
            let prefix = App::role_prefix(&msg.role);
            (
                format!("{} {} ", msg.timestamp, prefix),
                msg.content.clone(),
                style,
            )
        })
        .collect();
    if let Some(live) = app.streaming_assistant.as_ref().filter(|s| !s.is_empty()) {
        let ts = app
            .streaming_started_at
            .clone()
            .unwrap_or_else(|| chrono::Local::now().format("%H:%M").to_string());
        let prefix = App::role_prefix(&MessageRole::Assistant);
        entries.push((
            format!("{ts} {prefix} "),
            format!("{live}▌"),
            Style::default().fg(TuiPalette::GARDEN_GREEN),
        ));
    }
    entries
}

/// Render a chat pane
fn render_chat_pane(frame: &mut Frame, area: Rect, app: &App, focused: bool) {
    use ratatui::text::{Line, Span};
    use ratatui::widgets::{Block, Borders, Clear, List, ListItem};

    // Wipe the pane area first so stale cells from a previous frame (e.g. a
    // taller streaming line that has since committed/shrunk) cannot ghost
    // through — otherwise old text bleeds onto continuation lines and the border.
    frame.render_widget(Clear, area);

    let border_style = if focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let chat_title = if crate::ui::style::is_ascii_mode() {
        " [>] Chat "
    } else {
        " 💬 Chat "
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(chat_title, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Split inner area for messages and dynamic multiline input
    let input_height = app::multiline_input_box_height(&app.input, inner.width, inner.height);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),               // Messages
            Constraint::Length(input_height), // Input
        ])
        .split(inner);

    // Render messages with line wrapping — one ListItem per wrapped ROW (see
    // chat_rows_chronological_scrolled): `app.scroll` offsets wrapped rows from
    // the bottom rather than dropping whole messages.
    let msg_width = chunks[0].width as usize;
    let msg_height = chunks[0].height as usize;
    if msg_width > 0 {
        app.chat_wrap_width.set(msg_width);
    }
    if msg_height > 0 {
        app.chat_viewport_height.set(msg_height);
    }
    let items: Vec<ListItem> =
        chat_rows_chronological_scrolled(&chat_entries(app), msg_width, msg_height, app.scroll)
            .into_iter()
            .map(|(row, style)| ListItem::new(Line::from(Span::styled(row, style))))
            .collect();

    let messages = List::new(items);
    frame.render_widget(messages, chunks[0]);

    // Render input — remains editable while RunningTask so the user can type,
    // paste, run slash commands, or queue follow-up requests at any time.
    let input_title = if app.state == AppState::RunningTask {
        " Input (⏳ Running — Enter to queue, Shift+Enter/Ctrl+J newline, Ctrl+V paste, Esc cancel) "
    } else {
        " Input (Enter send, Shift+Enter/Ctrl+J newline, /tips Guide, Ctrl+G Garden, Ctrl+P Palette) "
    };
    let input_border = if focused && app.is_input_editable() {
        TuiPalette::title_style()
    } else {
        TuiPalette::muted_style()
    };
    app::render_multiline_input_box(
        frame,
        chunks[1],
        &app.input,
        app.cursor,
        &app.paste_store,
        input_title,
        input_border,
        focused,
        app.is_input_editable(),
        false,
    );
}

/// Render-boundary icon for `PaneType` (preserves `PaneType::icon()` test contract
/// while stripping width-ambiguous `U+FE0F` on Linux and honoring `--ascii`).
fn pane_render_icon(pane_type: PaneType) -> String {
    if crate::ui::style::is_ascii_mode() {
        return match pane_type {
            PaneType::Chat => ">",
            PaneType::Editor => "E",
            PaneType::Terminal => "$",
            PaneType::Explorer => "F",
            PaneType::Diff => "D",
            PaneType::Debug => "?",
            PaneType::Help => "H",
            PaneType::GardenHealth => "G",
            PaneType::GardenView => "V",
            PaneType::ActiveTools => "T",
            PaneType::Logs => "L",
            PaneType::StatusBar => "S",
            PaneType::PhiArena => "P",
        }
        .to_string();
    }
    crate::ui::components::tui_safe_text(pane_type.icon())
}

fn render_editor_pane(frame: &mut Frame, area: Rect, pane: &Pane) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Borders, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(
            format!(" {} {} ", pane_render_icon(pane.pane_type), pane.title()),
            TuiPalette::title_style(),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let content = Paragraph::new(
        "  No file open\n\n  Use /analyze <path> to inspect code\n  Use Alt+2 for coding layout",
    )
    .style(TuiPalette::muted_style());
    frame.render_widget(content, inner);
}

fn render_terminal_pane(frame: &mut Frame, area: Rect, pane: &Pane, state: &DashboardState) {
    use ratatui::text::{Line, Span};
    use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let probe_inner = Block::default().borders(Borders::ALL).inner(area);
    let max_logs = probe_inner.height as usize;
    let skip = state.log_scroll.min(state.max_log_scroll(max_logs));

    let icon = pane_render_icon(pane.pane_type);
    let title_str = if skip > 0 {
        format!(" {} {} (+{} scrolled) ", icon, pane.title(), skip)
    } else {
        format!(" {} {} ", icon, pane.title())
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(title_str, TuiPalette::title_style()));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if state.logs.is_empty() {
        let empty = Paragraph::new("  No terminal output yet").style(TuiPalette::muted_style());
        frame.render_widget(empty, inner);
        return;
    }

    let items: Vec<ListItem> = state
        .logs
        .iter()
        .rev()
        .skip(skip)
        .take(max_logs)
        .map(|entry| {
            let safe_msg = crate::ui::components::tui_safe_text(&entry.message);
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{} ", entry.level.render_icon()),
                    entry.level.style(),
                ),
                Span::styled(safe_msg, TuiPalette::muted_style()),
            ]))
        })
        .collect();

    frame.render_widget(List::new(items), inner);
}

/// Cached directory listing to avoid blocking read_dir on every frame.
fn cached_dir_entries() -> Vec<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    static CACHE: Mutex<Option<(Vec<String>, Instant)>> = Mutex::new(None);
    const CACHE_TTL: Duration = Duration::from_secs(2);

    let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((ref entries, ref ts)) = *guard {
        if ts.elapsed() < CACHE_TTL {
            return entries.clone();
        }
    }

    let ascii = crate::ui::style::is_ascii_mode();
    let mut entries = Vec::new();
    if let Ok(read_dir) = std::fs::read_dir(".") {
        for entry in read_dir.flatten() {
            let file_type = entry.file_type().ok();
            let icon = if ascii {
                match file_type {
                    Some(ft) if ft.is_dir() => "[D]",
                    Some(ft) if ft.is_symlink() => "[L]",
                    _ => "[F]",
                }
            } else {
                match file_type {
                    Some(ft) if ft.is_dir() => "📁",
                    Some(ft) if ft.is_symlink() => "🔗",
                    _ => "📄",
                }
            };
            let safe_name =
                crate::ui::components::tui_safe_text(&entry.file_name().to_string_lossy());
            entries.push(format!("{} {}", icon, safe_name));
        }
    }
    entries.sort();
    *guard = Some((entries.clone(), Instant::now()));
    entries
}

fn render_explorer_pane(frame: &mut Frame, area: Rect, pane: &Pane) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(
            format!(" {} {} ", pane_render_icon(pane.pane_type), pane.title()),
            TuiPalette::title_style(),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let entries = cached_dir_entries();
    if entries.is_empty() {
        let empty = Paragraph::new("  No files found").style(TuiPalette::muted_style());
        frame.render_widget(empty, inner);
        return;
    }

    let items: Vec<ListItem> = entries
        .into_iter()
        .take(inner.height as usize)
        .map(ListItem::new)
        .collect();
    frame.render_widget(List::new(items), inner);
}

fn render_diff_pane(frame: &mut Frame, area: Rect, pane: &Pane, state: &DashboardState) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Borders, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(
            format!(" {} {} ", pane_render_icon(pane.pane_type), pane.title()),
            TuiPalette::title_style(),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let summary = format!(
        "  No active diff\n\n  Session logs: {}\n  Active tools: {}\n  Use review workflows to populate diff content",
        state.logs.len(),
        state.active_tools.len()
    );
    frame.render_widget(
        Paragraph::new(summary).style(TuiPalette::muted_style()),
        inner,
    );
}

fn render_debug_pane(frame: &mut Frame, area: Rect, pane: &Pane, state: &DashboardState) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Borders, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(
            format!(" {} {} ", pane_render_icon(pane.pane_type), pane.title()),
            TuiPalette::title_style(),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let content = format!(
        "  Connected: {}\n  Tokens used: {}\n  Active tools: {}\n  Logs: {}\n  Status: {}",
        if state.connected { "yes" } else { "no" },
        state.tokens_used,
        state.active_tools.len(),
        state.logs.len(),
        crate::ui::components::tui_safe_text(&state.status_message)
    );
    frame.render_widget(
        Paragraph::new(content).style(TuiPalette::muted_style()),
        inner,
    );
}

fn render_help_pane(frame: &mut Frame, area: Rect, pane: &Pane) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Borders, Paragraph};

    let border_style = if pane.focused {
        TuiPalette::title_style()
    } else {
        TuiPalette::border_style()
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(Span::styled(
            format!(" {} {} ", pane_render_icon(pane.pane_type), pane.title()),
            TuiPalette::title_style(),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    let content = "  ?        Toggle help\n  q        Quit (press twice)\n  Ctrl+C   Force quit\n  Tab      Cycle panes\n  z        Zoom pane\n  Alt+1-6  Layout presets";
    frame.render_widget(
        Paragraph::new(content).style(TuiPalette::muted_style()),
        inner,
    );
}

/// Render pause indicator
fn render_pause_indicator(frame: &mut Frame, area: Rect) {
    use ratatui::text::Span;
    use ratatui::widgets::{Block, Clear, Paragraph};

    // Tiny terminals (< 20 wide / < 5 tall) previously panicked here on u16
    // subtract-overflow (`area.width - width`, `area.height - height - 2`),
    // killing the whole TUI mid-session. Clamp to the available area with
    // saturating arithmetic instead.
    let width = 20u16.min(area.width);
    let height = 3u16.min(area.height);
    if width == 0 || height == 0 {
        return;
    }
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height).saturating_sub(2));

    let indicator_area = Rect::new(x, y, width, height);

    frame.render_widget(Clear, indicator_area);
    let block = Block::default().style(Style::default().bg(TuiPalette::WILT));

    frame.render_widget(block, indicator_area);

    // The label needs a second row; on a 1-row sliver the block alone is
    // the best we can do.
    if height >= 2 {
        let text = Paragraph::new(Span::styled(
            " || DISPLAY PAUSED  ",
            Style::default()
                .fg(TuiPalette::PARCHMENT)
                .add_modifier(Modifier::BOLD),
        ));
        frame.render_widget(text, Rect::new(x, y + 1, width, 1));
    }
}

#[allow(clippy::items_after_test_module)]
/// The step number in a live "Step N" status signal; `None` for any other
/// "Step …" message (e.g. "Step 3 failed: …"). A legacy "Step N/M" form is
/// accepted but its M — the iteration cap, not a task total — is dropped.
pub(crate) fn parse_step_status(message: &str) -> Option<usize> {
    let rest = message.strip_prefix("Step ")?.trim();
    let num = rest.split_once('/').map_or(rest, |(cur, _)| cur);
    num.trim().parse().ok()
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/tui/mod_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod slice10_tui_symlink_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::{Arc, Mutex};

    #[test]
    fn tui_exports_and_clipboard_captures_reject_symlinked_ancestors_and_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let victim = outside.join("victim.txt");
        std::fs::write(&victim, "original-victim").unwrap();

        // 1. Symlinked `.selfware` directory refuses export, copy mirror, and clipboard image capture!
        let cwd_sym_sw = tmp.path().join("ws_sym_sw");
        std::fs::create_dir_all(&cwd_sym_sw).unwrap();
        symlink(&outside, cwd_sym_sw.join(".selfware")).unwrap();

        assert!(write_clipboard_mirror_file(&cwd_sym_sw, "secret").is_none());
        assert!(!outside.join("clipboard").exists());

        let mut app = App::new("test-model");
        app.add_assistant_message("assistant reply");
        let garden = GardenView::new();
        let shared: SharedDashboardState = Arc::new(Mutex::new(DashboardState::new("test-model")));
        let export_msg = export_session_data("transcript", &cwd_sym_sw, &mut app, &garden, &shared);
        assert!(
            export_msg.contains("Failed to export"),
            "export through symlinked .selfware must fail: {export_msg}"
        );
        assert!(!outside.join("exports").exists());

        let captured = capture_clipboard_image_with(&cwd_sym_sw, "clipboard-test.png", |stage| {
            std::fs::write(stage, b"\x89PNG\r\n\x1a\nfake")
        });
        assert!(
            captured.is_none(),
            "clipboard image capture through symlinked .selfware must return None"
        );
        assert!(!outside.join("clipboard").exists());

        // 2. Planted symlink at `last-clipboard.txt`, custom export target, or custom export parent is refused!
        let cwd_real = tmp.path().join("ws_real");
        std::fs::create_dir_all(cwd_real.join(".selfware/exports")).unwrap();
        std::fs::create_dir_all(cwd_real.join(".selfware/clipboard")).unwrap();
        symlink(
            &victim,
            cwd_real.join(".selfware/exports/last-clipboard.txt"),
        )
        .unwrap();
        symlink(
            &victim,
            cwd_real.join(".selfware/clipboard/last-clipboard.txt"),
        )
        .unwrap();

        let copy_msg = copy_target_to_clipboard("last", &cwd_real, &mut app, &garden, &shared);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original-victim");
        assert!(
            !copy_msg.contains("saved **last message**"),
            "must not claim local mirror saved when symlinked targets were refused: {copy_msg}"
        );

        let sym_custom = cwd_real.join("custom_export.md");
        symlink(&victim, &sym_custom).unwrap();
        let custom_msg = export_session_data(
            "transcript custom_export.md",
            &cwd_real,
            &mut app,
            &garden,
            &shared,
        );
        assert!(
            custom_msg.contains("Failed to export"),
            "symlinked custom export target must fail: {custom_msg}"
        );
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original-victim");

        symlink(&outside, cwd_real.join("sym_parent")).unwrap();
        let parent_msg = export_session_data(
            "transcript sym_parent/sub/out.md",
            &cwd_real,
            &mut app,
            &garden,
            &shared,
        );
        assert!(
            parent_msg.contains("Failed to export"),
            "symlinked custom export parent must fail: {parent_msg}"
        );
        assert!(!outside.join("sub").exists());

        // 3. Planted symlink at `clipboard-test.png` is refused without overwriting victim!
        symlink(
            &victim,
            cwd_real.join(".selfware/clipboard/clipboard-test.png"),
        )
        .unwrap();
        let captured_sym_dest =
            capture_clipboard_image_with(&cwd_real, "clipboard-test.png", |stage| {
                std::fs::write(stage, b"\x89PNG\r\n\x1a\nfake")
            });
        assert!(captured_sym_dest.is_none());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original-victim");

        // 4. Real clean workspace succeeds for both export and clipboard image capture.
        let cwd_clean = tmp.path().join("ws_clean");
        std::fs::create_dir_all(&cwd_clean).unwrap();
        let ok_export = export_session_data("transcript", &cwd_clean, &mut app, &garden, &shared);
        assert!(
            ok_export.contains("Exported **transcript**"),
            "clean export must succeed: {ok_export}"
        );
        let ok_cap = capture_clipboard_image_with(&cwd_clean, "clipboard-ok.png", |stage| {
            std::fs::write(stage, b"\x89PNG\r\n\x1a\nfake")
        });
        assert_eq!(
            ok_cap,
            Some(std::path::PathBuf::from(
                ".selfware/clipboard/clipboard-ok.png"
            ))
        );
    }
}
