//! Selfware UI Components
//!
//! Reusable terminal components for the personal workshop aesthetic.

use std::time::Duration;

use super::style::{Glyphs, SelfwareStyle};
use crate::config::ExecutionMode;

/// Workshop context - your personal space
#[derive(Debug, Clone)]
pub struct WorkshopContext {
    pub owner_name: String,
    pub companion_name: String,
    pub project_name: String,
    pub project_path: String,
    pub garden_age_days: u64,
    pub tasks_completed: usize,
    pub time_saved_hours: f64,
    pub is_local_model: bool,
    pub model_name: String,
    pub execution_mode: ExecutionMode,
}

impl Default for WorkshopContext {
    fn default() -> Self {
        Self {
            owner_name: whoami::username().unwrap_or_else(|_| "friend".to_string()),
            companion_name: "Selfware".to_string(),
            project_name: std::env::current_dir()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .unwrap_or_else(|| "your project".to_string()),
            project_path: std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| ".".to_string()),
            garden_age_days: 0,
            tasks_completed: 0,
            time_saved_hours: 0.0,
            is_local_model: true,
            model_name: "local".to_string(),
            execution_mode: ExecutionMode::Normal,
        }
    }
}

impl WorkshopContext {
    pub fn from_config(endpoint: &str, model: &str) -> Self {
        Self {
            is_local_model: crate::config::is_local_endpoint(endpoint),
            model_name: model.to_string(),
            ..Default::default()
        }
    }

    pub fn with_mode(mut self, mode: ExecutionMode) -> Self {
        self.execution_mode = mode;
        self
    }
}

/// Strip ANSI terminal escape sequences (CSI, OSC, DCS/SOS/PM/APC, charset,
/// and 2-byte ESC sequences) from `s`.
fn strip_ansi_escapes(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\u{1b}') {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek().copied() {
                // CSI: ESC [ parameter/intermediate bytes (0x20..=0x3F) then final byte (0x40..=0x7E)
                Some('[') => {
                    chars.next();
                    while let Some(p) = chars.peek().copied() {
                        if (' '..='?').contains(&p) {
                            chars.next();
                        } else {
                            if ('@'..='~').contains(&p) {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                // OSC / DCS / SOS / PM / APC: terminated by BEL (\x07) or ST (ESC \)
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    chars.next();
                    while let Some(f) = chars.next() {
                        if f == '\u{07}' {
                            break;
                        }
                        if f == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // Charset designation: ESC ( / ) / * / + followed by designator byte
                Some('(' | ')' | '*' | '+') => {
                    chars.next();
                    chars.next();
                }
                // Standard 2-byte Fe/Fs escape sequence
                Some(next) if (' '..='~').contains(&next) => {
                    chars.next();
                }
                _ => {}
            }
            continue;
        }
        out.push(c);
    }
    std::borrow::Cow::Owned(out)
}

/// Display width of `s` as a terminal shows it: ANSI escape sequences take
/// no columns, wide and emoji characters take two.
pub fn visible_width(s: &str) -> usize {
    use unicode_width::UnicodeWidthStr;
    let plain = strip_ansi_escapes(s);
    UnicodeWidthStr::width(plain.as_ref())
}

/// Sanitize a single-line fragment before feeding it into a Ratatui `Span`:
/// - strips raw ANSI CSI/OSC/ESC sequences so escape bytes never render as literal
///   characters or shift border columns inward
/// - strips `U+FE0F` (VS-16) / `U+FE0E` (VS-15) on width-ambiguous symbols so
///   `ratatui` `Span` cell widths match Linux `wcwidth`/VTE/Alacritty/Kitty/tmux
/// - normalizes `\r\n`, `\r`, and `\n` to a single `' '`
/// - expands `\t` to spaces aligned to 4-column display tab stops
/// - strips remaining C0/C1 control characters
pub fn tui_safe_text(s: &str) -> String {
    let stripped = strip_ansi_escapes(s);
    sanitize_tui_segment(stripped.as_ref(), true)
}

/// Sanitize multi-line text into individual TUI-safe lines (each free of ANSI
/// escapes, `\r`/`\n`, raw `\t`, C0/C1 controls, and width-ambiguous `U+FE0F`).
pub fn tui_safe_lines(s: &str) -> Vec<String> {
    let stripped = strip_ansi_escapes(s);
    let mut normalized = String::with_capacity(stripped.len());
    let mut chars = stripped.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(c);
        }
    }
    normalized
        .lines()
        .map(|line| sanitize_tui_segment(line, false))
        .collect()
}

