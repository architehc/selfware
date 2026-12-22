//! CLI `selfware orchestrate` one-shot runner and interactive Orchestrator REPL.
//!
//! Connects a session-shared `Arc<RunSupervisor>` to an orchestrator [`Agent`]
//! with the unified `subagent` tool activated and session-authorized (while
//! preserving parent `SafetyChecker` and `ComputerConfig`), plus full M8
//! `SelfwareEditor` / `PasteStore` UX in TTY mode and clean `normalize_paste_payload`
//! line-reading in non-TTY piped mode.

use std::collections::VecDeque;
use std::io::{self, IsTerminal, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use colored::Colorize;

use crate::agent::interactive::{looks_like_slash_command, reject_unknown_slash_command};
use crate::agent::Agent;
use crate::cli::args::HeadlessOutputFormat;
use crate::cli::headless;
use crate::cli::subagent_cmd::{
    agents_and_subagents_status_text, format_elapsed, format_subagent_list, parse_subagent_slash,
    VALID_ROLE_NAMES,
};
use crate::config::{Config, ExecutionMode};
use crate::input::command_registry;
use crate::input::{InputConfig, ReadlineResult, SelfwareEditor};
use crate::output;
use crate::supervision::{RunSupervisor, SubagentSnapshot};
use crate::swarm::AgentRole;
use crate::ui::components::{render_header, render_task_complete, WorkshopContext};
use crate::ui::style::{Glyphs, SelfwareStyle};

/// Options configuring `selfware orchestrate` / `orch` / `swarm`.
#[derive(Debug, Clone)]
pub struct OrchestrateOptions {
    pub roles: Vec<String>,
    pub concurrency: usize,
    pub max_depth: usize,
    pub timeout_secs: Option<u64>,
}

impl Default for OrchestrateOptions {
    fn default() -> Self {
        Self {
            roles: Vec::new(),
            concurrency: crate::cli::args::DEFAULT_MULTI_CHAT_CONCURRENCY,
            max_depth: 2,
            timeout_secs: None,
        }
    }
}

/// Default role fleet used when `--roles` is omitted.
pub fn default_orchestrate_roles() -> Vec<AgentRole> {
    vec![
        AgentRole::Architect,
        AgentRole::Coder,
        AgentRole::Tester,
        AgentRole::Reviewer,
    ]
}

/// Validate and parse `--roles` entries via [`AgentRole::from_str_name`].
pub fn parse_orchestrate_roles(raw_roles: &[String]) -> Result<Vec<AgentRole>> {
    if raw_roles.is_empty() {
        return Ok(default_orchestrate_roles());
    }
    let mut parsed = Vec::with_capacity(raw_roles.len());
    for raw in raw_roles {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let role = AgentRole::from_str_name(trimmed).ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown orchestrator role '{trimmed}'. Valid roles: {VALID_ROLE_NAMES}"
            )
        })?;
        parsed.push(role);
    }
    if parsed.is_empty() {
        return Ok(default_orchestrate_roles());
    }
    Ok(parsed)
}

/// Build the orchestrator system instructions describing available roles,
/// concurrency, depth bounds, timeout, and the `subagent` tool.
pub fn build_orchestrator_system_prompt(
    roles: &[AgentRole],
    concurrency: usize,
    max_depth: usize,
    timeout_secs: Option<u64>,
) -> String {
    let effective_roles = if roles.is_empty() {
        default_orchestrate_roles()
    } else {
        roles.to_vec()
    };
    let role_list = effective_roles
        .iter()
        .map(|r| format!("{} ({})", r.name(), r.system_prompt()))
        .collect::<Vec<_>>()
        .join("\n- ");
    let timeout_note = timeout_secs
        .map(|s| format!("{s}s"))
        .unwrap_or_else(|| "default".to_string());

    format!(
        "You are the Selfware Multi-Agent Orchestrator.\n\
         You coordinate supervised, tool-bearing subagents using the `subagent` tool.\n\
         Configuration:\n\
         - Max concurrency: {concurrency}\n\
         - Max subagent depth: {max_depth}\n\
         - Timeout budget: {timeout_note}\n\
         Available specialist roles:\n\
         - {role_list}\n\n\
         Lifecycle workflow:\n\
         1. Spawn focused subagents in parallel with `subagent` (`action=\"spawn\"`, `role`, `task`, optional `tools`/`read_only`/`timeout_secs`).\n\
         2. Inspect progress with `action=\"list\"`, `action=\"status\"`, or `action=\"logs\"`; pause/resume/steer/abort as needed.\n\
         3. Wait for completion with `action=\"wait\"` (`id=\"all\"` or specific run ID) and synthesize the final verified response."
    )
}

/// Wrap an interactive `/orchestrate <task>` prompt with explicit guidance to
/// delegate via `subagent` while preserving the original task verbatim.
pub fn wrap_orchestrator_task_prompt(task: &str, roles: &[AgentRole], max_depth: usize) -> String {
    let role_names: Vec<&str> = if roles.is_empty() {
        vec!["Architect", "Coder", "Tester", "Reviewer"]
    } else {
        roles.iter().map(|r| r.name()).collect()
    };
    format!(
        "Orchestrate the following task using the `subagent` tool (available roles: {}; max_depth: {}). \
         Spawn parallel tool-bearing subagents as needed, wait for their results, and synthesize the final answer.\n\n\
         Task:\n{}",
        role_names.join(", "),
        max_depth,
        task.trim()
    )
}

