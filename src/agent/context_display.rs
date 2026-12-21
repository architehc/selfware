use colored::*;

use super::*;

/// Compact token count: `999`, `21.7k`, `164k`.
pub(crate) fn format_tokens_k(tokens: usize) -> String {
    if tokens < 1_000 {
        tokens.to_string()
    } else if tokens < 100_000 {
        format!("{:.1}k", tokens as f64 / 1000.0)
    } else {
        format!("{:.0}k", tokens as f64 / 1000.0)
    }
}

/// Share of the model's context window in use, 0–100 (0 when the window is
/// unknown).
pub(crate) fn context_pct(used: usize, window: usize) -> f64 {
    if window == 0 {
        0.0
    } else {
        (used as f64 / window as f64 * 100.0).min(100.0)
    }
}

/// The one context-usage wording shared by the status bar, `/ctx`, `/stats`
/// and the startup line: usage against the MODEL context window, plus the
/// separate compaction threshold (the history budget that triggers
/// compression). The status bar used the window (13.3%) while `/stats` used
/// the compaction budget (20.4%) for the same 21742 tokens — two
/// percentages, neither labelled (0.9.1 field test).
///
/// `21.7k of 164k context (13%) · compaction at 106k`
#[cfg(test)]
pub(crate) fn context_usage_label(used: usize, window: usize, compaction_at: usize) -> String {
    context_usage_label_for_mode(used, window, compaction_at, false)
}

pub(crate) fn context_usage_label_for_mode(
    used: usize,
    window: usize,
    compaction_at: usize,
    ascii: bool,
) -> String {
    let mut label = if window == 0 {
        format!("{} context (window unknown)", format_tokens_k(used))
    } else {
        let pct = context_pct(used, window);
        let pct = if used > 0 && pct < 1.0 {
            "<1%".to_string()
        } else {
            format!("{pct:.0}%")
        };
        format!(
            "{} of {} context ({pct})",
            format_tokens_k(used),
            format_tokens_k(window)
        )
    };
    if compaction_at > 0 && (window == 0 || compaction_at < window) {
        let sep = if ascii { " | " } else { " · " };
        label.push_str(&format!(
            "{sep}compaction at {}",
            format_tokens_k(compaction_at)
        ));
    }
    label
}

/// Shorten `s` to at most `max_chars` characters, marking the cut with `…`
/// (or `...` in `--ascii` mode) instead of chopping mid-name silently
/// (`[qwen38-flash-ne]`).
#[cfg(test)]
pub(crate) fn truncate_with_ellipsis(s: &str, max_chars: usize) -> String {
    truncate_with_ellipsis_for_mode(s, max_chars, false)
}

pub(crate) fn truncate_with_ellipsis_for_mode(s: &str, max_chars: usize, ascii: bool) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    if ascii {
        if max_chars <= 3 {
            return ".".repeat(max_chars);
        }
        let mut out: String = s.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

/// Layout of the pre-prompt status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StatusBarLayout {
    /// Draw the 10-cell usage bar (dropped first when space is short).
    pub show_bar: bool,
    /// Model name as displayed (ellipsized only when the line cannot fit).
    pub model: String,
    /// Spaces between the left hint and the right-hand status.
    pub padding: usize,
}

/// Width of the usage bar plus its trailing space.
const STATUS_BAR_CELLS: usize = 11;
/// Shortest model name worth showing before it stops identifying anything.
const MIN_MODEL_CHARS: usize = 12;

/// Fit `left` + (bar) + `middle` + ` [model]` into `term_width` columns:
/// drop the bar first, then ellipsize the model, never cutting mid-name
/// without a marker. `middle` is the context label plus any cost.
#[cfg(test)]
pub(crate) fn layout_status_bar(
    left: &str,
    middle: &str,
    model: &str,
    term_width: usize,
) -> StatusBarLayout {
    layout_status_bar_for_mode(left, middle, model, term_width, false)
}

