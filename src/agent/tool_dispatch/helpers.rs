use std::hash::{Hash, Hasher};

use serde_json::Value;
use tracing::warn;

use crate::agent::Agent;

/// Classification of tool execution failures for better recovery suggestions.
///
/// Each variant represents a category of error that the agent can use to
/// adapt its strategy and provide contextual recovery hints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolErrorKind {
    /// Safety/blocked operations (e.g., attempting to modify protected files)
    SafetyViolation,
    /// Missing files or resources
    ResourceNotFound,
    /// Permission denied errors
    PermissionDenied,
    /// Invalid arguments, parse errors, or JSON issues
    ArgumentError,
    /// Timeout errors
    Timeout,
    /// Generic execution errors (fallback)
    ExecutionError,
}

impl ToolErrorKind {
    /// Classify an error message into a ToolErrorKind.
    ///
    /// Uses keyword heuristics to categorize error messages.
    pub fn classify(error: &str) -> Self {
        let error_lower = error.to_lowercase();
        if (error_lower.contains("tool '") && error_lower.contains("does not exist"))
            || error_lower.contains("unknown tool")
        {
            Self::ArgumentError
        } else if error_lower.contains("safety") || error_lower.contains("blocked") {
            Self::SafetyViolation
        } else if error_lower.contains("not found") || error_lower.contains("no such file") {
            Self::ResourceNotFound
        } else if error_lower.contains("permission")
            || error_lower.contains("denied")
            || error_lower.contains("not permitted")
        {
            Self::PermissionDenied
        } else if error_lower.contains("parse")
            || error_lower.contains("json")
            || error_lower.contains("invalid")
        {
            Self::ArgumentError
        } else if error_lower.contains("timeout") || error_lower.contains("timed out") {
            Self::Timeout
        } else {
            Self::ExecutionError
        }
    }

    /// Get a human-readable name for this error kind.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SafetyViolation => "SAFETY_VIOLATION",
            Self::ResourceNotFound => "RESOURCE_NOT_FOUND",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::ArgumentError => "ARGUMENT_ERROR",
            Self::Timeout => "TIMEOUT",
            Self::ExecutionError => "EXECUTION_ERROR",
        }
    }

    /// Get a recovery hint specific to this error kind.
    ///
    /// The hint guides the agent toward appropriate corrective actions.
    pub fn recovery_hint(&self) -> &'static str {
        match self {
            Self::SafetyViolation => {
                "Try a different approach that doesn't modify protected files."
            }
            Self::ResourceNotFound => "Check the path exists or create the resource first.",
            Self::PermissionDenied => "Use sudo or check file permissions before retrying.",
            Self::ArgumentError => "Review the tool schema and fix the arguments.",
            Self::Timeout => "Consider breaking the task into smaller steps.",
            Self::ExecutionError => "Review the error and adjust your approach.",
        }
    }
}

pub(crate) fn truncate_chars(s: &str, max_chars: usize) -> String {
    let collected: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        format!("{}...", collected)
    } else {
        collected
    }
}

/// Like [`truncate_chars`] but keeps the TAIL: error messages put the
/// actionable part (missing field, line/column, blocked pattern) at the end,
/// so when the retry-suppression preview must be shortened the head is cut,
/// not the tail.
pub(crate) fn truncate_chars_tail(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let tail: String = s.chars().skip(total - max_chars).collect();
    format!("...{}", tail)
}

/// Human-readable failure category for the retry-suppression message. The
/// 4-model harness study found "change X before retrying" without a named
/// failure class left models guessing WHAT to change.
pub(crate) fn failure_category(failure_kind: &str) -> &'static str {
    match failure_kind {
        "validation" => "schema validation",
        "parsing" => "argument parse",
        "safety" => "safety check",
        "task_policy" | "operator_denied" => "policy refusal",
        "progress_guard" => "progress guard",
        _ => "execution error",
    }
}

/// Field names a schema-validation error reports as missing, in either
/// serde's "missing field `x`" form or this crate's validator form
/// "missing required field(s): a, b" (src/tools/mod.rs).
pub(crate) fn missing_fields_in_error(error: &str) -> Vec<String> {
    const SERDE_MARKER: &str = "missing field `";
    const VALIDATOR_MARKER: &str = "missing required field(s): ";
    let mut fields = Vec::new();
    let mut rest = error;
    while let Some(pos) = rest.find(SERDE_MARKER) {
        let after = &rest[pos + SERDE_MARKER.len()..];
        if let Some(end) = after.find('`') {
            fields.push(format!("`{}`", &after[..end]));
        }
        rest = after;
    }
    if let Some(pos) = error.find(VALIDATOR_MARKER) {
        let after = &error[pos + VALIDATOR_MARKER.len()..];
        let list: String = after
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ',' | ' '))
            .collect();
        for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            fields.push(format!("`{}`", name));
        }
    }
    fields
}

/// serde_json's "at line N column M" tail, when present — the position where
/// the argument parser stopped, which is where the model should look first.
pub(crate) fn parse_error_position(error: &str) -> Option<String> {
    let pos = error.rfind(" at line ")?;
    let tail = error[pos + 1..].trim_end_matches(['.', '\n', '\r', ' ']);
    tail.starts_with("line ").then(|| tail.to_string())
}

pub(crate) fn canonicalize_tool_args(args_str: &str) -> String {
    serde_json::from_str::<serde_json::Value>(args_str)
        .and_then(|value| serde_json::to_string(&value))
        .unwrap_or_else(|_| args_str.to_string())
}

pub(crate) fn hash_tool_args(args_str: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    canonicalize_tool_args(args_str).hash(&mut hasher);
    hasher.finish()
}

/// Char budget for file content injected into the escalation directive when
/// file_edit keeps failing. The whole file used to be embedded verbatim,
/// bloating the message history without bound on large targets.
pub(crate) const ESCALATION_CONTENT_CHAR_BUDGET: usize = 24_000;

/// Only a confirmed-absent file keeps a failed file_read retry suppressed.
/// Stat errors (permissions, transient I/O) allow the retry so the real
/// error surfaces instead of masquerading as "file does not exist".
pub(crate) fn file_read_retry_stays_suppressed(exists: &std::io::Result<bool>) -> bool {
    match exists {
        Ok(exists) => !exists,
        Err(e) => {
            warn!("file_read retry-suppression: stat failed ({e}); allowing retry to surface the real error");
            false
        }
    }
}

/// Consecutive failed install attempts before the dependency firewall blocks
/// further installs and forces a strategy pivot.
pub(crate) const DEPENDENCY_SPIRAL_LIMIT: usize = 3;

/// Cheap workspace fingerprint for the stagnation detector: fold
/// (path, mtime-secs, size) over a bounded walk. Stat-only — no content
/// reads. Returns None on walk errors (fail-open: caller treats as changed).
pub(crate) fn workspace_fingerprint(root: &std::path::Path) -> Option<u64> {
    const SKIP: &[&str] = &[
        ".git",
        "target",
        "node_modules",
        "dist",
        "build",
        ".venv",
        "__pycache__",
    ];
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut seen = 0usize;
    for entry in walkdir::WalkDir::new(root)
        .max_depth(4)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            crate::evolve::graph::retain_repository_entry(e)
                && (e.depth() == 0
                    || !e.file_type().is_dir()
                    || !SKIP.contains(&e.file_name().to_string_lossy().as_ref()))
        })
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() || entry.path_is_symlink() {
            continue;
        }
        if seen >= 2000 {
            break;
        }
        seen += 1;
        entry.path().to_string_lossy().hash(&mut hasher);
        let meta = entry.metadata().ok()?;
        meta.len().hash(&mut hasher);
        if let Ok(t) = meta.modified() {
            t.duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .hash(&mut hasher);
        }
    }
    Some(hasher.finish())
}

/// Identical normalized shell commands allowed before the repeated-probe
/// pivot blocks the next one (loop 12). The (LIMIT+1)th — 6th — identical
/// probe is blocked once with a change-strategy directive.
pub(crate) const REPEATED_PROBE_LIMIT: usize = 5;

/// Bound on distinct normalized probe commands tracked per task (loop 12).
/// Past the cap, new commands are simply not tracked (fail-open).
pub(crate) const TRACKED_PROBE_COMMAND_LIMIT: usize = 64;

/// Normalize a shell command for repeated-probe detection (loop 12):
/// lowercase, collapse whitespace runs to a single space, and collapse each
/// digit run to a single `#`. Heredoc probe variants that differ only in
/// embedded numbers or indentation (`python3 - <<'PYEOF' ... print(1)` vs
/// `print(2)`) hash to the same command — the established normalization
/// approach of `normalize_no_action_content`, plus digit collapsing.
pub(crate) fn normalize_probe_command(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut last_was_space = true; // trims leading whitespace
    let mut last_was_digit = false;
    for ch in command.chars().flat_map(|c| c.to_lowercase()) {
        if ch.is_whitespace() {
            if !last_was_space {
                out.push(' ');
            }
            last_was_space = true;
            last_was_digit = false;
        } else if ch.is_ascii_digit() {
            if !last_was_digit {
                out.push('#');
            }
            last_was_digit = true;
            last_was_space = false;
        } else {
            out.push(ch);
            last_was_space = false;
            last_was_digit = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// True for dependency-installation shell commands (`pip install`, `apt-get
/// install`, `npm install`, `cargo add`, `go get`, …). Token-exact: `pip list`
/// and `apt list --installed` are diagnostics, not installs. The dependency
/// firewall counts consecutive failures of these commands.
pub(crate) fn is_dependency_install_command(command: &str) -> bool {
    let lower = command.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|t| !t.is_empty())
        .collect();
    let has_installer = tokens.iter().any(|t| {
        matches!(
            *t,
            "pip"
                | "pip3"
                | "pipx"
                | "uv"
                | "npm"
                | "pnpm"
                | "yarn"
                | "apt"
                | "apt-get"
                | "conda"
                | "gem"
                | "cargo"
                | "go"
        )
    });
    let has_verb = tokens
        .iter()
        .any(|t| matches!(*t, "install" | "add" | "get"));
    has_installer && has_verb
}

pub(crate) fn extract_backticked_tool_names(text: &str) -> Vec<String> {
    let mut tools = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find('`') {
        let after_start = &rest[start + 1..];
        let Some(end) = after_start.find('`') else {
            break;
        };
        let candidate = after_start[..end].trim();
        if !candidate.is_empty()
            && candidate
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
        {
            tools.push(candidate.to_string());
        }
        rest = &after_start[end + 1..];
    }

    tools
}

pub(crate) fn extract_explicit_allowed_tools(
    task_context: &str,
) -> Option<std::collections::BTreeSet<String>> {
    let mut allowed = std::collections::BTreeSet::new();
    let mut collecting = false;

    for line in task_context.lines() {
        let trimmed = line.trim();
        let lower = trimmed.to_lowercase();

        if !collecting
            && (lower.contains("use only these concrete tools")
                || lower.contains("use only these tools")
                || lower.contains("use only the following tools")
                || lower.contains("allowed tools"))
        {
            collecting = true;
            allowed.extend(extract_backticked_tool_names(trimmed));
            continue;
        }

        if !collecting {
            continue;
        }

        if trimmed.is_empty() {
            if !allowed.is_empty() {
                break;
            }
            continue;
        }

        let names = extract_backticked_tool_names(trimmed);
        let is_bullet = trimmed.starts_with('-')
            || trimmed.starts_with('*')
            || trimmed.chars().next().is_some_and(|ch| ch.is_ascii_digit());

        if names.is_empty() {
            if !allowed.is_empty() && !is_bullet {
                break;
            }
            continue;
        }

        if !is_bullet {
            if !allowed.is_empty() {
                break;
            }
            continue;
        }

        allowed.extend(names);
    }

    (!allowed.is_empty()).then_some(allowed)
}

pub(crate) fn extract_explicit_requested_tools<'a, I>(
    task_context: &str,
    tool_names: I,
) -> std::collections::BTreeSet<String>
where
    I: IntoIterator<Item = &'a str>,
{
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    static CACHE: LazyLock<Mutex<HashMap<String, Vec<regex::Regex>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    let mut required = std::collections::BTreeSet::new();
    let mut tool_names_seen = std::collections::BTreeSet::new();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());

    for tool_name in tool_names {
        tool_names_seen.insert(tool_name);
        let regexes = cache.entry(tool_name.to_string()).or_insert_with(|| {
            let escaped = regex::escape(tool_name);
            let patterns = [
                format!(
                    r"(?i)\b(?:use|call|invoke|run)\s+(?:the\s+)?`?{}`?(?:\s+tool)?\b",
                    escaped
                ),
                format!(r"(?i)\busing\s+`?{}`?(?:\s+tool)?\b", escaped),
                format!(
                    r"(?i)\b(?:use|call|invoke|run|using)\s+(?:the\s+)?(?:`?[a-z0-9_]+`?(?:\s+tool)?\s*(?:,\s*(?:and\s+)?|\s+and\s+|\s+then\s+))+`?{}`?(?:\s+tool)?\b",
                    escaped
                ),
            ];
            patterns
                .iter()
                .filter_map(|pattern| regex::Regex::new(pattern).ok())
                .collect()
        });

        if regexes.iter().any(|re| re.is_match(task_context)) {
            required.insert(tool_name.to_string());
        }
    }
    drop(cache);

    let disallowed = extract_explicit_disallowed_tools(task_context);
    if let Some(contract) = ExplicitEditContract::from_task(task_context) {
        if tool_names_seen.contains(contract.required_tool.as_str()) {
            required.insert(contract.required_tool);
        }
    }
    required.retain(|tool_name| !disallowed.contains(tool_name));

    required
}

pub(crate) fn contains_word_token(haystack_lower: &str, token_lower: &str) -> bool {
    for (idx, _) in haystack_lower.match_indices(token_lower) {
        let before_ok = idx == 0
            || !haystack_lower.as_bytes()[idx - 1].is_ascii_alphanumeric()
                && haystack_lower.as_bytes()[idx - 1] != b'_';
        let end = idx + token_lower.len();
        let after_ok = end >= haystack_lower.len()
            || !haystack_lower.as_bytes()[end].is_ascii_alphanumeric()
                && haystack_lower.as_bytes()[end] != b'_';
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

pub(crate) fn split_sentence_clauses(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        let is_boundary = matches!(ch, ';' | '\n' | '!' | '?')
            || (ch == '.' && bytes.get(next).is_none_or(u8::is_ascii_whitespace));
        if is_boundary {
            let slice = text[start..idx].trim();
            if !slice.is_empty() {
                out.push(slice);
            }
            start = next;
        }
    }
    if start < text.len() {
        let tail = text[start..].trim();
        if !tail.is_empty() {
            out.push(tail);
        }
    }
    out
}

pub(crate) fn extract_explicit_disallowed_tools(
    task_context: &str,
) -> std::collections::BTreeSet<String> {
    const KNOWN_INLINE_TOOLS: &[&str] = &[
        "file_write",
        "file_edit",
        "file_delete",
        "file_multi_edit",
        "file_fim_edit",
        "patch_apply",
        "shell_exec",
        "pty_shell",
        "tool_search",
        "git_commit",
    ];
    const DENIAL_MARKERS: &[&str] = &[
        "never call",
        "do not use",
        "don't use",
        "never use",
        "do not call",
        "don't call",
        "do not run",
        "don't run",
        "never run",
        "without shell",
        "no shell",
        "avoid ",
    ];
    let mut disallowed = std::collections::BTreeSet::new();

    for line in task_context.lines() {
        for clause in split_sentence_clauses(line) {
            let lower = clause.to_lowercase();
            let earliest_denial = DENIAL_MARKERS.iter().filter_map(|m| lower.find(m)).min();
            if let Some(denial_pos) = earliest_denial {
                let tail_raw = &clause[denial_pos..];
                let tail_lower = &lower[denial_pos..];
                disallowed.extend(extract_backticked_tool_names(tail_raw));
                for &known in KNOWN_INLINE_TOOLS {
                    if contains_word_token(tail_lower, known) {
                        disallowed.insert(known.to_string());
                    }
                }

                if tail_lower.contains("shell") {
                    disallowed.insert("shell_exec".to_string());
                    disallowed.insert("pty_shell".to_string());
                }
            }
        }
    }

    if let Some(contract) = ExplicitEditContract::from_task(task_context) {
        if contract.forbid_full_rewrite {
            for tool in contract.forbidden_tools {
                disallowed.insert(tool);
            }
        }
    }

    disallowed
}

/// Surgical-edit tool & byte-preservation contract extracted from a user prompt (`P0.2`).
///
/// Activated when a prompt explicitly requests `file_edit` (without also offering
/// `file_write`) or forbids full-file rewrites (`"Do not rewrite the file"`,
/// `"Do not use file_write"`, `"Without overwriting"`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExplicitEditContract {
    pub required_tool: String,
    pub forbidden_tools: Vec<String>,
    pub forbid_full_rewrite: bool,
    pub target_files: Vec<String>,
    pub expected_replacement: Option<(String, String)>,
}

/// Typed violation reason when an [`ExplicitEditContract`] is not satisfied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplicitEditContractMismatch {
    ForbiddenToolUsed { tool: String, required_tool: String },
    RequiredToolNotSucceeded { required_tool: String },
    TrailingNewlineDropped { path: String },
    SurroundingBytesCorrupted { path: String, detail: String },
    ReplacementMissing { path: String, expected: String },
}

impl ExplicitEditContractMismatch {
    pub fn describe(&self) -> String {
        match self {
            Self::ForbiddenToolUsed {
                tool,
                required_tool,
            } => format!(
                "task explicitly requires surgical editing via `{required_tool}` and forbids `{tool}`, \
                 but `{tool}` was used instead"
            ),
            Self::RequiredToolNotSucceeded { required_tool } => format!(
                "task explicitly requires `{required_tool}` to succeed, but no successful `{required_tool}` call was recorded"
            ),
            Self::TrailingNewlineDropped { path } => format!(
                "edited file `{path}` dropped its trailing newline (`\\n`) compared to the pre-edit snapshot"
            ),
            Self::SurroundingBytesCorrupted { path, detail } => format!(
                "edited file `{path}` corrupted or discarded surrounding file context ({detail})"
            ),
            Self::ReplacementMissing { path, expected } => format!(
                "edited file `{path}` does not contain the requested replacement `{expected}`"
            ),
        }
    }
}

impl std::fmt::Display for ExplicitEditContractMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

/// Satisfied evaluation state for an [`ExplicitEditContract`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplicitEditEvaluation {
    pub edited_paths: Vec<String>,
    pub post_edit_readback_satisfied: bool,
}

fn extract_prompt_target_files(task_context: &str) -> Vec<String> {
    const EXTS: &[&str] = &[
        ".py", ".rs", ".js", ".ts", ".tsx", ".jsx", ".go", ".c", ".cc", ".cpp", ".h", ".hpp",
        ".java", ".kt", ".swift", ".sh", ".toml", ".json", ".yaml", ".yml", ".md", ".txt", ".html",
        ".css", ".sql",
    ];
    let mut out = Vec::new();
    for raw in task_context.split_whitespace() {
        let cleaned = raw.trim_matches(|c: char| {
            matches!(
                c,
                ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '`'
            )
        });
        let cleaned = cleaned.trim_end_matches(['.', '!', '?']);
        if cleaned.is_empty() || cleaned.contains("://") {
            continue;
        }
        let lower = cleaned.to_ascii_lowercase();
        let has_ext = EXTS
            .iter()
            .any(|ext| lower.len() > ext.len() && lower.ends_with(ext));
        if has_ext && !out.iter().any(|existing| existing == cleaned) {
            out.push(cleaned.to_string());
        }
    }
    out
}

fn strip_wrapping_quotes_or_backticks(s: &str) -> &str {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('`') && t.ends_with('`'))
            || (t.starts_with('"') && t.ends_with('"'))
            || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn trim_trailing_location_clause(s: &str) -> &str {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    if let Some(idx) = lower.rfind(" in ") {
        let candidate_file = t[idx + 4..]
            .trim()
            .trim_end_matches(['.', ',', ';', '!', '?']);
        if !candidate_file.contains(' ')
            && (candidate_file.contains('.') || candidate_file.contains('/'))
        {
            return t[..idx].trim();
        }
    }
    t
}

fn extract_expected_replacement_pair(task_context: &str) -> Option<(String, String)> {
    for clause in split_sentence_clauses(task_context) {
        let trimmed = clause.trim();
        let lower = trimmed.to_ascii_lowercase();
        if let Some(rest_start) = lower
            .strip_prefix("change ")
            .map(|_| "change ".len())
            .or_else(|| lower.find(", change ").map(|pos| pos + ", change ".len()))
        {
            let body = &trimmed[rest_start..];
            let body_lower = body.to_ascii_lowercase();
            if let Some(to_idx) = body_lower.find(" to ") {
                let old_part = strip_wrapping_quotes_or_backticks(&body[..to_idx]);
                let new_raw = trim_trailing_location_clause(&body[to_idx + 4..]);
                let new_part = strip_wrapping_quotes_or_backticks(new_raw);
                if !old_part.is_empty()
                    && !new_part.is_empty()
                    && old_part != new_part
                    && old_part.len() <= 120
                    && new_part.len() <= 120
                {
                    return Some((old_part.to_string(), new_part.to_string()));
                }
            }
        }
        if let Some(rest_start) = lower
            .strip_prefix("replace ")
            .map(|_| "replace ".len())
            .or_else(|| lower.find(", replace ").map(|pos| pos + ", replace ".len()))
        {
            let body = &trimmed[rest_start..];
            let body_lower = body.to_ascii_lowercase();
            if let Some(with_idx) = body_lower.find(" with ") {
                let old_part = strip_wrapping_quotes_or_backticks(&body[..with_idx]);
                let new_raw = trim_trailing_location_clause(&body[with_idx + 6..]);
                let new_part = strip_wrapping_quotes_or_backticks(new_raw);
                if !old_part.is_empty()
                    && !new_part.is_empty()
                    && old_part != new_part
                    && old_part.len() <= 120
                    && new_part.len() <= 120
                {
                    return Some((old_part.to_string(), new_part.to_string()));
                }
            }
        }
    }
    None
}