/// Construct an orchestrator [`Agent`] wired to a session [`RunSupervisor`],
/// preserving parent `SafetyChecker` and `ComputerConfig`.
pub async fn build_orchestrator_agent(
    config: Config,
    roles: &[AgentRole],
    concurrency: usize,
    max_depth: usize,
    timeout_secs: Option<u64>,
    supervisor: Arc<RunSupervisor>,
) -> Result<Agent> {
    build_orchestrator_agent_boxed(
        config,
        roles,
        concurrency,
        max_depth,
        timeout_secs,
        supervisor,
    )
    .await
}

#[inline(never)]
fn build_orchestrator_agent_boxed<'a>(
    config: Config,
    roles: &'a [AgentRole],
    concurrency: usize,
    max_depth: usize,
    timeout_secs: Option<u64>,
    supervisor: Arc<RunSupervisor>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Agent>> + Send + 'a>> {
    Box::pin(build_orchestrator_agent_inner(
        config,
        roles,
        concurrency,
        max_depth,
        timeout_secs,
        supervisor,
    ))
}

async fn build_orchestrator_agent_inner(
    mut config: Config,
    roles: &[AgentRole],
    concurrency: usize,
    max_depth: usize,
    timeout_secs: Option<u64>,
    supervisor: Arc<RunSupervisor>,
) -> Result<Agent> {
    config.agent.max_subagent_depth = max_depth;
    if let Some(secs) = timeout_secs {
        if secs == 0 {
            return Err(anyhow::Error::new(
                crate::config::BudgetValidationError::new(
                    "timeout",
                    "orchestrate `--timeout` must be greater than 0 seconds",
                ),
            ));
        }
        config.agent.max_wall_secs = Some(secs);
    }

    let mut agent = Agent::new(config).await?;
    agent.set_run_supervisor(supervisor);
    agent.set_subagent_depth(0, max_depth);
    agent.activate_tool("subagent");
    agent.authorize_tool_session("subagent");
    agent.set_role_system_prompt(build_orchestrator_system_prompt(
        roles,
        concurrency,
        max_depth,
        timeout_secs,
    ));
    Ok(agent)
}

fn snapshot_summary_json(s: &SubagentSnapshot) -> serde_json::Value {
    serde_json::json!({
        "id": s.id.to_string(),
        "run_id": s.id.0,
        "role": s.role,
        "task": s.task,
        "status": format!("{:?}", s.status),
        "depth": s.depth,
        "parent_id": s.parent_id.map(|p| p.to_string()),
        "elapsed_ms": s.elapsed.as_millis() as u64,
        "tool_calls": s.tool_calls,
        "prompt_tokens": s.prompt_tokens,
        "completion_tokens": s.completion_tokens,
        "total_tokens": s.total_tokens,
        "mutating_tool_calls": s.mutating_tool_calls,
        "final_output": s.final_output,
        "error": s.error,
    })
}

