//! Tool subsystem: trait definition, registry, and built-in tool implementations.
//!
//! Every capability the agent can invoke (file I/O, git, shell, browser, etc.) is
//! a struct that implements the [`Tool`] trait. Tools are collected into a
//! [`ToolRegistry`] at agent startup — `ToolRegistry::new()` pre-registers all
//! built-in tools, and additional tools (MCP server tools, FIM edit) can be added
//! via [`ToolRegistry::register`].
//!
//! ## Tool execution lifecycle
//!
//! 1. The LLM emits a tool call with a name and JSON arguments.
//! 2. The agent resolves the name against [`ToolRegistry::get`].
//! 3. Arguments are validated against the tool's [`Tool::schema`] via
//!    [`validate_tool_arguments_schema`] (required-field and type checks).
//! 4. The safety checker gates execution (confirmation prompts, deny-lists).
//! 5. [`Tool::execute`] runs asynchronously and returns a JSON result.
//! 6. The result is fed back into the conversation for the next LLM turn.

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub mod access;
pub mod analyzer;
pub mod argv_guard;
pub mod browser;
pub mod cargo;
pub mod clarify;
pub mod code_metrics;
pub mod codemap;
pub mod computer;
pub mod container;
pub mod context;
pub mod file;
pub mod fim;
pub mod git;
pub mod git_worktree;
pub mod graph;
pub mod grep_search;
#[cfg(feature = "hot-reload")]
pub mod hot_reload;
pub mod http;
pub mod introspect;
pub mod knowledge;
pub mod line_numbers;
pub mod localize_issue;
pub mod lsp_tools;
pub mod mobile_tools;
pub mod models;
pub mod net_policy;
pub mod package;
pub mod page_controller;
pub mod patch_apply;
pub mod process;
pub mod process_guard;
pub mod prompt;
pub mod pty_shell;
pub mod schedule;
pub mod screen_capture;
pub mod search;
pub mod shell_exec;
pub mod subagent;
pub mod task_focus;
pub mod tool_search;
pub mod vision;
pub mod workspace_root;

pub use access::{AccessCheckTool, AccessSetTool};
pub use browser::{BrowserEval, BrowserFetch, BrowserLinks, BrowserPdf, BrowserScreenshot};
pub use cargo::{CargoCheck, CargoClippy, CargoFmt, CargoTest};
pub use clarify::ClarificationTool;
pub use code_metrics::CodeMetricsTool;
pub use codemap::{CodeMapTool, ContextActionTool, ContextBudgetTool};
pub use computer::{
    preflight_gui_automation, ComputerKeyboardTool, ComputerMouseTool, ComputerScreenTool,
    ComputerUiTreeTool, ComputerWindowTool,
};
pub use container::{
    ComposeDown, ComposeUp, ContainerBuild, ContainerExec, ContainerImages, ContainerList,
    ContainerLogs, ContainerPull, ContainerRemove, ContainerRun, ContainerStop,
};
pub use file::{DirectoryTree, FileDelete, FileEdit, FileMultiEdit, FileRead, FileWrite};
pub use fim::FileFimEdit;
pub use git::{GitCheckpoint, GitCommit, GitDiff, GitPush, GitStatus};
pub use git_worktree::{EnterWorktreeTool, ExitWorktreeTool, ListWorktreesTool};
pub use graph::{
    ContextPackTool, CyclesTool, DupsTool, GraphSummaryTool, HotspotsTool, ImpactTool,
    NeighborsTool, TestMapTool,
};
pub use grep_search::GrepSearch;
pub use http::HttpRequest;
pub use introspect::{CodeDiffPlan, CodeIntrospect, CodePlan, CodeQuery};
pub use knowledge::{
    KnowledgeAdd, KnowledgeAutoExtract, KnowledgeClear, KnowledgeExport, KnowledgeQuery,
    KnowledgeRelate, KnowledgeRemove, KnowledgeStats as KnowledgeStatsTool,
};
pub use localize_issue::LocalizeIssue;
pub use mobile_tools::{MobileAppCompatAuditTool, MobileCapabilityMatrixTool};
pub use models::{ModelsDownloadTool, ModelsSearchTool, ModelsSelectTool, ModelsUpgradeTool};
pub use package::{NpmInstall, NpmRun, NpmScripts, PipFreeze, PipInstall, PipList, YarnInstall};
pub use page_controller::PageControlTool;
pub use patch_apply::PatchApply;
pub use process::{PortCheck, ProcessList, ProcessLogs, ProcessRestart, ProcessStart, ProcessStop};
pub use pty_shell::PtyShellTool;
pub use schedule::{
    ScheduleCheckTool, ScheduleListTool, ScheduleRemoveTool, ScheduleRunDueTool, ScheduleSetTool,
};
pub use screen_capture::ScreenCapture;
pub use search::{GlobFind, SymbolSearch};
pub use shell_exec::ShellExec;
pub use subagent::SubagentTool;
pub use task_focus::{classify_task, reorder_tools, TaskType};
pub use tool_search::ToolSearchTool;
pub use vision::{VisionAnalyze, VisionCompare};

/// Pagination metadata for truncated tool output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginationInfo {
    /// Character offset from which this page starts.
    pub offset: usize,
    /// Maximum characters returned in this page.
    pub limit: usize,
    /// Total character count of the captured output buffer.
    pub total_chars: usize,
    /// Whether more data is available beyond this page (or beyond the stream capture buffer).
    pub has_more: bool,
    /// True if the underlying stream capture hit its byte ceiling before EOF.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capture_truncated: bool,
}

/// Truncate `output` at character boundaries, returning the page and pagination metadata.
///
/// Uses `chars().skip(offset).take(limit)` for Unicode safety.
pub fn truncate_with_pagination(
    output: &str,
    offset: usize,
    limit: usize,
) -> (String, PaginationInfo) {
    let total_chars = output.chars().count();
    let page: String = output.chars().skip(offset).take(limit).collect();
    let consumed = offset + page.chars().count();
    let info = PaginationInfo {
        offset,
        limit,
        total_chars,
        has_more: consumed < total_chars,
        capture_truncated: false,
    };
    (page, info)
}

pub(crate) const DANGEROUS_SHELL_PATTERNS: &[&str] = &[
    "/dev/tcp/",
    "/dev/udp/",
    "| bash -i",
    "| sh -i",
    "| bash",
    "| sh",
    "bash -i",
    "sh -i",
    "exec bash -i",
    "exec sh -i",
    "mkfifo /tmp",
    "rm -rf /",
    "rm -rf ~",
    "rm -rf *",
    ":(){ :|:& };:",
    "> /dev/sda",
    "dd if=/dev/zero of=/dev/sda",
    "chmod -R 777 /",
    "chown -R 0:0 /",
];

pub(crate) fn find_dangerous_shell_pattern(command: &str) -> Option<&'static str> {
    let normalized = command
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    DANGEROUS_SHELL_PATTERNS
        .iter()
        .find(|pattern| {
            if pattern.contains("sh") {
                // Patterns containing "sh"/"bash" as a command word require
                // word-boundary checking to avoid false positives on commands
                // like "shellcheck", "sha256sum", or "shuf".
                pattern_matches_sh_word(&normalized, pattern)
            } else {
                normalized.contains(**pattern)
            }
        })
        .copied()
}

/// Check if a sh/bash pattern matches with word-boundary awareness.
///
/// The "sh" or "bash" token must be followed by end-of-string or a shell
/// delimiter character (whitespace, ; & | < > ( )) to count as a match.
/// This prevents false positives where "sh" is merely a prefix of a longer
/// word like "shellcheck", "sha256sum", or "shuf".
fn pattern_matches_sh_word(normalized: &str, pattern: &str) -> bool {
    // Find the offset and length of "bash" or "sh" within the pattern.
    // Check "bash" first since "bash" contains "sh" as a substring.
    let (sh_offset, sh_len) = pattern
        .find("bash")
        .map(|p| (p, 4))
        .or_else(|| pattern.find("sh").map(|p| (p, 2)))
        .expect("sh/bash pattern must contain 'sh' or 'bash'");

    let mut search_from = 0;
    while let Some(pos) = normalized[search_from..].find(pattern) {
        let abs_pos = search_from + pos;
        let after_sh = abs_pos + sh_offset + sh_len;
        let is_boundary = after_sh >= normalized.len()
            || normalized[after_sh..]
                .starts_with(|c: char| c.is_whitespace() || ";&|<>()".contains(c));
        if is_boundary {
            return true;
        }
        search_from = abs_pos + 1;
    }
    false
}

