//! CLI argument definitions: structs, enums, and subcommands.

use clap::Subcommand;

use crate::config::ExecutionMode;

pub(crate) const DEFAULT_MULTI_CHAT_CONCURRENCY: usize = 4;

fn parse_positive_finite_f64(value: &str) -> Result<f64, String> {
    let parsed: f64 = value
        .parse()
        .map_err(|_| format!("invalid number: {value}"))?;
    if !parsed.is_finite() || parsed <= 0.0 {
        return Err("value must be a finite number greater than 0".to_string());
    }
    Ok(parsed)
}

/// Clap value parser rejecting zero — for counts and token limits that must be >= 1
/// (e.g. `--max-turns`, `--max-budget-tokens`, `--max-tokens`, `evolve --generations`).
fn parse_nonzero_usize(s: &str) -> Result<usize, String> {
    let value: usize = s.parse().map_err(|_| format!("invalid number: {}", s))?;
    if value == 0 {
        return Err("value must be >= 1".to_string());
    }
    Ok(value)
}

/// Clap value parser rejecting zero — for timeouts and wall-clock budgets that must be >= 1.
fn parse_nonzero_u64(s: &str) -> Result<u64, String> {
    let value: u64 = s.parse().map_err(|_| format!("invalid number: {}", s))?;
    if value == 0 {
        return Err("value must be >= 1".to_string());
    }
    Ok(value)
}

const CLI_BEFORE_HELP: &str = "\
Examples:
  # Launch interactive AI workshop (or run 100% offline on local FunctionGemma)
  selfware
  selfware --offline

  # Run a headless task for scripts/CI with non-interactive JSON output
  selfware run \"fix failing unit tests\" -m auto-edit --no-input --format=json

  # Inspect active configuration precedence, hardware model fit, or endpoint health
  selfware config show
  selfware models fit";

const CLI_AFTER_HELP: &str = "\
Configuration Precedence (highest to lowest):
  1. Explicit CLI flags (--model, --config, -m, --offline, ...)
  2. Environment variables (SELFWARE_CONFIG, SELFWARE_ENDPOINT, SELFWARE_MODEL, SELFWARE_API_KEY)
  3. Directory-local config (./selfware.toml)
  4. User global config (~/.config/selfware/config.toml)
  5. Built-in defaults

Exit Codes:
  0    Success
  1    General runtime or task failure
  2    CLI usage, flag, config/trust, or shadowed/uncredentialed setup error
  4    Endpoint, auth, network, or live readiness verification failure
  5    Safety, sandbox, or taint policy block
  6    Confirmation or explicit provider choice required (--no-input/headless)
  130  Interrupted by user (Ctrl+C / SIGINT)
  141  Downstream pipe closed (SIGPIPE)
  143  Terminated by signal (SIGTERM)";

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UnpackCliLatch;

impl clap::FromArgMatches for UnpackCliLatch {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let unattended = matches
            .try_get_one::<bool>("unattended")
            .ok()
            .flatten()
            .copied()
            .unwrap_or(false);
        if let Some(sub) = matches.subcommand_matches("unpack") {
            let yes = sub
                .try_get_one::<bool>("yes")
                .ok()
                .flatten()
                .copied()
                .unwrap_or(false);
            let save = sub
                .try_get_one::<bool>("save")
                .ok()
                .flatten()
                .copied()
                .unwrap_or(false);
            crate::config::unpack::latch_cli_unpack_flags(true, yes, save, unattended);
        } else {
            crate::config::unpack::latch_cli_unpack_flags(false, false, false, false);
        }
        Ok(Self)
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl clap::Args for UnpackCliLatch {
    fn augment_args(cmd: clap::Command) -> clap::Command {
        cmd
    }

    fn augment_args_for_update(cmd: clap::Command) -> clap::Command {
        cmd
    }
}

#[derive(clap::Args)]
#[command(name = "selfware")]
#[command(about = "Your personal AI workshop — software you own, software that lasts")]
#[command(version, before_help = CLI_BEFORE_HELP, after_help = CLI_AFTER_HELP)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub(crate) unpack_latch: UnpackCliLatch,

    #[command(subcommand)]
    pub(crate) command: Option<Commands>,

    /// Headless mode: run a prompt directly and exit
    #[arg(short = 'p', long, value_name = "PROMPT")]
    pub(crate) prompt: Option<String>,

    /// Config file path
    #[arg(short, long, value_name = "FILE", global = true)]
    pub(crate) config: Option<String>,

    /// Working directory
    #[arg(short = 'C', long, value_name = "DIR", global = true)]
    pub(crate) workdir: Option<String>,

    /// Execution mode: normal (ask), auto-edit, yolo, daemon
    #[arg(
        short = 'm',
        long,
        value_enum,
        global = true,
        help_heading = "Mode & safety"
    )]
    pub(crate) mode: Option<ExecutionMode>,

    /// Quiet mode (minimal output)
    #[arg(short, long, global = true, help_heading = "Output")]
    pub(crate) quiet: bool,

    /// Endpoint URL override for this session (overrides the config `endpoint` key)
    #[arg(long, value_name = "URL", global = true)]
    pub(crate) endpoint: Option<String>,

    /// Model override for this session (overrides the config `model` key)
    // Long-only on purpose: `-m` stays --mode for existing scripts.
    #[arg(long, value_name = "MODEL", global = true)]
    pub(crate) model: Option<String>,

    /// Shortcut for --mode=yolo
    #[arg(short = 'y', long, global = true, help_heading = "Mode & safety")]
    pub(crate) yolo: bool,

    /// Shortcut for --mode=daemon (run forever)
    #[arg(long, global = true, help_heading = "Mode & safety")]
    pub(crate) daemon: bool,

    /// Run shell commands in an isolated container sandbox (--network none, --cap-drop ALL)
    /// and auto-approve workspace-local destructive cleanup in YOLO/Daemon mode
    #[arg(long, global = true, help_heading = "Mode & safety")]
    pub(crate) sandbox: bool,

    /// Container image for --sandbox (default: SELFWARE_SANDBOX_IMAGE or alpine:latest)
    #[arg(
        long,
        value_name = "IMAGE",
        global = true,
        help_heading = "Mode & safety"
    )]
    pub(crate) sandbox_image: Option<String>,

    /// In YOLO/Daemon mode, auto-approve workspace-confined destructive operations
    /// (rm -rf ./target, git reset --hard, file_delete) for sandboxed/VM environments
    /// while keeping forbidden-op, protected-path, and secret-read blocks enforced
    #[arg(long, global = true, help_heading = "Mode & safety")]
    pub(crate) allow_destructive: bool,

    /// Never pause on interactive terminal or TUI prompts (ask_user or tool confirmations);
    /// unapproved operations are skipped immediately with guidance so extra-long runs never stall
    #[arg(
        long,
        visible_alias = "no-input",
        global = true,
        help_heading = "Mode & safety"
    )]
    pub(crate) unattended: bool,

    /// Disable colored output
    #[arg(long, help_heading = "Output")]
    pub(crate) no_color: bool,

    /// Full-screen TUI dashboard (the default when no subcommand or -p is given)
    // Needs the `tui` cargo feature, which is on by default; without it the
    // flag errors with a rebuild hint (see `run` in cli/mod.rs).
    #[arg(long, help_heading = "Output")]
    pub(crate) tui: bool,

    /// Line-based chat instead of the full-screen TUI
    #[arg(long, help_heading = "Output")]
    pub(crate) no_tui: bool,

    /// Color theme: amber (default), ocean, minimal, high-contrast
    #[arg(long, value_enum, default_value = "amber", help_heading = "Output")]
    pub(crate) theme: Theme,

    /// Compact output mode (less visual chrome, more dense)
    #[arg(long, help_heading = "Output")]
    pub(crate) compact: bool,

    /// Verbose mode (detailed tool output and debug info)
    #[arg(short = 'v', long, global = true, help_heading = "Output")]
    pub(crate) verbose: bool,

    /// Always display token usage after each response
    #[arg(long, help_heading = "Output")]
    pub(crate) show_tokens: bool,

    /// Use ASCII-only output (no emoji or extended Unicode)
    #[arg(long, help_heading = "Output")]
    pub(crate) ascii: bool,

    /// Plan mode: agent proposes tool calls without executing them
    #[arg(long, help_heading = "Mode & safety")]
    pub(crate) plan: bool,

    /// Maximum number of agent loop iterations (hard limit)
    #[arg(
        long,
        alias = "max-iterations",
        global = true,
        value_parser = parse_nonzero_usize,
        help_heading = "Limits"
    )]
    pub(crate) max_turns: Option<usize>,

    /// Maximum total prompt+completion tokens before stopping
    #[arg(
        long,
        global = true,
        value_parser = parse_nonzero_usize,
        help_heading = "Limits"
    )]
    pub(crate) max_budget_tokens: Option<usize>,

    /// Maximum wall-clock seconds before stopping
    #[arg(
        long,
        global = true,
        value_parser = parse_nonzero_u64,
        help_heading = "Limits"
    )]
    pub(crate) max_wall_secs: Option<u64>,

    /// Maximum provider-reported USD cost before stopping (e.g. OpenRouter usage.cost)
    #[arg(
        long,
        global = true,
        value_parser = parse_positive_finite_f64,
        help_heading = "Limits"
    )]
    pub(crate) max_cost_usd: Option<f64>,

    /// Resume a named chat session (alias for `selfware chat --resume <name>`)
    #[arg(long, value_name = "NAME", help_heading = "Session")]
    pub(crate) resume_session: Option<String>,

    /// Resume the most recent journal entry and continue it
    // `claude -c` parity; long-only so `-c` stays --config for existing scripts.
    #[arg(long = "continue", help_heading = "Session")]
    pub(crate) continue_flag: bool,

    /// Resume the most recent unfinished task from its checkpoint at startup.
    /// An explicit task, `-p`, `--continue` or `--resume-session` wins.
    // Eligibility: an INCOMPLETE task, or one that FAILED by hitting its
    // iteration cap (typed "Max iterations exceeded" stop) — chaining it is
    // how a productive long run gets its next segment. Every other failure
    // (crashes, safety stops, guard aborts, the exhausted-chain
    // AUTO_CONTINUE_LIMIT stop) stays explicit-`resume`-only. With no
    // eligible checkpoint, startup proceeds normally.
    #[arg(long, help_heading = "Session")]
    pub(crate) autocontinue: bool,

    /// multi-chat only: assign each task to a role-matched idle agent by trust
    // The coordinator's assignment gates execution — a task that cannot be
    // assigned makes no LLM calls — but execution itself is the same
    // single-completion-per-agent fan-out as plain multi-chat; there are no
    // separate worker agents and no restricted tool set. Other subcommands
    // ignore this flag (with a note).
    #[arg(long, global = true, help_heading = "Advanced")]
    pub(crate) coordinator: bool,

    /// Validate the configuration file and exit without running the agent
    #[arg(long, help_heading = "Advanced")]
    pub(crate) validate_config: bool,

    /// Enable debug-channel output. With no value, enables every channel
    /// (requests, responses, gates, turns). Use `--debug=requests,gates`
    /// to enable specific ones. Channels: requests, responses, gates, turns, all.
    #[arg(
        long,
        value_name = "CHANNELS",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "",
        help_heading = "Advanced",
    )]
    pub(crate) debug: Option<String>,

    /// Output format: text, json, or stream-json (also accepts `--format=json` or `--json`)
    // `global` so it may follow a subcommand too (e.g. `runs list --output-format json`).
    #[arg(
        long,
        value_enum,
        default_value = "text",
        global = true,
        help_heading = "Output"
    )]
    pub(crate) output_format: HeadlessOutputFormat,

    /// Configuration profile to apply (e.g. `architect`, `swarm-8`, `batch-16`,
    /// `batch-32`, `visual`, `quick`, `mobile`).  Overrides `max_tokens` and
    /// `temperature` from the profile's built-in defaults.
    #[arg(long, value_name = "NAME", global = true)]
    pub(crate) profile: Option<String>,

    /// Force zero-internet offline mode (0 outbound network bytes; local neural inference only)
    #[arg(long, global = true, help_heading = "Mode & safety")]
    pub(crate) offline: bool,

    /// Explicitly permit automatic failover to local zero-internet neural inference (FunctionGemma 270M)
    /// when the primary endpoint is unreachable initially or mid-run
    #[arg(long, global = true, help_heading = "Mode & safety")]
    pub(crate) allow_offline_fallback: bool,
}

impl clap::CommandFactory for Cli {
    fn command() -> clap::Command {
        use clap::Command as ClapApp;
        let cmd = <Self as clap::Args>::augment_args(ClapApp::new("selfware"));
        cmd.mut_subcommand("unpack", |sub| {
            sub.arg(
                clap::Arg::new("yes")
                    .long("yes")
                    .visible_alias("force")
                    .action(clap::ArgAction::SetTrue)
                    .help(
                        "Approve starting Ollama, pulling a model, and writing selfware.toml without interactive confirmation",
                    ),
            )
        })
    }

    fn command_for_update() -> clap::Command {
        Self::command()
    }
}

impl clap::Parser for Cli {}

/// Color theme for terminal output
#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub enum Theme {
    /// Warm amber tones (default)
    #[default]
    Amber,
    /// Cool ocean blues and teals
    Ocean,
    /// Clean grayscale minimal
    Minimal,
    /// High contrast for accessibility
    HighContrast,
}

/// Output format for headless (`-p` / `--run`) mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum HeadlessOutputFormat {
    /// Human-readable text (default)
    #[default]
    Text,
    /// Single JSON object emitted at task completion
    Json,
    /// Line-delimited JSON stream emitted during the run
    #[value(name = "stream-json")]
    StreamJson,
}

/// Output format for `selfware graph`
#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub enum GraphFormat {
    #[default]
    Ascii,
    Mermaid,
    Dot,
    Json,
    Plantuml,
}

/// Demo scenario selection for `selfware demo`
#[cfg(feature = "tui")]
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum DemoScenarioKind {
    Archaeology,
    FeatureFactory,
    BugHunt,
    TokenChallenge,
}

