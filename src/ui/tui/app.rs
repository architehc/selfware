//! Selfware TUI Application
//!
//! State machine for the terminal UI with multi-pane layouts.

// Feature-gated module - dead_code lint disabled at crate level

use super::{CommandPalette, StatusLine, TuiPalette};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph},
    Frame,
};

/// Application state
#[derive(Debug, Clone, PartialEq)]
pub enum AppState {
    /// Normal chat mode
    Chatting,
    /// Running a task with progress
    RunningTask,
    /// Command palette is open
    Palette,
    /// Browsing files
    FileBrowser,
    /// Viewing help
    Help,
    /// Confirming an action
    Confirming(String),
    /// Viewing digital garden
    GardenView,
}

/// Destination where [`App::on_paste_target`] routed pasted text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteTarget {
    /// Inserted `usize` characters into `App::input`.
    ChatInput(usize),
    /// Inserted `usize` characters into the open Command Palette filter (`AppState::Palette`).
    PaletteFilter(usize),
    /// Paste was ignored (empty after normalization or current `AppState` is not editable).
    Ignored,
}

/// A chat message for display
#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub role: MessageRole,
    pub content: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Tool,
}

/// Task progress for display
#[derive(Debug, Clone)]
pub struct TaskProgress {
    pub description: String,
    pub current_step: usize,
    pub total_steps: Option<usize>,
    pub current_action: String,
    pub elapsed_secs: u64,
}

/// Animation speed settings
pub const ANIMATION_SPEED_MIN: f64 = 0.25;
pub const ANIMATION_SPEED_MAX: f64 = 4.0;
pub const ANIMATION_SPEED_STEP: f64 = 0.25;
pub const ANIMATION_SPEED_DEFAULT: f64 = 1.0;

/// The main TUI application
pub struct App {
    /// Current state
    pub state: AppState,
    /// Chat messages
    pub messages: Vec<ChatMessage>,
    /// Current input buffer
    pub input: String,
    /// Cursor position in input
    pub cursor: usize,
    /// Command palette
    pub palette: CommandPalette,
    /// Task progress (if running)
    pub task_progress: Option<TaskProgress>,
    /// Status bar message
    pub status: String,
    /// Model name
    pub model: String,
    /// Whether we're connected
    pub connected: bool,
    /// Scroll offset for messages
    pub scroll: usize,
    /// Selected item in lists
    pub selected: usize,
    /// Animation speed multiplier (1.0 = normal, 2.0 = faster, 0.5 = slower)
    pub animation_speed: f64,
    /// Verbose output mode (toggled by /verbose and /compact)
    pub verbose: bool,
    /// Garden view for codebase visualization
    pub garden_view: super::GardenView,
    /// Intelligent status line
    pub status_line: StatusLine,
    /// Discovered skills for slash-command execution
    pub skill_registry: Option<crate::skills::SkillRegistry>,
    /// In-progress assistant response streamed token-by-token. Rendered as the
    /// newest (live) chat line while generating; committed to `messages` and
    /// cleared on completion.
    pub streaming_assistant: Option<String>,
}

