//! Selfware Autocomplete System
//!
//! Context-aware completion for commands, tools, and file paths.

use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use reedline::{Completer, Span, Suggestion};
use std::path::Path;

/// Multi-source completer for the Selfware workshop
pub struct SelfwareCompleter {
    /// Tool names (file_read, git_status, etc.)
    tool_names: Vec<String>,
    /// Slash commands (/help, /status, etc.)
    commands: Vec<String>,
    /// Fuzzy matcher for smart matching
    matcher: SkimMatcherV2,
}

impl SelfwareCompleter {
    /// Create a new completer with tools and commands
    pub fn new(tool_names: Vec<String>, commands: Vec<String>) -> Self {
        Self {
            tool_names,
            commands,
            matcher: SkimMatcherV2::default(),
        }
    }

    /// Get command completions
    #[cfg(test)]
    fn complete_commands(&self, prefix: &str) -> Vec<Suggestion> {
        self.complete_commands_with_span(prefix, 0, prefix.len())
    }

    /// Get command completions with explicit span
    fn complete_commands_with_span(
        &self,
        prefix: &str,
        span_start: usize,
        span_end: usize,
    ) -> Vec<Suggestion> {
        let clean_prefix = prefix.strip_prefix('/').unwrap_or(prefix);
        let has_ws = prefix.contains(char::is_whitespace);
        let mut suggestions: Vec<(i64, Suggestion)> = self
            .commands
            .iter()
            .filter_map(|cmd| {
                let clean_cmd = cmd.strip_prefix('/').unwrap_or(cmd);
                // Aliases (/exit, /q, /context, /timeline, exit, quit) are
                // accepted but only offered when typed out exactly.
                if !super::command_registry::offered_in_menu(cmd, prefix) {
                    return None;
                }
                // Once whitespace is present in a slash command (e.g. `/subagent li`),
                // match strictly by prefix so `/endpoint status` or `/taint status`
                // never fuzzy-matches unrelated multi-word commands like `/dream status`.
                let base_score = if has_ws {
                    if cmd.starts_with(prefix) || clean_cmd.starts_with(clean_prefix) {
                        200
                    } else {
                        return None;
                    }
                } else {
                    self.matcher
                        .fuzzy_match(cmd, prefix)
                        .or_else(|| self.matcher.fuzzy_match(clean_cmd, clean_prefix))?
                };

                let mut score = base_score;
                // Reward exact prefix matches
                if clean_cmd.starts_with(clean_prefix) {
                    score += 100;
                }
                if clean_cmd == clean_prefix {
                    score += 200;
                }
                // When typing 'q', 'exit', or variants, strongly prioritize quit/exit commands over queue
                if ((clean_prefix == "q" || clean_prefix == "qui" || clean_prefix == "quit")
                    && (clean_cmd == "q" || clean_cmd == "quit"))
                    || ((clean_prefix == "e" || clean_prefix == "ex" || clean_prefix == "exit")
                        && clean_cmd == "exit")
                {
                    score += 1000;
                }

                Some((
                    score,
                    Suggestion {
                        value: cmd.clone(),
                        description: Some(self.command_description(cmd)),
                        style: None,
                        extra: None,
                        span: Span::new(span_start, span_end),
                        append_whitespace: true,
                        match_indices: None,
                        display_override: None,
                    },
                ))
            })
            .collect();

        suggestions.sort_by(|a, b| {
            std::cmp::Reverse(a.0)
                .cmp(&std::cmp::Reverse(b.0))
                .then_with(|| a.1.value.cmp(&b.1.value))
        });
        suggestions.into_iter().map(|(_, s)| s).collect()
    }

    /// Get tool completions
    #[cfg(test)]
    fn complete_tools(&self, prefix: &str) -> Vec<Suggestion> {
        self.complete_tools_with_span(prefix, 0, prefix.len())
    }

