//! ASCII Art Banners for Selfware UI
//!
//! Pre-designed ASCII art banners, logos, and decorative elements.
//! All banners follow the Selfware aesthetic: warm, organic, personal.

use std::fmt;

// ============================================================================
// Banner Types
// ============================================================================

/// A banner that can be displayed in the terminal
pub struct Banner {
    lines: Vec<String>,
    width: usize,
}

impl Banner {
    /// Create a new banner from lines
    pub fn new(lines: Vec<&str>) -> Self {
        let width = lines
            .iter()
            .map(|l| crate::ui::components::visible_width(l))
            .max()
            .unwrap_or(0);
        Self {
            lines: lines.into_iter().map(String::from).collect(),
            width,
        }
    }

    /// Get the banner width
    pub fn width(&self) -> usize {
        self.width
    }

    /// Get the banner height (number of lines)
    pub fn height(&self) -> usize {
        self.lines.len()
    }

    /// Get the lines
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Center the banner within a given width
    pub fn centered(&self, total_width: usize) -> Vec<String> {
        self.lines
            .iter()
            .map(|line| {
                let line_width = crate::ui::components::visible_width(line);
                if total_width > line_width {
                    let padding = (total_width - line_width) / 2;
                    format!("{}{}", " ".repeat(padding), line)
                } else {
                    line.clone()
                }
            })
            .collect()
    }

    /// Add a box around the banner
    pub fn boxed(&self) -> Self {
        let inner_width = self.width + 2;
        let mut new_lines = Vec::with_capacity(self.lines.len() + 2);

        // Top border
        new_lines.push(format!("╔{}╗", "═".repeat(inner_width)));

        // Content with padding
        for line in &self.lines {
            let padding = self
                .width
                .saturating_sub(crate::ui::components::visible_width(line));
            new_lines.push(format!("║ {}{} ║", line, " ".repeat(padding)));
        }

        // Bottom border
        new_lines.push(format!("╚{}╝", "═".repeat(inner_width)));

        Banner::new(new_lines.iter().map(|s| s.as_str()).collect())
    }
}

impl fmt::Display for Banner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for line in &self.lines {
            writeln!(f, "{}", line)?;
        }
        Ok(())
    }
}

// ============================================================================
// Selfware Logo Banners
// ============================================================================

/// Main Selfware logo banner
pub fn selfware_logo() -> Banner {
    Banner::new(vec![
        "███████╗███████╗██╗     ███████╗██╗    ██╗ █████╗ ██████╗ ███████╗",
        "██╔════╝██╔════╝██║     ██╔════╝██║    ██║██╔══██╗██╔══██╗██╔════╝",
        "███████╗█████╗  ██║     █████╗  ██║ █╗ ██║███████║██████╔╝█████╗  ",
        "╚════██║██╔══╝  ██║     ██╔══╝  ██║███╗██║██╔══██║██╔══██╗██╔══╝  ",
        "███████║███████╗███████╗██║     ╚███╔███╔╝██║  ██║██║  ██║███████╗",
        "╚══════╝╚══════╝╚══════╝╚═╝      ╚══╝╚══╝ ╚═╝  ╚═╝╚═╝  ╚═╝╚══════╝",
    ])
}

/// Compact Selfware logo
pub fn selfware_compact() -> Banner {
    Banner::new(vec![
        "╭───────────────╮",
        "│  SELFWARE     │",
        "│  ╭─────────╮  │",
        "│  │ 🌱 → 🌳 │  │",
        "│  ╰─────────╯  │",
        "╰───────────────╯",
    ])
}

/// Small Selfware badge
pub fn selfware_badge() -> Banner {
    Banner::new(vec![
        "┌──────────────┐",
        "│ ✿ SELFWARE ✿ │",
        "└──────────────┘",
    ])
}

// ============================================================================
// Alternate Logo Banners
// ============================================================================

/// Selfware agent logo (alternate)
pub fn selfware_logo_alt() -> Banner {
    Banner::new(vec![
        "██╗  ██╗██╗███╗   ███╗██╗",
        "██║ ██╔╝██║████╗ ████║██║",
        "█████╔╝ ██║██╔████╔██║██║",
        "██╔═██╗ ██║██║╚██╔╝██║██║",
        "██║  ██╗██║██║ ╚═╝ ██║██║",
        "╚═╝  ╚═╝╚═╝╚═╝     ╚═╝╚═╝",
    ])
}

/// Selfware with tagline (alternate)
pub fn selfware_with_tagline_alt() -> Banner {
    Banner::new(vec![
        "╭─────────────────────────────────╮",
        "│    ██╗  ██╗██╗███╗   ███╗██╗    │",
        "│    ██║ ██╔╝██║████╗ ████║██║    │",
        "│    █████╔╝ ██║██╔████╔██║██║    │",
        "│    ██╔═██╗ ██║██║╚██╔╝██║██║    │",
        "│    ██║  ██╗██║██║ ╚═╝ ██║██║    │",
        "│    ╚═╝  ╚═╝╚═╝╚═╝     ╚═╝╚═╝    │",
        "│                                 │",
        "│    Your Coding Companion 🌱     │",
        "╰─────────────────────────────────╯",
    ])
}