/// Execute `selfware orchestrate <TASK>` headlessly.
pub(crate) async fn run_orchestrate_one_shot(
    config: Config,
    ctx: &WorkshopContext,
    task: &str,
    opts: OrchestrateOptions,
    output_format: HeadlessOutputFormat,
    quiet: bool,
) -> Result<()> {
    let roles = parse_orchestrate_roles(&opts.roles)?;
    let concurrency = opts.concurrency.clamp(1, 16);

    let is_json = output_format == HeadlessOutputFormat::Json;
    let is_stream_json = output_format == HeadlessOutputFormat::StreamJson;
    let is_structured = is_json || is_stream_json;

    if is_structured {
        output::set_json_mode(true);
    }

    if !quiet && !is_structured {
        println!("{}", render_header(ctx));
        println!(
            "\n{} {} (roles: {} · max concurrency: {} · max depth: {})\n",
            Glyphs::gear(),
            "Multi-Agent Orchestrator".workshop_title(),
            roles
                .iter()
                .map(|r| r.name())
                .collect::<Vec<_>>()
                .join(", ")
                .emphasis(),
            concurrency.to_string().emphasis(),
            opts.max_depth
        );
    }

    crate::cli::preflight_llm_endpoint(&config).await?;

    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(concurrency));
    let mut agent = build_orchestrator_agent(
        config,
        &roles,
        concurrency,
        opts.max_depth,
        opts.timeout_secs,
        Arc::clone(&supervisor),
    )
    .await?
    .with_confirmation_timeout(crate::cli::ONE_SHOT_CONFIRM_TIMEOUT);

    let mut emitters: Vec<Arc<dyn crate::agent::progress::ProgressEmitter>> = Vec::new();
    let jsonl = is_stream_json.then(|| Arc::new(headless::JsonlProgressEmitter::new()));
    if let Some(jsonl) = &jsonl {
        emitters.push(jsonl.clone());
    } else if !quiet && !is_structured && output::is_verbose() {
        emitters.push(Arc::new(
            crate::agent::progress::StderrProgressEmitter::new(),
        ));
    }
    if !emitters.is_empty() {
        agent = agent.with_progress_emitter(Arc::new(
            crate::agent::progress::MultiProgressEmitter::new(emitters),
        ));
    }

    let answer_capture = headless::AnswerCapture::new();
    agent = agent.with_event_emitter(crate::cli::answer_event_emitter(
        &answer_capture,
        jsonl.as_deref(),
    ));
    let baseline = crate::cli::patch_baseline_for(output_format);
    let start = Instant::now();

    let run_result = if let Some(timeout_secs) = opts.timeout_secs {
        if timeout_secs == 0 {
            return Err(anyhow::Error::new(
                crate::config::BudgetValidationError::new(
                    "timeout",
                    "orchestrate `--timeout` must be greater than 0 seconds",
                ),
            ));
        }
        let limit = Duration::from_secs(timeout_secs);
        let msg = format!("orchestrate run timed out after {}s", limit.as_secs());
        agent.run_orchestrated_task_bounded(task, limit, msg).await
    } else {
        agent.run_task(task).await
    };

    let duration_ms = start.elapsed().as_millis() as u64;
    if let Some(jsonl) = &jsonl {
        jsonl.flush_text();
    }

    // Abort any still-running background subagents cooperatively after the orchestrator finishes
    // so nothing leaks beyond the CLI run, while preserving settled outcomes for the summary.
    let pre_cleanup = supervisor.list_detailed().await;
    if pre_cleanup.iter().any(|s| !s.status.is_terminal()) {
        supervisor.abort_all().await;
    }
    let subagents = supervisor.list_detailed().await;

    let captured_answer = answer_capture.take().or_else(|| {
        let trimmed = agent.last_assistant_response().trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    });

    if is_structured {
        let session_result = crate::cli::build_session_result(
            &agent,
            &run_result,
            duration_ms,
            captured_answer.clone(),
            &baseline,
        );
        let mut json_val = serde_json::to_value(&session_result)?;
        if let Some(obj) = json_val.as_object_mut() {
            obj.insert(
                "roles".into(),
                serde_json::json!(roles.iter().map(|r| r.name()).collect::<Vec<_>>()),
            );
            obj.insert("concurrency".into(), serde_json::json!(concurrency));
            obj.insert("max_depth".into(), serde_json::json!(opts.max_depth));
            obj.insert(
                "subagents".into(),
                serde_json::Value::Array(subagents.iter().map(snapshot_summary_json).collect()),
            );
        }
        let serialized = if is_stream_json {
            serde_json::to_string(&json_val)?
        } else {
            serde_json::to_string_pretty(&json_val)?
        };
        let stdout = io::stdout();
        let mut lock = stdout.lock();
        writeln!(lock, "{serialized}")
            .and_then(|()| lock.flush())
            .map_err(|e| {
                anyhow::anyhow!("failed writing orchestrate JSON result to stdout: {e}")
            })?;
        drop(lock);
        if let Some(jsonl) = &jsonl {
            jsonl.take_io_error()?;
        }
        if run_result.is_err() {
            crate::mark_failure_reported();
        }
    } else if !quiet {
        if let Some(ref ans) = captured_answer {
            if !ans.trim().is_empty() && !output::is_streaming_mode() {
                println!("{ans}");
            }
        }
        if !subagents.is_empty() {
            println!("\n{}", format_subagent_list(&subagents));
        }
        println!(
            "{}",
            crate::output::hyperlink::linkify_for_terminal(
                &crate::cli::render_text_run_summary_for_agent(
                    &agent,
                    &agent.run_summary(),
                    &run_result,
                )
            )
        );
        if run_result.is_ok() {
            println!(
                "{}",
                render_headless_orchestrate_completion(&agent, start.elapsed())
            );
        } else if let Err(ref e) = run_result {
            crate::cli::report_text_run_error(&agent, e);
        }
    }

    supervisor.reap_terminal().await;
    agent.teardown_session_resources().await;

    run_result
}

/// Input event produced by [`OrchestrateInputSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrchestrateInputEvent {
    Line(String),
    Interrupt,
    Eof,
}

/// Abstraction over interactive orchestrator REPL input so TTY sessions use
/// M8 `SelfwareEditor` + `PasteStore`, non-TTY piped sessions normalize lines
/// cleanly via `normalize_paste_payload`, and tests can inject scripted turns.
pub trait OrchestrateInputSource {
    fn next_input(&mut self) -> OrchestrateInputEvent;
}

/// Default production input source (`SelfwareEditor` on TTY, buffered
/// `read_line` + `normalize_paste_payload` on non-TTY).
pub struct EditorOrStdinOrchestrateSource {
    editor: Option<SelfwareEditor>,
    fallback_prompt: &'static str,
    is_tty: bool,
}

impl EditorOrStdinOrchestrateSource {
    pub fn new(tool_names: Vec<String>) -> Self {
        Self::new_with_tty(io::stdin().is_terminal(), tool_names)
    }

    pub fn new_with_tty(is_tty: bool, tool_names: Vec<String>) -> Self {
        let editor = if is_tty {
            SelfwareEditor::with_custom_prompt(
                InputConfig {
                    history_path: None,
                    syntax_highlight: true,
                    show_hints: true,
                    tool_names,
                    commands: command_registry::command_names(),
                    ..Default::default()
                },
                "🎛️ ",
                "❯ ",
            )
            .ok()
        } else {
            None
        };
        Self {
            editor,
            fallback_prompt: "🎛️ ❯",
            is_tty,
        }
    }
}