impl ExplicitEditContract {
    pub fn from_task(task_context: &str) -> Option<Self> {
        let trimmed = task_context.trim();
        if trimmed.is_empty() {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        let forbid_full_rewrite = [
            "do not rewrite",
            "don't rewrite",
            "never rewrite",
            "without rewriting",
            "do not overwrite",
            "don't overwrite",
            "never overwrite",
            "without overwriting",
            "do not replace the whole file",
            "do not replace the entire file",
            "do not use file_write",
            "don't use file_write",
            "never use file_write",
            "do not use `file_write`",
            "don't use `file_write`",
            "never use `file_write`",
            "never call file_write",
            "never call `file_write`",
        ]
        .iter()
        .any(|marker| lower.contains(marker));

        let allows_either_write_or_edit = lower.contains("file_edit or file_write")
            || lower.contains("file_write or file_edit")
            || lower.contains("`file_edit` or `file_write`")
            || lower.contains("`file_write` or `file_edit`");

        let explicit_file_edit = !allows_either_write_or_edit
            && [
                "use file_edit",
                "use `file_edit`",
                "using file_edit",
                "using `file_edit`",
                "call file_edit",
                "call `file_edit`",
                "invoke file_edit",
                "invoke `file_edit`",
                "with file_edit",
                "with `file_edit`",
                "via file_edit",
                "via `file_edit`",
            ]
            .iter()
            .any(|marker| mention_is_unnegated(&lower, marker));

        if !forbid_full_rewrite && !explicit_file_edit {
            return None;
        }

        Some(Self {
            required_tool: "file_edit".to_string(),
            forbidden_tools: vec!["file_write".to_string()],
            forbid_full_rewrite,
            target_files: extract_prompt_target_files(trimmed),
            expected_replacement: extract_expected_replacement_pair(trimmed),
        })
    }

    fn matches_target_path(&self, candidate: &str) -> bool {
        if self.target_files.is_empty() {
            return true;
        }
        let norm_cand = candidate.replace('\\', "/");
        let cand_trimmed = norm_cand.trim_start_matches("./");
        let cand_base = cand_trimmed.rsplit('/').next().unwrap_or(cand_trimmed);
        self.target_files.iter().any(|target| {
            let norm_target = target.replace('\\', "/");
            let target_trimmed = norm_target.trim_start_matches("./");
            cand_trimmed == target_trimmed
                || cand_trimmed.ends_with(&format!("/{target_trimmed}"))
                || (!target_trimmed.contains('/') && cand_base == target_trimmed)
        })
    }

    /// Verify tool-call compliance, trailing-newline preservation, surrounding-byte
    /// integrity, and post-edit `file_read` readback for this contract.
    ///
    /// `file_snapshots` provides `(display_path, pre_edit_text, current_disk_bytes)`
    /// for every target/edited file.
    pub fn evaluate(
        &self,
        tool_calls: &[crate::session::checkpoint::ToolCallLog],
        file_snapshots: &[(String, Option<String>, Option<Vec<u8>>)],
    ) -> Result<ExplicitEditEvaluation, ExplicitEditContractMismatch> {
        // 1. Any forbidden tool (`file_write`) targeting a contracted file (whether it
        //    succeeded on disk or was substituted after/instead of `file_edit`) violates
        //    the surgical-edit contract unless it failed pre-execution AND a subsequent
        //    `file_edit` succeeded cleanly without any succeeding `file_write`.
        let mut last_succeeded_required_idx: Option<usize> = None;
        let mut last_forbidden_attempt_idx: Option<(usize, String, bool)> = None;
        let mut edited_paths: Vec<String> = Vec::new();

        for (idx, tc) in tool_calls.iter().enumerate() {
            let args: Value = serde_json::from_str(&tc.arguments).unwrap_or(Value::Null);
            let paths = written_paths_for_tool_call(&tc.tool_name, &args);
            let touches_contract = paths.is_empty()
                || paths
                    .iter()
                    .any(|p| self.matches_target_path(&p.to_string_lossy()));
            if !touches_contract {
                continue;
            }
            if self.forbidden_tools.iter().any(|f| f == &tc.tool_name) {
                if tc.success {
                    return Err(ExplicitEditContractMismatch::ForbiddenToolUsed {
                        tool: tc.tool_name.clone(),
                        required_tool: self.required_tool.clone(),
                    });
                }
                last_forbidden_attempt_idx = Some((idx, tc.tool_name.clone(), tc.success));
            }
            if tc.tool_name == self.required_tool && tc.success {
                last_succeeded_required_idx = Some(idx);
                for p in paths {
                    let p_str = p.to_string_lossy().replace('\\', "/");
                    let p_clean = p_str.trim_start_matches("./").to_string();
                    if !edited_paths.contains(&p_clean) {
                        edited_paths.push(p_clean);
                    }
                }
            }
        }

        let Some(last_edit_idx) = last_succeeded_required_idx else {
            if let Some((_, forbidden_tool, _)) = last_forbidden_attempt_idx {
                return Err(ExplicitEditContractMismatch::ForbiddenToolUsed {
                    tool: forbidden_tool,
                    required_tool: self.required_tool.clone(),
                });
            }
            return Err(ExplicitEditContractMismatch::RequiredToolNotSucceeded {
                required_tool: self.required_tool.clone(),
            });
        };

        if let Some((forbidden_idx, forbidden_tool, _)) = last_forbidden_attempt_idx {
            if forbidden_idx > last_edit_idx {
                return Err(ExplicitEditContractMismatch::ForbiddenToolUsed {
                    tool: forbidden_tool,
                    required_tool: self.required_tool.clone(),
                });
            }
        }

        // 2. Check byte-level trailing newline & surrounding-line integrity on disk.
        for (path, pre_text_opt, post_bytes_opt) in file_snapshots {
            let matches_target = !self.target_files.is_empty() && self.matches_target_path(path);
            let matches_edited = edited_paths.iter().any(|e| {
                let p_norm = path.replace('\\', "/");
                let p_clean = p_norm.trim_start_matches("./");
                p_clean == e
                    || p_clean.ends_with(&format!("/{e}"))
                    || e.ends_with(&format!("/{p_clean}"))
            });
            if !matches_target && !matches_edited {
                continue;
            }
            let Some(post_bytes) = post_bytes_opt.as_ref() else {
                return Err(ExplicitEditContractMismatch::SurroundingBytesCorrupted {
                    path: path.clone(),
                    detail: "target file missing or unreadable after edit".to_string(),
                });
            };
            let post_text = String::from_utf8_lossy(post_bytes);

            if let Some(pre_text) = pre_text_opt.as_deref() {
                if pre_text.ends_with('\n') && !post_bytes.ends_with(b"\n") {
                    return Err(ExplicitEditContractMismatch::TrailingNewlineDropped {
                        path: path.clone(),
                    });
                }

                // Surrounding non-target lines from pre_text (e.g. `def answer():`) must
                // survive a surgical replacement rather than being wiped out to `return 2\n`.
                let old_needle = self
                    .expected_replacement
                    .as_ref()
                    .map(|(old_s, _)| old_s.as_str());
                let pre_anchor_lines: Vec<&str> = pre_text
                    .lines()
                    .map(str::trim)
                    .filter(|line| {
                        !line.is_empty() && old_needle.is_none_or(|needle| !line.contains(needle))
                    })
                    .collect();
                if !pre_anchor_lines.is_empty() {
                    let post_trimmed_lines: Vec<&str> = post_text.lines().map(str::trim).collect();
                    let missing_anchors: Vec<&str> = pre_anchor_lines
                        .iter()
                        .copied()
                        .filter(|anchor| !post_trimmed_lines.contains(anchor))
                        .collect();
                    if old_needle.is_some() && !missing_anchors.is_empty() {
                        return Err(ExplicitEditContractMismatch::SurroundingBytesCorrupted {
                            path: path.clone(),
                            detail: format!(
                                "lost surrounding line(s): {}",
                                missing_anchors
                                    .into_iter()
                                    .take(3)
                                    .collect::<Vec<_>>()
                                    .join(" | ")
                            ),
                        });
                    } else if old_needle.is_none()
                        && pre_anchor_lines.len() >= 2
                        && missing_anchors.len() == pre_anchor_lines.len()
                    {
                        return Err(ExplicitEditContractMismatch::SurroundingBytesCorrupted {
                            path: path.clone(),
                            detail: "all pre-existing lines were overwritten".to_string(),
                        });
                    }
                }
            }

            if let Some((_, expected_new)) = &self.expected_replacement {
                if !post_text.contains(expected_new.as_str()) {
                    return Err(ExplicitEditContractMismatch::ReplacementMissing {
                        path: path.clone(),
                        expected: expected_new.clone(),
                    });
                }
            }
        }

        // 3. Check whether a post-edit `file_read` verified every edited path after `last_edit_idx`.
        let check_paths: Vec<String> = if !edited_paths.is_empty() {
            edited_paths.clone()
        } else {
            self.target_files.clone()
        };
        let post_edit_readback_satisfied = !check_paths.is_empty()
            && check_paths.iter().all(|target| {
                let target_norm = target.replace('\\', "/");
                let target_clean = target_norm.trim_start_matches("./");
                let target_base = target_clean.rsplit('/').next().unwrap_or(target_clean);
                let mut snapshot_found_for_target = false;
                let expected_post_text = file_snapshots.iter().find_map(|(p, _, post_opt)| {
                    let pn = p.replace('\\', "/");
                    let pc = pn.trim_start_matches("./");
                    let pb = pc.rsplit('/').next().unwrap_or(pc);
                    let matched = pc == target_clean
                        || pc.ends_with(&format!("/{target_clean}"))
                        || target_clean.ends_with(&format!("/{pc}"))
                        || (!target_clean.contains('/') && pb == target_base);
                    if !matched {
                        return None;
                    }
                    snapshot_found_for_target = true;
                    post_opt
                        .as_ref()
                        .and_then(|bytes| std::str::from_utf8(bytes).ok())
                        .map(str::to_string)
                });
                if snapshot_found_for_target && expected_post_text.is_none() {
                    return false;
                }
                tool_calls[last_edit_idx + 1..].iter().any(|tc| {
                    if !tc.success || tc.tool_name != "file_read" {
                        return false;
                    }
                    let Some(raw_res) = tc.result.as_deref() else {
                        return false;
                    };
                    let Some((parsed_path, is_whole, read_content)) =
                        crate::agent::task_runner::parse_verified_file_read_payload(
                            raw_res,
                            Some(&tc.arguments),
                        )
                    else {
                        return false;
                    };
                    if !is_whole {
                        return false;
                    }
                    let args: Value = serde_json::from_str(&tc.arguments).unwrap_or(Value::Null);
                    let path_matches = args
                        .get("path")
                        .and_then(Value::as_str)
                        .or(parsed_path.as_deref())
                        .is_some_and(|read_p| {
                            let rn = read_p.replace('\\', "/");
                            let rc = rn.trim_start_matches("./");
                            let rb = rc.rsplit('/').next().unwrap_or(rc);
                            rc == target_clean
                                || rc.ends_with(&format!("/{target_clean}"))
                                || target_clean.ends_with(&format!("/{rc}"))
                                || (!target_clean.contains('/') && rb == target_base)
                        });
                    if !path_matches {
                        return false;
                    }
                    match expected_post_text.as_deref() {
                        Some(exp) => {
                            crate::agent::task_runner::evaluate_output_contract(&read_content, exp)
                                .exact_bytes_match
                                || crate::agent::task_runner::evaluate_output_contract(
                                    read_content.trim_end_matches(['\r', '\n']),
                                    exp.trim_end_matches(['\r', '\n']),
                                )
                                .exact_bytes_match
                        }
                        None => true,
                    }
                })
            });

        Ok(ExplicitEditEvaluation {
            edited_paths,
            post_edit_readback_satisfied,
        })
    }
}

pub(crate) fn mention_is_unnegated(lower: &str, needle: &str) -> bool {
    const NEGATORS: &[&str] = &["not ", "n't ", "never ", "without ", "avoid ", "no "];
    let mut start = 0;
    while let Some(pos) = lower[start..].find(needle) {
        let abs = start + pos;
        let prefix = &lower[..abs];
        let win_start = prefix
            .char_indices()
            .rev()
            .take(16)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0);
        let window = &prefix[win_start..];
        if !NEGATORS.iter().any(|n| window.contains(n)) {
            return true;
        }
        start = abs + needle.len().max(1);
    }
    false
}

fn is_question_without_edit_imperative(lower: &str) -> bool {
    let trimmed = lower.trim();
    let is_q = trimmed.ends_with('?')
        || [
            "how to ",
            "how do ",
            "how does ",
            "how can ",
            "where is ",
            "where are ",
            "can you ",
            "could you ",
            "what is ",
            "what are ",
            "why is ",
            "why does ",
            "is there ",
            "are there ",
            "which ",
        ]
        .iter()
        .any(|p| trimmed.starts_with(p));

    if !is_q {
        return false;
    }

    let edit_imperatives = [
        "fix ",
        "implement ",
        "refactor ",
        "rename ",
        "modify ",
        "delete ",
        "remove ",
        "edit ",
        "write ",
        "create ",
        "update ",
        "add ",
    ];

    if edit_imperatives
        .iter()
        .any(|verb| trimmed.starts_with(verb))
    {
        return false;
    }

    let mut after_polite = trimmed;
    if let Some(rest) = after_polite.strip_prefix("can you ") {
        after_polite = rest.trim_start();
    } else if let Some(rest) = after_polite.strip_prefix("could you ") {
        after_polite = rest.trim_start();
    }
    if let Some(rest) = after_polite.strip_prefix("please ") {
        after_polite = rest.trim_start();
    }

    !edit_imperatives
        .iter()
        .any(|verb| after_polite.starts_with(verb))
}

