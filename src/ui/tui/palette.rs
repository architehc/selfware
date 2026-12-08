//! Command Palette
//!
//! Fuzzy command search like VS Code (Ctrl+P / Ctrl+Shift+P).

// Feature-gated module - dead_code lint disabled at crate level

use super::TuiPalette;
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
    Frame,
};

/// A command in the palette
#[derive(Debug, Clone)]
pub struct PaletteCommand {
    /// Display name
    pub name: String,
    /// Description
    pub description: String,
    /// The actual command to execute
    pub command: String,
    /// Category for grouping
    pub category: CommandCategory,
    /// Keyboard shortcut (for display)
    pub shortcut: Option<String>,
}

/// Command categories
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CommandCategory {
    Chat,
    File,
    #[allow(dead_code)]
    Git,
    Tool,
    Navigation,
    #[allow(dead_code)]
    Settings,
}

impl CommandCategory {
    fn icon(&self) -> &'static str {
        match self {
            Self::Chat => "💬",
            Self::File => "📄",
            Self::Git => "🌿",
            Self::Tool => "🔧",
            Self::Navigation => "🧭",
            Self::Settings => "⚙️",
        }
    }

    fn render_icon(&self) -> &'static str {
        if crate::ui::style::is_ascii_mode() {
            return match self {
                Self::Chat => ">",
                Self::File => "F",
                Self::Git => "G",
                Self::Tool => "T",
                Self::Navigation => "N",
                Self::Settings => "S",
            };
        }
        match self {
            Self::Settings => "⚙",
            other => other.icon(),
        }
    }
}

/// The command palette
pub struct CommandPalette {
    /// All available commands
    commands: Vec<PaletteCommand>,
    /// Filtered commands based on query
    filtered: Vec<usize>,
    /// Current query
    query: String,
    /// Selected index
    selected: usize,
    /// Fuzzy matcher
    matcher: SkimMatcherV2,
}

impl CommandPalette {
    /// Create a new command palette with default commands
    pub fn new() -> Self {
        let commands = Self::default_commands();
        let filtered: Vec<usize> = (0..commands.len()).collect();

        Self {
            commands,
            filtered,
            query: String::new(),
            selected: 0,
            matcher: SkimMatcherV2::default(),
        }
    }