fn sanitize_tui_segment(s: &str, collapse_newlines: bool) -> String {
    use unicode_width::UnicodeWidthChar;

    const TAB_STOP: usize = 4;

    let mut out = String::with_capacity(s.len());
    let mut col = 0usize;
    let mut prev_narrow = false;
    let mut has_base = false;
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\r' if collapse_newlines => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
                col += 1;
                prev_narrow = true;
                has_base = true;
            }
            '\n' if collapse_newlines => {
                out.push(' ');
                col += 1;
                prev_narrow = true;
                has_base = true;
            }
            '\t' => {
                let spaces = TAB_STOP - (col % TAB_STOP);
                for _ in 0..spaces {
                    out.push(' ');
                }
                col += spaces;
                prev_narrow = true;
                has_base = true;
            }
            '\u{FE0F}' | '\u{FE0E}' => {
                // Drop VS-16 / VS-15 when standalone or following a narrow (width-1)
                // text-presentation symbol so Ratatui and Linux wcwidth agree on 1 cell.
                if !has_base || prev_narrow {
                    prev_narrow = false;
                    continue;
                }
                out.push(c);
            }
            ch if ch.is_control() => {
                prev_narrow = false;
                has_base = false;
            }
            ch => {
                let w = UnicodeWidthChar::width(ch).unwrap_or(0);
                if w > 0 {
                    prev_narrow = w == 1;
                    has_base = true;
                    col += w;
                }
                out.push(ch);
            }
        }
    }
    out
}

#[inline]
fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

#[inline]
fn is_emoji_modifier(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

/// Return the byte end index of the grapheme-like cluster starting at `s[start..]`.
/// Preserves combining marks, variation selectors, emoji skin-tone modifiers,
/// ZWJ (`U+200D`) sequences, and Regional Indicator flag pairs intact.
fn next_cluster_end(s: &str, start: usize) -> usize {
    use unicode_width::UnicodeWidthChar;

    let mut iter = s[start..].char_indices().peekable();
    let Some((_, first)) = iter.next() else {
        return start;
    };

    let mut prev = first;
    let mut ri_count = usize::from(is_regional_indicator(first));

    while let Some(&(rel_idx, next)) = iter.peek() {
        let next_zero_width = UnicodeWidthChar::width(next).unwrap_or(0) == 0;
        let zwj_join = prev == '\u{200D}' || next == '\u{200D}';
        let skin_tone = is_emoji_modifier(next);
        let flag_pair = ri_count == 1 && is_regional_indicator(next);

        if next_zero_width || zwj_join || skin_tone || flag_pair {
            iter.next();
            if is_regional_indicator(next) {
                ri_count += 1;
            } else if next != '\u{200D}' {
                ri_count = 0;
            }
            prev = next;
        } else {
            return start + rel_idx;
        }
    }
    s.len()
}

/// Grapheme-safe display-width truncation measured with `UnicodeWidthStr::width`.
/// Never splits multi-byte codepoints, combining marks, variation selectors,
/// ZWJ emoji sequences, or flag pairs, and guarantees
/// `UnicodeWidthStr::width(&result) <= max_width`.
pub fn truncate_to_display_width(s: &str, max_width: usize) -> String {
    use unicode_width::UnicodeWidthStr;

    if max_width == 0 || s.is_empty() {
        return String::new();
    }
    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }

    let mut last_valid_end = 0usize;
    let mut pos = 0usize;
    while pos < s.len() {
        let cluster_end = next_cluster_end(s, pos);
        if UnicodeWidthStr::width(&s[..cluster_end]) > max_width {
            break;
        }
        last_valid_end = cluster_end;
        pos = cluster_end;
    }
    s[..last_valid_end].to_string()
}