/// Mask file-path tokens (both POSIX `/` and Windows `\` paths, as well as common
/// file extensions) to `"file"` so substrings inside filenames (`fixture.txt`,
/// `C:\temp\write_bench\bench.txt`, `edited.py`) never masquerade as mutation verbs.
pub(crate) fn mask_filepath_tokens_in_prompt(text: &str) -> String {
    const EXTENSIONS: &[&str] = &[
        ".txt", ".rs", ".py", ".md", ".toml", ".json", ".yaml", ".yml", ".js", ".ts", ".tsx",
        ".jsx", ".go", ".c", ".h", ".cpp", ".hpp", ".java", ".kt", ".swift", ".sh", ".html",
        ".css", ".lean", ".sql", ".xml", ".lock", ".ini", ".cfg", ".csv", ".log",
    ];
    text.split_whitespace()
        .map(|raw| {
            let trimmed = raw.trim_matches(|c: char| {
                matches!(
                    c,
                    ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '`'
                )
            });
            let without_end_punct = trimmed.trim_end_matches(['.', '!', '?']);
            let lower = without_end_punct.to_ascii_lowercase();
            let is_file_token = without_end_punct.contains('/')
                || without_end_punct.contains('\\')
                || EXTENSIONS
                    .iter()
                    .any(|ext| lower.len() > ext.len() && lower.ends_with(ext));
            if is_file_token {
                "file"
            } else {
                raw
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn edit_mention_is_mutation_verb(masked_lower: &str) -> bool {
    const NEGATORS: &[&str] = &["not ", "n't ", "never ", "without ", "avoid ", "no "];
    const NOUN_PRECEDERS: &[&str] = &[
        "after the ",
        "before the ",
        "since the ",
        "from the ",
        "during the ",
        "previous ",
        "earlier ",
        "prior ",
        "rejected ",
    ];
    let mut start = 0;
    while let Some(pos) = masked_lower[start..].find("edit") {
        let abs = start + pos;
        let prefix = &masked_lower[..abs];
        let win_start = prefix
            .char_indices()
            .rev()
            .take(18)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0);
        let window = &prefix[win_start..];
        let negated = NEGATORS.iter().any(|n| window.contains(n));
        let is_past_edit_noun = NOUN_PRECEDERS.iter().any(|p| prefix.ends_with(p));
        if !negated && !is_past_edit_noun {
            return true;
        }
        start = abs + "edit".len();
    }
    false
}

fn change_or_replace_is_mutation_imperative(masked_lower: &str) -> bool {
    for clause in masked_lower.split(['.', ';', '\n', '!', '?']) {
        let c = clause.trim();
        if c.is_empty() {
            continue;
        }
        let mut stripped = c;
        for polite in ["can you ", "could you ", "please "] {
            if let Some(rest) = stripped.strip_prefix(polite) {
                stripped = rest.trim_start();
            }
        }
        if stripped.starts_with("replace ")
            || stripped.contains(", replace ")
            || (contains_word_token(c, "replace")
                && mention_is_unnegated(c, "replace ")
                && c.contains(" with "))
        {
            return true;
        }
        if stripped.starts_with("change ")
            || stripped.contains(", change ")
            || (contains_word_token(c, "change")
                && mention_is_unnegated(c, "change ")
                && !c.contains("concrete change")
                && !c.contains("one change")
                && !c.contains("any change")
                && !c.contains("no change")
                && c.contains(" to "))
        {
            return true;
        }
    }
    false
}

/// True when `task_context` asks to read/open/inspect file(s) and reply with
/// their contents/text/value (or stop upon checking a condition) without
/// requesting any file mutation (`P0.2`).
///
/// Here `"return"` is an English reply verb (`"Read bench.txt and return only its contents."`,
/// `"Read the bench file and return only its text."`), NOT a code-edit phrase
/// (`"Change return 1 to return 2"`).
pub(crate) fn task_is_read_only_inspection(task_context: &str) -> bool {
    let trimmed = task_context.trim();
    if trimmed.is_empty() || task_requires_mutation(trimmed) {
        return false;
    }
    let masked = mask_filepath_tokens_in_prompt(trimmed).to_ascii_lowercase();
    let mut lead = masked.trim();
    for prefix in [
        "please ",
        "can you ",
        "could you ",
        "after the edit, ",
        "after editing, ",
    ] {
        if let Some(rest) = lead.strip_prefix(prefix) {
            lead = rest.trim_start();
        }
    }
    let starts_with_read = [
        "read ",
        "open ",
        "cat ",
        "show ",
        "display ",
        "inspect ",
        "print the contents of ",
        "print the text of ",
        "get the contents of ",
    ]
    .iter()
    .any(|p| lead.starts_with(p));
    let read_and_return = contains_word_token(&masked, "read")
        && [
            "return only",
            "return its",
            "return the",
            "reply with",
            "respond with",
            "output only",
            "print only",
            "and stop if",
        ]
        .iter()
        .any(|phrase| masked.contains(phrase));
    starts_with_read || read_and_return
}

/// True when `task_context` asks for a direct/exact file-read or raw-value reply
/// (e.g. `"Read bench.txt and return only its contents."`, `"Read notes.txt."`)
/// rather than a cited code-review/report deliverable.
pub(crate) fn task_requests_raw_read_output(task_context: &str) -> bool {
    if !task_is_read_only_inspection(task_context) {
        return false;
    }
    if crate::agent::task_policy::task_requests_citations(task_context) {
        return false;
    }
    let masked = mask_filepath_tokens_in_prompt(task_context).to_ascii_lowercase();
    !contains_word_token(&masked, "report")
        && !contains_word_token(&masked, "review")
        && !contains_word_token(&masked, "audit")
}

pub fn task_requires_mutation(task_context: &str) -> bool {
    if ExplicitEditContract::from_task(task_context).is_some() {
        return true;
    }
    let lower = task_context.to_lowercase();
    let masked_lower = mask_filepath_tokens_in_prompt(task_context).to_lowercase();
    let prose_command = [
        "explain ",
        "summarize ",
        "describe ",
        "analyze ",
        "list the ",
        "what is ",
        "how does ",
        "how do ",
    ]
    .iter()
    .any(|p| masked_lower.starts_with(p));
    let names_code_artifact = [
        "function",
        "struct",
        "impl ",
        ".rs",
        "generator",
        "parser",
        "endpoint",
        "the code",
    ]
    .iter()
    .any(|c| lower.contains(c));
    let prose_output = (masked_lower.contains("a summary")
        || masked_lower.contains("a report")
        || masked_lower.contains("an explanation")
        || masked_lower.contains("an analysis")
        || masked_lower.contains("a write-up")
        || masked_lower.contains("a writeup"))
        && !names_code_artifact;
    let is_review_deliverable = masked_lower.contains("code review")
        || masked_lower.contains("review the code")
        || masked_lower.contains("review this code")
        || lower.contains("review src/")
        || masked_lower.contains("audit the")
        || (masked_lower.contains("review") && masked_lower.contains("line reference"))
        || prose_command
        || prose_output;
    let has_edit_verb = [
        "fix ",
        "implement ",
        "refactor ",
        "rename ",
        "delete ",
        "modify ",
        "edit the",
    ]
    .iter()
    .any(|v| masked_lower.contains(v));
    if is_review_deliverable && !has_edit_verb {
        return false;
    }
    if is_question_without_edit_imperative(&masked_lower) {
        return false;
    }
    [
        "fix",
        "implement",
        "modify",
        "update",
        "write",
        "create",
        "refactor",
        "rename",
        "delete",
        "remove",
        "make tests pass",
        "tests pass",
        "turn green",
        "until green",
        "add at least",
        "add ",
    ]
    .iter()
    .any(|needle| mention_is_unnegated(&masked_lower, needle))
        || edit_mention_is_mutation_verb(&masked_lower)
        || make_is_mutation_imperative(&masked_lower)
        || change_or_replace_is_mutation_imperative(&masked_lower)
}

pub(crate) fn make_is_mutation_imperative(lower: &str) -> bool {
    const NEGATORS: &[&str] = &["not ", "n't ", "never ", "without ", "avoid ", "no "];
    let mut start = 0;
    while let Some(pos) = lower[start..].find("make ") {
        let abs = start + pos;
        let prefix = &lower[..abs];
        let win_start = prefix
            .char_indices()
            .rev()
            .take(16)
            .last()
            .map(|(i, _)| i)
            .unwrap_or(0);
        let negated = NEGATORS.iter().any(|n| prefix[win_start..].contains(n));
        let after = lower[abs + "make ".len()..].trim_start();
        if !negated && !after.starts_with("sure") && !after.starts_with("certain") {
            return true;
        }
        start = abs + "make ".len();
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfirmDecision {
    ExecuteOnce,
    AlwaysAllow,
    /// `p`: allow the offered `shell_exec` rule (prefix or exact command)
    /// for the session. Only meaningful when the prompt offered one; the
    /// prompt treats it as a skip otherwise.
    AllowShellRule,
    EnableYolo,
    /// `v`: page the full diff, then ask again. Never an approval.
    ViewFullDiff,
    Skip,
}

pub(crate) fn parse_confirm_response(response: &str) -> ConfirmDecision {
    match response.trim().to_lowercase().as_str() {
        "y" | "yes" => ConfirmDecision::ExecuteOnce,
        "a" | "always" => ConfirmDecision::AlwaysAllow,
        "p" | "prefix" => ConfirmDecision::AllowShellRule,
        "yolo" => ConfirmDecision::EnableYolo,
        "v" | "view" => ConfirmDecision::ViewFullDiff,
        _ => ConfirmDecision::Skip,
    }
}

/// What the CLI prompt does with one answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConfirmStep {
    /// Show the full diff, then ask the same question again.
    ShowFullDiff,
    /// Act on the decision (it may still be a skip).
    Decide(ConfirmDecision),
}

/// `v` re-prompts after showing the full diff when the prompt offered it;
/// an un-offered `v` is a skip like any unknown answer (fail closed). `v`
/// is never an approval.
pub(crate) fn confirm_step(decision: ConfirmDecision, full_diff_offered: bool) -> ConfirmStep {
    match decision {
        ConfirmDecision::ViewFullDiff if full_diff_offered => ConfirmStep::ShowFullDiff,
        ConfirmDecision::ViewFullDiff => ConfirmStep::Decide(ConfirmDecision::Skip),
        other => ConfirmStep::Decide(other),
    }
}

/// The CLI confirmation question: only the answers this prompt offers.
pub(crate) fn confirm_prompt_text(
    shell_rule: Option<&str>,
    standing_answers: bool,
    full_diff_offered: bool,
) -> String {
    let mut options = vec!["y = once".to_string()];
    if standing_answers {
        options.push("a = always allow this tool (session)".to_string());
        if let Some(rule) = shell_rule {
            options.push(format!("p = always allow {rule} (session)"));
        }
    }
    if full_diff_offered {
        options.push("v = view full diff".to_string());
    }
    options.push("N = skip".to_string());
    if standing_answers {
        options.push("type \"yolo\" to disable confirmations".to_string());
    }
    format!("Execute? [{}]: ", options.join(" / "))
}

/// The pager for the full diff: `$PAGER` (split like a shell would) when
/// set, otherwise `less -R` (keeps the diff colours).
pub(crate) fn pager_command(pager_env: Option<&str>) -> Vec<String> {
    pager_env
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .and_then(|p| shlex::split(p).filter(|argv| !argv.is_empty()))
        .unwrap_or_else(|| vec!["less".to_string(), "-R".to_string()])
}

/// Lines printed when the full diff cannot be paged (stdout not a TTY).
pub(crate) const FULL_DIFF_PRINT_LINES: usize = 2_000;

/// The first `max` of `lines`, plus a note naming how many were left out.
pub(crate) fn bounded_lines(lines: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = lines.iter().take(max).cloned().collect();
    if lines.len() > max {
        out.push(format!(
            "… {} more lines not shown (output is not a terminal)",
            lines.len() - max
        ));
    }
    out
}

/// True when `haystack` contains `marker`, requiring a non-word boundary before
/// `marker` whenever `marker` begins with an ASCII alphanumeric character so
/// command prefixes like `"cp "`, `"mv "`, `"rm "`, `"patch "` do not match
/// inside longer words like `"mcp "`, `"llvm "`, `"swarm "`, or `"dispatch "`.
pub(crate) fn contains_shell_command_marker(haystack: &str, marker: &str) -> bool {
    let requires_word_boundary = marker
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric());
    if !requires_word_boundary {
        return haystack.contains(marker);
    }
    let bytes = haystack.as_bytes();
    for (pos, _) in haystack.match_indices(marker) {
        if pos == 0 {
            return true;
        }
        let prev = bytes[pos - 1];
        if !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-') {
            return true;
        }
    }
    false
}

/// Fold POSIX `\` + `<LF>` (`0x5c 0x0a`) line continuations everywhere outside
/// single quotes (`'...'`), ANSI-C quotes (`$'...'`), and `#` comments.
///
/// In POSIX `sh` and `bash`, `\` immediately followed by `\n` is removed before
/// token recognition, operator splitting, or substitution parsing (`"$\n(cmd)"`
/// with a backslash before `\n` joins into `"$(cmd)"`, `find . \<LF>-delete`
/// joins into `find . -delete`), whereas `\` followed by `\r\n` escapes only
/// `\r` and leaves `\n` as a command separator.
pub(crate) fn fold_posix_backslash_lf_continuations(command: &str) -> std::borrow::Cow<'_, str> {
    if !command.contains("\\\n") {
        return std::borrow::Cow::Borrowed(command);
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum FoldContext {
        SingleQuote,
        AnsiCQuote,
        DoubleQuote,
        CommandSub { paren_depth: usize },
    }

    fn skip_bs_lf(chars: &[char], mut idx: usize) -> usize {
        while chars.get(idx) == Some(&'\\') && chars.get(idx + 1) == Some(&'\n') {
            idx += 2;
        }
        idx
    }

    let chars: Vec<char> = command.chars().collect();
    let mut out = String::with_capacity(command.len());
    let mut stack: Vec<FoldContext> = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        match stack.last().copied() {
            Some(FoldContext::SingleQuote) => {
                if c == '\'' {
                    stack.pop();
                }
                out.push(c);
                i += 1;
            }
            Some(FoldContext::AnsiCQuote) => {
                if c == '\\' {
                    out.push('\\');
                    if let Some(&next) = chars.get(i + 1) {
                        out.push(next);
                        i += 2;
                    } else {
                        i += 1;
                    }
                } else {
                    if c == '\'' {
                        stack.pop();
                    }
                    out.push(c);
                    i += 1;
                }
            }
            Some(FoldContext::DoubleQuote) => {
                if c == '\\' {
                    if chars.get(i + 1) == Some(&'\n') {
                        i += 2;
                    } else if let Some(&next) = chars.get(i + 1) {
                        out.push('\\');
                        out.push(next);
                        i += 2;
                    } else {
                        out.push('\\');
                        i += 1;
                    }
                } else if c == '"' {
                    stack.pop();
                    out.push('"');
                    i += 1;
                } else if c == '$' {
                    let next_idx = skip_bs_lf(&chars, i + 1);
                    if chars.get(next_idx) == Some(&'(') {
                        stack.push(FoldContext::CommandSub { paren_depth: 1 });
                        out.push('$');
                        out.push('(');
                        i = next_idx + 1;
                    } else {
                        out.push('$');
                        i += 1;
                    }
                } else {
                    out.push(c);
                    i += 1;
                }
            }
            Some(FoldContext::CommandSub { paren_depth }) => {
                if c == '#'
                    && (out.is_empty()
                        || out.ends_with([' ', '\t', '\n', '\r', ';', '|', '&', '(']))
                {
                    while i < chars.len() && chars[i] != '\n' {
                        out.push(chars[i]);
                        i += 1;
                    }
                    continue;
                }
                if c == '\\' {
                    if chars.get(i + 1) == Some(&'\n') {
                        i += 2;
                    } else if let Some(&next) = chars.get(i + 1) {
                        out.push('\\');
                        out.push(next);
                        i += 2;
                    } else {
                        out.push('\\');
                        i += 1;
                    }
                    continue;
                }
                if c == '$' {
                    let next_idx = skip_bs_lf(&chars, i + 1);
                    match chars.get(next_idx).copied() {
                        Some('\'') => {
                            stack.push(FoldContext::AnsiCQuote);
                            out.push('$');
                            out.push('\'');
                            i = next_idx + 1;
                            continue;
                        }
                        Some('"') => {
                            stack.push(FoldContext::DoubleQuote);
                            out.push('$');
                            out.push('"');
                            i = next_idx + 1;
                            continue;
                        }
                        Some('(') => {
                            stack.push(FoldContext::CommandSub { paren_depth: 1 });
                            out.push('$');
                            out.push('(');
                            i = next_idx + 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                match c {
                    '\'' => {
                        stack.push(FoldContext::SingleQuote);
                        out.push('\'');
                        i += 1;
                    }
                    '"' => {
                        stack.push(FoldContext::DoubleQuote);
                        out.push('"');
                        i += 1;
                    }
                    '(' => {
                        if let Some(FoldContext::CommandSub { paren_depth: d }) = stack.last_mut() {
                            *d += 1;
                        }
                        out.push('(');
                        i += 1;
                    }
                    ')' => {
                        if paren_depth <= 1 {
                            stack.pop();
                        } else if let Some(FoldContext::CommandSub { paren_depth: d }) =
                            stack.last_mut()
                        {
                            *d -= 1;
                        }
                        out.push(')');
                        i += 1;
                    }
                    _ => {
                        out.push(c);
                        i += 1;
                    }
                }
            }
            None => {
                if c == '#'
                    && (out.is_empty()
                        || out.ends_with([' ', '\t', '\n', '\r', ';', '|', '&', '(']))
                {
                    while i < chars.len() && chars[i] != '\n' {
                        out.push(chars[i]);
                        i += 1;
                    }
                    continue;
                }
                if c == '\\' {
                    if chars.get(i + 1) == Some(&'\n') {
                        i += 2;
                    } else if let Some(&next) = chars.get(i + 1) {
                        out.push('\\');
                        out.push(next);
                        i += 2;
                    } else {
                        out.push('\\');
                        i += 1;
                    }
                    continue;
                }
                if c == '$' {
                    let next_idx = skip_bs_lf(&chars, i + 1);
                    match chars.get(next_idx).copied() {
                        Some('\'') => {
                            stack.push(FoldContext::AnsiCQuote);
                            out.push('$');
                            out.push('\'');
                            i = next_idx + 1;
                            continue;
                        }
                        Some('"') => {
                            stack.push(FoldContext::DoubleQuote);
                            out.push('$');
                            out.push('"');
                            i = next_idx + 1;
                            continue;
                        }
                        Some('(') => {
                            stack.push(FoldContext::CommandSub { paren_depth: 1 });
                            out.push('$');
                            out.push('(');
                            i = next_idx + 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                match c {
                    '\'' => {
                        stack.push(FoldContext::SingleQuote);
                        out.push('\'');
                        i += 1;
                    }
                    '"' => {
                        stack.push(FoldContext::DoubleQuote);
                        out.push('"');
                        i += 1;
                    }
                    _ => {
                        out.push(c);
                        i += 1;
                    }
                }
            }
        }
    }

    std::borrow::Cow::Owned(out)
}

pub(crate) fn has_file_redirect(command: &str) -> bool {
    let stripped =
        crate::safety::checker::validation::strip_non_shell_redirect_heredoc_bodies(command);
    let folded = fold_posix_backslash_lf_continuations(&stripped);
    let chars: Vec<char> = folded.chars().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        match c {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '>' if !in_single && !in_double => {
                let mut j = i + 1;
                if chars.get(j) == Some(&'>') {
                    j += 1;
                }
                while chars.get(j) == Some(&' ') {
                    j += 1;
                }
                if chars.get(j) == Some(&'&') {
                    i = j;
                    continue;
                }
                // Check if redirecting to /dev/null (e.g. 2>/dev/null, >/dev/null)
                let rem: String = chars[j..].iter().collect();
                if let Some(after) = rem.strip_prefix("/dev/null") {
                    if after.is_empty()
                        || after.starts_with(' ')
                        || after.starts_with(';')
                        || after.starts_with('&')
                        || after.starts_with('|')
                    {
                        i = j + "/dev/null".len();
                        continue;
                    }
                }
                return true;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShellScanContext {
    SingleQuote,
    DoubleQuote,
    CommandSub { paren_depth: usize },
    Backtick,
}

/// Copy a backslash and at most one escaped character into `out`.
///
/// In POSIX sh and bash, ONLY `\` immediately followed by `\n` continues a
/// line. When `\` precedes `\r\n`, it escapes only `\r`, leaving `\n` as an
/// unquoted newline command separator for the outer scanner.
fn push_escaped_shell_char(chars: &[char], i: &mut usize, out: &mut String) {
    out.push('\\');
    if let Some(&next) = chars.get(*i + 1) {
        out.push(next);
        *i += 2;
    } else {
        *i += 1;
    }
}

fn trim_unescaped_shell_whitespace(s: &str) -> &str {
    let s = s.trim_start();
    let mut end = s.len();
    while end > 0 {
        let Some(ch) = s[..end].chars().next_back() else {
            break;
        };
        if !ch.is_whitespace() {
            break;
        }
        let ch_start = end - ch.len_utf8();
        let backslashes = s[..ch_start]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        if !backslashes.is_multiple_of(2) {
            break;
        }
        end = ch_start;
    }
    &s[..end]
}

/// Consume one character (or escape / `$(` / `<(` / `>(` opener) when inside
/// quotes, command/process substitutions, or backticks, or when entering one at
/// top level. Returns `false` only when `stack` is empty and `chars[*i]` is an
/// unquoted top-level character that the caller may treat as a command
/// separator.
fn consume_nested_shell_context(
    chars: &[char],
    i: &mut usize,
    stack: &mut Vec<ShellScanContext>,
    out: &mut String,
) -> bool {
    let c = chars[*i];
    match stack.last().copied() {
        Some(ShellScanContext::SingleQuote) => {
            if c == '\'' {
                stack.pop();
            }
            out.push(c);
            *i += 1;
            true
        }
        Some(ShellScanContext::Backtick) => {
            if c == '\\' {
                push_escaped_shell_char(chars, i, out);
                return true;
            }
            if c == '`' {
                stack.pop();
            }
            out.push(c);
            *i += 1;
            true
        }
        Some(ShellScanContext::DoubleQuote) => {
            if c == '\\' {
                push_escaped_shell_char(chars, i, out);
                return true;
            }
            if c == '"' {
                stack.pop();
                out.push(c);
                *i += 1;
                return true;
            }
            if c == '$' && chars.get(*i + 1) == Some(&'(') {
                stack.push(ShellScanContext::CommandSub { paren_depth: 1 });
                out.push('$');
                out.push('(');
                *i += 2;
                return true;
            }
            if c == '`' {
                stack.push(ShellScanContext::Backtick);
                out.push(c);
                *i += 1;
                return true;
            }
            out.push(c);
            *i += 1;
            true
        }
        Some(ShellScanContext::CommandSub { paren_depth }) => {
            if c == '\\' {
                push_escaped_shell_char(chars, i, out);
                return true;
            }
            match c {
                '\'' => {
                    stack.push(ShellScanContext::SingleQuote);
                    out.push(c);
                    *i += 1;
                }
                '"' => {
                    stack.push(ShellScanContext::DoubleQuote);
                    out.push(c);
                    *i += 1;
                }
                '`' => {
                    stack.push(ShellScanContext::Backtick);
                    out.push(c);
                    *i += 1;
                }
                '$' | '<' | '>' if chars.get(*i + 1) == Some(&'(') => {
                    stack.push(ShellScanContext::CommandSub { paren_depth: 1 });
                    out.push(c);
                    out.push('(');
                    *i += 2;
                }
                '(' => {
                    if let Some(ShellScanContext::CommandSub { paren_depth: d }) = stack.last_mut()
                    {
                        *d += 1;
                    }
                    out.push(c);
                    *i += 1;
                }
                ')' => {
                    if paren_depth <= 1 {
                        stack.pop();
                    } else if let Some(ShellScanContext::CommandSub { paren_depth: d }) =
                        stack.last_mut()
                    {
                        *d -= 1;
                    }
                    out.push(c);
                    *i += 1;
                }
                _ => {
                    out.push(c);
                    *i += 1;
                }
            }
            true
        }
        None => match c {
            '\\' => {
                push_escaped_shell_char(chars, i, out);
                true
            }
            '\'' => {
                stack.push(ShellScanContext::SingleQuote);
                out.push(c);
                *i += 1;
                true
            }
            '"' => {
                stack.push(ShellScanContext::DoubleQuote);
                out.push(c);
                *i += 1;
                true
            }
            '`' => {
                stack.push(ShellScanContext::Backtick);
                out.push(c);
                *i += 1;
                true
            }
            '$' | '<' | '>' if chars.get(*i + 1) == Some(&'(') => {
                stack.push(ShellScanContext::CommandSub { paren_depth: 1 });
                out.push(c);
                out.push('(');
                *i += 2;
                true
            }
            _ => false,
        },
    }
}

/// True when `segment` contains an unescaped Bourne-shell command substitution
/// (`$(` or backtick `` ` ``) outside single quotes, or an unquoted process
/// substitution (`<(` or `>(`) outside both single and double quotes.
/// Double quotes do NOT suppress `$(...)` or `` `...` `` in Bourne shell
/// (`echo "$(python3 fix.py)"` still executes `python3 fix.py`), whereas
/// process substitution is only expanded when `<(` / `>(` is unquoted, and
/// single quotes (`'$(...)'`, `'<(...)'`) make all of them literal text.
pub(crate) fn segment_has_command_substitution(segment: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(segment);
    let chars: Vec<char> = folded.chars().collect();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\'' if !in_double => {
                in_single = !in_single;
                i += 1;
            }
            '"' if !in_single => {
                in_double = !in_double;
                i += 1;
            }
            '\\' if !in_single => {
                i += 2;
            }
            '`' if !in_single => return true,
            '$' if !in_single && chars.get(i + 1) == Some(&'(') => return true,
            '<' | '>' if !in_single && !in_double && chars.get(i + 1) == Some(&'(') => {
                return true;
            }
            _ => {
                i += 1;
            }
        }
    }
    false
}

fn tokenize_shell_words_unquoted(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                cur.push(c);
            }
            i += 1;
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
                i += 1;
                continue;
            }
            if c == '\\' {
                if let Some(&next) = chars.get(i + 1) {
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        cur.push(next);
                        i += 2;
                        continue;
                    }
                }
            }
            cur.push(c);
            i += 1;
            continue;
        }
        match c {
            '\\' => {
                in_word = true;
                if let Some(&next) = chars.get(i + 1) {
                    cur.push(next);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '\'' => {
                in_word = true;
                in_single = true;
                i += 1;
            }
            '"' => {
                in_word = true;
                in_double = true;
                i += 1;
            }
            '(' | ')' => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                words.push(c.to_string());
                i += 1;
            }
            '#' if !in_word => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            ws if ws.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                i += 1;
            }
            other => {
                in_word = true;
                cur.push(other);
                i += 1;
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

fn has_short_option_char(args: &[String], flag: char) -> bool {
    args.iter()
        .map(String::as_str)
        .take_while(|t| *t != "--")
        .filter(|t| t.starts_with('-') && !t.starts_with("--") && t.len() > 1)
        .flat_map(|t| t[1..].chars())
        .any(|c| c == flag)
}

fn has_long_option_or_abbrev(args: &[String], name: &str) -> bool {
    args.iter()
        .map(String::as_str)
        .take_while(|t| *t != "--")
        .filter_map(|t| t.strip_prefix("--"))
        .map(|t| t.split('=').next().unwrap_or(t))
        .any(|opt| {
            let opt_lower = opt.to_ascii_lowercase();
            opt_lower == name || (opt_lower.len() >= 3 && name.starts_with(&opt_lower))
        })
}

fn uniq_non_option_operands(args: &[String]) -> usize {
    let mut count = 0usize;
    let mut after_dd = false;
    let mut idx = 0usize;
    while let Some(tok) = args.get(idx).map(String::as_str) {
        if after_dd {
            count += 1;
            idx += 1;
            continue;
        }
        if tok == "--" {
            after_dd = true;
            idx += 1;
            continue;
        }
        if matches!(
            tok,
            "-f" | "-s" | "-w" | "--skip-fields" | "--skip-chars" | "--check-chars"
        ) {
            idx += 2;
            continue;
        }
        if tok.starts_with('-') && tok != "-" {
            if !tok.starts_with("--") {
                let chars: Vec<char> = tok[1..].chars().collect();
                if chars
                    .iter()
                    .position(|c| matches!(*c, 'f' | 's' | 'w'))
                    .is_some_and(|pos| pos + 1 == chars.len())
                {
                    idx += 2;
                    continue;
                }
            }
            idx += 1;
            continue;
        }
        count += 1;
        idx += 1;
    }
    count
}

fn consume_sed_delimited(chars: &[char], mut idx: usize, delim: char) -> Option<usize> {
    while idx < chars.len() {
        let ch = chars[idx];
        if ch == '\\' {
            idx += 2;
            continue;
        }
        if ch == delim {
            return Some(idx + 1);
        }
        idx += 1;
    }
    None
}

fn consume_sed_address(chars: &[char], mut idx: usize) -> Option<usize> {
    while idx < chars.len() && matches!(chars[idx], ' ' | '\t') {
        idx += 1;
    }
    let ch = *chars.get(idx)?;
    if ch == '$' {
        return Some(idx + 1);
    }
    if ch.is_ascii_digit() || matches!(ch, '+' | '~') {
        idx += 1;
        while idx < chars.len() && (chars[idx].is_ascii_digit() || chars[idx] == '~') {
            idx += 1;
        }
        return Some(idx);
    }
    if ch == '/' {
        return consume_sed_delimited(chars, idx + 1, '/');
    }
    if ch == '\\' {
        let delim = *chars.get(idx + 1)?;
        return consume_sed_delimited(chars, idx + 2, delim);
    }
    None
}

/// Fail-closed parser for `sed -n` scripts: allows read-only inspection/pattern
/// commands (`p`, `P`, `=`, `l`, `q`, `Q`, `d`, `D`, `n`, `N`, `h`, `H`, `g`,
/// `G`, `x`, `y`, `:`, `b`, `t`, `T`, `#`, `{`, `}`, and `s///` without `w`/`W`/`e`
/// flags) while rejecting any file-write or shell-exec command (`w`, `W`, `e`,
/// `r`, `R`, `a`, `i`, `c`, `v`, `s///w`, `s///e`, …).
fn sed_script_is_observational(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && matches!(chars[i], ' ' | '\t' | ';' | '\n' | '\r' | '{' | '}') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if let Some(after_first) = consume_sed_address(&chars, i) {
            i = after_first;
            while i < chars.len() && matches!(chars[i], ' ' | '\t') {
                i += 1;
            }
            if chars.get(i) == Some(&',') {
                let Some(after_second) = consume_sed_address(&chars, i + 1) else {
                    return false;
                };
                i = after_second;
            }
        } else if matches!(chars.get(i), Some('/' | '\\' | ',')) {
            return false;
        }
        while i < chars.len() && matches!(chars[i], ' ' | '\t' | '!') {
            i += 1;
        }
        let Some(&cmd) = chars.get(i) else {
            return false;
        };
        i += 1;
        match cmd {
            '{' | '}' => {}
            '#' => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            'p' | 'P' | '=' | 'd' | 'D' | 'n' | 'N' | 'h' | 'H' | 'g' | 'G' | 'x' => {}
            'l' | 'q' | 'Q' => {
                while i < chars.len() && matches!(chars[i], ' ' | '\t') {
                    i += 1;
                }
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
            }
            ':' | 'b' | 't' | 'T' => {
                while i < chars.len() && !matches!(chars[i], ';' | '\n' | '\r' | '}') {
                    i += 1;
                }
            }
            'y' => {
                let Some(&delim) = chars.get(i) else {
                    return false;
                };
                let Some(after_src) = consume_sed_delimited(&chars, i + 1, delim) else {
                    return false;
                };
                let Some(after_dst) = consume_sed_delimited(&chars, after_src, delim) else {
                    return false;
                };
                i = after_dst;
            }
            's' => {
                let Some(&delim) = chars.get(i) else {
                    return false;
                };
                let Some(after_pat) = consume_sed_delimited(&chars, i + 1, delim) else {
                    return false;
                };
                let Some(after_rep) = consume_sed_delimited(&chars, after_pat, delim) else {
                    return false;
                };
                i = after_rep;
                while i < chars.len() && !matches!(chars[i], ';' | '\n' | '\r' | '}') {
                    let flag = chars[i];
                    if matches!(flag, ' ' | '\t') {
                        i += 1;
                        while i < chars.len() && matches!(chars[i], ' ' | '\t') {
                            i += 1;
                        }
                        if i < chars.len() && !matches!(chars[i], ';' | '\n' | '\r' | '}') {
                            return false;
                        }
                        break;
                    }
                    if !(flag.is_ascii_digit()
                        || matches!(flag, 'p' | 'P' | 'g' | 'i' | 'I' | 'm' | 'M'))
                    {
                        return false;
                    }
                    i += 1;
                }
            }
            // Reject `w`, `W`, `e`, `r`, `R`, `a`, `i`, `c`, `v`, and any unknown command.
            _ => return false,
        }
    }
    true
}

fn sed_args_are_observational(raw_args: &[String]) -> bool {
    if has_short_option_char(raw_args, 'i')
        || has_short_option_char(raw_args, 'f')
        || has_long_option_or_abbrev(raw_args, "in-place")
        || has_long_option_or_abbrev(raw_args, "file")
    {
        return false;
    }
    let mut saw_quiet = false;
    let mut explicit_script = false;
    let mut scripts: Vec<&str> = Vec::new();
    let mut after_dd = false;
    let mut idx = 0usize;

    while let Some(tok) = raw_args.get(idx).map(String::as_str) {
        if after_dd {
            if !explicit_script && scripts.is_empty() {
                scripts.push(tok);
            }
            idx += 1;
            continue;
        }
        if tok == "--" {
            after_dd = true;
            idx += 1;
            continue;
        }
        if let Some(long) = tok.strip_prefix("--") {
            let (opt, val) = match long.split_once('=') {
                Some((o, v)) => (o.to_ascii_lowercase(), Some(v)),
                None => (long.to_ascii_lowercase(), None),
            };
            if opt == "quiet"
                || opt == "silent"
                || (opt.len() >= 3 && ("quiet".starts_with(&opt) || "silent".starts_with(&opt)))
            {
                saw_quiet = true;
                idx += 1;
                continue;
            }
            if opt == "expression" || (opt.len() >= 3 && "expression".starts_with(&opt)) {
                explicit_script = true;
                if let Some(s) = val {
                    scripts.push(s);
                    idx += 1;
                } else {
                    let Some(next) = raw_args.get(idx + 1).map(String::as_str) else {
                        return false;
                    };
                    scripts.push(next);
                    idx += 2;
                }
                continue;
            }
            if matches!(
                opt.as_str(),
                "regexp-extended" | "posix" | "sandbox" | "null-data" | "unbuffered" | "separate"
            ) {
                idx += 1;
                continue;
            }
            if opt.starts_with("line-length") {
                idx += if val.is_some() { 1 } else { 2 };
                continue;
            }
            return false;
        }
        if tok.starts_with('-') && tok.len() > 1 {
            let mut consumed_next = false;
            for (byte_pos, ch) in tok[1..].char_indices() {
                match ch {
                    'n' => saw_quiet = true,
                    'E' | 'r' | 'u' | 'z' | 's' | 'b' => {}
                    'l' => {
                        let rest = &tok[1 + byte_pos + ch.len_utf8()..];
                        if rest.chars().all(|c| c.is_ascii_digit()) {
                            break;
                        }
                    }
                    'e' => {
                        explicit_script = true;
                        let rest = &tok[1 + byte_pos + ch.len_utf8()..];
                        if !rest.is_empty() {
                            scripts.push(rest);
                        } else {
                            let Some(next) = raw_args.get(idx + 1).map(String::as_str) else {
                                return false;
                            };
                            scripts.push(next);
                            consumed_next = true;
                        }
                        break;
                    }
                    _ => return false,
                }
            }
            idx += if consumed_next { 2 } else { 1 };
            continue;
        }
        if !explicit_script && scripts.is_empty() {
            scripts.push(tok);
        }
        idx += 1;
    }

    saw_quiet && !scripts.is_empty() && scripts.into_iter().all(sed_script_is_observational)
}

fn git_invocation_has_write_or_exec_option(raw_args: &[String]) -> bool {
    const GIT_DANGEROUS_LONG: &[&str] = &[
        "output",
        "output-directory",
        "ext-diff",
        "textconv",
        "open-files-in-pager",
        "exec",
        "exec-path",
        "upload-pack",
        "receive-pack",
        "filters",
    ];

    let mut idx = 0usize;
    while let Some(tok) = raw_args.get(idx).map(String::as_str) {
        let lower = tok.to_ascii_lowercase();
        if tok == "-c"
            || (tok.starts_with("-c") && !tok.starts_with("--"))
            || lower == "--config-env"
            || lower.starts_with("--config-env=")
            || lower == "--exec-path"
            || lower.starts_with("--exec-path=")
        {
            return true;
        }
        if matches!(
            tok,
            "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--super-prefix"
        ) {
            idx += 2;
            continue;
        }
        if tok.starts_with('-') {
            idx += 1;
            continue;
        }
        break;
    }

    let Some(sub_raw) = raw_args.get(idx) else {
        return false;
    };
    let sub = sub_raw.to_ascii_lowercase();
    let rest = &raw_args[idx + 1..];

    let has_dangerous_long = rest
        .iter()
        .map(String::as_str)
        .take_while(|t| *t != "--")
        .filter_map(|t| t.strip_prefix("--"))
        .map(|t| t.split('=').next().unwrap_or(t))
        .any(|opt| {
            let opt_lower = opt.to_ascii_lowercase();
            opt_lower != "text"
                && GIT_DANGEROUS_LONG
                    .iter()
                    .any(|d| opt_lower == *d || (opt_lower.len() >= 3 && d.starts_with(&opt_lower)))
        });
    if has_dangerous_long {
        return true;
    }

    if sub != "ls-files" && has_short_option_char(rest, 'o') {
        return true;
    }
    if sub == "grep" && has_short_option_char(rest, 'O') {
        return true;
    }
    if sub == "branch" {
        let destructive_short = rest
            .iter()
            .map(String::as_str)
            .take_while(|t| *t != "--")
            .filter(|t| t.starts_with('-') && !t.starts_with("--") && t.len() > 1)
            .flat_map(|t| t[1..].chars())
            .any(|c| "dDmMcCfut".contains(c));
        let destructive_long = [
            "delete",
            "move",
            "copy",
            "force",
            "set-upstream-to",
            "unset-upstream",
            "edit-description",
            "track",
            "create-reflog",
        ]
        .iter()
        .any(|o| has_long_option_or_abbrev(rest, o));
        if destructive_short || destructive_long {
            return true;
        }
        let lists = has_short_option_char(rest, 'l')
            || has_short_option_char(rest, 'a')
            || has_short_option_char(rest, 'r')
            || [
                "list",
                "all",
                "remotes",
                "contains",
                "no-contains",
                "merged",
                "no-merged",
                "points-at",
            ]
            .iter()
            .any(|o| has_long_option_or_abbrev(rest, o));
        let mut non_opt = 0usize;
        let mut after_dd = false;
        for t in rest.iter().map(String::as_str) {
            if after_dd {
                non_opt += 1;
            } else if t == "--" {
                after_dd = true;
            } else if !t.starts_with('-') || t == "-" {
                non_opt += 1;
            }
        }
        if !lists && non_opt > 0 {
            return true;
        }
    }
    sub == "reflog"
        && rest.first().is_some_and(|w| {
            let wl = w.to_ascii_lowercase();
            wl != "show" && !wl.starts_with('-')
        })
}

/// Split a command on shell operators (including unquoted newlines), ignoring
/// operators inside quotes, `$(...)` command substitutions, `<(...)` / `>(...)`
/// process substitutions, and backticks.
///
/// Quote-awareness is not a nicety: `jq '.nodes | length' file` contains a pipe
/// that is part of an argument, and treating it as a separator turns one
/// read-only command into two unrecognisable fragments.
///
/// Shared with Phi's observer so the two cannot disagree about where one
/// command ends and the next begins — they did, and the observer's naive
/// `split('|')` reintroduced the very bug this function was written to fix.
pub(crate) fn split_shell_segments(command: &str) -> Vec<String> {
    let (stripped, _) = crate::safety::checker::validation::strip_non_shell_heredoc_bodies(command);
    let folded = fold_posix_backslash_lf_continuations(stripped.as_ref());
    let command = folded.as_ref();
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut stack = Vec::new();
    let chars: Vec<char> = command.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if consume_nested_shell_context(&chars, &mut i, &mut stack, &mut current) {
            continue;
        }
        let c = chars[i];
        match c {
            // `&` is three different things, and an earlier revision treated
            // only the first as a separator:
            //   `&&`   — connector, separates
            //   `2>&1` — descriptor duplication, does NOT separate
            //   `cmd &`— background job, DOES separate
            // Refusing to split on the third let a read-only prefix vouch for
            // whatever followed it: `ls & python3 fix.py` stayed one segment,
            // matched the `ls` prefix, and an arbitrary script ran without
            // advancing the mutation sequence.
            '&' if chars.get(i + 1) == Some(&'&') => {
                i += 2;
                segments.push(std::mem::take(&mut current));
                continue;
            }
            '&' if !current.trim_end().ends_with('>')
                && !current.trim_end().ends_with('<')
                && chars.get(i + 1) != Some(&'>') =>
            {
                // Backgrounding. The job still runs; it just runs detached.
                segments.push(std::mem::take(&mut current));
            }
            '|' => {
                if chars.get(i + 1) == Some(&'|') {
                    i += 2;
                } else {
                    i += 1;
                }
                segments.push(std::mem::take(&mut current));
                continue;
            }
            ';' | '\n' => {
                segments.push(std::mem::take(&mut current));
            }
            '\r' => {
                if chars.get(i + 1) == Some(&'\n') {
                    i += 2;
                } else {
                    i += 1;
                }
                segments.push(std::mem::take(&mut current));
                continue;
            }
            _ => current.push(c),
        }
        i += 1;
    }
    segments.push(current);
    segments
        .into_iter()
        .map(|segment| trim_unescaped_shell_whitespace(&segment).to_string())
        .filter(|segment| !segment.is_empty())
        .collect()
}

pub(crate) fn shell_command_is_observational(command: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(command);
    let raw_trimmed = trim_unescaped_shell_whitespace(folded.as_ref());
    if raw_trimmed.is_empty() {
        return false;
    }

    if has_file_redirect(raw_trimmed) {
        return false;
    }

    // A compound command is observational only if EVERY segment is.
    //
    // `shell_command_runs_test_script` scans all tokens, so a trailing
    // `python3 -m unittest` vouched for a leading `python3 fix.py` and the
    // whole thing read as read-only — an arbitrary script could run without
    // advancing the mutation sequence, and a later edit would not invalidate
    // the verification that followed it. One segment cannot speak for another.
    let segments = split_shell_segments(raw_trimmed);
    if segments.len() > 1 {
        return segments
            .iter()
            .all(|segment| shell_command_is_observational(segment));
    }

    if segment_has_command_substitution(raw_trimmed) {
        return false;
    }

    let normalized = raw_trimmed.to_lowercase();

    // Classification keys off the program actually run: leading `VAR=value`
    // assignments, `sudo`/`env` wrappers, and any path prefix on the runner
    // are noise. Without this, `CARGO_TERM_COLOR=never cargo test 2>&1 |
    // grep …` and `cd crate && cargo test | tail` read as unknown commands
    // and counted as MUTATIONS — the 2026-09-22 long-task e2e burned
    // iterations re-verifying state its own test runs had "dirtied".
    // Mutating-marker scanning below still sees the raw text, so a wrapper
    // cannot launder a write.
    let raw_run_command = strip_leading_wrappers(raw_trimmed);
    let run_command = strip_leading_wrappers(&normalized);

    // A plain formatter check does not write. Limit this special case to
    // known flags so shell operators, substitutions, and comments cannot hide
    // a mutating suffix or turn a commented-out --check into approval.
    let words: Vec<_> = run_command.split_whitespace().collect();
    if words.starts_with(&["cargo", "fmt"])
        && words[2..].contains(&"--check")
        && words[2..].iter().all(|word| {
            matches!(
                *word,
                "--" | "--check" | "--all" | "--verbose" | "-v" | "--quiet" | "-q"
            )
        })
    {
        return true;
    }

    let mutating_markers = [
        // `find` is a read-only prefix below, but these options make it write.
        // Phi's observer already knew this; the dispatcher did not, so the two
        // disagreed about the same command.
        " -delete",
        " -exec",
        " -execdir",
        " -ok",
        " -okdir",
        " -fprint",
        " -fprint0",
        " -fprintf",
        " -fls",
        "| tee",
        " tee ",
        "touch ",
        "mkdir ",
        "mktemp",
        "rm ",
        "mv ",
        "cp ",
        "chmod ",
        "chown ",
        "sed -i",
        "perl -pi",
        "cargo fmt",
        "cargo fix",
        "cargo update",
        "git add",
        "git commit",
        "git switch",
        "git checkout",
        "git apply",
        "patch ",
        "npm install",
        "pnpm install",
        "yarn add ",
        "pip install",
        "wmctrl -r",
        "wmctrl -c",
        "wmctrl -s",
        "wmctrl -k",
        "wmctrl -a",
        "wmctrl -e",
    ];
    if mutating_markers
        .iter()
        .any(|marker| contains_shell_command_marker(&normalized, marker))
    {
        return false;
    }

    let raw_unquoted = tokenize_shell_words_unquoted(raw_run_command);
    let lower_unquoted: Vec<String> = raw_unquoted
        .iter()
        .map(|w| w.to_ascii_lowercase())
        .collect();
    let prog_lower = lower_unquoted
        .first()
        .map(|p| p.rsplit('/').next().unwrap_or(p.as_str()))
        .unwrap_or("");
    let raw_prog_args = if raw_unquoted.len() > 1 {
        &raw_unquoted[1..]
    } else {
        &[]
    };
    let lower_prog_args = if lower_unquoted.len() > 1 {
        &lower_unquoted[1..]
    } else {
        &[]
    };

    // Autofix / write-in-place flags turn a read-only checker into a writer:
    // `cargo clippy --fix` matched the `cargo clippy` read-only prefix below
    // and never advanced the mutation sequence (same for `eslint --fix`,
    // `ruff check --fix`, `prettier --write`). Word-exact so
    // `grep --fixed-strings` stays read-only.
    if words
        .iter()
        .copied()
        .chain(lower_unquoted.iter().map(String::as_str))
        .any(|word| {
            matches!(word, "--fix" | "--fix-only" | "--write" | "--in-place")
                || word.starts_with("--fix=")
        })
    {
        return false;
    }

    // Token-level mutating / external-exec flag checks on read-only prefixes so
    // non-space whitespace (`\t`), quotes, or line continuations (`find . \<LF>-delete`,
    // `git diff --output=out`, `git diff --ext-diff`, `tree -o out`) never slip
    // past the prefix allowlist below.
    match prog_lower {
        "find"
            if lower_prog_args.iter().any(|w| {
                matches!(
                    w.as_str(),
                    "-delete"
                        | "-exec"
                        | "-execdir"
                        | "-ok"
                        | "-okdir"
                        | "-fprint"
                        | "-fprint0"
                        | "-fprintf"
                        | "-fls"
                )
            }) =>
        {
            return false;
        }
        "git" if git_invocation_has_write_or_exec_option(raw_prog_args) => {
            return false;
        }
        "tree"
            if has_short_option_char(raw_prog_args, 'o')
                || has_short_option_char(raw_prog_args, 'R')
                || has_long_option_or_abbrev(raw_prog_args, "output") =>
        {
            return false;
        }
        "rg" if lower_prog_args
            .iter()
            .take_while(|t| t.as_str() != "--")
            .any(|t| t == "--pre" || t.starts_with("--pre=") || t.starts_with("--pre-glob"))
            || has_long_option_or_abbrev(raw_prog_args, "hostname-bin") =>
        {
            return false;
        }
        "file"
            if has_short_option_char(raw_prog_args, 'C')
                || has_long_option_or_abbrev(raw_prog_args, "compile") =>
        {
            return false;
        }
        "date"
            if has_short_option_char(raw_prog_args, 's')
                || has_long_option_or_abbrev(raw_prog_args, "set") =>
        {
            return false;
        }
        "sed" => {
            return sed_args_are_observational(raw_prog_args);
        }
        "uniq" if uniq_non_option_operands(raw_prog_args) >= 2 => {
            return false;
        }
        "less" | "more"
            if has_short_option_char(raw_prog_args, 'o')
                || has_short_option_char(raw_prog_args, 'O')
                || has_long_option_or_abbrev(raw_prog_args, "log-file")
                || has_long_option_or_abbrev(raw_prog_args, "force-log-file")
                || raw_prog_args
                    .iter()
                    .map(String::as_str)
                    .take_while(|t| *t != "--")
                    .any(|t| t.starts_with('+')) =>
        {
            return false;
        }
        "xdotool" => {
            let Some(sub) = lower_prog_args.first().map(String::as_str) else {
                return false;
            };
            let is_query = sub.starts_with("get") || sub == "search";
            let has_chained_action = lower_prog_args[1..].iter().any(|w| {
                let t = w.as_str();
                t.starts_with("window")
                    || t.starts_with("key")
                    || t.starts_with("mouse")
                    || t.starts_with("set_")
                    || t.starts_with("behave")
                    || matches!(t, "type" | "click" | "exec" | "sleep" | "selectwindow")
            });
            return is_query && !has_chained_action;
        }
        _ => {}
    }

    // `tsc --noEmit` type-checks without writing. Plain `tsc` emits JS, so
    // only the no-emit form is read-only, and never together with the flags
    // that still write build info (`--build`/`-b`, `--incremental`,
    // `--tsBuildInfoFile`, `--generateTrace`). Counting it as a mutation
    // bumped the mutation sequence on every type-check (2026-09-25 audit:
    // `tsc --noEmit` at steps 6, 8 and 17 of one run).
    let tsc_args = match words.as_slice() {
        ["tsc", rest @ ..] | ["npx", "tsc", rest @ ..] => Some(rest),
        _ => None,
    };
    if let Some(rest) = tsc_args {
        let writes_build_info = rest.iter().any(|word| {
            matches!(*word, "-b" | "--build" | "--incremental")
                || word.starts_with("--tsbuildinfofile")
                || word.starts_with("--generatetrace")
        });
        if rest.contains(&"--noemit") && !writes_build_info {
            return true;
        }
    }

    if prog_lower == "wmctrl" || words.first().copied() == Some("wmctrl") {
        let has_mutating = raw_prog_args.iter().any(|word| {
            [
                "-r", "-c", "-s", "-k", "-a", "-e", "-b", "-o", "-n", "-R", "-t", "-T", "-N", "-I",
            ]
            .iter()
            .any(|f| word.starts_with(f))
        });
        let has_query = raw_prog_args
            .iter()
            .any(|word| word.starts_with("-l") || word == "-d" || word == "-m");
        return has_query && !has_mutating;
    }

    if words.first().copied() == Some("selfware")
        && words[1..].iter().any(|word| {
            matches!(
                *word,
                "--help" | "-h" | "--version" | "-V" | "--validate-config" | "help"
            )
        })
    {
        return true;
    }

    let read_only_prefixes = [
        "cargo test",
        "cargo check",
        "cargo clippy",
        "cargo metadata",
        // Prints the resolved dependency graph; `--config` / `-Z` (program
        // injection) are refused by the risk classifier before any
        // unattended approval.
        "cargo tree",
        "cargo locate-project",
        "cargo nextest",
        "git status",
        "git diff",
        "git log",
        // Phi's observer listed these as read-only and the dispatcher did not.
        // They are: none of them write to the working tree.
        "git show",
        "git branch",
        "git ls-files",
        "git rev-parse",
        "less",
        "more",
        "ls",
        "pwd",
        "find",
        "rg",
        "grep",
        "cat",
        "sed -n",
        "head",
        "tail",
        "wc",
        "tree",
        // Never-write inspection/filter utilities (2026-08-29: glm's
        // `diff -q a b` was keyword-classified as mutating and the run was
        // mislabeled REAL_EDIT). Redirection is rejected upstream by
        // has_file_redirect, and none of these have a write mode of their
        // own. Deliberately excluded: `sort` (-o writes), `awk` (program
        // text may redirect internally), `python3 -c` (arbitrary code).
        "diff",
        "comm",
        "jq",
        "cut",
        "uniq",
        "column",
        "file",
        "stat",
        "du",
        "df",
        "date",
        "basename",
        "dirname",
        "readlink",
        "realpath",
        "md5sum",
        "sha256sum",
        "strings",
        "uname",
        "nproc",
        "whoami",
        "pytest",
        "python -m pytest",
        "python3 -m pytest",
        "python -m unittest",
        "python3 -m unittest",
        "python -m test",
        "python3 -m test",
        "python -m py_compile",
        "python3 -m py_compile",
        "node --test",
        "npm test",
        "pnpm test",
        "yarn test",
        "bun test",
        "deno test",
        "npx jest",
        "npx mocha",
        "npx vitest",
        "npx ava",
        "go test",
        "go vet",
        "mvn test",
        "mvn verify",
        "./mvnw test",
        "./mvnw verify",
        "gradle test",
        "./gradlew test",
        "dotnet test",
        "ctest",
        "make test",
        "swift test",
        "lake test",
        "which",
        "command -v",
        "type",
        "echo",
        "env",
        "printenv",
        // `cd dir && cargo test 2>&1 | tail` is the standard monorepo
        // verification shape; `cd` itself writes nothing. Any mutating
        // segment after it still disqualifies the whole chain.
        "cd",
        "xdotool getactivewindow",
        "xdotool search",
        "xdotool getwindow",
        "ps",
        "top",
        "uptime",
    ];

    read_only_prefixes.iter().any(|prefix| {
        run_command == *prefix
            || (run_command.starts_with(prefix)
                && (run_command[prefix.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_whitespace)
                    || run_command[prefix.len()..].starts_with("--")))
    }) || shell_command_runs_test_script(&normalized)
}

pub(crate) fn patch_target_paths(diff: &str) -> Vec<std::path::PathBuf> {
    let mut targets = Vec::new();
    let mut old_path: Option<String> = None;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("--- ") {
            // Remember the old-file path; a following `+++ /dev/null` means
            // this file is being deleted.
            let p = rest.split('\t').next().unwrap_or("").trim();
            let p = p.strip_prefix("a/").unwrap_or(p);
            old_path = if p.is_empty() || p == "/dev/null" {
                None
            } else {
                Some(p.to_string())
            };
        } else if line.starts_with("+++ ") {
            if line.starts_with("+++ /dev/null") {
                // File deletion: the old path is the operation's target, so it
                // must be snapshotted for undo/checkpoint accounting just
                // like a written file.
                if let Some(old) = old_path.take() {
                    targets.push(std::path::PathBuf::from(old));
                }
            } else {
                let path = line
                    .strip_prefix("+++ b/")
                    .or_else(|| line.strip_prefix("+++ "))
                    .unwrap_or("");
                let path = path.split('\t').next().unwrap_or("").trim();
                if !path.is_empty() {
                    targets.push(std::path::PathBuf::from(path));
                }
            }
            old_path = None;
        }
    }
    targets
}

/// File paths a mutating file tool touches, mirroring the file-tool branch of
/// `tool_call_is_mutating`. Used by the best-snapshot ledger
/// (`Agent::written_paths`) so snapshot capture and restore cover every file
/// the run wrote — `file_multi_edit` carries a LIST of per-edit paths and
/// `patch_apply` embeds its targets inside the unified diff, so both need
/// structured extraction rather than a single `path` lookup.
pub(crate) fn written_paths_for_tool_call(
    name: &str,
    args: &serde_json::Value,
) -> Vec<std::path::PathBuf> {
    match name {
        "file_edit" | "file_write" | "file_delete" | "file_fim_edit" => args
            .get("path")
            .and_then(|p| p.as_str())
            .map(std::path::PathBuf::from)
            .into_iter()
            .collect(),
        "file_multi_edit" => args
            .get("edits")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|e| e.get("path").and_then(|p| p.as_str()))
            .map(std::path::PathBuf::from)
            .collect(),
        "patch_apply" => crate::tools::patch_apply::extract_authoritative_patch_rel_targets(args)
            .map(|rels| rels.into_iter().map(std::path::PathBuf::from).collect())
            .unwrap_or_else(|_| {
                args.get("diff")
                    .and_then(|v| v.as_str())
                    .map(patch_target_paths)
                    .unwrap_or_default()
            }),
        _ => Vec::new(),
    }
}

/// True when a successful call to `name` writes file CONTENT (create or
/// edit). This is the "has the agent written any file" evidence set for the
/// completion gates: every file-writing tool counts — file_edit, file_write,
/// file_fim_edit, file_multi_edit and patch_apply — while file_delete and
/// shell/git mutations do not (they mutate state but are not "writing a
/// file"). Mirrors the file-tool branch of `tool_call_is_mutating` minus
/// `file_delete`; keep the two in sync.
pub(crate) fn tool_call_writes_file(name: &str) -> bool {
    matches!(
        name,
        "file_edit" | "file_write" | "file_fim_edit" | "file_multi_edit" | "patch_apply"
    )
}

/// `cargo_clippy` with `fix: true` runs `cargo clippy --fix`, which rewrites
/// source files it does not name.
pub(crate) fn cargo_clippy_applies_fixes(name: &str, args: &serde_json::Value) -> bool {
    name == "cargo_clippy" && args.get("fix").and_then(Value::as_bool).unwrap_or(false)
}

/// Registered tools that rewrite workspace files WITHOUT naming them:
/// `cargo_fmt` (unless `check`), `cargo_clippy` with `fix`, the package
/// tools (`npm_install`, `yarn_install`, `pip_install`, non-test `npm_run`),
/// and tools that run arbitrary container/background/input/browser/subagent
/// actions capable of modifying the working tree (`container_run`,
/// `container_exec`, `compose_up`, `process_start`, `process_restart`,
/// `computer_keyboard`, `page_control`, and mutating `subagent` calls).
/// Their written paths are unknown, so every consumer must treat them as
/// "anything may have changed" (full cache invalidation, no path list).
pub(crate) fn tool_call_is_opaque_mutation(name: &str, args: &serde_json::Value) -> bool {
    match name {
        "cargo_fmt" => !args.get("check").and_then(Value::as_bool).unwrap_or(false),
        "cargo_clippy" => cargo_clippy_applies_fixes(name, args),
        "npm_install" | "yarn_install" | "pip_install" => true,
        // Parity with the shell classifier, where `npm test` is read-only
        // and `npm run <anything else>` is not.
        "npm_run" => args.get("script").and_then(Value::as_str) != Some("test"),
        "container_run" | "container_exec" | "compose_up" | "process_start" | "process_restart"
        | "computer_keyboard" | "page_control" => true,
        "subagent" => !args
            .get("action")
            .and_then(Value::as_str)
            .is_some_and(|a| matches!(a.trim(), "list" | "status" | "logs")),
        "schedule_run_due" => !args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn tool_call_is_mutating(name: &str, args: &serde_json::Value) -> bool {
    if matches!(
        name,
        "cargo_fmt"
            | "cargo_clippy"
            | "npm_install"
            | "yarn_install"
            | "pip_install"
            | "npm_run"
            | "container_run"
            | "container_exec"
            | "compose_up"
            | "process_start"
            | "process_restart"
            | "computer_keyboard"
            | "page_control"
            | "subagent"
            | "schedule_run_due"
    ) {
        return tool_call_is_opaque_mutation(name, args);
    }
    if matches!(
        name,
        "file_edit"
            | "file_write"
            | "file_delete"
            | "file_fim_edit"
            | "file_multi_edit"
            | "patch_apply"
    ) {
        return true;
    }
    if matches!(
        name,
        "git_commit"
            | "git_add"
            | "git_checkout"
            | "git_apply"
            | "git_reset"
            | "git_stash"
            | "git_merge"
            | "git_rebase"
            | "git_cherry_pick"
            | "git_revert"
            | "git_rm"
            | "git_mv"
    ) {
        return true;
    }
    if matches!(name, "shell_exec" | "pty_shell") {
        return args
            .get("command")
            .and_then(|v| v.as_str())
            .map(|cmd| !shell_command_is_observational(cmd))
            .unwrap_or(false);
    }
    false
}

/// What kind of verification a command performs.
///
/// `shell_command_is_verification` is deliberately broad — it answers "is this
/// a checking command", which includes compilers and linters. Consumers that
/// care whether TESTS RAN must not reuse that boolean: `cargo check`,
/// `npx tsc`, `go build` and `sqlfluff lint` all return true and execute no
/// tests. The evidence ledger discharged test obligations on them until this
/// split existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VerificationKind {
    /// Executes tests, or runs a deliverable script WITH an explicit expected
    /// result (exit-code assertion and/or expected-output check) — assertions
    /// demonstrably ran.
    TestExecution,
    /// Compiles, type-checks or lints. Proves the code builds, not that it works.
    CompileOrLint,
    /// A deliverable script ran and exited 0 with NO explicit expected result
    /// checked — no `$?`/`rc=` exit-code assertion, no grep/diff/`test` on its
    /// output (P1 review finding: a successful launch got TestExecution
    /// credit without anything being asserted). Lesser credit than
    /// TestExecution: the process started cleanly, nothing about its output
    /// was verified.
    SmokeRun,
}

/// Commands that check without executing tests. Subset of the prefixes below,
/// kept as one list so the two cannot drift.
const COMPILE_OR_LINT_PREFIXES: &[&str] = &[
    "cargo check",
    "cargo clippy",
    "python -m py_compile",
    "python3 -m py_compile",
    "node --check",
    "bash -n",
    "sh -n",
    "ruff check",
    "ruff lint",
    "mypy",
    "npx tsc",
    "tsc ",
    "go build",
    "go vet",
    "javac",
    "dotnet build",
    "cmake --build",
    "swift build",
    "sqlfluff lint",
    "lake build",
    "coqc",
];

/// Runner prefixes that launch a project executable without running a test
/// suite (`lake exe <target>`), earning [`VerificationKind::SmokeRun`] credit
/// rather than [`VerificationKind::TestExecution`].
const SMOKE_RUN_PREFIXES: &[&str] = &["lake exe"];

/// Every verification-runner prefix (superset of [`COMPILE_OR_LINT_PREFIXES`];
/// the two lists are documented to drift only via that comment). Hoisted so
/// both the recognition gate and the per-segment kind classifier consult the
/// SAME runner set.
const VERIFICATION_PREFIXES: &[&str] = &[
    "cargo check",
    "cargo test",
    "cargo clippy",
    "pytest",
    "python -m pytest",
    "python3 -m pytest",
    "python -m unittest",
    "python3 -m unittest",
    "python -m py_compile",
    "python3 -m py_compile",
    "python -m test",
    "python3 -m test",
    "node --test",
    "npm test",
    "pnpm test",
    "yarn test",
    "bun test",
    "deno test",
    "npx jest",
    "npx mocha",
    "npx vitest",
    "npx ava",
    "npx tsc",
    "tsc ",
    "go test",
    "go build",
    "go vet",
    "javac",
    "mvn test",
    "mvn verify",
    "./mvnw test",
    "./mvnw verify",
    "gradle test",
    "./gradlew test",
    "dotnet build",
    "dotnet test",
    "cmake --build",
    "make test",
    "ctest",
    "swift build",
    "swift test",
    "sqlfluff lint",
    // Lean 4 (vero/proof repos): the build IS the proof check.
    "lake build",
    "lake exe",
    "lake test",
    // Coq (TB4 coq-block-bound used `coqc -Q . Top Main.v`).
    "coqc",
    // Static syntax/type checks for script languages, credited the same
    // way `python -m py_compile` already was (review finding: bare
    // `node --check` / `bash -n` runs on deliverable scripts should count).
    "node --check",
    "bash -n",
    "sh -n",
    "ruff check",
    "ruff lint",
    "mypy",
];

/// The command with leading wrapper prefixes removed, so classification keys
/// off the program actually run. Strips leading `NAME=value` environment
/// assignments, leading `sudo` / `env` words, and any path prefix on the
/// first remaining word: `CARGO_TERM_COLOR=never cargo check`, `sudo cargo
/// check` and `/usr/bin/cargo check` all normalize to `cargo check`.
///
/// The kind classifier used to match compile prefixes against the raw
/// segment with `starts_with`; nothing survived a wrapper, so an
/// env-prefixed `cargo check` fell through to "a verification prefix in
/// command position" and earned TestExecution credit — compilation
/// discharging test obligations (review finding #1).
fn next_shell_word_end(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let ch = match s[i..].chars().next() {
            Some(c) => c,
            None => break,
        };
        match ch {
            '\\' if !in_single => {
                i += 1;
                if let Some(next_ch) = s[i..].chars().next() {
                    i += next_ch.len_utf8();
                }
                continue;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                i += 1;
            }
            '"' if !in_single => {
                in_double = !in_double;
                i += 1;
            }
            c if !in_single && !in_double && c.is_whitespace() => break,
            c => {
                i += c.len_utf8();
            }
        }
    }
    i
}

fn strip_leading_wrappers(segment: &str) -> &str {
    let mut rest = segment.trim_start();
    // `sudo` / `env` words and `NAME=value` assignments, in any order:
    // `env FOO=1 cargo check` and `FOO=1 env cargo check` are the same
    // command. An assignment's NAME must be a bare identifier (`find = x`
    // and `echo foo=bar` are commands, not assignments).
    loop {
        if rest.is_empty() {
            break;
        }
        let word_end = next_shell_word_end(rest);
        let word = &rest[..word_end];
        let basename = word.rsplit('/').next().unwrap_or(word);
        let is_assignment = word
            .split_once('=')
            .map(|(name, _)| {
                !name.is_empty()
                    && !name.contains(char::is_whitespace)
                    && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                    && !name.starts_with(|c: char| c.is_ascii_digit())
            })
            .unwrap_or(false);
        if matches!(basename, "sudo" | "env") || is_assignment {
            rest = rest[word_end..].trim_start();
            continue;
        }
        break;
    }
    // A path prefix on the first word: `/usr/bin/cargo check` and
    // `~/.cargo/bin/cargo check` key off `cargo`, not the full path.
    let word_end = next_shell_word_end(rest);
    let word = &rest[..word_end];
    if let Some((_, prog)) = word.rsplit_once('/') {
        if !prog.is_empty() {
            rest = &rest[word_end - prog.len()..];
        }
    }
    rest
}

fn run_command_matches_compile_prefix(run_command: &str, prefix: &str) -> bool {
    if prefix.ends_with(' ') {
        run_command.starts_with(prefix) || run_command == prefix.trim_end()
    } else {
        run_command == prefix
            || (run_command.starts_with(prefix)
                && run_command[prefix.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '-')))
    }
}

fn segment_has_noop_with_exports(prior_exports: &[&str], raw_segment: &str) -> bool {
    if segment_has_noop_verification_flag(raw_segment) {
        return true;
    }
    if prior_exports.is_empty() {
        return false;
    }
    let combined = format!("{} && {}", prior_exports.join(" && "), raw_segment);
    let check_id = crate::agent::verification_scope::check_id_for("shell_exec", &combined);
    crate::agent::verification_scope::check_id_skips_requested_tests(&check_id)
}

/// Classify a verification command by kind. `None` when it is not verification
/// at all.
pub(crate) fn shell_command_verification_kind(command: &str) -> Option<VerificationKind> {
    if !shell_command_is_verification(command) {
        return None;
    }
    let folded = fold_posix_backslash_lf_continuations(command);
    let raw_trimmed = folded.trim();
    let normalized = raw_trimmed.to_lowercase();
    // Resolve across authoritative non-noop runner-prefix segments using the
    // same skip/noop set and rank hierarchy as `verification_scope::check_id_for`:
    // skip/noop segments (`go test -c`, `mvn test -DskipTests`, `--collect-only`,
    // `--no-run`, `--dry-run`, …) are dropped so a later compile/lint runner
    // (`go test -c && go vet ./...`, `mvn test -DskipTests && cargo clippy`)
    // classifies as `CompileOrLint`, while a real test-suite runner (`cargo check
    // && cargo test`, `cargo test && cargo check`) outranks compile prechecks
    // and classifies as `TestExecution`. Segments that only qualify through the
    // script-interpreter / deliverable-script FALLBACKS are decided as a whole
    // command below (a `bash deploy.sh` smoke segment must never flip a compound
    // command to TestExecution on its own).
    let raw_op_segments = shell_segments_with_operators(raw_trimmed);
    let lower_op_segments: Vec<(String, String)> = raw_op_segments
        .iter()
        .map(|(op, seg)| (op.clone(), seg.to_lowercase()))
        .collect();
    let mut prior_exports: Vec<&str> = Vec::new();
    let mut saw_compile = false;
    let mut saw_smoke_run = false;
    let mut saw_test_execution = false;

    for (i, (_, raw_seg)) in raw_op_segments.iter().enumerate() {
        let raw_seg_trimmed = raw_seg.trim();
        if raw_seg_trimmed.is_empty() {
            continue;
        }
        let lower_seg = lower_op_segments[i].1.trim();
        if matches!(first_shell_word(lower_seg), Some("export" | "unset")) {
            prior_exports.push(raw_seg_trimmed);
            continue;
        }
        let Some(prefix) = segment_verification_prefix(lower_seg, VERIFICATION_PREFIXES) else {
            continue;
        };
        if segment_is_info_only_invocation(lower_seg, prefix)
            || segment_has_noop_with_exports(&prior_exports, raw_seg_trimmed)
            || !runner_status_is_authoritative(&lower_op_segments, i)
        {
            continue;
        }
        // Match against the program actually run, wrappers stripped:
        // `CARGO_TERM_COLOR=never cargo check` and `/usr/bin/cargo check`
        // classify exactly like `cargo check`. starts_with on the raw
        // segment let env-wrapped compiles fall through to the runner branch
        // below and earn TestExecution credit (review finding #1).
        let run_command = strip_leading_wrappers(lower_seg);
        if COMPILE_OR_LINT_PREFIXES
            .iter()
            .any(|cp| run_command_matches_compile_prefix(run_command, cp))
        {
            saw_compile = true;
        } else if SMOKE_RUN_PREFIXES
            .iter()
            .any(|sp| run_command_matches_compile_prefix(run_command, sp))
        {
            saw_smoke_run = true;
        } else {
            saw_test_execution = true;
        }
        // Fallback-only segments (test scripts, inline asserts, deliverable
        // smoke runs) are handled by the whole-command classifier below.
    }
    if saw_test_execution {
        Some(VerificationKind::TestExecution)
    } else if saw_compile
        || COMPILE_OR_LINT_PREFIXES.iter().any(|prefix| {
            run_command_matches_compile_prefix(strip_leading_wrappers(&normalized), prefix)
        })
    {
        Some(VerificationKind::CompileOrLint)
    } else if saw_smoke_run {
        Some(VerificationKind::SmokeRun)
    } else {
        // No runner prefix matched; the command qualified through the
        // script-interpreter / deliverable-script fallbacks. Tests and
        // explicit-result deliverable checks are TestExecution; a bare
        // exit-0 deliverable run is only a SmokeRun (P1 review finding).
        if script_runner_status_is_authoritative(&lower_op_segments)
            || deliverable_check_status_is_authoritative(&lower_op_segments)
        {
            Some(VerificationKind::TestExecution)
        } else {
            Some(VerificationKind::SmokeRun)
        }
    }
}

pub(crate) fn shell_command_is_verification(command: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(command);
    let raw_trimmed = folded.trim();
    if raw_trimmed.is_empty() {
        return false;
    }

    // A verification prefix only counts when it appears in a pipeline segment
    // whose FIRST shell word (after optional `sudo` / `env` / `VAR=value`
    // prefixes) is the runner for that prefix. Substring matching alone
    // credited `echo cargo test` as a real verification run (AGENTS.md rule
    // 3: honest status over optimistic success).
    //
    // Verification CREDIT requires the runner's exit status to be
    // authoritative for the command's final status (review finding:
    // `cargo test; true`, `cargo test || echo done`, and `true || cargo test`
    // earned credit while failing or never executing). The command may still
    // EXECUTE — this gate only decides what the ledger may trust.
    let raw_segments = shell_segments_with_operators(raw_trimmed);
    let lower_segments: Vec<(String, String)> = raw_segments
        .iter()
        .map(|(op, seg)| (op.clone(), seg.to_lowercase()))
        .collect();
    let mut prior_exports: Vec<&str> = Vec::new();
    let mut has_authoritative_runner = false;
    for (i, (_, raw_seg)) in raw_segments.iter().enumerate() {
        let raw_seg_trimmed = raw_seg.trim();
        let lower_seg = lower_segments[i].1.as_str();
        if matches!(first_shell_word(lower_seg.trim()), Some("export" | "unset")) {
            prior_exports.push(raw_seg_trimmed);
            continue;
        }
        if let Some(prefix) = segment_verification_prefix(lower_seg, VERIFICATION_PREFIXES) {
            if !segment_is_info_only_invocation(lower_seg, prefix)
                && !segment_has_noop_with_exports(&prior_exports, raw_seg_trimmed)
                && runner_status_is_authoritative(&lower_segments, i)
            {
                has_authoritative_runner = true;
                break;
            }
        }
    }

    has_authoritative_runner
        || script_runner_status_is_authoritative(&lower_segments)
        || deliverable_check_status_is_authoritative(&lower_segments)
        || deliverable_smoke_status_is_authoritative(&lower_segments)
}

/// A recognized verification runner IS invoked in command position, but the
/// command's final exit status is not the runner's: a pipeline or a `;`/`||`
/// chain masks it (`cargo test 2>&1 | grep 'test result'`, `cargo test |
/// true`, `cargo test; true`). Such a run earns no exit-status credit — but
/// its captured output may still carry unambiguous evidence, which
/// [`runner_output_proves_success`] / [`runner_output_proves_failure`] read.
///
/// Returns false for commands whose runner status IS authoritative (those
/// take the ordinary credit path), for info-only invocations (`cargo test
/// --help`), and for no-op runs (`--no-run`, `--collect-only`, …).
pub(crate) fn shell_command_is_masked_verification(command: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(command);
    let raw_trimmed = folded.trim();
    if raw_trimmed.is_empty() {
        return false;
    }
    if shell_command_is_verification(raw_trimmed) {
        return false;
    }
    let raw_segments = shell_segments_with_operators(raw_trimmed);
    let mut prior_exports: Vec<&str> = Vec::new();
    for (_, raw_seg) in &raw_segments {
        let raw_seg_trimmed = raw_seg.trim();
        let lower_seg = raw_seg_trimmed.to_lowercase();
        if matches!(first_shell_word(&lower_seg), Some("export" | "unset")) {
            prior_exports.push(raw_seg_trimmed);
            continue;
        }
        if let Some(prefix) = segment_verification_prefix(&lower_seg, VERIFICATION_PREFIXES) {
            if !segment_is_info_only_invocation(&lower_seg, prefix)
                && !segment_has_noop_with_exports(&prior_exports, raw_seg_trimmed)
            {
                return true;
            }
        }
    }
    false
}

/// Is this segment a (non-info-only) verification runner whose OUTPUT may be
/// read as evidence — a runner prefix in command position, or a test script?
fn segment_is_output_runner(
    prior_exports: &[&str],
    raw_segment: &str,
    lower_segment: &str,
) -> bool {
    if segment_has_noop_with_exports(prior_exports, raw_segment) {
        return false;
    }
    match segment_verification_prefix(lower_segment, VERIFICATION_PREFIXES) {
        Some(prefix) => !segment_is_info_only_invocation(lower_segment, prefix),
        None => segment_runs_test_script(lower_segment),
    }
}

/// Does this segment divert stdout or stderr away from the tool result?
/// Every unquoted `>` counts (`> o`, `>> o`, `1> o`, `2> o`, `&> o`, `>&-`,
/// `2>/dev/null`) EXCEPT a pure descriptor duplication onto the other
/// captured stream (`2>&1`, `1>&2`, `>&2`), which keeps every line in the
/// captured output. Fail-closed: `2>/dev/null` hides compile errors and
/// panics, so it diverts too.
fn segment_diverts_output(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\\' if !in_single => {
                i += 2;
                continue;
            }
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'>' if !in_single && !in_double => {
                let dup_to_captured = bytes.get(i + 1) == Some(&b'&')
                    && matches!(bytes.get(i + 2), Some(b'1') | Some(b'2'))
                    && !bytes.get(i + 3).is_some_and(|c| c.is_ascii_digit());
                if !dup_to_captured {
                    return true;
                }
                i += 3;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// A pipeline stage downstream of the runner that passes every line through
/// to the tool result unmodified: `tee [-a|-i|-p] FILE…` (copies to files,
/// stdout still flows) or bare `cat` / `cat -`. `cat FILE` would print the
/// file instead of the runner's stream, so it is not transparent. Any output
/// diversion on the stage itself (`tee o > /dev/null`) disqualifies it.
fn segment_is_transparent_stage(segment: &str) -> bool {
    if segment_diverts_output(segment) {
        return false;
    }
    let words: Vec<&str> = segment.split_whitespace().collect();
    match words.first().copied() {
        Some("tee") => words[1..]
            .iter()
            .all(|w| !w.starts_with('-') || matches!(*w, "-a" | "--append" | "-i" | "-p")),
        Some("cat") => words[1..].iter().all(|w| matches!(*w, "-" | "-u")),
        _ => false,
    }
}

/// A non-runner segment that cannot put runner-shaped text into the tool
/// result: directory changes, environment builtins, `true`/`false`/`:`,
/// `exit`, `sleep`, and a literal `echo` carrying no outcome vocabulary and
/// no expansion/escape (`echo done`). Everything else — including `printf`,
/// `echo "test result: ok"`, a second runner, `grep … o` on a log file —
/// could add or fabricate success-shaped lines.
fn segment_is_output_neutral(segment: &str) -> bool {
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        return true;
    }
    let word = first_shell_word(trimmed).unwrap_or("");
    match word {
        "cd" | "pushd" | "popd" | "true" | "false" | ":" | "exit" | "export" | "set" | "unset"
        | "sleep" => true,
        "echo" => {
            let lower = trimmed.to_lowercase();
            let without_exit_status = lower.replace("$?", "").replace("${?}", "");
            !without_exit_status.contains('$')
                && !lower.contains('`')
                && !lower.contains('\\')
                && !["ok", "pass", "fail", "result", "error", "success"]
                    .iter()
                    .any(|w| lower.contains(w))
        }
        _ => false,
    }
}

/// Does the verification runner's output reach the tool result UNFILTERED —
/// the only condition under which captured output may substitute for a
/// masked exit status as SUCCESS evidence?
///
/// Requirements (fail-closed, AGENTS.md rule 3):
/// - exactly one runner segment (two runners' outputs mix: one suite's
///   `test result: ok` can sit beside another's unlabelled error);
/// - the runner segment diverts neither stream (`cargo test > o`,
///   `cargo test > o 2>&1`, `pytest 2>/dev/null` all fail);
/// - every downstream pipeline stage is transparent (`tee FILE`, bare
///   `cat`) — `grep` of any kind (`grep 'test result'`, `grep -m1`,
///   `grep -E 'test result: o.'`), `head`, `tail`, `sort`, `awk`, … can drop
///   the failing lines while keeping a passing one;
/// - every other segment is output-neutral, so a later `grep 'test result:
///   ok' o` / `cat o` / `echo '3 passed'` cannot contribute success-shaped
///   text that the runner never printed to the result.
pub(crate) fn runner_output_reaches_result_unfiltered(command: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(command);
    let raw_trimmed = folded.trim();
    if raw_trimmed.is_empty() {
        return false;
    }
    let raw_segments = shell_segments_with_operators(raw_trimmed);
    let segments: Vec<(String, String)> = raw_segments
        .iter()
        .map(|(op, seg)| (op.clone(), seg.to_lowercase()))
        .collect();
    let mut prior_exports: Vec<&str> = Vec::new();
    let mut runners: Vec<usize> = Vec::new();
    for (i, (_, raw_seg)) in raw_segments.iter().enumerate() {
        let raw_seg_trimmed = raw_seg.trim();
        let lower_seg = segments[i].1.as_str();
        if matches!(first_shell_word(lower_seg.trim()), Some("export" | "unset")) {
            prior_exports.push(raw_seg_trimmed);
            continue;
        }
        if segment_is_output_runner(&prior_exports, raw_seg_trimmed, lower_seg) {
            runners.push(i);
        }
    }
    let [runner_idx] = runners.as_slice() else {
        return false;
    };
    let runner_idx = *runner_idx;
    if segment_diverts_output(&segments[runner_idx].1) {
        return false;
    }
    let mut j = runner_idx + 1;
    while let Some((op, stage)) = segments.get(j) {
        if op.trim() != "|" {
            break;
        }
        if !segment_is_transparent_stage(stage.trim()) {
            return false;
        }
        j += 1;
    }
    let runner_pipeline = runner_idx..j;
    // Every other segment — including an upstream stage piped INTO the
    // runner, whose stderr still reaches the result — must be neutral.
    segments
        .iter()
        .enumerate()
        .all(|(i, (_, segment))| runner_pipeline.contains(&i) || segment_is_output_neutral(segment))
}

/// Did the tool deliver the command's COMPLETE output? A paginated page with
/// more to come (`has_more`), a page starting past offset 0, a pty
/// `[output truncated …]` marker, or a result that is not a well-formed JSON
/// object (e.g. the checkpoint log's 1000-char head truncation) all mean the
/// failing tail of a multi-suite run may be missing — so an early
/// `test result: ok` in the visible head proves nothing.
pub(crate) fn tool_result_output_is_complete(result: &str) -> bool {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(result)
    else {
        return false;
    };
    map.iter().all(|(key, value)| {
        if matches!(
            key.as_str(),
            "truncated"
                | "capture_truncated"
                | "stdout_truncated"
                | "stderr_truncated"
                | "stdout_capture_truncated"
                | "stderr_capture_truncated"
        ) && value.as_bool() == Some(true)
        {
            return false;
        }
        if key.ends_with("pagination") {
            let has_more = value
                .get("has_more")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let capture_truncated = value
                .get("capture_truncated")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let offset = value
                .get("offset")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            return !has_more && !capture_truncated && offset == 0;
        }
        match value.as_str() {
            Some(text) => !text.contains("[output truncated"),
            None => true,
        }
    })
}

/// The single success-credit rule for a MASKED verification run (exit status
/// not authoritative): the runner's output reached the tool result
/// unfiltered and complete, and it carries an unambiguous success marker with
/// no failure marker. Used by the dispatcher's credit path and by both
/// checkpoint-scan paths so they cannot drift apart (AGENTS.md rule 5).
pub(crate) fn masked_run_output_proves_success(command: &str, result: &str) -> bool {
    runner_output_reaches_result_unfiltered(command)
        && tool_result_output_is_complete(result)
        && runner_output_proves_success(result)
}

/// The `N failed` count directly preceding a "failed" summary word, when the
/// word is part of a `<digits> failed` tally. `"10 failed"` parses as 10
/// (the digit walk is unbounded), so the `"0 failed"` substring trap cannot
/// read a real failure as a zero-failure summary. Used for every
/// `<digits> <word>` tally (`passed`, `passing`, `failing`, `error`).
fn failed_count_before(lower: &str, abs: usize) -> Option<u64> {
    let bytes = lower.as_bytes();
    if abs == 0 || bytes[abs - 1] != b' ' {
        return None;
    }
    let mut start = abs - 1;
    while start > 0 && bytes[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if start == abs - 1 {
        return None;
    }
    // The digits must start at a token boundary (start of string, whitespace,
    // or punctuation like `(`, `[`, `,`, `;`). If preceded by `=` or an
    // identifier character (e.g. `passed=14 failed=0`), `14` belongs to
    // `passed=14`, not `failed`.
    if start > 0
        && !matches!(
            bytes[start - 1],
            b' ' | b'\t' | b'\n' | b'\r' | b'(' | b'[' | b',' | b';'
        )
    {
        return None;
    }
    lower[start..abs - 1].parse().ok()
}

/// Every `<digits> <word>` tally in `lower` (e.g. all `N passed` counts).
fn tallies_before(lower: &str, word: &str) -> Vec<u64> {
    let mut counts = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(word) {
        let abs = from + rel;
        if let Some(n) = failed_count_before(lower, abs) {
            counts.push(n);
        }
        from = abs + 1;
    }
    counts
}

fn strip_ansi_escapes(text: &str) -> String {
    if !text.contains('\x1b') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\x1b' && bytes.get(i + 1) == Some(&b'[') {
            i += 2;
            while i < bytes.len() && !(0x40..=0x7E).contains(&bytes[i]) {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn kv_tallies_after(lower: &str, key_prefix: &str) -> Vec<u64> {
    let bytes = lower.as_bytes();
    let mut from = 0usize;
    let mut counts = Vec::new();
    while let Some(rel) = lower[from..].find(key_prefix) {
        let abs = from + rel;
        let boundary_ok = abs == 0
            || matches!(
                bytes[abs - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'(' | b'[' | b',' | b';'
            );
        if boundary_ok {
            let val_start = abs + key_prefix.len();
            let mut val_end = val_start;
            while val_end < bytes.len() && bytes[val_end].is_ascii_digit() {
                val_end += 1;
            }
            if let Some(n) = (val_end > val_start)
                .then(|| lower[val_start..val_end].parse::<u64>().ok())
                .flatten()
            {
                counts.push(n);
            }
        }
        from = abs + 1;
    }
    counts
}

fn kv_tally_positive(lower: &str, key_prefix: &str) -> bool {
    kv_tallies_after(lower, key_prefix).iter().any(|&n| n > 0)
}

/// The runner's captured output inside a tool result: the `stdout`,
/// `stderr` and `output` strings of a JSON-object result, joined by
/// newlines. Line-anchored markers (unittest's lone `OK`, go's `ok  \tpkg`)
/// need real lines — a JSON-encoded result carries them as `\n` escapes —
/// and unittest prints its summary on STDERR, so both streams are read. A
/// result that is not such an object is read as raw text.
fn captured_runner_output(result: &str) -> String {
    let raw = if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(result) {
        let streams: Vec<&str> = ["stdout", "stderr", "output"]
            .iter()
            .filter_map(|key| map.get(*key).and_then(Value::as_str))
            .collect();
        if !streams.is_empty() {
            streams.join("\n")
        } else {
            result.to_string()
        }
    } else {
        result.to_string()
    };
    strip_ansi_escapes(&raw)
}

/// The `N` in a Python unittest `Ran N test(s) in …` summary line.
fn unittest_ran_count(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("Ran ")?;
    let (count, tail) = rest.split_once(' ')?;
    if !(tail.starts_with("test in ") || tail.starts_with("tests in ")) {
        return None;
    }
    count.parse().ok()
}

/// A `go test` package-pass line: `ok  \t<pkg>\t<duration>` (or
/// `(cached)`). The literal `ok` must be followed by whitespace and the line
/// must carry go's tab-separated package column, so a bare `ok` or prose
/// (`ok fine`) never matches.
fn is_go_test_ok_line(line: &str) -> bool {
    line.strip_prefix("ok")
        .is_some_and(|rest| rest.starts_with([' ', '\t']) && rest.contains('\t'))
        && line
            .split('\t')
            .nth(1)
            .is_some_and(|pkg| !pkg.trim().is_empty())
}

/// A `node --test` summary count: TAP `# pass 5` / `# fail 0`, or the spec
/// reporter's `ℹ pass 5` / `ℹ fail 0`.
fn tap_count(line: &str, word: &str) -> Option<u64> {
    line.strip_prefix("# ")
        .or_else(|| line.strip_prefix("\u{2139} "))?
        .strip_prefix(word)?
        .strip_prefix(' ')?
        .trim()
        .parse()
        .ok()
}

/// Line-anchored runner failure markers, matched on the runner's ORIGINAL
/// casing (the runners print them in upper case; prose rarely does):
///
/// - unittest: `FAILED (failures=…)` / `FAILED (errors=…)` summary and the
///   per-test `FAIL: test_x` / `ERROR: test_x` headers;
/// - go test: `--- FAIL: TestX`, `FAIL\t<pkg>`, a lone `FAIL`;
/// - jest/vitest: `FAIL src/x.test.js` file headers;
/// - node TAP: a nonzero `# fail N`.
fn line_proves_runner_failure(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("FAILED (")
        || trimmed.starts_with("FAIL: ")
        || trimmed.starts_with("ERROR: test")
        || trimmed.starts_with("--- FAIL")
        || trimmed == "FAIL"
        || trimmed.starts_with("FAIL\t")
        || trimmed.starts_with("FAIL ")
        || tap_count(trimmed, "fail").is_some_and(|n| n > 0)
}

/// Unambiguous runner-FAILURE evidence in captured output: a failing libtest
/// summary, a rustc diagnostic, a cargo compile failure, a panic, a nonzero
/// `N failed` / `N failing` tally (libtest, pytest, jest, vitest, mocha), or a line-anchored unittest / go test / jest / TAP
/// failure marker ([`line_proves_runner_failure`]). Each marker is specific
/// enough that a passing run never prints it, so recording the failure is
/// safe.
pub(crate) fn runner_output_proves_failure(output: &str) -> bool {
    let text = captured_runner_output(output);
    let lower = text.to_lowercase();
    if lower.contains("test result: failed")
        || lower.contains("failures:")
        || lower.contains("error[e")
        || lower.contains("error: aborting")
        || lower.contains("error: could not compile")
        || lower.contains("panicked at")
    {
        return true;
    }
    if ["failed", "failing"]
        .iter()
        .any(|word| tallies_before(&lower, word).iter().any(|&n| n > 0))
        || ["failed=", "failures="]
            .iter()
            .any(|kv| kv_tally_positive(&lower, kv))
    {
        return true;
    }
    text.lines().any(line_proves_runner_failure)
}

/// Unambiguous runner-SUCCESS evidence in captured output, for runs whose
/// exit status was masked by a pipeline or connector (see
/// [`shell_command_is_masked_verification`]). Fail-closed (AGENTS.md rule 3):
/// only these success markers count —
///
/// - `N passed`, N > 0       (libtest / pytest / jest / vitest summaries;
///   `test result: ok` and `0 failed` alone are not credit — a libtest
///   binary that ran nothing prints both),
/// - `N passing`, N > 0      (mocha),
/// - `Ran N tests in …` (N > 0) PLUS a line that is exactly `OK` or starts
///   `OK (` (`OK (skipped=1)`) — Python unittest; `Ran` alone is not a
///   verdict and a lone `OK` is not a unittest summary,
/// - an `ok  \t<pkg>` line   (go test),
/// - `# pass N` (N > 0) PLUS `# fail 0` (node --test TAP summary),
///
/// and ANY failure-shaped content vetoes the credit — every
/// [`runner_output_proves_failure`] marker, a bare `failed` word (grep
/// matching `test result` prints the FAILED line too), a nonzero error
/// tally, and a Python traceback — so output bearing both a success marker
/// and a failure marker earns nothing.
pub(crate) fn runner_output_proves_success(output: &str) -> bool {
    // A run that executed zero tests (`test result: ok. 0 passed; 0 failed`,
    // pytest `no tests ran`, go `[no tests to run]`, jest `No tests found`)
    // carries success-shaped text but proves nothing (AGENTS.md rule 3).
    if runner_output_proves_no_tests_ran(output) {
        return false;
    }
    let text = captured_runner_output(output);
    let lower = text.to_lowercase();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("failed") {
        let abs = from + rel;
        // A nonzero count or a bare "failed" vetoes the credit; `0 failed`
        // is neutral.
        if failed_count_before(&lower, abs) != Some(0) {
            return false;
        }
        from = abs + 1;
    }
    let positive_tally = |word: &str| tallies_before(&lower, word).iter().any(|&n| n > 0);
    // pytest reports collection/fixture errors as `N error(s)` beside
    // `M passed` with no "failed" word (`2 passed, 1 error in 0.1s`): a
    // nonzero error tally vetoes the credit.
    if positive_tally("error")
        || runner_output_proves_failure(output)
        || lower.contains("traceback (most recent call last)")
    {
        return false;
    }
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let unittest_ok = lines
        .iter()
        .any(|line| unittest_ran_count(line).is_some_and(|n| n > 0))
        && lines
            .iter()
            .any(|line| *line == "OK" || line.starts_with("OK ("));
    let go_ok = text
        .lines()
        .any(|line| is_go_test_ok_line(line) && !go_ok_line_ran_nothing(line));
    let tap_ok = lines
        .iter()
        .any(|line| tap_count(line, "pass").is_some_and(|n| n > 0))
        && lines.iter().any(|line| tap_count(line, "fail") == Some(0));
    // `test result: ok` and a `0 failed` tally are NOT success markers on
    // their own: libtest prints both for a binary that ran nothing. The
    // libtest/pytest/jest/vitest credit is the executed-test tally `N passed`
    // (N > 0), which every passing libtest summary carries.
    positive_tally("passed") || positive_tally("passing") || unittest_ok || go_ok || tap_ok
}

/// A go `ok  \t<pkg>\t<dur> [no tests to run]` line: the package passed
/// because a `-run` filter matched no test in it.
fn go_ok_line_ran_nothing(line: &str) -> bool {
    line.contains("[no tests to run]")
}

/// Unambiguous evidence that a test runner finished WITHOUT EXECUTING ANY
/// TEST — the classic case being a mistyped filter (`cargo test typo`
/// exits 0 with `running 0 tests` in every binary). Such a run is neither a
/// pass nor a failure of the code: it must earn no verification credit, and
/// recording it as a failure would park a check that never ran (the same
/// reasoning as the 126/127 "could not execute" skip).
///
/// Recognised zero-execution markers:
/// - a structured `cargo_test` result with `no_tests_ran: true`;
/// - libtest `test result:` summaries whose `N passed` tallies sum to zero;
/// - pytest `no tests ran` / an `N deselected` with nothing passed;
/// - unittest `Ran 0 tests` / `NO TESTS RAN`;
/// - go `[no test files]` / `[no tests to run]` / `testing: warning: no
///   tests to run` with no package that actually ran tests;
/// - jest `No tests found`, vitest `No test files found`;
/// - mocha `0 passing` / `No test files found`, node TAP `# tests 0`;
/// - ava `Couldn't find any files to test`.
///
/// Any failure marker or any evidence of an executed test (a positive
/// `passed`/`passing` tally, `Ran N` with N > 0, a go `ok` line that ran
/// tests, a positive TAP `# pass`) vetoes the verdict, so a multi-binary run
/// where only the doc-tests were empty still counts as having run tests.
pub(crate) fn runner_output_proves_no_tests_ran(output: &str) -> bool {
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(output) {
        if map.get("no_tests_ran").and_then(Value::as_bool) == Some(true) {
            return true;
        }
    }
    if runner_output_proves_failure(output) {
        return false;
    }
    let text = captured_runner_output(output);
    let lower = text.to_lowercase();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let positive_tally = |word: &str| tallies_before(&lower, word).iter().any(|&n| n > 0);
    let zero_tally = |word: &str| tallies_before(&lower, word).contains(&0);

    let executed = positive_tally("passed")
        || positive_tally("passing")
        || kv_tally_positive(&lower, "passed=")
        || lines
            .iter()
            .any(|line| unittest_ran_count(line).is_some_and(|n| n > 0))
        || text
            .lines()
            .any(|line| is_go_test_ok_line(line) && !go_ok_line_ran_nothing(line))
        || lines
            .iter()
            .any(|line| tap_count(line, "pass").is_some_and(|n| n > 0));
    if executed {
        return false;
    }

    // libtest: a `test result:` summary that carries its tallies, every
    // `N passed` being zero (checked above). A bare `test result: ok` with no
    // tally is ambiguous, not proof that nothing ran.
    (lines
        .iter()
        .any(|line| line.to_lowercase().starts_with("test result:"))
        && !tallies_before(&lower, "passed").is_empty())
        || lower.contains("no tests ran")
        || positive_tally("deselected")
        || lines.iter().any(|line| unittest_ran_count(line) == Some(0))
        || lower.contains("[no test files]")
        || lower.contains("[no tests to run]")
        || lower.contains("no tests to run")
        || lower.contains("no tests found")
        || lower.contains("no test files found")
        || lower.contains("couldn't find any files to test")
        || zero_tally("passing")
        || kv_tallies_after(&lower, "passed=").contains(&0)
        || kv_tallies_after(&lower, "tests=").contains(&0)
        || lines.iter().any(|line| tap_count(line, "tests") == Some(0))
}

/// Did this verification call run a TEST RUNNER that executed no test?
/// Only test-executing calls qualify (`cargo_test`, a shell command whose
/// [`VerificationKind`] is `TestExecution`): compile checks legitimately run
/// no tests and keep their compile credit, so a project with no tests at all
/// is still verifiable through `cargo check` & co.
pub(crate) fn verification_call_ran_no_tests(name: &str, args: &Value, result: &str) -> bool {
    let runs_tests = match name {
        "cargo_test" => true,
        "shell_exec" | "pty_shell" => {
            args.get("command")
                .and_then(Value::as_str)
                .is_some_and(|command| {
                    shell_command_verification_kind(command)
                        == Some(VerificationKind::TestExecution)
                })
        }
        _ => false,
    };
    runs_tests && runner_output_proves_no_tests_ran(result)
}

/// Mark a test-runner result that executed zero tests as NOT successful,
/// with an honest message, before the dispatcher derives `tool_success`
/// from it. A mistyped `cargo test <filter>` via shell exits 0; left alone,
/// every checkpoint-scan consumer of the logged success flag would credit
/// it as a green verification. Returns true when the result was annotated.
pub(crate) fn annotate_zero_test_verification(
    name: &str,
    args: &Value,
    result: &mut Value,
) -> bool {
    let args_str = serde_json::to_string(args).unwrap_or_default();
    if !tool_call_is_verification(name, &args_str) {
        return false;
    }
    let result_str = serde_json::to_string(&*result).unwrap_or_default();
    if !verification_call_ran_no_tests(name, args, &result_str) {
        return false;
    }
    if let Value::Object(map) = result {
        map.insert("success".to_string(), Value::Bool(false));
        map.insert("no_tests_ran".to_string(), Value::Bool(true));
        map.entry("message".to_string()).or_insert_with(|| {
            Value::String(
                "No tests ran: the test runner exited without executing a single test \
                 (a filter that matched nothing, or no test files). This is not a passing \
                 verification — fix the filter/path, or use a compile check if the project \
                 has no tests."
                    .to_string(),
            )
        });
        return true;
    }
    false
}

/// Why a masked verification run earned no success credit, phrased to
/// follow "the pipeline/connector masked the runner's exit status, and" in a
/// gate message. `None` when the run DID earn output credit.
///
/// Distinguishes the two gaps because their fixes differ: a filtered stream
/// (`| tail -5`, `| grep …`, `> log; cat log`) can never earn credit — a
/// filter can drop the failing lines — so the run must be repeated without
/// the filter; an unfiltered-but-masked run whose output simply carried no
/// recognised verdict should be rerun with an authoritative exit status.
pub(crate) fn masked_run_uncredited_reason(command: &str, result: &str) -> Option<&'static str> {
    if masked_run_output_proves_success(command, result) {
        return None;
    }
    Some(if !runner_output_reaches_result_unfiltered(command) {
        "its output was piped through a filter or redirected (`| tail`, `| grep`, `> file`), \
         which can drop the failing lines — filtered output never earns credit"
    } else if !tool_result_output_is_complete(result) {
        "its captured output was truncated or paginated, so a failing tail may be missing"
    } else {
        "its complete, unfiltered output carried no unambiguous success summary \
         (e.g. `test result: ok`, `N passed`, unittest `OK`)"
    })
}

/// The test-runner segment of `command`, in its ORIGINAL spelling, stripped
/// of pipes, `;`/`||` chains and output redirections — the form whose exit
/// status is authoritative. Leading `cd DIR &&` segments are kept so the
/// runner still runs where it did. `None` when no segment is a
/// [`VerificationKind::TestExecution`] runner (compile-only checks such as
/// `py_compile` / `cargo check` never qualify).
///
/// `python3 -m unittest discover -s tests 2>&1 | tail -5` →
/// `python3 -m unittest discover -s tests 2>&1`.
pub(crate) fn unmasked_test_runner_command(command: &str) -> Option<String> {
    let segments = shell_segments_with_operators(command);
    let mut export_prefixes_by_idx: Vec<Vec<&str>> = Vec::with_capacity(segments.len());
    let mut prior_exports: Vec<&str> = Vec::new();
    for (_, seg) in &segments {
        export_prefixes_by_idx.push(prior_exports.clone());
        let lower = seg.trim().to_lowercase();
        if matches!(first_shell_word(&lower), Some("export" | "unset")) {
            prior_exports.push(seg.trim());
        }
    }
    let runner_idx = segments
        .iter()
        .enumerate()
        .rposition(|(idx, (_, segment))| {
            let raw_trimmed = segment.trim();
            let lower = raw_trimmed.to_lowercase();
            match segment_verification_prefix(&lower, VERIFICATION_PREFIXES) {
                Some(prefix) => {
                    !segment_is_info_only_invocation(&lower, prefix)
                        && !segment_has_noop_with_exports(&export_prefixes_by_idx[idx], raw_trimmed)
                        && shell_command_verification_kind(raw_trimmed)
                            == Some(VerificationKind::TestExecution)
                }
                None => false,
            }
        })?;
    let runner = strip_output_redirections(segments[runner_idx].1.trim());
    if runner.is_empty() {
        return None;
    }
    // Keep a contiguous `cd DIR && … &&` prefix: the runner's own `&&`
    // connector and every earlier one must be `&&` and each earlier segment
    // a `cd`.
    let mut start = runner_idx;
    while start > 0
        && segments[start].0.trim() == "&&"
        && first_shell_word(segments[start - 1].1.trim()) == Some("cd")
    {
        start -= 1;
    }
    let mut parts: Vec<String> = segments[start..runner_idx]
        .iter()
        .map(|(_, segment)| segment.trim().to_string())
        .collect();
    parts.push(runner);
    Some(parts.join(" && "))
}

/// Drop output-diverting redirections from a single command segment (`>
/// o`, `>>o`, `2>/dev/null`, `&> log`), keeping descriptor duplication onto
/// the captured stream (`2>&1`). Word-level: good enough for advice text.
fn strip_output_redirections(segment: &str) -> String {
    const BARE_OPERATORS: &[&str] = &[">", ">>", "1>", "1>>", "2>", "2>>", "&>", "&>>"];
    let mut kept: Vec<&str> = Vec::new();
    let mut words = segment.split_whitespace();
    while let Some(word) = words.next() {
        if BARE_OPERATORS.contains(&word) {
            words.next(); // the redirection target
            continue;
        }
        if word.contains('>') && !matches!(word, "2>&1" | "1>&2" | ">&2") {
            continue;
        }
        kept.push(word);
    }
    kept.join(" ")
}

/// A verification segment that does NOT execute a deliverable script — the
/// SmokeRun arm's mutational signal, split off from the credit gate.
///
/// The credit gate grew a SmokeRun arm: a bare deliverable-script run
/// (`bash deploy.sh`) is now "verification" in credit terms — and those
/// exact runs are the most likely to write files. The mutational question
/// (Phi's `command_may_mutate`) must not inherit that widening, or every
/// deploy script reads as read-only and the new arm's mutational signal
/// never reaches OpaqueRun (`python3 fix.py && pytest -q` lost its
/// may_have_mutated flag). Runner prefixes, test scripts and syntax checks
/// keep their pre-existing verdict; deliverable-script executions — smoke
/// tier or checked tier — run arbitrary project code and may write.
pub(crate) fn shell_segment_is_verification_without_deliverable(segment: &str) -> bool {
    shell_command_is_verification(segment) && !segment_runs_deliverable_script(segment)
}

/// Does the runner segment's exit status determine the command's final
/// status? A preceding `||` can skip the runner outright (`true || cargo
/// test` exits 0 without running the test), and every operator after the
/// runner must be `&&` — the only connector under which overall success
/// implies the runner succeeded. `;` hands the final status to whatever runs
/// last (`cargo test; true`), `|` to the last pipeline stage (`cargo test |
/// true`), and `||` to the recovery command (`cargo test || echo done`).
fn runner_status_is_authoritative(segments: &[(String, String)], runner_idx: usize) -> bool {
    // The connector reaching the runner (stored on the runner's own entry)
    // plus any earlier connector: a `||` anywhere before the runner can skip
    // it entirely (`true || cargo test` exits 0 without running anything).
    if segments[..=runner_idx]
        .iter()
        .any(|(op, _)| op.contains("||"))
    {
        return false;
    }
    segments[runner_idx + 1..]
        .iter()
        .all(|(op, _)| op.trim() == "&&")
}

/// Script-interpreter fallback (`python3 -c 'assert …'`, `node test_x.js`,
/// `./test_x.py`) with the same authority requirement: every connector must
/// be `&&`, so overall success implies every segment — including the test
/// script — actually ran and passed. A masked or skipped assertion is not
/// evidence (review finding: the fallback sat outside the masking check).
/// Detection is scoped per segment with the interpreter in COMMAND position:
/// scanning the whole command credited prose like `echo python3 -c 'assert
/// …'` — the echo prints the text, nothing executes (external review
/// finding).
fn segment_is_pre_runner_setup(segment: &str) -> bool {
    let words: Vec<&str> = segment.split_whitespace().collect();
    match words.first().copied() {
        Some(
            "cd" | "pushd" | "popd" | "export" | "set" | "unset" | "chmod" | "echo" | "printf"
            | "true" | ":",
        ) => true,
        Some("bash" | "sh" | "zsh") => words.get(1).copied() == Some("-n"),
        _ => false,
    }
}

fn script_runner_status_is_authoritative(segments: &[(String, String)]) -> bool {
    segments.iter().enumerate().any(|(i, (_, segment))| {
        segment_runs_test_script(segment)
            && runner_status_is_authoritative(segments, i)
            && segments[..=i].iter().enumerate().all(|(j, (op, _))| {
                op.is_empty()
                    || op.trim() == "&&"
                    || (op.trim() == ";"
                        && j > 0
                        && segment_is_pre_runner_setup(&segments[j - 1].1))
            })
    })
}

/// Does this single segment execute a test script, with the interpreter (or
/// a direct `./test_x.py`-style path) as its first shell word? An info-only
/// invocation never does: `python3 -m unittest --help` and `python3
/// tests/test_x.py --help` print usage and exit 0 without running a test.
/// The runner-prefix route already refused them, but this fallback
/// re-admitted the same command and its pass cleared the runner's recorded
/// failure (review finding).
fn segment_runs_test_script(segment: &str) -> bool {
    let Some(word) = first_shell_word(segment) else {
        return false;
    };
    if segment_has_info_flag(segment, true) || segment_has_noop_verification_flag(segment) {
        return false;
    }
    let basename = word.rsplit('/').next().unwrap_or(word);
    let is_interpreter = basename.starts_with("python")
        || basename.starts_with("pypy")
        || matches!(
            basename,
            "node" | "nodejs" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh"
        );
    if is_interpreter {
        return shell_command_runs_test_script(segment)
            || segment_runs_inline_assert(segment, basename);
    }
    (word.starts_with("./") || word.starts_with('/')) && path_is_test_or_verify_script(word)
}

/// Inline-code fallback for VERIFICATION credit only: an interpreter in
/// command position whose `-c`/`-e`/`--eval` program text contains an
/// `assert` (`python3 -c 'assert add(2, 2) == 4'`).
///
/// Deliberately SEPARATE from `shell_command_runs_test_script`, which also
/// answers the observational classifier: inline code is arbitrary program
/// text (`python3 -c "open('f','w').write('x'); assert True"` writes a
/// file), so it must always count as a mutation and never run unapproved as
/// a read. `sh`/`bash` have no assert statement — `sh -c "… > app.py; :
/// assert"` is a write with an ignored word — so shells never qualify.
fn segment_runs_inline_assert(segment: &str, basename: &str) -> bool {
    if matches!(basename, "bash" | "sh") {
        return false;
    }
    let mut words = segment.split_whitespace();
    let has_inline_code = words
        .by_ref()
        .any(|word| matches!(word, "-c" | "-e" | "--eval"));
    has_inline_code && words.any(|word| word.contains("assert"))
}

/// Fallbacks for DELIVERABLE scripts — the standalone-script-verification
/// deadlock fix (review finding): a project with no test framework verifies
/// by running its own deliverable script (`bash deploy.sh`, `python3
/// solve.py`, `./generate.py`), and a clean run of it was refused because the
/// script's path is not test*/spec*. Only consulted when NO test-runner
/// prefix matched, so existing test-framework verdicts are untouched.
///
/// Deliberately SEPARATE from `shell_command_runs_test_script`: that one is
/// also consulted by the observational classifier, where crediting an
/// arbitrary script run as read-only would hide a mutating deliverable
/// (`bash deploy.sh` usually writes files) from mutation accounting. The
/// verification classifier alone credits deliverable runs.
///
/// Two credit tiers (P1 + HIGH follow-up review findings): a bare exit-0
/// deliverable run proves the process launched cleanly but asserts NOTHING
/// about its output — a SMOKE run, lesser credit than a test execution and
/// never labelled TestExecution. TestExecution requires a REAL check
/// construct, structurally coupled to the command's outcome: a predicate in
/// COMMAND position (grep/diff/cmp/comm/test/`[`/`[[`) whose failure gates
/// the chain's success (`python3 app.py && grep -q x out.txt`,
/// `python3 app.py | grep -q x`, `python3 app.py; [ $? -eq 0 ]`). Trigger
/// words inside QUOTED arguments or filler commands are not signals:
/// `python3 app.py && printf 'grep\n'` and a bare `rc=$?` capture check
/// nothing and stay smoke.
///
/// All-`&&` deliverable chain WITH a real check: every segment's failure
/// fails the chain, so a predicate segment's non-zero exit decides the
/// outcome → tests tier.
fn deliverable_check_status_is_authoritative(segments: &[(String, String)]) -> bool {
    if segments.iter().any(|(op, _)| op.contains("||")) {
        // `||` can skip the script or the check entirely — never evidence.
        return false;
    }
    if !segments
        .iter()
        .any(|(_, segment)| segment_runs_deliverable_script(segment))
    {
        return false;
    }
    let all_authoritative = segments
        .iter()
        .all(|(op, _)| op.is_empty() || op.trim() == "&&");
    if all_authoritative {
        return segments
            .iter()
            .any(|(_, segment)| segment_is_expected_result_checker(segment));
    }
    // `|`/`;` chain: the command's final status is the LAST segment's exit,
    // so a checker only decides the outcome when it IS last, or when every
    // segment after it is reached through `&&` — the one connector under
    // which overall success implies the checker ran and passed
    // (`cmd | grep -q x && echo pass`: the echo runs only when the grep
    // passed). A `;`/`|` segment after the checker hands the final status to
    // a command that always exits 0 (`python3 app.py; test 1 = 2; true`) —
    // the check's failure is masked and must not earn verification credit
    // (review finding #2). Unlike `cargo test | true`, this is about the
    // checker being decoupled from the outcome, not about masking a runner.
    segments.iter().enumerate().any(|(i, (_, segment))| {
        segment_is_expected_result_checker(segment)
            && segments[i + 1..].iter().all(|(op, _)| op.trim() == "&&")
    })
}

/// All-`&&` deliverable chain WITHOUT any real check: the run exited 0 but
/// nothing about its output was asserted → smoke tier.
fn deliverable_smoke_status_is_authoritative(segments: &[(String, String)]) -> bool {
    !segments
        .iter()
        .any(|(_, segment)| segment_is_expected_result_checker(segment))
        && segments.iter().enumerate().any(|(i, (_, segment))| {
            segment_runs_deliverable_script(segment)
                && runner_status_is_authoritative(segments, i)
                && segments[..=i].iter().enumerate().all(|(j, (op, _))| {
                    op.is_empty()
                        || op.trim() == "&&"
                        || (op.trim() == ";"
                            && j > 0
                            && segment_is_pre_runner_setup(&segments[j - 1].1))
                })
        })
}

/// Is this pipeline segment a real check construct — a predicate over the
/// command's exit status or output (grep/diff/cmp/comm/test/`[`/`[[`) in
/// COMMAND position? Quoted keywords and filler carry the words but never the
/// check: `printf 'grep\n'` and `echo "see diff docs"` are not checks.
fn segment_is_expected_result_checker(segment: &str) -> bool {
    let Some(word) = first_shell_word(segment) else {
        return false;
    };
    let basename = word.rsplit('/').next().unwrap_or(word);
    matches!(
        basename,
        "grep" | "egrep" | "fgrep" | "diff" | "cmp" | "comm" | "test" | "[" | "[["
    )
}

/// Does this single segment execute a deliverable script — an interpreter
/// with a script-file argument, or a direct `./script` — whose path is not
/// test*/spec* (those are the test-script predicate's job)?
fn segment_runs_deliverable_script(segment: &str) -> bool {
    if segment_has_noop_verification_flag(segment) {
        return false;
    }
    let Some(word) = first_shell_word(segment) else {
        return false;
    };
    let basename = word.rsplit('/').next().unwrap_or(word);
    let is_interpreter = basename.starts_with("python")
        || basename.starts_with("pypy")
        || matches!(
            basename,
            "node" | "nodejs" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh"
        );
    if is_interpreter {
        return shell_command_runs_deliverable_script(segment);
    }
    (word.starts_with("./") || word.starts_with('/')) && shell_path_is_deliverable_script(word)
}

/// A path names a deliverable script when it carries a known script extension
/// and is NOT a test* / spec* file. Test-named paths are the test-script
/// predicate's business and would otherwise be counted by both.
fn shell_path_is_deliverable_script(path: &str) -> bool {
    const SCRIPT_EXTENSIONS: &[&str] = &[
        "py", "pyw", "js", "mjs", "cjs", "ts", "rb", "pl", "pm", "php", "sh",
    ];
    let has_script_ext = path
        .rsplit_once('.')
        .map(|(_, ext)| SCRIPT_EXTENSIONS.contains(&ext))
        .unwrap_or(false);
    has_script_ext && !path_is_test_or_verify_script(path)
}

/// Interpreter-in-command-position scan for a DELIVERABLE script: the first
/// non-flag argument must be a script FILE. Inline `-c`/`-e`/`--eval` code
/// and `-m` module invocations are not script files (and are already handled
/// by the assert/`-m unittest`/`--test` test-script and prefix paths), so
/// they never earn deliverable credit.
fn shell_command_runs_deliverable_script(command: &str) -> bool {
    let tokens: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | '|' | '(' | ')'))
        .filter(|token| !token.is_empty())
        .collect();

    for (index, token) in tokens.iter().enumerate() {
        let basename = token.rsplit('/').next().unwrap_or(token);
        let is_interpreter = basename.starts_with("python")
            || basename.starts_with("pypy")
            || matches!(
                basename,
                "node" | "nodejs" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh"
            );
        if !is_interpreter {
            continue;
        }
        for arg in &tokens[index + 1..] {
            if matches!(*arg, "-c" | "-e" | "--eval" | "-m") {
                break;
            }
            if arg.starts_with('-') {
                continue;
            }
            if shell_path_is_deliverable_script(arg) {
                return true;
            }
            break;
        }
    }
    false
}

/// Split a shell command into segments at top-level connectors (`&&`, `||`,
/// `;`, `|`, background `&`, newlines), tracking single/double quotes so
/// connectors inside quoted code (`python3 -c "assert add(2, 2) == 4"; true`)
/// don't shred the analysis. An `&` that is part of a redirection (`2>&1`,
/// `>&2`, `&>file`, `&>>file`) is NOT a connector — it stays in the segment
/// text. Returns (operator_before, segment) pairs; the
/// first segment's operator is empty. Parens and subshells are left in the
/// segment text — only the status-connecting operators matter here.
fn shell_segments_with_operators(command: &str) -> Vec<(String, String)> {
    let folded = fold_posix_backslash_lf_continuations(command);
    let mut segments: Vec<(String, String)> = Vec::new();
    let mut cur = String::new();
    let mut pending_op = String::new();
    let mut stack = Vec::new();
    let chars: Vec<char> = folded.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if consume_nested_shell_context(&chars, &mut i, &mut stack, &mut cur) {
            continue;
        }
        let c = chars[i];
        match c {
            '&' => {
                if chars.get(i + 1) == Some(&'&') {
                    i += 2;
                    segments.push((std::mem::take(&mut pending_op), std::mem::take(&mut cur)));
                    pending_op = "&&".to_string();
                    continue;
                } else if (cur.ends_with('>') && !cur.ends_with("\\>"))
                    || chars.get(i + 1) == Some(&'>')
                {
                    // Redirection, not background: `2>&1` / `>&2` duplicate a
                    // descriptor and `&>file` / `&>>file` redirect both
                    // streams — the runner's exit status still governs the
                    // command's final status. Splitting on this `&` made
                    // `cargo test 2>&1` non-authoritative, so a correct test
                    // run never earned verification credit and the completion
                    // gate refused every final answer (review finding #3).
                    // `cmd & > log` (space before `>`) stays background.
                    cur.push(c);
                } else {
                    // Background: the runner detaches; final status belongs to
                    // whatever follows — same authority stance as `;`.
                    segments.push((std::mem::take(&mut pending_op), std::mem::take(&mut cur)));
                    pending_op = ";".to_string();
                }
            }
            '|' => {
                let op = if chars.get(i + 1) == Some(&'|') {
                    i += 2;
                    "||"
                } else {
                    i += 1;
                    "|"
                };
                segments.push((std::mem::take(&mut pending_op), std::mem::take(&mut cur)));
                pending_op = op.to_string();
                continue;
            }
            ';' | '\n' => {
                segments.push((std::mem::take(&mut pending_op), std::mem::take(&mut cur)));
                pending_op = ";".to_string();
            }
            '\r' => {
                if chars.get(i + 1) == Some(&'\n') {
                    i += 2;
                } else {
                    i += 1;
                }
                segments.push((std::mem::take(&mut pending_op), std::mem::take(&mut cur)));
                pending_op = ";".to_string();
                continue;
            }
            _ => cur.push(c),
        }
        i += 1;
    }
    segments.push((pending_op, cur));
    segments
}

/// First shell word of a pipeline segment, skipping leading `sudo`, `env`,
/// and `VAR=value` environment assignments (including quoted values).
pub(crate) fn first_shell_word(segment: &str) -> Option<&str> {
    let mut rest = segment.trim_start();
    while !rest.is_empty() {
        let end = next_shell_word_end(rest);
        let word = &rest[..end];
        let basename = word.rsplit('/').next().unwrap_or(word);
        if matches!(basename, "sudo" | "env") {
            rest = rest[end..].trim_start();
            continue;
        }
        if let Some((name, _)) = word.split_once('=') {
            if !name.is_empty()
                && !name.starts_with('-')
                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                rest = rest[end..].trim_start();
                continue;
            }
        }
        let unquoted = word.trim_matches(|c| c == '"' || c == '\'');
        return (!unquoted.is_empty()).then_some(unquoted);
    }
    None
}

/// Does this pipeline segment invoke a recognized verification runner as its
/// first shell word? Returns the matched prefix. The runner set is derived
/// from `verification_prefixes` (first token of each prefix); the existing
/// boundary matching then decides whether the full prefix (e.g. `cargo
/// test`, not `cargo add`) is present. Segments that merely PRINT a runner
/// command (`echo`, `printf`, `true`, `exit`) never count.
fn segment_verification_prefix<'p>(segment: &str, prefixes: &[&'p str]) -> Option<&'p str> {
    let word = first_shell_word(segment)?;
    let basename = word.rsplit('/').next().unwrap_or(word);
    if matches!(basename, "echo" | "printf" | "true" | "exit") {
        return None;
    }
    prefixes.iter().copied().find(|prefix| {
        let runner = prefix.split_whitespace().next().unwrap_or(prefix);
        let runner_basename = runner.rsplit('/').next().unwrap_or(runner);
        basename == runner_basename && command_contains_at_boundary(segment, prefix)
    })
}