    /// Get default commands
    fn default_commands() -> Vec<PaletteCommand> {
        vec![
            // Chat commands
            PaletteCommand {
                name: "Clear conversation".into(),
                description: "Clear all messages and start fresh".into(),
                command: "/clear".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Show help".into(),
                description: "Display available commands".into(),
                command: "/help".into(),
                category: CommandCategory::Chat,
                shortcut: Some("F1".into()),
            },
            PaletteCommand {
                name: "Tips & Tricks Playbook".into(),
                description:
                    "Learn how to use Selfware UI Chat, Garden View, Phi Fox, and shortcuts (`/tips`)"
                        .into(),
                command: "/tips".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Open Interactive Garden Explorer".into(),
                description:
                    "Browse codebase beds & files, health metrics, and inspect in chat (`/garden`)"
                        .into(),
                command: "/garden".into(),
                category: CommandCategory::Navigation,
                shortcut: Some("Ctrl+G".into()),
            },
            PaletteCommand {
                name: "Copy Last Response to Clipboard".into(),
                description:
                    "Copy the most recent assistant reply to the system clipboard (`/copy last`)"
                        .into(),
                command: "/copy last".into(),
                category: CommandCategory::Chat,
                shortcut: Some("Ctrl+O".into()),
            },
            PaletteCommand {
                name: "Copy Full Transcript to Clipboard".into(),
                description:
                    "Copy the entire clean chat transcript to the system clipboard (`/copy transcript`)"
                        .into(),
                command: "/copy transcript".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Copy Session Logs to Clipboard".into(),
                description: "Copy all session logs to the system clipboard (`/copy logs`)".into(),
                command: "/copy logs".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Copy Last Code Block to Clipboard".into(),
                description:
                    "Extract and copy the latest fenced code snippet to clipboard (`/copy code`)"
                        .into(),
                command: "/copy code".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "Paste Text or Image from Clipboard".into(),
                description:
                    "Paste clipboard text, file path, or screenshot image (`/paste` or `/paste image`)"
                        .into(),
                command: "/paste".into(),
                category: CommandCategory::Chat,
                shortcut: Some("Ctrl+V".into()),
            },
            PaletteCommand {
                name: "Paste Clipboard Screenshot / Image".into(),
                description:
                    "Capture clipboard bitmap image to `.selfware/clipboard/` and attach (`/paste image`)"
                        .into(),
                command: "/paste image".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "Export Session (Transcript / JSON / Logs / Garden)".into(),
                description:
                    "Export clean Markdown transcript, JSON, or logs to disk & clipboard (`/export`)"
                        .into(),
                command: "/export transcript".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "Import File, Session JSON, or Image".into(),
                description:
                    "Load a code/text file, exported session JSON, or image into chat (`/import <path>`)"
                        .into(),
                command: "/import ".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "Toggle Mouse Text Selection vs UI Clicks".into(),
                description:
                    "Switch between native mouse drag-select/copy and TUI pane clicking (`/mouse toggle`)"
                        .into(),
                command: "/mouse toggle".into(),
                category: CommandCategory::Settings,
                shortcut: Some("Ctrl+M".into()),
            },
            PaletteCommand {
                name: "Show status".into(),
                description: "Display agent status and memory".into(),
                command: "/status".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Show memory".into(),
                description: "Display memory statistics".into(),
                command: "/memory".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Compact context".into(),
                description: "Compress the conversation context now".into(),
                command: "/compact".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Show cost".into(),
                description: "Token totals and cost (when the endpoint bills)".into(),
                command: "/cost".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Show or switch model".into(),
                description: "Current model/endpoint; `/model <name>` hot-switches".into(),
                command: "/model".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Scout live endpoint (FunctionGemma 270M)".into(),
                description:
                    "Load FunctionGemma 270M to find & switch to a live endpoint (`/endpoint scout`)"
                        .into(),
                command: "/endpoint scout".into(),
                category: CommandCategory::Settings,
                shortcut: None,
            },
            PaletteCommand {
                name: "Toggle YOLO mode".into(),
                description: "Auto-approve all tool calls for this session (`/yolo [on|off]`)"
                    .into(),
                command: "/yolo".into(),
                category: CommandCategory::Settings,
                shortcut: Some("Ctrl+Y".into()),
            },
            PaletteCommand {
                name: "Cycle execution mode".into(),
                description: "Switch between normal, auto-edit, yolo, and daemon (`/mode`)".into(),
                command: "/mode".into(),
                category: CommandCategory::Settings,
                shortcut: None,
            },
            PaletteCommand {
                name: "Unstuck running task".into(),
                description: "Nudge or reset a stalled task (`/unstuck [nudge|reset]`)".into(),
                command: "/unstuck".into(),
                category: CommandCategory::Tool,
                shortcut: Some("Ctrl+U".into()),
            },
            PaletteCommand {
                name: "Rollback / Undo".into(),
                description: "Revert last file edit or stash working tree (`/rollback`)".into(),
                command: "/rollback".into(),
                category: CommandCategory::Git,
                shortcut: Some("Ctrl+Z".into()),
            },
            PaletteCommand {
                name: "Toggle container sandbox".into(),
                description: "Isolate command execution in a safe container (`/sandbox`)".into(),
                command: "/sandbox".into(),
                category: CommandCategory::Settings,
                shortcut: Some("Ctrl+K".into()),
            },
            PaletteCommand {
                name: "View message queue".into(),
                description: "Inspect or clear messages queued while processing (`/queue`)".into(),
                command: "/queue".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            PaletteCommand {
                name: "Agentic workflows".into(),
                description:
                    "List SWL/YAML workflows, queue presets (tdd/bugfix/contained-dev/phi), or scaffold (`/workflow`)"
                        .into(),
                command: "/workflow".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Phi Fox Arena & Meta-Agent Hub".into(),
                description:
                    "Open interactive Phi Fox Arena (`Ctrl+F`) or launch visual/terminal missions (`/phi`)"
                        .into(),
                command: "/phi".into(),
                category: CommandCategory::Tool,
                shortcut: Some("Ctrl+F".into()),
            },
            PaletteCommand {
                name: "Phi Fox: Cross-Environment Bug Hunt".into(),
                description:
                    "Visual screen reader + multi-terminal + container + test-server bug hunt (`/phi hunt`)"
                        .into(),
                command: "/phi hunt".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Phi Fox: Visual Screen & Window Audit".into(),
                description:
                    "Capture screen, list windows, and run vision analysis (`/phi screen`)"
                        .into(),
                command: "/phi screen".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Phi Fox: Multi-Terminal Orchestrator".into(),
                description:
                    "Enumerate and manage PTY terminal sessions & processes (`/phi terminal`)"
                        .into(),
                command: "/phi terminal".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Quit".into(),
                description: "Leave the session".into(),
                command: "/quit".into(),
                category: CommandCategory::Chat,
                shortcut: None,
            },
            // File commands
            PaletteCommand {
                name: "Analyze codebase".into(),
                description: "Survey the structure of a directory".into(),
                command: "/analyze ".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "Review file".into(),
                description: "Review code in a specific file".into(),
                command: "/review ".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            PaletteCommand {
                name: "View garden".into(),
                description: "Visualize codebase as digital garden".into(),
                command: "/garden".into(),
                category: CommandCategory::File,
                shortcut: None,
            },
            // Tool commands
            PaletteCommand {
                name: "Orchestrate multi-agent task".into(),
                description:
                    "Decompose and run a task with supervised tool-bearing subagents (`/orchestrate <task>`)"
                        .into(),
                command: "/orchestrate ".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Launch multi-agent swarm".into(),
                description:
                    "Orchestrate a multi-agent swarm task with supervised subagents (`/swarm <task>`)"
                        .into(),
                command: "/swarm ".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "List live subagents".into(),
                description: "Inspect active and completed subagents (`/subagent list`)".into(),
                command: "/subagent list".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "List agents & subagents".into(),
                description: "Show live subagents and configured swarm roster (`/agents`)".into(),
                command: "/agents".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "List tools".into(),
                description: "Show all available tools".into(),
                command: "/tools".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            PaletteCommand {
                name: "Create plan".into(),
                description: "Create a detailed plan for a task".into(),
                command: "/plan ".into(),
                category: CommandCategory::Tool,
                shortcut: None,
            },
            // Navigation commands
            PaletteCommand {
                name: "View journal".into(),
                description: "Browse saved task entries".into(),
                command: "/journal".into(),
                category: CommandCategory::Navigation,
                shortcut: None,
            },
            // Exit
            PaletteCommand {
                name: "Exit".into(),
                description: "Leave the workshop".into(),
                command: "exit".into(),
                category: CommandCategory::Navigation,
                shortcut: Some("Ctrl+C".into()),
            },
        ]
    }

    /// Filter commands based on current query
    pub fn filter(&mut self) {
        if self.query.is_empty() {
            self.filtered = (0..self.commands.len()).collect();
        } else {
            let mut scored: Vec<(i64, usize)> = self
                .commands
                .iter()
                .enumerate()
                .filter_map(|(i, cmd)| {
                    let name_score = self.matcher.fuzzy_match(&cmd.name, &self.query);
                    let desc_score = self.matcher.fuzzy_match(&cmd.description, &self.query);
                    let cmd_score = self.matcher.fuzzy_match(&cmd.command, &self.query);

                    let best_score = [name_score, desc_score, cmd_score]
                        .into_iter()
                        .flatten()
                        .max();

                    best_score.map(|score| (score, i))
                })
                .collect();

            scored.sort_by_key(|x| std::cmp::Reverse(x.0));
            self.filtered = scored.into_iter().map(|(_, i)| i).collect();
        }

        // Reset selection
        self.selected = 0;
    }

    /// Handle character input
    pub fn on_char(&mut self, c: char) {
        self.query.push(c);
        self.filter();
    }

    /// Handle pasted filter text in a single pass.
    pub fn on_paste(&mut self, text: &str) {
        self.query.push_str(text);
        self.filter();
    }

    /// Handle backspace
    pub fn on_backspace(&mut self) {
        self.query.pop();
        self.filter();
    }

    /// Select next item
    pub fn next(&mut self) {
        if !self.filtered.is_empty() {
            self.selected = (self.selected + 1) % self.filtered.len();
        }
    }

    /// Select previous item
    pub fn previous(&mut self) {
        if !self.filtered.is_empty() {
            self.selected = self
                .selected
                .checked_sub(1)
                .unwrap_or(self.filtered.len() - 1);
        }
    }

    /// Get the selected command
    pub fn selected_command(&self) -> Option<String> {
        self.filtered
            .get(self.selected)
            .map(|&i| self.commands[i].command.clone())
    }

    /// Reset the palette
    pub fn reset(&mut self) {
        self.query.clear();
        self.selected = 0;
        self.filter();
    }

    /// Render the palette
    pub fn render(&self, frame: &mut Frame, area: Rect, selected_override: Option<usize>) {
        use ratatui::layout::Alignment;
        use ratatui::style::Modifier;

        // Clear background
        frame.render_widget(Clear, area);

        // Create block with prominent border to indicate modal state
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(
                Style::default()
                    .fg(TuiPalette::AMBER)
                    .add_modifier(Modifier::BOLD),
            )
            .title(Span::styled(
                " 🎯 Command Palette ",
                Style::default()
                    .fg(TuiPalette::AMBER)
                    .add_modifier(Modifier::BOLD),
            ));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        if inner.height < 3 {
            return;
        }

        // Render query input with clear focus indicator
        let query_area = Rect::new(inner.x, inner.y, inner.width, 1);
        let query_text = if self.query.is_empty() {
            Paragraph::new("Type to search commands...").style(TuiPalette::muted_style())
        } else {
            Paragraph::new(Line::from(vec![
                Span::styled(
                    "❯ ",
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(&self.query),
            ]))
        };
        frame.render_widget(query_text, query_area);

        // Show cursor in palette input (display columns, not char count)
        let query_cols = unicode_width::UnicodeWidthStr::width(self.query.as_str()) as u16;
        let cursor_x = inner.x.saturating_add(2).saturating_add(query_cols);
        frame.set_cursor_position((
            cursor_x.min(inner.x + inner.width.saturating_sub(1)),
            inner.y,
        ));

        // Reserve bottom row for help footer when `inner.height > 5`
        let has_footer = inner.height > 5;
        let list_height = inner.height.saturating_sub(if has_footer { 3 } else { 2 });
        let list_area = Rect::new(inner.x, inner.y + 2, inner.width, list_height);

        let selected = selected_override
            .unwrap_or(self.selected)
            .min(self.filtered.len().saturating_sub(1));
        let height = list_area.height as usize;
        let offset = if height > 0 && selected >= height {
            selected + 1 - height
        } else {
            0
        };

        let items: Vec<ListItem> = self
            .filtered
            .iter()
            .enumerate()
            .skip(offset)
            .take(height)
            .map(|(i, &cmd_idx)| {
                let cmd = &self.commands[cmd_idx];
                let is_selected = i == selected;

                let style = if is_selected {
                    TuiPalette::selected_style()
                } else {
                    Style::default()
                };

                let shortcut = cmd
                    .shortcut
                    .as_ref()
                    .map(|s| format!(" [{}]", s))
                    .unwrap_or_default();

                let line = Line::from(vec![
                    Span::raw(format!("{} ", cmd.category.render_icon())),
                    Span::styled(&cmd.name, style.add_modifier(Modifier::BOLD)),
                    Span::styled(shortcut, TuiPalette::muted_style()),
                    Span::raw(" — "),
                    Span::styled(&cmd.description, TuiPalette::muted_style()),
                ]);

                ListItem::new(line)
            })
            .collect();

        let list = List::new(items);
        frame.render_widget(list, list_area);

        // Render help footer if there's room
        if has_footer {
            let footer_y = inner.y + inner.height.saturating_sub(1);
            let footer_area = Rect::new(inner.x, footer_y, inner.width, 1);
            let footer = Paragraph::new(
                Line::from(vec![
                    Span::styled("↑/↓: navigate", TuiPalette::muted_style()),
                    Span::raw(" │ "),
                    Span::styled("Enter: select", TuiPalette::muted_style()),
                    Span::raw(" │ "),
                    Span::styled("Esc: close", TuiPalette::muted_style()),
                ])
                .alignment(Alignment::Center),
            );
            frame.render_widget(footer, footer_area);
        }
    }
}

impl Default for CommandPalette {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/tui/palette/palette_test.rs"]
mod tests;