impl App {
    /// Build the interactive Tips & Tricks guide for `/tips [topic]` in TUI Chat.
    pub fn format_tips_guide(topic: &str) -> String {
        match topic.trim().to_ascii_lowercase().as_str() {
            "data" | "copy" | "paste" | "export" | "import" | "mouse" | "select" | "image"
            | "clipboard" => {
                "📋 **Data In / Data Out — Copy, Select, Paste, Image, Export & Import**:\n  \
                 • **Mouse Drag-Select (`Ctrl+M` or `/mouse`)**: Press `Ctrl+M` to toggle `🖱️ SELECT` mode (disables TUI mouse capture so you can natively highlight & copy any text with your mouse cursor in Windows Terminal, PowerShell, macOS, or Linux). In UI mode, **Right-Click** any pane (`Chat`, `Logs`, `Garden`) to copy its clean text to your clipboard!\n  \
                 • **Fast Copy (`/copy` | `/cp` | `/yank` | `Ctrl+O`)**:\n    \
                   - `/copy` or `Ctrl+O` — Copy the last assistant reply (or press `c`/`y` inside focused `Logs` or `Garden View`)\n    \
                   - `/copy transcript` — Copy the entire clean Chat transcript (no TUI box borders!)\n    \
                   - `/copy logs`       — Copy all session logs to the system clipboard\n    \
                   - `/copy code`       — Extract & copy the latest fenced code block (` ```...``` `)\n    \
                   - `/copy garden`     — Copy the Digital Garden codebase report\n  \
                 • **Fast Paste & Image Paste (`Ctrl+V` | `/paste` | `/image`)**:\n    \
                   - `Ctrl+V` or `/paste` — Paste clipboard text, file paths, or (if an image is on your clipboard) auto-save the screenshot to `.selfware/clipboard/` and attach `[Image: <path>]`!\n    \
                   - `/paste image` or `/image [<path>]` — Explicitly capture a clipboard screenshot or attach an image file (`.png`, `.jpg`, `.webp`, `.gif`).\n  \
                 • **Fast Export & Import (`/export` | `/save` & `/import` | `/load`)**:\n    \
                   - `/export [transcript|json|logs|garden|all] [path]` — Save clean `.md`, `.json`, or `.log` to `.selfware/exports/` (and copy to clipboard).\n    \
                   - `/import <path>` — Load any text/code/log file, exported session `.json`, or image directly into Chat."
                    .to_string()
            }
            "garden" | "tree" | "explorer" => {
                "🌳 **Garden View Tips & Tricks (`/garden` | `Ctrl+G`)**:\n  \
                 • **Open / Zoom**: Press `Ctrl+G` (or run `/garden`) to focus and zoom the interactive Garden Explorer full-screen (`Tab` / `Shift+Tab` cycle panes).\n  \
                 • **Navigate**: Use `↑`/`↓` or `j`/`k` (or `PgUp`/`PgDn`, mouse wheel, or left-click) to move through directories (beds) and files (plants).\n  \
                 • **Preview File or Expand Bed (`Enter` / `i`)**: Press `Enter` on a directory bed to expand/collapse it, or press `Enter` or `i` on a file to preview it in Chat and pre-fill `/analyze <path>` ready to send with `Enter`!\n  \
                 • **Copy Path (`c` / `y` / Right-Click)**: Press `c`, `y`, or right-click inside Garden View to copy the selected path.\n  \
                 • **Expand All**: Press `a` inside Garden View (or run `/garden expand`) to expand or collapse all beds at once.\n  \
                 • **Rescan & Status**: Press `r` (or run `/garden rescan`) to refresh file metrics; run `/garden status` for a text summary in chat.\n  \
                 • **Return to Chat**: Press `Esc` to return focus directly to Chat (`Ctrl+G` toggles zoom back to Chat; `Tab` / `Shift+Tab` cycle panes)."
                    .to_string()
            }
            "chat" | "queue" | "input" => {
                "💬 **Chat & Live Steering Tips**:\n  \
                 • **Type & Queue Anytime**: You never have to wait for a run to finish! Type a follow-up instruction while the agent is working and press `Enter` to queue it (`📨 /queue list`, `/queue clear`).\n  \
                 • **Copy & Select (`Ctrl+O`, `Ctrl+M`, `/copy`)**: Press `Ctrl+O` to copy the last reply, `/copy transcript` for the whole chat, `/copy logs` for logs, `/copy code` for code, or `Ctrl+M` to toggle native mouse text selection.\n  \
                 • **Paste Text & Images (`Ctrl+V`, `/paste`, `/image`)**: Press `Ctrl+V` (or `/paste image`) to paste multi-line text, file paths, or clipboard screenshots.\n  \
                 • **Export & Import (`/export`, `/import`)**: Save transcripts/logs/JSON with `/export` or load files/sessions/images with `/import <path>`.\n  \
                 • **Command Palette**: Press `Ctrl+P` to fuzzy-search all slash commands and actions."
                    .to_string()
            }
            "phi" | "fox" | "endpoint" | "gemma" | "failover" => {
                "🦊 **Phi Fox Meta-Agent & FunctionGemma Endpoint Failover**:\n  \
                 • **Phi Fox Arena (`Ctrl+F` or `/phi`)**: Interactive HUD with `[m]` Cross-Env Bug Hunt, `[s]` Visual Screen Audit, `[t]` Multi-Terminal PTY Manager, `[e]` FunctionGemma Endpoint Scout, `[b]` Boss Drill, and `[v]` Lean 4 Proof Drill.\n  \
                 • **Direct Missions**: Run `/phi hunt [focus]`, `/phi screen`, or `/phi terminal` directly from Chat.\n  \
                 • **FunctionGemma 270M Endpoint Scout (`/endpoint scout` | `/scout` | `/gemma`)**: When your primary endpoint is down, Selfware loads local FunctionGemma 270M IT (`:8787`), probes candidate LAN/local/profile endpoints concurrently, and switches to the best verified live server automatically."
                    .to_string()
            }
            "safety" | "sandbox" | "recovery" | "unstuck" => {
                "🛡️ **Recovery, Safety & Container Sandbox Tips**:\n  \
                 • **YOLO vs Normal Mode (`Ctrl+Y` or `/yolo`)**: Toggle auto-approval of tools (hard safety floor is always active).\n  \
                 • **Unstuck a Stalled Task (`Ctrl+U` or `/unstuck`)**: Nudge the agent if a step stalls, or run `/unstuck reset` to clear progress state.\n  \
                 • **Undo / Rollback (`Ctrl+Z` or `/rollback`)**: Immediately revert the last agent file edit or inspect git recovery checkpoints.\n  \
                 • **Container Sandbox (`Ctrl+K` or `/sandbox on`)**: Isolate command execution inside Docker/Podman (`--network none --cap-drop ALL`).\n  \
                 • **Cancel Task (`Esc`)**: Press `Esc` with an empty input box to cancel the in-flight task."
                    .to_string()
            }
            _ => {
                "💡 **Selfware UI Chat — Tips & Tricks Playbook** (`/tips [data|chat|garden|phi|safety]`):\n\
                 \n\
                 1. 📋 **Fast Data In & Out (Copy, Select, Paste, Image, Export, Import)**:\n  \
                    • **Copy**: `Ctrl+O` or `/copy [last|transcript|logs|code|garden]` (or Right-Click any pane, or press `c`/`y` in focused `Logs`/`Garden`).\n  \
                    • **Mouse Text Select**: Press `Ctrl+M` (or `/mouse`) to toggle native mouse drag-select vs UI clicking.\n  \
                    • **Paste & Images**: `Ctrl+V` or `/paste [text|image|<path>]` (auto-captures clipboard screenshots to `.selfware/clipboard/`!).\n  \
                    • **Export / Import**: `/export [transcript|json|logs|garden|all] [path]` and `/import <path>`.\n\
                 \n\
                 2. 💬 **Chat & Live Steering**:\n  \
                    • Type a prompt and press `Enter`. While a task is running, keep typing and press `Enter` to **queue/steer** follow-up instructions (`📨 /queue`).\n  \
                    • Press `Ctrl+P` to open the fuzzy **Command Palette**.\n\
                 \n\
                 3. 🌳 **Interactive Garden View (`Ctrl+G`, `Tab`, or `/garden`)**:\n  \
                    • `Tab` / `Shift+Tab` cycle panes; `Ctrl+G` (or `/garden`) opens and zooms the codebase **Garden Explorer** (auto-expands top directory).\n  \
                    • Inside Garden View: `↑/↓` or `j/k` to move · `Enter` on a folder to expand/collapse · `Enter` or `i` on a file to preview it in Chat and pre-fill `/analyze <path>` ready to send with `Enter` · `c`/`y` to copy path · `a` to expand all · `z` to zoom · `Esc` to return to Chat.\n\
                 \n\
                 4. 🦊 **Phi Fox & FunctionGemma Endpoint Failover (`Ctrl+F`, `/phi`, `/endpoint`)**:\n  \
                    • Press `Ctrl+F` (or `/phi`) for the **Phi Fox Arena**: `[m]` Bug Hunt · `[s]` Screen Audit · `[t]` Multi-Terminal · `[e]` Endpoint Scout.\n  \
                    • Endpoint down? Run `/endpoint scout` (or `/gemma`) to load local **FunctionGemma 270M** and automatically switch to a verified live LAN/local endpoint.\n\
                 \n\
                 5. 🛡️ **Recovery, Undo & Container Isolation**:\n  \
                    • `Ctrl+Y` (`/yolo`) toggle auto-approval · `Ctrl+K` (`/sandbox`) toggle container isolation · `Ctrl+U` (`/unstuck`) nudge stalled task · `Ctrl+Z` (`/rollback`) undo last edit · `Esc` cancel run."
                    .to_string()
            }
        }
    }