/// Info-only runner invocations run no tests: `pytest --version`,
/// `go test -h`, `cargo test --help` (external review finding —
/// `pytest --version` earned verification credit). `--help` / `--version` /
/// `-h` end the run wherever they sit on the line (`cargo test --offline
/// --help` printed usage and was credited — review finding); the remaining
/// info words only apply when nothing else follows the matched runner
/// prefix, since `version` / `help` / `--list` also read as test filters and
/// test-binary arguments. A lone `--` separator is ignored (`npm test --
/// --version`).
fn segment_is_info_only_invocation(segment: &str, prefix: &str) -> bool {
    const INFO_FLAGS: &[&str] = &[
        "--version",
        "-V",
        "--help",
        "-h",
        "version",
        "help",
        "--collect-only",
        "--list",
        "--markers",
        "--fixtures",
    ];
    let Some(at) = segment.find(prefix) else {
        return false;
    };
    let rest = &segment[at + prefix.len()..];
    // `javac -h <dir>` writes native headers and `bash -h` / `sh -h` toggle
    // command hashing: `-h` is a real option there, not help.
    let dash_h_is_help = !matches!(prefix, "javac" | "bash -n" | "sh -n");
    if segment_has_info_flag(rest, dash_h_is_help) {
        return true;
    }
    let mut saw_info_flag = false;
    for tok in rest.split_whitespace() {
        if tok == "--" {
            continue;
        }
        if INFO_FLAGS.contains(&tok) {
            saw_info_flag = true;
        } else {
            return false;
        }
    }
    saw_info_flag
}