    /// Get tool completions with explicit span
    fn complete_tools_with_span(
        &self,
        prefix: &str,
        span_start: usize,
        span_end: usize,
    ) -> Vec<Suggestion> {
        let mut suggestions: Vec<(i64, Suggestion)> = self
            .tool_names
            .iter()
            .filter_map(|tool| {
                self.matcher.fuzzy_match(tool, prefix).map(|score| {
                    (
                        score,
                        Suggestion {
                            value: tool.clone(),
                            description: Some(format!("Tool: {}", tool)),
                            style: None,
                            extra: None,
                            span: Span::new(span_start, span_end),
                            append_whitespace: true,
                            match_indices: None,
                            display_override: None,
                        },
                    )
                })
            })
            .collect();

        suggestions.sort_by(|a, b| {
            std::cmp::Reverse(a.0)
                .cmp(&std::cmp::Reverse(b.0))
                .then_with(|| a.1.value.cmp(&b.1.value))
        });
        suggestions.into_iter().map(|(_, s)| s).collect()
    }

    /// Get file path completions
    #[cfg(test)]
    fn complete_paths(&self, prefix: &str) -> Vec<Suggestion> {
        self.complete_paths_with_span(prefix, 0, prefix.len())
    }

    /// Get file path completions with explicit span
    fn complete_paths_with_span(
        &self,
        prefix: &str,
        span_start: usize,
        span_end: usize,
    ) -> Vec<Suggestion> {
        let path = Path::new(prefix);
        let (dir, file_prefix): (String, String) =
            if prefix.ends_with('/') || prefix.ends_with('\\') {
                (prefix.to_string(), String::new())
            } else {
                let parent = path.parent().map(|p| p.to_string_lossy().to_string());
                let file = path
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                (parent.unwrap_or_else(|| ".".to_string()), file)
            };

        let dir_path = if dir.is_empty() { "." } else { &dir };

        let mut suggestions = Vec::new();

        if let Ok(entries) = std::fs::read_dir(dir_path) {
            for entry in entries.filter_map(|e| e.ok()) {
                let name = entry.file_name().to_string_lossy().to_string();

                // Skip hidden files unless prefix starts with .
                if name.starts_with('.') && !file_prefix.starts_with('.') && !file_prefix.is_empty()
                {
                    continue;
                }

                if let Some(score) = self.matcher.fuzzy_match(&name, &file_prefix) {
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    let full_path = if dir == "." {
                        if is_dir {
                            format!("{}/", name)
                        } else {
                            name.clone()
                        }
                    } else if is_dir {
                        format!("{}/{}/", dir.trim_end_matches('/'), name)
                    } else {
                        format!("{}/{}", dir.trim_end_matches('/'), name)
                    };

                    suggestions.push((
                        score,
                        Suggestion {
                            value: full_path,
                            description: Some(if is_dir {
                                "Directory".to_string()
                            } else {
                                "File".to_string()
                            }),
                            style: None,
                            extra: None,
                            span: Span::new(span_start, span_end),
                            append_whitespace: !is_dir,
                            match_indices: None,
                            display_override: None,
                        },
                    ));
                }
            }
        }

        suggestions.sort_by(|a, b| {
            std::cmp::Reverse(a.0)
                .cmp(&std::cmp::Reverse(b.0))
                .then_with(|| a.1.value.cmp(&b.1.value))
        });
        suggestions.into_iter().take(20).map(|(_, s)| s).collect()
    }

    /// Get description for a command
    fn command_description(&self, cmd: &str) -> String {
        if let Some(desc) = super::command_registry::command_description(cmd) {
            desc.to_string()
        } else if cmd == "exit" || cmd == "quit" || cmd == "q" {
            "Exit interactive mode".to_string()
        } else {
            "Command".to_string()
        }
    }