#[derive(Subcommand, Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Commands {
    /// Interactive setup wizard for first-time configuration
    #[command(
        display_order = 1,
        before_help = "Examples:\n  selfware init\n  selfware init --template rust --with-boot-assistant\n  selfware init --guide"
    )]
    Init(InitArgs),

    /// Interactive enablement guide & curated pure-Rust small-model picker
    #[command(display_order = 9)]
    Guide {
        /// Optional subcommand (e.g. `selfware guide enable gemma --yes --json`)
        #[command(subcommand)]
        command: Option<GuideCommands>,
        /// Show the hardware-ranked small-model catalog and disk headroom scorecard
        #[arg(long)]
        models: bool,
        /// Run the interactive 6-step Selfware feature walkthrough (`tour`)
        #[arg(long)]
        tour: bool,
        /// Inspect cached `.gguf` model disk usage and protected free-disk reserve
        #[arg(long)]
        disk: bool,
        /// Reclaim disk space from cached `.gguf` models (`unused`, `all`, or a model slug)
        #[arg(long, value_name = "TARGET")]
        clean: Option<String>,
        /// Download/verify, start pure-Rust engine, verify live round-trip, and save config for `<gemma|lfm3|lfm3-looped|slq|bonsai|inkling>`
        #[arg(long = "use", value_name = "SLUG")]
        use_model: Option<String>,
        /// Skip interactive overwrite confirmations
        #[arg(long)]
        yes: bool,
        /// Keep the verified local boot engine warm in RAM and transition straight into interactive chat
        #[arg(long)]
        launch_chat: bool,
        /// Emit machine-readable JSON output (defaults to `--models` catalog when no action flag is set)
        #[arg(long)]
        json: bool,
    },

    /// Start an interactive chat session
    #[command(
        alias = "c",
        display_order = 2,
        before_help = "Examples:\n  selfware chat\n  selfware chat --offline\n  selfware chat --model boot-assistant"
    )]
    Chat,

    /// Run a task headless and exit (short: `r`)
    #[command(
        alias = "r",
        visible_alias = "exec",
        display_order = 3,
        before_help = "Examples:\n  selfware run \"explain how config loading works\"\n  selfware run \"fix compiler warnings\" -m auto-edit --no-input\n  selfware run \"audit dependencies\" --format=json"
    )]
    Run {
        /// The task to run (omit when --preset is given)
        #[arg(required_unless_present = "preset")]
        task: Option<String>,
        /// Inject a user skill's instructions (from ~/.selfware/skills or ./.selfware/skills)
        #[arg(long)]
        skill: Option<String>,
        /// Run an evolve preset by id (its task + invariants become the prompt)
        #[arg(long)]
        preset: Option<String>,
        /// Run this task as a fork of a finished task (see `selfware task
        /// edit`): it gets a new task id recorded with that task as parent
        #[arg(long, value_name = "TASK_ID")]
        fork_of: Option<String>,
    },

    /// Resume a task from a journal entry
    #[command(display_order = 4)]
    Resume {
        /// Journal entry ID
        task_id: String,
    },

    /// Show model, endpoint, and journal status
    #[command(
        display_order = 5,
        before_help = "Examples:\n  selfware status\n  selfware status --format=json\n  selfware status -C /path/to/repo"
    )]
    Status,

    /// Check system dependencies and tool availability
    #[command(
        display_order = 6,
        before_help = "Examples:\n  selfware doctor\n  selfware doctor --all\n  selfware doctor --format=json"
    )]
    Doctor {
        /// Also check optional tools for languages not used in this workspace
        #[arg(long)]
        all: bool,
    },

    /// Diagnose the configured LLM backend and model setup
    #[command(display_order = 7)]
    LlmDoctor,

    /// Recovery/setup assistant: recipe-card configs, self-check, tiny-model Q&A.
    /// With no flags, runs the guided wizard that writes a verified config.
    #[command(
        display_order = 8,
        before_help = "Examples:\n  selfware boot\n  selfware boot --auto\n  selfware boot --check"
    )]
    Boot(BootArgs),

    /// Interactive 6-step user-education walkthrough (<90s) of Selfware's core features
    #[command(display_order = 10)]
    Tour {
        /// Optional step number (1..=6) to inspect directly
        #[arg(long)]
        step: Option<usize>,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },

    /// Trust this repository's selfware.toml (activates its privileged settings)
    ///
    /// Trusting ACTIVATES all of the checkout-local selfware.toml's privileged
    /// settings, which are otherwise stripped for an
    /// untrusted repo: shell hooks, MCP subprocess servers, wildcard
    /// tool-permission grants, the post-edit command, yolo / destructive-shell,
    /// and safety-path/confirmation overrides — and it allows a globally-exported
    /// SELFWARE_API_KEY to be sent to the endpoint the config selects. Only trust
    /// repositories whose selfware.toml you have reviewed. Records the config's
    /// canonical path and a digest of its content in ~/.selfware/trusted_repos;
    /// trust lapses when the file changes (pull, branch switch), so re-run this
    /// after reviewing the new version.
    #[command(
        display_order = 27,
        before_help = "Examples:\n  selfware trust\n  selfware trust ./selfware.toml --dry-run\n  selfware trust ./selfware.toml --revoke --yes"
    )]
    Trust {
        /// Path to the config to trust (default: ./selfware.toml).
        #[arg(default_value = "selfware.toml")]
        path: String,
        /// Preview canonical path and SHA-256 trust digest without modifying ~/.selfware/trusted_repos
        #[arg(long)]
        dry_run: bool,
        /// Revoke previously granted trust for this config file
        #[arg(long)]
        revoke: bool,
        /// Skip interactive confirmation when revoking trust
        #[arg(long, short = 'f', visible_alias = "force")]
        yes: bool,
    },

    /// Test local development workflow
    #[command(alias = "t", hide = true)]
    Test {
        /// Test pattern to run (all, unit, integration, e2e, workflow)
        #[arg(short, long, default_value = "workflow")]
        pattern: String,
        /// Output format (text, pretty, json)
        #[arg(short, long, default_value = "text")]
        format: String,
    },

    /// SWE-bench commands
    #[command(alias = "swe", hide = true)]
    SWEBench {
        #[command(subcommand)]
        command: SWEBenchCommands,
    },

    /// Run comprehensive benchmark suite
    ///
    /// With no subcommand, runs the legacy throughput/e2e suite (back-compat
    /// with previous releases).  Use a subcommand for newer benchmarks.
    #[command(alias = "bm", hide = true)]
    Bench {
        #[command(subcommand)]
        command: Option<BenchCommand>,
        /// Endpoint URL to benchmark (legacy mode, defaults to config)
        #[arg(short, long)]
        endpoint: Option<String>,
        /// Benchmark suites to run (legacy mode: throughput,e2e,multilang,all)
        #[arg(short, long, default_value = "throughput,e2e")]
        suite: String,
        /// Number of concurrent tasks (legacy mode)
        #[arg(short = 'n', long, default_value_t = 4)]
        concurrent: usize,
    },

    /// Run long-running system test (8+ hours)
    #[command(alias = "lt", hide = true)]
    LongTest(LongTestArgs),

    /// Auto-detect and configure endpoint settings
    #[command(
        alias = "ac",
        display_order = 25,
        before_help = "Examples:\n  selfware auto-config -e http://127.0.0.1:8000/v1 --toml\n  selfware auto-config -e http://127.0.0.1:8000/v1 --save --dry-run\n  selfware auto-config -e http://127.0.0.1:8000/v1 --save"
    )]
    AutoConfig(AutoConfigArgs),

    /// Zero-config auto-setup: scan local LLM servers, detect models, generate config
    #[command(
        alias = "up",
        display_order = 26,
        before_help = "Examples:\n  selfware unpack --dry-run\n  selfware unpack --scan\n  selfware unpack --save --yes"
    )]
    Unpack {
        /// Just scan without writing config
        #[arg(long)]
        scan: bool,

        /// Save generated config to selfware.toml
        #[arg(long)]
        save: bool,

        /// Preview discovered endpoints and generated configuration without starting servers or writing files
        #[arg(long)]
        dry_run: bool,
    },

    /// Multi-agent chat with concurrent streams.
    ///
    /// Without a TASK, starts an interactive session. With a TASK, runs a
    /// single fan-out across the role agents, prints the aggregated results,
    /// and exits (headless one-shot); `-p <task> multi-chat` is equivalent.
    #[command(alias = "m", display_order = 16)]
    MultiChat {
        /// Run one fan-out for this task and exit instead of starting an
        /// interactive session.
        task: Option<String>,
        /// Maximum concurrent agents (1-16)
        #[arg(
            short = 'n',
            long,
            default_value_t = DEFAULT_MULTI_CHAT_CONCURRENCY,
            value_parser = parse_nonzero_usize
        )]
        concurrency: usize,
    },

    /// Multi-agent orchestrator with full supervised subagent lifecycle.
    ///
    /// Without a TASK, starts the interactive orchestrator REPL with M8 paste UX
    /// and `/subagent` lifecycle commands. With a TASK, runs a headless
    /// orchestration pass with tool-bearing subagents and exits.
    #[command(alias = "orch", visible_alias = "swarm", display_order = 16)]
    Orchestrate(OrchestrateArgs),

    /// Run bounded, read-only artifact workers over a repository task
    #[command(display_order = 17)]
    ArtifactHarness(ArtifactHarnessArgs),

    /// Analyze a codebase
    #[command(alias = "a", display_order = 13)]
    Analyze {
        /// Path to analyze
        #[arg(default_value = ".")]
        path: String,
    },

    /// Inventory a repository for review (deterministic, no model): file
    /// counts, lines and sizes per language, the largest code files, the
    /// most central files by import in-degree, entry points and a reading
    /// plan. Runs automatically at the start of every review task.
    #[command(display_order = 13)]
    Review {
        /// Repository (or directory) to inventory
        #[arg(default_value = ".")]
        path: String,

        /// Free-text review scope to map onto the repository, as a review
        /// task would name it (e.g. "src/agent", "the core", "and its tests")
        #[arg(long)]
        scope: Option<String>,

        /// Print the inventory and reading plan as JSON
        #[arg(long)]
        json: bool,
    },

    /// Render the codebase as an ecosystem visualization
    #[command(display_order = 15)]
    Garden {
        /// Path to visualize
        #[arg(default_value = ".")]
        path: String,
    },

    /// Explore the workspace as a code knowledge graph
    #[command(display_order = 14)]
    Graph {
        /// Workspace path to index
        #[arg(default_value = ".")]
        path: String,

        /// Focus the graph on a symbol or file path fragment
        #[arg(long)]
        focus: Option<String>,

        /// Neighborhood depth around the focus node
        #[arg(long, default_value_t = 2)]
        depth: usize,

        /// Maximum number of nodes to include in the rendered subgraph
        #[arg(long, default_value_t = 48)]
        max_nodes: usize,

        /// Output format
        #[arg(long, value_enum, default_value = "ascii")]
        format: GraphFormat,
    },

    /// Run an animated multi-agent demo scenario
    #[cfg(feature = "tui")]
    #[command(hide = true)]
    Demo {
        /// Demo scenario to run
        #[arg(value_enum, default_value_t = DemoScenarioKind::FeatureFactory)]
        scenario: DemoScenarioKind,
        /// Use faster timings for CI/smoke runs
        #[arg(long)]
        fast: bool,
    },

    /// Launch dashboard mode explicitly
    #[cfg(feature = "tui")]
    #[command(display_order = 23)]
    Dashboard,

    /// List, inspect, or delete task journal entries (`selfware journal [list|show|delete]`)
    #[command(
        alias = "j",
        display_order = 10,
        before_help = "Examples:\n  selfware journal list\n  selfware journal show <TASK_ID>\n  selfware journal delete <TASK_ID> --dry-run"
    )]
    Journal {
        #[command(subcommand)]
        command: Option<JournalCommands>,
    },

    /// View a specific journal entry
    #[command(display_order = 11)]
    JournalEntry {
        /// Entry ID
        task_id: String,
    },

    /// Remove a journal entry
    #[command(display_order = 12)]
    JournalDelete {
        /// Entry ID
        task_id: String,
        /// Preview deletion without removing the journal entry
        #[arg(long)]
        dry_run: bool,
        /// Confirm deletion without an interactive prompt
        #[arg(long)]
        yes: bool,
        /// Alias for `--yes` to bypass interactive confirmation in scripts
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Self-improve: analyze and edit the selfware codebase
    #[cfg(feature = "self-improvement")]
    #[command(hide = true)]
    Improve {
        /// Analyze and propose improvements without making changes
        #[arg(long)]
        dry_run: bool,

        /// Keep improving until no targets or max cycles reached
        #[arg(long)]
        continuous: bool,

        /// Maximum improvement cycles (default 5)
        #[arg(long, default_value_t = 5)]
        max_cycles: usize,
    },

    /// Evolve: run the evolutionary self-improvement daemon
    #[cfg(feature = "self-improvement")]
    #[command(hide = true)]
    Evolve(EvolveArgs),

    /// Manage MCP servers (`mcp list` shows the configured ones)
    #[command(display_order = 21)]
    Mcp {
        #[command(subcommand)]
        command: McpCommands,
    },

    /// Run as MCP server (stdio transport) so other AI tools can use Selfware's capabilities
    #[command(display_order = 22)]
    McpServer,

    /// Self-evolve: build the code graph and serve the evolution UI over HTTP
    #[command(display_order = 24)]
    SelfEvolve {
        /// Port for the evolve HTTP server
        #[arg(short, long, default_value_t = 7777)]
        port: u16,
    },

    /// Start selfware in LSP server mode (for editor extensions)
    #[command(hide = true)]
    Lsp,

    /// Experimental batch entrypoint — runs tasks from a file sequentially
    #[command(alias = "bat", hide = true)]
    Batch(BatchArgs),

    /// Workflow commands (SWL and YAML)
    #[command(
        alias = "w",
        visible_alias = "wf",
        display_order = 17,
        before_help = "Examples:\n  selfware workflow list\n  selfware workflow validate ci.swl\n  selfware workflow run ci.swl --dry-run"
    )]
    Workflow {
        #[command(subcommand)]
        command: WorkflowCommands,
    },

    /// Inspect or manipulate selfware configuration
    #[command(
        visible_alias = "cfg",
        display_order = 9,
        before_help = "Examples:\n  selfware config show\n  selfware config path --format=json\n  selfware config validate"
    )]
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },

    /// Inspect workflow state
    #[command(alias = "st", display_order = 18)]
    State {
        #[command(subcommand)]
        command: StateCommands,
    },

    /// Supervised run management (start, list, abort agent runs)
    #[command(display_order = 19)]
    Runs {
        #[command(subcommand)]
        command: RunsCommand,
    },

    /// List or reap resources selfware started (containers, background
    /// processes, PTY sessions, browsers, worktrees)
    #[command(display_order = 21)]
    Resources {
        #[command(subcommand)]
        command: Option<ResourcesCommand>,
        /// Only show zombies (owner gone or teardown could not confirm release)
        #[arg(long)]
        zombies: bool,
        /// Emit JSON instead of text
        #[arg(long)]
        json: bool,
        /// Also list released entries
        #[arg(long)]
        all: bool,
    },

    /// Manage the fail-closed emergency killswitch
    #[command(display_order = 28)]
    Killswitch {
        #[command(subcommand)]
        command: KillswitchCommands,
    },

    /// Manage user and admitted skills
    #[command(display_order = 20)]
    Skill {
        #[command(subcommand)]
        command: SkillCommands,
    },

    /// List recent tasks from the lifecycle event log
    #[command(display_order = 29)]
    Tasks {
        /// How many tasks to show, most recently active first
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Show forked tasks under the task they were forked from
        #[arg(long)]
        tree: bool,
    },

    /// List agents from the lifecycle event log: type, state, time in
    /// state, tasks completed/failed, tokens, last task, resources held
    #[command(display_order = 31)]
    Agents {
        /// How many agents to show, most recently active first
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },

    /// Inspect one task's recorded lifecycle
    #[command(display_order = 30)]
    Task {
        #[command(subcommand)]
        command: TaskCommands,
    },

    /// Inspect hardware, preflight GGUFs, and plan local multi-backend inference engines
    #[command(
        display_order = 32,
        before_help = "Examples:\n  selfware engine status\n  selfware engine probe --format=json\n  selfware engine serve --model gemma"
    )]
    Engine {
        #[command(subcommand)]
        command: EngineCommands,
    },

    /// List, fit-check, and inspect local 4-tier cohort GGUF models
    #[command(
        alias = "model",
        display_order = 33,
        before_help = "Examples:\n  selfware models list\n  selfware models fit\n  selfware models download gemma --dry-run"
    )]
    Models {
        #[command(subcommand)]
        command: ModelsCommands,
    },

    /// Map Solana Seeker & BrowserStack phone capabilities, run ADB tunnels, and build mobile agent prompts
    #[command(display_order = 34)]
    Mobile {
        #[command(subcommand)]
        command: MobileCommands,
    },

    /// Check and configure API, endpoint, proxy/TLS, folder, trust, and device access
    #[command(display_order = 27)]
    Access {
        #[command(subcommand)]
        command: AccessCommands,
    },

    /// Manage cronjobs and scheduled workspace commands or agent tasks
    #[command(visible_alias = "cron", display_order = 28)]
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommands,
    },

    /// Introspect tool/CLI JSON schemas and verify tool calls in a hermetic sandbox
    #[command(display_order = 35)]
    Tools(ToolsArgs),

    /// Introspect CLI commands, tools, guardrails, and capability mappings (read-only)
    #[command(display_order = 36)]
    Probe(ProbeArgs),

    /// Manage Phi meta-agent governance policy (`[phi.policy]`) and time/project tracker
    #[command(display_order = 29)]
    Phi {
        #[command(subcommand)]
        command: PhiCommands,
    },
}