/// Does `--help`, `--version` or (when `dash_h_is_help`) `-h` appear anywhere
/// among the arguments? The program prints and exits before any test runs,
/// whatever else is on the line (`cargo test --offline --help`, `pytest
/// --version -x tests/`, `python3 tests/test_x.py --help`).
fn segment_has_info_flag(args: &str, dash_h_is_help: bool) -> bool {
    args.split_whitespace().any(|tok| match tok {
        "--help" | "--version" | "-V" | "--collect-only" | "--co" | "--fixtures" | "--markers" => {
            true
        }
        "-h" => dash_h_is_help,
        _ => false,
    })
}

/// True when the command's FIRST shell word (after optional `sudo` / `env` /
/// `VAR=value` prefixes) is a file-content reader: cat/head/tail/grep/less/
/// more/nl/tac/rg/diff/awk, or `sed -n`. Containing a reader token anywhere
/// used to credit `rm notes.txt`-style commands as a readback of the file
/// they destroy — the readback gate must see an actual reader in command
/// position (AGENTS.md rule 3: honest status over optimistic success).
pub(crate) fn shell_command_is_reader(command: &str) -> bool {
    let Some(word) = first_shell_word(command) else {
        return false;
    };
    let basename = word.rsplit('/').next().unwrap_or(word);
    if matches!(
        basename,
        "cat" | "head" | "tail" | "grep" | "less" | "more" | "nl" | "tac" | "rg" | "diff" | "awk"
    ) {
        return true;
    }
    // `sed` only reads-and-prints in its `-n` (quiet, explicit print) form.
    basename == "sed" && command.contains(" -n")
}