// ============================================================================
// Status Banners
// ============================================================================

/// Success banner
pub fn success_banner() -> Banner {
    Banner::new(vec![
        "╔════════════════════════════════╗",
        "║    ✓ SUCCESS                   ║",
        "║    ═══════════════════════     ║",
        "║    Task completed!  🌳         ║",
        "╚════════════════════════════════╝",
    ])
}

/// Error banner
pub fn error_banner() -> Banner {
    Banner::new(vec![
        "╔════════════════════════════════╗",
        "║    ✗ ERROR                     ║",
        "║    ═══════════════════════     ║",
        "║    Something went wrong ❄      ║",
        "╚════════════════════════════════╝",
    ])
}

/// Warning banner
pub fn warning_banner() -> Banner {
    Banner::new(vec![
        "╔════════════════════════════════╗",
        "║    ⚠ WARNING                   ║",
        "║    ═══════════════════════     ║",
        "║    Please review carefully 🥀  ║",
        "╚════════════════════════════════╝",
    ])
}

/// Welcome banner
pub fn welcome_banner() -> Banner {
    Banner::new(vec![
        "╭────────────────────────────────────────╮",
        "│                                        │",
        "│   Welcome to Selfware Workshop 🌱      │",
        "│   Your Personal AI Coding Companion    │",
        "│                                        │",
        "│   Type your request to begin...        │",
        "│                                        │",
        "╰────────────────────────────────────────╯",
    ])
}

/// Goodbye banner
pub fn goodbye_banner() -> Banner {
    Banner::new(vec![
        "╭────────────────────────────────────────╮",
        "│                                        │",
        "│   Until next time! 🌳                  │",
        "│   Your digital garden grows stronger   │",
        "│                                        │",
        "╰────────────────────────────────────────╯",
    ])
}

// ============================================================================
// Decorative Elements
// ============================================================================

/// Horizontal divider (simple)
pub fn divider_simple(width: usize) -> String {
    "─".repeat(width)
}

/// Horizontal divider (double line)
pub fn divider_double(width: usize) -> String {
    "═".repeat(width)
}

/// Horizontal divider (dotted)
pub fn divider_dotted(width: usize) -> String {
    "·".repeat(width)
}

/// Horizontal divider (dashed)
pub fn divider_dashed(width: usize) -> String {
    "╌".repeat(width)
}

/// Horizontal divider with center text
pub fn divider_with_text(text: &str, width: usize) -> String {
    let safe = crate::ui::components::tui_safe_text(text);
    let text_len = crate::ui::components::visible_width(&safe) + 2; // +2 for spaces
    if width <= text_len {
        return format!(" {} ", safe);
    }
    let side_len = (width - text_len) / 2;
    let left = "─".repeat(side_len);
    let right = "─".repeat(width - side_len - text_len);
    format!("{} {} {}", left, safe, right)
}

/// Section header
pub fn section_header(title: &str) -> Banner {
    let safe = crate::ui::components::tui_safe_text(title);
    let width = crate::ui::components::visible_width(&safe) + 4;
    Banner::new(vec![
        &format!("╭{}╮", "─".repeat(width)),
        &format!("│  {}  │", safe),
        &format!("╰{}╯", "─".repeat(width)),
    ])
}

/// Step indicator
pub fn step_indicator(current: usize, total: usize) -> String {
    let filled = "●".repeat(current.min(total));
    let empty = "○".repeat(total.saturating_sub(current));
    format!("[ {} {} ]", filled, empty)
}

// ============================================================================
// Progress and Status Elements
// ============================================================================