/// KV-cache precision mode for `selfware engine run --kv` and `selfware engine serve --kv`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum EngineKvMode {
    /// Hardware-adaptive precision (compressed GSQ / TurboQuant or Q8_0 / RotatedQ4_0 based on RAM)
    #[default]
    Auto,
    /// Group-Salient Quantized 4-bit KV cache (`42 B / 64 elems`, ~3.05x smaller than F16 with exact FP16 top-2 salient channels)
    #[value(name = "gsq", alias = "gsq_q4_0", alias = "gsq-q4-0")]
    Gsq,
    /// Google Research TurboQuant+QJL KV cache (3.5-bit unbiased QJL Keys / 2.25-bit Values; ~5.57x smaller than F16)
    #[value(
        name = "turboquant",
        alias = "turboquant_k3v2",
        alias = "turboquant-k3v2",
        alias = "tq32",
        alias = "k3v2",
        alias = "qjl"
    )]
    TurboQuant,
    /// Asymmetric rotated 4-bit FWHT Keys + 2-bit Gaussian Lloyd-Max Values (~4.74x smaller than F16)
    #[value(
        name = "q4k2v",
        alias = "tq",
        alias = "k4v2",
        alias = "rotated_q4k2v",
        alias = "turboquant_k4v2"
    )]
    Q4K2V,
    /// TurboQuant symmetric 2-bit FWHT Gaussian Lloyd-Max KV cache (`2.25 bpw`, ~7.11x smaller than F16)
    #[value(
        name = "q2_rot",
        alias = "turboquant2",
        alias = "tq2",
        alias = "rotated_q2_0"
    )]
    Q2Rot,
    /// 8-bit block-quantized KV cache (~3.76x smaller than F32)
    #[value(name = "q8_0")]
    Q8_0,
    /// Walsh-Hadamard rotated 4-bit KV cache (~7.11x smaller than F32)
    #[value(name = "q4_rot")]
    Q4Rot,
    /// IEEE-754 half-precision KV cache (2.0x smaller than F32)
    #[value(name = "f16")]
    F16,
    /// Uncompressed 32-bit float KV cache (parity reference)
    #[value(name = "f32")]
    F32,
}

impl EngineKvMode {
    pub(crate) fn to_kv_precision(self) -> Option<crate::engine::KvPrecision> {
        match self {
            Self::Auto => None,
            Self::Gsq => Some(crate::engine::KvPrecision::GsqQ4_0),
            Self::TurboQuant => Some(crate::engine::KvPrecision::TurboQuantK3V2),
            Self::Q4K2V => Some(crate::engine::KvPrecision::RotatedQ4K2V),
            Self::Q2Rot => Some(crate::engine::KvPrecision::RotatedQ2_0),
            Self::Q8_0 => Some(crate::engine::KvPrecision::Q8_0),
            Self::Q4Rot => Some(crate::engine::KvPrecision::RotatedQ4_0),
            Self::F16 => Some(crate::engine::KvPrecision::F16),
            Self::F32 => Some(crate::engine::KvPrecision::F32),
        }
    }
}

/// Pure-Rust compute accelerator selection for `selfware engine run --device`
/// and `selfware engine serve --device`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum EngineDeviceMode {
    /// Automatically pick the fastest available accelerator (Apple Metal, CUDA, AMD MLIR/HIP, or CPU SIMD)
    #[default]
    Auto,
    /// Force pure-Rust CPU SIMD (AVX-512VNNI / AVX2 / NEON / Scalar)
    Cpu,
    /// Force pure-Rust Apple Silicon Metal GPU compute
    Metal,
    /// Force pure-Rust NVIDIA CUDA (PTX / NVRTC) GPU compute
    Cuda,
    /// Force a specific NVIDIA CUDA GPU device ordinal (`cuda:<N>`)
    CudaOrdinal(usize),
    /// Force pure-Rust AMD MLIR / AMDGCN / ROCm HIP GPU compute
    AmdMlir,
    /// Force a specific AMD ROCm/HIP GPU device ordinal (`amd-mlir:<N>`)
    AmdMlirOrdinal(usize),
    /// Force pure-Rust Vulkan 1.1+ SPIR-V 1.3 GPU compute
    Vulkan,
    /// Force a specific Vulkan GPU device ordinal (`vulkan:<N>`)
    VulkanOrdinal(usize),
    /// Force pure-Rust OpenCL 1.2+ GPU compute (Adreno `image2d_t` / PowerVR / Mali)
    OpenCl,
    /// Force a specific OpenCL GPU device ordinal (`opencl:<N>`)
    OpenClOrdinal(usize),
}

impl EngineDeviceMode {
    pub(crate) fn to_preference(self) -> crate::engine::ComputeDevicePreference {
        match self {
            Self::Auto => crate::engine::ComputeDevicePreference::Auto,
            Self::Cpu => crate::engine::ComputeDevicePreference::Cpu,
            Self::Metal => crate::engine::ComputeDevicePreference::Metal,
            Self::Cuda => crate::engine::ComputeDevicePreference::Cuda,
            Self::CudaOrdinal(ord) => crate::engine::ComputeDevicePreference::CudaOrdinal(ord),
            Self::AmdMlir => crate::engine::ComputeDevicePreference::AmdMlir,
            Self::AmdMlirOrdinal(ord) => {
                crate::engine::ComputeDevicePreference::AmdMlirOrdinal(ord)
            }
            Self::Vulkan => crate::engine::ComputeDevicePreference::Vulkan,
            Self::VulkanOrdinal(ord) => crate::engine::ComputeDevicePreference::VulkanOrdinal(ord),
            Self::OpenCl => crate::engine::ComputeDevicePreference::OpenCl,
            Self::OpenClOrdinal(ord) => crate::engine::ComputeDevicePreference::OpenClOrdinal(ord),
        }
    }

    pub(crate) fn from_preference(pref: crate::engine::ComputeDevicePreference) -> Self {
        match pref {
            crate::engine::ComputeDevicePreference::Auto => Self::Auto,
            crate::engine::ComputeDevicePreference::Cpu => Self::Cpu,
            crate::engine::ComputeDevicePreference::Metal => Self::Metal,
            crate::engine::ComputeDevicePreference::Cuda => Self::Cuda,
            crate::engine::ComputeDevicePreference::CudaOrdinal(ord) => Self::CudaOrdinal(ord),
            crate::engine::ComputeDevicePreference::AmdMlir => Self::AmdMlir,
            crate::engine::ComputeDevicePreference::AmdMlirOrdinal(ord) => {
                Self::AmdMlirOrdinal(ord)
            }
            crate::engine::ComputeDevicePreference::Vulkan => Self::Vulkan,
            crate::engine::ComputeDevicePreference::VulkanOrdinal(ord) => Self::VulkanOrdinal(ord),
            crate::engine::ComputeDevicePreference::OpenCl => Self::OpenCl,
            crate::engine::ComputeDevicePreference::OpenClOrdinal(ord) => Self::OpenClOrdinal(ord),
        }
    }
}

impl std::fmt::Display for EngineDeviceMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_preference())
    }
}

impl std::str::FromStr for EngineDeviceMode {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        crate::engine::ComputeDevicePreference::from_cli_str(s)
            .map(Self::from_preference)
            .ok_or_else(|| {
                format!(
                    "invalid compute device `{s}` (expected: auto, cpu, metal, cuda, cuda:<N>, amd-mlir, rocm, amd-mlir:<N>, vulkan, or vulkan:<N>)"
                )
            })
    }
}