pub(crate) fn layout_status_bar_for_mode(
    left: &str,
    middle: &str,
    model: &str,
    term_width: usize,
    ascii: bool,
) -> StatusBarLayout {
    use crate::ui::components::visible_width;
    // Leading space before `left`, two before the right side.
    let fixed = 1 + visible_width(left) + 2 + visible_width(middle);
    let model_cols = |m: &str| 3 + visible_width(m); // " [" + m + "]"
    let fits = |bar: bool, m: &str| {
        fixed + if bar { STATUS_BAR_CELLS } else { 0 } + model_cols(m) <= term_width
    };
    let (show_bar, model) = if fits(true, model) {
        (true, model.to_string())
    } else if fits(false, model) {
        (false, model.to_string())
    } else {
        let room = term_width.saturating_sub(fixed + 3);
        (
            false,
            truncate_with_ellipsis_for_mode(model, room.max(MIN_MODEL_CHARS), ascii),
        )
    };
    let used = fixed + if show_bar { STATUS_BAR_CELLS } else { 0 } + model_cols(&model);
    StatusBarLayout {
        show_bar,
        model,
        padding: term_width.saturating_sub(used).max(1),
    }
}

impl Agent {
    /// `context_usage_label` for the current conversation.
    pub(crate) fn context_usage_text(&self) -> String {
        context_usage_label_for_mode(
            self.total_tokens_used(),
            self.memory.context_window(),
            self.compaction_threshold(),
            crate::ui::style::is_ascii_mode(),
        )
    }

    /// The history size (estimated tokens) at which compaction starts: the
    /// compressor's own threshold, `max_context_tokens × context_content_ratio`.
    /// The ONE number every "compaction at" display and the `/compact`
    /// target read — the status bar used to show `max_context_tokens` (the
    /// hard trim budget), which on a 1M window read "compaction at 796k"
    /// while compaction actually started at 597k.
    pub fn compaction_threshold(&self) -> usize {
        self.compressor.compression_threshold()
    }

    /// Status-bar monetary label: either the provider-reported session cost
    /// (`status_bar_cost`) or, when no direct cost was billed, a measured
    /// OpenRouter savings badge requiring BOTH an identified model price tier
    /// AND positive provider-reported `cached_tokens > 0`.
    pub(crate) fn status_bar_cost_or_savings(&self) -> Option<String> {
        let usage = self.session_usage();
        usage.status_bar_cost().or_else(|| {
            usage
                .openrouter_savings()
                .filter(|s| {
                    usage.pricing_provenance != crate::api::usage::PricingProvenance::Unpriced
                        && s.cached_input_tokens > 0
                        && s.total_saved_usd > 0.0
                })
                .map(|s| s.status_bar_badge())
        })
    }

    /// Print the status line before the prompt:
    ///
    /// ` [normal] ? for shortcuts      ██░░░░░░░░ 21.7k of 164k context (13%) · compaction at 106k [model]`
    ///
    /// A dollar amount appears only when the provider reported a cost (the
    /// same session fold as `/cost`), or when BOTH an identified OpenRouter
    /// reference model price tier AND positive provider-reported `cached_tokens`
    /// were measured on completed wire receipts.
    pub(super) fn print_status_bar(&self) {
        use colored::*;

        let pct = self.context_usage_pct();

        // Build progress bar (10 chars wide)
        let bar_width = 10;
        let filled = ((pct / 100.0) * bar_width as f64) as usize;
        let ascii = crate::ui::style::is_ascii_mode();
        let (fill_cell, empty_cell) = if ascii { ("#", ".") } else { ("█", "░") };
        let bar: String = (0..bar_width)
            .map(|i| if i < filled { fill_cell } else { empty_cell })
            .collect();

        // Color the bar based on usage
        let colored_bar = if pct > 90.0 {
            bar.bright_red()
        } else if pct > 70.0 {
            bar.bright_yellow()
        } else {
            bar.bright_green()
        };

        let cost = self.status_bar_cost_or_savings();
        let label = self.context_usage_text();
        let middle = match &cost {
            Some(c) => format!("{label} {c}"),
            None => label.clone(),
        };

        // Mode indicator
        let mode = match self.execution_mode() {
            crate::config::ExecutionMode::Normal => "normal",
            crate::config::ExecutionMode::AutoEdit => "auto-edit",
            crate::config::ExecutionMode::Yolo => "YOLO",
            crate::config::ExecutionMode::Daemon => "daemon",
        };

        // Terminal width for alignment
        let term_width = crossterm::terminal::size()
            .map(|(w, _)| w as usize)
            .unwrap_or(80);

        // Left side: mode + hint (+ trust-gate flag once it has sanitized anything)
        let trust_flag = if self.trust_gate_findings > 0 {
            format!(" trust:{}", self.trust_gate_findings)
        } else {
            String::new()
        };
        let left = format!("[{}] ? for shortcuts{}", mode, trust_flag);
        let layout =
            layout_status_bar_for_mode(&left, &middle, &self.config.model, term_width, ascii);

        // Print colored version
        let mode_colored = match self.execution_mode() {
            crate::config::ExecutionMode::Yolo => format!("[{}]", mode).bright_red(),
            crate::config::ExecutionMode::AutoEdit => format!("[{}]", mode).bright_yellow(),
            _ => format!("[{}]", mode).bright_cyan(),
        };

        let trust_colored = if self.trust_gate_findings > 0 {
            format!(" trust:{}", self.trust_gate_findings).bright_yellow()
        } else {
            "".into()
        };

        let bar_part = if layout.show_bar {
            format!("{} ", colored_bar)
        } else {
            String::new()
        };
        let cost_part = cost.map(|c| format!(" {}", c.dimmed())).unwrap_or_default();

        println!(
            " {} {}{}{}  {}{}{} [{}]",
            mode_colored,
            "? for shortcuts".dimmed(),
            trust_colored,
            " ".repeat(layout.padding),
            bar_part,
            label,
            cost_part,
            layout.model.dimmed(),
        );
    }

