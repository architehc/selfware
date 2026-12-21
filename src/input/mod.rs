//! Modern Input System for Selfware
//!
//! Rich terminal input with autocomplete, history, and vim keybindings.
//! Built on reedline for a professional IDE-like experience.

pub mod command_registry;
mod completer;
mod highlighter;
pub mod paste;
mod prompt;
mod submit_menu;

pub use command_registry::{
    command_description, command_names, CommandCategory, CommandEntry, COMMANDS,
};
pub use completer::SelfwareCompleter;
pub use highlighter::SelfwareHighlighter;
pub use paste::{
    find_chip_at_backspace, find_chip_at_delete, normalize_multiline_paste,
    normalize_paste_payload, normalize_singleline_paste, PasteInsertion, PasteStore,
    CHIP_CHAR_THRESHOLD, CHIP_LINE_THRESHOLD,
};
pub use prompt::SelfwarePrompt;
pub use submit_menu::SubmitOnExactAcceptMenu;

use anyhow::Result;
use paste::PasteAwareEditMode;
use reedline::{
    default_emacs_keybindings, default_vi_insert_keybindings, default_vi_normal_keybindings,
    ColumnarMenu, DefaultHinter, DefaultValidator, EditCommand, Emacs, FileBackedHistory, History,
    HistoryItem, HistoryItemId, HistorySessionId, KeyCode, KeyModifiers, Keybindings, MenuBuilder,
    Reedline, ReedlineEvent, ReedlineMenu, SearchQuery, Signal, Vi,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Input mode for the editor
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum InputMode {
    #[default]
    Emacs,
    Vi,
}

/// Configuration for the input system
#[derive(Debug, Clone)]
pub struct InputConfig {
    /// Keybinding mode (emacs or vi)
    pub mode: InputMode,
    /// Path to history file
    pub history_path: Option<PathBuf>,
    /// Maximum history entries
    pub max_history: usize,
    /// Enable syntax highlighting
    pub syntax_highlight: bool,
    /// Show inline hints
    pub show_hints: bool,
    /// Available tool names for completion
    pub tool_names: Vec<String>,
    /// Available commands for completion
    pub commands: Vec<String>,
    /// Optional custom left prompt prefix (e.g., `"boot"` or `"🤖 "`)
    pub prompt_left: Option<String>,
    /// Optional custom prompt indicator (e.g., `"> "` or `"❯ "`)
    pub prompt_indicator: Option<String>,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            mode: InputMode::Emacs,
            history_path: dirs_history_path(),
            max_history: 10000,
            syntax_highlight: true,
            show_hints: true,
            tool_names: vec![],
            commands: command_registry::command_names(),
            prompt_left: None,
            prompt_indicator: None,
        }
    }
}

/// Get the default history path
fn dirs_history_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|p| p.join("selfware").join("history.txt"))
}

/// History wrapper that expands `[Pasted text #k +N lines]` chips before saving
/// so `Up`-arrow recall and history files always contain the lossless pasted prompt.
struct ExpandingHistory<H: History> {
    inner: H,
    paste_store: Arc<Mutex<PasteStore>>,
}

impl<H: History> ExpandingHistory<H> {
    fn new(inner: H, paste_store: Arc<Mutex<PasteStore>>) -> Self {
        Self { inner, paste_store }
    }
}

impl<H: History> History for ExpandingHistory<H> {
    fn save(&mut self, mut h: HistoryItem) -> reedline::Result<HistoryItem> {
        if let Ok(store) = self.paste_store.lock() {
            h.command_line = store.expand_chips(&h.command_line);
        }
        self.inner.save(h)
    }

    fn load(&self, id: HistoryItemId) -> reedline::Result<HistoryItem> {
        self.inner.load(id)
    }

    fn count(&self, query: SearchQuery) -> reedline::Result<i64> {
        self.inner.count(query)
    }

    fn search(&self, query: SearchQuery) -> reedline::Result<Vec<HistoryItem>> {
        self.inner.search(query)
    }

    fn update(
        &mut self,
        id: HistoryItemId,
        updater: &dyn Fn(HistoryItem) -> HistoryItem,
    ) -> reedline::Result<()> {
        self.inner.update(id, updater)
    }

    fn clear(&mut self) -> reedline::Result<()> {
        self.inner.clear()
    }

    fn delete(&mut self, h: HistoryItemId) -> reedline::Result<()> {
        self.inner.delete(h)
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.inner.sync()
    }

