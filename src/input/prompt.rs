//! Selfware Prompt
//!
//! A warm, informative prompt for the workshop.

use reedline::{Prompt, PromptEditMode, PromptHistorySearch, PromptHistorySearchStatus};
use std::borrow::Cow;

/// The Selfware workshop prompt
#[derive(Debug, Clone)]
pub struct SelfwarePrompt {
    /// Model name (for display)
    model: String,
    /// Current step number
    step: usize,
    /// Context usage percentage (0.0 - 100.0)
    context_pct: f64,
    /// Optional custom left prefix (overrides fox/garden glyphs)
    custom_left: Option<String>,
    /// Optional custom prompt indicator (overrides default `❯ `)
    custom_indicator: Option<String>,
    /// Render strict 7-bit ASCII prompt chrome (`--ascii`)
    ascii_mode: bool,
}

impl SelfwarePrompt {
    /// Create a new prompt
    pub fn new() -> Self {
        Self {
            model: String::new(),
            step: 0,
            context_pct: 0.0,
            custom_left: None,
            custom_indicator: None,
            ascii_mode: false,
        }
    }

    /// Create a prompt with context
    pub fn with_context(model: &str, step: usize) -> Self {
        Self {
            model: model.to_string(),
            step,
            context_pct: 0.0,
            custom_left: None,
            custom_indicator: None,
            ascii_mode: false,
        }
    }

    /// Create a prompt with full context including token usage
    pub fn with_full_context(model: &str, step: usize, context_pct: f64) -> Self {
        Self {
            model: model.to_string(),
            step,
            context_pct,
            custom_left: None,
            custom_indicator: None,
            ascii_mode: false,
        }
    }

    /// Create a prompt with a custom left prefix and indicator (e.g., `boot> ` or `🤖 ❯ `).
    pub fn with_custom_prefix(left: impl Into<String>, indicator: impl Into<String>) -> Self {
        Self {
            model: String::new(),
            step: 0,
            context_pct: 0.0,
            custom_left: Some(left.into()),
            custom_indicator: Some(indicator.into()),
            ascii_mode: false,
        }
    }

    /// Configure strict 7-bit ASCII prompt chrome (`--ascii`).
    pub fn with_ascii_mode(mut self, ascii_mode: bool) -> Self {
        self.ascii_mode = ascii_mode;
        self
    }

    /// Get the fox glyph
    fn fox(&self) -> &'static str {
        "🦊"
    }

    /// Get the garden glyph based on step
    fn garden_glyph(&self) -> &'static str {
        match self.step % 4 {
            0 => "🌱",
            1 => "🌿",
            2 => "🍃",
            _ => "🌳",
        }
    }
}

impl Default for SelfwarePrompt {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(mismatched_lifetime_syntaxes)]
impl Prompt for SelfwarePrompt {
    fn render_prompt_left(&self) -> Cow<str> {
        if let Some(ref left) = self.custom_left {
            if self.ascii_mode {
                return Cow::Owned(crate::ui::style::ascii_sanitize_ui_chrome(left));
            }
            return Cow::Borrowed(left.as_str());
        }
        if self.ascii_mode {
            return if self.step > 0 {
                Cow::Borrowed("[SW] [*] ")
            } else {
                Cow::Borrowed("[SW] ")
            };
        }
        if self.step > 0 {
            Cow::Owned(format!("{} {} ", self.fox(), self.garden_glyph()))
        } else {
            Cow::Owned(format!("{} ", self.fox()))
        }
    }

    fn render_prompt_right(&self) -> Cow<str> {
        if !self.model.is_empty() {
            // Show abbreviated model name + context percentage (like Qwen Code)
            let short_model = if self.model.len() > 20 {
                let safe_truncate: String = self.model.chars().take(17).collect();
                format!("{}...", safe_truncate)
            } else {
                self.model.clone()
            };
            if self.context_pct > 0.0 {
                Cow::Owned(format!("[{}] {:.1}% used", short_model, self.context_pct))
            } else {
                Cow::Owned(format!("[{}]", short_model))
            }
        } else {
            Cow::Borrowed("")
        }
    }

    fn render_prompt_indicator(&self, edit_mode: PromptEditMode) -> Cow<str> {
        let (ins_ind, norm_ind) = if self.ascii_mode {
            ("> ", "< ")
        } else {
            ("❯ ", "❮ ")
        };
        if let Some(ref indicator) = self.custom_indicator {
            return match edit_mode {
                PromptEditMode::Vi(reedline::PromptViMode::Normal) => Cow::Borrowed(norm_ind),
                _ if self.ascii_mode => {
                    Cow::Owned(crate::ui::style::ascii_sanitize_ui_chrome(indicator))
                }
                _ => Cow::Borrowed(indicator.as_str()),
            };
        }
        match edit_mode {
            PromptEditMode::Default | PromptEditMode::Emacs => Cow::Borrowed(ins_ind),
            PromptEditMode::Vi(vi_mode) => match vi_mode {
                reedline::PromptViMode::Normal => Cow::Borrowed(norm_ind),
                reedline::PromptViMode::Insert => Cow::Borrowed(ins_ind),
            },
            PromptEditMode::Custom(s) => Cow::Owned(format!("{} ", s)),
        }
    }

    fn render_prompt_multiline_indicator(&self) -> Cow<str> {
        if self.ascii_mode {
            Cow::Borrowed("  : ")
        } else {
            Cow::Borrowed("  ⋮ ")
        }
    }

    fn render_prompt_history_search_indicator(
        &self,
        history_search: PromptHistorySearch,
    ) -> Cow<str> {
        let prefix = match (self.ascii_mode, history_search.status) {
            (true, PromptHistorySearchStatus::Passing) => "?",
            (true, PromptHistorySearchStatus::Failing) => "!",
            (false, PromptHistorySearchStatus::Passing) => "🔍",
            (false, PromptHistorySearchStatus::Failing) => "❌",
        };
        Cow::Owned(format!("{} [{}]: ", prefix, history_search.term))
    }
}

#[cfg(test)]
#[path = "../../tests/unit/input/prompt/prompt_test.rs"]
mod tests;