    /// Detect what type of completion is needed
    fn detect_context(&self, line: &str, pos: usize) -> CompletionContext {
        let before_cursor = &line[..pos];

        // If we're after a command that takes a path argument (check first!)
        if before_cursor.starts_with("/analyze ")
            || before_cursor.starts_with("/review ")
            || before_cursor.starts_with("/ctx load ")
            || before_cursor.starts_with("/context load ")
            || before_cursor.starts_with("/chat save ")
            || before_cursor.starts_with("/chat resume ")
            || before_cursor.starts_with("/chat delete ")
            || before_cursor.starts_with("/theme ")
            || before_cursor.starts_with("/restore ")
        {
            let prefix = before_cursor.split_whitespace().last().unwrap_or("");
            return CompletionContext::Path(prefix.to_string());
        }

        // If the first token starts with / and no space has been typed yet, complete
        // slash commands unless a second `/` indicates a Unix path (e.g. `/home/ivo`).
        if before_cursor.starts_with('/') && !before_cursor.contains(char::is_whitespace) {
            if before_cursor[1..].contains('/') {
                return CompletionContext::Path(before_cursor.to_string());
            }
            return CompletionContext::Command(before_cursor.to_string());
        }

        // Slash command with arguments (e.g. `/endpoint status`, `/taint status`,
        // `/survey 1`, `/subagent li`): never fall through to `CompletionContext::Tool`
        // (which previously rewrote `status` into `git_status` on Enter in TTY mode).
        if before_cursor.starts_with('/') {
            let first_tok = before_cursor.split_whitespace().next().unwrap_or("");
            if first_tok.len() > 1 && !first_tok[1..].contains('/') {
                if !before_cursor.ends_with(char::is_whitespace) {
                    if let Some(last) = before_cursor.split_whitespace().last() {
                        if let Some(path_prefix) = last.strip_prefix('@') {
                            return CompletionContext::FileReference(path_prefix.to_string());
                        }
                        if last.contains('/') || last.contains('.') {
                            return CompletionContext::Path(last.to_string());
                        }
                    }
                }
                if self
                    .commands
                    .iter()
                    .any(|cmd| cmd.contains(' ') && cmd.starts_with(before_cursor))
                {
                    return CompletionContext::Command(before_cursor.to_string());
                }
                return CompletionContext::None;
            }
        }

        // Check if the last word starts with @ (file reference)
        let words: Vec<&str> = before_cursor.split_whitespace().collect();
        if let Some(last) = words.last() {
            if let Some(path_prefix) = last.strip_prefix('@') {
                return CompletionContext::FileReference(path_prefix.to_string());
            }

            // If the last word looks like a tool name prefix
            if last.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return CompletionContext::Tool(last.to_string());
            }

            // If it looks like a path
            if last.contains('/') || last.contains('.') {
                return CompletionContext::Path(last.to_string());
            }
        }

        CompletionContext::None
    }

    /// Complete file references (@ prefix paths)
    fn complete_file_refs_with_span(
        &self,
        prefix: &str,
        span_start: usize,
        span_end: usize,
    ) -> Vec<Suggestion> {
        // Reuse path completion but prepend @ to results
        let path_suggestions = self.complete_paths_with_span(prefix, span_start, span_end);
        path_suggestions
            .into_iter()
            .map(|mut s| {
                s.value = format!("@{}", s.value);
                s.description = Some(
                    s.description
                        .map(|d| format!("Include {}", d.to_lowercase()))
                        .unwrap_or_else(|| "Include file".to_string()),
                );
                s
            })
            .collect()
    }
}

/// What type of completion is being requested
enum CompletionContext {
    Command(String),
    Tool(String),
    Path(String),
    /// @file reference completion
    FileReference(String),
    None,
}

impl Completer for SelfwareCompleter {
    fn complete(&mut self, line: &str, pos: usize) -> Vec<Suggestion> {
        let before_cursor = &line[..pos];

        let word_start = before_cursor
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);

        match self.detect_context(line, pos) {
            CompletionContext::Command(prefix) => self.complete_commands_with_span(&prefix, 0, pos),
            CompletionContext::Tool(prefix) => {
                // Tool completion starts at the beginning of the current word
                let tool_suggestions = self.complete_tools_with_span(&prefix, word_start, pos);
                if !tool_suggestions.is_empty() {
                    tool_suggestions
                } else if word_start == 0 {
                    self.complete_commands_with_span(&prefix, word_start, pos)
                } else {
                    Vec::new()
                }
            }
            CompletionContext::Path(prefix) => {
                // Path completion starts at the beginning of the path
                self.complete_paths_with_span(&prefix, word_start, pos)
            }
            CompletionContext::FileReference(prefix) => {
                // @ file reference: span starts at the @ character
                self.complete_file_refs_with_span(&prefix, word_start, pos)
            }
            CompletionContext::None => {
                // If empty or very short, show commands but with correct span
                if before_cursor.is_empty() || before_cursor.len() < 2 {
                    self.complete_commands_with_span("/", 0, pos)
                } else {
                    Vec::new()
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/input/completer/completer_test.rs"]
mod tests;