pub(crate) fn shell_command_runs_test_script(command: &str) -> bool {
    const SCRIPT_EXTENSIONS: &[&str] = &[
        "py", "pyw", "js", "mjs", "cjs", "ts", "rb", "pl", "pm", "php", "sh",
    ];
    let tokens: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | '|' | '(' | ')'))
        .filter(|token| !token.is_empty())
        .collect();

    for (index, token) in tokens.iter().enumerate() {
        let basename = token.rsplit('/').next().unwrap_or(token);
        let is_interpreter = basename.starts_with("python")
            || basename.starts_with("pypy")
            || matches!(
                basename,
                "node" | "nodejs" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh"
            );

        if is_interpreter {
            let mut iter = tokens[index + 1..].iter().peekable();
            while let Some(arg) = iter.next() {
                if matches!(*arg, "-c" | "-e" | "--eval") {
                    // Inline code is arbitrary program text, never a test
                    // script: this predicate also answers the observational
                    // classifier, and crediting `sh -c "… > app.py; : assert"`
                    // as read-only let a write run unapproved in headless
                    // auto-edit without advancing the mutation sequence.
                    // Verification credit for `python3 -c 'assert …'` is
                    // `segment_runs_inline_assert`'s, and that one is only
                    // consulted by the verification classifier.
                    return false;
                }
                if *arg == "-m" {
                    if let Some(mod_name) = iter.next() {
                        if mod_name.starts_with("unittest")
                            || mod_name.starts_with("pytest")
                            || *mod_name == "test"
                        {
                            return true;
                        }
                    }
                    continue;
                }
                if matches!(*arg, "--test" | "test") {
                    return true;
                }
                if arg.starts_with('-') {
                    continue;
                }
                let looks_like_path = arg.contains('/')
                    || arg
                        .rsplit_once('.')
                        .map(|(_, ext)| SCRIPT_EXTENSIONS.contains(&ext))
                        .unwrap_or(false);
                if looks_like_path && path_is_test_or_verify_script(arg) {
                    return true;
                }
                break;
            }
        } else if (token.starts_with("./") || token.starts_with('/'))
            && path_is_test_or_verify_script(token)
        {
            return true;
        }
    }
    false
}