/// Structured result of bounding a UTF-8 tool output string with head/tail preservation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TruncatedOutput {
    /// Bounded UTF-8 output (either untouched or `head + marker + tail`).
    pub text: String,
    /// True if `output` exceeded the limit OR the upstream stream capture was truncated.
    pub truncated: bool,
    /// Total bytes of the original un-truncated stream (`max(output.len() as u64, upstream_total_bytes)`).
    pub total_bytes: u64,
    /// Total Unicode scalar values observed in `output`.
    pub total_chars: usize,
    /// Bytes omitted between the original stream and the kept head+tail slices.
    pub omitted_bytes: u64,
    /// Unicode scalar values omitted from `output` before inserting the marker.
    pub omitted_chars: usize,
}

/// Bound `output` to `max_bytes` (`1/3` head + `2/3` tail on UTF-8 char boundaries) while
/// preserving exact byte/char totals and upstream pipe-capture truncation honesty.
pub fn truncate_output_meta(
    output: &str,
    max_bytes: usize,
    upstream_total_bytes: u64,
    upstream_truncated: bool,
) -> TruncatedOutput {
    let total_chars = output.chars().count();
    let total_bytes = upstream_total_bytes.max(output.len() as u64);

    if output.len() <= max_bytes {
        if !upstream_truncated && total_bytes == output.len() as u64 {
            return TruncatedOutput {
                text: output.to_string(),
                truncated: false,
                total_bytes,
                total_chars,
                omitted_bytes: 0,
                omitted_chars: 0,
            };
        }
        let omitted_bytes = total_bytes.saturating_sub(output.len() as u64);
        let text = if output.is_empty() {
            format!("... [stream capture truncated, {total_bytes} total bytes] ...")
        } else {
            format!(
                "{output}\n... [stream capture truncated at {} bytes, {total_bytes} total bytes] ...",
                output.len()
            )
        };
        return TruncatedOutput {
            text,
            truncated: true,
            total_bytes,
            total_chars,
            omitted_bytes,
            omitted_chars: 0,
        };
    }

    if max_bytes == 0 {
        return TruncatedOutput {
            text: format!("... [truncated, {total_chars} total chars] ..."),
            truncated: true,
            total_bytes,
            total_chars,
            omitted_bytes: total_bytes,
            omitted_chars: total_chars,
        };
    }

    let head_len = max_bytes / 3;
    let tail_len = max_bytes - head_len;

    let mut head_end = head_len.min(output.len());
    while head_end > 0 && !output.is_char_boundary(head_end) {
        head_end -= 1;
    }

    let mut tail_start = output.len().saturating_sub(tail_len);
    while tail_start < output.len() && !output.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if tail_start < head_end {
        tail_start = head_end;
    }

    let kept_bytes = (head_end + (output.len() - tail_start)) as u64;
    let kept_chars = output[..head_end].chars().count() + output[tail_start..].chars().count();
    let omitted_bytes = total_bytes.saturating_sub(kept_bytes);
    let omitted_chars = total_chars.saturating_sub(kept_chars);

    let text = if upstream_truncated || total_bytes > output.len() as u64 {
        format!(
            "{}\n... [truncated, {} total chars ({} total bytes)] ...\n{}",
            &output[..head_end],
            total_chars,
            total_bytes,
            &output[tail_start..]
        )
    } else {
        format!(
            "{}\n... [truncated, {} total chars] ...\n{}",
            &output[..head_end],
            total_chars,
            &output[tail_start..]
        )
    };

    TruncatedOutput {
        text,
        truncated: true,
        total_bytes,
        total_chars,
        omitted_bytes,
        omitted_chars,
    }
}

/// Bound compiler/test `output` to `max_chars` (`1/4` head + `3/4` tail snapped to nearby
/// line boundaries) so both initial command context and trailing `failures:` / `error[E...]`
/// summaries survive, with exact truncation metadata.
pub fn truncate_chars_head_tail(
    output: &str,
    max_chars: usize,
    upstream_total_bytes: u64,
    upstream_truncated: bool,
) -> TruncatedOutput {
    let total_chars = output.chars().count();
    let total_bytes = upstream_total_bytes.max(output.len() as u64);

    if total_chars <= max_chars {
        if !upstream_truncated && total_bytes == output.len() as u64 {
            return TruncatedOutput {
                text: output.to_string(),
                truncated: false,
                total_bytes,
                total_chars,
                omitted_bytes: 0,
                omitted_chars: 0,
            };
        }
        let omitted_bytes = total_bytes.saturating_sub(output.len() as u64);
        let text = if output.is_empty() {
            format!("... [stream capture truncated, {total_bytes} total bytes] ...")
        } else {
            format!(
                "{output}\n... [stream capture truncated at {} bytes, {total_bytes} total bytes] ...",
                output.len()
            )
        };
        return TruncatedOutput {
            text,
            truncated: true,
            total_bytes,
            total_chars,
            omitted_bytes,
            omitted_chars: 0,
        };
    }

    if max_chars == 0 {
        return TruncatedOutput {
            text: format!("... [truncated, {total_chars} total chars] ..."),
            truncated: true,
            total_bytes,
            total_chars,
            omitted_bytes: total_bytes,
            omitted_chars: total_chars,
        };
    }

    let head_chars_target = (max_chars / 4).max(1);
    let tail_chars_target = max_chars.saturating_sub(head_chars_target);

    let char_indices: Vec<usize> = output.char_indices().map(|(i, _)| i).collect();
    let mut head_end = char_indices
        .get(head_chars_target)
        .copied()
        .unwrap_or(output.len());
    // Snap head_end back to a newline in the second half of head slice if present.
    let head_floor = char_indices
        .get(head_chars_target / 2)
        .copied()
        .unwrap_or(0);
    if let Some(rel_nl) = output[head_floor..head_end].rfind('\n') {
        head_end = head_floor + rel_nl;
    }

    let tail_char_idx = total_chars.saturating_sub(tail_chars_target);
    let mut tail_start = char_indices
        .get(tail_char_idx)
        .copied()
        .unwrap_or(output.len());
    // Snap tail_start forward to just after a newline in the first quarter of tail slice if present.
    let tail_ceil_idx = tail_char_idx.saturating_add(tail_chars_target / 4);
    let tail_ceil = char_indices
        .get(tail_ceil_idx)
        .copied()
        .unwrap_or(output.len());
    if tail_start < tail_ceil {
        if let Some(rel_nl) = output[tail_start..tail_ceil].find('\n') {
            tail_start = tail_start + rel_nl + 1;
        }
    }
    if tail_start < head_end {
        tail_start = head_end;
    }

    let kept_bytes = (head_end + (output.len() - tail_start)) as u64;
    let kept_chars = output[..head_end].chars().count() + output[tail_start..].chars().count();
    let omitted_bytes = total_bytes.saturating_sub(kept_bytes);
    let omitted_chars = total_chars.saturating_sub(kept_chars);

    let text = if upstream_truncated || total_bytes > output.len() as u64 {
        format!(
            "{}\n... [truncated, {} omitted of {} chars ({} total bytes)] ...\n{}",
            &output[..head_end],
            omitted_chars,
            total_chars,
            total_bytes,
            &output[tail_start..]
        )
    } else {
        format!(
            "{}\n... [truncated, {} omitted of {} chars] ...\n{}",
            &output[..head_end],
            omitted_chars,
            total_chars,
            &output[tail_start..]
        )
    };

    TruncatedOutput {
        text,
        truncated: true,
        total_bytes,
        total_chars,
        omitted_bytes,
        omitted_chars,
    }
}