    /// Show compact startup context line (Claude Code style)
    pub(super) fn show_startup_context(&self) {
        let tool_count = self.tools.list().len();
        let cwd = crate::tools::workspace_root::current_path()
            .display()
            .to_string();
        let short_cwd = if cwd.chars().count() > 40 {
            format!(
                "...{}",
                cwd.chars()
                    .skip(cwd.chars().count() - 37)
                    .collect::<String>()
            )
        } else {
            cwd
        };

        let short_model = truncate_with_ellipsis_for_mode(
            &self.config.model,
            32,
            crate::ui::style::is_ascii_mode(),
        );

        println!(
            "  {} {}  {} {}  {} {}  {} {}",
            "Model:".dimmed(),
            short_model.bright_cyan(),
            "Context:".dimmed(),
            self.context_usage_text(),
            "Tools:".dimmed(),
            tool_count.to_string().bright_white(),
            "Dir:".dimmed(),
            short_cwd.bright_white(),
        );
    }

    /// Show context statistics with visual progress bar
    pub(super) fn show_context_stats(&self) {
        let tokens = self.total_tokens_used();
        let window = self.memory.context_window();
        let used_pct = context_pct(tokens, window);
        let compaction_at = self.compaction_threshold();
        let messages = self.messages.len();
        let memory_entries = self.memory.len();
        let files_loaded = self.file_tracker.context_files.len();
        let colors_enabled = colored::control::SHOULD_COLORIZE.should_colorize();
        let ascii = crate::ui::style::is_ascii_mode();

        let (patina_light, sand, worn, coral, aged, reset) = if colors_enabled {
            (
                "\x1b[38;5;109m",
                "\x1b[38;5;180m",
                "\x1b[38;5;245m",
                "\x1b[38;5;174m",
                "\x1b[38;5;137m",
                "\x1b[0m",
            )
        } else {
            ("", "", "", "", "", "")
        };

        let box_lines = render_context_stats_box(
            tokens,
            window,
            compaction_at,
            messages,
            memory_entries,
            files_loaded,
            colors_enabled,
            ascii,
        );

        println!();
        for line in box_lines {
            println!("  {line}");
        }
        println!();
        let footer = if ascii {
            "      * /ctx clear    + /ctx load    ~ /ctx reload    # /ctx copy"
        } else {
            "      ⚓ /ctx clear    ◈ /ctx load    ≋ /ctx reload    ⊡ /ctx copy"
        };
        println!("{worn}{footer}{reset}");

        // Show tracked context files if any
        if !self.file_tracker.context_files.is_empty() {
            println!();
            let files_hdr = if ascii {
                "[Context Files]:"
            } else {
                "📄 Context Files:"
            };
            println!("  {patina_light}{files_hdr}{reset}");
            let mut total_file_tokens = 0usize;
            for path_str in &self.file_tracker.context_files {
                let file_tokens = self
                    .messages
                    .iter()
                    .find(|message| {
                        super::context_files::is_context_file_message(
                            message,
                            std::path::Path::new(path_str),
                        )
                    })
                    .map(|m| crate::token_count::estimate_tokens_with_overhead(m.content.text(), 4))
                    .unwrap_or(0);
                total_file_tokens += file_tokens;
                let is_stale = self.file_tracker.is_stale(path_str);
                let stale_marker = if is_stale {
                    let mod_glyph = if ascii { "~ modified" } else { "⟳ modified" };
                    format!("  {coral}{mod_glyph}{reset}")
                } else {
                    String::new()
                };
                let k_tokens = file_tokens as f64 / 1000.0;
                let arrow = if ascii { "->" } else { "→ " };
                println!(
                    "    {worn}{arrow} {sand}{:>40}{reset}  {worn}({:.1}k tokens){reset}{stale_marker}",
                    path_str, k_tokens
                );
            }
            let total_k = total_file_tokens as f64 / 1000.0;
            println!(
                "  {}Total: {} files, {:.1}k tokens{}",
                aged,
                self.file_tracker.context_files.len(),
                total_k,
                reset
            );
        }

        if used_pct > 80.0 {
            let warn_glyph = if ascii { "!" } else { "⚠" };
            println!(
                "  {} Context {:.0}% full - consider /compress or /ctx clear",
                warn_glyph.bright_yellow(),
                used_pct
            );
        }

        println!();
    }