    fn session(&self) -> Option<HistorySessionId> {
        self.inner.session()
    }
}

struct EditorTempFileGuard(PathBuf);

impl Drop for EditorTempFileGuard {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::symlink_metadata(&self.0) {
            if !meta.file_type().is_symlink() && meta.file_type().is_file() {
                let _ = std::fs::remove_file(&self.0);
            }
        }
    }
}

fn prepare_verified_history_file(path: &std::path::Path) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;
    std::fs::create_dir_all(parent)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(parent)?;

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    format!(
                        "refusing symlink or non-regular history path: {}",
                        path.display()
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
                            "refusing multi-link history path {} (nlink={})",
                            path.display(),
                            meta.nlink()
                        ),
                    ));
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            }
            let file = opts.open(path)?;
            drop(file);
        }
        Err(err) => return Err(err),
    }

    let post_meta = std::fs::symlink_metadata(path)?;
    if post_meta.file_type().is_symlink() || !post_meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("history path {} is not a regular file", path.display()),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if post_meta.nlink() != 1 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "history path {} must have nlink == 1 (got {})",
                    path.display(),
                    post_meta.nlink()
                ),
            ));
        }
    }
    Ok(())
}

fn prepare_secure_editor_temp_file(edit_dir: &std::path::Path) -> std::io::Result<PathBuf> {
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(edit_dir)?;
    std::fs::create_dir_all(edit_dir)?;
    crate::session::checkpoint::validate_no_symlink_dir_and_ancestors(edit_dir)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let dir_file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(edit_dir)?;
        if !dir_file.metadata()?.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("editor directory {} is not a directory", edit_dir.display()),
            ));
        }
        dir_file.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    }

    let temp_file = edit_dir.join(format!(
        "selfware_edit_{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = opts.open(&temp_file)?;
    drop(file);

    let meta = std::fs::symlink_metadata(&temp_file)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        let _ = std::fs::remove_file(&temp_file);
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "editor temp path {} is not a regular file",
                temp_file.display()
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            let _ = std::fs::remove_file(&temp_file);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "editor temp path {} must have nlink == 1 (got {})",
                    temp_file.display(),
                    meta.nlink()
                ),
            ));
        }
    }

    Ok(temp_file)
}

/// Modern line editor with IDE-like features
pub struct SelfwareEditor {
    editor: Reedline,
    prompt: SelfwarePrompt,
    config: InputConfig,
    /// Set by the completion menu when an Enter-accept left the line
    /// unchanged (see `submit_menu`): the line is then submitted.
    exact_accept: Arc<AtomicBool>,
    /// Per-prompt lossless chip store shared with `PasteAwareEditMode`,
    /// `SelfwareHighlighter`, and `ExpandingHistory`.
    paste_store: Arc<Mutex<PasteStore>>,
    /// Latest `(buffer, cursor_bytes)` snapshot from `SelfwareHighlighter`
    /// for atomic Backspace/Delete of paste chips.
    buffer_snapshot: Arc<Mutex<Option<(String, usize)>>>,
    /// Cleans up the exclusively reserved `O_EXCL | O_NOFOLLOW` external-editor
    /// buffer temp file when the editor is dropped or rebuilt.
    _editor_temp_guard: Option<EditorTempFileGuard>,
}

impl SelfwareEditor {
    /// Create a new editor with a custom prompt prefix and indicator.
    pub fn with_custom_prompt(
        mut config: InputConfig,
        left: impl Into<String>,
        indicator: impl Into<String>,
    ) -> Result<Self> {
        config.prompt_left = Some(left.into());
        config.prompt_indicator = Some(indicator.into());
        Self::new(config)
    }