impl OrchestrateInputSource for EditorOrStdinOrchestrateSource {
    fn next_input(&mut self) -> OrchestrateInputEvent {
        if let Some(ref mut ed) = self.editor {
            loop {
                let res = {
                    let _wait_guard = crate::ReplInputWaitGuard::enter();
                    crate::maybe_block_in_place(|| ed.read_line())
                };
                match res {
                    Ok(ReadlineResult::Line(line)) => return OrchestrateInputEvent::Line(line),
                    Ok(ReadlineResult::Interrupt) => return OrchestrateInputEvent::Interrupt,
                    Ok(ReadlineResult::HostCommand(_)) => continue,
                    Ok(ReadlineResult::Eof) => return OrchestrateInputEvent::Eof,
                    Err(_) => {
                        self.editor = None;
                        break;
                    }
                }
            }
        }

        if self.is_tty {
            print!("{} ", self.fallback_prompt.bright_cyan());
            let _ = io::stdout().flush();
        }
        let mut input = String::new();
        let read = {
            let _wait_guard = crate::ReplInputWaitGuard::enter();
            crate::maybe_block_in_place(|| io::stdin().read_line(&mut input))
        };
        match read {
            Ok(0) => OrchestrateInputEvent::Eof,
            Ok(_) => {
                OrchestrateInputEvent::Line(crate::input::paste::normalize_paste_payload(&input))
            }
            Err(_) => OrchestrateInputEvent::Interrupt,
        }
    }
}

/// Scripted input source for deterministic unit and integration tests.
pub struct ScriptedOrchestrateSource {
    inputs: VecDeque<OrchestrateInputEvent>,
}

impl ScriptedOrchestrateSource {
    pub fn from_lines<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            inputs: lines
                .into_iter()
                .map(|s| OrchestrateInputEvent::Line(s.into()))
                .collect(),
        }
    }
}

impl OrchestrateInputSource for ScriptedOrchestrateSource {
    fn next_input(&mut self) -> OrchestrateInputEvent {
        self.inputs
            .pop_front()
            .unwrap_or(OrchestrateInputEvent::Eof)
    }
}

fn orchestrator_repl_help(roles: &[AgentRole], concurrency: usize, max_depth: usize) -> String {
    let role_names: Vec<&str> = roles.iter().map(|r| r.name()).collect();
    [
        format!(
            "Orchestrator REPL Commands (roles: {}; concurrency: {concurrency}; max_depth: {max_depth}):",
            role_names.join(", ")
        ),
        "  /help                       — show this help".to_string(),
        "  /orchestrate <task>         — run a multi-agent orchestrated task (alias: /swarm)"
            .to_string(),
        "  /subagent <cmd>             — manage subagents (spawn|list|status|logs|pause|resume|steer|wait|abort|reap)".to_string(),
        "  /agents                     — list active/recent subagents and configured swarm roster"
            .to_string(),
        "  /roles                      — show configured orchestrator roles & all supported roles"
            .to_string(),
        "  /status                     — show orchestrator session & subagent summary".to_string(),
        "  /mode [mode]                — cycle or set execution mode".to_string(),
        "  /yolo [on|off]              — toggle YOLO mode".to_string(),
        "  /clear                      — clear conversation history".to_string(),
        "  !<cmd>                      — run a shell command".to_string(),
        "  @path                       — attach a file to your prompt".to_string(),
        "  /quit, /exit, /q, exit      — abort lingering subagents and exit".to_string(),
    ]
    .join("\n")
}

/// Launch the interactive Orchestrator REPL (`selfware orchestrate`).
pub async fn run_orchestrate_repl(
    mut config: Config,
    ctx: &WorkshopContext,
    opts: OrchestrateOptions,
    quiet: bool,
) -> Result<()> {
    let roles = parse_orchestrate_roles(&opts.roles)?;
    let concurrency = opts.concurrency.clamp(1, 16);
    crate::cli::ensure_interactive_execution_mode_honors_contract(&mut config);

    let supervisor = Arc::new(RunSupervisor::with_max_concurrent(concurrency));
    let mut agent = build_orchestrator_agent(
        config,
        &roles,
        concurrency,
        opts.max_depth,
        opts.timeout_secs,
        Arc::clone(&supervisor),
    )
    .await?;

    if !quiet {
        println!("{}", render_header(ctx));
        println!(
            "{} {} (roles: {} · concurrency: {} · max_depth: {})",
            "🎛️".bright_cyan(),
            "Selfware Orchestrator REPL".bright_cyan().bold(),
            roles
                .iter()
                .map(|r| r.name())
                .collect::<Vec<_>>()
                .join(", "),
            concurrency,
            opts.max_depth
        );
        println!("Type /help for commands, /subagent for lifecycle controls, /quit to exit\n");
    }

    let tool_names = agent.registered_tool_names();
    let mut source = EditorOrStdinOrchestrateSource::new(tool_names);
    run_orchestrate_repl_with_source(&mut agent, &supervisor, &roles, &opts, &mut source).await
}

