use crate::safety::git_exec::{GitScope, SanitizedGitExt};
use anyhow::Result;
use colored::*;
use std::sync::Arc;
use std::time::Instant;

use crate::tools::workspace_root::CommandRootExt;

use super::*;

mod helpers;
pub mod ops_panel;
pub(crate) use helpers::*;

/// Return `true` when a queued follow-up message should be skipped as a
/// single-line slash command rather than sent to `run_task`.
/// Multiline `/`-prefixed pastes and Unix paths (`/tmp/foo.rs`) return `false`.
pub(crate) fn should_skip_queued_slash_command(content: &str) -> bool {
    looks_like_slash_command(content.trim_start())
}

/// Render the interactive REPL `/model <name>` outcome line, explicitly
/// distinguishing live switches, live rollbacks, and offline endpoint rollbacks.
pub(crate) fn render_interactive_model_switch_outcome(
    agent: &Agent,
    outcome: &ModelSwitchOutcome,
) -> String {
    match outcome {
        ModelSwitchOutcome::Switched { .. } | ModelSwitchOutcome::RolledBackLive { .. } => {
            outcome.render_slash_message(agent)
        }
        ModelSwitchOutcome::RolledBackOffline { .. } => outcome.render_slash_message(agent),
    }
}

impl Agent {
    /// Start the interactive REPL loop (readline-based with tool-name autocomplete).
    ///
    /// Reads user input line-by-line, dispatches slash commands (e.g. `/help`,
    /// `/swarm`, `/copy`), and routes regular messages through `run_task`.
    /// Falls back to a basic `stdin` reader when the terminal is not interactive
    /// or reedline initialisation fails.
    pub async fn interactive(&mut self) -> Result<()> {
        // Run the session with this agent's workspace root installed as the
        // task-local root (see `run_task`).
        self.sync_ambient_workspace_root();
        let root = self.tools.workspace_root().clone();
        let result = self.interactive_in_root_boxed(root).await;
        self.run_supervisor().abort_all().await;
        self.run_supervisor().reap_terminal().await;
        // Session end on every way out of the REPL (exit command, Ctrl-D,
        // double Ctrl-C, or an I/O error): drain everything this session
        // still owns (kept resources included), then sweep any unregistered
        // managed process. Only a forced exit (triple Ctrl-C, second
        // signal) skips it; the next start's reaper report finds those.
        self.teardown_session_resources().await;
        crate::tools::process::cleanup_all_processes().await;
        result
    }

    #[inline(never)]
    fn interactive_in_root_boxed(
        &mut self,
        root: crate::tools::workspace_root::WorkspaceRoot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(crate::tools::workspace_root::scope(
            root,
            self.interactive_in_root(),
        ))
    }

    #[inline(never)]
    fn interactive_basic_boxed(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + '_>> {
        Box::pin(self.interactive_basic())
    }