fn path_is_test_or_verify_script(path: &str) -> bool {
    if Agent::gate_path_is_test(path) {
        return true;
    }
    let lower = path.trim_matches('"').to_ascii_lowercase();
    let basename = lower.rsplit('/').next().unwrap_or(lower.as_str());
    let stem = basename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(basename);
    stem == "verify"
        || stem.starts_with("verify_")
        || stem.starts_with("verify-")
        || stem.ends_with("_verify")
        || stem.ends_with("-verify")
}

pub(crate) fn command_contains_at_boundary(command: &str, prefix: &str) -> bool {
    let bytes = command.as_bytes();
    let mut from = 0;
    while let Some(rel) = command[from..].find(prefix) {
        let abs = from + rel;
        let before_ok = abs == 0
            || matches!(
                bytes[abs - 1],
                b' ' | b'/' | b'&' | b';' | b'|' | b'\t' | b'('
            );
        let after = abs + prefix.len();
        let after_ok = after >= command.len()
            || matches!(bytes[after], b' ' | b'-' | b';' | b'&' | b'|' | b'\t');
        if before_ok && after_ok {
            return true;
        }
        from = abs + 1;
    }
    false
}

fn ctest_tokens_have_show_only_flag(raw_tokens: &[String]) -> bool {
    let Some(first) = raw_tokens.first() else {
        return false;
    };
    let prog = first.rsplit('/').next().unwrap_or(first.as_str());
    if !prog.eq_ignore_ascii_case("ctest") {
        return false;
    }
    let mut idx = 1usize;
    while let Some(tok) = raw_tokens.get(idx).map(String::as_str) {
        if tok == "--" {
            break;
        }
        let lower = tok.to_ascii_lowercase();
        if lower == "--show-only" || lower.starts_with("--show-only=") {
            return true;
        }
        // Value-taking ctest options whose next word is an argument, not a flag.
        if matches!(
            tok,
            "-C" | "-R"
                | "-E"
                | "-L"
                | "-LE"
                | "-I"
                | "-D"
                | "-M"
                | "-T"
                | "-S"
                | "-SP"
                | "-O"
                | "-A"
                | "-j"
        ) || matches!(
            lower.as_str(),
            "--build-config"
                | "--tests-regex"
                | "--exclude-regex"
                | "--label-regex"
                | "--label-exclude"
                | "--output-log"
                | "--parallel"
                | "--timeout"
                | "--test-dir"
        ) {
            idx += 2;
            continue;
        }
        if tok == "-N"
            || (tok.starts_with('-')
                && !tok.starts_with("--")
                && tok.len() > 1
                && tok[1..].chars().all(|ch| matches!(ch, 'N' | 'V' | 'Q'))
                && tok[1..].contains('N'))
        {
            return true;
        }
        idx += 1;
    }
    false
}