/// Run the interactive Orchestrator REPL loop against any [`OrchestrateInputSource`].
pub async fn run_orchestrate_repl_with_source(
    agent: &mut Agent,
    supervisor: &Arc<RunSupervisor>,
    roles: &[AgentRole],
    opts: &OrchestrateOptions,
    source: &mut impl OrchestrateInputSource,
) -> Result<()> {
    let concurrency = opts.concurrency.clamp(1, 16);
    let max_depth = opts.max_depth;
    let mut last_task_error: Option<anyhow::Error> = None;

    loop {
        if crate::is_shutdown_requested() {
            println!("\nShutdown requested, exiting orchestrator...");
            break;
        }

        let raw_line = match source.next_input() {
            OrchestrateInputEvent::Eof => break,
            OrchestrateInputEvent::Interrupt => {
                agent.reset_cancellation();
                continue;
            }
            OrchestrateInputEvent::Line(line) => line,
        };

        let normalized = crate::input::paste::normalize_paste_payload(&raw_line);
        let input = normalized.trim();
        if input.is_empty() {
            continue;
        }

        let is_single_line = !input.contains(['\n', '\r']);
        let mut maybe_orchestrated_task: Option<String> = None;

        if is_single_line {
            if command_registry::is_exit_command(input) {
                break;
            }

            if input == "/help" {
                println!("{}", orchestrator_repl_help(roles, concurrency, max_depth));
                continue;
            }

            if input == "/roles" {
                let active: Vec<&str> = roles.iter().map(|r| r.name()).collect();
                println!("Configured orchestrator roles: {}", active.join(", "));
                println!("All supported roles: {VALID_ROLE_NAMES}");
                continue;
            }

            if input == "/agents" {
                println!("{}", agents_and_subagents_status_text(supervisor).await);
                continue;
            }

            if input == "/status" {
                let snapshots = supervisor.list_detailed().await;
                let active = snapshots.iter().filter(|s| !s.status.is_terminal()).count();
                println!(
                    "Orchestrator: model={} · mode={:?} · roles={} · concurrency={} · max_depth={} · subagents={} ({} active)",
                    agent.model(),
                    agent.execution_mode(),
                    roles.iter().map(|r| r.name()).collect::<Vec<_>>().join(","),
                    concurrency,
                    max_depth,
                    snapshots.len(),
                    active
                );
                continue;
            }

            if input == "/clear" {
                agent.clear_conversation();
                println!("Conversation cleared.");
                continue;
            }

            if input == "/yolo" || input.starts_with("/yolo ") {
                let arg = input.strip_prefix("/yolo").map(str::trim).unwrap_or("");
                let next_mode = match arg.to_ascii_lowercase().as_str() {
                    "" | "toggle" => match agent.execution_mode() {
                        ExecutionMode::Yolo => Some(ExecutionMode::Normal),
                        _ => Some(ExecutionMode::Yolo),
                    },
                    "on" | "true" | "1" | "enable" => Some(ExecutionMode::Yolo),
                    "off" | "false" | "0" | "disable" | "normal" => Some(ExecutionMode::Normal),
                    _ => None,
                };
                match next_mode {
                    Some(mode) => {
                        agent.set_execution_mode(mode);
                        println!("Mode: {}", mode.description());
                    }
                    None => println!("Usage: /yolo [on|off]"),
                }
                continue;
            }

            if input == "/mode" || input.starts_with("/mode ") {
                let arg = input.strip_prefix("/mode").map(str::trim).unwrap_or("");
                let next_mode = if arg.is_empty() {
                    Some(agent.cycle_execution_mode())
                } else {
                    ExecutionMode::parse_user_arg(arg).inspect(|&m| {
                        agent.set_execution_mode(m);
                    })
                };
                match next_mode {
                    Some(mode) => println!("Mode: {}", mode.description()),
                    None => {
                        println!("Unknown mode '{arg}' (valid: normal, auto-edit, yolo, daemon)")
                    }
                }
                continue;
            }

            if input == "/subagent" || input.starts_with("/subagent ") {
                match parse_subagent_slash(input) {
                    Ok(action) => {
                        let out = crate::cli::subagent_cmd::execute_subagent_slash_command(
                            action,
                            supervisor,
                            agent.config(),
                        )
                        .await;
                        println!("{out}");
                    }
                    Err(e) => println!("{} {e}", "✗".bright_red()),
                }
                continue;
            }

            if input == "/orchestrate" || input == "/swarm" {
                println!("Usage: /orchestrate <task> (or /swarm <task>)");
                continue;
            }

            maybe_orchestrated_task = if let Some(rest) = input.strip_prefix("/orchestrate ") {
                let trimmed = rest.trim();
                if trimmed.is_empty() {
                    println!("Usage: /orchestrate <task>");
                    continue;
                }
                Some(wrap_orchestrator_task_prompt(trimmed, roles, max_depth))
            } else if let Some(rest) = input.strip_prefix("/swarm ") {
                let trimmed = rest.trim();
                if trimmed.is_empty() {
                    println!("Usage: /swarm <task>");
                    continue;
                }
                Some(wrap_orchestrator_task_prompt(trimmed, roles, max_depth))
            } else {
                None
            };

            if maybe_orchestrated_task.is_none() {
                if let Some(cmd) = input.strip_prefix('!').map(str::trim) {
                    if cmd.is_empty() {
                        println!("Usage: !<command>");
                    } else {
                        let rendered = agent.shell_passthrough(cmd).await;
                        println!("{rendered}");
                    }
                    continue;
                }

                if looks_like_slash_command(input) {
                    reject_unknown_slash_command(input);
                    continue;
                }
            }
        }

        let base_prompt = maybe_orchestrated_task.unwrap_or_else(|| input.to_string());
        let attachments = crate::cli::expand_attachments_for_agent(agent, &base_prompt);
        let final_prompt = if attachments.is_empty() {
            base_prompt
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
            format!(
                "{}{}",
                base_prompt,
                crate::cli::render_attachments(&attachments)
            )
        };

        agent.reset_cancellation();
        agent.activate_tool("subagent");
        agent.authorize_tool_session("subagent");

        let started = Instant::now();
        let run_result = if let Some(timeout_secs) = opts.timeout_secs {
            if timeout_secs == 0 {
                last_task_error = Some(anyhow::Error::new(
                    crate::config::BudgetValidationError::new(
                        "timeout",
                        "orchestrate `--timeout` must be greater than 0 seconds",
                    ),
                ));
                break;
            }
            let limit = Duration::from_secs(timeout_secs);
            let msg = format!("orchestration task timed out after {}s", limit.as_secs());
            agent
                .run_orchestrated_task_bounded(&final_prompt, limit, msg)
                .await
        } else {
            agent.run_task(&final_prompt).await
        };

        match run_result {
            Ok(()) => {
                last_task_error = None;
                let response = agent.last_assistant_response().trim();
                if !response.is_empty() && !output::is_streaming_mode() {
                    println!("{response}");
                }
                println!(
                    "{}",
                    render_interactive_orchestrate_completion(agent, started.elapsed())
                );
            }
            Err(e) => {
                println!(
                    "{} Orchestration failed: {}",
                    "✗".bright_red(),
                    crate::observability::telemetry::redact_secrets(&format!("{e:#}"))
                );
                last_task_error = Some(e);
            }
        }
    }

    supervisor.abort_all().await;
    supervisor.reap_terminal().await;
    agent.teardown_session_resources().await;
    if let Some(err) = last_task_error {
        crate::mark_failure_reported();
        return Err(err);
    }
    if let Some(err) = agent.event_log_persistence_error() {
        return Err(err);
    }
    Ok(())
}