    /// Show detailed session statistics (Qwen Code /stats style)
    pub(super) async fn show_session_stats(&self) {
        // Same measurement and denominators as the status bar and /ctx.
        let context_label = self.context_usage_text();
        let messages = self.messages.len();
        let user_msgs = self.messages.iter().filter(|m| m.role == "user").count();
        let assistant_msgs = self
            .messages
            .iter()
            .filter(|m| m.role == "assistant")
            .count();
        let xml_tool_calls = self
            .messages
            .iter()
            .filter(|m| m.role == "assistant" && m.content.contains("<tool>"))
            .count();
        let native_tool_calls: usize = self
            .messages
            .iter()
            .filter(|m| m.role == "assistant")
            .filter_map(|m| m.tool_calls.as_ref())
            .map(|calls| calls.len())
            .sum();
        let tool_result_msgs = self.messages.iter().filter(|m| m.role == "tool").count();
        let tool_calls = (xml_tool_calls + native_tool_calls).max(tool_result_msgs);

        // Colors - respect --no-color and NO_COLOR env
        let colors_enabled = colored::control::SHOULD_COLORIZE.should_colorize();
        let (rust, patina, sand, worn, reset, bold) = if colors_enabled {
            (
                "\x1b[38;5;130m",
                "\x1b[38;5;66m",
                "\x1b[38;5;180m",
                "\x1b[38;5;245m",
                "\x1b[0m",
                "\x1b[1m",
            )
        } else {
            ("", "", "", "", "", "")
        };

        let session_indicator = if messages > 50 {
            "EXTENDED"
        } else if messages > 20 {
            "ACTIVE"
        } else if messages > 5 {
            "WARM"
        } else {
            "NEW"
        };

        // Rows are framed by `frame_box`, which pads each row by its display
        // width — the hand-padded box broke whenever a value or glyph
        // changed width (UX field test, 0.9.0).
        let tc_stats = self.cache_manager.tool_cache.stats().await;
        let lf_stats = self.cache_manager.local_first.stats();
        let gov_stats = self.governor.stats();
        let mode_str = match self.execution_mode() {
            crate::config::ExecutionMode::Normal => "NORMAL - Confirm all tools",
            crate::config::ExecutionMode::AutoEdit => "AUTO-EDIT - Auto-approve file ops",
            crate::config::ExecutionMode::Yolo => "YOLO - Execute without confirmation",
            crate::config::ExecutionMode::Daemon => "DAEMON - Permanent auto-execute",
        };
        let ascii = crate::ui::style::is_ascii_mode();
        let heading = |colour: &str, label: &str| format!("{bold}{colour}{label}{reset}");
        let rows = vec![
            String::new(),
            heading(rust, if ascii { "* CONTEXT" } else { "◈ CONTEXT" }),
            format!("    Context         {context_label}"),
            format!(
                "    Messages        {:>8}  (user: {}, assistant: {})",
                messages, user_msgs, assistant_msgs
            ),
            format!("    Tool Calls      {:>8}", tool_calls),
            String::new(),
            heading(sand, if ascii { "# MEMORY" } else { "⊡ MEMORY" }),
            format!("    Entries         {:>8}", self.memory.len()),
            format!(
                "    Files Loaded    {:>8}",
                self.file_tracker.context_files.len()
            ),
            format!("    Session         {:>8}", session_indicator),
            String::new(),
            heading(
                sand,
                if ascii {
                    "o TOOL CACHE"
                } else {
                    "◇ TOOL CACHE"
                },
            ),
            format!(
                "    Entries         {:>8} / {:<8}",
                tc_stats.entries, tc_stats.max_entries
            ),
            format!("    TTL             {:>8}s", tc_stats.default_ttl_secs),
            String::new(),
            heading(
                sand,
                if ascii {
                    "+ LOCAL-FIRST"
                } else {
                    "◆ LOCAL-FIRST"
                },
            ),
            format!(
                "    Cache Entries   {:>8}  (hit rate: {:.1}%)",
                lf_stats.cache_stats.entry_count,
                lf_stats.cache_stats.hit_rate * 100.0
            ),
            format!(
                "    Bandwidth Saved {:>8} bytes",
                lf_stats.bandwidth_saved_bytes
            ),
            format!("    Status          {:>8}", lf_stats.offline_status),
            String::new(),
            heading(
                sand,
                if ascii {
                    "@ CONCURRENCY"
                } else {
                    "⊘ CONCURRENCY"
                },
            ),
            format!(
                "    Streams         {:>8} / {:<8}",
                gov_stats.streams_available, gov_stats.streams_max
            ),
            format!(
                "    Tools           {:>8} / {:<8}",
                gov_stats.tools_available, gov_stats.tools_max
            ),
            format!(
                "    Global          {:>8} / {:<8}",
                gov_stats.global_available, gov_stats.global_max
            ),
            String::new(),
            heading(worn, if ascii { "~ MODE" } else { "≋ MODE" }),
            format!("    {}", mode_str),
            String::new(),
        ];
        let title = format!("{rust}SESSION STATS{patina}");
        println!();
        for line in crate::ui::components::frame_box(&title, &rows, 68, patina, reset) {
            println!("  {line}");
        }
        println!();
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_context_stats_box(
    tokens: usize,
    window: usize,
    compaction_at: usize,
    messages: usize,
    memory_entries: usize,
    files_loaded: usize,
    colors_enabled: bool,
    ascii: bool,
) -> Vec<String> {
    use crate::ui::components::{visible_width, FRAME_SEPARATOR};

    let used_pct = context_pct(tokens, window);
    let available = window.saturating_sub(tokens);
    let bar_width = 32;
    let filled = ((used_pct / 100.0) * bar_width as f64) as usize;

    let (status_icon, status_text, bar_empty) = if ascii {
        if used_pct > 90.0 {
            ("[!!]", "CRITICAL", "=")
        } else if used_pct > 70.0 {
            ("[!] ", "WARNING ", "-")
        } else if used_pct > 50.0 {
            ("[OK]", "HEALTHY ", ".")
        } else {
            ("[OK]", "OPTIMAL ", ".")
        }
    } else if used_pct > 90.0 {
        ("🔴", "CRITICAL", "▓")
    } else if used_pct > 70.0 {
        ("🟡", "WARNING ", "▒")
    } else if used_pct > 50.0 {
        ("🟢", "HEALTHY ", "░")
    } else {
        ("🟢", "OPTIMAL ", "░")
    };

    let bar: String = (0..bar_width)
        .map(|i| {
            if i < filled {
                if ascii {
                    "#"
                } else if used_pct > 90.0 {
                    "█"
                } else if used_pct > 70.0 {
                    "▓"
                } else {
                    "▒"
                }
            } else {
                bar_empty
            }
        })
        .collect();

    let (rust, rust_light, patina, patina_light, sand, worn, coral, aged, reset) = if colors_enabled
    {
        (
            "\x1b[38;5;130m",
            "\x1b[38;5;173m",
            "\x1b[38;5;66m",
            "\x1b[38;5;109m",
            "\x1b[38;5;180m",
            "\x1b[38;5;245m",
            "\x1b[38;5;174m",
            "\x1b[38;5;137m",
            "\x1b[0m",
        )
    } else {
        ("", "", "", "", "", "", "", "", "")
    };

    let bar_color = if !colors_enabled {
        ""
    } else if used_pct > 90.0 {
        "\x1b[38;5;160m"
    } else if used_pct > 70.0 {
        "\x1b[38;5;172m"
    } else {
        "\x1b[38;5;108m"
    };

    let mut rows = Vec::new();
    rows.push(String::new());
    if ascii {
        rows.push(format!(
            "  {rust}S E L F W A R E   C O N T E X T   W I N D O W{reset}"
        ));
    } else {
        rows.push(format!(
            "  {rust}███████╗███████╗██╗     ███████╗██╗    ██╗ █████╗ ██████╗ ███████╗{reset}"
        ));
        rows.push(format!(
            "  {rust_light}██╔════╝██╔════╝██║     ██╔════╝██║    ██║██╔══██╗██╔══██╗██╔════╝{reset}"
        ));
        rows.push(format!(
            "  {rust}███████╗█████╗  ██║     █████╗  ██║ █╗ ██║███████║██████╔╝█████╗  {reset}"
        ));
        rows.push(format!(
            "  {rust_light}╚════██║██╔══╝  ██║     ██╔══╝  ██║███╗██║██╔══██║██╔══██╗██╔══╝  {reset}"
        ));
        rows.push(format!(
            "  {rust}███████║███████╗███████╗██║     ╚███╔███╔╝██║  ██║██║  ██║███████╗{reset}"
        ));
        rows.push(format!(
            "  {rust_light}╚══════╝╚══════╝╚══════╝╚═╝      ╚══╝╚══╝ ╚═╝  ╚═╝╚═╝  ╚═╝╚══════╝{reset}"
        ));
        rows.push(format!(
            "                       {patina_light}· w i n d o w ·{reset}"
        ));
    }
    rows.push(FRAME_SEPARATOR.to_string());
    rows.push(String::new());
    rows.push(format!(
        "    {status_icon} {bar_color}{bar:<34}{reset} {used_pct:>5.1}% {status_text}"
    ));
    rows.push(String::new());
    rows.push(FRAME_SEPARATOR.to_string());
    let (ic_tok, ic_avail, ic_comp, ic_msg, ic_mem, ic_files) = if ascii {
        ("*", "+", ">", "~", "o", "#")
    } else {
        ("⚓", "◈", "⇲", "≋", "◎", "⊡")
    };
    rows.push(format!(
        "    {coral}{ic_tok}{reset}  {worn}tokens{reset}        {sand}{tokens:>10}{reset} / {worn}{window:>10}{reset}"
    ));
    rows.push(format!(
        "    {coral}{ic_avail}{reset}  {worn}available{reset}     {patina_light}{available:>10}{reset} tokens"
    ));
    rows.push(format!(
        "    {coral}{ic_comp}{reset}  {worn}compaction{reset}    {patina_light}{compaction_at:>10}{reset} tokens (history budget)"
    ));
    rows.push(FRAME_SEPARATOR.to_string());
    rows.push(format!(
        "    {coral}{ic_msg}{reset}  {worn}messages{reset}      {aged}{messages:>10}{reset}"
    ));
    rows.push(format!(
        "    {coral}{ic_mem}{reset}  {worn}memory{reset}        {aged}{memory_entries:>10}{reset} entries"
    ));
    rows.push(format!(
        "    {coral}{ic_files}{reset}  {worn}files{reset}         {aged}{files_loaded:>10}{reset} loaded"
    ));
    rows.push(String::new());

    // Frame strictly using `ascii` parameter so unit tests don't depend on global `ASCII_MODE`.
    let min_inner: usize = 70;
    let inner = rows
        .iter()
        .filter(|r| r.as_str() != FRAME_SEPARATOR)
        .map(|r| visible_width(r) + 2)
        .chain([min_inner])
        .max()
        .unwrap_or(min_inner);
    let (tl, tr, bl, br, tl_tee, tr_tee, h, v) = if ascii {
        ("+", "+", "+", "+", "+", "+", "-", "|")
    } else {
        ("┌", "┐", "└", "┘", "├", "┤", "─", "│")
    };
    let mut out = Vec::with_capacity(rows.len() + 2);
    out.push(format!("{patina}{tl}{}{tr}{reset}", h.repeat(inner)));
    for row in &rows {
        if row == FRAME_SEPARATOR {
            out.push(format!(
                "{patina}{tl_tee}{}{tr_tee}{reset}",
                h.repeat(inner)
            ));
        } else {
            let safe = crate::ui::components::frame_safe(row);
            let pad = inner.saturating_sub(visible_width(&safe) + 1);
            out.push(format!(
                "{patina}{v}{reset} {safe}{}{patina}{v}{reset}",
                " ".repeat(pad)
            ));
        }
    }
    out.push(format!("{patina}{bl}{}{br}{reset}", h.repeat(inner)));
    out
}

#[cfg(test)]
#[path = "../../tests/unit/agent/context_display/context_display_test.rs"]
mod tests;