    /// Create a new app instance
    pub fn new(model: &str) -> Self {
        Self {
            state: AppState::Chatting,
            messages: vec![ChatMessage {
                role: MessageRole::System,
                content: "Welcome to your Selfware workshop! 🦊🌱\n\
                          • Quick Start: Type any coding task and press Enter (while running, press Enter to queue follow-ups).\n\
                          • Data I/O:    Ctrl+O /copy (last/transcript/logs/code) · Ctrl+M Mouse Select · Ctrl+V /paste (text/image) · /export · /import\n\
                          • Power Keys:  Ctrl+P Palette · Ctrl+G Garden Explorer · Ctrl+F Phi Fox Arena · Ctrl+Y YOLO · Ctrl+K Sandbox · ? Help\n\
                          • Commands:    /tips (Playbook) · /garden (Codebase Tree) · /endpoint scout (FunctionGemma Failover) · /phi hunt · /workflow"
                    .into(),
                timestamp: chrono::Local::now().format("%H:%M").to_string(),
            }],
            input: String::new(),
            cursor: 0,
            palette: CommandPalette::new(),
            task_progress: None,
            status: "Ready".into(),
            model: model.into(),
            // Not connected until the model actually responds (see
            // append_streaming / add_assistant_message).
            connected: false,
            scroll: 0,
            selected: 0,
            animation_speed: ANIMATION_SPEED_DEFAULT,
            verbose: false,
            garden_view: super::GardenView::new(),
            status_line: StatusLine::with_session(model),
            skill_registry: None,
            streaming_assistant: None,
        }
    }