    async fn interactive_in_root(&mut self) -> Result<()> {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() {
            eprintln!("Terminal input unavailable, falling back to basic mode...");
            return self.interactive_basic_boxed().await;
        }

        use crate::input::{InputConfig, ReadlineResult, SelfwareEditor};

        let cancel = self.cancel_token();
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });

        // Get tool names for autocomplete
        let tool_names: Vec<String> = self
            .tools
            .list()
            .iter()
            .map(|t| t.name().to_string())
            .collect();

        // Create the editor with autocomplete
        let config = InputConfig {
            tool_names,
            ..Default::default()
        };

        let mut editor = match SelfwareEditor::new(config) {
            Ok(e) => e,
            Err(e) => {
                // Fall back to basic input if reedline fails
                eprintln!("Note: Advanced input unavailable ({}), using basic mode", e);
                return self.interactive_basic().await;
            }
        };

        // Display current mode
        let mode_indicator = match self.execution_mode() {
            crate::config::ExecutionMode::Normal => "[normal]",
            crate::config::ExecutionMode::AutoEdit => "[auto-edit]",
            crate::config::ExecutionMode::Yolo => "[YOLO]",
            crate::config::ExecutionMode::Daemon => "[DAEMON]",
        };

        // Compact welcome (0.9.1 field finding: two greetings plus the
        // full-screen /ctx panel printed before the user typed anything):
        // one greeting, the model/context/dir line, three hints. The big
        // context panel stays behind /ctx.
        let ascii_chrome = crate::ui::style::is_ascii_mode();
        let raw_greeting = helpers::welcome_greeting(&whoami::username().unwrap_or_default());
        let greeting = if ascii_chrome {
            crate::ui::style::ascii_sanitize_ui_chrome(&raw_greeting)
        } else {
            raw_greeting
        };
        let brand = if ascii_chrome {
            "[SW] Selfware"
        } else {
            "🦊 Selfware"
        };
        let sep = if ascii_chrome { "|" } else { "·" };
        println!(
            "{} {} {}",
            brand.bright_cyan(),
            mode_indicator.bright_yellow(),
            greeting.dimmed()
        );
        self.show_startup_context();
        // Discover user skills so /skills can list them and /<name> injects them.
        let skill_registry = crate::skills::SkillRegistry::discover();
        let skills_hint = if skill_registry.is_empty() {
            String::new()
        } else {
            format!(
                " {sep} {} for {} skill(s)",
                "/skills".bright_cyan(),
                skill_registry.len()
            )
        };
        println!(
            "  {} commands {sep} {} context details {sep} {} to exit{}",
            "/help".bright_cyan(),
            "/ctx".bright_cyan(),
            "/quit".bright_cyan(),
            skills_hint,
        );

        let mut consecutive_errors = 0;
        const MAX_CONSECUTIVE_ERRORS: u32 = 3;
        let mut last_ctrl_c: Option<(Instant, u32)> = None; // (timestamp, tap_count)

        loop {
            // Check global shutdown flag (e.g. from SIGTERM)
            if crate::is_shutdown_requested() {
                println!("\n{}", "Shutdown requested, exiting...".bright_yellow());
                break;
            }

            // Auto-refresh stale files before prompting
            let refreshed = self.refresh_stale_context_files().await;
            if refreshed > 0 {
                println!(
                    "  {} Refreshed {} modified file{} in context",
                    "⟳".bright_cyan(),
                    refreshed,
                    if refreshed == 1 { "" } else { "s" }
                );
            }

            // Print status bar and update prompt with context usage before each input
            self.print_status_bar();
            let step = self.loop_control.current_step();
            // The status bar just printed already names the model and the
            // context usage; an empty model keeps the prompt's right side
            // blank instead of repeating both (0.9.1 field test showed
            // "[qwen38-flash-next] 13.3% used" under the status bar).
            editor.set_prompt_full_context("", step, 0.0);

            // Use maybe_block_in_place to prevent blocking multi-threaded workers
            // without panicking on current_thread runtimes.
            let readline_res = {
                let _wait_guard = crate::ReplInputWaitGuard::enter();
                crate::maybe_block_in_place(|| editor.read_line())
            };
            let input = match readline_res {
                Ok(ReadlineResult::Line(line)) => {
                    consecutive_errors = 0;
                    last_ctrl_c = None;
                    self.reset_cancellation();
                    line
                }
                Ok(ReadlineResult::Interrupt) => {
                    consecutive_errors = 0;
                    self.reset_cancellation();

                    // Triple-tap Ctrl+C for immediate force quit
                    // Double-tap for graceful exit
                    const DOUBLE_TAP_MS: u128 = 3000; // 3 seconds (was 1.5)
                    const FORCE_QUIT_TAPS: u32 = 3;

                    let now = Instant::now();
                    let tap_count = if let Some((last, count)) = last_ctrl_c {
                        if now.duration_since(last).as_millis() < DOUBLE_TAP_MS {
                            count + 1
                        } else {
                            1 // Reset if too slow
                        }
                    } else {
                        1
                    };

                    last_ctrl_c = Some((now, tap_count));

                    if tap_count >= FORCE_QUIT_TAPS {
                        // Force quit immediately
                        println!("\n\x1b[1m\x1b[91m⚠️  FORCE QUIT - Exiting immediately\x1b[0m");
                        // `exit()` runs no destructors: put the terminal back
                        // (cooked mode, visible cursor) so the user's shell is
                        // not left without echo after a force quit.
                        crate::output::restore_terminal_before_exit();
                        // 130 = 128 + SIGINT, matching the signal handler's
                        // forced exit on a repeated Ctrl-C (src/main.rs).
                        std::process::exit(130);
                    } else if tap_count == 2 {
                        // Graceful exit on double-tap
                        println!("\n\x1b[1m\x1b[33m👋 Gracefully exiting... (saving checkpoint if needed)\x1b[0m");
                        break;
                    } else {
                        // First tap - show clear instructions
                        eprintln!("\n");
                        eprintln!("╔════════════════════════════════════════════════════════════╗");
                        eprintln!("║  \x1b[1m\x1b[97mINTERRUPT RECEIVED\x1b[0m                                       ║");
                        eprintln!("╠════════════════════════════════════════════════════════════╣");
                        eprintln!("║  Current task cancelled. Options:                          ║");
                        eprintln!("║                                                            ║");
                        eprintln!("║  • \x1b[1mCtrl+C again\x1b[0m      → Exit gracefully (within 3s)         ║");
                        eprintln!("║  • \x1b[1mCtrl+C ×3\x1b[0m         → Force quit immediately              ║");
                        eprintln!("║  • \x1b[1mType 'exit'\x1b[0m       → Exit at prompt                     ║");
                        eprintln!("║  • \x1b[1mType a command\x1b[0m    → Continue with new task             ║");
                        eprintln!("╚════════════════════════════════════════════════════════════╝");
                    }
                    continue;
                }
                Ok(ReadlineResult::Eof) => break,
                Ok(ReadlineResult::HostCommand(cmd)) => {
                    last_ctrl_c = None;
                    match cmd.as_str() {
                        "__toggle_yolo__" => {
                            use crate::config::ExecutionMode;
                            let new_mode = match self.execution_mode() {
                                ExecutionMode::Yolo => ExecutionMode::Normal,
                                _ => ExecutionMode::Yolo,
                            };
                            self.set_execution_mode(new_mode);
                            let label = match new_mode {
                                ExecutionMode::Yolo => "YOLO".bright_red(),
                                _ => "Normal".bright_green(),
                            };
                            println!("{} Mode: {}", "⚡".bright_yellow(), label);
                        }
                        "__cycle_mode__" | "__toggle_auto_edit__" => {
                            use crate::config::ExecutionMode;
                            let new_mode = self.cycle_execution_mode();
                            let (icon, label) = match new_mode {
                                ExecutionMode::Normal => ("🟢", "Normal".bright_green()),
                                ExecutionMode::AutoEdit => ("✏️", "Auto-Edit".bright_cyan()),
                                ExecutionMode::Yolo => ("⚡", "YOLO".bright_red()),
                                ExecutionMode::Daemon => ("🔄", "Daemon".bright_magenta()),
                            };
                            println!("{} Mode: {}", icon, label);
                        }
                        _ => {}
                    }
                    continue;
                }
                Err(e) => {
                    consecutive_errors += 1;
                    if consecutive_errors >= MAX_CONSECUTIVE_ERRORS {
                        eprintln!("Terminal input unavailable, falling back to basic mode...");
                        return self.interactive_basic().await;
                    }
                    eprintln!("Input error: {}", e);
                    continue;
                }
            };

            let input = input.trim();
            let is_single_line = !input.contains(['\n', '\r']);

            if is_single_line {
                if is_exit_command(input) {
                    // Session-exit usage summary (claude prints usage on quit) —
                    // the same session fold as /cost, not the process-global
                    // main-loop counter (which disagreed with /cost).
                    if let Some(mut line) = self
                        .session_usage()
                        .render_quit_line(self.session_main_loop_tokens())
                    {
                        if let Some(savings) = self.session_openrouter_savings() {
                            line.push_str(&format!(" · {}", savings.summary_line()));
                        }
                        println!("{line}");
                    }
                    break;
                }

                // Shell escape: !command runs via shared shell_passthrough (same
                // context capture + secret redaction + 4K cap as TUI and basic REPL)
                if input.starts_with('!') {
                    let Some(cmd) = input.strip_prefix('!').map(str::trim) else {
                        println!("{} Usage: !<command>", "ℹ".bright_yellow());
                        continue;
                    };
                    if cmd.is_empty() {
                        println!("{} Usage: !<command>", "ℹ".bright_yellow());
                    } else {
                        let rendered = self.shell_passthrough(cmd).await;
                        println!("{rendered}");
                    }
                    continue;
                }

                if input == "/help" {
                    let colour = colored::control::SHOULD_COLORIZE.should_colorize();
                    let (border, reset) = if colour {
                        ("\x1b[96m", "\x1b[0m")
                    } else {
                        ("", "")
                    };
                    println!();
                    for line in crate::ui::components::frame_box(
                        "SELFWARE COMMANDS",
                        &helpers::repl_help_rows(),
                        54,
                        border,
                        reset,
                    ) {
                        println!("{line}");
                    }
                    println!();
                    continue;
                }

                if input == "/status" {
                    let mode_str = match self.execution_mode() {
                        crate::config::ExecutionMode::Normal => "Normal",
                        crate::config::ExecutionMode::AutoEdit => "Auto-Edit",
                        crate::config::ExecutionMode::Yolo => "YOLO",
                        crate::config::ExecutionMode::Daemon => "Daemon",
                    };
                    let active_tokens = self.estimate_messages_tokens();
                    println!("Messages in context: {}", self.messages.len());
                    println!("Memory entries: {}", self.memory.len());
                    println!(
                        "Estimated tokens: {} / {}",
                        active_tokens, self.max_context_tokens
                    );
                    println!(
                        "Near limit: {}",
                        active_tokens * 10 / 8 >= self.max_context_tokens
                    );
                    println!("Current step: {}", self.loop_control.current_step());
                    println!("Execution mode: {}", mode_str.bright_yellow());
                    if let Some(snap) = self.latest_prefill_progress_snapshot() {
                        println!(
                            "Last prefill: phase={}, elapsed={}ms, prompt=~{} ({} prefix-cached), ttft={}ms, decode={}ms",
                            snap.prefill_phase,
                            snap.elapsed_ms,
                            snap.estimated_prompt_tokens,
                            snap.prefix_cache_reused_tokens,
                            snap.first_token_latency_ms
                                .map(|ms| ms.to_string())
                                .unwrap_or_else(|| "n/a".to_string()),
                            snap.decode_elapsed_ms
                        );
                    }
                    continue;
                }

                if input == "/stats" {
                    self.show_session_stats().await;
                    continue;
                }

                if input == "/context" || input == "/ctx" {
                    self.show_context_stats();
                    continue;
                }
                if input == "/context clear" || input == "/ctx clear" {
                    self.clear_context();
                    println!("{} Context cleared", "🗑️".bright_green());
                    continue;
                }
                if input.starts_with("/context load ") || input.starts_with("/ctx load ") {
                    let Some(pattern) = input
                        .strip_prefix("/context load ")
                        .or_else(|| input.strip_prefix("/ctx load "))
                        .map(str::trim)
                    else {
                        println!("{} Usage: /context load <glob>", "ℹ".bright_yellow());
                        continue;
                    };
                    match self.load_files_to_context(pattern).await {
                        Ok(count) => println!(
                            "{} Loaded {} files into context",
                            "📂".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error loading files: {}", "❌".bright_red(), e),
                    }
                    continue;
                }
                if input == "/context reload" || input == "/ctx reload" {
                    match self.reload_context().await {
                        Ok(count) => println!(
                            "{} Reloaded {} files into context",
                            "🔄".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error reloading: {}", "❌".bright_red(), e),
                    }
                    continue;
                }
                if input == "/context copy" || input == "/ctx copy" {
                    match self.copy_sources_to_clipboard().await {
                        Ok(size) => {
                            println!("{} Copied {} chars to clipboard", "📋".bright_green(), size)
                        }
                        Err(e) => println!("{} Error copying: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/compress" {
                    match self.compress_context().await {
                        Ok(saved) => {
                            if saved > 0 {
                                println!("{} Saved {} tokens", "✓".bright_green(), saved);
                            }
                        }
                        Err(e) => println!("{} Compression error: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input.starts_with("/scan") {
                    let path_arg = input.strip_prefix("/scan").map(str::trim).unwrap_or(".");
                    if path_arg.is_empty() || path_arg == "help" {
                        println!("{} Usage: /scan <path>", "i".bright_yellow());
                        println!("  Index a folder or file for RAG semantic search.");
                        println!("  Example: /scan ./src");
                        continue;
                    }
                    self.handle_scan_command(path_arg).await;
                    continue;
                }

                if input == "/clear" {
                    self.messages.retain(|m| m.role == "system");
                    // Retaining by role keeps the system messages but NOT the
                    // previous task's per-turn state: the accumulated focus
                    // overlay on messages[0], current_task_context, and
                    // last_assistant_response would otherwise leak the old task
                    // into the next answer. Reset that state explicitly.
                    self.reset_session_for_clear();
                    self.memory.clear();
                    println!("Conversation cleared (system prompt retained)");
                    continue;
                }

                if input == "/tools" {
                    for tool in self.tools.list() {
                        println!("  - {}: {}", tool.name(), tool.description());
                    }
                    continue;
                }

                if input == "/yolo" || input.starts_with("/yolo ") {
                    let arg = input.strip_prefix("/yolo").map(str::trim).unwrap_or("");
                    match self.apply_yolo_slash_arg(arg) {
                        Ok((new_mode, summary)) => {
                            println!(
                                "{} Mode: {} ({})",
                                "⚡".bright_yellow(),
                                new_mode.description().bright_yellow(),
                                summary.dimmed()
                            );
                        }
                        Err(usage) => println!("{} {}", "ℹ".bright_yellow(), usage),
                    }
                    continue;
                }

                if input == "/sandbox" || input.starts_with("/sandbox ") {
                    let sub = input.strip_prefix("/sandbox").map(str::trim).unwrap_or("");
                    match sub.to_ascii_lowercase().as_str() {
                        "" | "status" => {
                            let rt = crate::tools::shell_exec::detect_container_runtime()
                                .unwrap_or("none detected");
                            println!(
                                "/sandbox: {} (runtime: {rt}, image: {})",
                                if self.config().yolo.sandbox
                                    || crate::tools::shell_exec::is_container_sandbox_enabled()
                                {
                                    "ON"
                                } else {
                                    "OFF"
                                },
                                crate::tools::shell_exec::container_sandbox_image()
                            );
                        }
                        "on" | "true" | "1" | "enable" => {
                            self.set_sandbox_mode(true);
                            let rt = crate::tools::shell_exec::detect_container_runtime()
                                .unwrap_or("none detected");
                            println!("/sandbox: container isolation ENABLED (runtime: {rt})");
                        }
                        "off" | "false" | "0" | "disable" => {
                            self.set_sandbox_mode(false);
                            println!("/sandbox: container isolation DISABLED");
                        }
                        _ => println!("Usage: /sandbox [on|off|status]"),
                    }
                    continue;
                }

                if input == "/mode" || input.starts_with("/mode ") {
                    let arg = input.strip_prefix("/mode").map(str::trim).unwrap_or("");
                    let target = if arg.is_empty() {
                        Some(self.cycle_execution_mode())
                    } else {
                        crate::config::ExecutionMode::parse_user_arg(arg).inspect(|&m| {
                            self.set_execution_mode(m);
                        })
                    };
                    match target {
                        Some(new_mode) => {
                            println!(
                                "{} Mode: {}",
                                "🔄".bright_cyan(),
                                new_mode.description().bright_yellow()
                            );
                        }
                        None => println!(
                            "{} Unknown mode '{}'. Valid modes: normal, auto-edit, yolo, daemon",
                            "ℹ".bright_yellow(),
                            arg
                        ),
                    }
                    continue;
                }

                // Context management commands
                if input == "/context" || input == "/ctx" {
                    self.show_context_stats();
                    continue;
                }

                if input == "/context clear" || input == "/ctx clear" {
                    self.clear_context();
                    println!("{} Context cleared", "🗑️".bright_green());
                    continue;
                }

                if input.starts_with("/context load ") || input.starts_with("/ctx load ") {
                    let Some(pattern) = input
                        .strip_prefix("/context load ")
                        .or_else(|| input.strip_prefix("/ctx load "))
                        .map(str::trim)
                    else {
                        println!("{} Usage: /context load <glob>", "ℹ".bright_yellow());
                        continue;
                    };
                    match self.load_files_to_context(pattern).await {
                        Ok(count) => println!(
                            "{} Loaded {} files into context",
                            "📂".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error loading files: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/context reload" || input == "/ctx reload" {
                    match self.reload_context().await {
                        Ok(count) => println!(
                            "{} Reloaded {} files into context",
                            "🔄".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error reloading: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/context copy" || input == "/ctx copy" {
                    match self.copy_sources_to_clipboard().await {
                        Ok(size) => {
                            println!("{} Copied {} chars to clipboard", "📋".bright_green(), size)
                        }
                        Err(e) => println!("{} Error copying: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                // === New slash commands ===

                if input == "/diff" {
                    match tokio::process::Command::new("git")
                        .sanitized_git(self.tools.workspace_root().path(), GitScope::Internal)
                        .in_root(self.tools.workspace_root())
                        .args(["diff", "--stat"])
                        .output()
                        .await
                    {
                        Ok(out) => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            if stdout.trim().is_empty() {
                                println!("{} No changes", "✓".bright_green());
                            } else {
                                println!("{}", stdout);
                            }
                        }
                        Err(e) => println!("{} git diff failed: {}", "✗".bright_red(), e),
                    }
                    continue;
                }

                if input == "/git" {
                    match tokio::process::Command::new("git")
                        .sanitized_git(self.tools.workspace_root().path(), GitScope::Internal)
                        .in_root(self.tools.workspace_root())
                        .args(["status", "--short", "--branch"])
                        .output()
                        .await
                    {
                        Ok(out) => {
                            let stdout = String::from_utf8_lossy(&out.stdout);
                            println!("{}", stdout);
                        }
                        Err(e) => println!("{} git status failed: {}", "✗".bright_red(), e),
                    }
                    continue;
                }

                // Worktree commands
                if input.starts_with("/worktree") {
                    self.handle_worktree_command(input).await;
                    continue;
                }

                if input == "/undo" {
                    println!("{} {}", "↩".bright_green(), self.undo_last_edit().await);
                    continue;
                }

                if input == "/redo" {
                    println!("{} {}", "↪".bright_green(), self.redo_last_edit().await);
                    continue;
                }

                if input == "/permissions" {
                    use crate::config::ExecutionMode;
                    let description = match self.config.execution_mode {
                        ExecutionMode::Normal => "normal — asks for confirmation on mutating tools",
                        ExecutionMode::AutoEdit => "auto-edit — auto-approves file operations",
                        ExecutionMode::Yolo => "yolo — executes all tools without confirmation",
                        ExecutionMode::Daemon => "daemon — permanent yolo",
                    };
                    println!("approval mode: {description}");
                    println!(
                    "change with: /mode (cycle), `-m normal|auto-edit|yolo`, `--yolo`, or SELFWARE_MODE env var"
                );
                    continue;
                }

                if input == "/bug" {
                    println!("selfware bug report");
                    println!("- version: {}", env!("CARGO_PKG_VERSION"));
                    println!("- endpoint: {}", self.config.endpoint);
                    println!("- model: {}", self.config.model);
                    println!("- execution mode: {:?}", self.config.execution_mode);
                    println!(
                        "- config: {}",
                        self.config
                            .loaded_config_path()
                            .map(crate::config::display_config_path)
                            .unwrap_or_else(|| "(defaults / env)".to_string())
                    );
                    continue;
                }

                if input == "/cost" {
                    // One measured session total (every task, main loop + side
                    // calls) with its breakdowns; cost only when the provider
                    // reported it — never from hard-coded per-token prices
                    // (UX field test, 0.9.0) nor from a second counter that
                    // disagreed with the total (0.9.1).
                    let mut lines = self
                        .session_usage()
                        .render_cost_lines(self.session_main_loop_tokens());
                    if let Some(savings) = self.session_openrouter_savings() {
                        lines.push(savings.summary_line());
                    }
                    println!();
                    for (i, line) in lines.iter().enumerate() {
                        if i == 0 {
                            println!("  {} {}", "📊".bright_cyan(), line);
                        } else if i + 1 == lines.len() {
                            println!("  {}", line.dimmed());
                        } else {
                            println!("  {line}");
                        }
                    }
                    println!();
                    continue;
                }

                if input == "/model" {
                    println!();
                    println!("  {} Model Configuration", "🤖".bright_cyan());
                    println!("  Model:       {}", self.config.model.bright_white());
                    println!("  Endpoint:    {}", self.config.endpoint.bright_white());
                    println!(
                        "  Max tokens:  {}",
                        self.config.max_tokens.to_string().bright_white()
                    );
                    println!(
                        "  Temperature: {}",
                        self.config.temperature.to_string().bright_white()
                    );
                    println!(
                        "  Streaming:   {}",
                        if self.config.agent.streaming {
                            "yes".bright_green()
                        } else {
                            "no".bright_red()
                        }
                    );
                    println!(
                        "  Native FC:   {}",
                        if self.effective_native_fc() {
                            "yes".bright_green()
                        } else {
                            "no".bright_red()
                        }
                    );
                    println!();
                    continue;
                }

                if let Some(name) = input.strip_prefix("/model ") {
                    let name = name.trim();
                    if name.is_empty() {
                        println!("{}", crate::cli::model_status_text(self));
                    } else {
                        match self.switch_model_with_local_boot(name).await {
                            Ok(outcome) => {
                                println!(
                                    "{}",
                                    render_interactive_model_switch_outcome(self, &outcome)
                                )
                            }
                            Err(e) => println!("/model failed: {e}"),
                        }
                    }
                    continue;
                }

                // Three-Layer Context Compression commands
                if input == "/compact" {
                    // Default: AutoCompact
                    match self.compact_auto().await {
                        Ok(metrics) => {
                            println!("{} {}", "✓".bright_green(), metrics.summary());
                        }
                        Err(e) => {
                            println!("{} AutoCompact failed: {}", "✗".bright_red(), e);
                            println!("{} Falling back to MicroCompact...", "→".bright_yellow());
                            let metrics = self.compact_micro();
                            println!("{}", metrics.summary());
                        }
                    }
                    continue;
                }

                if input == "/compact micro" {
                    let metrics = self.compact_micro();
                    println!("{} {}", "✓".bright_green(), metrics.summary());
                    continue;
                }

                if input == "/compact auto" {
                    match self.compact_auto().await {
                        Ok(metrics) => {
                            println!("{} {}", "✓".bright_green(), metrics.summary());
                        }
                        Err(e) => {
                            println!("{} AutoCompact failed: {}", "✗".bright_red(), e);
                        }
                    }
                    continue;
                }

                if input == "/compact full" {
                    match self.compact_full().await {
                        Ok(metrics) => {
                            println!("{} {}", "✓".bright_green(), metrics.summary());
                        }
                        Err(e) => {
                            println!("{} FullCompact failed: {}", "✗".bright_red(), e);
                        }
                    }
                    continue;
                }

                if input == "/compact stats" {
                    println!();
                    println!("{}", "📊 Context Compression Stats".bright_cyan());
                    println!("{}", self.compression_stats());
                    continue;
                }

                if input == "/verbose" {
                    let new_verbose = !output::is_verbose();
                    output::init(
                        output::is_compact(),
                        new_verbose,
                        output::should_show_tokens(),
                    );
                    println!(
                        "{} Verbose mode: {}",
                        "⚙".bright_cyan(),
                        if new_verbose {
                            "ON".bright_green()
                        } else {
                            "OFF".bright_red()
                        }
                    );
                    continue;
                }

                if input == "/last" {
                    match self.retrieve_last_tool_output() {
                        Some(output) => {
                            println!();
                            println!(
                                "  {} Last Tool: {} ({}ms)",
                                ">>".bright_cyan(),
                                output.tool_name.bright_white(),
                                output.duration_ms.to_string().dimmed()
                            );
                            if !output.summary.is_empty() {
                                println!("  Summary: {}", output.summary);
                            }
                            let status = if output.success {
                                "success".bright_green()
                            } else {
                                "failed".bright_red()
                            };
                            println!("  Status:  {}", status);
                            if let Some(code) = output.exit_code {
                                println!("  Exit:    {}", code);
                            }
                            if !output.full_output.is_empty() {
                                println!("  {}", "Output:".dimmed());
                                let lines: Vec<&str> = output.full_output.lines().collect();
                                let show = lines.len().min(50);
                                for line in &lines[..show] {
                                    println!("    {}", line);
                                }
                                if lines.len() > 50 {
                                    println!(
                                        "    {} ({} more lines)",
                                        "...".dimmed(),
                                        lines.len() - 50
                                    );
                                }
                            }
                            println!();
                        }
                        None => {
                            println!("{} No tool output captured yet.", "i".bright_yellow());
                        }
                    }
                    continue;
                }

                if input == "/debug" {
                    self.print_execution_debug();
                    continue;
                }

                if input == "/debug full" {
                    self.print_execution_debug_with_options(true);
                    continue;
                }

                if let Some(idx_str) = input.strip_prefix("/debug tool ") {
                    match idx_str.trim().parse::<usize>() {
                        Ok(idx) => self.print_execution_debug_tool_detail(idx),
                        Err(_) => println!("{} Usage: /debug tool <number>", "ℹ".bright_yellow()),
                    }
                    continue;
                }

                if input == "/debug state" {
                    self.print_task_state_debug();
                    continue;
                }

                if input == "/debug-log" {
                    self.print_session_debug_log().await;
                    continue;
                }

                if input == "/debug-log full" {
                    self.print_session_debug_log_with_options(true).await;
                    continue;
                }

                if input == "/config" {
                    println!();
                    println!("  {} Current Configuration", "⚙".bright_cyan());
                    let mode_str = match self.execution_mode() {
                        crate::config::ExecutionMode::Normal => "Normal",
                        crate::config::ExecutionMode::AutoEdit => "Auto-Edit",
                        crate::config::ExecutionMode::Yolo => "YOLO",
                        crate::config::ExecutionMode::Daemon => "Daemon",
                    };
                    println!("  Exec mode:   {}", mode_str.bright_yellow());
                    println!("  Model:       {}", self.config.model.bright_white());
                    println!(
                        "  Max tokens:  {}",
                        self.config.max_tokens.to_string().bright_white()
                    );
                    println!(
                        "  Compact:     {}",
                        if output::is_compact() { "yes" } else { "no" }
                    );
                    println!(
                        "  Verbose:     {}",
                        if output::is_verbose() { "yes" } else { "no" }
                    );
                    println!(
                        "  Show tokens: {}",
                        if output::should_show_tokens() {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!(
                        "  Streaming:   {}",
                        if self.config.agent.streaming {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!(
                        "  Native FC:   {}",
                        if self.effective_native_fc() {
                            "yes"
                        } else {
                            "no"
                        }
                    );
                    println!("  Max iters:   {}", self.config.agent.max_iterations);
                    println!();
                    continue;
                }

                if input == "/memory" {
                    let (entries, tokens, near_limit) = self.memory_stats();
                    println!("Memory entries: {}", entries);
                    println!("Estimated tokens: {}", tokens);
                    println!("Context window: {}", self.memory.context_window());
                    println!("Near limit: {}", near_limit);
                    if !self.memory.is_empty() {
                        println!("\nRecent entries:");
                        println!("{}", self.memory.summary(3));
                    }
                    continue;
                }

                if input == "/review" || input.starts_with("/review ") {
                    let file_path = input
                        .strip_prefix("/review")
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .unwrap_or(".");
                    match self.review(file_path).await {
                        Ok(_) => self.after_task_run().await,
                        Err(e) => println!("{} Error reviewing file: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/analyze" || input.starts_with("/analyze ") {
                    let path = input
                        .strip_prefix("/analyze")
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .unwrap_or(".");
                    match self.analyze(path).await {
                        Ok(_) => self.after_task_run().await,
                        Err(e) => println!("{} Error analyzing: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/doctor" {
                    let report = crate::doctor::run_doctor(None).await;
                    let issues: Vec<&str> = report
                        .checks
                        .iter()
                        .filter(|check| !matches!(check.status, crate::doctor::CheckStatus::Ok))
                        .map(|check| check.name.as_str())
                        .collect();
                    if issues.is_empty() {
                        println!("/doctor: all {} checks passed", report.checks.len());
                    } else {
                        println!("/doctor: {} issue(s) — {}", issues.len(), issues.join(", "));
                    }
                    continue;
                }

                if input == "/mcp" {
                    println!("{}", crate::cli::mcp_servers_text(self.config()));
                    continue;
                }

                if input == "/guide" || input.starts_with("/guide ") {
                    let sub = input.strip_prefix("/guide").map(str::trim).unwrap_or("");
                    if let Some(slug_arg) = crate::cli::guide_cmd::parse_guide_use_subcommand(sub) {
                        println!("🦊 Activating `{slug_arg}` via pure-Rust engine…");
                        match crate::cli::guide_cmd::guide_use_model_for_agent(self, &slug_arg)
                            .await
                        {
                            Ok((_, summary)) => println!("{summary}"),
                            Err(e) => println!("⚠️ {e}"),
                        }
                    } else {
                        let active = self.config().model.clone();
                        println!(
                            "{}",
                            crate::cli::guide_cmd::guide_slash_text(sub, Some(&active)).await
                        );
                    }
                    continue;
                }

                if input == "/tour"
                    || input.starts_with("/tour ")
                    || input == "/walkthrough"
                    || input.starts_with("/walkthrough ")
                {
                    let arg = input
                        .strip_prefix("/tour")
                        .or_else(|| input.strip_prefix("/walkthrough"))
                        .map(str::trim)
                        .unwrap_or("");
                    let ws_root = self.tools.workspace_root().path().to_path_buf();
                    if arg.is_empty() && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                        let mut io = crate::boot::wizard::StdinIo;
                        if let Err(err) =
                            crate::cli::tour_cmd::run_interactive_walkthrough_io(&mut io, &ws_root)
                        {
                            println!("⚠️ Walkthrough error: {err:#}");
                        }
                    } else {
                        let step = arg.parse::<usize>().ok();
                        println!(
                            "{}",
                            crate::cli::tour_cmd::format_walkthrough_text(step, &ws_root)
                        );
                    }
                    continue;
                }

                if input == "/restore-primary" || input.starts_with("/restore-primary ") {
                    match Self::parse_restore_primary_slash_args(input) {
                        Ok(discard_queued) => {
                            match self
                                .restore_primary_endpoint_with_options(discard_queued)
                                .await
                            {
                                Ok(msg) => println!("{msg}"),
                                Err(err) => {
                                    if let Some(outbox_err) =
                                        err.downcast_ref::<crate::agent::OutboxExecutionError>()
                                    {
                                        println!("⚠️ {outbox_err}");
                                    } else {
                                        println!("⚠️ Restore primary failed: {err:#}");
                                    }
                                }
                            }
                        }
                        Err(usage_err) => println!("⚠️ {usage_err}"),
                    }
                    continue;
                }

                if Self::is_repl_survey_slash_input(input) {
                    self.handle_survey_slash_command(input, true).await;
                    continue;
                }

                if input == "/upgrade" || input.starts_with("/upgrade ") {
                    let arg = input.strip_prefix("/upgrade").map(str::trim).unwrap_or("");
                    let sub = if arg.is_empty() {
                        "upgrade".to_string()
                    } else {
                        format!("upgrade {arg}")
                    };
                    self.handle_endpoint_command(&sub).await;
                    continue;
                }

                if input == "/endpoint" || input.starts_with("/endpoint ") {
                    let sub = input.strip_prefix("/endpoint").map(str::trim).unwrap_or("");
                    self.handle_endpoint_command(sub).await;
                    continue;
                }

                if input == "/mobile" || input.starts_with("/mobile ") {
                    let sub = input.strip_prefix("/mobile").map(str::trim).unwrap_or("");
                    println!("{}", crate::cli::mobile_cmd::mobile_slash_text(sub).await);
                    continue;
                }

                if let Some(rendered) = self.dispatch_ops_or_security_slash(input, true).await {
                    println!("{rendered}");
                    continue;
                }

                if input == "/subagent" || input.starts_with("/subagent ") {
                    match crate::cli::subagent_cmd::parse_subagent_slash(input) {
                        Ok(action) => {
                            let rendered =
                                crate::cli::subagent_cmd::execute_subagent_slash_command(
                                    action,
                                    &self.run_supervisor(),
                                    self.config(),
                                )
                                .await;
                            println!("{rendered}");
                        }
                        Err(e) => println!("{} {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/orchestrate" {
                    println!(
                        "{} Usage: /orchestrate <task> (spawns supervised tool-bearing subagents)",
                        "ℹ".bright_yellow()
                    );
                    continue;
                }

                if let Some(task) = input.strip_prefix("/orchestrate ").map(str::trim) {
                    if task.is_empty() {
                        println!("{} Usage: /orchestrate <task>", "ℹ".bright_yellow());
                        continue;
                    }
                    self.activate_tool("subagent");
                    self.authorize_tool_session("subagent");
                    let prompt = crate::cli::orchestrate_cmd::wrap_orchestrator_task_prompt(
                        task,
                        &[],
                        self.max_subagent_depth(),
                    );
                    match self.run_task_with_queue(&prompt).await {
                        Ok(_) => {}
                        Err(e) => println!("{} Orchestration error: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/resume" {
                    println!("{}", crate::cli::journal_entries_text(10));
                    println!("resume one with: /resume <task-id-prefix>");
                    continue;
                }

                if let Some(prefix) = input.strip_prefix("/resume ").map(str::trim) {
                    self.handle_repl_resume_command(prefix).await;
                    continue;
                }

                if input == "/journal" {
                    println!("{}", crate::cli::journal_entries_text(10));
                    continue;
                }

                if input == "/garden" {
                    match crate::ui::garden::build_garden_from_path(".") {
                        Ok(garden) => {
                            let rendered = garden.render();
                            for line in rendered.lines().take(24) {
                                println!("{line}");
                            }
                        }
                        Err(e) => println!("/garden failed: {e}"),
                    }
                    continue;
                }

                // ── /explain command ────────────────────────────────────
                if input == "/explain" {
                    println!("{} Usage:", "ℹ".bright_yellow());
                    println!("  /explain <path>                  Explain code in a file");
                    println!("  /explain --level <level>         Set detail level (beginner|intermediate|advanced|expert)");
                    println!("  /explain --curriculum <dir>      Generate a learning curriculum from a directory");
                    continue;
                }

                if let Some(args) = input.strip_prefix("/explain ") {
                    self.handle_explain_command(args.trim()).await;
                    continue;
                }

                if input.starts_with("/plan ") {
                    let Some(task) = input.strip_prefix("/plan ").map(str::trim) else {
                        println!("{} Usage: /plan <task>", "ℹ".bright_yellow());
                        continue;
                    };
                    if task.is_empty() {
                        println!("{} Usage: /plan <task>", "ℹ".bright_yellow());
                        continue;
                    }
                    let (expanded_task, included_files) = self.expand_file_references(task).await;
                    if !included_files.is_empty() {
                        println!(
                            "{} Included {} file(s): {}",
                            "📎".bright_cyan(),
                            included_files.len(),
                            included_files.join(", ")
                        );
                    }
                    let plan_prompt = crate::cli::build_plan_task_prompt(&expanded_task);
                    match self.run_task_with_queue(&plan_prompt).await {
                        Ok(_) => {}
                        Err(e) => println!("{} Error planning: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/swarm" {
                    println!(
                    "{} Usage: /swarm <task> (uses Architect/Coder/Tester/Reviewer orchestration)",
                    "ℹ".bright_yellow()
                );
                    continue;
                }

                if input.starts_with("/swarm ") {
                    let Some(task) = input.strip_prefix("/swarm ").map(str::trim) else {
                        println!("{} Usage: /swarm <task>", "ℹ".bright_yellow());
                        continue;
                    };
                    if task.is_empty() {
                        println!("{} Usage: /swarm <task>", "ℹ".bright_yellow());
                        continue;
                    }
                    match self.run_swarm_with_queue(task).await {
                        Ok(_) => {}
                        Err(e) => println!("{} Swarm error: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/queue" {
                    println!("{} Usage:", "📨".bright_cyan());
                    println!("  /queue <message>  — Enqueue a message");
                    println!("  /queue list       — Show queued messages");
                    println!("  /queue clear      — Clear all queued messages");
                    println!("  /queue drop <n>   — Remove message by index");
                    println!("  {} pending message(s)", self.pending_messages.len());
                    continue;
                }

                if input == "/queue list" {
                    let msgs = &self.pending_messages;
                    if msgs.is_empty() {
                        println!("{} Queue is empty.", "📋".bright_cyan());
                    } else {
                        println!("{} Queued messages ({}):", "📋".bright_cyan(), msgs.len());
                        for (i, msg) in msgs.iter().enumerate() {
                            let preview =
                                preview_with_ellipsis(&msg.content, QUEUE_LIST_PREVIEW_BYTES);
                            println!("  {}. {}", i + 1, preview,);
                        }
                    }
                    continue;
                }

                if input == "/queue clear" {
                    let count = self.pending_messages.len();
                    self.pending_messages.clear();
                    println!(
                        "{} Cleared {} queued message(s).",
                        "📋".bright_cyan(),
                        count
                    );
                    continue;
                }

                if let Some(idx_str) = input.strip_prefix("/queue drop ") {
                    if let Ok(idx) = idx_str.trim().parse::<usize>() {
                        let idx = idx.saturating_sub(1); // 1-based to 0-based
                        if idx < self.pending_messages.len() {
                            let removed = self
                                .pending_messages
                                .remove(idx)
                                .expect("index checked above");
                            let preview =
                                preview_with_ellipsis(&removed.content, QUEUE_DROP_PREVIEW_BYTES);
                            println!(
                                "{} Removed message {}: {}",
                                "📋".bright_cyan(),
                                idx + 1,
                                preview,
                            );
                        } else {
                            println!(
                                "{} Invalid index. Use '/queue list' to see messages.",
                                "❌".bright_red()
                            );
                        }
                    } else {
                        println!("{} Usage: /queue drop <number>", "ℹ".bright_yellow());
                    }
                    continue;
                }

                if input.starts_with("/queue ") {
                    let Some(msg) = input.strip_prefix("/queue ").map(str::trim) else {
                        println!("{} Usage: /queue <message>", "ℹ".bright_yellow());
                        continue;
                    };
                    if msg.is_empty() {
                        println!("{} Usage: /queue <message>", "ℹ".bright_yellow());
                    } else {
                        self.enqueue_pending_message(msg);
                        println!(
                            "{} Queued ({} pending)",
                            "📨".bright_green(),
                            self.pending_messages.len()
                        );
                    }
                    continue;
                }

                // /vim - Toggle vim/emacs mode
                if input == "/vim" {
                    match editor.toggle_vim_mode() {
                        Ok(mode) => {
                            let label = match mode {
                                crate::input::InputMode::Vi => "Vi".bright_yellow(),
                                crate::input::InputMode::Emacs => "Emacs".bright_green(),
                            };
                            println!("{} Input mode: {}", "⌨".bright_cyan(), label);
                        }
                        Err(e) => println!("{} Failed to toggle mode: {}", "✗".bright_red(), e),
                    }
                    continue;
                }

                // /copy - Copy last response to clipboard
                if input == "/copy" {
                    if self.last_assistant_response.is_empty() {
                        println!("{} No response to copy", "ℹ".bright_yellow());
                    } else {
                        match Self::copy_text_to_clipboard(&self.last_assistant_response).await {
                            Ok(()) => {
                                let len = self.last_assistant_response.len();
                                println!(
                                    "{} Copied {} chars to clipboard",
                                    "📋".bright_green(),
                                    len
                                );
                            }
                            Err(e) => println!("{} Copy failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                // /restore or /timeline - List/restore edit checkpoints
                if input == "/restore" || input == "/timeline" {
                    let timeline = self.edit_history.timeline();
                    if timeline.is_empty() {
                        println!("{} No edit checkpoints available", "ℹ".bright_yellow());
                    } else {
                        println!();
                        println!("  {} Edit History", "⏪".bright_cyan());
                        for (i, entry) in timeline.iter().enumerate() {
                            let icon = if entry.is_current {
                                "●".bright_green()
                            } else {
                                "○".bright_cyan()
                            };
                            println!(
                                "  {} {} {} - {}",
                                icon,
                                format!("[{}]", i).bright_white(),
                                entry
                                    .timestamp
                                    .with_timezone(&chrono::Local)
                                    .format("%H:%M:%S")
                                    .to_string()
                                    .dimmed(),
                                entry.action.description().bright_white()
                            );
                        }
                        println!();
                        println!(
                            "  {} Use {} or {} to restore a checkpoint",
                            "💡".bright_yellow(),
                            "/restore <n>".bright_cyan(),
                            "/timeline <n>".bright_cyan()
                        );
                        println!();
                    }
                    continue;
                }

                if input.starts_with("/restore ") || input.starts_with("/timeline ") {
                    let Some(idx_str) = input
                        .strip_prefix("/restore ")
                        .or_else(|| input.strip_prefix("/timeline "))
                        .map(str::trim)
                    else {
                        println!(
                            "{} Usage: /restore <number> or /timeline <number>",
                            "ℹ".bright_yellow()
                        );
                        continue;
                    };
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        let timeline = self.edit_history.timeline();
                        if idx < timeline.len() {
                            let checkpoint_id = timeline[idx].id;
                            if let Some(checkpoint) = self.edit_history.goto(checkpoint_id) {
                                let outcomes =
                                    crate::session::edit_history::restore_checkpoint_guarded(
                                        &checkpoint.files,
                                    )
                                    .await;
                                self.cache_manager.clear_all().await;
                                let summary = super::render_restore_outcomes(
                                    &format!("Restored checkpoint {}", idx),
                                    &checkpoint.action.description(),
                                    &outcomes,
                                );
                                let any_failed = outcomes.iter().any(|(_, o)| {
                                    matches!(
                                    o,
                                    crate::session::edit_history::RestoreOutcome::SkippedCorrupt
                                        | crate::session::edit_history::RestoreOutcome::WriteFailed
                                )
                                });
                                let badge = if any_failed {
                                    "⚠".bright_yellow()
                                } else {
                                    "⏪".bright_green()
                                };
                                println!("{} {}", badge, summary);
                            } else {
                                println!("{} Failed to navigate to checkpoint", "✗".bright_red());
                            }
                        } else {
                            println!(
                                "{} Invalid checkpoint index (max: {})",
                                "✗".bright_red(),
                                timeline.len().saturating_sub(1)
                            );
                        }
                    } else {
                        println!("{} Usage: /restore <number>", "ℹ".bright_yellow());
                    }
                    continue;
                }

                // /plan - Enter structured plan mode
                if input == "/plan" {
                    self.enter_plan_mode();
                    self.set_plan_mode(true);
                    println!();
                    println!("{}", "🔍 Plan Mode Enabled".bright_cyan().bold());
                    println!("{}", "─".repeat(50).bright_black());
                    println!(
                        "{} In planning mode, only read-only tools are available:",
                        "ℹ".bright_yellow()
                    );
                    println!("   • file_read, grep_search, glob_find");
                    println!("   • directory_tree, symbol_search, tool_search");
                    println!();
                    println!(
                        "{} Type your request to analyze the codebase.",
                        "→".bright_black()
                    );
                    println!(
                        "{} The agent will create a structured plan.",
                        "→".bright_black()
                    );
                    println!(
                        "{} Use /execute to approve, or /modify to cancel.",
                        "→".bright_black()
                    );
                    println!();
                    continue;
                }

                // /execute - Approve plan and execute
                if input == "/execute" {
                    if !self.is_in_plan_mode() {
                        println!("{} Not in plan mode. Use /plan first.", "ℹ".bright_yellow());
                    } else if self.is_plan_approved() {
                        println!("{} Plan is already being executed.", "ℹ".bright_yellow());
                    } else {
                        self.approve_plan();
                        // Mirror the CLI harness (/execute): the tool-execution
                        // gate keys off `self.plan_mode`, so clearing it here is
                        // what actually lets the approved plan's tool calls run —
                        // without it every call was echoed as "proposed but NOT
                        // executed" until max_iterations.
                        self.set_plan_mode(false);
                        println!();
                        println!("{}", "✅ Plan Approved".bright_green().bold());
                        println!("{}", "─".repeat(50).bright_black());
                        if let Some(plan) = self.get_plan() {
                            println!("{}", plan.format().bright_white());
                        }
                        println!(
                            "{} The agent will now execute the plan.",
                            "⚡".bright_yellow()
                        );
                        println!();
                    }
                    continue;
                }

                // /modify - Exit plan mode without executing
                if input == "/modify" {
                    if !self.is_in_plan_mode() {
                        println!("{} Not in plan mode.", "ℹ".bright_yellow());
                    } else {
                        self.clear_plan();
                        // Same dual-flag correction as /execute: clear the
                        // execution-gate bool, not just the plan manager.
                        self.set_plan_mode(false);
                        println!();
                        println!("{}", "📝 Plan Cancelled".bright_yellow().bold());
                        println!("{}", "─".repeat(50).bright_black());
                        println!("{} Exited plan mode.", "ℹ".bright_yellow());
                        println!(
                            "{} You can now make new requests or enter /plan again.",
                            "→".bright_black()
                        );
                        println!();
                    }
                    continue;
                }

                // /hooks - Show registered hooks
                if input == "/hooks" {
                    if self.hook_registry.is_empty() {
                        println!("{} No hooks registered", "ℹ".bright_yellow());
                        println!(
                            "  {} Add hooks in selfware.toml under [[hooks]]",
                            "→".bright_black()
                        );
                    } else {
                        println!(
                            "\n  {} Registered Hooks ({})",
                            "🔗".bright_cyan(),
                            self.hook_registry.len()
                        );
                        // We can't easily iterate hooks without exposing them,
                        // so just show the count
                        println!(
                            "  {} {} hook(s) configured via selfware.toml",
                            "→".bright_black(),
                            self.hook_registry.len()
                        );
                        println!();
                    }
                    continue;
                }

                // /think - Toggle thinking mode
                if input == "/think" || input.starts_with("/think ") {
                    let arg = input
                        .strip_prefix("/think")
                        .expect("checked by starts_with above")
                        .trim();
                    match arg {
                        "" | "toggle" => {
                            // Toggle between Enabled and Disabled
                            let current = self
                                .config
                                .extra_body
                                .as_ref()
                                .and_then(|eb| eb.get("enable_thinking"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(true);
                            let new_state = !current;
                            let eb = self.config.extra_body.get_or_insert_with(Default::default);
                            eb.insert(
                                "enable_thinking".to_string(),
                                serde_json::Value::Bool(new_state),
                            );
                            if new_state {
                                println!("{} Thinking enabled", "🧠".bright_cyan());
                            } else {
                                println!(
                                    "{} Thinking disabled (faster responses)",
                                    "⚡".bright_green()
                                );
                            }
                        }
                        "on" => {
                            let eb = self.config.extra_body.get_or_insert_with(Default::default);
                            eb.insert("enable_thinking".to_string(), serde_json::Value::Bool(true));
                            println!("{} Thinking enabled", "🧠".bright_cyan());
                        }
                        "off" => {
                            let eb = self.config.extra_body.get_or_insert_with(Default::default);
                            eb.insert(
                                "enable_thinking".to_string(),
                                serde_json::Value::Bool(false),
                            );
                            println!(
                                "{} Thinking disabled (faster responses)",
                                "⚡".bright_green()
                            );
                        }
                        _ => {
                            println!("{} Usage: /think [on|off|toggle]", "ℹ".bright_yellow());
                        }
                    }
                    continue;
                }

                // /chat commands
                if input.starts_with("/chat save ") {
                    let Some(name) = input.strip_prefix("/chat save ").map(str::trim) else {
                        println!("{} Usage: /chat save <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat save <name>", "ℹ".bright_yellow());
                    } else {
                        let effective_taint = self.effective_session_taint();
                        match self.chat_store.save_with_taint(
                            name,
                            &self.messages,
                            &self.config.model,
                            &effective_taint,
                        ) {
                            Ok(crate::session::chat_store::ChatSaveStatus::Encrypted) => println!(
                                "{} Chat '{}' saved with encryption",
                                "💾".bright_green(),
                                name
                            ),
                            Ok(crate::session::chat_store::ChatSaveStatus::Plaintext) => println!(
                                "{} Chat '{}' saved in plaintext (encryption unavailable)",
                                "⚠".bright_yellow(),
                                name
                            ),
                            Err(e) => println!("{} Save failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input.starts_with("/chat resume ") {
                    let Some(name) = input.strip_prefix("/chat resume ").map(str::trim) else {
                        println!("{} Usage: /chat resume <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat resume <name>", "ℹ".bright_yellow());
                    } else {
                        match self.resume_named_session_returning_model(name) {
                            Ok(model) => {
                                println!(
                                    "{} Resumed chat '{}' ({} messages, model: {})",
                                    "▶".bright_green(),
                                    name,
                                    self.messages.len(),
                                    model.bright_white()
                                );
                            }
                            Err(e) => println!("{} Resume failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input == "/chat list" {
                    match self.chat_store.list() {
                        Ok(chats) => {
                            if chats.is_empty() {
                                println!("{} No saved chats", "ℹ".bright_yellow());
                            } else {
                                println!();
                                println!("  {} Saved Chats", "💬".bright_cyan());
                                for chat in &chats {
                                    println!(
                                        "  {} {} ({} msgs, {}, {})",
                                        "●".bright_cyan(),
                                        chat.name.bright_white(),
                                        chat.message_count,
                                        chat.model.dimmed(),
                                        chat.saved_at
                                            .with_timezone(&chrono::Local)
                                            .format("%Y-%m-%d %H:%M")
                                            .to_string()
                                            .dimmed()
                                    );
                                }
                                println!();
                            }
                        }
                        Err(e) => println!("{} Error listing chats: {}", "✗".bright_red(), e),
                    }
                    continue;
                }

                if input.starts_with("/chat delete ") {
                    let Some(name) = input.strip_prefix("/chat delete ").map(str::trim) else {
                        println!("{} Usage: /chat delete <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat delete <name>", "ℹ".bright_yellow());
                    } else {
                        match self.chat_store.delete(name) {
                            Ok(()) => println!("{} Chat '{}' deleted", "🗑️".bright_green(), name),
                            Err(e) => println!("{} Delete failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input == "/chat" {
                    println!();
                    println!("  {} Chat Commands", "💬".bright_cyan());
                    println!(
                        "  {} /chat save <name>    Save current session",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat resume <name>  Resume a saved chat",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat list           List all saved chats",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat delete <name>  Delete a saved chat",
                        "→".bright_black()
                    );
                    println!();
                    continue;
                }

                // /dream - Memory consolidation (dream system)
                if input == "/dream" || input == "/dream status" {
                    use crate::cognitive::dream::DreamConfig;
                    use crate::cognitive::dream_subprocess::get_dream_status;

                    let dream_config = DreamConfig::new();
                    let status = get_dream_status(&dream_config).await;

                    println!();
                    println!("  {} Dream System Status", "🌙".bright_cyan());
                    println!("  {}", "─".repeat(40).bright_black());

                    // Last dream info
                    if let Some(ts) = status.last_dream_timestamp {
                        let dt = chrono::DateTime::from_timestamp(ts as i64, 0)
                            .map(|d| {
                                d.with_timezone(&chrono::Local)
                                    .format("%Y-%m-%d %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_else(|| "Unknown".to_string());
                        println!("  Last dream: {}", dt.bright_white());
                    } else {
                        println!("  Last dream: {}", "Never".dimmed());
                    }

                    // Dream count
                    println!(
                        "  Total dreams: {}",
                        status.dream_count.to_string().bright_white()
                    );

                    // Sessions since last dream
                    println!(
                        "  Sessions since last: {}",
                        status.sessions_since_last_dream.to_string().bright_white()
                    );

                    // Until next dream
                    println!();
                    if status.is_running {
                        println!(
                            "  Status: {}",
                            "🔄 Consolidation in progress".bright_yellow()
                        );
                    } else if status.hours_until_next == 0 && status.sessions_until_next == 0 {
                        println!("  Status: {}", "✓ Ready for next dream".bright_green());
                    } else {
                        println!("  Until next dream:",);
                        if status.hours_until_next > 0 {
                            println!(
                                "    {} hours remaining",
                                status.hours_until_next.to_string().bright_yellow()
                            );
                        }
                        if status.sessions_until_next > 0 {
                            println!(
                                "    {} sessions remaining",
                                status.sessions_until_next.to_string().bright_yellow()
                            );
                        }
                    }

                    println!();
                    println!(
                        "  {} Use {} to force consolidation",
                        "💡".bright_yellow(),
                        "/dream force".bright_cyan()
                    );
                    println!();
                    continue;
                }

                if input == "/dream force" {
                    use crate::cognitive::dream::DreamConfig;
                    use crate::cognitive::dream_subprocess::{
                        run_dream_consolidation, AutoDreamConfig,
                    };

                    println!(
                        "  {} Force-triggering dream consolidation...",
                        "🌙".bright_cyan()
                    );

                    let cwd = crate::tools::workspace_root::current_path();
                    let project_key = cwd
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("default");
                    let auto_config = AutoDreamConfig::from_user_config();
                    let dream_config = DreamConfig::new();

                    match run_dream_consolidation(&cwd, project_key, &auto_config, &dream_config)
                        .await
                    {
                        Ok(result) => {
                            if result.success {
                                println!();
                                println!("  {} Dream completed successfully", "✓".bright_green());
                                println!(
                                    "  Phases completed: {}",
                                    result.phases_completed.len().to_string().bright_white()
                                );
                                println!(
                                    "  Memories consolidated: {}",
                                    result.memories_consolidated.to_string().bright_white()
                                );
                                println!(
                                    "  Memories pruned: {}",
                                    result.memories_pruned.to_string().bright_white()
                                );
                                println!(
                                    "  Duration: {}s",
                                    result.duration_secs.to_string().bright_white()
                                );
                                if !result.errors.is_empty() {
                                    println!();
                                    println!("  {} Warnings:", "⚠".bright_yellow());
                                    for error in &result.errors {
                                        println!("    • {}", error.dimmed());
                                    }
                                }
                            } else {
                                println!();
                                println!("  {} Dream failed", "✗".bright_red());
                                for error in &result.errors {
                                    println!("    • {}", error.bright_red());
                                }
                            }
                            println!();
                        }
                        Err(e) => {
                            println!("  {} Dream error: {}", "✗".bright_red(), e);
                        }
                    }
                    continue;
                }

                // /theme - Switch color theme
                if input == "/theme" {
                    let themes = crate::ui::theme::available_themes();
                    let current = crate::ui::theme::current_theme_id();
                    println!();
                    println!("  {} Available Themes", "🎨".bright_cyan());
                    for name in &themes {
                        let id = crate::ui::theme::theme_from_name(name);
                        let marker = if id == Some(current) {
                            "●".bright_green()
                        } else {
                            "○".dimmed()
                        };
                        println!("  {} {}", marker, name.bright_white());
                    }
                    println!();
                    println!(
                        "  {} Use {} to switch",
                        "💡".bright_yellow(),
                        "/theme <name>".bright_cyan()
                    );
                    println!();
                    continue;
                }

                if input.starts_with("/theme ") {
                    let Some(name) = input.strip_prefix("/theme ").map(str::trim) else {
                        println!("{} Usage: /theme <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    match crate::ui::theme::theme_from_name(name) {
                        Some(id) => {
                            crate::ui::theme::set_theme(id);
                            println!(
                                "{} Theme set to: {}",
                                "🎨".bright_green(),
                                name.bright_white()
                            );
                        }
                        None => {
                            println!(
                                "{} Unknown theme '{}'. Use /theme to see available themes.",
                                "✗".bright_red(),
                                name
                            );
                        }
                    }
                    continue;
                }

                // /skills - list discovered user skills
                if input == "/skills" {
                    if skill_registry.is_empty() {
                        println!("No skills found in ~/.selfware/skills or ./.selfware/skills");
                    } else {
                        println!("Skills:");
                        for skill in skill_registry.list() {
                            println!("  /{:<12} - {}", skill.name, skill.description);
                        }
                    }
                    continue;
                }

                // /<skill-name> - inject a discovered user skill as instructions (single-line only)
                if !input.contains(['\n', '\r']) {
                    if let Some(invocation) = input.strip_prefix('/') {
                        let mut parts = invocation.splitn(2, char::is_whitespace);
                        let name = parts.next().unwrap_or("");
                        let arguments = parts.next().unwrap_or("").trim();
                        if let Some(skill) = skill_registry.get(name) {
                            let content = skill.render_with_trust_gate(arguments);
                            self.messages.push(Message::system(format!(
                                "The user invoked the /{} skill. Follow these instructions:\n\n{}",
                                skill.name, content
                            )));
                            let status = if skill.verified {
                                "loaded"
                            } else {
                                "loaded (UNVERIFIED)"
                            };
                            println!(
                                "  Skill '{}' {} — instructions added to context.",
                                skill.name, status
                            );
                            continue;
                        }
                    }
                }

                // Unknown slash command — reject with a pointer to the command
                // list instead of forwarding it to the LLM as a paid chat
                // message. Absolute paths (/tmp/foo.rs) fall through to chat.
                if looks_like_slash_command(input) {
                    reject_unknown_slash_command(input);
                    continue;
                }
            }

            // Expand @file references in input (Qwen Code style)
            let (expanded_input, included_files) = self.expand_file_references(input).await;
            if !included_files.is_empty() {
                println!(
                    "{} Included {} file(s):",
                    "📎".bright_cyan(),
                    included_files.len()
                );
                for file in &included_files {
                    println!("   {} {}", "→".bright_black(), file.bright_white());
                }
                println!();
            }

            // Display truncated preview for large pastes
            const LARGE_PASTE_THRESHOLD: usize = 3000;
            const PREVIEW_CHARS: usize = 200;

            if expanded_input.len() > LARGE_PASTE_THRESHOLD {
                let lines: Vec<&str> = expanded_input.lines().collect();
                let line_count = lines.len();
                let char_count = expanded_input.len();

                // Get first and last few characters for preview
                let start_preview: String = expanded_input.chars().take(PREVIEW_CHARS).collect();
                let end_preview: String = expanded_input
                    .chars()
                    .rev()
                    .take(PREVIEW_CHARS)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();

                println!("{} Large input detected:", "📋".bright_cyan());
                println!(
                    "   {} chars, {} lines",
                    char_count.to_string().bright_yellow(),
                    line_count.to_string().bright_yellow()
                );
                println!();
                println!("{}", "─".repeat(50).bright_black());
                println!("{}", start_preview.bright_white());
                println!("{}", "...".bright_black());
                println!("{}", end_preview.bright_white());
                println!("{}", "─".repeat(50).bright_black());
                println!();

                // Ask for confirmation before submitting large input
                print!("Submit this input? [Y/n] ");
                std::io::Write::flush(&mut std::io::stdout())?;
                let mut confirm = String::new();
                // Use block_in_place to prevent blocking the async runtime
                {
                    let _wait_guard = crate::ReplInputWaitGuard::enter();
                    crate::maybe_block_in_place(|| std::io::stdin().read_line(&mut confirm))?;
                }
                let confirm = confirm.trim().to_lowercase();
                if confirm == "n" || confirm == "no" {
                    println!("Input cancelled.");
                    continue;
                }
            }

            match self.run_task_with_queue(&expanded_input).await {
                Ok(_) => {}
                Err(e) => {
                    println!("{} Error: {}", "❌".bright_red(), e);
                    if let Some(checkpoint) = self.current_checkpoint.as_ref() {
                        let flag = crate::cli::resume_mode_flag(self.config.execution_mode);
                        println!(
                            "Resume later with:\n  selfware resume {}{}\n  selfware --continue{}",
                            checkpoint.task_id, flag, flag
                        );
                    }
                }
            }
        }

        // Auto-save conversation/session on exit only if the session had actual activity.
        // Avoid creating a dummy checkpoint for an empty session that --continue would pick up.
        let exit_task_desc = if self.checkpoint_manager.is_some() {
            self.session_exit_task_description()
        } else {
            None
        };
        if let Some(task_desc) = exit_task_desc {
            if let Err(e) = self.save_checkpoint_forced(&task_desc) {
                warn!("Failed to auto-save session on exit: {}", e);
            } else if let Some(checkpoint) = self.current_checkpoint.as_ref() {
                let flag = crate::cli::resume_mode_flag(self.config.execution_mode);
                println!(
                    "\nSession saved. Resume later with:\n  selfware resume {}{}\n  selfware --continue{}",
                    checkpoint.task_id, flag, flag
                );
            }
        }

        Ok(())
    }

    async fn run_task_with_queue(&mut self, task: &str) -> Result<()> {
        let esc_guard = spawn_esc_listener(
            self.cancel_token(),
            self.esc_pause_token(),
            self.esc_pause_ack_token(),
        );
        let mut result = self.run_task(task).await;
        if let Some(line) = self.resource_teardown.as_ref().map(|o| &o.summary) {
            cli_println!("{}", line);
        }
        let queued = coalesce_pending_messages(esc_guard.stop().await);
        // Add messages typed during generation to the pending queue
        for msg in queued {
            self.enqueue_pending_message_entry(msg);
        }

        if let Err(ref err) = result {
            let err_text = format!("{err:#}");
            if !self.is_cancelled()
                && !self.offline_fallback.is_active()
                && !crate::boot::offline_fallback::is_offline_forced(&self.config)
                && crate::boot::offline_fallback::is_offline_connectivity_error(&err_text)
            {
                if let Ok(report) = self.scout_recovery_candidates(true).await {
                    let can_prompt = std::io::IsTerminal::is_terminal(&std::io::stdin())
                        && !self.config.yolo.unattended;
                    if can_prompt {
                        let choice_res = {
                            let mut io = crate::boot::wizard::StdinIo;
                            self.prompt_recovery_choice_sync_io(
                                &mut io,
                                report,
                                Some(task.to_string()),
                            )
                        };
                        match choice_res {
                            Ok(Some(answer)) => {
                                match self
                                    .apply_staged_recovery_choice(&answer, "repl_mid_run_recovery")
                                    .await
                                {
                                    Ok((decision, _)) => {
                                        for line in
                                            Self::format_approved_recovery_decision_lines(&decision)
                                        {
                                            println!("{line}");
                                        }
                                        if matches!(
                                            decision,
                                            crate::agent::ApprovedRecoveryDecision::SwitchedToCandidate { .. }
                                                | crate::agent::ApprovedRecoveryDecision::ActivatedOfflineFallback { .. }
                                        ) {
                                            result = self
                                                .resume_or_continue_interrupted_task_after_provider_switch(task)
                                                .await
                                                .map(|_| ());
                                        }
                                    }
                                    Err(rec_err) => {
                                        warn!(
                                            "Interactive provider recovery selection failed: {rec_err:#}"
                                        );
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(rec_err) => {
                                warn!("Interactive provider recovery prompt failed: {rec_err:#}");
                            }
                        }
                    } else {
                        let offer = self.stage_recovery_offer(report, Some(task.to_string()));
                        if !offer.ordered_candidates.is_empty() || offer.offline_available {
                            println!("{}", self.format_recovery_candidates_table(&offer));
                            println!(
                                "Approve a recovery backend with `/endpoint use <1..={}>`, `/endpoint offline`, or `/endpoint cancel`.",
                                offer.ordered_candidates.len()
                            );
                        }
                    }
                }
            }
        }

        self.after_task_run().await;
        result
    }

    async fn run_swarm_with_queue(&mut self, task: &str) -> Result<()> {
        let esc_guard = spawn_esc_listener(
            self.cancel_token(),
            self.esc_pause_token(),
            self.esc_pause_ack_token(),
        );
        let result = self.run_swarm_task(task).await;
        let queued = coalesce_pending_messages(esc_guard.stop().await);
        for msg in queued {
            self.enqueue_pending_message_entry(msg);
        }
        self.after_task_run().await;
        result
    }

    async fn after_task_run(&mut self) {
        let interrupted = self.is_cancelled();
        if interrupted {
            // Hard cancellation (`P1.7`): terminate and reap all active PTY session
            // process trees immediately (`<= 5s`) rather than merely hiding output,
            // and surface selectable faster `/model` alternatives if cancelled mid-prefill.
            let terminated_ptys = crate::tools::pty_shell::cancel_all_active_sessions().await;
            if let Some(snap) = self.latest_prefill_progress_snapshot() {
                if snap.first_token_latency_ms.is_none() && !snap.selectable_alternatives.is_empty()
                {
                    cli_println!(
                        "   Prefill cancelled after {:.1}s (~{} prompt tokens, {} prefix-cached). Faster alternatives: {}",
                        snap.elapsed_ms as f64 / 1000.0,
                        snap.estimated_prompt_tokens,
                        snap.prefix_cache_reused_tokens,
                        snap.selectable_alternatives.join(" | ")
                    );
                }
            }
            if terminated_ptys > 0 {
                cli_println!("   Terminated {terminated_ptys} active PTY session tree(s).");
            }
        }
        self.reset_cancellation();
        if !interrupted {
            self.drain_pending_messages().await;
        }
    }

    async fn drain_pending_messages(&mut self) {
        while let Some(mut queued) = self.pending_messages.pop_front() {
            while let Some(next) = self.pending_messages.front() {
                let within_window = next.queued_at.saturating_duration_since(queued.queued_at)
                    <= INTERACTIVE_QUEUE_COALESCE_WINDOW;
                if queued.origin == PendingMessageOrigin::InteractiveQueue
                    && next.origin == PendingMessageOrigin::InteractiveQueue
                    && within_window
                {
                    let next = self
                        .pending_messages
                        .pop_front()
                        .expect("just verified with pending_messages.front()");
                    if !queued.content.is_empty() {
                        queued.content.push('\n');
                    }
                    queued.content.push_str(&next.content);
                    queued.queued_at = next.queued_at;
                    continue;
                }
                break;
            }

            if is_effectively_empty_message(&queued.content) {
                continue;
            }

            let preview = preview_with_ellipsis(&queued.content, QUEUE_DRAIN_PREVIEW_BYTES);
            println!("{} Queued: {}", "📨".bright_cyan(), preview);

            if should_skip_queued_slash_command(&queued.content) {
                // Slash commands typed mid-generation must NOT be sent raw
                // to the LLM.  Skip them here; the user can re-enter them
                // at the next prompt where the interactive command
                // dispatcher will handle them properly.
                println!(
                    "{} Skipped queued slash command (re-enter at prompt): {}",
                    "ℹ".bright_yellow(),
                    preview
                );
            } else if let Err(e) = self.run_task(&queued.content).await {
                println!("{} Error: {}", "❌".bright_red(), e);
            }

            let interrupted = self.is_cancelled();
            if interrupted {
                let _ = crate::tools::pty_shell::cancel_all_active_sessions().await;
            }
            self.reset_cancellation();
            if interrupted {
                break;
            }
        }
    }

    fn enqueue_pending_message_entry(&mut self, msg: PendingMessage) {
        if self.pending_messages.len() >= MAX_PENDING_MESSAGES {
            let _ = self.pending_messages.pop_front();
            println!(
                "{} Queue full ({}). Dropped oldest queued message.",
                "⚠".bright_yellow(),
                MAX_PENDING_MESSAGES
            );
        }
        self.pending_messages.push_back(msg);
    }

    fn enqueue_pending_message(&mut self, msg: &str) {
        self.enqueue_pending_message_entry(PendingMessage::new(
            msg.to_string(),
            PendingMessageOrigin::ManualQueue,
            Instant::now(),
        ));
    }

    // ── /explain implementation ──────────────────────────────────────
    pub(crate) async fn handle_explain_command(&mut self, args: &str) -> Vec<String> {
        use crate::cognitive::learning::{CodeExplainer, ConceptExtractor, ExplainModeConfig};

        let tui_active = crate::output::is_tui_active();
        let ascii_chrome = crate::ui::style::is_ascii_mode();
        let mut lines: Vec<String> = Vec::new();
        let mut emit = |styled: String| {
            let styled = if ascii_chrome {
                crate::ui::style::ascii_sanitize_ui_chrome(&styled)
            } else {
                styled
            };
            let plain = crate::ui::components::tui_safe_text(&styled);
            if !tui_active {
                println!("{styled}");
            }
            lines.push(plain);
        };

        // /explain --level <level>
        if let Some(level_str) = args
            .strip_prefix("--level ")
            .or_else(|| args.strip_prefix("--level="))
        {
            let level_str = level_str.trim();
            match level_str.to_lowercase().as_str() {
                "beginner" => {
                    self.explanation_level = ExplanationLevel::Beginner;
                    emit(format!(
                        "{} Explanation level set to {} ({})",
                        ">>".bright_cyan(),
                        "Beginner".bright_green(),
                        ExplanationLevel::Beginner.description()
                    ));
                }
                "intermediate" => {
                    self.explanation_level = ExplanationLevel::Intermediate;
                    emit(format!(
                        "{} Explanation level set to {} ({})",
                        ">>".bright_cyan(),
                        "Intermediate".bright_green(),
                        ExplanationLevel::Intermediate.description()
                    ));
                }
                "advanced" => {
                    self.explanation_level = ExplanationLevel::Advanced;
                    emit(format!(
                        "{} Explanation level set to {} ({})",
                        ">>".bright_cyan(),
                        "Advanced".bright_green(),
                        ExplanationLevel::Advanced.description()
                    ));
                }
                "expert" => {
                    self.explanation_level = ExplanationLevel::Expert;
                    emit(format!(
                        "{} Explanation level set to {} ({})",
                        ">>".bright_cyan(),
                        "Expert".bright_green(),
                        ExplanationLevel::Expert.description()
                    ));
                }
                _ => {
                    emit(format!(
                        "{} Unknown level '{}'. Use: beginner, intermediate, advanced, expert",
                        "!!".bright_red(),
                        level_str
                    ));
                }
            }
            return lines;
        }

        // /explain --curriculum <dir>
        if let Some(dir_str) = args
            .strip_prefix("--curriculum ")
            .or_else(|| args.strip_prefix("--curriculum="))
        {
            let dir_path = self
                .tools
                .workspace_root()
                .anchor_path(std::path::Path::new(dir_str.trim()));
            if !tokio::fs::try_exists(&dir_path).await.unwrap_or(false) {
                emit(format!(
                    "{} Directory not found: {}",
                    "!!".bright_red(),
                    dir_str.trim()
                ));
                return lines;
            }
            if !tokio::fs::metadata(&dir_path)
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                emit(format!(
                    "{} Not a directory: {}",
                    "!!".bright_red(),
                    dir_str.trim()
                ));
                return lines;
            }
            if crate::safety::source_context::discovery_root_is_private(&dir_path) {
                emit(format!(
                    "{} Refusing private discovery state: {}",
                    "!!".bright_red(),
                    dir_str.trim()
                ));
                return lines;
            }

            let extractor = ConceptExtractor::new();
            let mut all_concepts = Vec::new();

            if let Ok(mut entries) = tokio::fs::read_dir(&dir_path).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                        if self.validate_context_path(&path).is_err() {
                            continue;
                        }
                        let read_path = path.clone();
                        let content = tokio::task::spawn_blocking(move || {
                            if crate::safety::source_context::path_contains_private_discovery_state(
                                &read_path,
                            ) {
                                return None;
                            }
                            crate::evolve::graph::read_broad_discovery_utf8(&read_path).ok()
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some(content) = content {
                            let content = self.sanitize_context_data(&path, &content);
                            let concepts = extractor.extract_from_code(&content, &path);
                            all_concepts.extend(concepts);
                        }
                    }
                }
            }

            if all_concepts.is_empty() {
                emit(format!(
                    "{} No concepts found in {}",
                    "ℹ".bright_yellow(),
                    dir_str.trim()
                ));
                return lines;
            }

            let curriculum = extractor
                .generate_curriculum(&all_concepts, &format!("Curriculum: {}", dir_str.trim()));

            if !tui_active {
                println!();
            }
            emit(format!(
                "  {} {}",
                ">>".bright_cyan(),
                curriculum.title.bright_white().bold()
            ));
            emit(format!(
                "  {} Total estimated time: {} minutes",
                ">>".bright_cyan(),
                curriculum.total_minutes
            ));
            emit(format!(
                "  {} Concepts found: {}",
                ">>".bright_cyan(),
                curriculum.concepts.len()
            ));
            if !tui_active {
                println!();
            }

            for lesson in curriculum.suggested_order() {
                emit(format!(
                    "  {} Lesson {}: {}",
                    ">>".bright_cyan(),
                    lesson.order,
                    lesson.title.bright_green()
                ));
                emit(format!(
                    "     {} (~{} min)",
                    lesson.description.dimmed(),
                    lesson.estimated_minutes
                ));
                for cid in &lesson.concepts {
                    if let Some(concept) = curriculum.get_concept(cid) {
                        emit(format!(
                            "     - {} [{}]",
                            concept.name.bright_yellow(),
                            format!("{:?}", concept.difficulty).dimmed()
                        ));
                    }
                }
                if !tui_active {
                    println!();
                }
            }
            return lines;
        }

        // /explain <path> — explain a file
        let file_path = self
            .tools
            .workspace_root()
            .anchor_path(std::path::Path::new(args));
        if let Err(error) = self.validate_context_path(&file_path) {
            emit(format!("{} Cannot load file: {}", "!!".bright_red(), error));
            return lines;
        }
        if !tokio::fs::try_exists(&file_path).await.unwrap_or(false) {
            emit(format!("{} File not found: {}", "!!".bright_red(), args));
            return lines;
        }

        let content = match crate::tools::file::read_to_string_capped_async(
            &file_path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )
        .await
        {
            Ok(c) => self.sanitize_context_data(&file_path, &c),
            Err(e) => {
                emit(format!("{} Cannot read file: {}", "!!".bright_red(), e));
                return lines;
            }
        };

        let config = ExplainModeConfig {
            level: self.explanation_level,
            ..ExplainModeConfig::default()
        };
        let mut explainer = CodeExplainer::new().with_config(config);
        let explanation = explainer.explain(&content);

        if !tui_active {
            println!();
        }
        emit(format!(
            "  {} Explaining: {}",
            ">>".bright_cyan(),
            args.bright_white().bold()
        ));
        emit(format!(
            "  {} Level: {:?}",
            ">>".bright_cyan(),
            explanation.level
        ));
        if !tui_active {
            println!();
        }

        if !explanation.concepts.is_empty() {
            emit(format!("  {} Concepts:", ">>".bright_cyan()));
            for concept in &explanation.concepts {
                emit(format!("     - {}", concept.bright_yellow()));
            }
            if !tui_active {
                println!();
            }
        }

        if !explanation.explanation.is_empty() {
            emit(format!("  {} Overview:", ">>".bright_cyan()));
            for line in explanation.explanation.lines() {
                emit(format!("     {}", line));
            }
            if !tui_active {
                println!();
            }
        }

        if !explanation.line_explanations.is_empty() {
            emit(format!("  {} Line-by-line:", ">>".bright_cyan()));
            for le in &explanation.line_explanations {
                emit(format!(
                    "     {:>4} | {}",
                    le.line_number.to_string().dimmed(),
                    le.code.trim()
                ));
                emit(format!("          {}", le.explanation.bright_green()));
                if !le.concepts.is_empty() {
                    emit(format!(
                        "          concepts: {}",
                        le.concepts.join(", ").dimmed()
                    ));
                }
            }
            if !tui_active {
                println!();
            }
        }

        if !explanation.related_topics.is_empty() {
            emit(format!("  {} Related topics:", ">>".bright_cyan()));
            for topic in &explanation.related_topics {
                emit(format!("     - {}", topic.bright_blue()));
            }
            if !tui_active {
                println!();
            }
        }

        lines
    }

    // ── /worktree implementation ─────────────────────────────────────
    async fn handle_worktree_command(&mut self, input: &str) {
        use colored::Colorize;

        let args = input.strip_prefix("/worktree").map(str::trim).unwrap_or("");

        if args.is_empty() || args == "list" {
            // List worktrees
            match tokio::process::Command::new("git")
                .sanitized_git(self.tools.workspace_root().path(), GitScope::Internal)
                .in_root(self.tools.workspace_root())
                .args(["worktree", "list", "--porcelain"])
                .output()
                .await
            {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    if stdout.trim().is_empty() {
                        println!("{} No worktrees found", "ℹ".bright_yellow());
                    } else {
                        println!("{} Git Worktrees:", "🌳".bright_cyan());
                        println!();

                        // Parse and display worktrees
                        let mut current_path: Option<String> = None;
                        let mut current_branch: Option<String> = None;
                        let mut is_detached = false;

                        for line in stdout.lines() {
                            if line.is_empty() {
                                // End of worktree entry, print it
                                if let Some(path) = current_path.take() {
                                    let branch_str = if is_detached {
                                        "(detached)".dimmed()
                                    } else {
                                        current_branch
                                            .as_deref()
                                            .unwrap_or("unknown")
                                            .bright_green()
                                    };
                                    println!(
                                        "  {} {} ({})",
                                        "📁".bright_white(),
                                        path.bright_white(),
                                        branch_str
                                    );
                                }
                                current_branch = None;
                                is_detached = false;
                            } else if let Some(path) = line.strip_prefix("worktree ") {
                                current_path = Some(path.to_string());
                            } else if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                                current_branch = Some(branch.to_string());
                            } else if line == "detached" {
                                is_detached = true;
                            }
                        }

                        // Print last entry if exists
                        if let Some(path) = current_path {
                            let branch_str = if is_detached {
                                "(detached)".dimmed()
                            } else {
                                current_branch
                                    .as_deref()
                                    .unwrap_or("unknown")
                                    .bright_green()
                            };
                            println!(
                                "  {} {} ({})",
                                "📁".bright_white(),
                                path.bright_white(),
                                branch_str
                            );
                        }

                        println!();
                        println!("{} Usage:", "💡".bright_yellow());
                        println!("  /worktree enter [branch]  - Create and enter worktree");
                        println!("  /worktree exit            - Exit and return to main repo");
                    }
                }
                Err(e) => println!("{} Failed to list worktrees: {}", "✗".bright_red(), e),
            }
            return;
        }

        if args.starts_with("enter") {
            let branch_arg = args.strip_prefix("enter").map(str::trim).unwrap_or("");
            if !branch_arg.is_empty() {
                if let Err(e) = crate::tools::git_worktree::validate_branch_name(branch_arg) {
                    println!("{} Invalid branch name: {}", "✗".bright_red(), e);
                    return;
                }
            }

            // Generate a unique worktree name
            let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            let worktree_name = format!("worktree_{}", timestamp);

            // Get git root
            let git_root = match tokio::process::Command::new("git")
                .sanitized_git(self.tools.workspace_root().path(), GitScope::Internal)
                .in_root(self.tools.workspace_root())
                .args(["rev-parse", "--show-toplevel"])
                .output()
                .await
            {
                Ok(out) if out.status.success() => {
                    String::from_utf8_lossy(&out.stdout).trim().to_string()
                }
                _ => {
                    println!("{} Not in a git repository", "✗".bright_red());
                    return;
                }
            };

            let worktree_base = format!(
                "{}/{}",
                git_root,
                crate::tools::git_worktree::DEFAULT_WORKTREE_BASE
            );
            let worktree_path = format!("{}/{}", worktree_base, worktree_name);

            // Create parent directory
            if let Err(e) = tokio::fs::create_dir_all(&worktree_base).await {
                println!(
                    "{} Failed to create worktree directory: {}",
                    "✗".bright_red(),
                    e
                );
                return;
            }

            // Build git worktree add command
            let mut cmd_args = vec!["worktree", "add"];
            if branch_arg.is_empty() {
                cmd_args.push("--detach");
            }
            cmd_args.push(&worktree_path);
            if !branch_arg.is_empty() {
                cmd_args.push(branch_arg);
            }

            println!(
                "{} Creating worktree at {}...",
                "🌳".bright_cyan(),
                worktree_path.dimmed()
            );

            match tokio::process::Command::new("git")
                .sanitized_git(self.tools.workspace_root().path(), GitScope::UserOperation)
                .in_root(self.tools.workspace_root())
                .args(&cmd_args)
                .output()
                .await
            {
                Ok(out) if out.status.success() => {
                    crate::resources::record_worktree(
                        std::path::Path::new(&worktree_path),
                        "/worktree",
                    );
                    // Move this agent's workspace root into the worktree —
                    // the same root the enter_worktree/exit_worktree tools
                    // move. The process cwd is never changed, so no other
                    // agent, background job or subprocess is retargeted.
                    match crate::tools::git_worktree::enter_worktree_dir(
                        self.tools.workspace_root(),
                        std::path::PathBuf::from(&worktree_path),
                    ) {
                        Ok(_) => {
                            // Path keys follow the root (other checkout's
                            // files keep their own identity).
                            self.sync_path_key_root();
                            let branch_display = if branch_arg.is_empty() {
                                "(detached)".dimmed()
                            } else {
                                branch_arg.bright_green()
                            };
                            println!(
                                "{} Entered worktree: {}",
                                "✓".bright_green(),
                                worktree_path.bright_white()
                            );
                            println!("  Branch: {}", branch_display);
                            println!();
                            println!(
                                "{} Workspace root moved to the worktree. Use '/worktree exit' to return.",
                                "💡".bright_yellow()
                            );
                        }
                        Err(e) => {
                            println!(
                                "{} Worktree created but failed to change directory: {}",
                                "⚠".bright_yellow(),
                                e
                            );
                            println!("  You can manually cd to: {}", worktree_path);
                            println!(
                                "  (the workspace root was not changed — the previous directory was kept: {})",
                                e
                            );
                        }
                    }
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    println!(
                        "{} Failed to create worktree: {}",
                        "✗".bright_red(),
                        stderr.trim()
                    );
                }
                Err(e) => println!("{} Failed to execute git worktree: {}", "✗".bright_red(), e),
            }
            return;
        }

        if args == "exit" {
            // Leave the worktree on this agent's workspace root — the same
            // root the exit_worktree tool pops (a directory-comparison check
            // cannot detect the TUI's own worktree, because a linked worktree
            // is itself a git top-level). The process cwd is never touched.
            match crate::tools::git_worktree::exit_worktree_dir(self.tools.workspace_root()) {
                Ok((restored_dir, previous_worktree)) => {
                    self.sync_path_key_root();
                    println!("{} Exited worktree", "✓".bright_green());
                    if let Some(prev) = &previous_worktree {
                        println!("  Previous: {}", prev.to_string_lossy().dimmed());
                    }
                    println!(
                        "  Current: {}",
                        restored_dir.to_string_lossy().bright_white()
                    );

                    // Ask if user wants to remove the worktree
                    println!();
                    println!("{} Remove the worktree? (y/N)", "?".bright_cyan());

                    // We can't easily do interactive input here, so just suggest the tool
                    println!("  Use the tool to remove: exit_worktree with remove=true");
                    if let Some(prev) = &previous_worktree {
                        println!(
                            "  Or run: git worktree remove {}",
                            prev.to_string_lossy().dimmed()
                        );
                    }
                }
                Err(e) => {
                    println!("{} Not currently in a worktree", "ℹ".bright_yellow());
                    {
                        let current_dir = self.tools.workspace_root().path();
                        println!(
                            "  Current: {}",
                            current_dir.to_string_lossy().bright_white()
                        );
                    }
                    // Nothing was changed.
                    println!("  (workspace root unchanged: {})", e);
                }
            }
            return;
        }

        println!("{} Unknown worktree command: {}", "✗".bright_red(), args);
        println!("  Available commands:");
        println!("    /worktree list   - List all worktrees");
        println!("    /worktree enter [branch] - Create and enter worktree");
        println!("    /worktree exit   - Exit current worktree");
    }

    fn print_execution_debug(&self) {
        self.print_execution_debug_with_options(false);
    }

    fn print_execution_debug_with_options(&self, full: bool) {
        println!();
        println!("  {} Execution Debug", ">>".bright_cyan());

        if let Some(checkpoint) = &self.current_checkpoint {
            println!(
                "  Task:   {}{}",
                checkpoint.task_description.bright_white(),
                checkpoint
                    .edited_description()
                    .map(|e| format!(" (edited mid-run; started as: {})", e.original))
                    .unwrap_or_default()
            );
            println!("  Task ID: {}", checkpoint.task_id.dimmed());
            println!(
                "  Status: {:?} | step {} | {} tool call(s) | {} error(s)",
                checkpoint.status,
                checkpoint.current_step,
                checkpoint.tool_calls.len(),
                checkpoint.errors.len()
            );

            if checkpoint.tool_calls.is_empty() {
                println!("  No tool calls captured for this task yet.");
            } else {
                let total = checkpoint.tool_calls.len();
                let start = if full { 0 } else { total.saturating_sub(10) };
                if full {
                    println!("  Showing all {} tool call(s) with full details", total);
                } else {
                    println!("  Showing tool calls {}-{} of {}", start + 1, total, total);
                }

                for (index, call) in checkpoint.tool_calls.iter().enumerate().skip(start) {
                    self.print_execution_debug_tool_call(index, call, full);
                }
            }

            if !checkpoint.errors.is_empty() {
                println!("  Recent errors:");
                for error in checkpoint.errors.iter().rev().take(5).rev() {
                    let recovered = if error.recovered {
                        "recovered".bright_green()
                    } else {
                        "unrecovered".bright_red()
                    };
                    println!(
                        "    step {} | {} | {}",
                        error.step,
                        recovered,
                        error
                            .timestamp
                            .with_timezone(&chrono::Local)
                            .format("%H:%M:%S")
                            .to_string()
                            .dimmed()
                    );
                    println!("      {}", error.error);
                }
            }
        } else {
            println!("  No active checkpoint/tool history for this session.");
        }

        if let Some(last) = self.retrieve_last_tool_output() {
            println!("  Last tool summary: {}", last.summary);
        }

        self.print_task_state_summary();

        println!();
    }

    fn print_execution_debug_tool_detail(&self, one_based_index: usize) {
        println!();
        println!("  {} Execution Debug Detail", ">>".bright_cyan());

        let Some(checkpoint) = &self.current_checkpoint else {
            println!("  No active checkpoint/tool history for this session.");
            println!();
            return;
        };

        if checkpoint.tool_calls.is_empty() {
            println!("  No tool calls captured for this task yet.");
            println!();
            return;
        }

        let Some((index, call)) = one_based_index
            .checked_sub(1)
            .and_then(|idx| checkpoint.tool_calls.get(idx).map(|call| (idx, call)))
        else {
            println!(
                "  {} Invalid tool call number. Use /debug to list available entries.",
                "ℹ".bright_yellow()
            );
            println!();
            return;
        };

        self.print_execution_debug_tool_call(index, call, true);
        println!();
    }

    fn print_execution_debug_tool_call(
        &self,
        index: usize,
        call: &crate::checkpoint::ToolCallLog,
        full: bool,
    ) {
        let _lock = crate::output::OUTPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let status = if call.success {
            "success".bright_green()
        } else {
            "failed".bright_red()
        };
        let duration = call
            .duration_ms
            .map(|ms| format!("{}ms", ms))
            .unwrap_or_else(|| "n/a".to_string());

        println!(
            "  {}. {} {} ({}) at {}",
            index + 1,
            call.tool_name.bright_white(),
            status,
            duration.dimmed(),
            call.timestamp
                .with_timezone(&chrono::Local)
                .format("%H:%M:%S")
                .to_string()
                .dimmed()
        );
        print_debug_args_block(&call.arguments);
        print_debug_result_block(call.result.as_deref(), full);
    }

    fn print_task_state_summary(&self) {
        let _lock = crate::output::OUTPUT_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        println!("  Task State");
        println!(
            "    tracked_files={} stale_files={} task_notes={}",
            self.file_tracker.read_state.len(),
            self.file_tracker.stale_files.len(),
            self.task_state_notes.len()
        );

        if !self.file_tracker.read_state.is_empty() {
            for (path, state) in self.file_tracker.read_state.iter().take(10) {
                println!(
                    "    - {} ({} lines, unchanged_reads={})",
                    path, state.total_lines, state.unchanged_read_count
                );
            }
        }

        if !self.file_tracker.stale_files.is_empty() {
            for path in self.file_tracker.stale_files.iter().take(10) {
                println!("    * stale: {}", path);
            }
        }

        if !self.task_state_notes.is_empty() {
            println!("    Recent notes:");
            for note in self.task_state_notes.iter().rev().take(5).rev() {
                println!("      {}", note);
            }
        }
    }

    fn print_task_state_debug(&self) {
        // NOTE: print_task_state_summary acquires OUTPUT_LOCK internally,
        // so we only lock the surrounding println! calls here.
        {
            let _lock = crate::output::OUTPUT_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            println!();
            println!("  {} Task State", ">>".bright_cyan());
        }
        self.print_task_state_summary();
        {
            let _lock = crate::output::OUTPUT_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            println!();
        }
    }

    /// Copy text to the system clipboard (shared helper in util.rs).
    async fn copy_text_to_clipboard(text: &str) -> Result<()> {
        crate::util::copy_to_clipboard(text).await
    }

    /// Reset per-task state when the user runs /clear while preserving the
    /// session context /clear documents keeping (the base system prompt and
    /// any other system messages). `retain` by role keeps the system
    /// messages but leaves the previous task's focus overlay on messages[0]
    /// plus `current_task_context` / `last_assistant_response` in place — a
    /// "cleared" chat still carried the old task into the next answer. Strip
    /// the overlay (see `task_runner::strip_focus_overlay`), clear the two
    /// per-task fields, and reset the per-task failure-mode counters exactly
    /// as a fresh task would.
    fn reset_session_for_clear(&mut self) {
        if let Some(first) = self.messages.iter_mut().find(|m| m.role == "system") {
            let clean = super::task_runner::strip_focus_overlay(first.content.text());
            first.content = crate::api::types::MessageContent::from_text(clean);
        }
        self.current_task_context.clear();
        self.last_assistant_response.clear();
        self.reset_failure_mode_counters();
    }

    /// Basic interactive mode (fallback when reedline unavailable)
    async fn interactive_basic(&mut self) -> Result<()> {
        use std::io::{self, Write};

        let ascii_basic = crate::ui::style::is_ascii_mode();
        let basic_title = if ascii_basic {
            "[SW] Selfware Workshop (Basic Mode)"
        } else {
            "🦊 Selfware Workshop (Basic Mode)"
        };
        println!("{}", basic_title.bright_cyan());
        println!("Type /help for commands, /quit to exit");

        // Detect if stdin is a TTY or piped
        use std::io::IsTerminal;
        let is_tty = std::io::stdin().is_terminal();

        // Discover user skills so /skills can list them and /<name> injects them.
        let skill_registry = crate::skills::SkillRegistry::discover();

        loop {
            if is_tty {
                print!("{}", if ascii_basic { "[SW] > " } else { "🦊 ❯ " });
                io::stdout().flush()?;
            }

            let mut input = String::new();
            // Use block_in_place to prevent blocking the async runtime
            let bytes_read = {
                let _wait_guard = crate::ReplInputWaitGuard::enter();
                crate::maybe_block_in_place(|| io::stdin().read_line(&mut input))?
            };

            // EOF detection: read_line returns Ok(0) on EOF
            if bytes_read == 0 {
                break;
            }

            let normalized = crate::input::paste::normalize_paste_payload(&input);
            let input = normalized.trim();
            let is_single_line = !input.contains(['\n', '\r']);

            // Skip empty lines in non-interactive mode to avoid spurious tasks
            if input.is_empty() {
                if is_tty {
                    continue; // In TTY mode, just prompt again
                } else {
                    break; // In piped mode, empty line = done
                }
            }

            if is_single_line {
                if is_exit_command(input) {
                    if let Some(mut line) = self
                        .session_usage()
                        .render_quit_line(self.session_main_loop_tokens())
                    {
                        if let Some(savings) = self.session_openrouter_savings() {
                            line.push_str(&format!(" · {}", savings.summary_line()));
                        }
                        println!("{line}");
                    }
                    break;
                }

                if input == "/help" {
                    println!("Commands:");
                    println!("  /help           - Show this help");
                    println!("  /status         - Show agent status");
                    println!("  /ctx            - Context window details (also /ctx clear|load|reload|copy)");
                    println!("  /endpoint [cmd] - Endpoint status, recover, scout, or guide");
                    println!("  /survey [1..6]  - Model fit survey & tier switch (1=gemma .. 5=inkling, 6=scout)");
                    println!("  /upgrade <m>    - Atomic local GGUF upgrade (gemma|lfm3|lfm3-256k|bonsai|inkling)");
                    println!("  /guide [cmd]    - Quality small-model picker, disk guard & interactive tour");
                    println!("  /models         - List verified local boot models & active engine status");
                    println!(
                        "  /taint [cmd]    - Inspect or clear session capability taint airlock"
                    );
                    println!("  /memory         - Show memory statistics");
                    println!("  /clear          - Clear conversation history");
                    println!("  /tools          - List available tools");
                    println!("  /last           - Show the last tool output");
                    println!("  /debug          - Show current task debug state");
                    println!("  /debug full     - Show full args/results for the current task");
                    println!("  /debug tool <n> - Show one tool call with full details");
                    println!("  /debug state    - Show task-state memory");
                    println!("  /debug-log      - Show the persistent session log");
                    println!("  /debug-log full - Show full recent session log entries");
                    println!("  /scan <path>    - Index folder for RAG search");
                    println!("  /analyze <path> - Analyze codebase at path");
                    println!("  /review <file>  - Review code in file");
                    println!("  /explain <path> - Explain code in a file");
                    println!("  /plan <task>    - Create a plan for a task");
                    println!("  /orchestrate <t>- Orchestrate a task with supervised subagents");
                    println!("  /subagent <cmd> - Manage subagents (spawn|list|status|logs|pause|resume|steer|wait|abort|reap)");
                    println!("  /swarm <task>   - Run task with dev swarm");
                    println!("  /queue <msg>    - Queue a message");
                    println!("  /queue list     - Show queued messages");
                    println!("  /queue clear    - Clear all queued messages");
                    println!("  /queue drop <n> - Remove message by index");
                    println!("  /quit           - Exit interactive mode (also /exit, /q, exit)");
                    println!();
                    println!("{}", crate::cli::slash_help_text());
                    continue;
                }

                if input == "/status" {
                    let active_tokens = self.estimate_messages_tokens();
                    println!("Messages in context: {}", self.messages.len());
                    println!("Memory entries: {}", self.memory.len());
                    println!(
                        "Estimated tokens: {} / {}",
                        active_tokens, self.max_context_tokens
                    );
                    println!(
                        "Near limit: {}",
                        active_tokens * 10 / 8 >= self.max_context_tokens
                    );
                    println!("Current step: {}", self.loop_control.current_step());
                    if let Some(snap) = self.latest_prefill_progress_snapshot() {
                        println!(
                            "Last prefill: phase={}, elapsed={}ms, prompt=~{} ({} prefix-cached), ttft={}ms, decode={}ms",
                            snap.prefill_phase,
                            snap.elapsed_ms,
                            snap.estimated_prompt_tokens,
                            snap.prefix_cache_reused_tokens,
                            snap.first_token_latency_ms
                                .map(|ms| ms.to_string())
                                .unwrap_or_else(|| "n/a".to_string()),
                            snap.decode_elapsed_ms
                        );
                    }
                    continue;
                }

                if input == "/stats" {
                    self.show_session_stats().await;
                    continue;
                }

                if input == "/context" || input == "/ctx" {
                    self.show_context_stats();
                    continue;
                }
                if input == "/context clear" || input == "/ctx clear" {
                    self.clear_context();
                    println!("{} Context cleared", "🗑️".bright_green());
                    continue;
                }
                if input.starts_with("/context load ") || input.starts_with("/ctx load ") {
                    let Some(pattern) = input
                        .strip_prefix("/context load ")
                        .or_else(|| input.strip_prefix("/ctx load "))
                        .map(str::trim)
                    else {
                        println!("{} Usage: /context load <glob>", "ℹ".bright_yellow());
                        continue;
                    };
                    match self.load_files_to_context(pattern).await {
                        Ok(count) => println!(
                            "{} Loaded {} files into context",
                            "📂".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error loading files: {}", "❌".bright_red(), e),
                    }
                    continue;
                }
                if input == "/context reload" || input == "/ctx reload" {
                    match self.reload_context().await {
                        Ok(count) => println!(
                            "{} Reloaded {} files into context",
                            "🔄".bright_green(),
                            count
                        ),
                        Err(e) => println!("{} Error reloading: {}", "❌".bright_red(), e),
                    }
                    continue;
                }
                if input == "/context copy" || input == "/ctx copy" {
                    match self.copy_sources_to_clipboard().await {
                        Ok(size) => {
                            println!("{} Copied {} chars to clipboard", "📋".bright_green(), size)
                        }
                        Err(e) => println!("{} Error copying: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                // /chat commands
                if input.starts_with("/chat save ") {
                    let Some(name) = input.strip_prefix("/chat save ").map(str::trim) else {
                        println!("{} Usage: /chat save <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat save <name>", "ℹ".bright_yellow());
                    } else {
                        let effective_taint = self.effective_session_taint();
                        match self.chat_store.save_with_taint(
                            name,
                            &self.messages,
                            &self.config.model,
                            &effective_taint,
                        ) {
                            Ok(crate::session::chat_store::ChatSaveStatus::Encrypted) => println!(
                                "{} Chat '{}' saved with encryption",
                                "💾".bright_green(),
                                name
                            ),
                            Ok(crate::session::chat_store::ChatSaveStatus::Plaintext) => println!(
                                "{} Chat '{}' saved in plaintext (encryption unavailable)",
                                "⚠".bright_yellow(),
                                name
                            ),
                            Err(e) => println!("{} Save failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input.starts_with("/chat resume ") {
                    let Some(name) = input.strip_prefix("/chat resume ").map(str::trim) else {
                        println!("{} Usage: /chat resume <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat resume <name>", "ℹ".bright_yellow());
                    } else {
                        match self.resume_named_session_returning_model(name) {
                            Ok(model) => {
                                println!(
                                    "{} Resumed chat '{}' ({} messages, model: {})",
                                    "▶".bright_green(),
                                    name,
                                    self.messages.len(),
                                    model.bright_white()
                                );
                            }
                            Err(e) => println!("{} Resume failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input == "/chat list" {
                    match self.chat_store.list() {
                        Ok(chats) => {
                            if chats.is_empty() {
                                println!("{} No saved chats", "ℹ".bright_yellow());
                            } else {
                                println!();
                                println!("  {} Saved Chats", "💬".bright_cyan());
                                for chat in &chats {
                                    println!(
                                        "  {} {} ({} msgs, {}, {})",
                                        "●".bright_cyan(),
                                        chat.name.bright_white(),
                                        chat.message_count,
                                        chat.model.dimmed(),
                                        chat.saved_at
                                            .with_timezone(&chrono::Local)
                                            .format("%Y-%m-%d %H:%M")
                                            .to_string()
                                            .dimmed()
                                    );
                                }
                                println!();
                            }
                        }
                        Err(e) => println!("{} Error listing chats: {}", "✗".bright_red(), e),
                    }
                    continue;
                }

                if input.starts_with("/chat delete ") {
                    let Some(name) = input.strip_prefix("/chat delete ").map(str::trim) else {
                        println!("{} Usage: /chat delete <name>", "ℹ".bright_yellow());
                        continue;
                    };
                    if name.is_empty() {
                        println!("{} Usage: /chat delete <name>", "ℹ".bright_yellow());
                    } else {
                        match self.chat_store.delete(name) {
                            Ok(()) => println!("{} Chat '{}' deleted", "🗑️".bright_green(), name),
                            Err(e) => println!("{} Delete failed: {}", "✗".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input == "/chat" {
                    println!();
                    println!("  {} Chat Commands", "💬".bright_cyan());
                    println!(
                        "  {} /chat save <name>    Save current session",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat resume <name>  Resume a saved chat",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat list           List all saved chats",
                        "→".bright_black()
                    );
                    println!(
                        "  {} /chat delete <name>  Delete a saved chat",
                        "→".bright_black()
                    );
                    println!();
                    continue;
                }

                if input == "/clear" {
                    self.messages.retain(|m| m.role == "system");
                    // Same semantics as the reedline /clear: retaining by role is
                    // not enough — drop the focus overlay on messages[0] and the
                    // per-task state so the next answer starts clean.
                    self.reset_session_for_clear();
                    self.memory.clear();
                    println!("Conversation cleared (system prompt retained)");
                    continue;
                }

                if input == "/tools" {
                    for tool in self.tools.list() {
                        println!("  - {}: {}", tool.name(), tool.description());
                    }
                    continue;
                }

                if input.starts_with("/scan") {
                    let path_arg = input.strip_prefix("/scan").map(str::trim).unwrap_or(".");
                    if path_arg.is_empty() || path_arg == "help" {
                        println!("Usage: /scan <path>");
                        println!("  Index a folder or file for RAG semantic search.");
                        continue;
                    }
                    self.handle_scan_command(path_arg).await;
                    continue;
                }

                if input == "/memory" {
                    let (entries, tokens, near_limit) = self.memory_stats();
                    println!("Memory entries: {}", entries);
                    println!("Estimated tokens: {}", tokens);
                    println!("Context window: {}", self.memory.context_window());
                    println!("Near limit: {}", near_limit);
                    if !self.memory.is_empty() {
                        println!("\nRecent entries:");
                        println!("{}", self.memory.summary(3));
                    }
                    continue;
                }

                if input == "/debug" {
                    self.print_execution_debug();
                    continue;
                }

                if input == "/debug full" {
                    self.print_execution_debug_with_options(true);
                    continue;
                }

                if let Some(idx_str) = input.strip_prefix("/debug tool ") {
                    match idx_str.trim().parse::<usize>() {
                        Ok(idx) => self.print_execution_debug_tool_detail(idx),
                        Err(_) => println!("{} Usage: /debug tool <number>", "ℹ".bright_yellow()),
                    }
                    continue;
                }

                if input == "/debug state" {
                    self.print_task_state_debug();
                    continue;
                }

                if input == "/debug-log" {
                    self.print_session_debug_log().await;
                    continue;
                }

                if input == "/debug-log full" {
                    self.print_session_debug_log_with_options(true).await;
                    continue;
                }

                if input == "/review" || input.starts_with("/review ") {
                    let file_path = input
                        .strip_prefix("/review")
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .unwrap_or(".");
                    match self.review(file_path).await {
                        Ok(_) => self.after_task_run().await,
                        Err(e) => println!("{} Error reviewing file: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/analyze" || input.starts_with("/analyze ") {
                    let path = input
                        .strip_prefix("/analyze")
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .unwrap_or(".");
                    match self.analyze(path).await {
                        Ok(_) => self.after_task_run().await,
                        Err(e) => println!("{} Error analyzing: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                // ── /explain command (headless) ─────────────────────────
                if input == "/explain" {
                    println!("{} Usage:", "ℹ".bright_yellow());
                    println!("  /explain <path>                  Explain code in a file");
                    println!("  /explain --level <level>         Set detail level (beginner|intermediate|advanced|expert)");
                    println!("  /explain --curriculum <dir>      Generate a learning curriculum from a directory");
                    continue;
                }

                if input.starts_with("/explain ") {
                    let args = input
                        .strip_prefix("/explain ")
                        .expect("checked by starts_with above")
                        .trim();
                    self.handle_explain_command(args).await;
                    continue;
                }

                if input == "/plan" {
                    let enabled = self.toggle_plan_mode();
                    if enabled {
                        println!("Plan mode ON — tool calls will be proposed but not executed");
                    } else {
                        println!("Plan mode OFF — tool calls will execute normally");
                    }
                    continue;
                }

                if input.starts_with("/plan ") {
                    let Some(task) = input.strip_prefix("/plan ").map(str::trim) else {
                        println!("{} Usage: /plan <task>", "ℹ".bright_yellow());
                        continue;
                    };
                    if task.is_empty() {
                        println!("{} Usage: /plan <task>", "ℹ".bright_yellow());
                        continue;
                    }
                    let (expanded_task, included_files) = self.expand_file_references(task).await;
                    if !included_files.is_empty() {
                        println!(
                            "{} Included {} file(s): {}",
                            "📎".bright_cyan(),
                            included_files.len(),
                            included_files.join(", ")
                        );
                    }
                    let plan_prompt = crate::cli::build_plan_task_prompt(&expanded_task);
                    match self.run_task_with_queue(&plan_prompt).await {
                        Ok(_) => {}
                        Err(e) => println!("{} Error planning: {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/swarm" {
                    println!("{} Usage: /swarm <task>", "ℹ".bright_yellow());
                    continue;
                }

                if input.starts_with("/swarm ") {
                    let Some(task) = input.strip_prefix("/swarm ").map(str::trim) else {
                        println!("{} Usage: /swarm <task>", "ℹ".bright_yellow());
                        continue;
                    };
                    if task.is_empty() {
                        println!("{} Usage: /swarm <task>", "ℹ".bright_yellow());
                    } else {
                        match self.run_swarm_with_queue(task).await {
                            Ok(_) => {}
                            Err(e) => println!("{} Swarm error: {}", "❌".bright_red(), e),
                        }
                    }
                    continue;
                }

                if input == "/queue" {
                    println!("{} Usage:", "📨".bright_cyan());
                    println!("  /queue <message>  — Enqueue a message");
                    println!("  /queue list       — Show queued messages");
                    println!("  /queue clear      — Clear all queued messages");
                    println!("  /queue drop <n>   — Remove message by index");
                    println!("  {} pending message(s)", self.pending_messages.len());
                    continue;
                }

                if input == "/queue list" {
                    let msgs = &self.pending_messages;
                    if msgs.is_empty() {
                        println!("{} Queue is empty.", "📋".bright_cyan());
                    } else {
                        println!("{} Queued messages ({}):", "📋".bright_cyan(), msgs.len());
                        for (i, msg) in msgs.iter().enumerate() {
                            let preview =
                                preview_with_ellipsis(&msg.content, QUEUE_LIST_PREVIEW_BYTES);
                            println!("  {}. {}", i + 1, preview,);
                        }
                    }
                    continue;
                }

                if input == "/queue clear" {
                    let count = self.pending_messages.len();
                    self.pending_messages.clear();
                    println!(
                        "{} Cleared {} queued message(s).",
                        "📋".bright_cyan(),
                        count
                    );
                    continue;
                }

                if let Some(idx_str) = input.strip_prefix("/queue drop ") {
                    if let Ok(idx) = idx_str.trim().parse::<usize>() {
                        let idx = idx.saturating_sub(1); // 1-based to 0-based
                        if idx < self.pending_messages.len() {
                            let removed = self
                                .pending_messages
                                .remove(idx)
                                .expect("index checked above");
                            let preview =
                                preview_with_ellipsis(&removed.content, QUEUE_DROP_PREVIEW_BYTES);
                            println!(
                                "{} Removed message {}: {}",
                                "📋".bright_cyan(),
                                idx + 1,
                                preview,
                            );
                        } else {
                            println!(
                                "{} Invalid index. Use '/queue list' to see messages.",
                                "❌".bright_red()
                            );
                        }
                    } else {
                        println!("{} Usage: /queue drop <number>", "ℹ".bright_yellow());
                    }
                    continue;
                }

                if input.starts_with("/queue ") {
                    let Some(msg) = input.strip_prefix("/queue ").map(str::trim) else {
                        println!("{} Usage: /queue <message>", "ℹ".bright_yellow());
                        continue;
                    };
                    if msg.is_empty() {
                        println!("{} Usage: /queue <message>", "ℹ".bright_yellow());
                    } else {
                        self.enqueue_pending_message(msg);
                        println!(
                            "{} Queued ({} pending)",
                            "📨".bright_green(),
                            self.pending_messages.len()
                        );
                    }
                    continue;
                }

                // /skills - list discovered user skills
                if input == "/skills" {
                    if skill_registry.is_empty() {
                        println!("No skills found in ~/.selfware/skills or ./.selfware/skills");
                    } else {
                        println!("Skills:");
                        for skill in skill_registry.list() {
                            println!("  /{:<12} - {}", skill.name, skill.description);
                        }
                    }
                    continue;
                }

                // /<skill-name> - inject a discovered user skill as instructions (single-line only)
                if !input.contains(['\n', '\r']) {
                    if let Some(invocation) = input.strip_prefix('/') {
                        let mut parts = invocation.splitn(2, char::is_whitespace);
                        let name = parts.next().unwrap_or("");
                        let arguments = parts.next().unwrap_or("").trim();
                        if let Some(skill) = skill_registry.get(name) {
                            let content = skill.render_with_trust_gate(arguments);
                            self.messages.push(Message::system(format!(
                                "The user invoked the /{} skill. Follow these instructions:\n\n{}",
                                skill.name, content
                            )));
                            let status = if skill.verified {
                                "loaded"
                            } else {
                                "loaded (UNVERIFIED)"
                            };
                            println!(
                                "  Skill '{}' {} — instructions added to context.",
                                skill.name, status
                            );
                            continue;
                        }
                    }
                }

                // Shell passthrough (gemini/aider `!cmd`) — the smoke test that
                // found this hole: a piped `!git log` became an agent task and
                // burned turns. Same shared runner as the TUI/interactive paths.
                if let Some(cmd) = input.strip_prefix('!').map(str::trim) {
                    if cmd.is_empty() {
                        println!("{} Usage: !<command>", "ℹ".bright_yellow());
                        continue;
                    }
                    let rendered = self.shell_passthrough(cmd).await;
                    println!("{rendered}");
                    continue;
                }

                // Session slash commands (harness-alignment rounds E/E2) — the
                // basic loop shares the cli render helpers, one routing table.
                if input == "/compact" {
                    let before = self.messages.len();
                    let target = self.compaction_threshold();
                    if self.compress_to_structured_summary(target) {
                        println!(
                            "/compact: dropped older messages to codebase-map listing — {} → {} messages (target ~{} tokens)",
                            before,
                            self.messages.len(),
                            target
                        );
                    } else {
                        println!(
                            "/compact: no messages dropped — history ({before} messages) already fits target ~{target} tokens"
                        );
                    }
                    continue;
                }
                if input == "/cost" {
                    for line in self
                        .session_usage()
                        .render_cost_lines(self.session_main_loop_tokens())
                    {
                        println!("{line}");
                    }
                    if let Some(savings) = self.session_openrouter_savings() {
                        println!("OpenRouter:      {}", savings.summary_line());
                    }
                    continue;
                }
                if input == "/model" {
                    println!("{}", crate::cli::model_status_text(self));
                    continue;
                }
                if let Some(name) = input.strip_prefix("/model ") {
                    let name = name.trim();
                    if name.is_empty() {
                        println!("{}", crate::cli::model_status_text(self));
                    } else {
                        match self.switch_model_with_local_boot(name).await {
                            Ok(outcome) => {
                                println!(
                                    "{}",
                                    render_interactive_model_switch_outcome(self, &outcome)
                                )
                            }
                            Err(e) => println!("/model failed: {e}"),
                        }
                    }
                    continue;
                }
                if input == "/doctor" {
                    let report = crate::doctor::run_doctor(None).await;
                    let issues: Vec<&str> = report
                        .checks
                        .iter()
                        .filter(|check| !matches!(check.status, crate::doctor::CheckStatus::Ok))
                        .map(|check| check.name.as_str())
                        .collect();
                    if issues.is_empty() {
                        println!("/doctor: all {} checks passed", report.checks.len());
                    } else {
                        println!("/doctor: {} issue(s) — {}", issues.len(), issues.join(", "));
                    }
                    continue;
                }
                if input == "/mcp" {
                    println!("{}", crate::cli::mcp_servers_text(self.config()));
                    continue;
                }

                if input == "/guide" || input.starts_with("/guide ") {
                    let sub = input.strip_prefix("/guide").map(str::trim).unwrap_or("");
                    if let Some(slug_arg) = crate::cli::guide_cmd::parse_guide_use_subcommand(sub) {
                        println!("🦊 Activating `{slug_arg}` via pure-Rust engine…");
                        match crate::cli::guide_cmd::guide_use_model_for_agent(self, &slug_arg)
                            .await
                        {
                            Ok((_, summary)) => println!("{summary}"),
                            Err(e) => println!("⚠️ {e}"),
                        }
                    } else {
                        let active = self.config().model.clone();
                        println!(
                            "{}",
                            crate::cli::guide_cmd::guide_slash_text(sub, Some(&active)).await
                        );
                    }
                    continue;
                }

                if input == "/tour"
                    || input.starts_with("/tour ")
                    || input == "/walkthrough"
                    || input.starts_with("/walkthrough ")
                {
                    let arg = input
                        .strip_prefix("/tour")
                        .or_else(|| input.strip_prefix("/walkthrough"))
                        .map(str::trim)
                        .unwrap_or("");
                    let ws_root = self.tools.workspace_root().path().to_path_buf();
                    if arg.is_empty() && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                        let mut io = crate::boot::wizard::StdinIo;
                        if let Err(err) =
                            crate::cli::tour_cmd::run_interactive_walkthrough_io(&mut io, &ws_root)
                        {
                            println!("⚠️ Walkthrough error: {err:#}");
                        }
                    } else {
                        let step = arg.parse::<usize>().ok();
                        println!(
                            "{}",
                            crate::cli::tour_cmd::format_walkthrough_text(step, &ws_root)
                        );
                    }
                    continue;
                }

                if input == "/restore-primary" || input.starts_with("/restore-primary ") {
                    match Self::parse_restore_primary_slash_args(input) {
                        Ok(discard_queued) => {
                            match self
                                .restore_primary_endpoint_with_options(discard_queued)
                                .await
                            {
                                Ok(msg) => println!("{msg}"),
                                Err(err) => {
                                    if let Some(outbox_err) =
                                        err.downcast_ref::<crate::agent::OutboxExecutionError>()
                                    {
                                        println!("⚠️ {outbox_err}");
                                    } else {
                                        println!("⚠️ Restore primary failed: {err:#}");
                                    }
                                }
                            }
                        }
                        Err(usage_err) => println!("⚠️ {usage_err}"),
                    }
                    continue;
                }

                if Self::is_repl_survey_slash_input(input) {
                    self.handle_survey_slash_command(input, true).await;
                    continue;
                }

                if input == "/upgrade" || input.starts_with("/upgrade ") {
                    let arg = input.strip_prefix("/upgrade").map(str::trim).unwrap_or("");
                    let sub = if arg.is_empty() {
                        "upgrade".to_string()
                    } else {
                        format!("upgrade {arg}")
                    };
                    self.handle_endpoint_command(&sub).await;
                    continue;
                }

                if input == "/endpoint" || input.starts_with("/endpoint ") {
                    let sub = input.strip_prefix("/endpoint").map(str::trim).unwrap_or("");
                    self.handle_endpoint_command(sub).await;
                    continue;
                }

                if input == "/mobile" || input.starts_with("/mobile ") {
                    let sub = input.strip_prefix("/mobile").map(str::trim).unwrap_or("");
                    println!("{}", crate::cli::mobile_cmd::mobile_slash_text(sub).await);
                    continue;
                }
                if input == "/permissions" {
                    println!("{}", crate::cli::permissions_text(self));
                    continue;
                }
                if input == "/yolo" || input.starts_with("/yolo ") {
                    let arg = input.strip_prefix("/yolo").map(str::trim).unwrap_or("");
                    match self.apply_yolo_slash_arg(arg) {
                        Ok((new_mode, summary)) => {
                            println!("Mode: {} ({})", new_mode.description(), summary);
                        }
                        Err(usage) => println!("{usage}"),
                    }
                    continue;
                }
                if input == "/sandbox" || input.starts_with("/sandbox ") {
                    let sub = input.strip_prefix("/sandbox").map(str::trim).unwrap_or("");
                    match sub.to_ascii_lowercase().as_str() {
                        "" | "status" => {
                            let rt = crate::tools::shell_exec::detect_container_runtime()
                                .unwrap_or("none detected");
                            println!(
                                "/sandbox: {} (runtime: {rt}, image: {})",
                                if self.config().yolo.sandbox
                                    || crate::tools::shell_exec::is_container_sandbox_enabled()
                                {
                                    "ON"
                                } else {
                                    "OFF"
                                },
                                crate::tools::shell_exec::container_sandbox_image()
                            );
                        }
                        "on" | "true" | "1" | "enable" => {
                            self.set_sandbox_mode(true);
                            let rt = crate::tools::shell_exec::detect_container_runtime()
                                .unwrap_or("none detected");
                            println!("/sandbox: container isolation ENABLED (runtime: {rt})");
                        }
                        "off" | "false" | "0" | "disable" => {
                            self.set_sandbox_mode(false);
                            println!("/sandbox: container isolation DISABLED");
                        }
                        _ => println!("Usage: /sandbox [on|off|status]"),
                    }
                    continue;
                }
                if input == "/mode" || input.starts_with("/mode ") {
                    let arg = input.strip_prefix("/mode").map(str::trim).unwrap_or("");
                    let target = if arg.is_empty() {
                        Some(self.cycle_execution_mode())
                    } else {
                        crate::config::ExecutionMode::parse_user_arg(arg).inspect(|&m| {
                            self.set_execution_mode(m);
                        })
                    };
                    match target {
                        Some(new_mode) => println!("Mode: {}", new_mode.description()),
                        None => println!(
                            "Unknown mode '{}'. Valid modes: normal, auto-edit, yolo, daemon",
                            arg
                        ),
                    }
                    continue;
                }
                if input == "/bug" {
                    println!("{}", crate::cli::bug_report_text(self));
                    continue;
                }
                if let Some(rendered) = self.dispatch_ops_or_security_slash(input, true).await {
                    println!("{rendered}");
                    continue;
                }

                if input == "/subagent" || input.starts_with("/subagent ") {
                    match crate::cli::subagent_cmd::parse_subagent_slash(input) {
                        Ok(action) => {
                            let rendered =
                                crate::cli::subagent_cmd::execute_subagent_slash_command(
                                    action,
                                    &self.run_supervisor(),
                                    self.config(),
                                )
                                .await;
                            println!("{rendered}");
                        }
                        Err(e) => println!("{} {}", "❌".bright_red(), e),
                    }
                    continue;
                }

                if input == "/orchestrate" {
                    println!(
                        "{} Usage: /orchestrate <task> (spawns supervised tool-bearing subagents)",
                        "ℹ".bright_yellow()
                    );
                    continue;
                }

                if let Some(task) = input.strip_prefix("/orchestrate ").map(str::trim) {
                    if task.is_empty() {
                        println!("{} Usage: /orchestrate <task>", "ℹ".bright_yellow());
                        continue;
                    }
                    self.activate_tool("subagent");
                    self.authorize_tool_session("subagent");
                    let prompt = crate::cli::orchestrate_cmd::wrap_orchestrator_task_prompt(
                        task,
                        &[],
                        self.max_subagent_depth(),
                    );
                    match self.run_task_with_queue(&prompt).await {
                        Ok(_) => {}
                        Err(e) => println!("{} Orchestration error: {}", "❌".bright_red(), e),
                    }
                    continue;
                }
                if input == "/undo" {
                    println!("{}", self.undo_last_edit().await);
                    continue;
                }
                if input == "/redo" {
                    println!("{}", self.redo_last_edit().await);
                    continue;
                }
                if input == "/resume" {
                    println!("{}", crate::cli::journal_entries_text(10));
                    println!("resume one with: /resume <task-id-prefix>");
                    continue;
                }
                if let Some(prefix) = input.strip_prefix("/resume ").map(str::trim) {
                    self.handle_repl_resume_command(prefix).await;
                    continue;
                }
                if input == "/journal" {
                    println!("{}", crate::cli::journal_entries_text(10));
                    continue;
                }
                if input == "/garden" {
                    match crate::ui::garden::build_garden_from_path(".") {
                        Ok(garden) => {
                            let rendered = garden.render();
                            for line in rendered.lines().take(24) {
                                println!("{line}");
                            }
                        }
                        Err(e) => println!("/garden failed: {e}"),
                    }
                    continue;
                }

                // Unknown slash command — reject with a pointer to the command
                // list instead of forwarding it to the LLM as a paid chat
                // message. Absolute paths (/tmp/foo.rs) fall through to chat.
                if looks_like_slash_command(input) {
                    reject_unknown_slash_command(input);
                    continue;
                }
            }

            // Display truncated preview and confirm for large pastes (interactive only)
            const LARGE_PASTE_THRESHOLD: usize = 3000;
            const PREVIEW_CHARS: usize = 200;

            if is_tty && input.len() > LARGE_PASTE_THRESHOLD {
                let lines: Vec<&str> = input.lines().collect();
                let line_count = lines.len();
                let char_count = input.len();

                let start_preview: String = input.chars().take(PREVIEW_CHARS).collect();
                let end_preview: String = input
                    .chars()
                    .rev()
                    .take(PREVIEW_CHARS)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();

                println!("{} Large input detected:", "📋".bright_cyan());
                println!(
                    "   {} chars, {} lines",
                    char_count.to_string().bright_yellow(),
                    line_count.to_string().bright_yellow()
                );
                println!();
                println!("{}", "─".repeat(50).bright_black());
                println!("{}", start_preview.bright_white());
                println!("{}", "...".bright_black());
                println!("{}", end_preview.bright_white());
                println!("{}", "─".repeat(50).bright_black());
                println!();

                // Ask for confirmation before submitting large input
                print!("Submit this input? [Y/n] ");
                io::stdout().flush()?;
                let mut confirm = String::new();
                // Use block_in_place to prevent blocking the async runtime
                {
                    let _wait_guard = crate::ReplInputWaitGuard::enter();
                    crate::maybe_block_in_place(|| io::stdin().read_line(&mut confirm))?;
                }
                let confirm = confirm.trim().to_lowercase();
                if confirm == "n" || confirm == "no" {
                    println!("Input cancelled.");
                    continue;
                }
            }

            // @path attachments (claude/gemini parity), same shared expander
            // as the TUI loop.
            let attachments = crate::cli::expand_attachments_for_agent(self, input);
            let task_owned;
            let task = if attachments.is_empty() {
                input
            } else {
                println!(
                    "attached {} file(s): {}",
                    attachments.len(),
                    attachments
                        .iter()
                        .map(|a| a.path.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                task_owned = format!("{}{}", input, crate::cli::render_attachments(&attachments));
                &task_owned
            };

            match self.run_task_with_queue(task).await {
                Ok(_) => {}
                Err(e) => {
                    println!("{} Error: {}", "❌".bright_red(), e);
                    if let Some(checkpoint) = self.current_checkpoint.as_ref() {
                        let flag = crate::cli::resume_mode_flag(self.config.execution_mode);
                        println!(
                            "Resume later with:\n  selfware resume {}{}\n  selfware --continue{}",
                            checkpoint.task_id, flag, flag
                        );
                    }
                }
            }
        }

        // Auto-save conversation/session on exit so history isn't lost — but
        // only when the session carried a user task. An empty session used to
        // write an "interactive basic session exit" placeholder entry that
        // `--continue` then resumed as an instruction-less agent turn.
        let exit_task_desc = if self.checkpoint_manager.is_some() {
            self.session_exit_task_description()
        } else {
            None
        };
        if let Some(task_desc) = exit_task_desc {
            if let Err(e) = self.save_checkpoint_forced(&task_desc) {
                warn!("Failed to auto-save session on exit: {}", e);
            } else if let Some(checkpoint) = self.current_checkpoint.as_ref() {
                let flag = crate::cli::resume_mode_flag(self.config.execution_mode);
                println!(
                    "\nSession saved. Resume later with:\n  selfware resume {}{}\n  selfware --continue{}",
                    checkpoint.task_id, flag, flag
                );
            }
        }

        Ok(())
    }

    /// Handle the `/scan <path>` command: build a RAG index for the given path.
    pub(crate) async fn handle_scan_command(&mut self, path_arg: &str) -> Vec<String> {
        use crate::analysis::vector_store::{EmbeddingBackend, TfIdfEmbeddingProvider};
        use crate::cognitive::rag::{RagConfig, RagEngine};

        let tui_active = crate::output::is_tui_active();
        let ascii_chrome = crate::ui::style::is_ascii_mode();
        let mut lines: Vec<String> = Vec::new();
        let mut emit = |styled: String| {
            let styled = if ascii_chrome {
                crate::ui::style::ascii_sanitize_ui_chrome(&styled)
            } else {
                styled
            };
            let plain = crate::ui::components::tui_safe_text(&styled);
            if !tui_active {
                println!("{styled}");
            }
            lines.push(plain);
        };

        let scan_path = std::path::Path::new(path_arg);
        let scan_path = if scan_path.is_relative() {
            crate::tools::workspace_root::current_path().join(scan_path)
        } else {
            scan_path.to_path_buf()
        };

        if !tokio::fs::try_exists(&scan_path).await.unwrap_or(false) {
            emit(format!(
                "{} Path not found: {}",
                "x".bright_red(),
                scan_path.display()
            ));
            return lines;
        }

        emit(format!(
            "{} Scanning {}...",
            ">>".bright_cyan(),
            scan_path.display()
        ));

        // Build config with priority-aware extensions
        let config = RagConfig {
            include_extensions: vec![
                // High priority (source code)
                "rs".into(),
                "toml".into(),
                "go".into(),
                "py".into(),
                "ts".into(),
                "js".into(),
                "java".into(),
                "c".into(),
                "cpp".into(),
                "h".into(),
                // Medium priority
                "json".into(),
                "yaml".into(),
                "yml".into(),
                "sql".into(),
                "sh".into(),
                // Low priority
                "md".into(),
                "txt".into(),
                "rst".into(),
                "html".into(),
                "css".into(),
            ],
            exclude_patterns: vec![
                "target/".into(),
                "node_modules/".into(),
                ".git/".into(),
                "__pycache__/".into(),
                "*.min.js".into(),
                "*.min.css".into(),
                "vendor/".into(),
                "dist/".into(),
                "build/".into(),
                "*.lock".into(),
            ],
            ..Default::default()
        };

        let provider = if let Some(profile) = self.config.resolve_model(Some("embedding")) {
            // Use HTTP embedding backend from [models.embedding] config
            // The endpoint's first response establishes the vector dimension.
            // A model context window is measured in tokens and must never be
            // reused as an embedding dimension.
            let api_key = profile
                .api_key
                .as_ref()
                .filter(|k| !k.expose().trim().is_empty())
                .cloned()
                .or_else(|| {
                    crate::config::endpoints_share_origin(&profile.endpoint, &self.config.endpoint)
                        .then(|| self.config.api_key.clone())
                        .flatten()
                })
                .or_else(|| {
                    Self::resolve_scouted_origin_api_key(&profile.endpoint, cfg!(not(test)))
                })
                .map(|k| k.expose().to_string());
            Arc::new(EmbeddingBackend::Http(
                crate::analysis::vector_store::HttpEmbeddingProvider::new(
                    &profile.endpoint,
                    &profile.model,
                    0,
                )
                .with_api_key(api_key),
            ))
        } else {
            Arc::new(EmbeddingBackend::TfIdf(TfIdfEmbeddingProvider::default()))
        };
        let mut engine = RagEngine::new(&scan_path, provider, config);

        match engine.build_index().await {
            Ok(stats) => {
                // Compute source vs docs split
                let source_exts: std::collections::HashSet<&str> = [
                    "rs", "toml", "go", "py", "ts", "js", "java", "c", "cpp", "h",
                ]
                .iter()
                .copied()
                .collect();
                let source_files: usize = stats
                    .files_by_language
                    .iter()
                    .filter(|(k, _)| source_exts.contains(k.as_str()))
                    .map(|(_, v)| v)
                    .sum();
                let doc_files = stats.total_files.saturating_sub(source_files);

                emit(format!(
                    "{} Indexed {} files ({} source, {} docs), {} chunks, ~{}K tokens in {}ms",
                    "ok".bright_green(),
                    stats.total_files,
                    source_files,
                    doc_files,
                    stats.total_chunks,
                    stats.total_tokens / 1000,
                    stats.build_time_ms,
                ));

                // Store engine on agent for retrieval
                self.rag_engine = Some(Arc::new(tokio::sync::RwLock::new(engine)));
            }
            Err(e) => {
                emit(format!("{} Scan failed: {}", "x".bright_red(), e));
            }
        }
        lines
    }

    /// Targeted state restoration for `/resume <prefix>` — the ONE helper
    /// every in-session agent replacement goes through (the REPL's and the
    /// TUI bridge's `/resume`; nothing else in either front end replaces the
    /// agent: `/model` rebuilds only the API client via `install_config`,
    /// `/clear` resets the conversation in place, and a fork from the Tasks
    /// pane runs on the same agent).
    ///
    /// `Agent::resume` rebuilds the task state into a FRESH agent (messages,
    /// loop control, checkpoint, cumulative budgets, verification guard
    /// counters, memory, cognitive state) via `Self::new(config)`. Swapping
    /// the whole struct (`*self = resumed`) silently dropped this live
    /// session's wiring:
    ///
    /// - `edit_history` / `redo_stack` — the /undo /redo /restore timeline
    /// - `events` / `permission_response_rx` / `progress_emitter` — the TUI
    ///   event-stream, permission-prompt and progress wiring (the progress
    ///   emitter is also re-attached to the resumed API client, which was
    ///   built with a no-op one)
    /// - `session_logger` / `audit_logger` — the session log and audit JSONL
    ///   file handles (and their session ids)
    /// - `chat_store` — the chat-session store
    /// - `cancelled` / `esc_paused` / `esc_pause_ack` — the Ctrl+C and ESC
    ///   tokens this loop and its listeners captured at startup; a fresh
    ///   agent gets fresh Arcs that nothing ever signals
    /// - `task_control` — the handle the TUI Tasks pane pauses, edits and
    ///   cancels through (its cancel requests latch `cancelled` above)
    /// - `event_log` — where this session records task transitions
    /// - `confirmation_timeout` / `learning_data_dir` — how this front end
    ///   was configured at build time
    /// - `force_non_streaming` — the session's latched streaming decision
    ///
    /// The task state always comes from `resumed` (so anything `Agent::resume`
    /// restores lands in the live struct by construction — this method never
    /// needs to be taught the resume list); only the session-bound handles
    /// above are carried over from `self`.
    pub(crate) fn resolve_repl_resume_target(
        checkpoint_manager: Option<&crate::session::checkpoint::CheckpointManager>,
        tasks: &[crate::session::checkpoint::TaskSummary],
        prefix: &str,
    ) -> std::result::Result<(String, Option<String>), String> {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            return Err("Usage: /resume <task-id-prefix>".to_string());
        }

        // 1. Exact `task_id` match wins immediately, even when `prefix` is also a prefix
        //    of longer task IDs (`P0-D`).
        if let Some(exact) = tasks.iter().find(|t| t.task_id == prefix) {
            let title = format!(
                "{}{}",
                crate::cli::journal_title(&exact.task_description, 48),
                exact.edited_suffix()
            );
            return Ok((exact.task_id.clone(), Some(title)));
        }

        // 2. If an exact ID or `.json.bak` / `.delta.jsonl` artifact exists on disk (e.g.
        //    `RecoveredFromBackup` or `RecoveryRequired`), invoke `Agent::resume` directly so
        //    backup recovery works and `RecoveryRequired` surfaces its diagnostic!
        if checkpoint_manager.is_some_and(|mgr| mgr.exists(prefix)) {
            return Ok((prefix.to_string(), None));
        }

        // 3. Prefix matching across loaded tasks + any on-disk checkpoint stems (including
        //    unrecoverable stems omitted from `list_tasks()`), rejecting ambiguous prefixes.
        let mut matches: Vec<(String, Option<String>)> = tasks
            .iter()
            .filter(|t| t.task_id.starts_with(prefix))
            .map(|t| {
                let title = format!(
                    "{}{}",
                    crate::cli::journal_title(&t.task_description, 48),
                    t.edited_suffix()
                );
                (t.task_id.clone(), Some(title))
            })
            .collect();

        if let Some(mgr) = checkpoint_manager {
            if let Ok(stems) = mgr.list_checkpoint_stems_on_disk() {
                for stem in stems {
                    if !stem.starts_with(prefix) {
                        continue;
                    }
                    let already_covered = matches.iter().any(|(tid, _)| {
                        tid == &stem
                            || crate::session::checkpoint::sanitize_task_id(tid)
                                .ok()
                                .as_deref()
                                == Some(stem.as_str())
                    });
                    if !already_covered {
                        matches.push((stem, None));
                    }
                }
            }
        }

        match matches.len() {
            0 => Err(format!("no journal entry matching '{prefix}'")),
            1 => Ok(matches.remove(0)),
            n => {
                let preview = matches
                    .iter()
                    .take(5)
                    .map(|(id, _)| id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                let ellipsis = if n > 5 { ", ..." } else { "" };
                Err(format!(
                    "/resume refused: prefix '{prefix}' is ambiguous and matches {n} tasks ({preview}{ellipsis}); specify a longer prefix or exact task ID."
                ))
            }
        }
    }

    async fn handle_repl_resume_command(&mut self, prefix: &str) {
        let prefix = prefix.trim();
        if prefix.is_empty() {
            println!("{}", crate::cli::journal_entries_text(10));
            println!("resume one with: /resume <task-id-prefix>");
            return;
        }

        let active_children = self.run_supervisor.active_running_count();
        if active_children > 0 {
            println!(
                "/resume refused: {active_children} background subagent(s) are still active; wait for them to finish or cancel them (`/agents cancel <id>` / `/subagent cancel <id>`) before resuming another task."
            );
            return;
        }

        let default_mgr = crate::session::checkpoint::CheckpointManager::default_path().ok();
        let tasks = default_mgr
            .as_ref()
            .and_then(|mgr| mgr.list_tasks().ok())
            .unwrap_or_else(|| crate::agent::Agent::list_tasks().unwrap_or_default());

        let (task_id, maybe_title) =
            match Self::resolve_repl_resume_target(default_mgr.as_ref(), &tasks, prefix) {
                Ok(target) => target,
                Err(msg) => {
                    println!("{msg}");
                    return;
                }
            };

        match Agent::resume(self.config.clone(), &task_id).await {
            Ok(resumed) => {
                let count = resumed.message_count();
                let resume_task = resumed.current_checkpoint.is_some();
                let title = maybe_title.unwrap_or_else(|| {
                    resumed
                        .current_checkpoint
                        .as_ref()
                        .map(|cp| {
                            let summary = cp.to_summary();
                            format!(
                                "{}{}",
                                crate::cli::journal_title(&summary.task_description, 48),
                                summary.edited_suffix()
                            )
                        })
                        .unwrap_or_else(|| task_id.clone())
                });
                self.restore_resumed_state(resumed);
                if resume_task {
                    println!("resumed '{title}' ({count} messages) — continuing task");
                    match self.continue_execution().await {
                        Ok(()) => println!("{}", render_interactive_resume_completion(self)),
                        Err(e) => println!("/resume: task continuation failed: {e}"),
                    }
                } else {
                    println!("resumed '{title}' ({count} messages) — continue chatting");
                }
            }
            Err(e) => println!("/resume failed: {e:#}"),
        }
    }

    #[inline(never)]
    pub(crate) fn restore_resumed_state(&mut self, resumed: crate::agent::Agent) {
        let mut resumed = resumed;
        let continuing_same_task = match (
            self.current_checkpoint.as_ref().map(|c| c.task_id.as_str()),
            resumed
                .current_checkpoint
                .as_ref()
                .map(|c| c.task_id.as_str()),
        ) {
            (Some(prev_id), Some(next_id)) => prev_id == next_id,
            _ => false,
        };

        // Capture pre-resume live session taint, supervisor + shared SubagentTool taint Arc,
        // and session-scope token/cost usage BEFORE swapping `self` (`P0-D`, `AG-1`, `AG-2`).
        let prior_taint = self.effective_session_taint();
        let prior_sup = std::sync::Arc::clone(&self.run_supervisor);
        let prior_subagent_taint_handle = self.tools.subagent_taint_handle_for(&prior_sup);
        let prior_usage = if continuing_same_task {
            // `AG-2`: When resuming/continuing the SAME `task_id` in-process (e.g.
            // mid-run provider switch), keep `session_usage_prior` at its pre-task
            // baseline rather than folding the interrupted partial task's tokens/cost
            // AND restoring the checkpoint's cumulative task usage on `resumed`.
            self.session_usage_prior
        } else {
            self.session_usage()
        };
        let prior_tokens = self
            .session_main_loop_tokens
            .load(std::sync::atomic::Ordering::Relaxed);

        if continuing_same_task {
            // `AG-1`: Preserve live in-process task-integrity, completion-gate,
            // written-file tracking, and remaining wall-clock budget across an
            // in-process provider switch so pre-switch edits still enforce the
            // verification gate and still appear in `run_summary.files_changed`.
            resumed.has_written_any_file |= self.has_written_any_file;
            for path in &self.file_tracker.stale_files {
                resumed.file_tracker.mark_written(path);
            }
            if self.mutation_sequence > resumed.mutation_sequence {
                resumed.mutation_sequence = self.mutation_sequence;
                resumed.mutating_tool_call_count = resumed
                    .mutating_tool_call_count
                    .max(self.mutating_tool_call_count);
                resumed.total_tool_call_count = resumed
                    .total_tool_call_count
                    .max(self.total_tool_call_count);
                resumed.last_failed_verification_mutation_sequence =
                    self.last_failed_verification_mutation_sequence;
                resumed.last_failed_verification_summary =
                    self.last_failed_verification_summary.clone();
                resumed.last_not_run_verification_mutation_sequence =
                    self.last_not_run_verification_mutation_sequence;
                resumed.verification_failures = self.verification_failures.clone();
                resumed.consecutive_stale_verification = self.consecutive_stale_verification;
                resumed.rigor_mode |= self.rigor_mode;
            }
            // Formal Lean `G11` fail-closed resume merge (unconditional inside
            // `continuing_same_task`, never skipped when `self.mutation_sequence <= resumed.mutation_sequence`):
            // `covered := min s.covered cp.covered`, `scope := scopeJoin`, and
            // conjunction across device/DOM/visual witness flags.
            resumed.last_successful_verification_mutation_sequence = resumed
                .last_successful_verification_mutation_sequence
                .min(self.last_successful_verification_mutation_sequence);
            resumed.task_verification_scope = resumed
                .task_verification_scope
                .escalate(self.task_verification_scope);
            resumed.device_verification_witness =
                crate::agent::verification_scope::DeviceVerificationWitness::merge_fail_closed(
                    self.device_verification_witness.as_ref(),
                    resumed.device_verification_witness.as_ref(),
                );
            for id in &self.observed_device_receipt_ids {
                if !resumed.observed_device_receipt_ids.contains(id) {
                    resumed.observed_device_receipt_ids.push(id.clone());
                }
            }
            resumed.last_opaque_mutation_sequence = resumed
                .last_opaque_mutation_sequence
                .max(self.last_opaque_mutation_sequence);
            resumed.consecutive_no_action_prompts = resumed
                .consecutive_no_action_prompts
                .max(self.consecutive_no_action_prompts);
            resumed.mutation_gate_rejections = resumed
                .mutation_gate_rejections
                .max(self.mutation_gate_rejections);
            resumed.prefill_400_count = resumed.prefill_400_count.max(self.prefill_400_count);
            resumed.prefill_breaker_open |=
                self.prefill_breaker_open || resumed.prefill_400_count >= 3;
            resumed.progress_guard_fire_count = resumed
                .progress_guard_fire_count
                .max(self.progress_guard_fire_count);
            if self.post_edit_report_mutation_sequence.is_some() {
                std::mem::swap(&mut resumed.verification_gate, &mut self.verification_gate);
                resumed.post_edit_report_mutation_sequence =
                    self.post_edit_report_mutation_sequence;
            }
            if self.task_verification_root.is_some() {
                resumed.task_verification_root = self.task_verification_root.clone();
            }
            if resumed.last_green_verification.is_none() {
                resumed.last_green_verification = self.last_green_verification.take();
            }
            std::mem::swap(&mut resumed.best_snapshot, &mut self.best_snapshot);

            let live_task_usage = self.current_task_usage();
            if live_task_usage.total_tokens > resumed.cumulative_token_usage.total {
                resumed.cumulative_token_usage.total = live_task_usage.total_tokens;
                resumed.cumulative_token_usage.input = resumed
                    .cumulative_token_usage
                    .input
                    .max(live_task_usage.prompt_tokens);
                resumed.cumulative_token_usage.output = resumed
                    .cumulative_token_usage
                    .output
                    .max(live_task_usage.completion_tokens);
            }
            if let Some(live_cost) = live_task_usage.cost_usd {
                if live_cost > resumed.cumulative_cost_usd {
                    resumed.cumulative_cost_usd = live_cost;
                }
            }
            if !self.client.usage_attempts().is_empty()
                && self.client.pending_usage().total_tokens == 0
                && self.cumulative_token_usage.total >= resumed.cumulative_token_usage.total
            {
                if let Ok(rebuilt_client) = self.client.rebuild(&resumed.config) {
                    resumed.client = rebuilt_client;
                }
            }
            let live_elapsed = self.budget_elapsed_secs();
            resumed.prior_elapsed_secs = resumed.prior_elapsed_secs.max(live_elapsed);
            resumed
                .client
                .restore_wall_budget(resumed.prior_elapsed_secs);
            resumed.client.ensure_budget_floor(
                resumed.cumulative_token_usage.total,
                resumed.cumulative_cost_usd,
            );
        }

        // Move the LIVE handles into the resumed agent; placeholders stand in
        // `self` only for the instant before the swap below overwrites `self`.
        resumed.edit_history = std::mem::take(&mut self.edit_history);
        resumed.redo_stack = std::mem::take(&mut self.redo_stack);
        resumed.device_journal = std::mem::take(&mut self.device_journal);
        resumed.events = std::mem::replace(
            &mut self.events,
            std::sync::Arc::new(crate::agent::tui_events::NoopEmitter),
        );
        resumed.permission_response_rx = std::mem::take(&mut self.permission_response_rx);
        resumed.progress_emitter = std::mem::replace(
            &mut self.progress_emitter,
            std::sync::Arc::new(crate::agent::progress::NoopProgressEmitter),
        );
        resumed
            .client
            .with_progress_emitter(std::sync::Arc::clone(&resumed.progress_emitter));
        resumed.session_logger = std::mem::take(&mut self.session_logger);
        resumed.chat_store = std::mem::replace(
            &mut self.chat_store,
            crate::session::chat_store::ChatStore::fallback(),
        );
        resumed.audit_logger = std::mem::take(&mut self.audit_logger);
        resumed.last_assistant_response = std::mem::take(&mut self.last_assistant_response);
        resumed.cancelled = std::mem::replace(
            &mut self.cancelled,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        resumed.esc_paused = std::mem::replace(
            &mut self.esc_paused,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        resumed.esc_pause_ack = std::mem::replace(
            &mut self.esc_pause_ack,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        // The UI holds a clone of this handle; its cancel token is the
        // `cancelled` Arc carried over just above.
        resumed.task_control = self.task_control.clone();
        resumed.supervised_background = self.supervised_background;
        resumed.rebind_clarification_tool();
        resumed.event_log = self.event_log.clone();
        resumed.confirmation_timeout = self.confirmation_timeout;
        resumed.learning_data_dir = self.learning_data_dir.take();
        resumed.force_non_streaming = self.force_non_streaming;
        resumed.approval_broker = self.approval_broker.take();
        resumed.device_mesh_hub = self.device_mesh_hub.take();
        resumed.r4_walkthrough_tip_shown = self.r4_walkthrough_tip_shown;
        resumed.dismissed_workdir_mismatches =
            std::mem::take(&mut self.dismissed_workdir_mismatches);
        resumed.r4_persist_overrides = self.r4_persist_overrides.take();
        resumed.offline_fallback = std::mem::take(&mut self.offline_fallback);
        resumed.pending_recovery_offer = self.pending_recovery_offer.take();
        resumed.micro_tips = std::mem::take(&mut self.micro_tips);
        *self = resumed;

        if let Some(existing_handle) = prior_subagent_taint_handle {
            self.tools.configure_subagent_tool_with_taint(
                std::sync::Arc::clone(&prior_sup),
                self.config.clone(),
                self.subagent_depth,
                self.max_subagent_depth,
                None,
                Some(existing_handle),
            );
        }
        self.set_run_supervisor(prior_sup);
        self.session_taint.merge(&prior_taint);
        if let Some(ref mut cp) = self.current_checkpoint {
            cp.session_taint.merge(&prior_taint);
        }
        self.propagate_session_taint_handles();
        self.session_usage_prior = prior_usage;
        self.session_main_loop_tokens
            .fetch_add(prior_tokens, std::sync::atomic::Ordering::Relaxed);
    }

    /// Handle `/endpoint` (`/endpoint`, `/endpoint status`, `/endpoint recover`,
    /// `/endpoint guide`, `/endpoint upgrade [model]`, `/endpoint <http(s)://url>`)
    /// True when `input` is `/survey [arg]` or one of the interactive model-tier
    /// convenience aliases advertised by the Model Fit Survey (`/q4`, `/rco`, `/lfm`,
    /// `/lfm3`, `/bonsai`, `/27b`, `/ptq1`, `/inkling`, `/inkling2`, `/gemma`,
    /// `/functiongemma`, `/scout`).
    pub(crate) fn is_repl_survey_slash_input(input: &str) -> bool {
        let trimmed = input.trim();
        let (head, _) = trimmed
            .split_once(char::is_whitespace)
            .unwrap_or((trimmed, ""));
        matches!(
            head.to_ascii_lowercase().as_str(),
            "/survey"
                | "/fit"
                | "/morph"
                | "/q4"
                | "/rco"
                | "/lfm"
                | "/lfm3"
                | "/bonsai"
                | "/27b"
                | "/ptq1"
                | "/inkling"
                | "/inkling2"
                | "/gemma"
                | "/functiongemma"
                | "/scout"
        )
    }

    /// Handle `/survey [1..6 | gemma | lfm3 | lfm3-256k | bonsai | inkling | scout]`
    /// and model-tier aliases inside interactive REPL loops.
    pub(crate) async fn handle_survey_slash_command(
        &mut self,
        raw_input: &str,
        allow_boot_spawn: bool,
    ) -> Vec<String> {
        let tui_active = crate::output::is_tui_active();
        let ascii_chrome = crate::ui::style::is_ascii_mode();
        let mut lines: Vec<String> = Vec::new();
        let mut emit = |styled: String| {
            let styled = if ascii_chrome {
                crate::ui::style::ascii_sanitize_ui_chrome(&styled)
            } else {
                styled
            };
            let plain = crate::ui::components::tui_safe_text(&styled);
            if !tui_active {
                println!("{styled}");
            }
            lines.push(plain);
        };

        let trimmed = raw_input.trim();
        let (raw_cmd, rest) = trimmed
            .split_once(char::is_whitespace)
            .unwrap_or((trimmed, ""));
        let cmd_lower = raw_cmd.to_ascii_lowercase();
        let arg = rest.trim();

        let effective_sub: Option<String> = if !arg.is_empty() {
            Some(arg.to_string())
        } else {
            match cmd_lower.as_str() {
                "/q4" | "/rco" => Some("2".to_string()),
                "/lfm" | "/lfm3" => Some("lfm3".to_string()),
                "/bonsai" | "/27b" | "/ptq1" => Some("bonsai".to_string()),
                "/inkling" | "/inkling2" => Some("inkling".to_string()),
                "/gemma" | "/functiongemma" => Some("gemma_activate".to_string()),
                "/scout" => Some("6".to_string()),
                _ => None,
            }
        };

        let Some(sub_val) = effective_sub else {
            let guide = crate::boot::format_model_fit_survey_and_upgrade_guide(None);
            emit(guide);
            return lines;
        };

        let sub_lower = sub_val.to_ascii_lowercase();
        match sub_lower.as_str() {
            "1" | "basic" | "base" | "stay" | "gemma" | "270m" | "functiongemma"
            | "boot-assistant" | "gemma_activate" => {
                let guide = crate::boot::format_model_fit_survey_and_upgrade_guide(Some("1"));
                emit(guide);
                let on_stub = matches!(
                    crate::boot::model::active_boot_server_kind(),
                    Some(crate::engine::EngineKind::StubHarness)
                );
                let explicit_gemma_alias = sub_lower == "gemma_activate";
                if allow_boot_spawn && (on_stub || explicit_gemma_alias) {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade functiongemma-270m-it",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "2" | "q4" | "rco" | "lfm" | "lfm3" | "1gb" | "2gb" | "64k" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("2"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade lfm3-1.7b-gsq-1gb",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "128k" | "lfm3-128k" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("2"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade lfm3-1.7b-gsq-128k",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "3" | "256k" | "lfm3-256k" | "long" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("3"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade lfm3-1.7b-gsq-256k",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "slq" | "q6" | "lfm3-slq" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("slq"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade lfm3-1.7b-gsq-slq",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "4" | "bonsai" | "27b" | "8gb" | "ptq1" | "ternary-bonsai-2.5-27b-ptq1" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("4"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade ternary-bonsai-2.5-27b-ptq1",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "5"
            | "inkling"
            | "inkling2"
            | "largest"
            | "flagship"
            | "inkling-2-mini-gsq-rco-q2k-xl" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("5"),
                ));
                if allow_boot_spawn {
                    let sub_lines = self
                        .handle_endpoint_command_with_options(
                            "upgrade inkling-2-mini-gsq-rco-q2k-xl",
                            allow_boot_spawn,
                        )
                        .await;
                    lines.extend(sub_lines);
                }
            }
            "6" | "remote" | "lan" | "hf" | "scout" | "cloud" => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(
                    Some("6"),
                ));
                let sub_lines = self
                    .handle_endpoint_command_with_options("scout", allow_boot_spawn)
                    .await;
                lines.extend(sub_lines);
            }
            _ => {
                emit(crate::boot::format_model_fit_survey_and_upgrade_guide(None));
                emit(format!(
                    "ℹ️ Unknown survey option `{sub_val}`. Reply `/survey 1`..`/survey 6` (or `/upgrade gemma|lfm3|lfm3-256k|bonsai|inkling`)."
                ));
            }
        }
        lines
    }

    /// Handle `/endpoint [status|recover|scout|guide|upgrade]` inside interactive `selfware chat`.
    pub(crate) async fn handle_endpoint_command(&mut self, sub: &str) -> Vec<String> {
        self.handle_endpoint_command_with_options(sub, true).await
    }

    pub(crate) async fn handle_endpoint_command_with_options(
        &mut self,
        sub: &str,
        allow_boot_spawn: bool,
    ) -> Vec<String> {
        let tui_active = crate::output::is_tui_active();
        let ascii_chrome = crate::ui::style::is_ascii_mode();
        let mut lines: Vec<String> = Vec::new();
        let mut emit = |styled: String| {
            let styled = if ascii_chrome {
                crate::ui::style::ascii_sanitize_ui_chrome(&styled)
            } else {
                styled
            };
            let plain = crate::ui::components::tui_safe_text(&styled);
            if !tui_active {
                println!("{styled}");
            }
            lines.push(plain);
        };

        let trimmed = sub.trim();
        let sub_lower = trimmed.to_ascii_lowercase();

        match sub_lower.as_str() {
            "" | "status" => {
                let diag = crate::boot::env_doctor::diagnose_endpoint_live(
                    &self.config.endpoint,
                    Some(&self.config.model),
                    self.config.api_key.as_ref().map(|k| k.expose()),
                    false,
                    std::time::Duration::from_millis(1200),
                )
                .await;
                let boot_snap = crate::boot::model::snapshot_active_boot_server();
                let boot_port = boot_snap.port.unwrap_or(crate::boot::model::SERVER_PORT);
                let gemma_online = crate::boot::model::is_boot_server_healthy(boot_port).await;
                let srv_kind = boot_snap
                    .kind
                    .or_else(crate::boot::model::active_boot_server_kind);
                let kind_note = match srv_kind {
                    Some(crate::engine::EngineKind::StubHarness) => "non-neural offline stub",
                    Some(_) if gemma_online => "online (neural)",
                    _ if gemma_online => "online",
                    _ => "standby",
                };
                emit(format!(
                    "/endpoint: {} · model: {} · ctx: {} · probe: {} ({}) · local boot (:{boot_port}): {}",
                    crate::config::redact_endpoint(&self.config.endpoint),
                    self.config.model,
                    self.config.context_length,
                    diag.failure_class.as_str(),
                    diag.detail,
                    kind_note
                ));
                if diag.failure_class != crate::boot::env_doctor::EndpointFailureClass::Healthy {
                    if let Some(rem) = diag.remediation.as_deref() {
                        emit(format!("  Remediation: {rem}"));
                    }
                    emit(
                        "  Recovery: type `/endpoint recover`, `/endpoint guide`, or `/guide use lfm3` (or run `selfware guide --use lfm3 --yes` / `selfware boot --auto`)."
                            .to_string(),
                    );
                }
            }
            "recover" | "scout" | "gemma" | "find" | "auto" => {
                let diag = crate::boot::env_doctor::diagnose_endpoint_live(
                    &self.config.endpoint,
                    Some(&self.config.model),
                    self.config.api_key.as_ref().map(|k| k.expose()),
                    false,
                    std::time::Duration::from_millis(1200),
                )
                .await;
                emit(format!(
                    "🦊 Diagnosing configured endpoint `{}` (model `{}`): {} — {}",
                    crate::config::redact_endpoint(&self.config.endpoint),
                    self.config.model,
                    diag.failure_class.as_str(),
                    diag.detail
                ));
                if let Some(rem) = diag.remediation.as_deref() {
                    emit(format!("  Doctor advice: {rem}"));
                }
                emit(
                    "🦊 Scouting live endpoints with local FunctionGemma 270M recovery…"
                        .to_string(),
                );
                match self.scout_recovery_candidates(allow_boot_spawn).await {
                    Ok(report) => {
                        let can_prompt = !tui_active
                            && std::io::IsTerminal::is_terminal(&std::io::stdin())
                            && !self.config.yolo.unattended;
                        if can_prompt && !report.reachable.is_empty() {
                            let choice_res = {
                                let mut io = crate::boot::wizard::StdinIo;
                                self.prompt_recovery_choice_sync_io(&mut io, report, None)
                            };
                            match choice_res {
                                Ok(Some(answer)) => {
                                    match self
                                        .apply_staged_recovery_choice(
                                            &answer,
                                            "repl_endpoint_recover",
                                        )
                                        .await
                                    {
                                        Ok((decision, _)) => {
                                            for line in
                                                Self::format_approved_recovery_decision_lines(
                                                    &decision,
                                                )
                                            {
                                                println!("{line}");
                                                lines.push(line);
                                            }
                                        }
                                        Err(e) => {
                                            emit(format!("⚠️ Endpoint recovery failed: {e}"));
                                        }
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    emit(format!("⚠️ Endpoint recovery failed: {e}"));
                                }
                            }
                        } else {
                            let offer = self.stage_recovery_offer(report, None);
                            if offer.ordered_candidates.is_empty() && !offer.offline_available {
                                self.clear_pending_recovery_offer();
                                emit(
                                    "⚠️ Endpoint recovery found no live fallback endpoint."
                                        .to_string(),
                                );
                                emit(
                                    "  Provision local pure-Rust inference now with `/guide use lfm3` (or `/guide use gemma`), `/endpoint guide`, or exit and run `selfware guide --use lfm3 --yes` / `selfware boot --auto`."
                                        .to_string(),
                                );
                            } else {
                                for line in self.format_recovery_candidates_table(&offer).lines() {
                                    emit(line.to_string());
                                }
                                emit(format!(
                                    "  Approve a candidate explicitly with `/endpoint use <1..={}>`, `/endpoint offline`, or `/endpoint cancel`.",
                                    offer.ordered_candidates.len()
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        emit(format!("⚠️ Endpoint recovery failed: {e}"));
                        emit(
                            "  Provision local pure-Rust inference with `/guide use lfm3` (or `/guide use gemma`), `/endpoint guide`, or `selfware guide --use lfm3 --yes` / `selfware boot --auto`."
                                .to_string(),
                        );
                    }
                }
            }
            "use" | "select" | "approve" => {
                emit(
                    "Usage: `/endpoint use <rank>` (after `/endpoint recover`), `/endpoint offline`, or `/endpoint cancel`."
                        .to_string(),
                );
            }
            _ if sub_lower.starts_with("use ")
                || sub_lower.starts_with("select ")
                || sub_lower.starts_with("approve ") =>
            {
                let choice = trimmed
                    .split_once(char::is_whitespace)
                    .map(|(_, rest)| rest.trim())
                    .unwrap_or("");
                match self
                    .apply_staged_recovery_choice(choice, "repl_endpoint_use_approved")
                    .await
                {
                    Ok((
                        crate::agent::ApprovedRecoveryDecision::SwitchedToCandidate {
                            backend_change,
                            ..
                        },
                        interrupted_task,
                    )) => {
                        emit(format!("✅ {}", backend_change.banner_line()));
                        if let Some(task) = interrupted_task {
                            match self
                                .resume_or_continue_interrupted_task_after_provider_switch(&task)
                                .await
                            {
                                Ok(mode) => emit(format!("Resumed interrupted task ({mode:?}).")),
                                Err(e) => emit(format!("⚠️ Resumed task failed: {e}")),
                            }
                        }
                    }
                    Ok((
                        crate::agent::ApprovedRecoveryDecision::ActivatedOfflineFallback {
                            banner,
                            ..
                        },
                        interrupted_task,
                    )) => {
                        emit(banner);
                        if let Some(task) = interrupted_task {
                            match self
                                .resume_or_continue_interrupted_task_after_provider_switch(&task)
                                .await
                            {
                                Ok(mode) => emit(format!("Resumed interrupted task ({mode:?}).")),
                                Err(e) => emit(format!("⚠️ Resumed task failed: {e}")),
                            }
                        }
                    }
                    Ok((
                        crate::agent::ApprovedRecoveryDecision::VerificationFailed {
                            detail, ..
                        },
                        _,
                    )) => {
                        emit(format!("⚠️ {detail}"));
                    }
                    Ok((crate::agent::ApprovedRecoveryDecision::Cancelled, _)) => {
                        emit(
                            "Provider recovery cancelled; active configuration unchanged."
                                .to_string(),
                        );
                    }
                    Err(e) => emit(format!("⚠️ {e}")),
                }
            }
            "offline" => {
                let interrupted_task = self
                    .pending_recovery_offer()
                    .and_then(|o| o.interrupted_task.clone());
                self.clear_pending_recovery_offer();
                match self
                    .activate_offline_fallback_live_with_reason(
                        None,
                        false,
                        "repl_operator_approved_offline_fallback",
                        interrupted_task.as_deref(),
                    )
                    .await
                {
                    Ok(banner) => {
                        emit(banner);
                        if let Some(task) = interrupted_task {
                            if let Err(e) = self
                                .resume_or_continue_interrupted_task_after_provider_switch(&task)
                                .await
                            {
                                emit(format!("⚠️ Resumed task failed: {e}"));
                            }
                        }
                    }
                    Err(e) => emit(format!("⚠️ Offline neural fallback unavailable: {e}")),
                }
            }
            "cancel" => {
                self.clear_pending_recovery_offer();
                emit(
                    "Cleared staged provider recovery candidates; active configuration unchanged."
                        .to_string(),
                );
            }
            "guide" => {
                let active = self.config.model.clone();
                let catalog_text =
                    crate::cli::guide_cmd::guide_slash_text("models", Some(&active)).await;
                for line in catalog_text.lines() {
                    emit(line.to_string());
                }
                emit(
                    "Recovery actions: `/guide use lfm3` · `/guide use gemma` · `/endpoint recover` · CLI `selfware guide --use lfm3 --yes` / `selfware boot --auto`"
                        .to_string(),
                );
            }
            _ if sub_lower.starts_with("guide ") => {
                let guide_sub = trimmed.get("guide ".len()..).map(str::trim).unwrap_or("");
                if let Some(slug_arg) = crate::cli::guide_cmd::parse_guide_use_subcommand(guide_sub)
                {
                    emit(format!("🦊 Activating `{slug_arg}` via pure-Rust engine…"));
                    match crate::cli::guide_cmd::guide_use_model_for_agent(self, &slug_arg).await {
                        Ok((_, summary)) => emit(summary),
                        Err(e) => emit(format!("⚠️ {e}")),
                    }
                } else {
                    let active = self.config.model.clone();
                    let text =
                        crate::cli::guide_cmd::guide_slash_text(guide_sub, Some(&active)).await;
                    for line in text.lines() {
                        emit(line.to_string());
                    }
                }
            }
            "upgrade" => {
                let hw = crate::engine::probe_hardware();
                let rec = hw.recommended_cohort_model_id();
                emit(format!(
                    "Usage: `/endpoint upgrade <gemma|lfm3|lfm3-256k|slq|bonsai|inkling>` — recommended for this host ({:.1} GiB RAM, {}): `{rec}`",
                    hw.ram_total_mb as f64 / 1024.0,
                    hw.preferred_backend().as_str()
                ));
            }
            _ if sub_lower.starts_with("upgrade ") => {
                let raw_arg = trimmed.get("upgrade ".len()..).map(str::trim).unwrap_or("");
                let mut clean_superseded = false;
                let mut target_parts: Vec<&str> = Vec::new();
                for tok in raw_arg.split_whitespace() {
                    if matches!(tok, "--clean-old" | "--cleanup" | "--cleanup-superseded") {
                        clean_superseded = true;
                    } else {
                        target_parts.push(tok);
                    }
                }
                let target_joined = target_parts.join(" ");
                let target_opt = (!target_joined.is_empty()).then_some(target_joined.as_str());
                emit(format!(
                    "🦊 Running atomic model upgrade ({}) with SHA-256 & tool-call canary…",
                    target_opt.unwrap_or("auto")
                ));
                match crate::boot::upgrade::upgrade_agent_endpoint(
                    self,
                    target_opt,
                    clean_superseded,
                )
                .await
                {
                    Ok(outcome) if outcome.ok => {
                        emit(crate::boot::upgrade::format_endpoint_upgrade_success(
                            &outcome,
                        ));
                    }
                    Ok(outcome) => emit(crate::boot::upgrade::format_endpoint_upgrade_failure(
                        &outcome,
                    )),
                    Err(e) => emit(format!("⚠️ Model upgrade failed: {e:#}")),
                }
            }
            _ if trimmed.starts_with("http://") || trimmed.starts_with("https://") => {
                if crate::boot::chat::url_has_embedded_credentials(trimmed) {
                    emit(
                        "⚠️ Refused endpoint URL with embedded credentials; set `SELFWARE_API_KEY` instead."
                            .to_string(),
                    );
                    return lines;
                }
                if crate::safety::functiongemma_guardrail::check_ssrf_metadata_url(trimmed)
                    .is_some()
                {
                    emit(
                        "⚠️ Refused link-local, metadata, or zone-ID SSRF endpoint URL."
                            .to_string(),
                    );
                    return lines;
                }
                let expected_model = self.config.model.clone();
                let probed = crate::boot::endpoint_scout::probe_openai_endpoint(
                    trimmed,
                    "User Endpoint",
                    None,
                    Some(&expected_model),
                    Some(self.config.context_length),
                    None,
                    std::time::Duration::from_millis(3000),
                )
                .await;
                let chosen = match probed {
                    Some(chosen) => chosen,
                    None => {
                        if let Some(other) = crate::boot::endpoint_scout::probe_openai_endpoint(
                            trimmed,
                            "User Endpoint",
                            None,
                            None,
                            None,
                            None,
                            std::time::Duration::from_millis(1500),
                        )
                        .await
                        {
                            if crate::boot::endpoint_scout::boot_model_ids_agree(
                                &other.model,
                                &expected_model,
                            ) {
                                other
                            } else {
                                emit(format!(
                                    "⚠️ Refused `/endpoint` switch to `{}`: `/models` served `{}` instead of `{}` (active endpoint `{}` unchanged).",
                                    crate::config::redact_endpoint(trimmed),
                                    other.model,
                                    expected_model,
                                    crate::config::redact_endpoint(&self.config.endpoint),
                                ));
                                return lines;
                            }
                        } else {
                            emit(format!(
                                "⚠️ Refused `/endpoint` switch to `{}`: `/models` probe did not verify a live OpenAI-compatible endpoint serving `{}` (active endpoint `{}` unchanged).",
                                crate::config::redact_endpoint(trimmed),
                                expected_model,
                                crate::config::redact_endpoint(&self.config.endpoint),
                            ));
                            return lines;
                        }
                    }
                };
                if !crate::boot::endpoint_scout::boot_model_ids_agree(
                    &chosen.model,
                    &expected_model,
                ) {
                    emit(format!(
                        "⚠️ Refused `/endpoint` switch to `{}`: `/models` served `{}` instead of `{}` (active endpoint `{}` unchanged).",
                        crate::config::redact_endpoint(trimmed),
                        chosen.model,
                        expected_model,
                        crate::config::redact_endpoint(&self.config.endpoint),
                    ));
                    return lines;
                }
                let ctx_display = chosen
                    .context_length
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "unknown".to_string());
                match self.apply_scouted_endpoint(&chosen) {
                    Ok(()) => emit(format!(
                        "/endpoint: switched to {} (model `{}`, ctx {ctx_display}, probe_verified=true)",
                        crate::config::redact_endpoint(&self.config.endpoint),
                        self.config.model
                    )),
                    Err(e) => emit(format!("⚠️ Failed to switch endpoint: {e}")),
                }
            }
            _ => {
                emit(
                    "Usage: /endpoint [status | recover | guide | upgrade <model> | <http(s)://url>]"
                        .to_string(),
                );
            }
        }

        lines
    }

    /// Unified interactive dispatcher for operational control-plane (`M3B`),
    /// live folder `/access` (`ML-01` / `ML-09`), and `/taint` (`ML-04`) slash commands.
    pub async fn dispatch_ops_or_security_slash(
        &mut self,
        input: &str,
        interactive_foreground: bool,
    ) -> Option<String> {
        let trimmed = input.trim();
        if trimmed == "/agents" || trimmed.starts_with("/agents ") {
            return Some(
                ops_panel::handle_agents_slash(Some(&self.run_supervisor()), trimmed).await,
            );
        }
        if trimmed == "/ps" || trimmed.starts_with("/ps ") {
            return Some(ops_panel::handle_ps_slash(None, trimmed).await);
        }
        if trimmed == "/resources" || trimmed.starts_with("/resources ") {
            let ws_root = self.tools.workspace_root().path();
            return Some(
                ops_panel::handle_resources_slash(
                    Some(crate::resources::ResourceRegistry::global()),
                    &ws_root,
                    trimmed,
                )
                .await,
            );
        }
        if trimmed == "/schedule" || trimmed.starts_with("/schedule ") {
            let ws_root = self.tools.workspace_root().path();
            let rest = trimmed
                .strip_prefix("/schedule")
                .map(str::trim)
                .unwrap_or("");
            let is_live_run_due = rest.starts_with("run-due") && !rest.contains("--dry-run");
            let candidate_store = if is_live_run_due {
                resolve_schedule_slash_store_path(rest, &ws_root)
            } else {
                None
            };
            let before_state = candidate_store.as_ref().and_then(|p| {
                let pre =
                    crate::session::device_journal::FileBytesPreImage::capture_before(p).ok()?;
                let raw = std::fs::read(p).ok();
                Some((p.clone(), pre, raw))
            });
            let rendered =
                ops_panel::handle_schedule_slash(&ws_root, &self.config.safety, trimmed).await;
            if let Some((store_path, mut pre, before_bytes)) = before_state {
                if std::fs::read(&store_path).ok() != before_bytes && pre.seal_after().is_ok() {
                    self.record_device_transaction(
                        trimmed.to_string(),
                        crate::session::device_journal::DevicePreImage::ScheduleStore(pre),
                    );
                }
            }
            return Some(rendered);
        }
        if trimmed == "/models" || trimmed.starts_with("/models ") {
            return Some(ops_panel::handle_models_slash(
                &self.config.model,
                &self.config.endpoint,
                trimmed,
            ));
        }
        if trimmed == "/access" || trimmed.starts_with("/access ") {
            let rest = trimmed.strip_prefix("/access").map(str::trim).unwrap_or("");
            return Some(self.handle_access_slash(rest));
        }
        if trimmed == "/taint" || trimmed.starts_with("/taint ") {
            let rest = trimmed.strip_prefix("/taint").map(str::trim).unwrap_or("");
            return Some(self.handle_taint_slash(rest, interactive_foreground));
        }
        if trimmed == "/project" || trimmed.starts_with("/project ") {
            let ws_root = self.tools.workspace_root().path();
            return Some(ops_panel::handle_project_slash_persisted(
                &ws_root,
                &self.config.phi.policy,
                trimmed,
            ));
        }
        if trimmed == "/phi" || trimmed.starts_with("/phi ") {
            let ws_root = self.tools.workspace_root().path();
            let mut tracker =
                crate::phi::project_tracker::ProjectTracker::load_for_workspace(&ws_root)
                    .unwrap_or_default();
            let before = tracker.clone();
            let rendered = ops_panel::handle_phi_slash(
                &mut self.config.phi.policy,
                &mut tracker,
                &ws_root,
                trimmed,
            );
            if tracker != before {
                if let Err(err) = tracker.save_for_workspace(&ws_root) {
                    return Some(format!(
                        "{rendered}\nWarning: failed to persist .selfware/phi_projects.json: {err}"
                    ));
                }
            }
            return Some(rendered);
        }
        if trimmed == "/tour"
            || trimmed.starts_with("/tour ")
            || trimmed == "/walkthrough"
            || trimmed.starts_with("/walkthrough ")
        {
            let arg = trimmed
                .strip_prefix("/tour")
                .or_else(|| trimmed.strip_prefix("/walkthrough"))
                .map(str::trim)
                .unwrap_or("");
            let step = arg.parse::<usize>().ok();
            let ws_root = self.tools.workspace_root().path();
            return Some(crate::cli::tour_cmd::format_walkthrough_text(
                step, &ws_root,
            ));
        }
        None
    }

    /// Execute `/access [status | check [path] | allow <dir> | revoke <dir>]` live in-session,
    /// snapshotting `DevicePreImage::AccessState` into `self.device_journal` for causal `/undo`+`/redo`.
    pub fn handle_access_slash(&mut self, args: &str) -> String {
        use std::path::{Component, Path, PathBuf};

        let trimmed = args.trim();
        let (verb, rest) = match trimmed.find(char::is_whitespace) {
            Some(idx) => (&trimmed[..idx], trimmed[idx..].trim()),
            None => (trimmed, ""),
        };
        let verb_lower = verb.to_ascii_lowercase();

        match verb_lower.as_str() {
            "" | "status" | "list" => {
                let ws_root = self.tools.workspace_root().path();
                format!(
                    "🔐 Session Access Status\n  workspace:      {}\n  allowed_paths:  {:?}\n  denied_paths:   {} configured (+ built-in defaults)\n  taint_airlock:  {}\n  undo_journal:   {} undoable / {} redoable device tx\n  usage:          /access [status | check <path> | allow <dir> | revoke <dir>]",
                    ws_root.display(),
                    self.config.safety.allowed_paths,
                    self.config.safety.denied_paths.len(),
                    if self.effective_session_taint().is_tainted() {
                        "TAINTED"
                    } else {
                        "CLEAN"
                    },
                    self.device_journal.len(),
                    self.device_journal.redo_len(),
                )
            }
            "help" | "--help" | "-h" => [
                "Usage: /access [status | check [path] | allow <dir> | revoke <dir>]",
                "  /access status       — inspect live session allowed_paths, taint airlock, and undo journal",
                "  /access check <path> — test whether <path> is permitted under active safety policy",
                "  /access allow <dir>  — validate & grant <dir>/** live in-session (reversible via /undo)",
                "  /access revoke <dir> — revoke <dir>/** live in-session (reversible via /undo)",
            ]
            .join("\n"),
            "check" => {
                let target = strip_matching_quotes(rest);
                if target.is_empty() {
                    return self.handle_access_slash("status");
                }
                let call = crate::api::types::ToolCall {
                    id: "access_slash_check".to_string(),
                    call_type: "function".to_string(),
                    function: crate::api::types::ToolFunction {
                        name: "file_read".to_string(),
                        arguments: serde_json::json!({ "path": target }).to_string(),
                    },
                };
                match self.safety.check_tool_call(&call) {
                    Ok(()) => format!(
                        "✓ Access allowed for `{target}` under active session safety policy."
                    ),
                    Err(err) => format!("✗ Access denied for `{target}`: {err}"),
                }
            }
            "allow" | "add" => {
                let raw_dir = strip_matching_quotes(rest);
                if raw_dir.is_empty() {
                    return "Usage: /access allow <dir>".to_string();
                }
                if let Some(reason) =
                    crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(raw_dir)
                {
                    return format!("✗ Refused `/access allow {raw_dir}`: {reason}.");
                }
                let base_str = raw_dir
                    .trim_end_matches("/**")
                    .trim_end_matches("/*")
                    .trim_end_matches(['/', '\\']);
                if base_str.is_empty()
                    || matches!(base_str, "~" | "." | "..")
                    || base_str.contains(['*', '?', '['])
                {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: specify a concrete directory path without wildcards."
                    );
                }
                if Path::new(base_str).components().any(|c| match c {
                    Component::Normal(name) => {
                        crate::safety::source_context::is_private_discovery_dir_name(name)
                    }
                    Component::ParentDir => true,
                    _ => false,
                }) {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: private discovery/VCS state or traversal path cannot be allowlisted."
                    );
                }

                let ws_root = self.tools.workspace_root().path();
                let candidate: PathBuf = if let Some(rel_home) = base_str.strip_prefix("~/") {
                    let Some(home) = dirs::home_dir() else {
                        return "✗ Refused `/access allow`: home directory unavailable.".to_string();
                    };
                    home.join(rel_home)
                } else {
                    let p = Path::new(base_str);
                    if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        ws_root.join(p)
                    }
                };

                let meta = match std::fs::symlink_metadata(&candidate) {
                    Ok(m) => m,
                    Err(e) => {
                        return format!(
                            "✗ Refused `/access allow {raw_dir}`: directory does not exist ({e})."
                        )
                    }
                };
                if meta.file_type().is_symlink() {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: target is a symlink; pass the real directory path."
                    );
                }
                if !meta.file_type().is_dir() {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: target is not a directory."
                    );
                }
                for anc in candidate.ancestors().skip(1) {
                    if matches!(
                        anc.to_str(),
                        Some("" | "/" | "/var" | "/tmp" | "/etc")
                    ) {
                        continue;
                    }
                    if std::fs::symlink_metadata(anc).is_ok_and(|m| m.file_type().is_symlink()) {
                        return format!(
                            "✗ Refused `/access allow {raw_dir}`: ancestor `{}` is a symlink.",
                            anc.display()
                        );
                    }
                }

                let canon = match std::fs::canonicalize(&candidate) {
                    Ok(c) => c,
                    Err(e) => {
                        return format!(
                            "✗ Refused `/access allow {raw_dir}`: canonicalize failed ({e})."
                        )
                    }
                };
                if canon.components().any(|c| {
                    matches!(c, Component::Normal(name) if crate::safety::source_context::is_private_discovery_dir_name(name))
                }) {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: canonical path `{}` enters private discovery/VCS state.",
                        canon.display()
                    );
                }
                if dirs::home_dir()
                    .and_then(|h| std::fs::canonicalize(h).ok())
                    .as_ref()
                    == Some(&canon)
                {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}`: home root cannot be allowlisted."
                    );
                }

                let canon_fwd = canon.to_string_lossy().replace('\\', "/");
                if let Some(reason) =
                    crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(
                        &canon_fwd,
                    )
                {
                    return format!(
                        "✗ Refused `/access allow {raw_dir}` (resolves to `{canon_fwd}`): {reason}."
                    );
                }
                let effective_denied = crate::config::safety::union_with_default_denied_paths(
                    self.config.safety.denied_paths.clone(),
                );
                let probe_child = format!("{}/probe", canon_fwd.trim_end_matches('/'));
                for pat in &effective_denied {
                    if let Ok(compiled) = glob::Pattern::new(&crate::safety::checker::to_glob_form(pat))
                    {
                        if compiled.matches_with(
                            &canon_fwd,
                            crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS,
                        ) || compiled.matches_with(
                            &probe_child,
                            crate::safety::checker::DENIED_GLOB_MATCH_OPTIONS,
                        ) {
                            return format!(
                                "✗ Refused `/access allow {raw_dir}`: matches denied path pattern `{pat}`."
                            );
                        }
                    }
                }

                let entry = format!("{}/**", canon_fwd.trim_end_matches('/'));
                if self.config.safety.allowed_paths.iter().any(|p| p == &entry) {
                    return format!("ℹ `{entry}` is already allowed in this session.");
                }

                let safety_before = self.config.safety.clone();
                let mut new_safety = safety_before.clone();
                new_safety.allowed_paths.push(entry.clone());
                let seq = self.record_device_transaction(
                    format!("/access allow {entry}"),
                    crate::session::device_journal::DevicePreImage::AccessState {
                        safety_before,
                        config_file: None,
                        trust_file: None,
                        modes_before: Vec::new(),
                    },
                );
                self.reload_safety_config(new_safety);
                format!(
                    "✓ Allowed `{entry}` live in-session (undo_seq #{seq}; use `/undo` to revert)."
                )
            }
            "revoke" | "remove" | "deny" => {
                let raw_dir = strip_matching_quotes(rest);
                if raw_dir.is_empty() {
                    return "Usage: /access revoke <dir>".to_string();
                }
                let raw_fwd = raw_dir.replace('\\', "/");
                let base_fwd = raw_fwd
                    .trim_end_matches("/**")
                    .trim_end_matches("/*")
                    .trim_end_matches('/')
                    .to_string();
                let mut targets = vec![raw_fwd.clone()];
                if !base_fwd.is_empty() {
                    targets.push(base_fwd.clone());
                    targets.push(format!("{base_fwd}/**"));
                    let ws_root = self.tools.workspace_root().path();
                    let p = Path::new(&base_fwd);
                    let joined = if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        ws_root.join(p)
                    };
                    let joined_fwd = joined.to_string_lossy().replace('\\', "/");
                    targets.push(format!("{}/**", joined_fwd.trim_end_matches('/')));
                    if let Ok(canon) = std::fs::canonicalize(&joined) {
                        let cf = canon.to_string_lossy().replace('\\', "/");
                        targets.push(cf.clone());
                        targets.push(format!("{}/**", cf.trim_end_matches('/')));
                    }
                }

                let safety_before = self.config.safety.clone();
                let mut new_safety = safety_before.clone();
                let before_len = new_safety.allowed_paths.len();
                new_safety
                    .allowed_paths
                    .retain(|entry| !targets.iter().any(|t| t == entry));
                let removed = before_len.saturating_sub(new_safety.allowed_paths.len());
                if removed == 0 {
                    return format!(
                        "ℹ No matching entry for `{raw_dir}` in active session `allowed_paths` ({:?}).",
                        self.config.safety.allowed_paths
                    );
                }
                let seq = self.record_device_transaction(
                    format!("/access revoke {raw_dir}"),
                    crate::session::device_journal::DevicePreImage::AccessState {
                        safety_before,
                        config_file: None,
                        trust_file: None,
                        modes_before: Vec::new(),
                    },
                );
                self.reload_safety_config(new_safety);
                format!(
                    "✓ Revoked {removed} allowlist entry/entries for `{raw_dir}` live in-session (undo_seq #{seq}; use `/undo` to restore)."
                )
            }
            _ => "Usage: /access [status | check [path] | allow <dir> | revoke <dir>]".to_string(),
        }
    }

    /// Inspect or explicitly declassify session taint (`/taint [status | clear]`).
    /// Declassification is restricted to genuine foreground interactive user input.
    pub fn handle_taint_slash(&mut self, args: &str, interactive_foreground: bool) -> String {
        let sub = args.trim().to_ascii_lowercase();
        match sub.as_str() {
            "" | "status" | "inspect" => {
                let taint = self.effective_session_taint();
                if !taint.is_tainted() {
                    "🛡 Taint Airlock: CLEAN (no untrusted external or outside-workspace data ingested).".to_string()
                } else {
                    format!(
                        "🛡 Taint Airlock: TAINTED\n  untrusted_external_ingested:        {}\n  personal_outside_workspace_ingested: {}\n  provenance ({}):                     {}\n  remediation:                        Run `/taint clear` in interactive chat after verifying context is safe.",
                        taint.untrusted_external_ingested,
                        taint.personal_outside_workspace_ingested,
                        taint.provenance.len(),
                        taint.provenance.join(", "),
                    )
                }
            }
            "clear" | "declassify" | "reset" => {
                if !interactive_foreground
                    || self.supervised_background
                    || self.subagent_depth > 0
                    || crate::supervision::run_supervisor::is_in_supervised_subagent_scope()
                    || matches!(
                        self.config.execution_mode,
                        crate::config::ExecutionMode::Daemon
                    )
                {
                    return "✗ Refused `/taint clear`: declassification requires a genuine foreground interactive user command.".to_string();
                }
                if self.run_supervisor.active_running_count() == 0
                    && !self.effective_session_taint().is_tainted()
                {
                    return "ℹ Taint Airlock is already clean.".to_string();
                }
                match self.declassify_session_taint_by_interactive_user() {
                    Ok(origins) => format!(
                        "✓ Declassified session taint ({origins} provenance origin(s) cleared by interactive user)."
                    ),
                    Err(err) => format!(
                        "✗ Failed to declassify session taint (taint remains active): {err}"
                    ),
                }
            }
            _ => "Usage: /taint [status | clear]".to_string(),
        }
    }
}

fn strip_matching_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    }
}

fn resolve_schedule_slash_store_path(
    rest: &str,
    ws_root: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let mut parts = rest.split_whitespace();
    while let Some(tok) = parts.next() {
        if tok == "--store" {
            if let Some(p) = parts.next() {
                let pb = std::path::PathBuf::from(strip_matching_quotes(p));
                return Some(if pb.is_absolute() {
                    pb
                } else {
                    ws_root.join(pb)
                });
            }
        } else if let Some(val) = tok.strip_prefix("--store=") {
            let pb = std::path::PathBuf::from(strip_matching_quotes(val));
            return Some(if pb.is_absolute() {
                pb
            } else {
                ws_root.join(pb)
            });
        }
    }
    dirs::home_dir().map(|h| h.join(".selfware").join("schedules.json"))
}

#[cfg(test)]
#[path = "../../../tests/unit/agent/interactive/interactive_test.rs"]
mod tests;

#[cfg(test)]
mod endpoint_slash_tests {
    use super::*;

    #[tokio::test]
    async fn interactive_endpoint_slash_command_is_listed_in_help_and_handles_status_recover_and_guide(
    ) {
        let help_rows = helpers::repl_help_rows().join("\n");
        assert!(
            help_rows.contains("/endpoint"),
            "REPL /help must list /endpoint: {help_rows}"
        );
        assert!(
            help_rows.contains("/survey"),
            "REPL /help must list /survey: {help_rows}"
        );
        assert!(
            help_rows.contains("/upgrade"),
            "REPL /help must list /upgrade: {help_rows}"
        );
        assert!(crate::input::command_registry::is_known_command("/survey"));
        assert!(crate::input::command_registry::is_known_command(
            "/survey 1"
        ));
        assert!(crate::input::command_registry::is_known_command(
            "/upgrade lfm3"
        ));
        assert!(Agent::is_repl_survey_slash_input("/survey"));
        assert!(Agent::is_repl_survey_slash_input("/survey 1"));
        assert!(Agent::is_repl_survey_slash_input("/survey 6"));
        assert!(Agent::is_repl_survey_slash_input("/lfm3"));
        assert!(!Agent::is_repl_survey_slash_input("/tmp/survey"));

        let cfg = crate::config::Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: "boot-assistant".to_string(),
            ..Default::default()
        };
        let mut agent = Agent::new(cfg).await.expect("construct test agent");

        let status_lines = agent
            .handle_endpoint_command_with_options("status", false)
            .await
            .join("\n");
        assert!(status_lines.contains("/endpoint:"), "{status_lines}");
        assert!(status_lines.contains("/endpoint recover"), "{status_lines}");

        let recover_lines = agent
            .handle_endpoint_command_with_options("recover", false)
            .await
            .join("\n");
        assert!(
            recover_lines.contains("Diagnosing configured endpoint"),
            "{recover_lines}"
        );
        assert!(
            recover_lines.contains("FunctionGemma")
                || recover_lines.contains("selfware guide")
                || recover_lines.contains("Recovered")
                || recover_lines.contains("✅"),
            "{recover_lines}"
        );

        let guide_lines = agent
            .handle_endpoint_command_with_options("guide", false)
            .await
            .join("\n");
        let survey_overview = agent
            .handle_survey_slash_command("/survey", false)
            .await
            .join("\n");
        assert!(
            survey_overview.contains("Quick Survey") || survey_overview.contains("Option 1"),
            "{survey_overview}"
        );
        let survey_opt1 = agent
            .handle_survey_slash_command("/survey 1", false)
            .await
            .join("\n");
        assert!(
            survey_opt1.contains("Option 1") || survey_opt1.contains("functiongemma"),
            "{survey_opt1}"
        );
        assert!(guide_lines.contains("Recovery actions:"), "{guide_lines}");
        assert!(guide_lines.contains("/guide use lfm3"), "{guide_lines}");
    }

    #[tokio::test]
    async fn interactive_endpoint_url_refuses_unverified_switch_when_probe_returns_none() {
        let mut cfg = crate::config::Config {
            endpoint: "https://llm.selfware.design/v1".to_string(),
            model: "deepseek-v4.1-flash".to_string(),
            context_length: 131_072,
            ..Default::default()
        };
        cfg.max_tokens = 8_192;
        let mut agent = Agent::new(cfg).await.expect("construct test agent");

        let out = agent
            .handle_endpoint_command_with_options("http://127.0.0.1:9/v1", false)
            .await
            .join("\n");
        assert!(
            out.contains("Refused `/endpoint` switch") && out.contains("unchanged"),
            "failed `/models` probe must refuse endpoint switch instead of fabricating ScoutedEndpoint: {out}"
        );
        assert_eq!(agent.config().endpoint, "https://llm.selfware.design/v1");
        assert_eq!(agent.config().model, "deepseek-v4.1-flash");
        assert_eq!(agent.config().context_length, 131_072);

        assert!(crate::boot::endpoint_scout::boot_model_ids_agree(
            "boot-assistant",
            "functiongemma-270m-it"
        ));
        assert!(!crate::boot::endpoint_scout::boot_model_ids_agree(
            "other-fallback-model",
            "lfm3-1.7b-gsq-1gb"
        ));

        // Live server serving an unrelated model (`other-unrelated-model`) MUST also be refused by
        // `/endpoint <url>` without overwriting `agent.config().model` or `agent.config().endpoint`.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let port = listener.local_addr().expect("local addr").port();
        let srv = tokio::spawn(async move {
            for _ in 0..6 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let body = if req.starts_with("GET /health") {
                    r#"{"status":"ok","slots_idle":1,"model":"other-unrelated-model"}"#
                } else {
                    r#"{"object":"list","data":[{"id":"other-unrelated-model","owned_by":"llamacpp","max_model_len":65536}]}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });
        let unrelated_url = format!("http://127.0.0.1:{port}/v1");
        let mismatch_out = agent
            .handle_endpoint_command_with_options(&unrelated_url, false)
            .await
            .join("\n");
        srv.abort();
        assert!(
            mismatch_out.contains("Refused `/endpoint` switch")
                && mismatch_out.contains("unchanged"),
            "disagreeing catalog on `/endpoint <url>` must be refused: {mismatch_out}"
        );
        assert_eq!(agent.config().endpoint, "https://llm.selfware.design/v1");
        assert_eq!(agent.config().model, "deepseek-v4.1-flash");
        assert_eq!(agent.config().context_length, 131_072);
    }
}

#[cfg(test)]
mod ops_access_taint_tests {
    use super::*;

    struct ResetGlobalSafetyGuard;
    impl Drop for ResetGlobalSafetyGuard {
        fn drop(&mut self) {
            crate::tools::file::reset_safety_config_for_tests();
        }
    }

    #[tokio::test]
    async fn access_allow_revoke_and_causal_undo_redo_interleave_with_file_edits_and_model_switch()
    {
        let _reset_safety = ResetGlobalSafetyGuard;
        let ws = tempfile::tempdir().expect("ws");
        let extra = tempfile::tempdir().expect("extra");
        let extra_canon = std::fs::canonicalize(extra.path()).expect("canon extra");
        let extra_file = extra_canon.join("notes.txt");
        std::fs::write(&extra_file, "outside ok\n").unwrap();

        let mut cfg = crate::config::Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: "boot-assistant".to_string(),
            ..Default::default()
        };
        let ws_canon = std::fs::canonicalize(ws.path()).expect("canon ws");
        cfg.safety.allowed_paths = vec![format!("{}/**", ws_canon.to_string_lossy())];
        let mut agent = Agent::new(cfg).await.expect("agent");

        // Reject forbidden / private / symlink allow targets
        for bad in ["~", "~/**", "/", ".claude"] {
            let out = agent.handle_access_slash(&format!("allow {bad}"));
            assert!(out.contains("Refused"), "expected refusal for {bad}: {out}");
        }
        #[cfg(unix)]
        {
            let link_path = ws_canon.join("sym_extra");
            std::os::unix::fs::symlink(&extra_canon, &link_path).unwrap();
            let sym_out = agent.handle_access_slash(&format!("allow {}", link_path.display()));
            assert!(
                sym_out.contains("Refused"),
                "symlink must be refused: {sym_out}"
            );
        }

        // Before `/access allow`, check denies `extra_file`
        let denied = agent.handle_access_slash(&format!("check {}", extra_file.display()));
        assert!(denied.contains("Access denied"), "{denied}");

        // Action 1 (Edit #1): edit file_a in workspace
        let file_a = ws_canon.join("a.rs");
        std::fs::write(&file_a, "v0\n").unwrap();
        agent
            .edit_history
            .create_checkpoint(crate::session::edit_history::EditAction::FileEdit {
                path: file_a.clone(),
                tool: "file_edit".to_string(),
            });
        agent
            .edit_history
            .add_file_to_current(crate::session::edit_history::FileSnapshot::new(
                file_a.clone(),
                "v0\n".to_string(),
            ));
        std::fs::write(&file_a, "v1\n").unwrap();

        // Action 2 (Device #1): `/access allow <extra>`
        let allow_out = agent.handle_access_slash(&format!("allow {}", extra_canon.display()));
        assert!(allow_out.contains("Allowed"), "{allow_out}");
        let allowed = agent.handle_access_slash(&format!("check {}", extra_file.display()));
        assert!(allowed.contains("Access allowed"), "{allowed}");

        // Action 3 (Edit #2): edit file_a v1 -> v2
        agent
            .edit_history
            .create_checkpoint(crate::session::edit_history::EditAction::FileEdit {
                path: file_a.clone(),
                tool: "file_edit".to_string(),
            });
        agent
            .edit_history
            .add_file_to_current(crate::session::edit_history::FileSnapshot::new(
                file_a.clone(),
                "v1\n".to_string(),
            ));
        std::fs::write(&file_a, "v2\n").unwrap();

        // Action 4 (Device #2): model switch
        agent.switch_model("qwen3-coder").unwrap();
        assert_eq!(agent.model(), "qwen3-coder");

        // Causal Undo 4 -> 3 -> 2 -> 1
        let u4 = agent.undo_last_edit().await;
        assert!(
            u4.contains("Undone") && agent.model() == "boot-assistant",
            "{u4}"
        );
        assert_eq!(std::fs::read_to_string(&file_a).unwrap(), "v2\n");

        let u3 = agent.undo_last_edit().await;
        assert!(u3.contains("Undone"), "{u3}");
        assert_eq!(std::fs::read_to_string(&file_a).unwrap(), "v1\n");
        assert!(agent
            .handle_access_slash(&format!("check {}", extra_file.display()))
            .contains("Access allowed"));

        let u2 = agent.undo_last_edit().await;
        assert!(u2.contains("Undone"), "{u2}");
        assert!(agent
            .handle_access_slash(&format!("check {}", extra_file.display()))
            .contains("Access denied"));

        let u1 = agent.undo_last_edit().await;
        assert!(u1.contains("Undone"), "{u1}");
        assert_eq!(std::fs::read_to_string(&file_a).unwrap(), "v0\n");

        // Causal Redo 1 -> 2 -> 3 -> 4
        let r1 = agent.redo_last_edit().await;
        assert!(r1.contains("Reapplied") && std::fs::read_to_string(&file_a).unwrap() == "v1\n");
        let r2 = agent.redo_last_edit().await;
        assert!(r2.contains("Reapplied"));
        assert!(agent
            .handle_access_slash(&format!("check {}", extra_file.display()))
            .contains("Access allowed"));
        let r3 = agent.redo_last_edit().await;
        assert!(r3.contains("Reapplied") && std::fs::read_to_string(&file_a).unwrap() == "v2\n");
        let r4 = agent.redo_last_edit().await;
        assert!(r4.contains("Reapplied") && agent.model() == "qwen3-coder");
    }

    #[tokio::test]
    async fn ops_panel_and_taint_slash_dispatch_enforce_foreground_declassification() {
        let cfg = crate::config::Config {
            endpoint: "http://127.0.0.1:9/v1".to_string(),
            model: "boot-assistant".to_string(),
            ..Default::default()
        };
        let mut agent = Agent::new(cfg).await.expect("agent");

        for cmd in [
            "/agents",
            "/ps",
            "/models",
            "/access status",
            "/taint",
            "/project status",
            "/phi policy show",
        ] {
            let out = agent
                .dispatch_ops_or_security_slash(cmd, true)
                .await
                .expect("handled");
            assert!(!out.trim().is_empty(), "{cmd} returned empty");
        }

        let updated_policy = agent
            .dispatch_ops_or_security_slash("/phi policy set focus_mode=deep_work timebox=45", true)
            .await
            .expect("phi policy set handled");
        assert!(updated_policy.contains("focus_mode=deep_work"));
        assert_eq!(
            agent.config.phi.policy.focus_mode,
            crate::phi::project_policy::PhiFocusMode::DeepWork
        );

        agent.session_taint.mark(
            crate::safety::taint_airlock::TaintKind::UntrustedExternalIngested,
            "https://untrusted.example/payload",
        );
        assert!(agent.session_taint.is_tainted());

        // Background/non-foreground declassification must be refused
        let refused = agent.handle_taint_slash("clear", false);
        assert!(refused.contains("Refused") && agent.session_taint.is_tainted());

        // Foreground interactive user declassification succeeds
        let cleared = agent.handle_taint_slash("clear", true);
        assert!(cleared.contains("Declassified") && !agent.session_taint.is_tainted());
    }

    #[tokio::test]
    async fn resume_completion_line_reports_caveat_instead_of_clean_task_finished() {
        use crate::agent::failure_mode::{
            FailureKind, FailureMode, VERIFICATION_NOT_PERFORMED_NOTE,
        };

        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = Agent::new(cfg).await.expect("agent");

        // 1. Unclassified Ok(()) must report caveat, not "task finished".
        let unclassified = super::render_interactive_resume_completion(&agent);
        assert!(
            unclassified.contains("Finished with caveat")
                && !unclassified.contains("task finished"),
            "{unclassified}"
        );

        // 2. Caveated Success/NoChange must report `Finished with caveat — <caveat>`.
        let caveated = FailureMode {
            kind: FailureKind::Success,
            evidence: format!("1 shell edit; {VERIFICATION_NOT_PERFORMED_NOTE}"),
            advice: "run verification".to_string(),
            restored_files: Vec::new(),
        };
        assert!(!caveated.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(caveated));
        let cav_line = super::render_interactive_resume_completion(&agent);
        assert!(
            cav_line.contains("Finished with caveat —") && !cav_line.contains("task finished"),
            "{cav_line}"
        );
        assert!(
            cav_line.contains("continue chatting, or /resume to pick another"),
            "{cav_line}"
        );

        // 3. Clean ✅ completion earns `"  task finished — continue chatting..."`.
        let clean = FailureMode {
            kind: FailureKind::Success,
            evidence: "1 edit; verification passed".to_string(),
            advice: "-".to_string(),
            restored_files: Vec::new(),
        };
        assert!(clean.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(clean));
        let clean_line = super::render_interactive_resume_completion(&agent);
        assert_eq!(
            clean_line,
            "  task finished — continue chatting, or /resume to pick another"
        );
    }

    #[tokio::test]
    async fn workdir_and_access_undo_redo_reverts_and_reapplies_workdir_config_and_trust() {
        let initial_ws = tempfile::tempdir().expect("initial ws");
        let target_ws = tempfile::tempdir().expect("target ws");
        let trust_home = tempfile::tempdir().expect("trust home");
        let initial_canon = std::fs::canonicalize(initial_ws.path()).unwrap();
        let target_canon = std::fs::canonicalize(target_ws.path()).unwrap();
        std::fs::write(
            initial_canon.join("Cargo.toml"),
            "[package]\nname=\"initial\"\nversion=\"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            target_canon.join("Cargo.toml"),
            "[package]\nname=\"target\"\nversion=\"0.1.0\"\n",
        )
        .unwrap();

        let cfg_path = initial_canon.join("selfware.toml");
        std::fs::write(&cfg_path, "[safety]\nallowed_paths = [\"./**\"]\n").unwrap();
        let trust_path = trust_home.path().join("trusted_repos");
        std::fs::write(&trust_path, "# trusted\n").unwrap();

        let mut cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        cfg.safety.allowed_paths = vec![format!("{}/**", initial_canon.display())];

        let mut agent = crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(initial_canon.clone()),
            Agent::new(cfg),
        )
        .await
        .expect("agent");
        agent.set_r4_persist_overrides(Some(crate::agent::R4PersistOverrides {
            config_path: Some(cfg_path.clone()),
            home_dir: None,
            trust_file: Some(trust_path.clone()),
        }));

        assert_eq!(agent.safety.working_dir(), initial_canon);
        assert_eq!(agent.tools.workspace_root().path(), initial_canon);

        // Apply R4 switch-workdir + persistent allowed_path + checkout trust update.
        let outcome = agent
            .apply_workdir_and_access_update(
                Some(target_canon.clone()),
                Some(target_canon.clone()),
                true,
                true,
                "Switch working directory to target",
            )
            .await
            .expect("apply workdir and access");
        assert!(outcome.is_some());
        assert_eq!(agent.safety.working_dir(), target_canon);
        assert_eq!(agent.tools.workspace_root().path(), target_canon);
        let cfg_after_apply = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(cfg_after_apply.contains(&target_canon.to_string_lossy().to_string()));
        let trust_after_apply = std::fs::read_to_string(&trust_path).unwrap();
        assert!(
            trust_after_apply.contains(&cfg_path.to_string_lossy().to_string())
                || trust_after_apply.contains(&target_canon.to_string_lossy().to_string()),
            "{trust_after_apply}"
        );

        // Record a normal file edit snapshot after the R4 device journal entry, and confirm
        // causal /undo unwinds the edit first, then the WorkdirAndAccess entry.
        let edit_target = target_canon.join("lib.rs");
        std::fs::write(&edit_target, "before\n").unwrap();
        let before_snapshot =
            crate::session::edit_history::FileSnapshot::new(edit_target.clone(), "before\n".into());
        agent
            .edit_history
            .create_checkpoint(crate::session::edit_history::EditAction::FileEdit {
                path: edit_target.clone(),
                tool: "file_write".to_string(),
            });
        agent.edit_history.add_file_to_current(before_snapshot);
        std::fs::write(&edit_target, "after\n").unwrap();

        let undo1 = agent.undo_last_edit().await;
        assert!(undo1.contains("Undone"), "{undo1}");
        assert_eq!(std::fs::read_to_string(&edit_target).unwrap(), "before\n");
        assert_eq!(agent.safety.working_dir(), target_canon);

        let undo2 = agent.undo_last_edit().await;
        assert!(undo2.contains("Undone"), "{undo2}");
        assert_eq!(agent.safety.working_dir(), initial_canon);
        assert_eq!(agent.tools.workspace_root().path(), initial_canon);
        assert_eq!(
            std::fs::read_to_string(&cfg_path).unwrap(),
            "[safety]\nallowed_paths = [\"./**\"]\n"
        );
        assert_eq!(std::fs::read_to_string(&trust_path).unwrap(), "# trusted\n");

        // /redo restores WorkdirAndAccess cleanly (workdir + config + trust).
        let redo1 = agent.redo_last_edit().await;
        assert!(redo1.contains("Reapplied"), "{redo1}");
        assert_eq!(agent.safety.working_dir(), target_canon);
        assert_eq!(agent.tools.workspace_root().path(), target_canon);
        assert_eq!(std::fs::read_to_string(&cfg_path).unwrap(), cfg_after_apply);
        assert_eq!(
            std::fs::read_to_string(&trust_path).unwrap(),
            trust_after_apply
        );
    }
}

pub(crate) fn render_interactive_resume_completion(agent: &Agent) -> String {
    if crate::cli::earns_task_complete_banner(agent) {
        "  task finished — continue chatting, or /resume to pick another".to_string()
    } else {
        let caveat = crate::cli::agent_nonfailure_caveat(agent)
            .or_else(|| agent.grounding_status().and_then(|g| g.warning_note()))
            .unwrap_or_else(|| "outcome not classified".to_string());
        format!("  Finished with caveat — {caveat} (continue chatting, or /resume to pick another)")
    }
}