#[cfg(test)]
pub(crate) fn truncate_output(output: &str, max_len: usize) -> String {
    truncate_output_meta(output, max_len, output.len() as u64, false).text
}

/// Validate tool arguments against the top-level JSON schema contract exposed to the model.
///
/// This is intentionally conservative: it enforces that object-shaped tool schemas
/// receive JSON objects and that all top-level `required` fields are present and
/// non-null before execution begins.
pub fn validate_tool_arguments_schema(tool_name: &str, schema: &Value, args: &Value) -> Result<()> {
    if schema.get("type").and_then(|v| v.as_str()) == Some("object") && !args.is_object() {
        anyhow::bail!(
            "Schema validation failed for tool '{}': expected JSON object arguments",
            tool_name
        );
    }

    let Some(required) = schema.get("required").and_then(|v| v.as_array()) else {
        return Ok(());
    };

    let Some(args_obj) = args.as_object() else {
        return Ok(());
    };

    let missing: Vec<&str> = required
        .iter()
        .filter_map(|value| value.as_str())
        .filter(|field| args_obj.get(*field).is_none_or(|value| value.is_null()))
        .collect();

    if missing.is_empty() {
        Ok(())
    } else {
        anyhow::bail!(
            "Schema validation failed for tool '{}': missing required field(s): {}",
            tool_name,
            missing.join(", ")
        );
    }
}

/// A capability the agent can invoke during task execution.
///
/// Each implementation represents a single action (e.g. reading a file, running
/// a shell command). The trait is object-safe and stored as `Box<dyn Tool>` in
/// the [`ToolRegistry`]. Tool definitions are serialised to the LLM via
/// [`ToolRegistry::definitions`] so the model knows what it can call.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Unique identifier used by the LLM to invoke this tool (e.g. `"file_read"`).
    fn name(&self) -> &str;
    /// Human-readable summary sent to the LLM as part of the tool definition.
    fn description(&self) -> &str;
    /// JSON Schema describing the expected argument object. Must include `"type": "object"`
    /// and a `"required"` array for mandatory fields; validated before execution by
    /// [`validate_tool_arguments_schema`].
    fn schema(&self) -> Value;
    /// Execute the tool with the given arguments and return a JSON result.
    /// The result is injected into the conversation as the tool's response.
    async fn execute(&self, args: Value) -> Result<Value>;

    /// Returns true if this tool only reads data, never modifies.
    ///
    /// Default implementation delegates to `metadata()`.
    /// Tools should override `metadata()` to provide custom safety information.
    fn is_readonly(&self) -> bool {
        self.metadata().read_only
    }

    /// Returns true if this tool can cause data loss (rm, overwrite, etc.)
    ///
    /// Default implementation delegates to `metadata()`.
    /// Tools should override `metadata()` to provide custom safety information.
    fn is_destructive(&self) -> bool {
        self.metadata().destructive
    }

    /// Returns the risk level for this tool.
    ///
    /// Default implementation delegates to `metadata()`.
    /// Tools should override `metadata()` to provide custom safety information.
    fn risk_level(&self) -> crate::safety::RiskLevel {
        self.metadata().risk_level
    }

    /// Returns the full safety metadata for this tool.
    ///
    /// Default implementation uses the tool name to look up metadata.
    /// Tools should override this to provide custom metadata.
    fn metadata(&self) -> crate::safety::ToolMetadata {
        crate::safety::default_tool_metadata(self.name())
    }
}

// Implement Tool for Arc<dyn Tool> so we can store tools in Arc and still use them
#[async_trait]
impl Tool for Arc<dyn Tool> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn description(&self) -> &str {
        (**self).description()
    }

    fn schema(&self) -> Value {
        (**self).schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        (**self).execute(args).await
    }

    fn is_readonly(&self) -> bool {
        (**self).is_readonly()
    }

    fn is_destructive(&self) -> bool {
        (**self).is_destructive()
    }

    fn risk_level(&self) -> crate::safety::RiskLevel {
        (**self).risk_level()
    }

    fn metadata(&self) -> crate::safety::ToolMetadata {
        (**self).metadata()
    }
}

/// Metadata about a registered tool for search and categorization.
#[derive(Clone)]
pub struct ToolInfo {
    /// The tool instance
    pub tool: Arc<dyn Tool>,
    /// Whether this tool is critical (always available) or deferred
    pub is_critical: bool,
    /// Category for grouping (e.g., "git", "file", "container")
    pub category: String,
}

/// Name-keyed registry of available tools with support for deferred loading.
///
/// Critical tools are always included in the system prompt and immediately available.
/// Deferred tools are only included after being discovered via `tool_search`.
/// This reduces context window usage by 60-80%.
pub struct ToolRegistry {
    /// All registered tools (both critical and deferred)
    all_tools: HashMap<String, ToolInfo>,
    /// Set of tool names that are currently "activated" (available for use)
    /// This starts with critical tools and grows as tools are discovered.
    activated_tools: HashSet<String>,
    /// Shared index backing the `tool_search` tool. Populated after registration
    /// so the search tool can return real results instead of the placeholder.
    /// Uses a std::sync::RwLock because the index is updated from sync
    /// registry methods that may be called inside an async runtime.
    tool_search_index: Arc<std::sync::RwLock<Vec<tool_search::ToolSearchResult>>>,
    /// This registry's (i.e. this agent's) workspace root. Every tool call
    /// dispatched through the registry runs inside [`workspace_root::scope`]
    /// with this handle, so path validation, relative-path resolution and
    /// subprocess cwd follow it — and entering a worktree moves only this
    /// root, never the process cwd.
    workspace_root: workspace_root::WorkspaceRoot,
    /// Shared `(supervisor_ptr, session_taint)` handle retained across
    /// `configure_subagent_tool` rebinds so mode/depth/config updates never
    /// launder active session taint back to default.
    subagent_taint: Option<(
        usize,
        Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>,
    )>,
}

/// List of critical tools that are always available.
/// These cover basic file/shell/search operations plus the routine
/// development tools (cargo check/test, git status/diff, symbol search)
/// that must not be deferred behind `tool_search`.
pub const CRITICAL_TOOLS: &[&str] = &[
    // File operations - essential for reading/writing files
    "file_read",
    "file_write",
    "file_edit",
    "file_multi_edit",
    "file_delete",
    "directory_tree",
    // Shell execution - essential for running commands
    "shell_exec",
    // Search operations - essential for finding code
    "grep_search",
    "glob_find",
    "symbol_search",
    // Routine development tools - always on, not deferred behind tool_search
    "cargo_check",
    "cargo_test",
    "git_status",
    "git_diff",
    // Network & web access - always on so agents can fetch URLs/APIs out of the box
    "http_request",
    "browser_fetch",
    // Tool search - essential for discovering deferred tools
    "tool_search",
];

impl ToolRegistry {
    /// Create a new registry pre-populated with all built-in tools.
    ///
    /// Tools created this way fall back to the process-global `SAFETY_CONFIG`
    /// (set by `init_safety_config()` during agent startup). If the global has
    /// not been initialized, they use `SafetyConfig::default()`.
    ///
    /// Prefer [`Self::with_safety_config`] for production use so each tool carries
    /// its own config and doesn't depend on ambient global state.
    pub fn new() -> Self {
        Self::with_safety_config(None)
    }

    /// Create a registry with default tools using the given safety config.
    ///
    /// When `safety_config` is `Some`, all file/git tools are initialized with
    /// per-instance configs instead of relying on the deprecated global fallback.
    pub fn with_safety_config(safety_config: Option<&crate::config::SafetyConfig>) -> Self {
        Self::with_configs(safety_config, None)
    }