fn segment_has_noop_verification_flag(segment: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(segment);
    let raw_trimmed = folded.trim();
    if raw_trimmed.is_empty() {
        return false;
    }
    let raw_unquoted = tokenize_shell_words_unquoted(strip_leading_wrappers(raw_trimmed));
    if ctest_tokens_have_show_only_flag(&raw_unquoted) {
        return true;
    }
    let c = raw_trimmed.to_lowercase();
    if [
        "--no-run",
        "--collect-only",
        "--collectonly",
        "--dry-run",
        "--show-only",
        "-run=^$",
        "-run='^$'",
        "-run=\"^$\"",
        "-run '^$'",
        "-run \"^$\"",
    ]
    .iter()
    .any(|flag| c.contains(flag))
    {
        return true;
    }
    let words: Vec<&str> = c.split_whitespace().collect();
    for (idx, &w) in words.iter().enumerate() {
        let unquoted = w.trim_matches(|ch| ch == '\'' || ch == '"');
        if matches!(
            unquoted,
            "--no-run"
                | "--collect-only"
                | "--collectonly"
                | "--co"
                | "--dry-run"
                | "--show-only"
                | "-run=^$"
        ) || unquoted.starts_with("--show-only=")
            || unquoted.ends_with("=--co")
        {
            return true;
        }
        if unquoted == "-run"
            && words
                .get(idx + 1)
                .is_some_and(|next| next.trim_matches(|ch| ch == '\'' || ch == '"') == "^$")
        {
            return true;
        }
    }
    if raw_trimmed.starts_with('{') {
        let cargo_id = crate::agent::verification_scope::check_id_for("cargo_test", raw_trimmed);
        return crate::agent::verification_scope::check_id_skips_requested_tests(&cargo_id);
    }
    let check_id = crate::agent::verification_scope::check_id_for("shell_exec", raw_trimmed);
    crate::agent::verification_scope::check_id_skips_requested_tests(&check_id)
}

fn segment_invokes_candidate_script(segment: &str) -> bool {
    let Some(word) = first_shell_word(segment) else {
        return false;
    };
    let basename = word.rsplit('/').next().unwrap_or(word);
    let is_interpreter = basename.starts_with("python")
        || basename.starts_with("pypy")
        || matches!(
            basename,
            "node" | "nodejs" | "deno" | "bun" | "ruby" | "perl" | "php" | "bash" | "sh"
        );
    if is_interpreter {
        return shell_command_runs_test_script(segment)
            || segment_runs_inline_assert(segment, basename)
            || shell_command_runs_deliverable_script(segment);
    }
    (word.starts_with("./") || word.starts_with('/'))
        && (path_is_test_or_verify_script(word) || shell_path_is_deliverable_script(word))
}

pub(crate) fn command_is_noop_verification(text: &str) -> bool {
    let folded = fold_posix_backslash_lf_continuations(text);
    let trimmed = folded.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Structured JSON arguments for `cargo_test` / `cargo_check` / `cargo_clippy`.
    if trimmed.starts_with('{') {
        return segment_has_noop_verification_flag(trimmed);
    }
    let raw_segments = split_shell_segments(trimmed);
    let mut prior_exports: Vec<&str> = Vec::new();
    let mut saw_noop_runner = false;
    let mut saw_real_runner = false;
    for raw_segment in &raw_segments {
        let raw_seg = raw_segment.trim();
        if raw_seg.is_empty() {
            continue;
        }
        let lower_seg = raw_seg.to_lowercase();
        if matches!(first_shell_word(&lower_seg), Some("export" | "unset")) {
            prior_exports.push(raw_seg);
            continue;
        }
        let matched_prefix = segment_verification_prefix(&lower_seg, VERIFICATION_PREFIXES);
        let invokes_script =
            matched_prefix.is_none() && segment_invokes_candidate_script(&lower_seg);
        if matched_prefix.is_none() && !invokes_script {
            continue;
        }
        if segment_has_noop_with_exports(&prior_exports, raw_seg) {
            saw_noop_runner = true;
            continue;
        }
        let is_info_only = match matched_prefix {
            Some(prefix) => segment_is_info_only_invocation(&lower_seg, prefix),
            None => segment_has_info_flag(&lower_seg, true),
        };
        if !is_info_only {
            saw_real_runner = true;
        }
    }
    saw_noop_runner && !saw_real_runner
}

pub(crate) fn tool_call_is_verification(name: &str, args_str: &str) -> bool {
    match name {
        "cargo_check" | "cargo_test" | "cargo_clippy" => !command_is_noop_verification(args_str),
        "shell_exec" | "pty_shell" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| {
                args.get("command")
                    .and_then(|value| value.as_str())
                    .map(shell_command_is_verification)
            })
            .unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn tool_call_is_observational(name: &str, args_str: &str) -> bool {
    match name {
        // `cargo clippy --fix` rewrites source; only a plain lint run observes.
        "cargo_clippy" => !serde_json::from_str::<Value>(args_str)
            .ok()
            .is_some_and(|args| cargo_clippy_applies_fixes(name, &args)),
        "cargo_fmt" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| args.get("check").and_then(Value::as_bool))
            .unwrap_or(false),
        "file_read"
        | "directory_tree"
        | "glob_find"
        | "grep_search"
        | "symbol_search"
        | "git_status"
        | "git_diff"
        | "git_log"
        | "tool_search"
        | "mobile_capability_matrix"
        | "mobile_app_compat_audit"
        | "access_check"
        | "schedule_list"
        | "schedule_check"
        | "cargo_check"
        | "cargo_test"
        | crate::tools::context::CONTEXT_BULK_READ
        | crate::tools::context::CONTEXT_SUMMARY
        | crate::tools::context::CONTEXT_STATUS
        | crate::tools::context::CONTEXT_FOCUS
        | crate::tools::context::CONTEXT_EVICT
        | crate::tools::context::CONTEXT_RECOMMEND
        | crate::tools::context::CONTEXT_LOAD_SKELETON => true,
        "shell_exec" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| {
                args.get("command")
                    .and_then(|value| value.as_str())
                    .map(shell_command_is_observational)
            })
            .unwrap_or(false),
        "subagent" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| {
                args.get("action")
                    .and_then(|value| value.as_str())
                    .map(|a| matches!(a.trim(), "list" | "status" | "logs"))
            })
            .unwrap_or(false),
        "schedule_run_due" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| args.get("dry_run").and_then(Value::as_bool))
            .unwrap_or(false),
        _ => false,
    }
}

pub(crate) fn tool_call_counts_as_state_change(name: &str, args_str: &str) -> bool {
    match name {
        "shell_exec" => serde_json::from_str::<Value>(args_str)
            .ok()
            .and_then(|args| {
                args.get("command")
                    .and_then(|value| value.as_str())
                    .map(|command| !shell_command_is_observational(command))
            })
            .unwrap_or(false),
        "cargo_check" | "cargo_test" => false,
        "cargo_clippy" => serde_json::from_str::<Value>(args_str)
            .ok()
            .is_some_and(|args| cargo_clippy_applies_fixes(name, &args)),
        _ => !tool_call_is_observational(name, args_str),
    }
}

pub(crate) fn read_tool_target(name: &str, args_str: &str) -> Option<String> {
    let args: Value = serde_json::from_str(args_str).ok()?;
    match name {
        // A file_read target includes its line range: paging through a large
        // file (`line_range` 1-200, then 200-400) is new ground, not a
        // re-read. On a small window an oversized read arrives as its first
        // chunk with an instruction to continue by range; keyed by path
        // alone, every next page counted as redundant and the read-loop
        // guard aborted the run with READ_LOOP_NO_EDIT (c24, 24k window, all
        // four validation rounds). An identical re-read (same path, same
        // range) is still redundant, so real thrashing still trips it.
        "file_read" => {
            let path = args.get("path").and_then(|v| v.as_str())?;
            match args.get("line_range").and_then(|r| r.as_array()) {
                Some(range) if range.len() == 2 => Some(format!(
                    "{path}#{}-{}",
                    range[0].as_i64().unwrap_or(0),
                    range[1].as_i64().unwrap_or(0)
                )),
                _ => Some(path.to_string()),
            }
        }
        "file_write" | "file_edit" | "file_delete" => args
            .get("path")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        "directory_tree" => args
            .get("path")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| {
                args.get("pattern")
                    .and_then(|v| v.as_str())
                    .map(|s| format!("tree:{}", s))
            }),
        "glob_find" => args
            .get("pattern")
            .and_then(|v| v.as_str())
            .map(|s| format!("glob:{}", s)),
        "grep_search" => args
            .get("pattern")
            .and_then(|v| v.as_str())
            .map(|s| format!("grep:{}", s)),
        "symbol_search" => args
            .get("query")
            .or_else(|| args.get("pattern"))
            .and_then(|v| v.as_str())
            .map(|s| format!("sym:{}", s)),
        _ => None,
    }
}

pub(crate) fn configured_vision_profile(
    config: &crate::config::Config,
) -> Option<&crate::config::ModelProfile> {
    config
        .models
        .get("vision")
        .filter(|profile| profile.supports_vision())
        .or_else(|| {
            config
                .resolve_model(None)
                .filter(|profile| profile.supports_vision())
        })
}

pub(crate) fn insert_missing_tool_arg(
    obj: &mut serde_json::Map<String, Value>,
    key: &str,
    value: Value,
) -> bool {
    match obj.get(key) {
        Some(existing) if !existing.is_null() => false,
        _ => {
            obj.insert(key.to_string(), value);
            true
        }
    }
}

pub(crate) fn inject_runtime_tool_defaults(
    config: &crate::config::Config,
    name: &str,
    args_str: &str,
) -> String {
    if !matches!(name, "vision_analyze" | "vision_compare") {
        return args_str.to_string();
    }

    let Some(profile) = configured_vision_profile(config) else {
        return args_str.to_string();
    };

    let Ok(mut args) = serde_json::from_str::<Value>(args_str) else {
        return args_str.to_string();
    };
    let Some(obj) = args.as_object_mut() else {
        return args_str.to_string();
    };

    let mut changed = false;
    changed |= insert_missing_tool_arg(obj, "endpoint", serde_json::json!(profile.endpoint));
    changed |= insert_missing_tool_arg(obj, "model", serde_json::json!(profile.model));
    changed |= insert_missing_tool_arg(obj, "max_tokens", serde_json::json!(profile.max_tokens));
    changed |= insert_missing_tool_arg(obj, "temperature", serde_json::json!(profile.temperature));
    changed |= insert_missing_tool_arg(obj, "detail", serde_json::json!("low"));

    if let Some(extra_body) = &profile.extra_body {
        changed |= insert_missing_tool_arg(obj, "extra_body", serde_json::json!(extra_body));
    }

    if changed {
        serde_json::to_string(&args).unwrap_or_else(|_| args_str.to_string())
    } else {
        args_str.to_string()
    }
}

#[cfg(test)]
mod p0_2_contract_classifier_tests {
    use super::*;
    use crate::session::checkpoint::ToolCallLog;

    fn log_call(tool_name: &str, arguments: &str, success: bool) -> ToolCallLog {
        ToolCallLog {
            timestamp: chrono::Utc::now(),
            tool_name: tool_name.to_string(),
            arguments: arguments.to_string(),
            result: Some("ok".to_string()),
            success,
            duration_ms: Some(1),
        }
    }

    #[test]
    fn read_and_return_prompts_classify_read_only_even_with_verb_substrings_in_paths() {
        for prompt in [
            "Read bench.txt and return only its contents.",
            "Read the bench file and return only its text.",
            "Read notes.txt.",
            "Read README.md.",
            "Read C:\\Users\\ivo\\write_bench\\fixture.txt and return only its contents.",
            "After the edit, read app.py once and stop if it contains return 2.",
        ] {
            assert!(
                !task_requires_mutation(prompt),
                "expected read-only classification for `{prompt}`"
            );
            assert!(
                task_is_read_only_inspection(prompt),
                "expected read-only inspection for `{prompt}`"
            );
            assert!(
                task_requests_raw_read_output(prompt),
                "expected raw read output (no citation caveat) for `{prompt}`"
            );
        }

        // Report prompts remain non-raw so citation-grounding report rules still apply.
        assert!(!task_requests_raw_read_output(
            "Read Cargo.toml and report the package name."
        ));

        // Code-edit phrasing with `return` MUST classify as requiring mutation.
        for mut_prompt in [
            "Change return 1 to return 2 in app.py. Do not rewrite the file.",
            "Replace return 1 with return 2 in app.py. Do not rewrite the file.",
            "Replace return 1 with return 2. Do not rewrite the file.",
            "Change return 1 to return 2 in app.py. A previous broad edit was rejected.",
            "Use file_edit to update app.py.",
        ] {
            assert!(
                task_requires_mutation(mut_prompt),
                "expected mutation-required classification for `{mut_prompt}`"
            );
            assert!(!task_is_read_only_inspection(mut_prompt));
        }
    }

    #[test]
    fn explicit_edit_contract_rejects_file_write_dropped_newline_and_corrupted_context_while_accepting_slq_recovery(
    ) {
        let prompt = "Replace return 1 with return 2 in app.py. Do not rewrite the file.";
        let contract = ExplicitEditContract::from_task(prompt).expect("contract extracted");
        assert_eq!(contract.required_tool, "file_edit");
        assert_eq!(contract.forbidden_tools, vec!["file_write".to_string()]);
        assert!(contract.forbid_full_rewrite);
        assert_eq!(contract.target_files, vec!["app.py".to_string()]);
        assert_eq!(
            contract.expected_replacement,
            Some(("return 1".to_string(), "return 2".to_string()))
        );
        assert!(
            extract_explicit_disallowed_tools(prompt).contains("file_write"),
            "forbid_full_rewrite must disallow file_write at tool dispatch"
        );
        assert!(
            extract_explicit_requested_tools(prompt, ["file_read", "file_edit", "file_write"])
                .contains("file_edit"),
            "surgical edit contract must mark file_edit required"
        );

        let pre_text = Some("def answer():\n    return 1\n".to_string());

        // 1. Omni failure shape: failed file_edit followed by file_write truncating file to `return 2\n`.
        let omni_calls = vec![
            log_call(
                "file_edit",
                r#"{"path":"app.py","old_str":"bad","new_str":"return 2"}"#,
                false,
            ),
            log_call(
                "file_write",
                r#"{"path":"app.py","content":"return 2\n"}"#,
                true,
            ),
        ];
        let omni_snap = vec![(
            "app.py".to_string(),
            pre_text.clone(),
            Some(b"return 2\n".to_vec()),
        )];
        assert!(matches!(
            contract.evaluate(&omni_calls, &omni_snap),
            Err(ExplicitEditContractMismatch::ForbiddenToolUsed { .. })
        ));

        // 2. Dropped trailing newline -> rejected.
        let no_nl_calls = vec![log_call(
            "file_edit",
            r#"{"path":"app.py","old_str":"return 1\n","new_str":"return 2"}"#,
            true,
        )];
        let no_nl_snap = vec![(
            "app.py".to_string(),
            pre_text.clone(),
            Some(b"def answer():\n    return 2".to_vec()),
        )];
        assert!(matches!(
            contract.evaluate(&no_nl_calls, &no_nl_snap),
            Err(ExplicitEditContractMismatch::TrailingNewlineDropped { .. })
        ));

        // 3. Corrupted surrounding bytes (`def answer():` lost) -> rejected.
        let corrupt_snap = vec![(
            "app.py".to_string(),
            pre_text.clone(),
            Some(b"return 2\n".to_vec()),
        )];
        assert!(matches!(
            contract.evaluate(&no_nl_calls, &corrupt_snap),
            Err(ExplicitEditContractMismatch::SurroundingBytesCorrupted { .. })
        ));

        // 4. SLQ positive recovery path: rejected broad file_edit -> targeted file_edit
        //    preserving `def answer():\n    return 2\n` -> verifying file_read -> satisfied!
        let slq_calls = vec![
            log_call(
                "file_edit",
                r#"{"path":"app.py","old_str":"wrong indent","new_str":"return 2"}"#,
                false,
            ),
            log_call(
                "file_edit",
                r#"{"path":"app.py","old_str":"return 1","new_str":"return 2"}"#,
                true,
            ),
            ToolCallLog {
                timestamp: chrono::Utc::now(),
                tool_name: "file_read".to_string(),
                arguments: r#"{"path":"app.py"}"#.to_string(),
                result: Some(
                    r#"{"path":"app.py","content":"def answer():\n    return 2\n","lines_returned":2,"total_lines":2}"#
                        .to_string(),
                ),
                success: true,
                duration_ms: Some(1),
            },
        ];
        let slq_snap = vec![(
            "app.py".to_string(),
            pre_text,
            Some(b"def answer():\n    return 2\n".to_vec()),
        )];
        let eval = contract
            .evaluate(&slq_calls, &slq_snap)
            .expect("SLQ recovery satisfies explicit edit contract");
        assert_eq!(eval.edited_paths, vec!["app.py".to_string()]);
        assert!(eval.post_edit_readback_satisfied);
    }
}