/// Truncate `s` to at most `max_width` display columns, appending `…` (1 column)
/// when truncation occurs.
pub fn truncate_with_ellipsis_width(s: &str, max_width: usize) -> String {
    use unicode_width::UnicodeWidthStr;

    if UnicodeWidthStr::width(s) <= max_width {
        return s.to_string();
    }
    match max_width {
        0 => String::new(),
        1 => "…".to_string(),
        n => format!("{}…", truncate_to_display_width(s, n - 1)),
    }
}

/// Make `s` safe to measure inside a frame: drop an emoji variation
/// selector (VS16, U+FE0F) that follows a character whose default
/// presentation is TEXT (standalone width 1, e.g. ⚙ 🗜 👁 ↩).
///
/// Terminals disagree on those sequences — some honour VS16 and draw two
/// cells, others draw one — so no width calculation can line a border up
/// for everyone (0.9.1: the banner's ⚙️ and /help's 🗜️/👁️ pushed the right
/// border off by one). Without the selector the glyph is plain text, one
/// cell everywhere, and matches what `visible_width` counts. Emoji whose
/// DEFAULT presentation is already emoji (🦊 📦, width 2) are untouched.
pub fn frame_safe(s: &str) -> std::borrow::Cow<'_, str> {
    use unicode_width::UnicodeWidthChar;
    if !s.contains('\u{FE0F}') {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_narrow = false;
    for c in s.chars() {
        if c == '\u{FE0F}' && prev_narrow {
            prev_narrow = false;
            continue;
        }
        prev_narrow = c.width() == Some(1);
        out.push(c);
    }
    std::borrow::Cow::Owned(out)
}

/// A `frame_box` row that renders as a horizontal divider (`├───┤`).
pub const FRAME_SEPARATOR: &str = "\u{0}--separator--";

/// Frame `rows` in a box whose right border lines up whatever the rows hold
/// (colour codes, emoji, wide glyphs): every row is padded by its DISPLAY
/// width. Hand-padded boxes broke as soon as a value or glyph changed width
/// (UX field test, 0.9.0). The box grows to its widest row; `min_inner` is
/// the minimum inner width. `border`/`reset` colour the frame.
pub fn frame_box(
    title: &str,
    rows: &[String],
    min_inner: usize,
    border: &str,
    reset: &str,
) -> Vec<String> {
    let title = frame_safe(title);
    let rows: Vec<String> = rows.iter().map(|r| frame_safe(r).into_owned()).collect();
    let rows = rows.as_slice();
    let title_part = if title.is_empty() {
        String::new()
    } else {
        format!(" {title} ")
    };
    let inner = rows
        .iter()
        .map(|r| visible_width(r) + 2)
        .chain([min_inner, visible_width(&title_part) + 4])
        .max()
        .unwrap_or(min_inner);
    let fill = inner.saturating_sub(visible_width(&title_part));
    let left = fill / 2;
    // Glyphs switch to ASCII (+ - |) in ASCII mode, like the rest of the UI.
    let (h, v) = (Glyphs::horiz(), Glyphs::vert());
    let mut out = Vec::with_capacity(rows.len() + 2);
    out.push(format!(
        "{border}{}{}{title_part}{border}{}{}{reset}",
        Glyphs::corner_tl(),
        h.repeat(left),
        h.repeat(fill - left),
        Glyphs::corner_tr()
    ));
    for row in rows {
        if row == FRAME_SEPARATOR {
            out.push(format!(
                "{border}{}{}{}{reset}",
                Glyphs::tee_left(),
                h.repeat(inner),
                Glyphs::tee_right()
            ));
            continue;
        }
        let pad = inner.saturating_sub(visible_width(row) + 1);
        out.push(format!(
            "{border}{v}{reset} {row}{}{border}{v}{reset}",
            " ".repeat(pad)
        ));
    }
    out.push(format!(
        "{border}{}{}{}{reset}",
        Glyphs::corner_bl(),
        h.repeat(inner),
        Glyphs::corner_br()
    ));
    out
}

