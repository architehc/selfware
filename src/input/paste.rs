//! Shared paste normalization and lossless `[Pasted text #k +N lines]` chip store.
//!
//! Used across `SelfwareEditor` (`reedline`), TUI (`App`, `MultiChatTuiState`, `TaskEditor`),
//! the interactive busy queue (`ListenerInputState`), `boot/chat.rs`, and `multiagent/interactive.rs`.

use std::sync::{Arc, Mutex};

use crossterm::event::Event;
use reedline::{EditCommand, EditMode, PromptEditMode, ReedlineEvent, ReedlineRawEvent};

/// Pastes with at least this many lines (after trailing-newline stripping) collapse into a chip.
pub const CHIP_LINE_THRESHOLD: usize = 4;

/// Pastes exceeding this many Unicode scalar values collapse into a chip.
pub const CHIP_CHAR_THRESHOLD: usize = 300;

const CHIP_PREFIX: &str = "[Pasted text #";

/// Normalize a pasted payload for multiline-capable chat/editor buffers:
/// - converts `\r\n` and standalone `\r` to `\n`
/// - preserves `\n` and `\t`
/// - strips `\0` and all other control characters (`c.is_control() && c != '\n' && c != '\t'`)
/// - strips trailing `\n` characters so copying a terminal line or snippet never leaves an
///   unwanted trailing blank newline or triggers auto-submit
pub fn normalize_paste_payload(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push('\t'),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Alias for [`normalize_paste_payload`] used by multiline-capable interactive surfaces.
pub fn normalize_multiline_paste(raw: &str) -> String {
    normalize_paste_payload(raw)
}

/// Normalize a pasted payload for single-line filters (`AppState::Palette`, numeric fields):
/// - collapses `\r\n` -> `' '` (single space, not `"  "`)
/// - maps `\r`, `\n`, and `\t` -> `' '`
/// - strips `\0` and other control characters
pub fn normalize_singleline_paste(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Result of ingesting a pasted payload into [`PasteStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteInsertion {
    /// Empty after normalization and trailing-newline stripping (no-op).
    Empty,
    /// Short paste (`1..=3` lines and `<= 300` chars) inserted directly inline.
    Inline(String),
    /// Large/multiline paste collapsed into a compact chip token `[Pasted text #k +N lines]`.
    Chip {
        id: u64,
        token: String,
        extra_lines: usize,
    },
}

impl PasteInsertion {
    /// Returns the text that should be inserted into the editor/input buffer, if any.
    pub fn as_insert_text(&self) -> Option<&str> {
        match self {
            Self::Empty => None,
            Self::Inline(s) => Some(s.as_str()),
            Self::Chip { token, .. } => Some(token.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PasteEntry {
    id: u64,
    token: String,
    payload: String,
}

/// Lossless per-prompt store backing `[Pasted text #k +N lines]` chips.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasteStore {
    next_id: u64,
    entries: Vec<PasteEntry>,
}

impl PasteStore {
    /// Create a new empty paste store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalize `raw` and either return it inline (`1..=3` lines and `<= 300` chars)
    /// or register a lossless `[Pasted text #k +N lines]` chip.
    pub fn ingest_paste(&mut self, raw: &str) -> PasteInsertion {
        let normalized = normalize_paste_payload(raw);
        if normalized.is_empty() {
            return PasteInsertion::Empty;
        }
        let extra_lines = normalized.bytes().filter(|&b| b == b'\n').count();
        let line_count = extra_lines + 1;
        let exceeds_chars =
            normalized.chars().take(CHIP_CHAR_THRESHOLD + 1).count() > CHIP_CHAR_THRESHOLD;
        if line_count < CHIP_LINE_THRESHOLD && !exceeds_chars {
            return PasteInsertion::Inline(normalized);
        }

        self.next_id += 1;
        let id = self.next_id;
        let token = format!("{CHIP_PREFIX}{id} +{extra_lines} lines]");
        self.entries.push(PasteEntry {
            id,
            token: token.clone(),
            payload: normalized,
        });
        PasteInsertion::Chip {
            id,
            token,
            extra_lines,
        }
    }

    /// Expand all registered chips in `input` back to their exact normalized payloads
    /// in a single left-to-right pass (immune to literal `[Pasted text #...]` text inside
    /// pasted payloads or surrounding user prose).
    pub fn expand_chips(&self, input: &str) -> String {
        if self.entries.is_empty() || !input.contains(CHIP_PREFIX) {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        let mut idx = 0;
        while let Some(rel) = input[idx..].find(CHIP_PREFIX) {
            let start = idx + rel;
            out.push_str(&input[idx..start]);
            if let Some(close_rel) = input[start..].find(']') {
                let end = start + close_rel + 1;
                let candidate = &input[start..end];
                if let Some(entry) = self.entries.iter().find(|e| e.token == candidate) {
                    out.push_str(&entry.payload);
                    idx = end;
                    continue;
                }
            }
            out.push('[');
            idx = start + 1;
        }
        out.push_str(&input[idx..]);
        out
    }

    /// Expand all registered chips in `input` and clear the store for the next prompt.
    pub fn expand_and_clear(&mut self, input: &str) -> String {
        let expanded = self.expand_chips(input);
        self.clear();
        expanded
    }

    /// Clear all stored paste entries and reset the `#k` counter.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.next_id = 0;
    }

    /// Whether the store has zero registered chips.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of registered chips for the current prompt.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Find all non-overlapping `(start, end)` byte spans of registered chips in `buf`.
    pub fn find_chip_spans(&self, buf: &str) -> Vec<(usize, usize)> {
        if self.entries.is_empty() || !buf.contains(CHIP_PREFIX) {
            return Vec::new();
        }
        let mut spans = Vec::new();
        let mut idx = 0;
        while let Some(rel) = buf[idx..].find(CHIP_PREFIX) {
            let start = idx + rel;
            if let Some(close_rel) = buf[start..].find(']') {
                let end = start + close_rel + 1;
                let candidate = &buf[start..end];
                if self.entries.iter().any(|e| e.token == candidate) {
                    spans.push((start, end));
                    idx = end;
                    continue;
                }
            }
            idx = start + 1;
        }
        spans
    }
}

/// If `cursor_bytes` is immediately after or inside a registered chip in `buf`,
/// return the chip's `(start, end)` byte span so `Backspace` deletes it atomically.
pub fn find_chip_at_backspace(
    buf: &str,
    cursor_bytes: usize,
    store: &PasteStore,
) -> Option<(usize, usize)> {
    store
        .find_chip_spans(buf)
        .into_iter()
        .find(|&(start, end)| cursor_bytes > start && cursor_bytes <= end)
}

/// If `cursor_bytes` is immediately before or inside a registered chip in `buf`,
/// return the chip's `(start, end)` byte span so `Delete` deletes it atomically.
pub fn find_chip_at_delete(
    buf: &str,
    cursor_bytes: usize,
    store: &PasteStore,
) -> Option<(usize, usize)> {
    store
        .find_chip_spans(buf)
        .into_iter()
        .find(|&(start, end)| cursor_bytes >= start && cursor_bytes < end)
}

/// `reedline::EditMode` wrapper that intercepts `Event::Paste` before `Emacs`/`Vi`
/// turns it into a raw `InsertString`, strips trailing newlines, collapses large
/// pastes into `[Pasted text #k +N lines]` chips in [`PasteStore`], and supports
/// atomic `Backspace` / `Delete` of chips using the highlighter's buffer snapshot.
pub(crate) struct PasteAwareEditMode {
    inner: Box<dyn EditMode>,
    paste_store: Arc<Mutex<PasteStore>>,
    buffer_snapshot: Arc<Mutex<Option<(String, usize)>>>,
}

impl PasteAwareEditMode {
    pub(crate) fn new(
        inner: Box<dyn EditMode>,
        paste_store: Arc<Mutex<PasteStore>>,
        buffer_snapshot: Arc<Mutex<Option<(String, usize)>>>,
    ) -> Self {
        Self {
            inner,
            paste_store,
            buffer_snapshot,
        }
    }

    fn delete_chip_command(
        buf: &mut String,
        cur: &mut usize,
        start: usize,
        end: usize,
    ) -> ReedlineEvent {
        let n_chars = buf[start..end].chars().count();
        buf.drain(start..end);
        *cur = start;
        ReedlineEvent::Edit(vec![
            EditCommand::MoveToPosition {
                position: start,
                select: false,
            },
            EditCommand::ReplaceChars(n_chars, String::new()),
        ])
    }
}

impl EditMode for PasteAwareEditMode {
    fn parse_event(&mut self, event: ReedlineRawEvent) -> ReedlineEvent {
        let raw: Event = event.into();
        if let Event::Paste(body) = raw {
            let insertion = {
                let mut store = self.paste_store.lock().unwrap_or_else(|e| e.into_inner());
                store.ingest_paste(&body)
            };
            return match insertion.as_insert_text() {
                None => ReedlineEvent::None,
                Some(text) => {
                    let text_owned = text.to_string();
                    if let Ok(mut snap) = self.buffer_snapshot.lock() {
                        if let Some((ref mut buf, ref mut cur)) = *snap {
                            if *cur <= buf.len() && buf.is_char_boundary(*cur) {
                                buf.insert_str(*cur, &text_owned);
                                *cur += text_owned.len();
                            } else {
                                *snap = None;
                            }
                        }
                    }
                    ReedlineEvent::Edit(vec![EditCommand::InsertString(text_owned)])
                }
            };
        }

        let Ok(raw_ev) = ReedlineRawEvent::try_from(raw) else {
            return ReedlineEvent::None;
        };
        let ev = self.inner.parse_event(raw_ev);

        if let ReedlineEvent::Edit(ref cmds) = ev {
            if cmds.as_slice() == [EditCommand::Backspace] {
                if let (Ok(mut snap), Ok(store)) =
                    (self.buffer_snapshot.lock(), self.paste_store.lock())
                {
                    if let Some((ref mut buf, ref mut cur)) = *snap {
                        if let Some((start, end)) = find_chip_at_backspace(buf, *cur, &store) {
                            return Self::delete_chip_command(buf, cur, start, end);
                        }
                        if *cur > 0 && *cur <= buf.len() && buf.is_char_boundary(*cur) {
                            if let Some((prev_idx, _)) = buf[..*cur].char_indices().next_back() {
                                buf.drain(prev_idx..*cur);
                                *cur = prev_idx;
                            }
                        } else {
                            *snap = None;
                        }
                    }
                }
                return ev;
            }
            if cmds.as_slice() == [EditCommand::Delete] {
                if let (Ok(mut snap), Ok(store)) =
                    (self.buffer_snapshot.lock(), self.paste_store.lock())
                {
                    if let Some((ref mut buf, ref mut cur)) = *snap {
                        if let Some((start, end)) = find_chip_at_delete(buf, *cur, &store) {
                            return Self::delete_chip_command(buf, cur, start, end);
                        }
                        if *cur < buf.len() && buf.is_char_boundary(*cur) {
                            if let Some(ch) = buf[*cur..].chars().next() {
                                buf.drain(*cur..(*cur + ch.len_utf8()));
                            }
                        } else {
                            *snap = None;
                        }
                    }
                }
                return ev;
            }
            if let [EditCommand::InsertChar(ch)] = cmds.as_slice() {
                if let Ok(mut snap) = self.buffer_snapshot.lock() {
                    if let Some((ref mut buf, ref mut cur)) = *snap {
                        if *cur <= buf.len() && buf.is_char_boundary(*cur) {
                            buf.insert(*cur, *ch);
                            *cur += ch.len_utf8();
                        } else {
                            *snap = None;
                        }
                    }
                }
                return ev;
            }
        }

        // Restrict `/` auto-opening `completion_menu` to command start (empty or
        // whitespace-only buffer) so typing mid-line Unix paths like `cat /home/...`
        // or subsequent slashes in `/home/ivo` does not pop the slash-command menu.
        if let ReedlineEvent::Multiple(ref events) = ev {
            let is_slash_menu = events.len() == 2
                && matches!(
                    &events[0],
                    ReedlineEvent::Edit(cmds)
                        if cmds.as_slice() == [EditCommand::InsertChar('/')]
                )
                && matches!(
                    &events[1],
                    ReedlineEvent::Menu(name) if name == "completion_menu"
                );
            if is_slash_menu {
                let mut open_menu = false;
                if let Ok(mut snap) = self.buffer_snapshot.lock() {
                    if let Some((ref mut buf, ref mut cur)) = *snap {
                        if *cur <= buf.len() && buf.is_char_boundary(*cur) {
                            open_menu = buf.trim().is_empty();
                            buf.insert(*cur, '/');
                            *cur += 1;
                        } else {
                            *snap = None;
                        }
                    }
                }
                return if open_menu {
                    ev
                } else {
                    ReedlineEvent::Edit(vec![EditCommand::InsertChar('/')])
                };
            }
        }

        if let Ok(mut snap) = self.buffer_snapshot.lock() {
            *snap = None;
        }
        ev
    }

    fn edit_mode(&self) -> PromptEditMode {
        self.inner.edit_mode()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/input/paste_test.rs"]
mod tests;