    /// Create a new editor with configuration
    pub fn new(config: InputConfig) -> Result<Self> {
        let paste_store = Arc::new(Mutex::new(PasteStore::new()));
        let buffer_snapshot = Arc::new(Mutex::new(None));

        // Set up history
        let base_history = if let Some(path) = &config.history_path {
            match prepare_verified_history_file(path) {
                Ok(()) => FileBackedHistory::with_file(config.max_history, path.clone())?,
                Err(err) => {
                    tracing::warn!(
                        "Refusing unsafe history path '{}': {}; keeping session history in memory",
                        path.display(),
                        err
                    );
                    FileBackedHistory::new(config.max_history)?
                }
            }
        } else {
            FileBackedHistory::new(config.max_history)?
        };
        let history = Box::new(ExpandingHistory::new(
            base_history,
            Arc::clone(&paste_store),
        ));

        // Set up completer
        let completer = Box::new(SelfwareCompleter::new(
            config.tool_names.clone(),
            config.commands.clone(),
        ));

        // Set up highlighter (tracks buffer/cursor snapshot & styles paste chips)
        let highlighter = Box::new(
            SelfwareHighlighter::new()
                .with_paste_tracking(Arc::clone(&paste_store), Arc::clone(&buffer_snapshot)),
        );

        // Set up hinter
        let hinter = Box::new(DefaultHinter::default());

        // Set up completion menu - IDE style that cycles with Tab. Wrapped so
        // Enter on an already-complete line submits it (see submit_menu).
        let exact_accept = Arc::new(AtomicBool::new(false));
        let completion_menu = Box::new(SubmitOnExactAcceptMenu::new(
            ColumnarMenu::default()
                .with_name("completion_menu")
                .with_columns(1) // Single column for clearer selection
                .with_column_padding(2)
                .with_marker(" > "), // Show selection marker
            exact_accept.clone(),
        ));

        // Set up keybindings
        let keybindings = Self::build_keybindings(config.mode);

        // Build the editor with paste-aware edit mode wrapper
        let base_edit_mode: Box<dyn reedline::EditMode> = match config.mode {
            InputMode::Emacs => Box::new(Emacs::new(keybindings)),
            InputMode::Vi => Box::new(Vi::new(keybindings, default_vi_normal_keybindings())),
        };
        let edit_mode: Box<dyn reedline::EditMode> = Box::new(PasteAwareEditMode::new(
            base_edit_mode,
            Arc::clone(&paste_store),
            Arc::clone(&buffer_snapshot),
        ));

        // Set up validator
        let validator = Box::new(DefaultValidator);

        // Configure external editor for Ctrl+X
        let editor_raw = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "vi".to_string());
        let (editor_bin, editor_args) = parse_editor_argv(&editor_raw);
        let mut buffer_editor = std::process::Command::new(&editor_bin);
        crate::safety::process_env::sanitize_std_command_env(&mut buffer_editor);
        buffer_editor.args(&editor_args);
        let edit_dir = dirs::data_local_dir()
            .or_else(dirs::home_dir)
            .map(|d| d.join("selfware"))
            .unwrap_or_else(std::env::temp_dir);

        let mut editor = Reedline::create()
            .use_bracketed_paste(true)
            .with_history(history)
            .with_completer(completer)
            .with_quick_completions(true)
            .with_partial_completions(true)
            .with_hinter(hinter)
            .with_highlighter(highlighter)
            .with_validator(validator)
            .with_menu(ReedlineMenu::EngineCompleter(completion_menu))
            .with_edit_mode(edit_mode);

        let editor_temp_guard = match prepare_secure_editor_temp_file(&edit_dir) {
            Ok(temp_file) => {
                editor = editor.with_buffer_editor(buffer_editor, temp_file.clone());
                Some(EditorTempFileGuard(temp_file))
            }
            Err(err) => {
                tracing::warn!(
                    "Refusing unsafe external editor directory '{}': {}; external buffer editor disabled",
                    edit_dir.display(),
                    err
                );
                None
            }
        };

        // Add Ctrl+R for history search
        editor = editor.with_history_exclusion_prefix(Some(" ".into()));

        let ascii = crate::ui::style::is_ascii_mode();
        let prompt = if config.prompt_left.is_some() || config.prompt_indicator.is_some() {
            SelfwarePrompt::with_custom_prefix(
                config.prompt_left.clone().unwrap_or_default(),
                config
                    .prompt_indicator
                    .clone()
                    .unwrap_or_else(|| if ascii { "> " } else { "❯ " }.to_string()),
            )
            .with_ascii_mode(ascii)
        } else {
            SelfwarePrompt::new().with_ascii_mode(ascii)
        };

