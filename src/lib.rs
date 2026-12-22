// Crate is under active development — many types/functions are defined ahead
// of use across modules.

//! # Selfware — Your Personal AI Workshop
//!
//! An agentic coding harness for local LLMs. 70+ tools, multi-agent swarm,
//! evolution engine, hooks, MCP, LSP, and a fox mascot — all local-first,
//! no cloud required.
//!
//! ## Core Features
//!
//! - **70+ Tools**: File, git, cargo, search, shell, PTY, browser automation,
//!   computer control, LSP, MCP, knowledge graph, vision, FIM editing
//! - **Multi-Agent Swarm**: Up to 16 concurrent agents with consensus voting
//! - **Safety**: Multi-layer validation, path protection, command filtering,
//!   JSONL audit logging, permission grants with expiry
//! - **Hooks**: Event-driven automation (PreToolUse, PostToolUse, Stop)
//! - **MCP**: Both client (connect to external tools) and server (expose selfware
//!   tools to other AI systems)
//! - **LSP**: Semantic code intelligence via rust-analyzer, pyright, tsserver, gopls
//! - **Doctor**: System dependency checker (30+ tools) and LLM backend diagnostics
//! - **Templates**: Project scaffolding for Rust, Python, Node.js with QA profiles
//! - **Cognition**: PDVR cycle (Plan-Do-Verify-Reflect), working memory
//! - **Persistence**: Checkpoint system for long-running tasks with session resume
//! - **Self-Healing**: Error classification, recovery strategies, exponential backoff
//! - **Evolution Engine**: Recursive self-improvement with SAB-based fitness
//! - **Local-First**: Runs entirely on your hardware, zero data egress
//!
//! ## Quick Start
//!
//! ```ignore
//! use selfware::{Agent, Config};
//!
//! let config = Config::load(None)?;
//! let mut agent = Agent::new(config).await?;
//! agent.run_task("Add unit tests for the auth module").await?;
//! ```
//!
//! ## CLI
//!
//! ```bash
//! selfware chat                    # Interactive mode
//! selfware run "add unit tests"    # One-shot task
//! selfware doctor                  # Check system dependencies
//! selfware init                    # Project scaffold wizard
//! selfware multi-chat -n 4         # Multi-agent swarm
//! selfware mcp-server              # Run as MCP server
//! ```
//!
//! See [selfware.design](https://selfware.design) for full documentation.

// ============================================================================
// Core modules (public API)
// ============================================================================
pub mod access;
pub mod agent;
pub mod api;
pub mod cli;
pub mod computer;
pub mod concurrency;
pub mod config;
pub mod doctor;
pub mod errors;
pub mod hooks;
pub mod input;
pub mod lifecycle;
pub mod lsp;
pub mod mcp;
pub mod safety;
pub mod schedule;
pub mod skills;
pub mod swl;
#[cfg(test)]
pub(crate) mod test_support;
pub mod tools;
pub mod ui;

// ============================================================================
// Domain modules
// ============================================================================
// Public for external tests and downstream use. Submodule items are selectively
// re-exported below for convenience; the full paths remain available.
// ============================================================================
pub mod analysis;
pub mod cognitive;
pub(crate) mod devops;
pub(crate) mod observability;
pub(crate) mod orchestration;
// Task-owned resource registry, teardown, reaper, and hardware resource managers (`selfware resources`)
pub mod resources;
pub use resources as resource;
pub(crate) mod session;
pub mod supervision;
pub mod testing;

// Evolution engine — recursive self-improvement via evolutionary mutation
#[cfg(feature = "self-improvement")]
pub mod evolution;

// VLM benchmark suite for visual understanding evaluation
#[cfg(any(test, feature = "vlm-bench"))]
pub mod vlm_bench;

// Concurrent benchmark harness for throughput testing
#[cfg(any(test, feature = "bench-harness"))]
pub mod bench_harness;