    /// Add a user message
    pub fn add_user_message(&mut self, content: &str) {
        self.messages.push(ChatMessage {
            role: MessageRole::User,
            content: content.into(),
            timestamp: chrono::Local::now().format("%H:%M").to_string(),
        });
    }

    /// Append a streamed chunk to the in-progress assistant response.
    pub fn append_streaming(&mut self, text: &str) {
        // Streamed bytes from the model prove the connection is live.
        self.connected = true;
        self.streaming_assistant
            .get_or_insert_with(String::new)
            .push_str(text);
    }

    /// Clear the in-progress streaming buffer (called once the full message is
    /// committed on completion).
    pub fn clear_streaming(&mut self) {
        self.streaming_assistant = None;
    }

    /// Finalize the in-progress streamed turn: commit it as a static assistant
    /// message and clear the live buffer. Called at each turn boundary (tool
    /// start, new step) so a multi-turn run renders as separate messages
    /// instead of one ever-growing run-on block. No-op when the buffer is
    /// empty or whitespace-only.
    pub fn commit_streaming(&mut self) {
        if let Some(text) = self.streaming_assistant.take() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                self.add_assistant_message(trimmed);
            }
        }
    }

    /// Add an assistant message
    pub fn add_assistant_message(&mut self, content: &str) {
        // Receiving an assistant message means we reached the model.
        self.connected = true;
        // Tool-call markup and reasoning blocks are not chat text: a bare
        // `</tool_call>` used to appear as its own 🦊 message.
        let visible = crate::agent::visible_response_text(content);
        if visible.is_empty() {
            return;
        }
        self.messages.push(ChatMessage {
            role: MessageRole::Assistant,
            content: visible,
            timestamp: chrono::Local::now().format("%H:%M").to_string(),
        });
    }

    /// Add a system message
    pub fn add_system_message(&mut self, content: &str) {
        self.messages.push(ChatMessage {
            role: MessageRole::System,
            content: content.into(),
            timestamp: chrono::Local::now().format("%H:%M").to_string(),
        });
    }

    /// Add a tool output message
    pub fn add_tool_message(&mut self, tool_name: &str, output: &str) {
        self.messages.push(ChatMessage {
            role: MessageRole::Tool,
            content: format!("[{}] {}", tool_name, output),
            timestamp: chrono::Local::now().format("%H:%M").to_string(),
        });
    }

    /// Clear chat history (keeping a fresh system message).
    ///
    /// Also clears any in-progress streaming buffer so that a partial
    /// assistant response does not persist after the history is wiped.
    pub fn clear_chat(&mut self) {
        self.messages.clear();
        self.clear_streaming();
        // /clear resets the underlying model conversation (see the /clear
        // handler), so a "partial" clear that wiped only the transcript left
        // stale task progress and token/context counters on screen. Reset those
        // too so the cleared view truthfully reflects a fresh conversation.
        self.task_progress = None;
        self.state = AppState::Chatting;
        self.status_line.reset_usage();
        self.messages.push(ChatMessage {
            role: MessageRole::System,
            content: "Chat cleared.".into(),
            timestamp: chrono::Local::now().format("%H:%M").to_string(),
        });
        self.scroll = 0;
    }

    /// Set task progress
    pub fn set_progress(&mut self, progress: TaskProgress) {
        self.task_progress = Some(progress);
        self.state = AppState::RunningTask;
    }

    /// Update the step counter from a live "Step N" signal, so the header
    /// advances during a run instead of being frozen at its initial value.
    /// No total is recorded: the agent's iteration cap is a safety limit,
    /// not the task's length. Creates the progress entry if a run is active
    /// but none was set yet.
    pub fn update_step_progress(&mut self, current_step: usize) {
        match self.task_progress.as_mut() {
            Some(p) => {
                p.current_step = current_step;
                p.total_steps = None;
            }
            None => {
                self.set_progress(TaskProgress {
                    description: "Processing...".into(),
                    current_step,
                    total_steps: None,
                    current_action: "Working".into(),
                    elapsed_secs: 0,
                });
            }
        }
    }

    /// Clear task progress
    pub fn clear_progress(&mut self) {
        self.task_progress = None;
        self.state = AppState::Chatting;
    }

    /// Toggle command palette
    pub fn toggle_palette(&mut self) {
        self.state = if self.state == AppState::Palette {
            AppState::Chatting
        } else {
            AppState::Palette
        };
    }

    /// Render the application
    pub fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();

        // Handle garden view as full-screen overlay
        if self.state == AppState::GardenView {
            self.render_header(
                frame,
                Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(3)])
                    .split(area)[0],
            );

            let main_area = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3), // Header (already rendered)
                    Constraint::Min(10),   // Garden view
                    Constraint::Length(1), // Status bar
                ])
                .split(area)[1];

            self.garden_view.render(frame, main_area);

            let status_area = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(10),
                    Constraint::Length(1),
                ])
                .split(area)[2];
            self.render_status_bar(frame, status_area);
            return;
        }

        // Create main layout
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(3), // Header
                Constraint::Min(10),   // Main content
                Constraint::Length(3), // Input area
                Constraint::Length(1), // Status bar
            ])
            .split(area);

        self.render_header(frame, chunks[0]);
        self.render_messages(frame, chunks[1]);
        self.render_input(frame, chunks[2]);
        self.render_status_bar(frame, chunks[3]);

        // Render overlay if palette is open
        if self.state == AppState::Palette {
            self.render_palette(frame, area);
        }
    }

    /// Build the header title, appending live step progress while a task runs.
    fn header_title(&self) -> String {
        match (&self.state, self.task_progress.as_ref()) {
            (AppState::RunningTask, Some(p)) => {
                let steps = match p.total_steps {
                    Some(total) => format!("{}/{}", p.current_step, total),
                    None => p.current_step.to_string(),
                };
                format!(
                    " 🦊 Selfware Workshop — {} · step {} · {} ",
                    self.model, steps, p.current_action
                )
            }
            _ => format!(" 🦊 Selfware Workshop — {} ", self.model),
        }
    }

    /// Render the header
    fn render_header(&self, frame: &mut Frame, area: Rect) {
        let title = self.header_title();
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(TuiPalette::border_style())
            .title(Span::styled(title, TuiPalette::title_style()));

        frame.render_widget(block, area);
    }

    /// Render chat messages
    fn render_messages(&self, frame: &mut Frame, area: Rect) {
        // Messages pane is "focused" when we're not in palette or other overlay modes
        let is_focused = self.state == AppState::Chatting || self.state == AppState::RunningTask;
        let border_style = if is_focused {
            TuiPalette::border_style()
        } else {
            TuiPalette::muted_style()
        };

        let title = if is_focused {
            " Messages ".into()
        } else {
            format!(" Messages [{}] ", self.state_label())
        };

        let inner = Block::default()
            .borders(Borders::ALL)
            .border_style(border_style)
            .title(Span::styled(title, border_style));

        let inner_area = inner.inner(area);
        frame.render_widget(inner, area);

        // Chronological, newest at the bottom (same as the dashboard chat
        // pane — see `chat_rows_chronological`).
        let msg_width = inner_area.width as usize;
        let visible = self.messages.len().saturating_sub(self.scroll);
        let entries: Vec<(String, String, Style)> = self.messages[..visible]
            .iter()
            .map(|msg| {
                let style = match msg.role {
                    MessageRole::User => Style::default().fg(TuiPalette::AMBER),
                    MessageRole::Assistant => Style::default().fg(TuiPalette::GARDEN_GREEN),
                    MessageRole::System => TuiPalette::muted_style(),
                    MessageRole::Tool => Style::default().fg(TuiPalette::COPPER),
                };
                let prefix = match msg.role {
                    MessageRole::User => "You",
                    MessageRole::Assistant => "🦊",
                    MessageRole::System => "📋",
                    MessageRole::Tool => "🔧",
                };
                (
                    format!("{} {} ", msg.timestamp, prefix),
                    msg.content.clone(),
                    style,
                )
            })
            .collect();
        let items: Vec<ListItem> =
            super::chat_rows_chronological(&entries, msg_width, inner_area.height as usize)
                .into_iter()
                .map(|(row, style)| ListItem::new(Line::from(Span::styled(row, style))))
                .collect();

        let messages = List::new(items);
        frame.render_widget(messages, inner_area);
    }

    /// Render input area
    fn render_input(&self, frame: &mut Frame, area: Rect) {
        let is_focused = self.state == AppState::Chatting;
        let border_style = if is_focused {
            Style::default()
                .fg(TuiPalette::AMBER)
                .add_modifier(Modifier::BOLD)
        } else {
            TuiPalette::muted_style()
        };

        let title = if is_focused {
            " Input ".into()
        } else {
            format!(" Input [{}] ", self.state_label())
        };

        let input_block = Block::default()
            .borders(Borders::ALL)
            .border_style(border_style)
            .title(Span::styled(title, border_style));

        let inner = input_block.inner(area);
        frame.render_widget(input_block, area);

        let single_line: String = self
            .input
            .chars()
            .map(|ch| if ch == '\n' || ch == '\r' { '↵' } else { ch })
            .collect();
        let avail_cols = inner.width.saturating_sub(2) as usize;
        let char_vec: Vec<char> = single_line.chars().collect();
        let clamped_cursor = self.cursor.min(char_vec.len());
        let h_offset = if avail_cols > 0 && clamped_cursor >= avail_cols {
            clamped_cursor + 1 - avail_cols
        } else {
            0
        };
        let visible_input: String = char_vec
            .into_iter()
            .skip(h_offset)
            .take(avail_cols.max(1))
            .collect();

        let input_text = if is_focused {
            Paragraph::new(format!("❯ {}", visible_input))
                .style(Style::default().fg(TuiPalette::PARCHMENT))
        } else {
            Paragraph::new(" — ".to_string()).style(TuiPalette::muted_style())
        };
        frame.render_widget(input_text, inner);

        // Show cursor only when focused
        if is_focused && inner.width > 0 && inner.height > 0 {
            let rel_cursor = clamped_cursor.saturating_sub(h_offset);
            let cursor_x = inner
                .x
                .saturating_add(2)
                .saturating_add(u16::try_from(rel_cursor).unwrap_or(u16::MAX))
                .min(inner.x.saturating_add(inner.width.saturating_sub(1)));
            frame.set_cursor_position((cursor_x, inner.y));
        }
    }

    /// Get a short label for the current state
    fn state_label(&self) -> &'static str {
        match self.state {
            AppState::Chatting => "chat",
            AppState::RunningTask => "task",
            AppState::Palette => "palette",
            AppState::FileBrowser => "files",
            AppState::Help => "help",
            AppState::Confirming(_) => "confirm",
            AppState::GardenView => "garden",
        }
    }

    /// Render status bar
    fn render_status_bar(&self, frame: &mut Frame, area: Rect) {
        self.status_line.render(frame, area);
    }

    /// Update the status line with current app state
    pub fn refresh_status_line(&mut self) {
        self.status_line.connected = self.connected;
        self.status_line.status_message = Some(self.status.clone());
    }

    /// Render command palette overlay
    pub(crate) fn render_palette(&self, frame: &mut Frame, area: Rect) {
        // Center the palette
        let palette_width = 60.min(area.width.saturating_sub(4));
        let palette_height = 15.min(area.height.saturating_sub(4));
        let x = area.width.saturating_sub(palette_width) / 2;
        let y = area.height.saturating_sub(palette_height) / 3;

        let palette_area = Rect::new(x, y, palette_width, palette_height);

        // Clear background
        let clear = Block::default().style(Style::default().bg(TuiPalette::INK));
        frame.render_widget(clear, palette_area);

        // Render palette
        self.palette.render(frame, palette_area, None);
    }

    /// Byte offset in `self.input` for the current char-index cursor.
    fn cursor_byte_offset(&self) -> usize {
        self.input
            .char_indices()
            .nth(self.cursor)
            .map(|(i, _)| i)
            .unwrap_or(self.input.len())
    }

    /// Whether the chat input buffer accepts typing/paste right now.
    /// Allows typing both when idle (`Chatting`), while a task is running
    /// (`RunningTask`), and if an exit confirmation (`Confirming`) was
    /// triggered by `Esc`, so the operator is never locked out of typing.
    pub fn is_input_editable(&self) -> bool {
        matches!(
            self.state,
            AppState::Chatting | AppState::RunningTask | AppState::Confirming(_)
        )
    }

    /// Whether a paste operation right now will insert into `self.input`
    /// (rather than the Command Palette filter or a non-editable view).
    pub fn accepts_chat_input_paste(&self) -> bool {
        self.state != AppState::Palette && self.is_input_editable()
    }

    /// Handle character input
    pub fn on_char(&mut self, c: char) {
        if matches!(self.state, AppState::Confirming(_)) {
            self.state = AppState::Chatting;
            self.status = "Ready".into();
        }
        if self.is_input_editable() {
            let byte_idx = self.cursor_byte_offset();
            self.input.insert(byte_idx, c);
            self.cursor += 1;
        } else if self.state == AppState::Palette {
            self.palette.on_char(c);
        }
    }

    /// Paste a block of text into the current input buffer (or palette filter),
    /// normalizing embedded newlines/CRs into spaces so multi-line pastes never
    /// prematurely submit partial lines. Returns a [`PasteTarget`] distinguishing
    /// `App::input` insertion from `AppState::Palette` filter insertion.
    pub fn on_paste_target(&mut self, text: &str) -> PasteTarget {
        if matches!(self.state, AppState::Confirming(_)) {
            self.state = AppState::Chatting;
            self.status = "Ready".into();
        }
        let normalized: String = text
            .chars()
            .map(|ch| match ch {
                '\r' | '\n' | '\t' => ' ',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect();
        let trimmed = normalized.trim_matches('\0');
        if trimmed.is_empty() {
            return PasteTarget::Ignored;
        }
        if self.state == AppState::Palette {
            for ch in trimmed.chars() {
                self.palette.on_char(ch);
            }
            PasteTarget::PaletteFilter(trimmed.chars().count())
        } else if self.is_input_editable() {
            let byte_idx = self.cursor_byte_offset();
            self.input.insert_str(byte_idx, trimmed);
            let count = trimmed.chars().count();
            self.cursor += count;
            PasteTarget::ChatInput(count)
        } else {
            PasteTarget::Ignored
        }
    }

    /// Paste a block of text into the current input buffer (or palette filter),
    /// normalizing embedded newlines/CRs into spaces so multi-line pastes never
    /// prematurely submit partial lines. Returns the number of characters inserted.
    pub fn on_paste(&mut self, text: &str) -> usize {
        match self.on_paste_target(text) {
            PasteTarget::ChatInput(n) | PasteTarget::PaletteFilter(n) => n,
            PasteTarget::Ignored => 0,
        }
    }

    /// Handle backspace
    pub fn on_backspace(&mut self) {
        if matches!(self.state, AppState::Confirming(_)) {
            self.state = AppState::Chatting;
            self.status = "Ready".into();
        }
        if self.is_input_editable() && self.cursor > 0 {
            self.cursor -= 1;
            let byte_idx = self.cursor_byte_offset();
            self.input.remove(byte_idx);
        } else if self.state == AppState::Palette {
            self.palette.on_backspace();
        }
    }

    /// Handle left arrow
    pub fn on_left(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
        }
    }

    /// Handle right arrow
    pub fn on_right(&mut self) {
        // Bound by CHARACTER count (cursor is a char index), not byte length.
        if self.cursor < self.input.chars().count() {
            self.cursor += 1;
        }
    }

    /// Handle up arrow
    pub fn on_up(&mut self) {
        if self.state == AppState::Palette {
            self.palette.previous();
        } else if self.scroll + 1 < self.messages.len() {
            self.scroll += 1;
        }
    }

    /// Handle down arrow
    pub fn on_down(&mut self) {
        if self.state == AppState::Palette {
            self.palette.next();
        } else if self.scroll > 0 {
            self.scroll -= 1;
        }
    }

    /// Handle enter key
    pub fn on_enter(&mut self) -> Option<String> {
        if matches!(self.state, AppState::Confirming(_)) {
            self.state = AppState::Chatting;
            self.status = "Ready".into();
        }
        if self.state == AppState::Palette {
            if let Some(cmd) = self.palette.selected_command() {
                self.state = AppState::Chatting;
                return Some(cmd);
            }
            None
        } else if !self.input.is_empty() {
            let input = std::mem::take(&mut self.input);
            self.cursor = 0;
            Some(input)
        } else {
            None
        }
    }

    /// Handle escape key
    ///
    /// Esc behavior hierarchy:
    /// 1. If palette is open -> close palette and reset it
    /// 2. If confirming -> cancel confirmation
    /// 3. If running task -> cancel/close task view
    /// 4. If file browser -> close file browser
    /// 5. If help -> close help
    /// 6. If chatting with input -> clear input
    /// 7. If chatting (clean state) -> show exit confirmation
    pub fn on_escape(&mut self) {
        match self.state {
            AppState::Palette => {
                self.palette.reset();
                self.state = AppState::Chatting;
                self.status = "Command palette closed".into();
            }
            AppState::Confirming(_) => {
                self.state = AppState::Chatting;
                self.status = "Cancelled".into();
            }
            AppState::RunningTask => {
                self.task_progress = None;
                self.state = AppState::Chatting;
                self.status = "Task view closed".into();
            }
            AppState::FileBrowser => {
                self.state = AppState::Chatting;
                self.status = "File browser closed".into();
            }
            AppState::Help => {
                self.state = AppState::Chatting;
                self.status = "Help closed".into();
            }
            AppState::GardenView => {
                self.state = AppState::Chatting;
                self.status = "Garden view closed".into();
            }
            AppState::Chatting => {
                if !self.input.is_empty() {
                    // First escape clears input
                    self.input.clear();
                    self.cursor = 0;
                    self.status = "Input cleared".into();
                } else {
                    // Clean state - show exit confirmation
                    self.state = AppState::Confirming("Press Enter to exit, Esc to cancel".into());
                    self.status = "Exit?".into();
                }
            }
        }
    }

    /// Increase animation speed (+ key)
    pub fn on_plus(&mut self) {
        self.animation_speed =
            (self.animation_speed + ANIMATION_SPEED_STEP).min(ANIMATION_SPEED_MAX);
        self.status = format!("Animation speed: {:.0}%", self.animation_speed * 100.0);
    }

    /// Decrease animation speed (- key)
    pub fn on_minus(&mut self) {
        self.animation_speed =
            (self.animation_speed - ANIMATION_SPEED_STEP).max(ANIMATION_SPEED_MIN);
        self.status = format!("Animation speed: {:.0}%", self.animation_speed * 100.0);
    }

    /// Get animation delay based on current speed
    /// Returns the delay in milliseconds to use between animation frames
    pub fn animation_delay_ms(&self) -> u64 {
        // Base delay is 100ms, adjusted by speed (faster = shorter delay)
        let base_delay = 100.0;
        (base_delay / self.animation_speed) as u64
    }

    /// Get animation speed as percentage string
    pub fn animation_speed_display(&self) -> String {
        format!("{:.0}%", self.animation_speed * 100.0)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/tui/app/app_test.rs"]
mod tests;