        Ok(Self {
            editor,
            prompt,
            config,
            exact_accept,
            paste_store,
            buffer_snapshot,
            _editor_temp_guard: editor_temp_guard,
        })
    }

    /// Build keybindings for the given mode
    pub(crate) fn build_keybindings(mode: InputMode) -> Keybindings {
        let mut keybindings = match mode {
            InputMode::Emacs => default_emacs_keybindings(),
            InputMode::Vi => default_vi_insert_keybindings(),
        };

        // Tab for completion
        // - First Tab: complete if single match, otherwise open menu
        // - Subsequent Tabs: cycle through menu items
        keybindings.add_binding(
            KeyModifiers::NONE,
            KeyCode::Tab,
            ReedlineEvent::UntilFound(vec![
                ReedlineEvent::HistoryHintComplete, // Complete history hint first
                ReedlineEvent::Edit(vec![EditCommand::Complete]), // Try inline completion
                ReedlineEvent::Menu("completion_menu".to_string()), // Open menu for visibility
                ReedlineEvent::MenuNext,            // Then cycle entries
            ]),
        );

        // Typing "/" opens slash command menu (Qwen-style)
        keybindings.add_binding(
            KeyModifiers::NONE,
            KeyCode::Char('/'),
            ReedlineEvent::Multiple(vec![
                ReedlineEvent::Edit(vec![EditCommand::InsertChar('/')]),
                ReedlineEvent::Menu("completion_menu".to_string()),
            ]),
        );

        // Enter: with the completion menu open, reedline's Enter only accepts
        // the selection — `/quit` + Enter left `/quit ` in the buffer and the
        // session running. The host command that follows lets `read_line`
        // submit the line when that accept changed nothing (the user had
        // already typed the whole command). With no menu open, Enter submits
        // and the host command is never reached.
        keybindings.add_binding(KeyModifiers::NONE, KeyCode::Enter, enter_event());

        // Shift+Tab to cycle execution mode: normal → auto-edit → yolo → daemon → normal
        keybindings.add_binding(
            KeyModifiers::SHIFT,
            KeyCode::BackTab,
            ReedlineEvent::ExecuteHostCommand("__cycle_mode__".to_string()),
        );

        // Escape to close menu without selecting
        keybindings.add_binding(KeyModifiers::NONE, KeyCode::Esc, ReedlineEvent::Esc);

        // Right arrow accepts the current hint/suggestion
        keybindings.add_binding(
            KeyModifiers::NONE,
            KeyCode::Right,
            ReedlineEvent::UntilFound(vec![
                ReedlineEvent::HistoryHintComplete,
                ReedlineEvent::Edit(vec![EditCommand::MoveRight { select: false }]),
            ]),
        );

        // Ctrl+J to insert newline (multi-line input)
        keybindings.add_binding(
            KeyModifiers::CONTROL,
            KeyCode::Char('j'),
            ReedlineEvent::Edit(vec![EditCommand::InsertNewline]),
        );

        // Ctrl+Y to toggle YOLO mode (via host command)
        keybindings.add_binding(
            KeyModifiers::CONTROL,
            KeyCode::Char('y'),
            ReedlineEvent::ExecuteHostCommand("__toggle_yolo__".to_string()),
        );

        // Ctrl+X to open external editor
        keybindings.add_binding(
            KeyModifiers::CONTROL,
            KeyCode::Char('x'),
            ReedlineEvent::OpenEditor,
        );

        // Ctrl+Space for command palette (we'll handle this in the app)
        keybindings.add_binding(
            KeyModifiers::CONTROL,
            KeyCode::Char(' '),
            ReedlineEvent::Edit(vec![EditCommand::InsertString("".into())]),
        );

        keybindings
    }

    /// Read a line from the user
    pub fn read_line(&mut self) -> Result<ReadlineResult> {
        loop {
            let signal = self.editor.read_line(&self.prompt);
            if matches!(&signal, Ok(Signal::Success(line)) if line == submit_menu::MENU_ACCEPT_HOST_COMMAND)
            {
                if !self.exact_accept.swap(false, Ordering::SeqCst) {
                    // The accept completed something (or Enter only inserted
                    // a continuation newline): keep editing.
                    continue;
                }
                return Ok(self.submit_accepted_line());
            }
            let result = classify_signal(signal)?;
            match result {
                ReadlineResult::Line(line) => {
                    let expanded = {
                        let mut store = self.paste_store.lock().unwrap_or_else(|e| e.into_inner());
                        store.expand_and_clear(&line)
                    };
                    if let Ok(mut snap) = self.buffer_snapshot.lock() {
                        *snap = None;
                    }
                    return Ok(ReadlineResult::Line(expanded));
                }
                ReadlineResult::HostCommand(cmd) => {
                    // Keep `paste_store` alive across `HostCommand` (e.g. Ctrl+Y / Shift+Tab)
                    // because reedline suspends and preserves the buffer across host commands.
                    return Ok(ReadlineResult::HostCommand(cmd));
                }
                ReadlineResult::Interrupt | ReadlineResult::Eof => {
                    if let Ok(mut store) = self.paste_store.lock() {
                        store.clear();
                    }
                    if let Ok(mut snap) = self.buffer_snapshot.lock() {
                        *snap = None;
                    }
                    return Ok(result);
                }
            }
        }
    }

    /// Submit the current buffer after an Enter whose menu accept left it
    /// unchanged — what Enter does without a menu: the line is returned,
    /// recorded in history, and the editor starts empty next time.
    fn submit_accepted_line(&mut self) -> ReadlineResult {
        use std::io::Write;
        // Strip only completion-menu trailing spaces (`append_whitespace: true`)
        // so intentional trailing newlines/tabs stay intact.
        let raw_line = self
            .editor
            .current_buffer_contents()
            .trim_end_matches(' ')
            .to_string();
        let line = {
            let mut store = self.paste_store.lock().unwrap_or_else(|e| e.into_inner());
            store.expand_and_clear(&raw_line)
        };
        if let Ok(mut snap) = self.buffer_snapshot.lock() {
            *snap = None;
        }
        self.editor.run_edit_commands(&[EditCommand::Clear]);
        if !line.trim().is_empty() {
            let _ = self
                .editor
                .history_mut()
                .save(reedline::HistoryItem::from_command_line(line.clone()));
        }
        // The editor exited mid-line (host command): clear the closed menu
        // below the cursor and move to a fresh line, as a submit would.
        let mut out = std::io::stdout();
        let _ = write!(out, "\x1b[J\r\n");
        let _ = out.flush();
        ReadlineResult::Line(line)
    }

    /// Update the prompt with full context including token usage
    pub fn set_prompt_full_context(&mut self, model: &str, step: usize, context_pct: f64) {
        self.prompt = SelfwarePrompt::with_full_context(model, step, context_pct)
            .with_ascii_mode(crate::ui::style::is_ascii_mode());
    }

    /// Toggle between Emacs and Vi mode, returns the new mode
    pub fn toggle_vim_mode(&mut self) -> Result<InputMode> {
        let new_mode = match self.config.mode {
            InputMode::Emacs => InputMode::Vi,
            InputMode::Vi => InputMode::Emacs,
        };
        self.config.mode = new_mode;

        // Rebuild the editor with new mode
        let new_editor = SelfwareEditor::new(self.config.clone())?;
        self.editor = new_editor.editor;
        self.exact_accept = new_editor.exact_accept;
        self.paste_store = new_editor.paste_store;
        self.buffer_snapshot = new_editor.buffer_snapshot;
        self._editor_temp_guard = new_editor._editor_temp_guard;
        Ok(new_mode)
    }
}