fn orchestrate_earns_clean_banner(agent: &Agent) -> bool {
    crate::cli::earns_task_complete_banner(agent)
        && agent
            .grounding_status()
            .is_none_or(|g| g.warning_note().is_none())
}

fn orchestrate_caveat_reason(agent: &Agent) -> String {
    crate::cli::agent_nonfailure_caveat(agent)
        .or_else(|| agent.grounding_status().and_then(|g| g.warning_note()))
        .unwrap_or_else(|| "outcome not verified clean".to_string())
}

pub(crate) fn render_headless_orchestrate_completion(agent: &Agent, elapsed: Duration) -> String {
    if orchestrate_earns_clean_banner(agent) {
        render_task_complete(elapsed)
    } else {
        format!(
            "{} Finished with caveat ({}) — {}",
            Glyphs::wilt(),
            format_elapsed(elapsed),
            orchestrate_caveat_reason(agent)
        )
    }
}

pub(crate) fn render_interactive_orchestrate_completion(
    agent: &Agent,
    elapsed: Duration,
) -> String {
    if orchestrate_earns_clean_banner(agent) {
        format!("✓ Completed in {}", format_elapsed(elapsed))
    } else {
        format!(
            "⚠ Finished with caveat in {} — {}",
            format_elapsed(elapsed),
            orchestrate_caveat_reason(agent)
        )
    }
}

#[cfg(test)]
mod orchestrate_banner_tests {
    use super::{
        render_headless_orchestrate_completion, render_interactive_orchestrate_completion,
    };
    use crate::agent::failure_mode::{FailureKind, FailureMode, VERIFICATION_NOT_PERFORMED_NOTE};
    use std::time::Duration;

    #[tokio::test]
    async fn orchestrate_banners_and_summary_withhold_clean_completion_on_caveat() {
        let cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
        let mut agent = crate::agent::Agent::new(cfg).await.unwrap();
        let ok: anyhow::Result<()> = Ok(());
        let elapsed = Duration::from_millis(1200);

        // 1. Unclassified Ok(()) must NOT print green "Task complete." or "✓ Completed".
        let unclass_headless = render_headless_orchestrate_completion(&agent, elapsed);
        let unclass_interactive = render_interactive_orchestrate_completion(&agent, elapsed);
        assert!(
            !unclass_headless.contains("Task complete"),
            "{unclass_headless}"
        );
        assert!(
            unclass_headless.contains("Finished with caveat"),
            "{unclass_headless}"
        );
        assert!(
            !unclass_interactive.contains("✓ Completed"),
            "{unclass_interactive}"
        );
        assert!(
            unclass_interactive.contains("Finished with caveat"),
            "{unclass_interactive}"
        );

        // 2. Caveated Ok(()) (e.g. shell-only edit with verification NOT PERFORMED and empty files_changed):
        //    both banners withhold green completion, and `render_text_run_summary_for_agent` propagates caveat!
        let caveated = FailureMode {
            kind: FailureKind::Success,
            evidence: format!("1 shell edit; {VERIFICATION_NOT_PERFORMED_NOTE}"),
            advice: "run tests".to_string(),
            restored_files: Vec::new(),
        };
        assert!(!caveated.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(caveated));

        let summary_text =
            crate::cli::render_text_run_summary_for_agent(&agent, &agent.run_summary(), &ok);
        assert!(
            !summary_text.lines().any(|l| l == "outcome: completed"),
            "orchestrate summary must not print bare outcome: completed on caveat: {summary_text}"
        );
        assert!(
            summary_text.contains("outcome: completed —"),
            "{summary_text}"
        );

        let cav_headless = render_headless_orchestrate_completion(&agent, elapsed);
        let cav_interactive = render_interactive_orchestrate_completion(&agent, elapsed);
        assert!(!cav_headless.contains("Task complete"), "{cav_headless}");
        assert!(
            cav_headless.contains("Finished with caveat"),
            "{cav_headless}"
        );
        assert!(
            !cav_interactive.contains("✓ Completed"),
            "{cav_interactive}"
        );
        assert!(
            cav_interactive.contains("Finished with caveat"),
            "{cav_interactive}"
        );

        // 3. Clean `is_clean_success()` run earns both green banners.
        let clean = FailureMode {
            kind: FailureKind::Success,
            evidence: "1 edit; verification passed".to_string(),
            advice: "-".to_string(),
            restored_files: Vec::new(),
        };
        assert!(clean.is_clean_success());
        agent.set_last_run_failure_mode_for_test(Some(clean));
        let clean_headless = render_headless_orchestrate_completion(&agent, elapsed);
        let clean_interactive = render_interactive_orchestrate_completion(&agent, elapsed);
        assert!(clean_headless.contains("Task complete"), "{clean_headless}");
        assert!(
            clean_interactive.starts_with("✓ Completed in "),
            "{clean_interactive}"
        );
    }