// Memory consolidation ("sleep") system
#[cfg(feature = "consolidation")]
pub mod consolidation;

// Re-export shutdown_tracing for main.rs
pub use observability::telemetry::shutdown_tracing;

// Backward-compatible re-exports for session module
pub use session::checkpoint;

// Backward-compatible re-exports for observability module
pub use observability::telemetry;

// Backward-compatible re-exports for orchestration module
pub use orchestration::multiagent;
pub use orchestration::swarm;
pub use orchestration::workflows;

// Backward-compatible re-exports for devops module
pub use devops::process_manager;

// Backward-compatible re-exports for testing module
pub use testing::verification;
pub use testing::visual_verification;

// Canonical root-level umbrella re-exports for core entrypoints
pub use agent::Agent;
#[cfg(any(test, feature = "bench-harness"))]
pub use bench_harness::{BenchTask, HarnessConfig, HarnessReport, HarnessRunner, TaskEvaluator};
pub use boot::{
    find_card, retrieve_bundled_snippet, retrieve_snippet, BootCheck, BootCheckStatus, BootIo,
    DetectedModel, RecipeCard, ScriptedIo, StdinIo, WizardPlan, CARDS,
};
pub use config::Config;
#[cfg(feature = "consolidation")]
pub use consolidation::{
    CollectedItem, CompactedContent, ConsolidationReport, LongTermStore, RecordImportance,
    SourceType, StoreResult, TemporalRecord,
};
pub use errors::{AgentError, SelfwareError};
pub use input::{InputConfig, InputMode, SelfwareCompleter, SelfwarePrompt};
pub use lifecycle::{
    AgentEvent, AgentMachine, AgentState, Effect, Entity, EventLog, InvalidTransition, Label,
    LiveTask, Machine, RecordedUsage, ResourceEvent, ResourceKind, ResourceMachine, ResourceState,
    TaskControl, TaskEvent, TaskMachine, TaskState, Tracked, TransitionRecord,
};
pub use orchestration::{
    MultiAgentChat, MultiAgentConfig, Swarm, Workflow, WorkflowExecutor, WorkflowResult,
    WorkflowStatus,
};
pub use safety::SafetyChecker;
#[cfg(feature = "resilience")]
pub use self_healing::{
    ErrorClass, ErrorLearner, HealthPredictor, RecoveryAction, RecoveryExecutor, RecoveryStrategy,
    SelfHealingConfig, SelfHealingEngine, StateManager,
};
pub use token_count::estimate_content_tokens;
pub use tools::{Tool, ToolRegistry};
#[cfg(any(test, feature = "vlm-bench"))]
pub use vlm_bench::{
    BenchReport, BenchScenario, Difficulty as VlmDifficulty, ExpectedAnswer, LevelReport,
    LevelScore, Rating as VlmRating, VlmBenchConfig, VlmBenchLevel, VlmBenchRunner,
};

// ============================================================================
// New feature modules
pub mod evolve;
pub mod profiles;

// ============================================================================
// Utility modules
// ============================================================================
// Recovery/setup assistant (`selfware boot`) — recipe-card configs + tiny-model Q&A
pub mod boot;
// Multi-backend local inference engine (GGUF preflight, SIMD quant kernels, hardware probe, runtime packs)
pub mod engine;
pub mod interview;
pub mod llm_doctor;
pub mod memory;
pub mod output;
pub mod phi;
#[cfg(feature = "resilience")]
pub mod self_healing;
pub mod templates;
pub mod token_count;
pub mod tool_parser;
pub mod util;

// ============================================================================
// Global shutdown coordination
// ============================================================================
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownReason {
    UserInterrupt,
    SignalTerminate,
    Timeout,
}

static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_REASON: AtomicU8 = AtomicU8::new(0);
static REPL_WAITING_FOR_INPUT: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct TestShutdownScope {
    thread_id: std::thread::ThreadId,
    runtime_id: Option<tokio::runtime::Id>,
}