/// Parse `VISUAL`/`EDITOR` with POSIX shell quoting (`shlex::split`), falling
/// back to `"vi"` when empty or malformed.
pub(crate) fn parse_editor_argv(raw: &str) -> (String, Vec<String>) {
    let parts = shlex::split(raw).unwrap_or_default();
    let mut iter = parts.into_iter();
    match iter.next() {
        Some(bin) if !bin.is_empty() => (bin, iter.collect()),
        _ => ("vi".to_string(), Vec::new()),
    }
}

/// The Enter binding: reedline's Enter (submit, or accept the open menu's
/// selection), then the host command that lets `read_line` submit a line the
/// accept left unchanged. When Enter submits, `Multiple` stops there.
fn enter_event() -> ReedlineEvent {
    ReedlineEvent::Multiple(vec![
        ReedlineEvent::Enter,
        ReedlineEvent::ExecuteHostCommand(submit_menu::MENU_ACCEPT_HOST_COMMAND.to_string()),
    ])
}

/// Map a reedline signal to a [`ReadlineResult`].
fn classify_signal(signal: std::io::Result<Signal>) -> Result<ReadlineResult> {
    match signal {
        Ok(Signal::Success(line)) => {
            // Detect sentinel values from ExecuteHostCommand keybindings
            if line.starts_with("__") && line.ends_with("__") {
                Ok(ReadlineResult::HostCommand(line))
            } else {
                Ok(ReadlineResult::Line(line))
            }
        }
        Ok(Signal::CtrlC) => Ok(ReadlineResult::Interrupt),
        Ok(Signal::CtrlD) => Ok(ReadlineResult::Eof),
        Err(e) => Err(e.into()),
    }
}

/// Result of reading a line
#[derive(Debug)]
pub enum ReadlineResult {
    /// A line was entered
    Line(String),
    /// Ctrl+C was pressed
    Interrupt,
    /// Ctrl+D was pressed (EOF)
    Eof,
    /// Host command triggered by keybinding (e.g., "__toggle_yolo__")
    HostCommand(String),
}