    #[tokio::test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "mock TCP server unreliable under heavy parallelism on Windows CI"
    )]
    async fn orchestrate_timeout_settles_checkpoint_and_lifecycle_consistently_with_cli_outcome() {
        use crate::lifecycle::TaskState;
        use crate::session::checkpoint::TaskStatus;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _exec = crate::test_support::ExecGuard::hold();
        let ws_tmp = tempfile::tempdir().unwrap();
        let ws_canon = crate::safety::checker::normalize_path(ws_tmp.path());
        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon),
            Box::pin(async move {
                // 1. Hung upstream connection under tight timeout: checkpoint journal, task lifecycle,
                //    and returned `Err` all record terminal failure/timeout (never non-terminal).
                let hung_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let hung_addr = hung_listener.local_addr().unwrap();
                let _hung_srv = tokio::spawn(async move {
                    if let Ok((mut sock, _)) = hung_listener.accept().await {
                        let mut buf = [0u8; 512];
                        let _ = sock.read(&mut buf).await;
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                });

                let mut hung_cfg = crate::test_support::mock_agent_config(&format!(
                    "http://127.0.0.1:{}/v1",
                    hung_addr.port()
                ));
                hung_cfg.agent.streaming = false;
                let mut hung_agent = crate::agent::Agent::new(hung_cfg).await.unwrap();
                let timeout_res = hung_agent
                    .run_orchestrated_task_bounded(
                        "What is 2 + 2?",
                        Duration::from_millis(150),
                        "orchestrate run timed out after 1s".to_string(),
                    )
                    .await;
                let err = timeout_res.expect_err("hung endpoint must time out");
                assert!(
                    err.to_string()
                        .contains("orchestrate run timed out after 1s"),
                    "{err:#}"
                );
                assert_eq!(
                    hung_agent.current_checkpoint.as_ref().map(|c| &c.status),
                    Some(&TaskStatus::Failed),
                    "timed-out orchestrate run must mark checkpoint Failed"
                );
                assert_eq!(
                    hung_agent.task_lifecycle_state(),
                    Some(TaskState::Failed),
                    "timed-out orchestrate run must settle lifecycle to Failed (TaskEvent::Timeout) via finish_forced_cancel"
                );

                // 2. Fast natural completion under bounded timeout: checkpoint, lifecycle, and `Ok(())` all agree.
                let fast_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let fast_addr = fast_listener.local_addr().unwrap();
                let _fast_srv = tokio::spawn(async move {
                    while let Ok((mut sock, _)) = fast_listener.accept().await {
                        let mut buf = [0u8; 2048];
                        let _ = sock.read(&mut buf).await;
                        let body = r#"{"id":"1","object":"chat.completion","created":1,"model":"mock","choices":[{"index":0,"message":{"role":"assistant","content":"4"},"finish_reason":"stop"}],"usage":{"prompt_tokens":40000,"completion_tokens":4,"total_tokens":40004}}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });
                let mut fast_cfg = crate::test_support::mock_agent_config(&format!(
                    "http://127.0.0.1:{}/v1",
                    fast_addr.port()
                ));
                fast_cfg.agent.streaming = false;
                let mut fast_agent = crate::agent::Agent::new(fast_cfg).await.unwrap();
                fast_agent
                    .run_orchestrated_task_bounded(
                        "What is 2 + 2?",
                        Duration::from_secs(10),
                        "orchestrate run timed out after 10s".to_string(),
                    )
                    .await
                    .expect("fast task must complete cleanly");
                assert!(
                    matches!(
                        fast_agent.current_checkpoint.as_ref().map(|c| &c.status),
                        Some(TaskStatus::Completed | TaskStatus::CompletedWithCaveat)
                    ),
                    "completed run must preserve terminal completed checkpoint"
                );
                assert!(
                    fast_agent
                        .task_lifecycle_state()
                        .is_some_and(|s| s.is_terminal()),
                    "completed run must reach terminal lifecycle state"
                );
            }),
        )
        .await;
    }

    #[tokio::test]
    async fn orchestrate_repl_propagates_last_failed_task_and_resets_after_later_success() {
        use super::{
            build_orchestrator_agent, default_orchestrate_roles, run_orchestrate_repl_with_source,
            OrchestrateOptions, ScriptedOrchestrateSource,
        };
        use crate::errors::get_exit_code;
        use crate::supervision::RunSupervisor;
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let _exec = crate::test_support::ExecGuard::hold();
        let ws_tmp = tempfile::tempdir().unwrap();
        let ws_canon = crate::safety::checker::normalize_path(ws_tmp.path());

        crate::tools::workspace_root::scope(
            crate::tools::workspace_root::WorkspaceRoot::fixed(ws_canon),
            Box::pin(async move {
                let roles = default_orchestrate_roles();
                let opts = OrchestrateOptions::default();

                // 1. Exiting the REPL (even after inspection slash commands like `/status`)
                //    when the last task failed must return a non-zero error consistently with one-shot mode.
                let mut fail_cfg = crate::test_support::mock_agent_config("http://127.0.0.1:9/v1");
                fail_cfg.agent.streaming = false;
                fail_cfg.retry.max_retries = 0;
                let fail_sup = Arc::new(RunSupervisor::with_max_concurrent(2));
                let mut fail_agent =
                    build_orchestrator_agent(fail_cfg, &roles, 2, 2, None, Arc::clone(&fail_sup))
                        .await
                        .unwrap();
                let mut fail_source = ScriptedOrchestrateSource::from_lines([
                    "Run a task against an unreachable endpoint",
                    "/status",
                    "/quit",
                ]);
                let repl_err = run_orchestrate_repl_with_source(
                    &mut fail_agent,
                    &fail_sup,
                    &roles,
                    &opts,
                    &mut fail_source,
                )
                .await
                .expect_err("orchestrate REPL must return Err when exiting after a failed task");
                assert_ne!(
                    get_exit_code(&repl_err),
                    0,
                    "failed REPL session must yield non-zero exit code: {repl_err:#}"
                );

                // 2. If a task fails (HTTP 400) and a subsequent task in the same REPL session
                //    succeeds (HTTP 200), `last_task_error` resets so `/quit` returns `Ok(())`.
                // 3. If a third session succeeds first and then fails on the final task before EOF,
                //    exiting returns `Err`.
                let seq_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let seq_addr = seq_listener.local_addr().unwrap();
                let _seq_srv = tokio::spawn(async move {
                    while let Ok((mut sock, _)) = seq_listener.accept().await {
                        let mut raw = Vec::with_capacity(32 * 1024);
                        let mut chunk = [0u8; 4096];
                        loop {
                            let n = sock.read(&mut chunk).await.unwrap_or(0);
                            if n == 0 {
                                break;
                            }
                            raw.extend_from_slice(&chunk[..n]);
                            if let Some(hdr_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                let body_start = hdr_end + 4;
                                let hdrs = String::from_utf8_lossy(&raw[..hdr_end]);
                                let expected_body = hdrs
                                    .lines()
                                    .find_map(|l| {
                                        let (k, v) = l.split_once(':')?;
                                        k.trim()
                                            .eq_ignore_ascii_case("content-length")
                                            .then(|| v.trim().parse::<usize>().ok())
                                            .flatten()
                                    })
                                    .unwrap_or(0);
                                if raw.len() >= body_start + expected_body {
                                    break;
                                }
                            }
                        }
                        let req_text = String::from_utf8_lossy(&raw);
                        let last_fail = req_text.rfind("FAIL_THIS_TURN");
                        let last_recover = req_text.rfind("RECOVER_THIS_TURN");
                        let should_fail = match (last_fail, last_recover) {
                            (Some(f), Some(r)) => f > r,
                            (Some(_), None) => true,
                            _ => false,
                        };
                        let (status_line, body) = if should_fail {
                            (
                                "HTTP/1.1 400 Bad Request",
                                r#"{"error":{"message":"synthetic turn failure","type":"invalid_request_error"}}"#,
                            )
                        } else {
                            (
                                "HTTP/1.1 200 OK",
                                r#"{"id":"ok","object":"chat.completion","created":1,"model":"mock","choices":[{"index":0,"message":{"role":"assistant","content":"4"},"finish_reason":"stop"}],"usage":{"prompt_tokens":40000,"completion_tokens":4,"total_tokens":40004}}"#,
                            )
                        };
                        let resp = format!(
                            "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });

                let mut seq_cfg = crate::test_support::mock_agent_config(&format!(
                    "http://127.0.0.1:{}/v1",
                    seq_addr.port()
                ));
                seq_cfg.agent.streaming = false;
                seq_cfg.retry.max_retries = 0;

                // Session 2: fail -> succeed -> /quit => Ok(())
                let recover_sup = Arc::new(RunSupervisor::with_max_concurrent(2));
                let mut recover_agent = build_orchestrator_agent(
                    seq_cfg.clone(),
                    &roles,
                    2,
                    2,
                    None,
                    Arc::clone(&recover_sup),
                )
                .await
                .unwrap();
                let mut recover_source = ScriptedOrchestrateSource::from_lines([
                    "Please FAIL_THIS_TURN",
                    "Now RECOVER_THIS_TURN",
                    "/quit",
                ]);
                run_orchestrate_repl_with_source(
                    &mut recover_agent,
                    &recover_sup,
                    &roles,
                    &opts,
                    &mut recover_source,
                )
                .await
                .expect("later succeeding task in REPL should clear previous failure");

                // Session 3: succeed -> fail -> EOF => Err
                let regress_sup = Arc::new(RunSupervisor::with_max_concurrent(2));
                let mut regress_agent = build_orchestrator_agent(
                    seq_cfg,
                    &roles,
                    2,
                    2,
                    None,
                    Arc::clone(&regress_sup),
                )
                .await
                .unwrap();
                let mut regress_source = ScriptedOrchestrateSource::from_lines([
                    "First RECOVER_THIS_TURN",
                    "Final FAIL_THIS_TURN",
                ]);
                let final_err = run_orchestrate_repl_with_source(
                    &mut regress_agent,
                    &regress_sup,
                    &roles,
                    &opts,
                    &mut regress_source,
                )
                .await
                .expect_err("EOF after final failed task must return Err");
                assert_ne!(get_exit_code(&final_err), 0);
            }),
        )
        .await;
    }
}