/// Render the workshop header
pub fn render_header(ctx: &WorkshopContext) -> String {
    let hosting = if ctx.is_local_model {
        format!("{} Homestead", Glyphs::home()).garden_healthy()
    } else {
        format!("{} Remote", Glyphs::compass()).garden_wilting()
    };

    // Mode indicator with color
    let mode_str = match ctx.execution_mode {
        ExecutionMode::Normal => format!("[{}]", "normal".muted()),
        ExecutionMode::AutoEdit => format!("[{}]", "auto-edit".garden_healthy()),
        ExecutionMode::Yolo => format!("[{}]", "YOLO".garden_wilting()),
        ExecutionMode::Daemon => format!("[{}]", "DAEMON".tool_name()),
    };

    let rows = vec![
        // No glyph: ⚙ is width-ambiguous across terminals (see frame_safe).
        format!("SELFWARE WORKSHOP {}", mode_str),
        format!(
            "{} Tending: {}",
            Glyphs::sprout(),
            ctx.project_name.as_str().emphasis()
        ),
        format!(
            "{} {} {} tasks completed",
            hosting,
            if crate::ui::style::is_ascii_mode() {
                "*"
            } else {
                "·"
            },
            ctx.tasks_completed.to_string().garden_healthy()
        ),
    ];
    let border = if colored::control::SHOULD_COLORIZE.should_colorize() {
        "\x1b[2m"
    } else {
        ""
    };
    let reset = if border.is_empty() { "" } else { "\x1b[0m" };
    format!("\n{}\n", frame_box("", &rows, 63, border, reset).join("\n"))
}

/// Render a minimal status line
pub fn render_status_line(ctx: &WorkshopContext) -> String {
    let hosting = if ctx.is_local_model {
        format!("{} yours", Glyphs::home())
    } else {
        format!("{} remote", Glyphs::compass())
    };

    format!(
        "{} {} {} {} {}",
        hosting.muted(),
        Glyphs::vert().muted(),
        ctx.project_name.as_str().emphasis(),
        Glyphs::vert().muted(),
        ctx.model_name.as_str().muted(),
    )
}

/// Render a task starting message
pub fn render_task_start(task: &str) -> String {
    format!(
        "\n{} {} beginning a new task in your garden...\n{} {}\n",
        Glyphs::seedling(),
        "Your companion is".craftsman_voice(),
        Glyphs::journal(),
        task.emphasis()
    )
}

/// Render step progress
pub fn render_step(step: usize, phase: &str) -> String {
    let phase_glyph = match phase.to_lowercase().as_str() {
        "planning" => Glyphs::compass(),
        "executing" => Glyphs::hammer(),
        "verifying" => Glyphs::magnifier(),
        "reflecting" => Glyphs::journal(),
        _ => Glyphs::gear(),
    };

    format!(
        "{} {} Step {} · {}",
        phase_glyph,
        Glyphs::branch().muted(),
        step.to_string().emphasis(),
        phase.craftsman_voice()
    )
}

/// Render tool execution
pub fn render_tool_call(tool_name: &str) -> String {
    let metaphor = super::style::tool_metaphor(tool_name);
    format!(
        "   {} {} {}...",
        Glyphs::wrench(),
        metaphor.craftsman_voice(),
        format!("({})", tool_name).muted()
    )
}

/// Render tool success
pub fn render_tool_success(_tool_name: &str) -> String {
    format!(
        "   {} {}",
        Glyphs::bloom().garden_healthy(),
        "done".garden_healthy()
    )
}

/// Render tool failure
pub fn render_tool_error(_tool_name: &str, error: &str) -> String {
    format!(
        "   {} {} — {}",
        Glyphs::frost(),
        "a frost touched this".garden_wilting(),
        error.muted()
    )
}

/// Render task completion
pub fn render_task_complete(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let time_str = if seconds < 60 {
        format!("{}s", seconds)
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    };

    format!(
        "\n{} {} Your garden has been tended. ({})\n",
        Glyphs::harvest(),
        "Task complete.".garden_healthy(),
        time_str.muted()
    )
}

/// Render an error message
pub fn render_error(message: &str) -> String {
    format!(
        "\n{} {} {}\n",
        Glyphs::frost(),
        "A chill in the workshop:".garden_wilting(),
        message
    )
}

/// Render a warning message
pub fn render_warning(message: &str) -> String {
    format!(
        "{} {} {}",
        Glyphs::wilt(),
        "Note:".garden_wilting(),
        message.muted()
    )
}