#[cfg(test)]
#[path = "../../tests/unit/input/mod_test.rs"]
mod tests;

#[cfg(all(test, unix))]
mod symlink_safety_tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn history_setup_rejects_symlink_ancestors_and_planted_history_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        let outside_file = tmp.path().join("outside_history.txt");
        std::fs::write(&outside_file, b"OUTSIDE_HISTORY_SENTINEL\n").unwrap();

        let sym_anc = tmp.path().join("sym_anc");
        symlink(&outside_dir, &sym_anc).unwrap();

        // 1. Symlinked history ancestor -> refused before create_dir_all.
        let sym_history = sym_anc.join("sub").join("history.txt");
        assert!(prepare_verified_history_file(&sym_history).is_err());
        assert!(!outside_dir.join("sub").exists());

        // Editor falls back to in-memory history without creating outside dirs.
        let mut editor_anc = SelfwareEditor::new(InputConfig {
            history_path: Some(sym_history),
            ..Default::default()
        })
        .unwrap();
        editor_anc
            .editor
            .history_mut()
            .save(HistoryItem::from_command_line("secret command"))
            .unwrap();
        let _ = editor_anc.editor.history_mut().sync();
        assert!(!outside_dir.join("sub").exists());

        // 2. Planted history file symlink -> refused; Reedline never writes to outside_file.
        let real_dir = tmp.path().join("real_dir");
        std::fs::create_dir(&real_dir).unwrap();
        let planted_history = real_dir.join("history.txt");
        symlink(&outside_file, &planted_history).unwrap();
        assert!(prepare_verified_history_file(&planted_history).is_err());

        let mut editor_sym = SelfwareEditor::new(InputConfig {
            history_path: Some(planted_history),
            ..Default::default()
        })
        .unwrap();
        editor_sym
            .editor
            .history_mut()
            .save(HistoryItem::from_command_line("do not leak"))
            .unwrap();
        let _ = editor_sym.editor.history_mut().sync();
        assert_eq!(
            std::fs::read(&outside_file).unwrap(),
            b"OUTSIDE_HISTORY_SENTINEL\n"
        );

        // 3. Clean missing history file -> pre-created exclusively with mode 0o600.
        let clean_history = real_dir.join("clean_history.txt");
        prepare_verified_history_file(&clean_history).unwrap();
        let meta = std::fs::symlink_metadata(&clean_history).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn editor_temp_setup_rejects_symlink_ancestors_and_uses_unpredictable_0600_file() {
        let tmp = tempfile::tempdir().unwrap();
        let outside_dir = tmp.path().join("outside_edit_dir");
        std::fs::create_dir(&outside_dir).unwrap();
        std::fs::set_permissions(&outside_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        let sym_edit = tmp.path().join("sym_edit");
        symlink(&outside_dir, &sym_edit).unwrap();

        // Direct symlink edit_dir and symlinked ancestor edit_dir must fail closed
        // without changing outside_dir permissions or creating subdirectories.
        assert!(prepare_secure_editor_temp_file(&sym_edit).is_err());
        assert!(prepare_secure_editor_temp_file(&sym_edit.join("sub")).is_err());
        assert!(!outside_dir.join("sub").exists());
        assert_eq!(
            std::fs::metadata(&outside_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );

        // Clean edit_dir -> 0o700 dir + unpredictable UUID 0o600 regular file.
        let clean_edit_dir = tmp.path().join("clean_edit");
        let temp_a = prepare_secure_editor_temp_file(&clean_edit_dir).unwrap();
        let temp_b = prepare_secure_editor_temp_file(&clean_edit_dir).unwrap();
        assert_ne!(
            temp_a, temp_b,
            "editor temp filenames must be unpredictable"
        );

        let pid_name = format!("selfware_edit_{}.tmp", std::process::id());
        assert_ne!(
            temp_a.file_name().and_then(|n| n.to_str()),
            Some(pid_name.as_str())
        );

        let dir_meta = std::fs::symlink_metadata(&clean_edit_dir).unwrap();
        assert_eq!(dir_meta.permissions().mode() & 0o777, 0o700);

        let file_meta = std::fs::symlink_metadata(&temp_a).unwrap();
        assert!(file_meta.file_type().is_file());
        assert_eq!(file_meta.permissions().mode() & 0o777, 0o600);
    }
}