    /// Create a registry with default tools using explicit safety and computer configs.
    ///
    /// When `computer_config` is `Some`, `computer_window` is initialized with
    /// `ComputerWindowTool::from_config(computer_config)` so `[computer.window_policy]`
    /// (`owned_title_prefix`, `visible_region`, `request_scale`, `verify_after_move`)
    /// is enforced across CLI, TUI, workflows, SWL, and MCP alike.
    pub fn with_configs(
        safety_config: Option<&crate::config::SafetyConfig>,
        computer_config: Option<&crate::config::ComputerConfig>,
    ) -> Self {
        let tool_search_index = Arc::new(std::sync::RwLock::new(Vec::new()));
        let mut registry = Self {
            all_tools: HashMap::new(),
            activated_tools: HashSet::new(),
            tool_search_index: Arc::clone(&tool_search_index),
            workspace_root: workspace_root::WorkspaceRoot::follow_process_cwd(),
            subagent_taint: None,
        };

        // Register critical tools first (File operations)
        registry.register_critical(tool_search::ToolSearchTool::new(tool_search_index));
        if let Some(cfg) = safety_config {
            registry.register_critical(FileRead::with_safety_config(cfg.clone()));
            registry.register_critical(FileWrite::with_safety_config(cfg.clone()));
            registry.register_critical(FileEdit::with_safety_config(cfg.clone()));
            registry.register_critical(FileMultiEdit::with_safety_config(cfg.clone()));
            registry.register_critical(FileDelete::with_safety_config(cfg.clone()));
            registry.register_critical(DirectoryTree::with_safety_config(cfg.clone()));
        } else {
            registry.register_critical(FileRead::new());
            registry.register_critical(FileWrite::new());
            registry.register_critical(FileEdit::new());
            registry.register_critical(FileMultiEdit::new());
            registry.register_critical(FileDelete::new());
            registry.register_critical(DirectoryTree::new());
        }

        // Critical: Shell execution
        registry.register_critical(ShellExec);

        // Critical: Search operations
        if let Some(cfg) = safety_config {
            registry.register_critical(GrepSearch::with_safety_config(cfg.clone()));
            registry.register_critical(GlobFind::with_safety_config(cfg.clone()));
            registry.register_critical(SymbolSearch::with_safety_config(cfg.clone()));
        } else {
            registry.register_critical(GrepSearch::new());
            registry.register_critical(GlobFind::new());
            registry.register_critical(SymbolSearch::new());
        }

        // Critical: Routine git operations (always on; the rest of the git
        // toolset stays deferred behind tool_search)
        if let Some(cfg) = safety_config {
            registry.register_critical(GitStatus::with_safety_config(cfg.clone()));
            registry.register_critical(GitDiff::with_safety_config(cfg.clone()));
        } else {
            registry.register_critical(GitStatus::new());
            registry.register_critical(GitDiff::new());
        }

        // Critical: Routine cargo verification (cargo_clippy/cargo_fmt stay deferred)
        registry.register_critical(CargoCheck);
        registry.register_critical(CargoTest);

        // Deferred: Git operations (can be discovered via tool_search)
        if let Some(cfg) = safety_config {
            registry.register_deferred(GitCommit::with_safety_config(cfg.clone()));
            registry.register_deferred(GitPush::with_safety_config(cfg.clone()));
            registry.register_deferred(GitCheckpoint::with_safety_config(cfg.clone()));
            registry.register_deferred(EnterWorktreeTool::with_safety_config(cfg.clone()));
            registry.register_deferred(ExitWorktreeTool::with_safety_config(cfg.clone()));
            registry.register_deferred(ListWorktreesTool::with_safety_config(cfg.clone()));
        } else {
            registry.register_deferred(EnterWorktreeTool::new());
            registry.register_deferred(ExitWorktreeTool::new());
            registry.register_deferred(ListWorktreesTool::new());
            registry.register_deferred(GitCommit::new());
            registry.register_deferred(GitPush::new());
            registry.register_deferred(GitCheckpoint::new());
        }
        // Worktree tool startup: prune stale selfware-created worktree
        // records (background, once per process, metadata only).
        git_worktree::startup_prune(&registry.workspace_root().path());

        // Deferred: Cargo/Build operations
        registry.register_deferred(CargoClippy);
        registry.register_deferred(CargoFmt);

        // Deferred: System operations
        registry.register_deferred(if let Some(cfg) = safety_config {
            PtyShellTool::with_safety_config(cfg.clone())
        } else {
            PtyShellTool::new()
        });

        // Critical: HTTP/Web operations (always on so default sessions can access the internet)
        registry.register_critical(HttpRequest);

        // Deferred: Process management operations
        registry.register_deferred(ProcessStart);
        registry.register_deferred(ProcessStop);
        registry.register_deferred(ProcessList);
        registry.register_deferred(ProcessLogs);
        registry.register_deferred(ProcessRestart);
        registry.register_deferred(PortCheck);

        // Deferred: Package manager operations
        registry.register_deferred(if let Some(cfg) = safety_config {
            NpmInstall::with_safety_config(cfg.clone())
        } else {
            NpmInstall::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            NpmRun::with_safety_config(cfg.clone())
        } else {
            NpmRun::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            NpmScripts::with_safety_config(cfg.clone())
        } else {
            NpmScripts::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            PipInstall::with_safety_config(cfg.clone())
        } else {
            PipInstall::new()
        });
        registry.register_deferred(PipList);
        registry.register_deferred(if let Some(cfg) = safety_config {
            PipFreeze::with_safety_config(cfg.clone())
        } else {
            PipFreeze::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            YarnInstall::with_safety_config(cfg.clone())
        } else {
            YarnInstall::new()
        });

        // Deferred: Container operations (Docker/Podman)
        registry.register_deferred(ContainerRun);
        registry.register_deferred(ContainerStop);
        registry.register_deferred(ContainerList);
        registry.register_deferred(ContainerLogs);
        registry.register_deferred(ContainerExec);
        registry.register_deferred(ContainerBuild);
        registry.register_deferred(ContainerImages);
        registry.register_deferred(ContainerPull);
        registry.register_deferred(ContainerRemove);
        registry.register_deferred(ComposeUp);
        registry.register_deferred(ComposeDown);

        // Deferred: Screen capture
        registry.register_deferred(ScreenCapture);

        // Deferred: Vision tools
        registry.register_deferred(VisionAnalyze);
        registry.register_deferred(VisionCompare);

        // Critical: Web page fetching (other browser automation tools stay deferred)
        registry.register_critical(BrowserFetch);
        registry.register_deferred(BrowserScreenshot);
        registry.register_deferred(BrowserPdf);
        registry.register_deferred(BrowserEval);
        registry.register_deferred(BrowserLinks);

        // Deferred: Playwright page controller
        registry.register_deferred(PageControlTool::new());

        // Deferred: Knowledge graph
        registry.register_deferred(KnowledgeAdd);
        registry.register_deferred(if let Some(cfg) = safety_config {
            KnowledgeAutoExtract::with_safety_config(cfg.clone())
        } else {
            KnowledgeAutoExtract::new()
        });
        registry.register_deferred(KnowledgeRelate);
        registry.register_deferred(KnowledgeQuery);
        registry.register_deferred(KnowledgeStatsTool);
        registry.register_deferred(KnowledgeClear);
        registry.register_deferred(KnowledgeRemove);
        registry.register_deferred(if let Some(cfg) = safety_config {
            KnowledgeExport::with_safety_config(cfg.clone())
        } else {
            KnowledgeExport::new()
        });

        // Deferred: Computer control (mouse, keyboard, screen, window, accessibility UI tree)
        registry.register_deferred(computer::ComputerMouseTool);
        registry.register_deferred(computer::ComputerKeyboardTool);
        registry.register_deferred(computer::ComputerScreenTool);
        registry.register_deferred(computer::ComputerUiTreeTool::new());
        registry.register_deferred(if let Some(comp_cfg) = computer_config {
            computer::ComputerWindowTool::from_config(comp_cfg)
        } else {
            computer::ComputerWindowTool::default()
        });

        // Deferred: Issue localization
        registry.register_deferred(if let Some(cfg) = safety_config {
            LocalizeIssue::with_safety_config(cfg.clone())
        } else {
            LocalizeIssue::new()
        });

        // Deferred: LSP code intelligence tools
        let project_root =
            std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let (lsp_goto, lsp_refs, lsp_syms, lsp_hover) =
            lsp_tools::create_lsp_tools(project_root.clone(), safety_config.cloned());
        registry.register_deferred(lsp_goto);
        registry.register_deferred(lsp_refs);
        registry.register_deferred(lsp_syms);
        registry.register_deferred(lsp_hover);

        let (lsp_diag, lsp_ws, lsp_impl) =
            lsp_tools::create_extra_lsp_tools(project_root.clone(), safety_config.cloned());
        registry.register_deferred(lsp_diag);
        registry.register_deferred(lsp_ws);
        registry.register_deferred(lsp_impl);

        // Deferred: Code introspection tools for evolution
        registry.register_deferred(if let Some(cfg) = safety_config {
            introspect::CodeIntrospect::with_safety_config(cfg.clone())
        } else {
            introspect::CodeIntrospect::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            introspect::CodeQuery::with_safety_config(cfg.clone())
        } else {
            introspect::CodeQuery::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            introspect::CodePlan::with_safety_config(cfg.clone())
        } else {
            introspect::CodePlan::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            introspect::CodeDiffPlan::with_safety_config(cfg.clone())
        } else {
            introspect::CodeDiffPlan::new()
        });

        // Deferred: Code metrics tool
        registry.register_deferred(if let Some(cfg) = safety_config {
            code_metrics::CodeMetricsTool::with_safety_config(cfg.clone())
        } else {
            code_metrics::CodeMetricsTool::new()
        });

        // Deferred: Code map / context budget tools
        registry.register_deferred(codemap::CodeMapTool);
        registry.register_deferred(codemap::ContextBudgetTool);
        registry.register_deferred(codemap::ContextActionTool);

        // Deferred: Evolve graph query tools (read-only views over the cached
        // graph built by `selfware self-evolve`)
        registry.register_deferred(graph::GraphSummaryTool::new(project_root.clone()));
        registry.register_deferred(graph::HotspotsTool::new(project_root.clone()));
        registry.register_deferred(graph::ContextPackTool::new(project_root.clone()));
        registry.register_deferred(graph::ImpactTool::new(project_root.clone()));
        registry.register_deferred(graph::NeighborsTool::new(project_root.clone()));
        registry.register_deferred(graph::TestMapTool::new(project_root.clone()));
        registry.register_deferred(graph::CyclesTool::new(project_root.clone()));
        registry.register_deferred(graph::DupsTool::new(project_root));

        // Deferred: Patch apply tool
        registry.register_deferred(if let Some(cfg) = safety_config {
            PatchApply::with_safety_config(cfg.clone())
        } else {
            PatchApply::new()
        });

        // Deferred: Hot-reload tool for dynamic plugin loading
        #[cfg(feature = "hot-reload")]
        registry.register_deferred(hot_reload::HotReloadTool::new());

        // Deferred: Clarification tool (ask_user) — rate-limited, user-disableable,
        // safe in headless/TUI mode. Registered here with default enabled=true so
        // the tool is always discoverable; the agent re-registers it in
        // Agent::new() with the actual `config.ui.allow_clarification` value.
        registry.register_deferred(clarify::ClarificationTool::default());

        // Deferred: Supervised subagent orchestration & lifecycle tool.
        // Agent::new / with_run_supervisor / with_subagent_depth re-register it
        // with the live session RunSupervisor, Config, depth, and WorkspaceRoot.
        registry.register_deferred(subagent::SubagentTool::default());

        // Deferred: Read-only mobile phone capability matrix, BrowserStack receipt
        // verifier, and cross-device Micro-App / Peripheral HAL compatibility auditor.
        registry.register_deferred(mobile_tools::MobileCapabilityMatrixTool);
        registry.register_deferred(mobile_tools::MobileAppCompatAuditTool);

        // Deferred: Unified API, endpoint, proxy/TLS, folder, trust, and device access tools.
        registry.register_deferred(if let Some(cfg) = safety_config {
            access::AccessCheckTool::with_safety_config(cfg.clone())
        } else {
            access::AccessCheckTool::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            access::AccessSetTool::with_safety_config(cfg.clone())
        } else {
            access::AccessSetTool::new()
        });

        // Deferred: Cronjob & scheduled-function tools.
        registry.register_deferred(if let Some(cfg) = safety_config {
            schedule::ScheduleListTool::with_safety_config(cfg.clone())
        } else {
            schedule::ScheduleListTool::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            schedule::ScheduleCheckTool::with_safety_config(cfg.clone())
        } else {
            schedule::ScheduleCheckTool::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            schedule::ScheduleSetTool::with_safety_config(cfg.clone())
        } else {
            schedule::ScheduleSetTool::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            schedule::ScheduleRemoveTool::with_safety_config(cfg.clone())
        } else {
            schedule::ScheduleRemoveTool::new()
        });
        registry.register_deferred(if let Some(cfg) = safety_config {
            schedule::ScheduleRunDueTool::with_safety_config(cfg.clone())
        } else {
            schedule::ScheduleRunDueTool::new()
        });

        // Deferred: Hugging Face trending search, hardware selection, atomic download, upgrade & behavior audit tools.
        registry.register_deferred(models::ModelsSearchTool);
        registry.register_deferred(models::ModelsSelectTool);
        registry.register_deferred(models::ModelsDownloadTool);
        registry.register_deferred(models::ModelsUpgradeTool);
        registry.register_deferred(models::ModelsTestTool);

        registry.rebuild_search_index();
        registry
    }