/// Render checkpoint saved
pub fn render_checkpoint_saved(task_id: &str) -> String {
    format!(
        "{} {} · {}",
        Glyphs::bookmark(),
        "Journal entry saved".craftsman_voice(),
        task_id.muted()
    )
}

/// Progress spinner with garden metaphors
pub struct GardenSpinner {
    frames: Vec<&'static str>,
    current: usize,
    message: String,
}

impl GardenSpinner {
    pub fn new(message: &str) -> Self {
        Self {
            frames: vec!["◌ ", "◔ ", "◑ ", "◕ ", "● ", "◕ ", "◑ ", "◔ "],
            current: 0,
            message: message.to_string(),
        }
    }

    pub fn growth() -> Self {
        Self {
            frames: vec!["🌱", "🌱", "🌿", "🌿", "🌳", "🌳"],
            current: 0,
            message: "Growing...".to_string(),
        }
    }

    pub fn tick(&mut self) -> String {
        let frame = self.frames[self.current % self.frames.len()];
        self.current += 1;
        format!("{} {}", frame, self.message.as_str().craftsman_voice())
    }

    pub fn finish(&self, success: bool) -> String {
        if success {
            format!("{} {}", Glyphs::bloom(), "Complete".garden_healthy())
        } else {
            format!("{} {}", Glyphs::frost(), "Interrupted".garden_wilting())
        }
    }
}

/// Interactive prompt for the workshop
pub fn workshop_prompt() -> String {
    format!(
        "\n{} {} ",
        Glyphs::sprout(),
        "What shall we tend to?".craftsman_voice()
    )
}

/// Welcome message for interactive mode
pub fn render_welcome(ctx: &WorkshopContext) -> String {
    format!(
        r#"
{}

{} Welcome back to your workshop, {}.
{} {} stands ready to help tend your garden.

{} Type your request, or:
   {} /help    — workshop guide
   {} /status  — garden overview
   {} /journal — view saved states
   {} /quit    — close the workshop

"#,
        render_header(ctx),
        Glyphs::lantern(),
        ctx.owner_name.as_str().emphasis(),
        Glyphs::sprout(),
        ctx.companion_name.as_str().tool_name(),
        Glyphs::bookmark(),
        Glyphs::branch().muted(),
        Glyphs::branch().muted(),
        Glyphs::branch().muted(),
        Glyphs::leaf_branch().muted(),
    )
}

/// Render the assistant's response
pub fn render_assistant_response(content: &str) -> String {
    format!(
        "\n{} {}\n\n{}\n",
        Glyphs::sprout(),
        "Your companion says:".craftsman_voice(),
        content
    )
}

/// Render thinking/reasoning indicator
pub fn render_thinking() -> String {
    format!(
        "{} {}",
        Glyphs::gear(),
        "contemplating the garden...".muted()
    )
}

/// Box drawing for important content
pub fn render_box(title: &str, content: &str) -> String {
    let safe_title = frame_safe(title);
    let lines: Vec<String> = content
        .lines()
        .map(|l| frame_safe(l).into_owned())
        .collect();
    let title_w = visible_width(&safe_title);
    let max_width = lines
        .iter()
        .map(|l| visible_width(l))
        .max()
        .unwrap_or(40)
        .max(title_w + 4);
    let width = max_width + 2;

    let top_fill = width.saturating_sub(title_w + 3);
    let top = format!(
        "{} {}{}{}",
        Glyphs::corner_tl(),
        format!(" {} ", safe_title).emphasis(),
        Glyphs::horiz().repeat(top_fill),
        Glyphs::corner_tr()
    );

    let bottom = format!(
        "{}{}{}",
        Glyphs::corner_bl(),
        Glyphs::horiz().repeat(width),
        Glyphs::corner_br()
    );

    let mut result = format!("{}\n", top);
    for line in lines {
        let pad = max_width.saturating_sub(visible_width(&line));
        result.push_str(&format!(
            "{} {}{} {}\n",
            Glyphs::vert(),
            line,
            " ".repeat(pad),
            Glyphs::vert()
        ));
    }
    result.push_str(&bottom);
    result
}

#[cfg(test)]
#[path = "../../tests/unit/ui/components/components_test.rs"]
mod tests;