/// Task progress box
pub fn task_progress(title: &str, current: usize, total: usize, status: &str) -> Banner {
    let inner_width = 36;
    let progress_width = 20;
    let ratio = if total > 0 {
        (current as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((ratio * progress_width as f64) as usize).min(progress_width);
    let empty = progress_width.saturating_sub(filled);
    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(empty));
    let percent = format!("{:.0}%", ratio * 100.0);

    let safe_title = crate::ui::components::truncate_to_display_width(
        &crate::ui::components::tui_safe_text(title),
        inner_width - 4,
    );
    let title_w = crate::ui::components::visible_width(&safe_title);
    let top_line = format!(
        "╭─ {} {}╮",
        safe_title,
        "─".repeat(inner_width.saturating_sub(title_w + 3))
    );

    let pad_row = |body: &str| -> String {
        let clipped = crate::ui::components::truncate_to_display_width(body, inner_width - 1);
        let w = crate::ui::components::visible_width(&clipped);
        format!(
            "│{}{} │",
            clipped,
            " ".repeat((inner_width - 1).saturating_sub(w))
        )
    };

    let progress_line = pad_row(&format!("  Progress: {} {}", bar, percent));
    let safe_status = crate::ui::components::tui_safe_text(status);
    let status_line = pad_row(&format!("  Status: {}", safe_status));
    let blank_line = format!("│{}│", " ".repeat(inner_width));
    let bottom_line = format!("╰{}╯", "─".repeat(inner_width));

    Banner::new(vec![
        &top_line,
        &blank_line,
        &progress_line,
        &status_line,
        &blank_line,
        &bottom_line,
    ])
}

/// Metric display
pub fn metric_box(label: &str, value: &str, unit: &str) -> Banner {
    let safe_label = crate::ui::components::truncate_to_display_width(
        &crate::ui::components::tui_safe_text(label),
        16,
    );
    let label_pad = 16usize.saturating_sub(crate::ui::components::visible_width(&safe_label));
    let val_unit = format!(
        "{} {}",
        crate::ui::components::tui_safe_text(value),
        crate::ui::components::tui_safe_text(unit)
    );
    let clipped_val = crate::ui::components::truncate_to_display_width(&val_unit, 16);
    let val_pad = 16usize.saturating_sub(crate::ui::components::visible_width(&clipped_val));
    Banner::new(vec![
        "┌──────────────────┐",
        &format!("│ {}{} │", safe_label, " ".repeat(label_pad)),
        &format!("│ {}{} │", " ".repeat(val_pad), clipped_val),
        "└──────────────────┘",
    ])
}

// ============================================================================
// Garden Theme Elements
// ============================================================================

/// Garden growth stages
pub fn growth_stage(stage: usize) -> &'static str {
    match stage {
        0 => "🌱 Seedling",
        1 => "🌿 Sprouting",
        2 => "🍃 Growing",
        3 => "🌲 Maturing",
        _ => "🌳 Flourishing",
    }
}

/// Garden border with vines
pub fn garden_border(width: usize) -> Banner {
    let vine_top = "🌿".to_string() + &"─".repeat(width.saturating_sub(4)) + "🌿";
    let vine_bottom = "🌱".to_string() + &"─".repeat(width.saturating_sub(4)) + "🌱";
    Banner::new(vec![&vine_top, &vine_bottom])
}

/// Seasonal decorators (without U+FE0F VS-16 so terminal cell widths stay deterministic)
pub fn seasonal_icon(month: u32) -> &'static str {
    match month {
        3..=5 => "🌸",  // Spring
        6..=8 => "☀",   // Summer
        9..=11 => "🍂", // Autumn
        _ => "❄",       // Winter
    }
}

// ============================================================================
// Tool Output Frames
// ============================================================================

/// Frame for tool output
pub fn tool_output_frame(tool_name: &str, success: bool) -> (String, String) {
    let icon = if success { "✓" } else { "✗" };
    let safe_tool = crate::ui::components::tui_safe_text(tool_name);
    let inner_width = 41usize.max(crate::ui::components::visible_width(&safe_tool) + 6);
    let fill = inner_width.saturating_sub(crate::ui::components::visible_width(&safe_tool) + 5);
    let top = format!("╭─ {} {} {}╮", icon, safe_tool, "─".repeat(fill));
    let bottom = format!("╰{}╯", "─".repeat(inner_width));
    (top, bottom)
}

/// Code block frame
pub fn code_frame(language: &str) -> (String, String) {
    let top = format!("```{}", language);
    let bottom = "```".to_string();
    (top, bottom)
}

// ============================================================================
// Multi-line Text Formatting
// ============================================================================

/// Wrap text to fit display width
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current_line = String::new();
    let mut current_width = 0usize;

    for word in text.split_whitespace() {
        let word_w = crate::ui::components::visible_width(word);
        if current_line.is_empty() {
            current_line = word.to_string();
            current_width = word_w;
        } else if current_width + word_w < width {
            current_line.push(' ');
            current_line.push_str(word);
            current_width += word_w + 1;
        } else {
            lines.push(current_line);
            current_line = word.to_string();
            current_width = word_w;
        }
    }

    if !current_line.is_empty() {
        lines.push(current_line);
    }

    lines
}

/// Create a text box with wrapped text
pub fn text_box(text: &str, width: usize) -> Banner {
    let safe = crate::ui::components::tui_safe_text(text);
    let inner_width = width.saturating_sub(4);
    let wrapped = wrap_text(&safe, inner_width);

    let mut lines = Vec::new();
    lines.push(format!("╭{}╮", "─".repeat(width.saturating_sub(2))));

    for line in wrapped {
        let clipped = if crate::ui::components::visible_width(&line) > inner_width {
            crate::ui::components::truncate_to_display_width(&line, inner_width)
        } else {
            line
        };
        let padding = inner_width.saturating_sub(crate::ui::components::visible_width(&clipped));
        lines.push(format!("│ {}{} │", clipped, " ".repeat(padding)));
    }

    lines.push(format!("╰{}╯", "─".repeat(width.saturating_sub(2))));

    Banner::new(lines.iter().map(|s| s.as_str()).collect())
}

// ============================================================================
// Quick Helpers
// ============================================================================

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
#[path = "../../tests/unit/ui/banners/banners_test.rs"]
mod tests;