    fn replace_preserving_activation<T: Tool + 'static>(
        &mut self,
        tool: T,
        default_critical: bool,
    ) {
        let name = tool.name().to_string();
        let was_critical = self
            .all_tools
            .get(&name)
            .map(|info| info.is_critical)
            .unwrap_or(default_critical);
        let was_activated = self.activated_tools.contains(&name);
        if was_critical {
            self.register_critical(tool);
        } else {
            self.register_deferred(tool);
            if was_activated {
                self.activated_tools.insert(name);
            }
        }
    }

    /// Hot-reload `SafetyConfig` across all safety-configured built-in tools in place,
    /// preserving tool critical/activated discovery state and rebuilding the search index (`ML-01`).
    pub fn reload_safety_config(&mut self, safety: &crate::config::SafetyConfig) {
        #[cfg(not(test))]
        file::init_safety_config(safety);

        // Critical file, search, and routine git tools
        self.replace_preserving_activation(FileRead::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(FileWrite::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(FileEdit::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(FileMultiEdit::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(FileDelete::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(DirectoryTree::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(GrepSearch::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(GlobFind::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(SymbolSearch::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(GitStatus::with_safety_config(safety.clone()), true);
        self.replace_preserving_activation(GitDiff::with_safety_config(safety.clone()), true);

        // Deferred git, worktree, PTY, and package manager tools
        self.replace_preserving_activation(GitCommit::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(GitPush::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(
            GitCheckpoint::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            EnterWorktreeTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            ExitWorktreeTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            ListWorktreesTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(PtyShellTool::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(NpmInstall::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(NpmRun::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(NpmScripts::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(PipInstall::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(PipFreeze::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(YarnInstall::with_safety_config(safety.clone()), false);

        // Deferred knowledge, localization, LSP, introspection, metrics, patch, access, schedule
        self.replace_preserving_activation(
            KnowledgeAutoExtract::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            KnowledgeExport::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            LocalizeIssue::with_safety_config(safety.clone()),
            false,
        );
        let project_root = self.workspace_root.path();
        let (lsp_goto, lsp_refs, lsp_syms, lsp_hover) =
            lsp_tools::create_lsp_tools(project_root.clone(), Some(safety.clone()));
        self.replace_preserving_activation(lsp_goto, false);
        self.replace_preserving_activation(lsp_refs, false);
        self.replace_preserving_activation(lsp_syms, false);
        self.replace_preserving_activation(lsp_hover, false);
        let (lsp_diag, lsp_ws, lsp_impl) =
            lsp_tools::create_extra_lsp_tools(project_root, Some(safety.clone()));
        self.replace_preserving_activation(lsp_diag, false);
        self.replace_preserving_activation(lsp_ws, false);
        self.replace_preserving_activation(lsp_impl, false);
        self.replace_preserving_activation(
            introspect::CodeIntrospect::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            introspect::CodeQuery::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            introspect::CodePlan::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            introspect::CodeDiffPlan::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            code_metrics::CodeMetricsTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(PatchApply::with_safety_config(safety.clone()), false);
        self.replace_preserving_activation(
            access::AccessCheckTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            access::AccessSetTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            schedule::ScheduleListTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            schedule::ScheduleCheckTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            schedule::ScheduleSetTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            schedule::ScheduleRemoveTool::with_safety_config(safety.clone()),
            false,
        );
        self.replace_preserving_activation(
            schedule::ScheduleRunDueTool::with_safety_config(safety.clone()),
            false,
        );

        self.rebuild_search_index();
    }

    /// Rebind the registered `subagent` tool with a live session supervisor,
    /// config, recursion depth, and parent run ID, preserving its critical/activated state.
    pub fn configure_subagent_tool(
        &mut self,
        supervisor: Arc<crate::supervision::RunSupervisor>,
        config: crate::config::Config,
        depth: usize,
        max_depth: usize,
        parent_id: Option<crate::supervision::RunId>,
    ) {
        self.configure_subagent_tool_with_taint(
            supervisor, config, depth, max_depth, parent_id, None,
        );
    }

    pub(crate) fn subagent_taint_handle_for(
        &self,
        supervisor: &Arc<crate::supervision::RunSupervisor>,
    ) -> Option<Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>> {
        let sup_key = Arc::as_ptr(supervisor) as usize;
        self.subagent_taint
            .as_ref()
            .and_then(|(k, h)| (*k == sup_key).then(|| Arc::clone(h)))
    }

    /// Rebind the registered `subagent` tool with an optional shared `SessionTaintState`
    /// handle so spawned subagents inherit session taint and propagate child taint back (`ML-04`).
    pub fn configure_subagent_tool_with_taint(
        &mut self,
        supervisor: Arc<crate::supervision::RunSupervisor>,
        config: crate::config::Config,
        depth: usize,
        max_depth: usize,
        parent_id: Option<crate::supervision::RunId>,
        session_taint: Option<
            Arc<std::sync::RwLock<crate::safety::taint_airlock::SessionTaintState>>,
        >,
    ) {
        let sup_key = Arc::as_ptr(&supervisor) as usize;
        let effective_handle = match session_taint {
            Some(handle) => {
                self.subagent_taint = Some((sup_key, Arc::clone(&handle)));
                Some(handle)
            }
            None => self
                .subagent_taint
                .as_ref()
                .and_then(|(k, h)| (*k == sup_key).then(|| Arc::clone(h))),
        };
        let mut tool = subagent::SubagentTool::with_runtime(
            supervisor,
            config,
            depth,
            max_depth,
            self.workspace_root.clone(),
            parent_id,
        );
        if let Some(taint_handle) = effective_handle {
            tool = tool.with_session_taint_handle(taint_handle);
        }
        self.replace_preserving_activation(tool, false);
        self.rebuild_search_index();
    }

    /// Promote a registered tool to critical (always included in initial tool schemas)
    /// and activate it. Returns `false` if the tool is not registered.
    pub fn promote_to_critical(&mut self, name: &str) -> bool {
        let Some(info) = self.all_tools.get_mut(name) else {
            return false;
        };
        info.is_critical = true;
        self.activated_tools.insert(name.to_string());
        self.rebuild_search_index();
        true
    }

    /// Register a critical tool that's always available.
    pub fn register_critical<T: Tool + 'static>(&mut self, tool: T) {
        let name = tool.name().to_string();
        let category = tool_search::categorize_tool(&name).to_string();
        self.all_tools.insert(
            name.clone(),
            ToolInfo {
                tool: Arc::new(tool),
                is_critical: true,
                category,
            },
        );
        self.activated_tools.insert(name);
    }

    /// Register a deferred tool that's only available after discovery.
    pub fn register_deferred<T: Tool + 'static>(&mut self, tool: T) {
        let name = tool.name().to_string();
        let category = tool_search::categorize_tool(&name).to_string();
        self.all_tools.insert(
            name.clone(),
            ToolInfo {
                tool: Arc::new(tool),
                is_critical: false,
                category,
            },
        );
    }

    /// Register a tool, replacing any existing tool with the same name.
    /// Defaults to deferred registration.
    pub fn register<T: Tool + 'static>(&mut self, tool: T) {
        self.register_deferred(tool);
    }

    /// Rebuild the index used by the `tool_search` tool from the current set
    /// of registered tools. Call this after registering any tools that should
    /// be discoverable.
    pub fn rebuild_search_index(&mut self) {
        let mut index = self
            .tool_search_index
            .write()
            .unwrap_or_else(|e| e.into_inner());
        index.clear();
        index.extend(
            self.all_tools
                .values()
                .map(|info| tool_search::ToolSearchResult {
                    name: info.tool.name().to_string(),
                    description: info.tool.description().to_string(),
                    schema: info.tool.schema(),
                    is_critical: info.is_critical,
                    category: info.category.clone(),
                }),
        );
    }

    /// Look up a tool by name, returning `None` if not found.
    /// This checks all tools, not just activated ones.
    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.all_tools.get(name).map(|info| info.tool.as_ref())
    }

    /// Look up safety metadata for a registered tool (`Tool::metadata()`),
    /// returning `None` when `name` is not registered in this registry.
    pub fn registered_tool_metadata(&self, name: &str) -> Option<crate::safety::ToolMetadata> {
        self.get(name.trim()).map(|tool| tool.metadata())
    }

    /// Resolve safety metadata for `name`: returns the registered tool's
    /// `Tool::metadata()` when present (preserving per-server MCP metadata such
    /// as `trusted_local_readonly`), falling back to
    /// `crate::safety::default_tool_metadata(name)` only for unknown tools.
    pub fn tool_metadata(&self, name: &str) -> crate::safety::ToolMetadata {
        let trimmed = name.trim();
        self.get(trimmed)
            .map(|tool| tool.metadata())
            .unwrap_or_else(|| crate::safety::default_tool_metadata(trimmed))
    }

    /// Look up a tool by name, but only if it's been activated.
    pub fn get_activated(&self, name: &str) -> Option<&dyn Tool> {
        if self.activated_tools.contains(name) {
            self.all_tools.get(name).map(|info| info.tool.as_ref())
        } else {
            None
        }
    }

    /// Check if a tool is activated (available for use).
    pub fn is_activated(&self, name: &str) -> bool {
        self.activated_tools.contains(name)
    }

    /// Activate a tool by name, making it available for use.
    /// Returns true if the tool was found and activated, false otherwise.
    pub fn activate(&mut self, name: &str) -> bool {
        if self.all_tools.contains_key(name) {
            self.activated_tools.insert(name.to_string());
            true
        } else {
            false
        }
    }

    /// Return references to all registered tools (both critical and deferred).
    pub fn list(&self) -> Vec<&dyn Tool> {
        self.all_tools
            .values()
            .map(|info| info.tool.as_ref())
            .collect()
    }

    /// Return only the activated tools (available for use).
    pub fn list_activated(&self) -> Vec<&dyn Tool> {
        self.activated_tools
            .iter()
            .filter_map(|name| self.all_tools.get(name).map(|info| info.tool.as_ref()))
            .collect()
    }

    /// Return only the critical tools.
    pub fn list_critical(&self) -> Vec<&dyn Tool> {
        self.all_tools
            .values()
            .filter(|info| info.is_critical)
            .map(|info| info.tool.as_ref())
            .collect()
    }

    /// Return references to all deferred (not yet activated) tools.
    pub fn list_deferred(&self) -> Vec<&dyn Tool> {
        self.all_tools
            .values()
            .filter(|info| !info.is_critical && !self.activated_tools.contains(info.tool.name()))
            .map(|info| info.tool.as_ref())
            .collect()
    }

    /// Execute a tool by name with the given arguments.
    /// Only activated tools can be executed.
    pub async fn execute(&self, name: &str, args: serde_json::Value) -> Result<serde_json::Value> {
        let tool = self
            .get_activated(name)
            .ok_or_else(|| anyhow::anyhow!("Unknown or inactive tool: {}", name))?;
        let effective_root =
            if !self.workspace_root.is_explicit() && workspace_root::current().is_explicit() {
                workspace_root::current()
            } else {
                self.workspace_root.clone()
            };
        workspace_root::scope(effective_root, tool.execute(args)).await
    }

    /// This registry's workspace root (see [`workspace_root`]).
    pub fn workspace_root(&self) -> &workspace_root::WorkspaceRoot {
        &self.workspace_root
    }

    /// Replace this registry's workspace root (e.g. to pin a sub-agent to its
    /// own directory, or to share one root between cooperating agents).
    pub fn set_workspace_root(&mut self, root: workspace_root::WorkspaceRoot) {
        self.workspace_root = root;
    }

    /// Execute any tool (including deferred ones) - for internal use.
    pub async fn execute_any(
        &self,
        name: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let tool = self
            .get(name)
            .ok_or_else(|| anyhow::anyhow!("Unknown tool: {}", name))?;
        let effective_root =
            if !self.workspace_root.is_explicit() && workspace_root::current().is_explicit() {
                workspace_root::current()
            } else {
                self.workspace_root.clone()
            };
        workspace_root::scope(effective_root, tool.execute(args)).await
    }

    /// Build API-compatible tool definitions for all activated tools.
    pub fn definitions(&self) -> Vec<crate::api::types::ToolDefinition> {
        self.list_activated()
            .into_iter()
            .map(|tool| crate::api::types::ToolDefinition {
                def_type: "function".to_string(),
                function: crate::api::types::FunctionDefinition {
                    name: tool.name().to_string(),
                    description: tool.description().to_string(),
                    parameters: tool.schema(),
                },
            })
            .collect()
    }

    /// Build API-compatible tool definitions for critical tools only.
    /// Use this for the initial system prompt to reduce context window usage.
    pub fn critical_definitions(&self) -> Vec<crate::api::types::ToolDefinition> {
        self.list_critical()
            .into_iter()
            .map(|tool| crate::api::types::ToolDefinition {
                def_type: "function".to_string(),
                function: crate::api::types::FunctionDefinition {
                    name: tool.name().to_string(),
                    description: tool.description().to_string(),
                    parameters: tool.schema(),
                },
            })
            .collect()
    }

    /// Build full (untruncated) API-compatible tool definitions for the specified
    /// subset of registered tools, preserving the deterministic order of `allowed_names`.
    ///
    /// Unknown tool names are skipped and duplicate names are emitted once.
    pub fn definitions_for(
        &self,
        allowed_names: &[&str],
    ) -> Vec<crate::api::types::ToolDefinition> {
        let mut seen = HashSet::with_capacity(allowed_names.len());
        allowed_names
            .iter()
            .filter(|&&name| seen.insert(name))
            .filter_map(|&name| self.get(name))
            .map(|tool| crate::api::types::ToolDefinition {
                def_type: "function".to_string(),
                function: crate::api::types::FunctionDefinition {
                    name: tool.name().to_string(),
                    description: tool.description().to_string(),
                    parameters: tool.schema(),
                },
            })
            .collect()
    }

    /// Build compact API-compatible tool definitions for the specified subset of
    /// registered tools, preserving the deterministic order of `allowed_names`.
    ///
    /// Unknown tool names are skipped, duplicate names are emitted once, and
    /// each matching definition is passed through [`compact_tool_definition`].
    pub fn compact_definitions(
        &self,
        allowed_names: &[&str],
    ) -> Vec<crate::api::types::ToolDefinition> {
        let mut seen = HashSet::with_capacity(allowed_names.len());
        allowed_names
            .iter()
            .filter(|&&name| seen.insert(name))
            .filter_map(|&name| self.get(name))
            .map(|tool| {
                compact_tool_definition(crate::api::types::ToolDefinition {
                    def_type: "function".to_string(),
                    function: crate::api::types::FunctionDefinition {
                        name: tool.name().to_string(),
                        description: tool.description().to_string(),
                        parameters: tool.schema(),
                    },
                })
            })
            .collect()
    }

    /// Compact manifest of the deferred tools, for the system prompt: one
    /// line per tool (name — first line of its description), measured to
    /// `budget` tokens via `estimate_content_tokens` (AGENTS.md rule 4).
    /// Degrades honestly: full one-liners first, names-only when those
    /// don't fit, then a `+N more` tail. `None` when nothing is deferred.
    pub fn deferred_manifest(&self, budget: usize) -> Option<String> {
        let mut deferred: Vec<(&str, &str)> = self
            .list_deferred()
            .into_iter()
            .map(|tool| (tool.name(), tool.description()))
            .collect();
        if deferred.is_empty() {
            return None;
        }
        deferred.sort_by(|left, right| left.0.cmp(right.0));
        let total = deferred.len();
        let header = format!(
            "## Deferred tools ({total}) — call any by exact name and it activates automatically (no tool_search needed)"
        );
        let one_liner = |description: &str| {
            let first = description.lines().next().unwrap_or("").trim();
            let mut line: String = first.chars().take(100).collect();
            if first.chars().count() > 100 {
                line.push('…');
            }
            line
        };
        let render = |names_only: bool, take: usize| {
            let mut out = header.clone();
            for (name, description) in deferred.iter().take(take) {
                if names_only {
                    out.push_str(&format!("\n- {name}"));
                } else {
                    out.push_str(&format!("\n- {name} — {}", one_liner(description)));
                }
            }
            if take < total {
                out.push_str(&format!("\n- … +{} more", total - take));
            }
            out
        };
        let full = render(false, total);
        if crate::token_count::estimate_content_tokens(&full) <= budget {
            return Some(full);
        }
        let names = render(true, total);
        if crate::token_count::estimate_content_tokens(&names) <= budget {
            return Some(names);
        }
        // Greedy names-only prefix that fits, with the remainder counted.
        let mut take = total;
        while take > 0 {
            let candidate = render(true, take);
            if crate::token_count::estimate_content_tokens(&candidate) <= budget {
                return Some(candidate);
            }
            take -= 1;
        }
        Some(header)
    }

    /// Search for tools by name or description.
    /// Returns up to `limit` matching tools.
    pub fn search(&self, query: &str, limit: usize) -> Vec<tool_search::ToolSearchResult> {
        let all: Vec<tool_search::ToolSearchResult> = self
            .all_tools
            .values()
            .map(|info| tool_search::ToolSearchResult {
                name: info.tool.name().to_string(),
                description: info.tool.description().to_string(),
                schema: info.tool.schema(),
                is_critical: info.is_critical,
                category: info.category.clone(),
            })
            .collect();
        // Delegate to the tokenizing matcher: underscore-to-space
        // normalization ("cargo check" finds cargo_check), ALL-tokens
        // preferred with ANY-tokens fallback (qwen capstone).
        tool_search::ToolSearchable::search(&all, query, limit)
    }

    /// Up to `k` closest tool names by edit distance, for the zero-match
    /// "did you mean" path (a typo'd name should point somewhere useful,
    /// not dead-end). Substring hits rank before raw distance.
    pub fn search_suggestions(&self, query: &str, k: usize) -> Vec<String> {
        let tokens: Vec<String> = query
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| t.len() >= 2)
            .map(String::from)
            .collect();
        if tokens.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(String, usize)> = self
            .all_tools
            .keys()
            .map(|name| {
                // Distance against the full name AND each `_` segment, so a
                // long name isn't penalized for its prefix ("chek" →
                // "cargo_check" via the "check" segment, distance 1).
                let best = tokens
                    .iter()
                    .map(|t| {
                        let full = tool_search::edit_distance(t, name);
                        name.split('_')
                            .map(|segment| tool_search::edit_distance(t, segment))
                            .min()
                            .unwrap_or(usize::MAX)
                            .min(full)
                    })
                    .min()
                    .unwrap_or(usize::MAX);
                (name.clone(), best)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.contains(tokens[0].as_str())
                .cmp(&a.0.contains(tokens[0].as_str()))
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        scored.into_iter().take(k).map(|(name, _)| name).collect()
    }

    /// Get the count of all registered tools.
    pub fn total_count(&self) -> usize {
        self.all_tools.len()
    }

    /// Get the count of activated tools.
    pub fn activated_count(&self) -> usize {
        self.activated_tools.len()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Maximum character length for a compacted top-level tool description.
const COMPACT_TOOL_DESCRIPTION_MAX_CHARS: usize = 120;
/// Maximum character length for a compacted parameter property description.
const COMPACT_PROPERTY_DESCRIPTION_MAX_CHARS: usize = 80;

/// Compact a single [`ToolDefinition`](crate::api::types::ToolDefinition) for
/// `<=2B` local models and `<=16k`-context deployments.
///
/// Reduces verbose multi-sentence tool descriptions to a crisp single sentence
/// (`<= 120` chars) and trims verbose `description` strings inside `parameters`
/// JSON (`<= 80` chars) while preserving 100% of property names, types, enums,
/// defaults, and `required` fields so execution and JSON schema validation stay
/// bit-for-bit compatible.
pub fn compact_tool_definition(
    mut def: crate::api::types::ToolDefinition,
) -> crate::api::types::ToolDefinition {
    def.function.description = compact_description_text(
        &def.function.description,
        COMPACT_TOOL_DESCRIPTION_MAX_CHARS,
    );
    compact_schema_descriptions(&mut def.function.parameters);
    def
}

/// Compact potentially multi-sentence prose to a single sentence capped at
/// `max_chars` Unicode scalar values, truncating cleanly at a sentence or word
/// boundary.
fn compact_description_text(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() || max_chars == 0 {
        return String::new();
    }

    let first_sentence = extract_first_sentence(&normalized);
    truncate_at_word_boundary(first_sentence, max_chars)
}

/// Extract the first sentence from whitespace-normalized text without breaking
/// on common inline abbreviations (`e.g.`, `i.e.`, `etc.`) or dotted literals
/// like `*.rs` / `v1.0` (which are not followed by whitespace).
fn extract_first_sentence(normalized: &str) -> &str {
    let bytes = normalized.as_bytes();
    for (idx, ch) in normalized.char_indices() {
        if matches!(ch, '.' | '!' | '?') {
            let next_idx = idx + ch.len_utf8();
            let at_end = next_idx >= bytes.len();
            let followed_by_space = !at_end && normalized[next_idx..].starts_with(' ');
            if at_end || followed_by_space {
                let candidate = &normalized[..next_idx];
                if ch == '.' && ends_with_common_abbreviation(candidate) {
                    continue;
                }
                return candidate;
            }
        }
    }
    normalized
}

fn ends_with_common_abbreviation(prefix: &str) -> bool {
    let lower = prefix.to_ascii_lowercase();
    ["e.g.", "i.e.", "etc."].iter().any(|abbr| {
        lower.ends_with(abbr)
            && lower
                .len()
                .checked_sub(abbr.len())
                .and_then(|start| {
                    if start == 0 {
                        Some(true)
                    } else {
                        lower[..start]
                            .chars()
                            .next_back()
                            .map(|c| !c.is_alphanumeric())
                    }
                })
                .unwrap_or(false)
    })
}

/// Truncate `text` to at most `max_chars` Unicode scalar values on a clean
/// word boundary.
fn truncate_at_word_boundary(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars <= 3 {
        return text.chars().take(max_chars).collect();
    }

    let limit = max_chars - 3;
    let prefix: String = text.chars().take(limit).collect();
    let next_is_space = text.chars().nth(limit).is_some_and(char::is_whitespace);
    let cut = if next_is_space {
        prefix.as_str()
    } else if let Some(space_idx) = prefix.rfind(char::is_whitespace) {
        if space_idx > 0 {
            &prefix[..space_idx]
        } else {
            prefix.as_str()
        }
    } else {
        prefix.as_str()
    };

    let trimmed = cut
        .trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '('));
    if trimmed.is_empty() {
        format!("{}...", prefix.trim_end())
    } else {
        format!("{trimmed}...")
    }
}

/// Recursively compact `description` string values inside JSON Schema
/// `properties` (and nested `items` / `additionalProperties` / combinators) to
/// `<= COMPACT_PROPERTY_DESCRIPTION_MAX_CHARS` chars while leaving all other
/// schema fields untouched.
fn compact_schema_descriptions(schema: &mut Value) {
    let Some(obj) = schema.as_object_mut() else {
        return;
    };

    if let Some(Value::String(desc)) = obj.get_mut("description") {
        *desc = compact_description_text(desc, COMPACT_PROPERTY_DESCRIPTION_MAX_CHARS);
    }

    if let Some(Value::Object(props)) = obj.get_mut("properties") {
        for prop_schema in props.values_mut() {
            compact_schema_descriptions(prop_schema);
        }
    }

    if let Some(items) = obj.get_mut("items") {
        compact_schema_descriptions(items);
    }

    if let Some(addl) = obj.get_mut("additionalProperties") {
        if addl.is_object() {
            compact_schema_descriptions(addl);
        }
    }

    for combinator in ["oneOf", "anyOf", "allOf"] {
        if let Some(Value::Array(variants)) = obj.get_mut(combinator) {
            for variant in variants.iter_mut() {
                compact_schema_descriptions(variant);
            }
        }
    }
}

#[cfg(test)]
mod hot_reload_and_ui_tree_registry_tests {
    use super::*;

    #[tokio::test]
    async fn reload_safety_config_preserves_activation_and_updates_live_file_tools() {
        let ws = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        let extra_file = extra.path().join("shared.txt");
        std::fs::write(&extra_file, "live-reload-ok").unwrap();

        let initial_safety = crate::config::SafetyConfig {
            allowed_paths: vec![format!("{}/**", ws.path().display())],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        let mut registry = ToolRegistry::with_safety_config(Some(&initial_safety));
        registry.set_workspace_root(workspace_root::WorkspaceRoot::fixed(
            ws.path().to_path_buf(),
        ));
        assert!(registry.get("computer_ui_tree").is_some());
        assert!(registry.activate("patch_apply"));
        assert!(registry.promote_to_critical("git_commit"));

        let blocked = registry
            .execute(
                "file_read",
                serde_json::json!({"path": extra_file.to_string_lossy()}),
            )
            .await;
        assert!(blocked.is_err());

        let elevated_safety = crate::config::SafetyConfig {
            allowed_paths: vec![
                format!("{}/**", ws.path().display()),
                format!("{}/**", extra.path().display()),
            ],
            denied_paths: Vec::new(),
            ..Default::default()
        };
        registry.reload_safety_config(&elevated_safety);

        assert!(registry.is_activated("patch_apply"));
        assert!(registry
            .list_critical()
            .iter()
            .any(|t| t.name() == "git_commit"));
        let allowed = registry
            .execute(
                "file_read",
                serde_json::json!({"path": extra_file.to_string_lossy()}),
            )
            .await
            .expect("live reload must allow newly permitted directory");
        assert!(allowed.to_string().contains("live-reload-ok"));
    }
}

#[cfg(test)]
#[path = "../../tests/unit/tools/mod_test.rs"]
mod tests;