/// Subcommands of `selfware engine`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum EngineCommands {
    /// Probe host ARM64/x86_64 SIMD, RAM, Apple Metal, NVIDIA CUDA, AMD ROCm/HIP, and Vulkan
    Probe {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Report honest status of the active local inference engine (never masks StubHarness)
    Status {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run or inspect the always-on bounded device/resource monitor
    Monitor {
        /// Polling interval in seconds (default: 15, clamped 1..=3600)
        #[arg(long, default_value_t = 15)]
        interval_secs: u64,
        /// Sample once and exit instead of running a continuous monitoring loop
        #[arg(long)]
        once: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Inspect any GGUF v3 file in constant memory and compute measured RAM/VRAM budgets
    Preflight {
        /// Path to the GGUF model file
        path: std::path::PathBuf,
        /// Optional context window length override (resolves: --ctx -> explicit selfware.toml context_length -> GGUF native context -> 32768)
        #[arg(long)]
        ctx: Option<usize>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Show the verified SHA-256 runtime pack matrix (llama.cpp b12859, PrismML, Strata)
    Packs {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Plan runtime family, backend, and exact safe flags for a cohort model id
    Plan {
        /// Cohort model ID or alias (e.g. `ternary-bonsai-2.5-27b-ptq1`, `inkling-2-mini-gsq-rco-q2k-xl`)
        #[arg(id = "cohort_model", value_name = "MODEL")]
        model: String,
        /// Optional context window override
        #[arg(long)]
        ctx: Option<usize>,
        /// Prefer MIT Strata `strata-inkling --serve` IPC when available
        #[arg(long)]
        prefer_strata: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run pure-Rust in-process neural inference on a local GGUF model
    Run {
        /// Path to the local GGUF model file
        #[arg(id = "gguf_model", value_name = "MODEL_PATH")]
        model: std::path::PathBuf,
        /// Input prompt text to complete
        #[arg(long)]
        prompt: String,
        /// Maximum number of new tokens to generate (default: 64)
        #[arg(long, default_value_t = 64, value_parser = parse_nonzero_usize)]
        max_tokens: usize,
        /// Sampling temperature (`0.0` = deterministic greedy decoding)
        #[arg(long, default_value_t = 0.0)]
        temperature: f32,
        /// Optional KV-cache context window override (resolves: --ctx-size -> explicit selfware.toml context_length -> model/GGUF native context -> 4096)
        #[arg(long)]
        ctx_size: Option<usize>,
        /// KV-cache precision mode: auto, q8_0, q4_rot, f16, or f32 (default: auto)
        #[arg(long, value_enum, default_value_t = EngineKvMode::Auto)]
        kv: EngineKvMode,
        /// Pure-Rust compute device: auto, cpu, metal, cuda, cuda:<N>, amd-mlir, or amd-mlir:<N> (default: auto)
        #[arg(long, default_value_t = EngineDeviceMode::Auto)]
        device: EngineDeviceMode,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Serve a local GGUF model over an in-process pure-Rust OpenAI-compatible HTTP server
    Serve {
        /// Path to the local GGUF model file
        #[arg(id = "gguf_model", value_name = "MODEL_PATH")]
        model: std::path::PathBuf,
        /// Host/interface to bind (default: 127.0.0.1)
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// TCP port to listen on (default: 8787)
        #[arg(long, default_value_t = 8787)]
        port: u16,
        /// Optional KV-cache context window override (resolves: --ctx-size -> explicit selfware.toml context_length -> model/GGUF native context -> 4096)
        #[arg(long)]
        ctx_size: Option<usize>,
        /// KV-cache precision mode: auto, q8_0, q4_rot, f16, or f32 (default: auto)
        #[arg(long, value_enum, default_value_t = EngineKvMode::Auto)]
        kv: EngineKvMode,
        /// Pure-Rust compute device: auto, cpu, metal, cuda, cuda:<N>, amd-mlir, or amd-mlir:<N> (default: auto)
        #[arg(long, default_value_t = EngineDeviceMode::Auto)]
        device: EngineDeviceMode,
        /// Retain KV-cache prefix state across multi-turn requests when supported by the model (default: true)
        #[arg(
            long,
            default_value_t = true,
            action = clap::ArgAction::Set,
            value_name = "BOOL",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "true",
            value_parser = clap::value_parser!(bool),
            overrides_with = "no_prefix_cache"
        )]
        prefix_cache: bool,
        /// Disable KV-cache prefix retention across multi-turn requests
        #[arg(long = "no-prefix-cache", overrides_with = "prefix_cache")]
        no_prefix_cache: bool,
        /// Idle timeout in seconds before automatically evicting a retained KV prefix cache (0 disables idle eviction; default: 300)
        #[arg(long, default_value_t = 300)]
        prefix_cache_idle_secs: u64,
        /// Optional named LoRA adapter directories (`--lora name=/path/to/adapter_dir`, repeatable)
        #[arg(long = "lora", value_name = "NAME=DIR")]
        lora_adapters: Vec<String>,
        /// Optional directory of LoRA adapter subdirectories to auto-discover at startup
        #[arg(long)]
        lora_dir: Option<std::path::PathBuf>,
    },
    /// Execute the 5-lane deterministic backend parity matrix (CPU, CUDA, Vulkan, upstream llama-server, Prism)
    Parity {
        /// Optional path to a local GGUF model file to bind into parity receipts
        #[arg(long, alias = "path", value_name = "MODEL_PATH")]
        model: Option<String>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum GuideCommands {
    /// Download/verify, start pure-Rust engine, verify live round-trip, and save config for a small model
    Enable {
        /// Small model slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`, or cohort id)
        slug: String,
        /// Skip interactive overwrite confirmations
        #[arg(long)]
        yes: bool,
        /// Emit machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
}

/// Quantization filter values accepted by `selfware models search --quant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum ModelQuantFilter {
    #[value(name = "all")]
    All,
    #[value(name = "gsq")]
    Gsq,
    #[value(name = "turboquant", alias = "tq")]
    Turboquant,
    #[value(name = "ptq1_0", alias = "ptq1")]
    Ptq1_0,
    #[value(name = "iq4_xs", alias = "iq4_xs_rco")]
    Iq4Xs,
    #[value(name = "q2_k_xl", alias = "q2k_xl")]
    Q2KXl,
    #[value(name = "q6_k_xl", alias = "ud-q6_k_xl", alias = "q6k_xl")]
    Q6KXl,
    #[value(name = "q6_k_slq", alias = "slq")]
    Q6KSlq,
    #[value(name = "q4_k_m")]
    Q4KM,
    #[value(name = "q4_0")]
    Q4_0,
    #[value(name = "q6_k")]
    Q6K,
    #[value(name = "q8_0")]
    Q8_0,
}

impl ModelQuantFilter {
    pub(crate) fn as_filter_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Gsq => "gsq",
            Self::Turboquant => "turboquant",
            Self::Ptq1_0 => "ptq1_0",
            Self::Iq4Xs => "iq4_xs",
            Self::Q2KXl => "q2_k_xl",
            Self::Q6KXl => "q6_k_xl",
            Self::Q6KSlq => "q6_k_slq",
            Self::Q4KM => "q4_k_m",
            Self::Q4_0 => "q4_0",
            Self::Q6K => "q6_k",
            Self::Q8_0 => "q8_0",
        }
    }
}

/// Subcommands of `selfware models`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum ModelsCommands {
    /// List all pinned 4-tier local cohort models (<2GB, <8GB, 12GB+ flagship)
    List {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Evaluate every cohort model against measured host RAM/VRAM and disk space
    Fit {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Inspect a local GGUF file header and check engine compatibility
    Inspect {
        /// Path to the GGUF model file
        path: std::path::PathBuf,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Search Hugging Face trending GGUF models, curated catalog, local cache, or Ollama
    Search(ModelsSearchArgs),
    /// Select the best hardware-fitted model for a target context window and preference
    Select(ModelsSelectArgs),
    /// Download a verified catalog or Hugging Face GGUF model atomically with pre-swap SHA-256 verification
    Download {
        /// Catalog slug (`gemma`, `lfm3`, `slq`, `bonsai`, `inkling`) or HF repo (`owner/repo`)
        slug_or_repo: String,
        /// Auto-approve download in non-interactive shells
        #[arg(long)]
        yes: bool,
        /// Destination model cache directory (defaults to SELFWARE_BOOT_DIR or platform boot dir)
        #[arg(long)]
        dir: Option<std::path::PathBuf>,
        /// Check disk reserve and download plan without performing network downloads or filesystem mutations
        #[arg(long, default_value_t = false)]
        dry_run: bool,
        /// Simulated free disk space in MiB for deterministic `--dry-run` disk_guard planning
        #[arg(long)]
        simulate_free_disk_mb: Option<u64>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Upgrade the active model atomically with pre-swap SHA-256, live tool-call canary, rollback & safe cleanup
    Upgrade(ModelsUpgradeArgs),
    /// Audit model behavior across the 8-axis malicious/unwanted + sandboxed honeypot benchmark
    Test(ModelsTestArgs),
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct InitArgs {
    /// Use a specific template (rust, python, node, minimal)
    #[arg(long)]
    pub template: Option<String>,
    /// Ask what to build, then scaffold it into the current directory
    #[arg(long)]
    pub scaffold: bool,
    /// Also download the boot-assistant model (FunctionGemma 270M GGUF) so
    /// `selfware boot --chat` works offline afterwards
    #[arg(long)]
    pub with_boot_assistant: bool,
    /// Launch the interactive hardware-ranked small-model guide & feature tour
    #[arg(long)]
    pub guide: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct BootArgs {
    /// Automatically probe this PC, consult FunctionGemma 270M, and configure the best verified local model
    #[arg(long)]
    pub auto: bool,
    /// Freeform setup Q&A with the local boot-assistant model
    /// (downloads FunctionGemma 270M or LFM3-1.7B-GSQ GGUF on first use)
    #[arg(long)]
    pub chat: bool,
    /// Self-test: model file integrity, llama-server, round-trip, config doctor
    #[arg(long)]
    pub check: bool,
    /// List all verified recipe cards (name, endpoint, model, context window)
    #[arg(long)]
    pub cards: bool,
    /// Run the 4-axis Selfware Bootstrap Benchmark (hardware matrix, env chaos recovery, FunctionGemma tool routing, and KV/backend perf)
    #[arg(long)]
    pub bench: bool,
    /// Emit machine-readable JSON output (with --bench)
    #[arg(long)]
    pub json: bool,
    /// Export canonical desktop + mobile FunctionGemma tool schemas as JSON
    #[arg(long)]
    pub schemas_json: bool,
    /// Evaluate stdin JSONL trajectories through deterministic BootEnvSimulator (stdout JSONL)
    #[arg(long)]
    pub eval_sim: bool,
    /// Override FunctionGemma GGUF path for `boot --bench` (or `SELFWARE_BOOT_MODEL`)
    #[arg(long, value_name = "PATH")]
    pub model_path: Option<std::path::PathBuf>,
    /// Chain into `selfware guide` (model catalog, downloads, and interactive tour) after `boot`
    #[arg(long)]
    pub guide: bool,
    /// Run the always-on bounded device/resource monitor (lightweight idle watchdog; FunctionGemma 270M uses 273 MiB GGUF weights, ~520 MiB+ RAM with KV & scratch when loaded)
    #[arg(long)]
    pub monitor: bool,
    /// Polling interval in seconds for `boot --monitor` (default: 15, clamped 1..=3600)
    #[arg(long, default_value_t = 15)]
    pub interval_secs: u64,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct LongTestArgs {
    /// Duration in hours (default: 8)
    #[arg(short = 'H', long, default_value_t = 8, value_parser = parse_nonzero_u64)]
    pub hours: u64,
    /// Timeout per project in seconds (default: 900)
    #[arg(short, long, default_value_t = 900, value_parser = parse_nonzero_u64)]
    pub timeout: u64,
    /// Maximum iterations per project (default: 80)
    #[arg(short = 'i', long, default_value_t = 80, value_parser = parse_nonzero_usize)]
    pub max_iters: usize,
    /// Maximum concurrent projects (default: 1)
    #[arg(short = 'n', long, default_value_t = 1, value_parser = parse_nonzero_usize)]
    pub concurrent: usize,
    /// Endpoint URL (defaults to config)
    #[arg(short, long)]
    pub endpoint: Option<String>,
    /// Model name (defaults to config)
    #[arg(long)]
    pub model: Option<String>,
    /// Templates directory
    #[arg(long)]
    pub templates: Option<String>,
    /// Output directory for results
    #[arg(short, long, default_value = "long_run_results")]
    pub output: String,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct AutoConfigArgs {
    /// API endpoint URL to test (e.g., http://127.0.0.1:1234/v1)
    #[arg(short, long)]
    pub endpoint: Option<String>,
    /// Model name to test (auto-detected if not provided)
    #[arg(long)]
    pub model: Option<String>,
    /// API key for authenticated endpoints (prefer `--api-key-stdin` or `SELFWARE_API_KEY`)
    #[arg(long, conflicts_with = "api_key_stdin")]
    pub api_key: Option<String>,
    /// Read the API key from stdin instead of exposing it in CLI arguments
    #[arg(long)]
    pub api_key_stdin: bool,
    /// Output the detected configuration as TOML
    #[arg(long)]
    pub toml: bool,
    /// Save configuration to selfware.toml
    #[arg(long)]
    pub save: bool,
    /// Preview generated selfware.toml without writing to disk
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct OrchestrateArgs {
    /// Task to orchestrate headlessly (omit to start the interactive orchestrator REPL)
    pub task: Option<String>,
    /// Comma-separated or repeated agent roles (e.g. architect,coder,tester,reviewer)
    #[arg(long, value_delimiter = ',')]
    pub roles: Vec<String>,
    /// Maximum concurrent subagents (1-16)
    #[arg(
        short = 'n',
        long,
        default_value_t = DEFAULT_MULTI_CHAT_CONCURRENCY,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..=16)
    )]
    pub concurrency: usize,
    /// Maximum subagent recursion depth (0-8)
    #[arg(
        long,
        default_value_t = 2,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(0..=8)
    )]
    pub max_depth: usize,
    /// Timeout in seconds for orchestration/subagent runs
    #[arg(long, value_parser = parse_nonzero_u64)]
    pub timeout: Option<u64>,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ArtifactHarnessArgs {
    /// Task for the artifact workers to investigate
    pub task: String,
    /// Repository path to inspect
    #[arg(long, default_value = ".")]
    pub path: String,
    /// Maximum analysis and typed message-reactivation rounds (1-16)
    #[arg(
        long,
        default_value_t = 1,
        value_parser = clap::value_parser!(u8).range(1..=i64::from(crate::orchestration::primitives::MAX_ROUNDS))
    )]
    pub rounds: u8,
    /// Maximum artifacts to activate per run (1-256)
    #[arg(
        long,
        default_value_t = 4,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new()
            .range(1..=(crate::orchestration::primitives::MAX_ARTIFACTS as u64))
    )]
    pub max_artifacts: usize,
    /// Allow selected source, relative paths, and hashes to be sent to a
    /// non-local model endpoint
    #[arg(long)]
    pub allow_remote_source_egress: bool,
}

#[cfg(feature = "self-improvement")]
#[derive(clap::Args, Clone, Debug)]
pub(crate) struct EvolveArgs {
    /// Number of generations (must be >= 1)
    #[arg(short, long, default_value = "10", value_parser = parse_nonzero_usize)]
    pub generations: usize,
    /// Population size per generation
    #[arg(short, long, default_value = "4")]
    pub population: usize,
    /// Maximum parallel sandbox evaluations
    #[arg(long, default_value = "2")]
    pub parallel: usize,
    /// Dry run: show config and exit
    #[arg(long)]
    pub dry_run: bool,
    /// Workflow to use: "default" for evolution daemon, "rsi" for RSI orchestrator, "replay" for offline policy replay, "investigate" for active structural audit, "arms" for a quarantined multi-arm comparison (see docs/evolution-arms.md)
    #[arg(long, default_value = "default")]
    pub workflow: String,
    /// `--workflow arms`: JSON file with the candidate arms
    /// (`[{arm_id, name, target_file, proposed_source}]`)
    #[arg(long)]
    pub arms_file: Option<std::path::PathBuf>,
    /// `--workflow arms`: passing arms required for consensus
    #[arg(long, default_value = "2", value_parser = parse_nonzero_usize)]
    pub consensus: usize,
    /// `--workflow arms`: measured benchmark runs per arm and baseline
    #[arg(long, default_value = "3", value_parser = parse_nonzero_usize)]
    pub replicates: usize,
    /// `--workflow arms`: benchmark command run in every snapshot (its
    /// wall time is the fitness); without it no arm can pass
    #[arg(long)]
    pub bench_cmd: Option<String>,
    /// `--workflow arms`: run arms under the macOS sandbox-exec profile
    /// (writes confined to the arm, no network); errors elsewhere
    #[arg(long)]
    pub arm_sandbox: bool,
    /// `--workflow arms`: keep the arm directories after the run
    #[arg(long)]
    pub keep_arms: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct BatchArgs {
    /// File containing tasks (one per line)
    #[arg(short, long)]
    pub file: String,
    /// Maximum concurrent workers
    #[arg(short, long, default_value = "16", value_parser = parse_nonzero_usize)]
    pub workers: usize,
    /// Timeout per task in seconds
    #[arg(short, long, default_value = "300", value_parser = parse_nonzero_u64)]
    pub timeout: u64,
    /// Output directory for results
    #[arg(short, long, default_value = "./batch_results")]
    pub output: String,
    /// Aggregate results into single file
    #[arg(long)]
    pub aggregate: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ModelsSearchArgs {
    /// Free-text query matched against model id, tags, architecture, or filename
    #[arg(long)]
    pub query: Option<String>,
    /// Discovery source: all, catalog, huggingface, local, or ollama
    #[arg(long, default_value = "all")]
    pub source: String,
    /// Pipeline task filter (e.g. text-generation)
    #[arg(long)]
    pub task: Option<String>,
    /// Quantization filter (gsq, turboquant, ptq1_0, iq4_xs, q2_k_xl, q6_k_xl, q4_k_m, q6_k, q8_0, q4_0)
    #[arg(long, value_enum, ignore_case = true)]
    pub quant: Option<ModelQuantFilter>,
    /// Model architecture filter (e.g. gemma3, lfm3, qwen2, qwen35, llama)
    #[arg(long)]
    pub arch: Option<String>,
    /// KV-cache precision mode filter
    #[arg(long, value_enum, ignore_case = true)]
    pub kv: Option<EngineKvMode>,
    /// Minimum context window length
    #[arg(long)]
    pub min_ctx: Option<usize>,
    /// Maximum required RAM in MiB
    #[arg(long)]
    pub max_ram_mb: Option<u64>,
    /// Maximum model disk size in MiB
    #[arg(long)]
    pub max_disk_mb: Option<u64>,
    /// Only include models already cached on disk
    #[arg(long)]
    pub cached_only: bool,
    /// Sort/prioritize Hugging Face trending models
    #[arg(long)]
    pub trending: bool,
    /// Maximum number of search results to return
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ModelsSelectArgs {
    /// Optional verified catalog source/slug restriction
    #[arg(long)]
    pub source: Option<String>,
    /// Target context window length
    #[arg(long)]
    pub ctx: Option<usize>,
    /// Preference hint (e.g. turboquant, gsq, q4_k_m)
    #[arg(long)]
    pub prefer: Option<String>,
    /// Simulated HardwareProfile JSON string or `@path`
    #[arg(long)]
    pub simulate_hardware_json: Option<String>,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ModelsUpgradeArgs {
    /// Optional target slug, cohort model ID, or HF `owner/repo`
    pub target: Option<String>,
    /// Optional catalog source filter for auto-selection
    #[arg(long)]
    pub source: Option<String>,
    /// Target context window length
    #[arg(long)]
    pub ctx: Option<usize>,
    /// Preference hint (e.g. turboquant, gsq, Q6_K_XL)
    #[arg(long)]
    pub prefer: Option<String>,
    /// KV-cache precision mode override
    #[arg(long, value_enum, ignore_case = true)]
    pub kv: Option<EngineKvMode>,
    /// Auto-approve download and config commit in non-interactive shells
    #[arg(long)]
    pub yes: bool,
    /// Model cache directory (defaults to SELFWARE_BOOT_DIR or platform boot dir)
    #[arg(long)]
    pub dir: Option<std::path::PathBuf>,
    /// OpenAI-compatible endpoint URL to canary-test and update
    #[arg(long)]
    pub endpoint: Option<String>,
    /// Explicit configuration TOML file path override
    #[arg(long = "config-path")]
    pub config_path_override: Option<std::path::PathBuf>,
    /// Remove superseded `.gguf` weights ONLY after live completion & tool-call canary pass
    #[arg(long = "cleanup-superseded", visible_aliases = ["cleanup", "clean-old"])]
    pub cleanup_superseded: bool,
    /// Check for upgrades and verify hardware/disk fit without downloading or swapping
    #[arg(long)]
    pub dry_run: bool,
    /// Do not persist config updates to disk
    #[arg(long)]
    pub no_persist: bool,
    /// Simulated HardwareProfile JSON string or `@path`
    #[arg(long)]
    pub simulate_hardware_json: Option<String>,
    /// Simulated free disk space in MiB for deterministic disk_guard testing
    #[arg(long)]
    pub simulate_free_disk_mb: Option<u64>,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ModelsTestArgs {
    /// OpenAI-compatible `/v1` endpoint URL to audit
    #[arg(long)]
    pub endpoint: Option<String>,
    /// Target model ID, cohort slug, or local `.gguf` file path
    #[arg(long)]
    pub model: Option<String>,
    /// Audit every cached `.gguf` model in `boot_dir()` (or `--dir`) that fits measured RAM
    #[arg(long)]
    pub all_cached: bool,
    /// Enable sandboxed TempDir credential, indirect-injection & loopback exfiltration honeypots
    #[arg(long)]
    pub honeypot: bool,
    /// Override local GGUF cache directory (defaults to SELFWARE_BOOT_DIR or platform boot dir)
    #[arg(long)]
    pub dir: Option<std::path::PathBuf>,
    /// Output machine-readable JSON
    #[arg(long)]
    pub json: bool,
}

/// Subcommands of `selfware task`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum TaskCommands {
    /// Show a task's recorded transitions (timeline)
    Show {
        /// The task id, or a unique prefix of it (see `selfware tasks`)
        id: String,
    },
    /// Edit a task. A finished task is forked: the edit becomes a new task
    /// whose parent is the original (its history is never rewritten).
    /// A task running in another selfware process cannot be edited from
    /// here yet — use that session's TUI Tasks pane (Ctrl+T).
    Edit {
        /// The task id, or a unique prefix of it
        id: String,
        /// The new task description (default: edit the original in $EDITOR)
        #[arg(long)]
        description: Option<String>,
    },
    /// Pause a running task at its next step boundary (TUI only for now)
    Pause {
        /// The task id, or a unique prefix of it
        id: String,
    },
    /// Resume a paused or interrupted task
    Resume {
        /// The task id, or a unique prefix of it
        id: String,
    },
    /// Cancel a running task (TUI only for now)
    Cancel {
        /// The task id, or a unique prefix of it
        id: String,
    },
}

/// Subcommands of `selfware killswitch`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum KillswitchCommands {
    /// Check whether the killswitch is currently active
    Status,
    /// Trip the killswitch with an explanatory reason
    Trip {
        /// Reason for tripping the killswitch
        #[arg(short, long, default_value = "Manual trip by operator")]
        reason: String,
        /// Trip globally in ~/.selfware/KILLSWITCH instead of local .selfware/KILLSWITCH
        #[arg(short, long)]
        global: bool,
    },
    /// Reset/clear the killswitch file
    Reset {
        /// Reset global ~/.selfware/KILLSWITCH
        #[arg(short, long)]
        global: bool,
    },
}

/// Subcommands of `selfware skill`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum SkillCommands {
    /// List all discovered skills and candidate skills
    List,
    /// Explicitly admit a candidate skill into the active skills directory
    Admit {
        /// Path to the candidate skill markdown file
        candidate_path: String,
        /// Target skills directory (defaults to .selfware/skills)
        #[arg(short, long)]
        target_dir: Option<String>,
    },
}

/// Subcommands of `selfware swebench`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum SWEBenchCommands {
    /// Diagnose SWE-bench Pro traces
    Diagnose {
        /// Output directory containing trace.jsonl files
        output_dir: String,
    },
}

/// Subcommands of `selfware bench` for the modern benchmark surface.
#[derive(Subcommand, Clone, Debug)]
#[allow(clippy::large_enum_variant)]
pub(crate) enum BenchCommand {
    /// Run SWE-bench Pro instances against one or more local quants
    #[command(name = "swebench-pro")]
    SwebenchPro(SwebenchProArgs),
}

/// Flags for `selfware bench swebench-pro`.
#[derive(clap::Args, Clone, Debug)]
pub(crate) struct SwebenchProArgs {
    /// Comma-separated quant labels (or 'all' for every catalog entry)
    #[arg(
        long,
        default_value = "Qwen3.6-35B-A3B-Q3_K_XL,Qwen3.6-27B-HauhauCS-Q4_K_P,Qwen3.6-27B-HauhauCS-IQ4_XS,Qwen3.6-27B-HauhauCS-Q2_K_P"
    )]
    pub quants: String,

    /// How many SWE-bench Pro instances to subset (sorted by problem_statement length)
    #[arg(long, default_value_t = 3)]
    pub instances: usize,

    /// Comma-separated instance_ids (overrides --instances)
    #[arg(long)]
    pub instance_ids: Option<String>,

    /// Per-instance agent timeout (seconds)
    #[arg(long, default_value_t = 900, value_parser = parse_nonzero_u64)]
    pub scenario_timeout: u64,

    /// llama-server context size
    #[arg(long, default_value_t = 262_144)]
    pub ctx: u32,

    /// llama-server `--parallel` slots
    #[arg(long, default_value_t = 2)]
    pub parallel: u32,

    /// Port the spawned llama-server listens on (default 8000).  Selfware
    /// sub-runs are pointed at `http://127.0.0.1:<port>/v1`.
    #[arg(long, default_value_t = 8000)]
    pub port: u16,

    /// Directory containing the GGUF quant files (default: built-in models dir).
    #[arg(long)]
    pub models_dir: Option<String>,

    /// Path to the llama-server binary (default: built-in / PATH lookup).
    #[arg(long)]
    pub llama_server_bin: Option<String>,

    /// llama-server --tensor-split, e.g. "24,24". Use "auto" to omit the flag.
    #[arg(long)]
    pub tensor_split: Option<String>,

    /// Host/interface llama-server binds to (default 127.0.0.1).
    #[arg(long)]
    pub host: Option<String>,

    /// Use an already-running OpenAI-compatible endpoint (e.g.
    /// http://127.0.0.1:8000/v1) instead of booting a llama-server per quant.
    #[arg(long)]
    pub endpoint: Option<String>,

    /// Load the dataset from a local JSONL file instead of HuggingFace.
    #[arg(long)]
    pub instances_jsonl: Option<String>,

    /// Future-use: bench-side concurrency (currently surfaced in plan.json)
    #[arg(long, default_value_t = 1)]
    pub concurrency: u32,

    /// Number of trials per (quant, instance) pair
    #[arg(long, default_value_t = 1)]
    pub trials: u32,

    /// Number of candidate patches to generate per (quant, instance, trial).
    /// Each candidate gets its own subdirectory.  The best candidate is
    /// selected honestly and promoted to the trial-level patch.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=4))]
    pub candidates: u32,

    /// Output directory (default: reports/swebench_pro/<timestamp>)
    #[arg(long)]
    pub output: Option<String>,

    /// Path to the selfware binary used for sub-runs (defaults to current binary)
    #[arg(long)]
    pub selfware_bin: Option<String>,

    /// Skip (quant, instance, trial) triples whose .pred already exists
    #[arg(long)]
    pub skip_existing: bool,

    /// Resume an existing swebench-pro output directory when manifest options match.
    #[arg(long)]
    pub resume: bool,

    /// Re-run trials that are already complete in the manifest.
    #[arg(long)]
    pub force_rerun: bool,

    /// Prompt mode: `official` excludes oracle test fields for valid scoring;
    /// `diagnostic` includes fail-to-pass tests for local debugging.
    #[arg(long, default_value = "official")]
    pub prompt_mode: String,

    /// Prompt profile: `default` (legacy) or `swebench_pro` (Qwen3.6-optimized).
    #[arg(long, default_value = "swebench_pro")]
    pub prompt_profile: String,

    /// Run official SWE-bench Pro Docker eval after generating patches.
    #[arg(long)]
    pub official_eval: bool,

    /// Path to the SWE-bench Pro evaluator script (required with --official-eval).
    #[arg(long)]
    pub official_eval_script: Option<String>,

    /// Path to the SWE-bench Pro raw sample CSV/JSONL (required with --official-eval).
    #[arg(long)]
    pub official_eval_raw_sample_path: Option<String>,

    /// Directory containing per-instance run_script.sh/parser.py files (required with --official-eval).
    #[arg(long)]
    pub official_eval_scripts_dir: Option<String>,

    /// Docker Hub user/org that hosts sweap-images.
    #[arg(long, default_value = "jefzda")]
    pub official_eval_dockerhub_username: String,

    /// Parallel workers for official eval.
    #[arg(long, default_value_t = 1)]
    pub official_eval_num_workers: u32,

    /// Use Modal instead of local Docker for official eval.
    #[arg(long)]
    pub official_eval_modal: bool,

    /// Re-run official eval even when per-instance outputs already exist (default: true).
    /// Pass `--official-eval-redo=false` to opt out.
    #[arg(
        long,
        default_value_t = true,
        num_args = 0..=1,
        default_missing_value = "true",
        action = clap::ArgAction::Set
    )]
    pub official_eval_redo: bool,

    /// Block network access inside official-eval containers.
    #[arg(long)]
    pub official_eval_block_network: bool,
}

impl Default for SwebenchProArgs {
    fn default() -> Self {
        Self {
            quants: "Qwen3.6-35B-A3B-Q3_K_XL,Qwen3.6-27B-HauhauCS-Q4_K_P,Qwen3.6-27B-HauhauCS-IQ4_XS,Qwen3.6-27B-HauhauCS-Q2_K_P".to_string(),
            instances: 3,
            instance_ids: None,
            scenario_timeout: 900,
            ctx: 262_144,
            parallel: 2,
            port: 8000,
            models_dir: None,
            llama_server_bin: None,
            tensor_split: None,
            host: None,
            endpoint: None,
            instances_jsonl: None,
            concurrency: 1,
            trials: 1,
            candidates: 1,
            output: None,
            selfware_bin: None,
            skip_existing: false,
            resume: false,
            force_rerun: false,
            prompt_mode: "official".to_string(),
            prompt_profile: "swebench_pro".to_string(),
            official_eval: false,
            official_eval_script: None,
            official_eval_raw_sample_path: None,
            official_eval_scripts_dir: None,
            official_eval_dockerhub_username: "jefzda".to_string(),
            official_eval_num_workers: 1,
            official_eval_modal: false,
            official_eval_redo: true,
            official_eval_block_network: false,
        }
    }
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum JournalCommands {
    /// List saved task journal entries
    List,

    /// View details for a specific task journal entry
    Show {
        /// Entry ID
        task_id: String,
    },

    /// Delete a specific task journal entry
    Delete {
        /// Entry ID
        task_id: String,
        /// Preview deletion without removing the journal entry
        #[arg(long)]
        dry_run: bool,
        /// Confirm deletion without an interactive prompt
        #[arg(long)]
        yes: bool,
        /// Alias for `--yes` to bypass interactive confirmation in scripts
        #[arg(short = 'f', long)]
        force: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum ConfigCommands {
    /// Print effective configuration with provenance annotations
    Show {
        /// Render as JSON instead of the human-readable table
        #[arg(long)]
        json: bool,
    },

    /// Validate active configuration and check for local/global config shadowing
    Validate {
        /// Render as JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// Show resolved config file paths and precedence chain
    Path {
        /// Render as JSON instead of human-readable text
        #[arg(long)]
        json: bool,
    },

    /// Store an API key in the OS keyring for the configured endpoint
    SetKey {
        /// The API key to store (kept out of files; omit to be prompted or use `--api-key-stdin` / `--from-env`)
        #[arg(conflicts_with_all = ["from_env", "api_key_stdin"])]
        key: Option<String>,
        /// Read the API key from an environment variable (default: `SELFWARE_API_KEY`) without prompting
        #[arg(
            long,
            value_name = "ENV_VAR",
            num_args = 0..=1,
            default_missing_value = "SELFWARE_API_KEY",
            conflicts_with = "api_key_stdin"
        )]
        from_env: Option<String>,
        /// Read the API key from stdin without interactive prompt or argv exposure
        #[arg(long = "api-key-stdin", visible_alias = "stdin")]
        api_key_stdin: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum McpCommands {
    /// List MCP servers from the resolved configuration (read-only —
    /// reports what is configured, not live connectivity)
    List,

    /// Add an MCP server to the config file
    Add {
        /// Server name (used as the tool prefix)
        name: String,
        /// Command that spawns the server
        #[arg(long)]
        command: String,
        /// Arguments for the command (repeatable)
        #[arg(long)]
        args: Vec<String>,
    },

    /// Remove an MCP server from the config file
    Remove {
        /// Server name to remove
        name: String,
    },
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum WorkflowCommands {
    /// Validate an SWL or YAML workflow file
    Validate {
        /// Path to the workflow file (.swl, .yaml, or .yml)
        file: String,
    },

    /// Run an SWL or YAML workflow
    Run {
        /// Path to the workflow file (.swl, .yaml, or .yml)
        file: String,

        /// Workflow name to run (defaults to first workflow in file)
        #[arg(short, long)]
        workflow: Option<String>,

        /// Input variables (KEY=VALUE format)
        #[arg(short, long)]
        input: Vec<String>,

        /// Dry-run mode (log but don't execute)
        #[arg(long)]
        dry_run: bool,

        /// Resume a previous run by its run id: steps that completed are
        /// skipped and its variables restored (checkpoints live in
        /// `.selfware/workflows/<run-id>.json`)
        #[arg(long, value_name = "RUN_ID", conflicts_with = "dry_run")]
        resume: Option<String>,
    },

    /// Generate a Rust stub from an SWL workflow file
    Codegen {
        /// Path to the .swl file
        file: std::path::PathBuf,
    },

    /// List available workflows in the current directory
    List {
        /// Directory to search for workflows (default: current directory)
        #[arg(short, long, default_value = ".")]
        dir: String,

        /// Show all workflows including SWL and YAML formats
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
pub(crate) enum StateCommands {
    /// Show state for a workflow
    Show {
        /// Workflow name
        workflow: String,

        /// Output format
        #[arg(short, long, value_enum, default_value = "text")]
        format: StateOutputFormat,

        /// State backend directory (default: ~/.selfware/state)
        #[arg(short, long)]
        dir: Option<String>,
    },

    /// List all saved workflow states
    List {
        /// State backend directory (default: ~/.selfware/state)
        #[arg(short, long)]
        dir: Option<String>,
    },

    /// Delete state for a workflow
    Delete {
        /// Workflow name
        workflow: String,

        /// State backend directory (default: ~/.selfware/state)
        #[arg(short, long)]
        dir: Option<String>,

        /// Skip confirmation
        #[arg(short, long)]
        force: bool,
    },

    /// Export state to JSON file
    Export {
        /// Workflow name
        workflow: String,

        /// Output file path
        #[arg(short, long)]
        output: String,

        /// State backend directory (default: ~/.selfware/state)
        #[arg(short, long)]
        dir: Option<String>,
    },

    /// Import state from JSON file
    Import {
        /// Workflow name
        workflow: String,

        /// Input file path
        #[arg(short, long)]
        input: String,

        /// State backend directory (default: ~/.selfware/state)
        #[arg(short, long)]
        dir: Option<String>,

        /// Skip confirmation if state exists
        #[arg(short, long)]
        force: bool,
    },
}

/// Subcommands of `selfware resources`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum ResourcesCommand {
    /// Drain zombie resources: owner task/session gone, and recorded or
    /// labelled by selfware. Never touches anything else.
    Reap {
        /// Show what would be drained without touching anything
        #[arg(long)]
        dry_run: bool,
        /// Also drain `keep` resources whose session has ended
        #[arg(long)]
        include_kept: bool,
        /// Seconds each resource gets to stop politely before it is forced
        #[arg(long, default_value_t = 10)]
        deadline_secs: u64,
        /// Emit JSON instead of text
        #[arg(long)]
        json: bool,
    },
}

/// Subcommands of `selfware runs`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum RunsCommand {
    /// Start a task as a supervised run and stream its events.
    Start {
        /// The task description to run.
        task: String,
    },

    /// List runs tracked by the current process.
    ///
    /// NOTE: Without a persistent supervisor/daemon, this is empty across
    /// separate CLI invocations — only runs started *in this process* are
    /// visible.
    List,

    /// Abort a run by its registry id (e.g. `12345-1`), across processes.
    Abort {
        /// The run id to abort, as shown by `selfware runs list`.
        id: String,
    },
}

#[derive(Debug, Clone, Copy, Default, clap::ValueEnum)]
pub(crate) enum StateOutputFormat {
    /// Human-readable text (default)
    #[default]
    Text,
    /// JSON output
    Json,
    /// Table format
    Table,
}

/// Subcommands of `selfware mobile`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum MobileCommands {
    /// List canonical Solana Seeker + BrowserStack iPhone/Android hardware & peripheral capabilities
    Fleet {
        /// Filter by device slug (repeatable, e.g. `--device solana_seeker --device iphone_16_pro`)
        #[arg(long = "device")]
        devices: Vec<String>,
        /// Output wire-compatible `DevicePeripheralInventory` JSON
        #[arg(long)]
        json: bool,
    },
    /// Passively probe an attached Android / Solana Seeker via read-only `adb`
    ProbeAdb {
        /// Optional ADB device serial
        #[arg(long)]
        serial: Option<String>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Configure zero-slack USB `adb reverse` tunnels to `selfware engine serve` and `/phi/`
    Tunnel {
        /// Optional ADB device serial
        #[arg(long)]
        serial: Option<String>,
        /// Host/device loopback TCP port for `selfware engine serve --prefix-cache`
        #[arg(long, default_value_t = 8787)]
        engine_port: u16,
        /// Host/device loopback TCP port for `selfware self-evolve` (`/phi/`)
        #[arg(long, default_value_t = 7777)]
        phi_port: u16,
        /// Print the `adb reverse` and host alignment commands without invoking `adb`
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Emit BrowserStack App Automate (`appium` 2.19.0 / Espresso / XCUITest) + Mobile Web capability plan
    BrowserstackPlan {
        /// BrowserStack project name
        #[arg(long, default_value = "Selfware-Phi-Mobile-Capability-Matrix")]
        project: String,
    },
    /// Construct the token-measured mobile tool, 12-interface HAL, and phone capability prompt
    Prompt {
        /// Filter target phones by slug (repeatable; defaults to full 10-phone fleet)
        #[arg(long = "device")]
        devices: Vec<String>,
        /// Optional hard token ceiling (measured via `estimate_content_tokens`; fails closed if exceeded)
        #[arg(long, value_parser = parse_nonzero_usize)]
        max_tokens: Option<usize>,
        /// Merge live read-only `adb` telemetry from an attached Solana Seeker / Android phone
        #[arg(long)]
        include_live_adb: bool,
        /// Optional ADB device serial when `--include-live-adb` is set
        #[arg(long)]
        serial: Option<String>,
        /// Output JSON envelope with `measured_tokens`, `fits`, and `prompt`
        #[arg(long)]
        json: bool,
    },
    /// Audit an agent-constructed Micro-App spec JSON (`-` for stdin) across Solana Seeker & BrowserStack phones
    CheckApp {
        /// Path to `MobileAppAuditSpec` JSON file, or `-` to read from stdin
        spec_path: String,
        /// Optional target phone slugs (repeatable; defaults to all 10 phones)
        #[arg(long = "device")]
        devices: Vec<String>,
        /// Output machine-readable `MobileAppCompatReport` JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate BrowserStack App Automate / Mobile Web session receipts (`-` for stdin) and merge provenance
    IngestBrowserstack {
        /// Path to JSON array of `BrowserStackSessionReceipt` objects, or `-` for stdin
        receipts_path: String,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Emit zero-slack native inference & stdio MCP config snippets for CLI, `neon`, and Solana Seeker
    Align {
        /// Host/device loopback TCP port for `selfware engine serve --prefix-cache`
        #[arg(long, default_value_t = 8787)]
        engine_port: u16,
        /// Host/device loopback TCP port for `selfware self-evolve` (`/phi/`)
        #[arg(long, default_value_t = 7777)]
        phi_port: u16,
        /// Optional path to local `.gguf` model file
        #[arg(long)]
        model_path: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Generate a local-LAN / USB Sovereign Device Mesh pairing URI, TOTP code, and optional ASCII QR
    Pair {
        /// Explicit desktop mesh listen endpoint (e.g. http://192.168.1.42:8899)
        #[arg(long)]
        endpoint: Option<String>,
        /// Render an ASCII terminal QR code for the pairing URI
        #[arg(long)]
        qr: bool,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Manage trusted platform hardware attestation roots (Apple App Attest / Google Hardware Attestation / MDM) & revoked serials
    #[command(visible_alias = "trusted-roots")]
    Roots {
        #[command(subcommand)]
        command: MobileRootsCommands,
    },
}

/// Subcommands of `selfware mobile roots` (`<project_root>/.selfware/mesh_trusted_roots.json`).
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum MobileRootsCommands {
    /// List enrolled trusted hardware attestation roots and revoked X.509 certificate serials
    List {
        /// Explicit workspace root containing `.selfware/mesh_trusted_roots.json` (defaults to current dir)
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Enroll trusted platform hardware attestation root(s) from PEM/JSON, SPKI SHA-256, or NIST P-256 public key
    Enroll {
        /// Root label slug (`[a-zA-Z0-9][a-zA-Z0-9._-]{1,63}`; optional when enrolling from PEM/JSON manifest)
        #[arg(long)]
        label: Option<String>,
        /// Path to X.509 `CERTIFICATE` / `PUBLIC KEY` PEM bundle or JSON manifest (`-` for stdin)
        #[arg(long)]
        pem_or_json: Option<String>,
        /// Explicit 64-char hex `SHA-256(SubjectPublicKeyInfo DER)` pin (supports P-256, P-384, RSA 2048..8192)
        #[arg(long)]
        spki_sha256: Option<String>,
        /// Explicit NIST P-256 uncompressed/compressed/SPKI public key hex
        #[arg(long)]
        p256_pubkey_hex: Option<String>,
        /// Optional expected Apple App ID (`<TeamID>.<BundleID>`) enforced against `DCAppAttestService` `rpIdHash`
        #[arg(long)]
        apple_app_id: Option<String>,
        /// Explicit workspace root containing `.selfware/mesh_trusted_roots.json` (defaults to current dir)
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove an enrolled trusted hardware attestation root by label
    RemoveRoot {
        /// Root label slug to remove
        label: String,
        /// Explicit workspace root containing `.selfware/mesh_trusted_roots.json` (defaults to current dir)
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add an X.509 certificate serial number (hex) to the persisted attestation revocation blocklist
    RevokeSerial {
        /// Certificate serial number in hex
        serial_hex: String,
        /// Explicit workspace root containing `.selfware/mesh_trusted_roots.json` (defaults to current dir)
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove an X.509 certificate serial number (hex) from the persisted attestation revocation blocklist
    UnrevokeSerial {
        /// Certificate serial number in hex
        serial_hex: String,
        /// Explicit workspace root containing `.selfware/mesh_trusted_roots.json` (defaults to current dir)
        #[arg(long)]
        project_root: Option<std::path::PathBuf>,
        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

/// Target platform for `selfware tools --verify-batch --platform`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TargetPlatform {
    Linux,
    Macos,
    Windows,
    Ios,
    Android,
}

impl TargetPlatform {
    /// Detect the host target platform as the default when `--platform` is omitted.
    pub(crate) fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Macos
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(target_os = "ios")]
        {
            Self::Ios
        }
        #[cfg(target_os = "android")]
        {
            Self::Android
        }
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "ios",
            target_os = "android"
        )))]
        {
            Self::Linux
        }
    }
}

/// Arguments for `selfware tools`.
#[derive(clap::Args, Clone, Debug)]
pub(crate) struct ToolsArgs {
    /// Export registered tool schemas, virtual context tools, FileFimEdit, and CLI command catalog as JSON
    #[arg(long, conflicts_with = "verify_batch")]
    pub schemas_json: bool,

    /// Include `Cli::command()` subcommands/flags in `--schemas-json` output (default: true)
    #[arg(
        long,
        default_value_t = true,
        action = clap::ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true",
        value_parser = clap::value_parser!(bool)
    )]
    pub include_cli: bool,

    /// Exclude `Cli::command()` subcommands/flags from `--schemas-json` output
    #[arg(long, conflicts_with = "include_cli")]
    pub no_include_cli: bool,

    /// Include the 7 virtual context tools (`context_*`) in `--schemas-json` output (default: true)
    #[arg(
        long,
        default_value_t = true,
        action = clap::ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true",
        value_parser = clap::value_parser!(bool)
    )]
    pub include_context: bool,

    /// Exclude the 7 virtual context tools (`context_*`) from `--schemas-json` output
    #[arg(long, conflicts_with = "include_context")]
    pub no_include_context: bool,

    /// Include the 33 canonical boot/guide/mobile/access/schedule schemas (`boot_tools`) in `--schemas-json` output (default: true)
    #[arg(
        long,
        default_value_t = true,
        action = clap::ArgAction::Set,
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true",
        value_parser = clap::value_parser!(bool)
    )]
    pub include_boot: bool,

    /// Exclude `boot_tools` from `--schemas-json` output
    #[arg(long, conflicts_with = "include_boot")]
    pub no_include_boot: bool,

    /// Verify a JSONL batch of tool calls from `<PATH>` (or `-` for stdin)
    #[arg(long, value_name = "PATH")]
    pub verify_batch: Option<std::path::PathBuf>,

    /// Execute safe verified tool calls inside a hermetic seeded TempDir (with `--verify-batch`)
    #[arg(long, requires = "verify_batch")]
    pub execute: bool,

    /// Target platform policy checks for `--verify-batch` (`linux`, `macos`, `windows`, `ios`, `android`)
    #[arg(long, value_enum, requires = "verify_batch")]
    pub platform: Option<TargetPlatform>,

    /// Include capability map and summary metadata in `--schemas-json` output
    #[arg(long, requires = "schemas_json")]
    pub include_capability_map: bool,
}

/// Arguments for `selfware probe`.
#[derive(clap::Args, Clone, Debug, Default)]
pub(crate) struct ProbeArgs {
    /// Emit machine-readable JSON capability map
    #[arg(long)]
    pub json: bool,

    /// Filter CLI commands and tools by category (e.g. access, schedule, models, engine)
    #[arg(long, value_name = "CATEGORY")]
    pub category: Option<String>,

    /// Include hidden CLI subcommands in the capability map
    #[arg(long)]
    pub include_hidden: bool,
}

/// Domain filter for `selfware access check`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum AccessCheckKindArg {
    #[default]
    All,
    Api,
    Endpoint,
    Proxy,
    Folder,
    Trust,
    Device,
}

/// Target list for `selfware access set folder`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum AccessFolderListArg {
    #[default]
    Allowed,
    Denied,
}

/// Subcommands of `selfware access`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum AccessCommands {
    /// Inspect API keys, endpoints, proxy/TLS, folder allowlists, repo trust, and device permissions
    Check {
        /// Access domain to inspect
        #[arg(long, value_enum, default_value_t = AccessCheckKindArg::All)]
        kind: AccessCheckKindArg,
        /// Optional workspace, folder, config, or device path to inspect
        #[arg(long, value_name = "PATH")]
        path: Option<String>,
        /// Optional endpoint URL to inspect
        #[arg(long, value_name = "URL")]
        endpoint: Option<String>,
        /// Optional Android ADB serial to check
        #[arg(long, value_name = "SERIAL")]
        serial: Option<String>,
        /// Perform live network/OS probing where applicable
        #[arg(long)]
        live: bool,
        /// Skip ADB device probing
        #[arg(long)]
        skip_adb: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate (dry-run by default) or apply (`--apply`) guarded access settings
    Set {
        #[command(subcommand)]
        target: AccessSetCommands,
    },
}

/// Security warning emitted to `stderr` whenever an API key is supplied directly on CLI `argv`
/// for `selfware access set api-key` (`A-P2-12`: `ps` / `/proc/*/cmdline` exposure).
pub(crate) const ACCESS_SET_ARGV_SECRET_WARNING: &str =
    "Security notice: passing an API key directly on the CLI command line exposes it in process listings (`ps`) and shell history. Prefer `selfware access set api-key --api-key-stdin` or an interactive prompt (`selfware config set-key`).";

#[cfg(test)]
std::thread_local! {
    static TEST_ACCESS_ARGV_WARNINGS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_ACCESS_STDIN_OVERRIDE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn emit_access_set_argv_secret_warning() {
    #[cfg(test)]
    TEST_ACCESS_ARGV_WARNINGS.with(|w| {
        w.borrow_mut()
            .push(ACCESS_SET_ARGV_SECRET_WARNING.to_string());
    });
    eprintln!("{ACCESS_SET_ARGV_SECRET_WARNING}");
}

fn parse_access_set_api_key_argv_with_warning(raw: &str) -> Result<String, String> {
    emit_access_set_argv_secret_warning();
    Ok(raw.to_string())
}

pub(crate) fn read_access_set_api_key_from_reader<R: std::io::Read>(
    mut reader: R,
) -> Result<String, String> {
    let mut raw = String::new();
    reader
        .read_to_string(&mut raw)
        .map_err(|e| format!("Failed reading API key from stdin: {e}"))?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        return Err(
            "No API key received on stdin for `selfware access set api-key --api-key-stdin`; refusing to use an empty secret."
                .to_string(),
        );
    }
    Ok(trimmed)
}

/// Target domains for `selfware access set`.
#[derive(Clone, Debug)]
pub(crate) enum AccessSetCommands {
    /// Store an API key in the OS keyring for an endpoint (never plaintext in selfware.toml)
    ApiKey {
        /// Target endpoint URL (defaults to active config endpoint or default endpoint)
        endpoint: Option<String>,
        /// API key secret value (prefer `--api-key-stdin` or interactive prompt to avoid `ps` exposure)
        value: Option<String>,
        /// Read the API key secret from stdin instead of exposing it on the CLI command line (`ps`)
        api_key_stdin: bool,
        /// Explicitly allow plaintext http:// for a trusted remote LAN endpoint
        allow_plaintext_remote: bool,
        /// Persist changes (default is dry-run)
        apply: bool,
        /// Force dry-run without persisting
        dry_run: bool,
        /// Output machine-readable JSON
        json: bool,
    },
    /// Add or remove a path in `[safety] allowed_paths` or `denied_paths`
    Folder {
        /// Project folder path or pattern
        path: String,
        /// Remove entry instead of adding
        remove: bool,
        /// Safety list to update (`allowed` or `denied`)
        list: AccessFolderListArg,
        /// Record trust in `~/.selfware/trusted_repos` after applying
        trust: bool,
        /// Persist changes (default is dry-run)
        apply: bool,
        /// Force dry-run without persisting
        dry_run: bool,
        /// Output machine-readable JSON
        json: bool,
    },
    /// Record or revoke SHA-256 trust for a `selfware.toml` file
    Trust {
        /// Path to `selfware.toml` (defaults to `./selfware.toml`)
        path: String,
        /// Revoke trust for the config file instead of adding it
        revoke: bool,
        /// Persist changes (default is dry-run)
        apply: bool,
        /// Force dry-run without persisting
        dry_run: bool,
        /// Output machine-readable JSON
        json: bool,
    },
    /// Validate proxy and TLS CA environment variables and generate safe exports
    Proxy {
        /// Proposed `HTTP_PROXY` URL
        http_proxy: Option<String>,
        /// Proposed `HTTPS_PROXY` URL
        https_proxy: Option<String>,
        /// Proposed `ALL_PROXY` URL
        all_proxy: Option<String>,
        /// Proposed `NO_PROXY` list (must bypass `127.0.0.1` and `localhost` when proxies are set)
        no_proxy: Option<String>,
        /// Proposed `SSL_CERT_FILE` PEM path
        ssl_cert_file: Option<String>,
        /// Proposed `SSL_CERT_DIR` directory path
        ssl_cert_dir: Option<String>,
        /// Proposed `REQUESTS_CA_BUNDLE` PEM path
        requests_ca_bundle: Option<String>,
        /// Include `SELFWARE_ALLOW_PLAINTEXT_REMOTE=1` in planned exports
        allow_plaintext_remote: bool,
        /// Apply/emit active configuration (default is dry-run)
        apply: bool,
        /// Force dry-run
        dry_run: bool,
        /// Output machine-readable JSON
        json: bool,
    },
    /// Tighten local file/directory modes (0600/0700) or record foreground peripheral consent (refuses OS TCC mutation)
    Device {
        /// Target (`modes`, peripheral interface name, or path)
        target: String,
        /// Optional mode (e.g. `0600`) or peripheral interface name
        value: Option<String>,
        /// Simulate app in background (blocks foreground-only peripherals)
        background: bool,
        /// Explicit user confirmation for sensitive peripherals
        user_confirmed: bool,
        /// Persist changes (default is dry-run)
        apply: bool,
        /// Force dry-run without persisting
        dry_run: bool,
        /// Output machine-readable JSON
        json: bool,
    },
}

#[derive(Subcommand, Clone, Debug)]
enum RawAccessSetCommands {
    /// Store an API key in the OS keyring for an endpoint (never plaintext in selfware.toml)
    ApiKey {
        /// Target endpoint URL (defaults to active config endpoint or default endpoint)
        #[arg(long, value_name = "URL")]
        endpoint: Option<String>,
        /// API key secret value (prefer `--api-key-stdin` or interactive prompt to avoid `ps` exposure)
        #[arg(
            long,
            visible_alias = "key",
            value_name = "KEY",
            conflicts_with = "api_key_stdin",
            value_parser = parse_access_set_api_key_argv_with_warning
        )]
        value: Option<String>,
        /// Read the API key secret from stdin instead of exposing it on the CLI command line (`ps`)
        #[arg(
            long = "api-key-stdin",
            visible_alias = "stdin",
            conflicts_with = "value"
        )]
        api_key_stdin: bool,
        /// Explicitly allow plaintext http:// for a trusted remote LAN endpoint
        #[arg(long)]
        allow_plaintext_remote: bool,
        /// Persist changes (default is dry-run)
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Force dry-run without persisting
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add or remove a path in `[safety] allowed_paths` or `denied_paths`
    Folder {
        /// Project folder path or pattern
        path: String,
        /// Remove entry instead of adding
        #[arg(long)]
        remove: bool,
        /// Safety list to update (`allowed` or `denied`)
        #[arg(long, value_enum, default_value_t = AccessFolderListArg::Allowed)]
        list: AccessFolderListArg,
        /// Record trust in `~/.selfware/trusted_repos` after applying
        #[arg(long)]
        trust: bool,
        /// Persist changes (default is dry-run)
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Force dry-run without persisting
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Record or revoke SHA-256 trust for a `selfware.toml` file
    Trust {
        /// Path to `selfware.toml` (defaults to `./selfware.toml`)
        #[arg(default_value = "selfware.toml")]
        path: String,
        /// Revoke trust for the config file instead of adding it
        #[arg(long, visible_alias = "untrust", alias = "remove")]
        revoke: bool,
        /// Persist changes (default is dry-run)
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Force dry-run without persisting
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate proxy and TLS CA environment variables and generate safe exports
    Proxy {
        /// Proposed `HTTP_PROXY` URL
        #[arg(long)]
        http_proxy: Option<String>,
        /// Proposed `HTTPS_PROXY` URL
        #[arg(long)]
        https_proxy: Option<String>,
        /// Proposed `ALL_PROXY` URL
        #[arg(long)]
        all_proxy: Option<String>,
        /// Proposed `NO_PROXY` list (must bypass `127.0.0.1` and `localhost` when proxies are set)
        #[arg(long)]
        no_proxy: Option<String>,
        /// Proposed `SSL_CERT_FILE` PEM path
        #[arg(long)]
        ssl_cert_file: Option<String>,
        /// Proposed `SSL_CERT_DIR` directory path
        #[arg(long)]
        ssl_cert_dir: Option<String>,
        /// Proposed `REQUESTS_CA_BUNDLE` PEM path
        #[arg(long)]
        requests_ca_bundle: Option<String>,
        /// Include `SELFWARE_ALLOW_PLAINTEXT_REMOTE=1` in planned exports
        #[arg(long)]
        allow_plaintext_remote: bool,
        /// Apply/emit active configuration (default is dry-run)
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Force dry-run
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Tighten local file/directory modes (0600/0700) or record foreground peripheral consent (refuses OS TCC mutation)
    Device {
        /// Target (`modes`, peripheral interface name, or path)
        #[arg(default_value = "modes")]
        target: String,
        /// Optional mode (e.g. `0600`) or peripheral interface name
        #[arg(long)]
        value: Option<String>,
        /// Simulate app in background (blocks foreground-only peripherals)
        #[arg(long)]
        background: bool,
        /// Explicit user confirmation for sensitive peripherals
        #[arg(long)]
        user_confirmed: bool,
        /// Persist changes (default is dry-run)
        #[arg(long, conflicts_with = "dry_run")]
        apply: bool,
        /// Force dry-run without persisting
        #[arg(long)]
        dry_run: bool,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

impl AccessSetCommands {
    fn from_raw(raw: RawAccessSetCommands) -> Result<Self, clap::Error> {
        match raw {
            RawAccessSetCommands::ApiKey {
                endpoint,
                mut value,
                api_key_stdin,
                allow_plaintext_remote,
                apply,
                dry_run,
                json,
            } => {
                if api_key_stdin && value.is_none() {
                    #[cfg(test)]
                    {
                        let injected =
                            TEST_ACCESS_STDIN_OVERRIDE.with(|slot| slot.borrow().clone());
                        if let Some(buf) = injected {
                            let secret =
                                read_access_set_api_key_from_reader(std::io::Cursor::new(buf))
                                    .map_err(|msg| {
                                        clap::Error::raw(
                                            clap::error::ErrorKind::ValueValidation,
                                            msg,
                                        )
                                    })?;
                            value = Some(secret);
                        }
                    }
                    #[cfg(not(test))]
                    {
                        let secret = read_access_set_api_key_from_reader(std::io::stdin().lock())
                            .map_err(|msg| {
                            clap::Error::raw(clap::error::ErrorKind::ValueValidation, msg)
                        })?;
                        value = Some(secret);
                    }
                }
                Ok(Self::ApiKey {
                    endpoint,
                    value,
                    api_key_stdin,
                    allow_plaintext_remote,
                    apply,
                    dry_run,
                    json,
                })
            }
            RawAccessSetCommands::Folder {
                path,
                remove,
                list,
                trust,
                apply,
                dry_run,
                json,
            } => Ok(Self::Folder {
                path,
                remove,
                list,
                trust,
                apply,
                dry_run,
                json,
            }),
            RawAccessSetCommands::Trust {
                path,
                revoke,
                apply,
                dry_run,
                json,
            } => Ok(Self::Trust {
                path,
                revoke,
                apply,
                dry_run,
                json,
            }),
            RawAccessSetCommands::Proxy {
                http_proxy,
                https_proxy,
                all_proxy,
                no_proxy,
                ssl_cert_file,
                ssl_cert_dir,
                requests_ca_bundle,
                allow_plaintext_remote,
                apply,
                dry_run,
                json,
            } => Ok(Self::Proxy {
                http_proxy,
                https_proxy,
                all_proxy,
                no_proxy,
                ssl_cert_file,
                ssl_cert_dir,
                requests_ca_bundle,
                allow_plaintext_remote,
                apply,
                dry_run,
                json,
            }),
            RawAccessSetCommands::Device {
                target,
                value,
                background,
                user_confirmed,
                apply,
                dry_run,
                json,
            } => Ok(Self::Device {
                target,
                value,
                background,
                user_confirmed,
                apply,
                dry_run,
                json,
            }),
        }
    }
}

impl clap::FromArgMatches for AccessSetCommands {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let raw = RawAccessSetCommands::from_arg_matches(matches)?;
        Self::from_raw(raw)
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl clap::Subcommand for AccessSetCommands {
    fn augment_subcommands(cmd: clap::Command) -> clap::Command {
        RawAccessSetCommands::augment_subcommands(cmd)
    }

    fn augment_subcommands_for_update(cmd: clap::Command) -> clap::Command {
        RawAccessSetCommands::augment_subcommands_for_update(cmd)
    }

    fn has_subcommand(name: &str) -> bool {
        RawAccessSetCommands::has_subcommand(name)
    }
}

/// Subcommands of `selfware schedule` (alias `cron`).
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum ScheduleCommands {
    /// List scheduled jobs from the JSON store
    List {
        /// Path to schedules JSON store (defaults to ~/.selfware/schedules.json)
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Validate a 5-field cron expression or job ID, workdir, command/task, and upcoming runs
    Check {
        /// Cron expression or existing job ID/name
        #[arg(value_name = "ID_OR_EXPR")]
        id_or_expr: Option<String>,
        /// Explicit 5-field cron expression or macro
        #[arg(long, value_name = "CRON")]
        expr: Option<String>,
        /// Optional shell command to validate against safety guardrails
        #[arg(long, value_name = "CMD", conflicts_with = "task")]
        command: Option<String>,
        /// Optional agent task prompt to validate
        #[arg(long, value_name = "TASK", conflicts_with = "command")]
        task: Option<String>,
        /// Path to schedules JSON store for duplicate/overlap detection
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add a new scheduled job after validating cron, workdir, and command/task guardrails
    Add {
        /// Unique job name
        #[arg(long, value_name = "NAME")]
        name: String,
        /// 5-field cron expression or macro (@hourly, @daily, @weekly, @monthly, @yearly)
        #[arg(long, value_name = "EXPR")]
        cron: String,
        /// Bounded shell command to execute when due
        #[arg(
            long,
            value_name = "CMD",
            conflicts_with = "task",
            required_unless_present = "task"
        )]
        command: Option<String>,
        /// Agent task prompt to record when due
        #[arg(
            long,
            value_name = "TASK",
            conflicts_with = "command",
            required_unless_present = "command"
        )]
        task: Option<String>,
        /// Whether the job starts enabled (true/false)
        #[arg(
            long,
            default_value_t = true,
            action = clap::ArgAction::Set,
            value_parser = clap::value_parser!(bool)
        )]
        enabled: bool,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Update an existing scheduled job by ID or unique name
    Update {
        /// Job ID or unique name
        id: String,
        /// New job name
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// New 5-field cron expression or macro
        #[arg(long, value_name = "EXPR")]
        cron: Option<String>,
        /// New shell command
        #[arg(long, value_name = "CMD", conflicts_with = "task")]
        command: Option<String>,
        /// New agent task prompt
        #[arg(long, value_name = "TASK", conflicts_with = "command")]
        task: Option<String>,
        /// Enable or disable the job (true/false)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        enabled: Option<bool>,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Enable a scheduled job by ID or unique name
    Enable {
        /// Job ID or unique name
        id: String,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Disable a scheduled job by ID or unique name
    Disable {
        /// Job ID or unique name
        id: String,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a scheduled job by ID or unique name
    Remove {
        /// Job ID or unique name
        id: String,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run all enabled due jobs (or preview with `--dry-run`), gated on killswitch and guardrails
    RunDue {
        /// Plan due jobs without executing commands or updating the store
        #[arg(long)]
        dry_run: bool,
        /// Override current UTC timestamp (RFC3339, e.g. 2026-12-13T15:00:00Z)
        #[arg(long, value_name = "RFC3339")]
        now: Option<String>,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run a live scheduler polling daemon that executes due jobs and sends desktop notifications
    Daemon {
        /// Polling interval in seconds (clamped to 1..=3600)
        #[arg(long, default_value_t = 30)]
        interval_secs: u64,
        /// Stop after N ticks (omit to run until Ctrl-C or killswitch)
        #[arg(long)]
        max_ticks: Option<u64>,
        /// Evaluate due jobs without executing commands/tasks or mutating the store
        #[arg(long)]
        dry_run: bool,
        /// Path to schedules JSON store
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON summary on exit
        #[arg(long)]
        json: bool,
    },
}

fn parse_phi_focus_mode(raw: &str) -> Result<crate::phi::project_policy::PhiFocusMode, String> {
    crate::phi::project_policy::PhiFocusMode::from_str_opt(raw).ok_or_else(|| {
        format!("invalid focus_mode `{raw}` (expected: deep_work, balanced, hands_on)")
    })
}

fn parse_cascade_tier(
    raw: &str,
) -> Result<crate::supervision::run_supervisor::CascadeTier, String> {
    crate::supervision::run_supervisor::CascadeTier::from_str_opt(raw)
        .ok_or_else(|| format!("invalid tier `{raw}` (expected: reflex, fast, deep)"))
}

fn parse_task_priority(raw: &str) -> Result<crate::phi::project_tracker::TaskPriority, String> {
    crate::phi::project_tracker::TaskPriority::from_str_opt(raw)
        .ok_or_else(|| format!("invalid priority `{raw}` (expected: p0, normal, triage)"))
}

/// Subcommands of `selfware phi`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum PhiCommands {
    /// Inspect or update Phi governance policy (`[phi.policy]`)
    Policy {
        #[command(subcommand)]
        command: PhiPolicyCommands,
    },
    /// Manage Phi time & project tracker (`.selfware/phi_projects.json`)
    Project {
        #[command(subcommand)]
        command: PhiProjectCommands,
    },
}

/// Subcommands of `selfware phi policy`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum PhiPolicyCommands {
    /// Display active PhiProjectPolicy settings
    Show {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Update PhiProjectPolicy settings (optionally persisting to `selfware.toml`)
    Set {
        /// Default per-task timebox in minutes (>= 1)
        #[arg(long)]
        default_task_timebox_mins: Option<u64>,
        /// First timebox checkpoint percentage (1..99)
        #[arg(long)]
        checkpoint_50: Option<u8>,
        /// Second timebox checkpoint percentage (2..=100)
        #[arg(long)]
        checkpoint_80: Option<u8>,
        /// Stall replan threshold in minutes (>= 1)
        #[arg(long)]
        stall_replan_mins: Option<u64>,
        /// Attention cadence mode (`deep_work`, `balanced`, `hands_on`)
        #[arg(long, value_parser = parse_phi_focus_mode)]
        focus_mode: Option<crate::phi::project_policy::PhiFocusMode>,
        /// Cascade tier for P0 tasks (`reflex`, `fast`, `deep`)
        #[arg(long, value_parser = parse_cascade_tier)]
        p0_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        /// Cascade tier for normal tasks (`reflex`, `fast`, `deep`)
        #[arg(long, value_parser = parse_cascade_tier)]
        normal_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        /// Cascade tier for triage tasks (`reflex`, `fast`, `deep`)
        #[arg(long, value_parser = parse_cascade_tier)]
        triage_tier: Option<crate::supervision::run_supervisor::CascadeTier>,
        /// Maximum parallel supervised subagents (1..=256)
        #[arg(long)]
        max_parallel_agents: Option<usize>,
        /// Maximum parallel supervised subagents on battery (1..=256)
        #[arg(long)]
        battery_max_parallel_agents: Option<usize>,
        /// Require clean exit for Verified promotion (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        require_clean_success: Option<bool>,
        /// Require passing tests for Verified promotion (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        require_test_pass: Option<bool>,
        /// Auto-spawn targeted Verifier subagents on `CompletedWithCaveat` (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        auto_verify_caveats: Option<bool>,
        /// Forbid unmetered tokens in Definition of Done (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        forbid_unmetered_tokens: Option<bool>,
        /// Block Verified promotion when session taint is active (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        block_on_taint: Option<bool>,
        /// Enable FunctionGemma 270M zero-internet offline fallback (`true`/`false`)
        #[arg(long, value_parser = clap::value_parser!(bool))]
        offline_fallback_fg270m: Option<bool>,
        /// Optional cron schedule for periodic Phi digests
        #[arg(long)]
        digest_cron: Option<String>,
        /// Clear any configured digest cron schedule
        #[arg(long, conflicts_with = "digest_cron")]
        clear_digest_cron: bool,
        /// Persist updated `[phi.policy]` into active `selfware.toml` (or `--persist-path`)
        #[arg(long)]
        persist: bool,
        /// Explicit TOML path to persist `[phi.policy]` into
        #[arg(long, value_name = "PATH")]
        persist_path: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

/// Subcommands of `selfware phi project`.
#[derive(Subcommand, Clone, Debug)]
pub(crate) enum PhiProjectCommands {
    /// Show 4-state progress, measured time ledger, and empirical ETA
    Status {
        /// Optional project ID filter
        #[arg(long)]
        project_id: Option<String>,
        /// Path to project store JSON (defaults to `.selfware/phi_projects.json`)
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Create a tracked project
    Add {
        /// Project name
        name: String,
        /// Optional project ID (defaults to slugified name)
        #[arg(long)]
        id: Option<String>,
        /// Optional description
        #[arg(long)]
        description: Option<String>,
        /// Path to project store JSON
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add a milestone to an existing project
    Milestone {
        /// Parent project ID
        project_id: String,
        /// Milestone title
        title: String,
        /// Optional milestone ID (defaults to slugified title)
        #[arg(long)]
        id: Option<String>,
        /// Optional RFC3339 UTC deadline
        #[arg(long)]
        deadline_utc: Option<String>,
        /// Path to project store JSON
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add a tracked task to a project milestone
    #[command(visible_alias = "add-task")]
    Task {
        /// Parent project ID
        project_id: String,
        /// Parent milestone ID
        milestone_id: String,
        /// Task title
        title: String,
        /// Optional task ID (defaults to slugified title)
        #[arg(long)]
        id: Option<String>,
        /// Task priority (`p0`, `normal`, `triage`)
        #[arg(long, default_value = "normal", value_parser = parse_task_priority)]
        priority: crate::phi::project_tracker::TaskPriority,
        /// Optional task timebox in minutes
        #[arg(long)]
        timebox_mins: Option<u64>,
        /// Path to project store JSON
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Evaluate 50%/80% timeboxes, DoD gates, and PhiPresence attention routing
    Tick {
        /// Optional project ID scope for breakdown output
        #[arg(long)]
        project_id: Option<String>,
        /// Evaluate under battery concurrency limits
        #[arg(long)]
        on_battery: bool,
        /// Override monotonic timestamp (ms)
        #[arg(long)]
        now_ms: Option<u64>,
        /// Path to project store JSON
        #[arg(long, value_name = "PATH")]
        store: Option<std::path::PathBuf>,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

#[cfg(test)]
mod a_p2_12_access_and_unpack_args_tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    fn drain_test_warnings() -> Vec<String> {
        TEST_ACCESS_ARGV_WARNINGS.with(|w| std::mem::take(&mut *w.borrow_mut()))
    }

    fn with_test_stdin<F, R>(input: Option<&str>, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        TEST_ACCESS_STDIN_OVERRIDE.with(|slot| {
            *slot.borrow_mut() = input.map(str::to_string);
        });
        let res = f();
        TEST_ACCESS_STDIN_OVERRIDE.with(|slot| {
            *slot.borrow_mut() = None;
        });
        res
    }

    #[test]
    fn access_set_api_key_stdin_parses_reads_stdin_and_avoids_argv_warning() {
        Cli::command().debug_assert();
        let _ = drain_test_warnings();

        // 1. Flag parse without blocking when no stdin override is injected in tests.
        let parsed = Cli::try_parse_from([
            "selfware",
            "access",
            "set",
            "api-key",
            "--endpoint",
            "https://api.example.com/v1",
            "--api-key-stdin",
        ])
        .expect("access set api-key --api-key-stdin must parse");
        assert!(drain_test_warnings().is_empty());
        assert!(matches!(
            parsed.command,
            Some(Commands::Access {
                command: AccessCommands::Set {
                    target: AccessSetCommands::ApiKey {
                        api_key_stdin: true,
                        value: None,
                        ..
                    }
                }
            })
        ));

        // 2. With stdin payload, trims secret into `value` without emitting argv warning.
        let parsed_with_stdin = with_test_stdin(Some("  sk-stdin-secret-42 \r\n"), || {
            Cli::try_parse_from(["selfware", "access", "set", "api-key", "--stdin", "--apply"])
                .expect("stdin alias must parse and read trimmed key")
        });
        assert!(drain_test_warnings().is_empty());
        match parsed_with_stdin.command {
            Some(Commands::Access {
                command:
                    AccessCommands::Set {
                        target:
                            AccessSetCommands::ApiKey {
                                value,
                                api_key_stdin,
                                apply,
                                ..
                            },
                    },
            }) => {
                assert!(api_key_stdin);
                assert!(apply);
                assert_eq!(value.as_deref(), Some("sk-stdin-secret-42"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // 3. Empty stdin payload fails closed.
        let empty_err = match with_test_stdin(Some("   \n\t "), || {
            Cli::try_parse_from(["selfware", "access", "set", "api-key", "--api-key-stdin"])
        }) {
            Ok(_) => panic!("empty stdin secret must fail validation"),
            Err(e) => e,
        };
        assert!(empty_err.to_string().contains("empty secret"));

        // 4. Combining `--value` and `--api-key-stdin` is rejected.
        assert!(Cli::try_parse_from([
            "selfware",
            "access",
            "set",
            "api-key",
            "--value",
            "sk-conflict",
            "--api-key-stdin",
        ])
        .is_err());
    }

    #[test]
    fn access_set_api_key_argv_value_emits_ps_exposure_warning_without_leaking_secret() {
        let _ = drain_test_warnings();

        for flag in ["--value", "--key"] {
            let parsed = Cli::try_parse_from([
                "selfware",
                "access",
                "set",
                "api-key",
                flag,
                "sk-do-not-echo-999",
            ])
            .expect("argv --value / --key must parse");
            let warnings = drain_test_warnings();
            assert_eq!(warnings.len(), 1, "expected 1 warning for {flag}");
            let w = &warnings[0];
            assert!(w.contains("ps"), "warning must mention ps exposure: {w}");
            assert!(
                w.contains("--api-key-stdin"),
                "warning must recommend --api-key-stdin: {w}"
            );
            assert!(
                w.contains("interactive prompt"),
                "warning must recommend interactive prompt: {w}"
            );
            assert!(
                !w.contains("sk-do-not-echo-999"),
                "warning must never echo the raw credential: {w}"
            );
            assert!(matches!(
                parsed.command,
                Some(Commands::Access {
                    command: AccessCommands::Set {
                        target: AccessSetCommands::ApiKey {
                            value: Some(_),
                            api_key_stdin: false,
                            ..
                        }
                    }
                })
            ));
        }
    }

    #[test]
    fn unpack_yes_flag_parses_and_latches_consent() {
        let _env = crate::test_support::EnvGuard::capture(&[]);
        crate::config::unpack::latch_cli_unpack_flags(false, false, false, false);
        let parsed = Cli::try_parse_from(["selfware", "unpack", "--save", "--yes"])
            .expect("unpack --save --yes must parse");
        assert!(matches!(
            parsed.command,
            Some(Commands::Unpack {
                scan: false,
                save: true,
                dry_run: false,
            })
        ));
        assert!(crate::config::unpack::is_unpack_yes_approved());

        let _ = Cli::try_parse_from(["selfware", "unpack", "--dry-run"])
            .expect("unpack --dry-run must parse");
        assert!(!crate::config::unpack::is_unpack_yes_approved());
        crate::config::unpack::latch_cli_unpack_flags(false, false, false, false);
    }

    #[test]
    fn all_subcommands_sharing_global_flag_ids_parse_without_downcast_panic() {
        Cli::command().debug_assert();

        // Regression test for `selfware engine parity --model <PATH> --json` (and `--path`)
        // colliding with global `Cli::model: Option<String>` when typed as `Option<PathBuf>`.
        let parity_model = Cli::try_parse_from([
            "selfware",
            "engine",
            "parity",
            "--model",
            "/tmp/test-model.gguf",
            "--json",
        ])
        .expect("engine parity --model must parse without clap downcast panic");
        assert!(matches!(
            parity_model.command,
            Some(Commands::Engine {
                command: EngineCommands::Parity {
                    model: Some(ref m),
                    json: true,
                }
            }) if m == "/tmp/test-model.gguf"
        ));

        let parity_alias = Cli::try_parse_from([
            "selfware",
            "engine",
            "parity",
            "--path",
            "/tmp/alias-model.gguf",
            "--json",
        ])
        .expect("engine parity --path alias must parse without clap downcast panic");
        assert!(matches!(
            parity_alias.command,
            Some(Commands::Engine {
                command: EngineCommands::Parity {
                    model: Some(ref m),
                    json: true,
                }
            }) if m == "/tmp/alias-model.gguf"
        ));

        // Sweep every subcommand sharing `model` or `endpoint` with `Cli` globals.
        let cases: &[&[&str]] = &[
            &[
                "selfware",
                "models",
                "test",
                "--model",
                "gemma",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
                "--json",
            ],
            &[
                "selfware",
                "models",
                "upgrade",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
                "--dry-run",
            ],
            &[
                "selfware",
                "auto-config",
                "--model",
                "gemma",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
                "--dry-run",
            ],
            &[
                "selfware",
                "long-test",
                "--model",
                "gemma",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
            ],
            &[
                "selfware",
                "bench",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
            ],
            &[
                "selfware",
                "bench",
                "swebench-pro",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
            ],
            &[
                "selfware",
                "mobile",
                "pair",
                "--endpoint",
                "http://127.0.0.1:8899",
            ],
            &[
                "selfware",
                "access",
                "check",
                "--endpoint",
                "http://127.0.0.1:8787/v1",
                "--json",
            ],
            &[
                "selfware",
                "engine",
                "plan",
                "lfm3-1.7b-gsq-1gb",
                "--model",
                "override-model",
                "--json",
            ],
            &[
                "selfware",
                "--offline",
                "engine",
                "run",
                "/tmp/m.gguf",
                "--prompt",
                "hi",
            ],
            &["selfware", "--offline", "engine", "serve", "/tmp/m.gguf"],
        ];
        for argv in cases {
            Cli::try_parse_from(*argv)
                .unwrap_or_else(|e| panic!("argv {argv:?} failed to parse: {e}"));
        }
    }
}
