//! Unified command registry — single source of truth for all slash commands.
//!
//! All command metadata (name, description, aliases, category) is defined here.
//! The completer, highlighter, help system, and input defaults all derive from this registry.

/// A registered slash command.
#[derive(Debug, Clone)]
pub struct CommandEntry {
    /// The canonical command string (e.g., "/help", "/ctx load")
    pub name: &'static str,
    /// Short description for completion hints and help
    pub description: &'static str,
    /// Category for grouping in help output
    pub category: CommandCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandCategory {
    General,
    Context,
    Navigation,
    Git,
    Tools,
    Session,
    Display,
}

/// The complete command registry. Every slash command must be registered here.
pub static COMMANDS: &[CommandEntry] = &[
    // General
    CommandEntry {
        name: "/help",
        description: "Show help and available commands",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/quit",
        description: "Exit interactive mode and save session",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/exit",
        description: "Exit interactive mode and save session",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/q",
        description: "Exit interactive mode (alias for /quit)",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/status",
        description: "Show agent status and context usage",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/stats",
        description: "Show session statistics",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/mode",
        description: "Cycle execution mode (normal/auto-edit/yolo/daemon)",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/config",
        description: "Show current configuration",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/cost",
        description: "Show token usage and cost estimate",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/model",
        description: "Show or switch the current model",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/garden",
        description: "Show the garden status",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/journal",
        description: "Show the session journal",
        category: CommandCategory::General,
    },
    CommandEntry {
        name: "/palette",
        description: "Open the command palette",
        category: CommandCategory::General,
    },
    // Context
    CommandEntry {
        name: "/ctx",
        description: "Show context window usage",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/ctx clear",
        description: "Clear loaded context files",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/ctx load",
        description: "Load files into context",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/ctx reload",
        description: "Reload previously loaded context files",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/ctx copy",
        description: "Copy context to clipboard",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/context",
        description: "Show context window usage (alias for /ctx)",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/compress",
        description: "Run the in-task context compressor now",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/scan",
        description: "Index a folder/file for RAG semantic search",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/memory",
        description: "Show memory hierarchy status",
        category: CommandCategory::Context,
    },
    // Display
    CommandEntry {
        name: "/compact",
        description: "Compact context (LLM summary; local fallback)",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/compact micro",
        description: "Fast local compression (no API call)",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/compact auto",
        description: "LLM-based summarization",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/compact full",
        description: "Summarize and re-inject recent files",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/compact stats",
        description: "Show compression statistics",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/verbose",
        description: "Toggle verbose output",
        category: CommandCategory::Display,
    },
    CommandEntry {
        name: "/clear",
        description: "Clear the conversation",
        category: CommandCategory::Display,
    },
    CommandEntry {
        name: "/theme",
        description: "Switch color theme",
        category: CommandCategory::Display,
    },
    // Tools & Analysis
    CommandEntry {
        name: "/last",
        description: "Show details of the last tool execution",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug",
        description: "Show current task tool history and recent errors",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug full",
        description: "Show full args/results for the current task",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug tool",
        description: "Show one tool call with full details",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug state",
        description: "Show task-state memory for the current task",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug-log",
        description: "Show the persistent session execution log",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/debug-log full",
        description: "Show full recent session log entries",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/tools",
        description: "List available tools",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/guide",
        description: "Interactive small-model picker, 4 GiB disk guard, live activation & chat tour",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/endpoint",
        description: "Inspect endpoint health, scout live providers, or switch/recover local models",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/survey",
        description: "Measured host RAM/VRAM/disk cohort fit survey & 1-step model selection (/survey 1..6)",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/upgrade",
        description: "Atomic SHA-256-verified local GGUF model switch (gemma, lfm3, lfm3-256k, bonsai, inkling)",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/mobile",
        description: "Probe ADB/Seeker devices, mobile capability fleet, prompt, or USB align",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/analyze",
        description: "Analyze the current codebase",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/review",
        description: "Review recent changes",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/plan",
        description: "Enter plan mode (read-only tools only)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/execute",
        description: "Approve plan and start execution",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/modify",
        description: "Exit plan mode without executing",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/swarm",
        description: "Launch multi-agent swarm",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/orchestrate",
        description: "Run multi-agent orchestrated task with supervised subagents",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent",
        description: "Manage supervised subagents (spawn|list|status|logs|pause|resume|steer|wait|abort|reap)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent spawn",
        description: "Spawn an isolated supervised subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent list",
        description: "List active and completed subagents",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent status",
        description: "Show detailed status for a subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent logs",
        description: "Show recent events and output for a subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent pause",
        description: "Pause a running subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent resume",
        description: "Resume a paused subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent steer",
        description: "Send steering guidance to a subagent",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent send",
        description: "Send steering guidance to a subagent (alias for /subagent steer)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent wait",
        description: "Wait for subagent(s) to finish",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent abort",
        description: "Cooperatively abort subagent(s)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent kill",
        description: "Cooperatively abort subagent(s) (alias for /subagent abort)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/subagent reap",
        description: "Remove finished subagents from the session roster",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/agents",
        description: "Inspect or control supervised subagents (list, status, logs, cancel, wait)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/ps",
        description: "Inspect or manage background processes (list, logs, stop, clean)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/resources",
        description: "Inspect or reap tracked session resources and system pressure",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/schedule",
        description: "List scheduled cron jobs or execute due jobs (list, run-due)",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/models",
        description: "List verified local boot models, cache headroom, and active engine status",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/access",
        description: "Inspect, allow, or revoke live session directory access (status, check, allow, revoke)",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/taint",
        description: "Inspect or interactively declassify session capability taint airlock (status, clear)",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/queue",
        description: "Enqueue a message for later processing",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/queue list",
        description: "Show queued messages",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/queue clear",
        description: "Clear all queued messages",
        category: CommandCategory::Tools,
    },
    CommandEntry {
        name: "/queue drop",
        description: "Remove a queued message by index",
        category: CommandCategory::Tools,
    },
    // Git
    CommandEntry {
        name: "/diff",
        description: "Show git diff --stat",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/git",
        description: "Show git status",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/undo",
        description: "Undo the most recent causal file edit or device transaction",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/redo",
        description: "Redo the last undone causal file edit or device transaction",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/worktree",
        description: "Worktree management commands",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/worktree enter",
        description: "Create and enter a git worktree",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/worktree exit",
        description: "Exit current worktree",
        category: CommandCategory::Git,
    },
    CommandEntry {
        name: "/worktree list",
        description: "List all git worktrees",
        category: CommandCategory::Git,
    },
    // Session
    CommandEntry {
        name: "/copy",
        description: "Copy last response to clipboard",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/restore",
        description: "Restore from checkpoint",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/timeline",
        description: "View timeline and restore checkpoints (alias for /restore)",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/chat",
        description: "Chat session management",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/chat save",
        description: "Save the current chat session",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/chat resume",
        description: "Resume a saved chat session",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/chat list",
        description: "List saved chat sessions",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/chat delete",
        description: "Delete a saved chat session",
        category: CommandCategory::Session,
    },
    CommandEntry {
        name: "/vim",
        description: "Toggle vim/emacs input mode",
        category: CommandCategory::General,
    },
    // Learning / Code Education
    CommandEntry {
        name: "/explain",
        description: "Explain code in a file or set explanation level",
        category: CommandCategory::Tools,
    },
    // Dream System (Memory Consolidation)
    CommandEntry {
        name: "/dream",
        description: "Trigger or check status of memory consolidation (dream)",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/dream status",
        description: "Show dream system status",
        category: CommandCategory::Context,
    },
    CommandEntry {
        name: "/dream force",
        description: "Force immediate memory consolidation",
        category: CommandCategory::Context,
    },
];

/// Exit commands (not slash commands but valid input to exit)
pub static EXIT_COMMANDS: &[&str] = &["exit", "quit"];

/// Slash commands that end a session. `/q` is registered above as the
/// `/quit` alias, so every loop that honours `/quit` must honour `/q` too.
pub static EXIT_SLASH_COMMANDS: &[&str] = &["/exit", "/quit", "/q"];

/// THE exit-command predicate shared by every session loop (interactive
/// REPL, basic REPL, TUI dashboard + its agent bridge, multi-agent chat).
/// Exact match on the already-trimmed input: `exit`, `quit`, `/exit`,
/// `/quit`, `/q`. Loops previously kept private copies that drifted (the TUI
/// bridge had no `/q`, so `/q` there was dispatched to the agent as a task).
pub fn is_exit_command(input: &str) -> bool {
    EXIT_COMMANDS.contains(&input) || EXIT_SLASH_COMMANDS.contains(&input)
}

/// Aliases that stay ACCEPTED (dispatch, highlighting, completion of the
/// exact word) but are not OFFERED in the slash menu: each duplicates a
/// canonical entry that is listed (0.9.1: the menu showed /quit /exit /q,
/// /ctx /context and /restore /timeline side by side, plus the bare words
/// `exit`/`quit`).
pub static MENU_HIDDEN_ALIASES: &[&str] = &[
    "/exit",
    "/q",
    "/context",
    "/timeline",
    "/subagent send",
    "/subagent kill",
    "exit",
    "quit",
];

/// Whether the menu should offer `name` for what the user typed: hidden
/// aliases only when typed out exactly (so `/q` + Enter still submits).
pub fn offered_in_menu(name: &str, typed: &str) -> bool {
    !MENU_HIDDEN_ALIASES.contains(&name) || name == typed
}

/// Get all command names (for completions and highlighting)
pub fn command_names() -> Vec<String> {
    let mut names: Vec<String> = COMMANDS.iter().map(|c| c.name.to_string()).collect();
    names.extend(EXIT_COMMANDS.iter().map(|s| s.to_string()));
    names
}

/// Get command description by name (for completion hints)
pub fn command_description(name: &str) -> Option<&'static str> {
    COMMANDS
        .iter()
        .find(|c| c.name == name)
        .map(|c| c.description)
}

/// Check if a string is a recognized command (for highlighting)
pub fn is_known_command(input: &str) -> bool {
    let trimmed = input.trim();
    COMMANDS
        .iter()
        .any(|c| trimmed == c.name || trimmed.starts_with(&format!("{} ", c.name)))
        || EXIT_COMMANDS.contains(&trimmed)
}

#[cfg(test)]
#[path = "../../tests/unit/input/command_registry/command_registry_test.rs"]
mod tests;

#[cfg(test)]
mod ops_registry_tests {
    use super::*;

    #[test]
    fn ops_panel_access_taint_and_redo_commands_are_registered() {
        for cmd in [
            "/agents",
            "/ps",
            "/resources",
            "/schedule",
            "/models",
            "/access",
            "/taint",
            "/undo",
            "/redo",
        ] {
            assert!(is_known_command(cmd), "{cmd} must be registered");
            assert!(
                command_description(cmd).is_some_and(|d| !d.is_empty()),
                "{cmd} must have description"
            );
        }
        assert!(is_known_command("/access allow ./docs"));
        assert!(is_known_command("/schedule run-due --dry-run"));
        assert!(is_known_command("/taint clear"));
    }
}