#[cfg(test)]
impl TestShutdownScope {
    fn current() -> Self {
        Self {
            thread_id: std::thread::current().id(),
            runtime_id: tokio::runtime::Handle::try_current().ok().map(|h| h.id()),
        }
    }

    fn matches_current(&self) -> bool {
        if self.thread_id == std::thread::current().id() {
            return true;
        }
        if let (Some(expected_rt), Ok(current_handle)) =
            (self.runtime_id, tokio::runtime::Handle::try_current())
        {
            if expected_rt == current_handle.id() {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
static TEST_SHUTDOWN_SCOPE: std::sync::Mutex<Option<TestShutdownScope>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn shutdown_visible_to_current_test_context() -> bool {
    TEST_SHUTDOWN_SCOPE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|scope| scope.matches_current())
}

#[allow(dead_code)]
const SHUTDOWN_NONE: u8 = 0;
const SHUTDOWN_USER_INTERRUPT: u8 = 1;
const SHUTDOWN_SIGNAL_TERMINATE: u8 = 2;
const SHUTDOWN_TIMEOUT: u8 = 3;

/// Signal that a graceful shutdown has been requested with a specific reason.
pub fn request_shutdown_with_reason(reason: ShutdownReason) {
    let val = match reason {
        ShutdownReason::UserInterrupt => SHUTDOWN_USER_INTERRUPT,
        ShutdownReason::SignalTerminate => SHUTDOWN_SIGNAL_TERMINATE,
        ShutdownReason::Timeout => SHUTDOWN_TIMEOUT,
    };
    #[cfg(test)]
    {
        *TEST_SHUTDOWN_SCOPE
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(TestShutdownScope::current());
    }
    SHUTDOWN_REASON.store(val, Ordering::SeqCst);
    SHUTDOWN_FLAG.store(true, Ordering::SeqCst);
}

/// Check the specific reason shutdown was requested, if any.
pub fn shutdown_reason() -> Option<ShutdownReason> {
    #[cfg(test)]
    {
        if !SHUTDOWN_FLAG.load(Ordering::SeqCst) || !shutdown_visible_to_current_test_context() {
            return None;
        }
    }
    match SHUTDOWN_REASON.load(Ordering::SeqCst) {
        SHUTDOWN_USER_INTERRUPT => Some(ShutdownReason::UserInterrupt),
        SHUTDOWN_SIGNAL_TERMINATE => Some(ShutdownReason::SignalTerminate),
        SHUTDOWN_TIMEOUT => Some(ShutdownReason::Timeout),
        _ => {
            if SHUTDOWN_FLAG.load(Ordering::SeqCst) {
                Some(ShutdownReason::UserInterrupt)
            } else {
                None
            }
        }
    }
}

/// Signal that a graceful shutdown has been requested.
pub fn request_shutdown() {
    request_shutdown_with_reason(ShutdownReason::UserInterrupt);
}

/// Check whether a graceful shutdown has been requested.
pub fn is_shutdown_requested() -> bool {
    let requested = SHUTDOWN_FLAG.load(Ordering::SeqCst);
    #[cfg(test)]
    {
        requested && shutdown_visible_to_current_test_context()
    }
    #[cfg(not(test))]
    {
        requested
    }
}

/// Run `f` inside [`tokio::task::block_in_place`] when executing on a
/// multi-threaded Tokio worker, or inline when executing on a `current_thread`
/// runtime (such as `#[tokio::test]`) or outside Tokio — where bare
/// `block_in_place` would panic.
pub fn maybe_block_in_place<F, R>(f: F) -> R
where
    F: FnOnce() -> R,
{
    match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

/// Set whether the REPL or interactive prompt is currently waiting for input.
pub fn set_repl_waiting_for_input(waiting: bool) {
    REPL_WAITING_FOR_INPUT.store(waiting, Ordering::SeqCst);
}

/// Check whether the REPL or interactive prompt is currently waiting for input.
pub fn is_repl_waiting_for_input() -> bool {
    REPL_WAITING_FOR_INPUT.load(Ordering::SeqCst)
}

/// What `main`'s signal handler does with the *first* shutdown signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstSignalAction {
    /// Nothing is running that would wind down on its own (the REPL is
    /// blocked reading a line): drain the session's resources within the
    /// shutdown grace, then exit with `code`.
    DrainSessionThenExit { code: i32 },
    /// A run, TUI or subcommand is active: it observes the shutdown latch and
    /// drains on its own way out; the handler only starts the grace timer.
    WindDown,
}

/// The decision behind [`FirstSignalAction`]. Only SIGTERM on an idle REPL
/// exits from the handler: the REPL's blocking line read never observes the
/// latch, so without this the process would sit out the whole grace. A
/// SIGINT at an idle prompt is a keypress the line editor handles itself.
pub fn first_signal_action(reason: ShutdownReason, repl_idle: bool) -> FirstSignalAction {
    match reason {
        ShutdownReason::SignalTerminate if repl_idle => {
            FirstSignalAction::DrainSessionThenExit { code: 143 }
        }
        _ => FirstSignalAction::WindDown,
    }
}

static FAILURE_REPORTED: AtomicBool = AtomicBool::new(false);

/// Record that the CLI already told the user how the run ended (the
/// `✗ Task failed: …` line, or the interrupted outcome with its resume
/// hint), so `main` does not print the same error a second time as
/// `Error: …` at the process edge. The exit code is unaffected.
pub fn mark_failure_reported() {
    FAILURE_REPORTED.store(true, Ordering::SeqCst);
}

/// Whether [`mark_failure_reported`] was called in this process.
pub fn failure_reported() -> bool {
    FAILURE_REPORTED.load(Ordering::SeqCst)
}

/// Test-only: reset the process-global [`FAILURE_REPORTED`] latch.
#[cfg(test)]
pub(crate) fn reset_failure_reported_for_test() {
    FAILURE_REPORTED.store(false, Ordering::SeqCst);
}

/// RAII guard that marks the REPL or interactive prompt as waiting for user input while held.
pub struct ReplInputWaitGuard;

impl ReplInputWaitGuard {
    pub fn enter() -> Self {
        set_repl_waiting_for_input(true);
        Self
    }
}

impl Drop for ReplInputWaitGuard {
    fn drop(&mut self) {
        set_repl_waiting_for_input(false);
    }
}

/// Test-only: clear the process-global shutdown latch. In production the latch
/// is a one-way switch owned by `main`'s signal handler, but a test that
/// exercises `request_shutdown` must clear it — otherwise the flag stays set for
/// the rest of the process and every later test that checks `is_cancelled()`
/// (which observes this latch) spuriously fails with "Task cancelled by user".
#[cfg(test)]
pub(crate) fn reset_shutdown_for_test() {
    SHUTDOWN_REASON.store(SHUTDOWN_NONE, Ordering::SeqCst);
    SHUTDOWN_FLAG.store(false, Ordering::SeqCst);
    *TEST_SHUTDOWN_SCOPE
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    REPL_WAITING_FOR_INPUT.store(false, Ordering::SeqCst);
    reset_failure_reported_for_test();
}

/// Await until a graceful shutdown has been requested.
///
/// The shutdown state is a one-way latch, so a simple poll loop is race-free
/// and lets long async waits (e.g. a stalled provider connection) abort
/// promptly on Ctrl-C. Returns immediately if shutdown was already requested.
pub async fn shutdown_requested() {
    while !is_shutdown_requested() {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

// Let `#[path]`-included unit tests address this crate as `selfware::...`,
// matching how the `tests/unit` integration target sees it.
#[cfg(test)]
extern crate self as selfware;

#[cfg(test)]
#[path = "../tests/unit/_crate/lib_test.rs"]
mod tests;
