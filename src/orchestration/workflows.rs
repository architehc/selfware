//! Agent Workflows
//!
//! YAML-defined templates for common development workflows.
//! Supports TDD, Debug, Refactor, Review, and custom workflows.
//!
//! # Execution Modes
//!
//! The workflow executor supports two modes:
//!
//! - **Live mode** (default): Shell commands are executed via `sh -c`, with stdout/stderr
//!   captured. Tool and LLM steps require injected handlers.
//!
//! - **Dry-run mode**: All steps log their intended actions without executing. Useful for
//!   workflow validation and testing.
//!
//! # Features
//!
//! - Declarative workflow definitions
//! - Step-by-step execution with real shell commands
//! - Conditional branching
//! - Conditional loops (`type: until` — "fix, then re-test, until green", bounded by a
//!   required `max_iterations`)
//! - Variable substitution
//! - Tool integration (via handler injection)
//! - Progress tracking

use crate::observability::telemetry::{
    add_tokens_processed, record_workflow_llm_call, record_workflow_run,
};
use crate::tools::process_guard::GroupedOutputExt;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;

#[derive(Clone, Debug, Default)]
pub(crate) struct WorkflowStepRuntimeContext {
    pub workflow_name: Option<String>,
    pub step_id: String,
    pub variables: HashMap<String, VarValue>,
    pub tools: Vec<String>,
    pub max_tokens: Option<usize>,
    pub temperature: Option<f32>,
    pub system_prompt: Option<String>,
    pub model: Option<String>,
    pub late_llm_settlements: std::sync::Arc<std::sync::Mutex<Vec<LlmCallOutput>>>,
}

tokio::task_local! {
    pub(crate) static CURRENT_WORKFLOW_STEP: WorkflowStepRuntimeContext;
}
mod checkpoint;
mod templates;
pub use checkpoint::{
    new_run_id, step_fingerprint, validate_run_id, CheckpointStore, WorkflowCheckpoint,
    WorkflowRun, CHECKPOINT_FORMAT_VERSION,
};
#[cfg(test)]
mod test_budget;
#[cfg(test)]
mod test_checkpoint;
#[cfg(test)]
mod test_context;
#[cfg(test)]
mod test_execution;
#[cfg(test)]
mod test_models;
#[cfg(test)]
mod test_templates;
#[cfg(test)]
mod test_until;

/// Workflow execution status
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WorkflowStatus {
    /// Not yet started
    #[default]
    Pending,
    /// Currently running
    Running,
    /// Completed successfully
    Completed,
    /// Failed with error
    Failed,
    /// Paused (reserved: no step currently produces it; failed or stopped
    /// runs are resumed from their checkpoint, see `WorkflowRun`)
    Paused,
    /// Cancelled by user
    Cancelled,
}

/// Step status
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    #[default]
    Pending,
    Running,
    Completed,
    Failed,
    Skipped,
}

/// Variable type in workflows
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(untagged)]
pub enum VarValue {
    String(String),
    Number(f64),
    Boolean(bool),
    List(Vec<VarValue>),
    Map(HashMap<String, VarValue>),
    #[default]
    Null,
}

impl VarValue {
    /// Get as string
    pub fn as_string(&self) -> Option<String> {
        match self {
            VarValue::String(s) => Some(s.clone()),
            VarValue::Number(n) => Some(n.to_string()),
            VarValue::Boolean(b) => Some(b.to_string()),
            _ => None,
        }
    }

    /// Render any [`VarValue`] (including `List`, `Map`, and `Null`) for
    /// `${var}` template substitution without leaving raw `${var}` placeholders.
    pub fn as_template_string(&self) -> String {
        match self {
            VarValue::String(s) => s.clone(),
            VarValue::Number(n) => n.to_string(),
            VarValue::Boolean(b) => b.to_string(),
            VarValue::List(_) | VarValue::Map(_) => serde_json::to_string(self).unwrap_or_default(),
            VarValue::Null => String::new(),
        }
    }

    /// Get as bool
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            VarValue::Boolean(b) => Some(*b),
            VarValue::String(s) => Some(!s.is_empty()),
            VarValue::Number(n) => Some(*n != 0.0),
            VarValue::Null => Some(false),
            _ => None,
        }
    }
}

impl From<&str> for VarValue {
    fn from(s: &str) -> Self {
        VarValue::String(s.to_string())
    }
}

impl From<String> for VarValue {
    fn from(s: String) -> Self {
        VarValue::String(s)
    }
}

impl From<bool> for VarValue {
    fn from(b: bool) -> Self {
        VarValue::Boolean(b)
    }
}

impl From<i32> for VarValue {
    fn from(n: i32) -> Self {
        VarValue::Number(n as f64)
    }
}

/// Workflow step type
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepType {
    /// Execute a tool
    Tool {
        /// Tool to execute. Serialized as `tool` because the flattened
        /// `WorkflowStep.name` already claims the `name` key — without the
        /// rename the two collide and the step can never deserialize.
        #[serde(rename = "tool")]
        name: String,
        #[serde(default)]
        args: HashMap<String, String>,
    },
    /// Run a shell command
    Shell {
        command: String,
        #[serde(default)]
        working_dir: Option<String>,
    },
    /// Ask the LLM to perform a task
    Llm {
        prompt: String,
        #[serde(default)]
        context: Vec<String>,
        #[serde(default)]
        tools: Vec<String>,
        #[serde(default)]
        max_tokens: Option<usize>,
        #[serde(default)]
        temperature: Option<f32>,
        #[serde(default)]
        system_prompt: Option<String>,
        #[serde(default)]
        model: Option<String>,
    },
    /// Prompt user for input
    Input {
        prompt: String,
        #[serde(default)]
        variable: String,
        #[serde(default)]
        default: Option<String>,
    },
    /// Conditional step
    Condition {
        #[serde(rename = "if")]
        condition: String,
        #[serde(rename = "then")]
        then_steps: Vec<String>,
        #[serde(rename = "else")]
        else_steps: Option<Vec<String>>,
    },
    /// Loop over items
    Loop {
        #[serde(rename = "for")]
        variable: String,
        #[serde(rename = "in")]
        items: String,
        #[serde(rename = "do")]
        do_steps: Vec<String>,
    },
    /// Set a variable
    SetVar {
        /// Variable to set. Serialized as `var` (see `Tool` above).
        #[serde(rename = "var")]
        name: String,
        value: String,
    },
    /// Log a message
    Log {
        message: String,
        #[serde(default)]
        level: LogLevel,
    },
    /// Pause for user confirmation
    Pause { message: String },
    /// Call another workflow
    SubWorkflow {
        /// Name of the sub-workflow to execute
        #[serde(rename = "workflow")]
        workflow_name: String,
        #[serde(default)]
        inputs: HashMap<String, String>,
    },
    /// Conditional loop: run `do` steps, then evaluate `until`; repeat until
    /// the condition is true or `max_iterations` passes have run.
    ///
    /// This is the "fix, then re-test, until green" shape: failures of body
    /// steps do not abort the loop (a failing test is what the next pass
    /// fixes); the condition decides. After the loop, each body step's
    /// result is the one from the LAST pass, so a required body step that
    /// still failed on the final pass fails the workflow (honest status).
    ///
    /// `max_iterations` is required (no unbounded loops) and clamped to
    /// [`MAX_UNTIL_ITERATIONS`]. Exhausting it fails the step with an
    /// [`UntilExhausted`] error unless `on_exhausted: continue`.
    ///
    /// The step's `timeout_secs` bounds the WHOLE loop; when unset the
    /// default is the per-step default (300s) times the effective
    /// iteration cap, so each pass gets the budget a plain step gets.
    Until {
        #[serde(rename = "do")]
        do_steps: Vec<String>,
        /// Condition expression (same evaluator as `condition` steps:
        /// `success(id)`, `failed(id)`, `defined(var)`, `a == b`, ...).
        #[serde(rename = "until")]
        condition: String,
        /// Maximum number of passes (required, clamped to
        /// [`MAX_UNTIL_ITERATIONS`], must be >= 1).
        max_iterations: u32,
        /// What exhausting `max_iterations` means: `fail` (default) or
        /// `continue`.
        #[serde(default)]
        on_exhausted: UntilExhausted,
    },
    /// Guardrail enforcement step
    Guardrail {
        /// Guardrail name. Serialized as `guardrail` (see `Tool` above).
        #[serde(rename = "guardrail")]
        name: String,
        /// Condition expression to evaluate
        condition: String,
        /// Action on violation: "block", "warn", "log", "alert"
        on_violation: String,
        /// Severity level: "info", "low", "medium", "high", "critical"
        #[serde(default)]
        severity: String,
        /// Description of what this guardrail checks. Serialized as
        /// `guardrail_description` because the flattened
        /// `WorkflowStep.description` already claims the `description` key.
        #[serde(default, rename = "guardrail_description")]
        description: String,
    },
}

/// Hard ceiling on the passes an [`StepType::Until`] loop may run,
/// whatever its `max_iterations` says.
pub const MAX_UNTIL_ITERATIONS: u32 = 100;

/// Default per-step timeout when a step sets no `timeout_secs`.
const DEFAULT_STEP_TIMEOUT_SECS: u64 = 300;

/// What an [`StepType::Until`] loop does when `max_iterations` passes ran
/// without the condition becoming true.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UntilExhausted {
    /// Fail the step with an [`UntilExhaustedError`] naming the cap.
    #[default]
    Fail,
    /// Log a warning and let the workflow continue.
    Continue,
}

/// Typed failure of an [`StepType::Until`] loop that ran out of passes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "until loop exhausted max_iterations={max_iterations} without condition '{condition}' becoming true"
)]
pub struct UntilExhaustedError {
    /// The effective (clamped) iteration cap that was hit.
    pub max_iterations: u32,
    /// The condition expression as written.
    pub condition: String,
}

/// Effective iteration cap of an until loop: `max_iterations` clamped to
/// [`MAX_UNTIL_ITERATIONS`]; `None` when it is 0 (a definition error).
fn effective_until_iterations(max_iterations: u32) -> Option<u32> {
    (max_iterations >= 1).then(|| max_iterations.min(MAX_UNTIL_ITERATIONS))
}

/// The timeout a step runs under when it sets no `timeout_secs`.
fn default_step_timeout_with(step_type: &StepType, default_secs: u64) -> Duration {
    let base_secs = default_secs.max(1);
    match step_type {
        StepType::Until { max_iterations, .. } => Duration::from_secs(base_secs.saturating_mul(
            u64::from(effective_until_iterations(*max_iterations).unwrap_or(1)),
        )),
        _ => Duration::from_secs(base_secs),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn default_step_timeout(step_type: &StepType) -> Duration {
    default_step_timeout_with(step_type, DEFAULT_STEP_TIMEOUT_SECS)
}

/// Log level
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

/// A single step in a workflow
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStep {
    /// Step identifier
    pub id: String,
    /// Human-readable name
    pub name: String,
    /// Description
    #[serde(default)]
    pub description: String,
    /// Step type and action
    #[serde(flatten)]
    pub step_type: StepType,
    /// Whether this step is required (workflow fails if step fails)
    #[serde(default = "default_true")]
    pub required: bool,
    /// Retry configuration
    #[serde(default)]
    pub retry: RetryConfig,
    /// Timeout in seconds
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Dependencies (step IDs that must complete first)
    #[serde(default)]
    pub depends_on: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// Retry configuration
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RetryConfig {
    /// Maximum number of retries
    #[serde(default)]
    pub max_attempts: u32,
    /// Delay between retries in seconds
    #[serde(default)]
    pub delay_secs: u64,
    /// Whether to use exponential backoff
    #[serde(default)]
    pub exponential: bool,
}

/// Workflow definition
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workflow {
    /// Workflow name
    pub name: String,
    /// Description
    #[serde(default)]
    pub description: String,
    /// Version
    #[serde(default = "default_version")]
    pub version: String,
    /// Author
    #[serde(default)]
    pub author: String,
    /// Category/type
    #[serde(default)]
    pub category: String,
    /// Input parameters
    #[serde(default)]
    pub inputs: Vec<WorkflowInput>,
    /// Output definitions
    #[serde(default)]
    pub outputs: Vec<WorkflowOutput>,
    /// Steps in the workflow
    pub steps: Vec<WorkflowStep>,
    /// Tags for discovery
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_version() -> String {
    "1.0.0".to_string()
}

/// Workflow input parameter
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowInput {
    /// Parameter name
    pub name: String,
    /// Description
    #[serde(default)]
    pub description: String,
    /// Whether required
    #[serde(default)]
    pub required: bool,
    /// Default value
    #[serde(default)]
    pub default: Option<VarValue>,
    /// Type hint
    #[serde(default = "default_string_type")]
    pub param_type: String,
}

fn default_string_type() -> String {
    "string".to_string()
}

/// Strip a single trailing `@<digits>` loop-iteration suffix from a
/// `step_results` key (`"step_id@0"` -> `"step_id"`), leaving keys without a
/// numeric iteration suffix (`"req@step"`, `"plain"`, `"foo@"`) intact.
fn strip_loop_iteration_suffix(key: &str) -> &str {
    match key.rsplit_once('@') {
        Some((base, iter)) if !iter.is_empty() && iter.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => key,
    }
}

/// Workflow output
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowOutput {
    /// Output name
    pub name: String,
    /// Description
    #[serde(default)]
    pub description: String,
    /// Variable to use as output
    pub from: String,
}

/// Step execution result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    /// Step ID
    pub step_id: String,
    /// Status
    pub status: StepStatus,
    /// Output value
    pub output: Option<VarValue>,
    /// Error message if failed
    pub error: Option<String>,
    /// Duration in milliseconds
    pub duration_ms: u64,
    /// Retry count
    pub retry_count: u32,
}

/// Token usage reported for a workflow LLM call.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LlmTokenUsage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

impl LlmTokenUsage {
    /// Measured tokens reported for this call: `total_tokens`, or
    /// `prompt_tokens + completion_tokens` when `total_tokens` was left at 0.
    pub fn measured_tokens(&self) -> u64 {
        self.total_tokens
            .max(self.prompt_tokens.saturating_add(self.completion_tokens))
    }

    /// True when the provider reported non-zero token counts (`!0/0/0`) that
    /// can be enforced against a token budget. Field-presence completeness
    /// (`prompt_tokens`, `completion_tokens`, and `total_tokens` all supplied
    /// by the provider) is tracked on `LlmCallOutput`.
    pub fn is_complete_for_budget(&self) -> bool {
        self.measured_tokens() > 0
    }
}

/// Rich LLM step output used by the workflow executor.
#[derive(Debug, Clone, Default)]
pub struct LlmCallOutput {
    pub content: String,
    pub usage: Option<LlmTokenUsage>,
    pub model: Option<String>,
    /// Provider-reported cost of this call in USD (e.g. OpenRouter's
    /// `usage.cost`). `None` when the provider reported none — never an
    /// estimate from token counts (AGENTS.md rules 3 and 4).
    pub cost_usd: Option<f64>,
    /// True when at least one LLM round omitted a required provider usage
    /// field (`prompt_tokens`, `completion_tokens`, or `total_tokens`) or
    /// returned all-zero `0/0/0` usage. Reported/derived numbers remain in
    /// `usage` for telemetry while latching `unmetered_llm_calls` for caps.
    pub(crate) has_unmetered_rounds: bool,
}

impl LlmCallOutput {
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            usage: None,
            model: None,
            cost_usd: None,
            has_unmetered_rounds: false,
        }
    }

    pub fn with_usage(mut self, usage: LlmTokenUsage) -> Self {
        self.usage = Some(usage);
        self
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Attach the provider-reported cost; `None` leaves the call uncosted.
    pub fn with_reported_cost(mut self, cost_usd: Option<f64>) -> Self {
        self.cost_usd = cost_usd;
        self
    }

    pub(crate) fn with_unmetered_rounds(mut self, has_unmetered_rounds: bool) -> Self {
        self.has_unmetered_rounds = has_unmetered_rounds;
        self
    }
}

impl From<String> for LlmCallOutput {
    fn from(content: String) -> Self {
        Self::text(content)
    }
}

impl From<&str> for LlmCallOutput {
    fn from(content: &str) -> Self {
        Self::text(content)
    }
}

/// Aggregated telemetry for a workflow execution.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct WorkflowTelemetry {
    pub llm_calls: u64,
    pub llm_latency_ms: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    /// Sum of provider-reported LLM cost in USD; `None` when no call
    /// reported a cost. Incomplete when `uncosted_llm_calls > 0`.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    /// LLM calls whose provider reported no cost: `cost_usd` does not
    /// cover them, and nothing is estimated in their place.
    #[serde(default)]
    pub uncosted_llm_calls: u64,
    pub completed_steps: u64,
    pub failed_steps: u64,
    pub skipped_steps: u64,
    /// LLM calls with missing or incomplete provider token accounting (including
    /// calls that omitted a provider token field or reported no/zero usage).
    /// Any partial reported token fields are already included in the totals
    /// above, while this count keeps incomplete accounting visible and halts
    /// `max_tokens` budgets without guessing missing values.
    #[serde(default)]
    pub unmetered_llm_calls: u64,
}

impl WorkflowTelemetry {
    /// Measured tokens: the reported total, or prompt + completion when a
    /// provider left the total at 0.
    pub fn measured_tokens(&self) -> u64 {
        self.total_tokens
            .max(self.prompt_tokens.saturating_add(self.completion_tokens))
    }

    /// Add one call's provider-reported cost; `None` is counted as an
    /// uncosted call, never priced.
    fn add_reported_cost(&mut self, cost: Option<f64>) {
        match cost {
            Some(c) => self.cost_usd = Some(self.cost_usd.unwrap_or(0.0) + c),
            None => self.uncosted_llm_calls += 1,
        }
    }

    /// `cost $X` / `known cost $X (incomplete …)` / `cost not tracked …`:
    /// the same wording as the agent's `/cost` and run summary.
    pub fn cost_phrase(&self) -> String {
        crate::agent::session_usage::cost_phrase(
            self.cost_usd,
            self.uncosted_llm_calls == 0,
            usize::try_from(self.uncosted_llm_calls).unwrap_or(usize::MAX),
        )
    }

    /// Fold a sub-workflow's LLM usage into this (parent) telemetry so a
    /// parent budget and report cover the tokens its sub-workflows spent.
    /// Step counts are not merged: they are recomputed from the parent's
    /// own step results.
    fn absorb_llm_usage(&mut self, other: &WorkflowTelemetry) {
        self.llm_calls += other.llm_calls;
        self.llm_latency_ms += other.llm_latency_ms;
        self.prompt_tokens += other.prompt_tokens;
        self.completion_tokens += other.completion_tokens;
        self.total_tokens += other.total_tokens;
        if let Some(c) = other.cost_usd {
            self.cost_usd = Some(self.cost_usd.unwrap_or(0.0) + c);
        }
        self.uncosted_llm_calls += other.uncosted_llm_calls;
        self.unmetered_llm_calls += other.unmetered_llm_calls;
    }
}

/// Workflow-level resource budget, checked before every step the executor
/// starts: between top-level steps, between `until` passes, and before each
/// body step of a `loop` iteration, an `until` pass and a condition branch.
///
/// Declared at the top level of a workflow YAML (`max_wall_secs:`,
/// `max_tokens:`) or an SWL workflow definition. Tokens are the MEASURED
/// usage the LLM handler reported (`WorkflowTelemetry::measured_tokens`,
/// AGENTS.md §4) — calls with missing or incomplete provider token accounting
/// are counted in `unmetered_llm_calls` (with any partial token fields included
/// in measured totals) and named in the stop reason, never guessed.
/// The check runs between steps, so the step that crosses the limit can
/// overshoot it; the next step then does not start. Because loop, `until`
/// and condition bodies are checked per body step, the overrun is at most
/// one *leaf* step (a body step, or a whole sub-workflow call — a
/// sub-workflow's tokens reach the parent when it returns), never a whole
/// 1000-item loop (`formal/WorkflowBounds.lean` W3 over the flattened step
/// sequence).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowBudget {
    /// Wall-clock limit for the run, in seconds.
    #[serde(default)]
    pub max_wall_secs: Option<u64>,
    /// Measured-token limit for the run (all LLM steps, sub-workflows
    /// included).
    #[serde(default)]
    pub max_tokens: Option<u64>,
}

impl WorkflowBudget {
    /// True when no limit is set.
    pub fn is_unbounded(&self) -> bool {
        self.max_wall_secs.is_none() && self.max_tokens.is_none()
    }

    /// The stop reason if the run has used up this budget.
    pub fn exceeded(
        &self,
        elapsed_ms: u64,
        telemetry: &WorkflowTelemetry,
    ) -> Option<WorkflowStopReason> {
        if let Some(max_wall_secs) = self.max_wall_secs {
            if elapsed_ms >= max_wall_secs.saturating_mul(1000) {
                return Some(WorkflowStopReason::WallClockBudget {
                    max_wall_secs,
                    elapsed_ms,
                });
            }
        }
        if let Some(max_tokens) = self.max_tokens {
            let used_tokens = telemetry.measured_tokens();
            if used_tokens >= max_tokens || telemetry.unmetered_llm_calls > 0 {
                return Some(WorkflowStopReason::TokenBudget {
                    max_tokens,
                    used_tokens,
                    unmetered_llm_calls: telemetry.unmetered_llm_calls,
                });
            }
        }
        None
    }
}

/// Why a workflow stopped before running all of its steps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkflowStopReason {
    /// `max_wall_secs` was reached.
    #[error("wall-clock budget exhausted: {elapsed_ms}ms elapsed, max_wall_secs={max_wall_secs}")]
    WallClockBudget {
        /// The configured limit.
        max_wall_secs: u64,
        /// Elapsed run time when the check fired.
        elapsed_ms: u64,
    },
    /// `max_tokens` was reached or halted on incomplete provider token accounting.
    #[error(
        "token budget exhausted: {used_tokens} measured tokens used, max_tokens={max_tokens} ({unmetered_llm_calls} LLM call(s) had missing or incomplete provider token accounting; any partial token fields were included in measured totals and halted the budget)"
    )]
    TokenBudget {
        /// The configured limit.
        max_tokens: u64,
        /// Measured tokens used when the check fired (including any partial
        /// reported token fields from calls counted in `unmetered_llm_calls`).
        used_tokens: u64,
        /// LLM calls with missing or incomplete provider token accounting
        /// (any partial token fields reported by those calls are included in
        /// `used_tokens`).
        unmetered_llm_calls: u64,
    },
}

/// Maximum recursion depth for nested step execution
const MAX_RECURSION_DEPTH: usize = 10;

/// Maximum number of workflow log entries before oldest entries are evicted.
const MAX_WORKFLOW_LOG_ENTRIES: usize = 1000;

/// Maximum number of items a single Loop step may iterate over.
pub const MAX_LOOP_ITEMS: usize = 1000;

/// Maximum number of step executions (every step run through the retry
/// runner, including loop iterations, condition branches and sub-workflow
/// steps) in one `execute` call. Bounds nested loops, whose item counts
/// multiply.
pub const MAX_STEP_EXECUTIONS: u64 = 10_000;

/// Typed workflow resource-limit errors (downcast from `anyhow::Error`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorkflowLimitError {
    /// A Loop step's item list exceeded [`MAX_LOOP_ITEMS`].
    #[error(
        "loop over '{variable}' has {items} items, exceeding the limit of {limit} \
         (MAX_LOOP_ITEMS); split the list across several loop steps or workflows"
    )]
    LoopTooManyItems {
        variable: String,
        items: usize,
        limit: usize,
    },
    /// The run exceeded [`MAX_STEP_EXECUTIONS`] step executions.
    #[error(
        "workflow run exceeded {limit} step executions (MAX_STEP_EXECUTIONS, counted \
         across loops, condition branches and sub-workflows); reduce loop sizes or \
         split the run into several workflows"
    )]
    StepExecutionLimit { limit: u64 },
}

/// Workflow execution context
#[derive(Debug, Clone)]
pub struct WorkflowContext {
    /// Workflow name for telemetry labeling
    pub workflow_name: Option<String>,
    /// Variables
    pub variables: HashMap<String, VarValue>,
    /// Working directory
    pub working_dir: PathBuf,
    /// Step results
    pub step_results: HashMap<String, StepResult>,
    /// Current step index
    pub current_step: usize,
    /// Workflow status
    pub status: WorkflowStatus,
    /// Start time
    pub started_at: Option<Instant>,
    /// Log messages
    pub logs: VecDeque<LogEntry>,
    /// Current recursion depth for nested steps
    pub recursion_depth: usize,
    /// Step IDs currently being executed (for cycle detection)
    pub executing_steps: Vec<String>,
    /// Step IDs executed inline by control-flow (condition/loop) - skip in top-level pass
    pub control_flow_managed_steps: std::collections::HashSet<String>,
    /// Workflow call stack for cycle detection in sub-workflows
    pub workflow_call_stack: Vec<String>,
    /// Aggregated workflow telemetry
    pub telemetry: WorkflowTelemetry,
    /// Step executions so far in this run, shared with sub-workflows so
    /// [`MAX_STEP_EXECUTIONS`] bounds the whole run.
    pub step_executions: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Resource budget of the running workflow
    pub budget: WorkflowBudget,
    /// Set when the run stopped early on a budget
    pub stop_reason: Option<WorkflowStopReason>,
    /// Timeout of the currently executing step attempt, if set by the step runner
    pub active_step_timeout: Option<Duration>,
    /// Whether this workflow context is running in dry-run mode
    pub dry_run: bool,
    /// Shared queue of late-completing `spawn_blocking` LLM outputs whose step
    /// timed out before the blocking closure returned.
    pub(crate) late_llm_settlements: std::sync::Arc<std::sync::Mutex<Vec<LlmCallOutput>>>,
}

/// Log entry
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: u64,
    pub level: LogLevel,
    pub message: String,
    pub step_id: Option<String>,
}

impl WorkflowContext {
    /// Create new context
    pub fn new(working_dir: impl Into<PathBuf>) -> Self {
        Self {
            workflow_name: None,
            variables: HashMap::new(),
            working_dir: working_dir.into(),
            step_results: HashMap::new(),
            current_step: 0,
            status: WorkflowStatus::Pending,
            started_at: None,
            logs: VecDeque::new(),
            recursion_depth: 0,
            executing_steps: Vec::new(),
            control_flow_managed_steps: std::collections::HashSet::new(),
            workflow_call_stack: Vec::new(),
            telemetry: WorkflowTelemetry::default(),
            step_executions: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            budget: WorkflowBudget::default(),
            stop_reason: None,
            active_step_timeout: None,
            dry_run: false,
            late_llm_settlements: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    /// Charge one step execution against [`MAX_STEP_EXECUTIONS`].
    fn charge_step_execution(&self) -> Result<(), WorkflowLimitError> {
        let prev = self
            .step_executions
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if prev >= MAX_STEP_EXECUTIONS {
            Err(WorkflowLimitError::StepExecutionLimit {
                limit: MAX_STEP_EXECUTIONS,
            })
        } else {
            Ok(())
        }
    }

    /// Whether the run has already used up [`MAX_STEP_EXECUTIONS`].
    fn step_executions_exhausted(&self) -> bool {
        self.step_executions
            .load(std::sync::atomic::Ordering::Relaxed)
            >= MAX_STEP_EXECUTIONS
    }

    /// Check if we can safely recurse into a step
    fn can_recurse(&self, step_id: &str) -> Result<(), String> {
        if self.recursion_depth >= MAX_RECURSION_DEPTH {
            return Err(format!(
                "Maximum recursion depth ({}) exceeded",
                MAX_RECURSION_DEPTH
            ));
        }
        if self.executing_steps.contains(&step_id.to_string()) {
            return Err(format!(
                "Circular reference detected: step '{}' is already executing",
                step_id
            ));
        }
        Ok(())
    }

    /// Enter a nested step execution
    fn enter_step(&mut self, step_id: &str) {
        self.recursion_depth += 1;
        self.executing_steps.push(step_id.to_string());
    }

    /// Exit a nested step execution
    fn exit_step(&mut self) {
        self.recursion_depth = self.recursion_depth.saturating_sub(1);
        self.executing_steps.pop();
    }

    /// Typed dependency error for clear handling
    ///
    /// When `current_iteration` is Some(idx), performs iteration-aware lookup:
    /// first tries `dep@idx` (same-iteration result), then falls back to plain `dep`
    /// (aggregate or pre-loop result).
    pub(crate) fn check_dependencies(
        &self,
        step: &WorkflowStep,
        all_step_ids: &std::collections::HashSet<String>,
        current_iteration: Option<usize>,
    ) -> Result<(), DependencyError> {
        for dep in &step.depends_on {
            // First verify the dependency is a known step ID
            if !all_step_ids.contains(dep) {
                return Err(DependencyError::Unknown(dep.clone()));
            }

            // Iteration-aware lookup: try dep@idx first if in loop context
            let result = if let Some(idx) = current_iteration {
                let iter_key = format!("{}@{}", dep, idx);
                self.step_results
                    .get(&iter_key)
                    .or_else(|| self.step_results.get(dep))
            } else {
                self.step_results.get(dep)
            };

            match result {
                Some(result) if result.status == StepStatus::Completed => continue,
                Some(result) => {
                    return Err(DependencyError::NotSatisfied {
                        dep: dep.clone(),
                        status: result.status,
                    });
                }
                None => {
                    return Err(DependencyError::NotExecuted(dep.clone()));
                }
            }
        }
        Ok(())
    }
}

/// Typed dependency error for proper handling
#[derive(Debug, Clone)]
pub enum DependencyError {
    /// Dependency ID doesn't exist in workflow definition (always fatal)
    Unknown(String),
    /// Dependency exists but hasn't been executed yet
    NotExecuted(String),
    /// Dependency executed but not completed (failed/skipped)
    NotSatisfied { dep: String, status: StepStatus },
}

impl std::fmt::Display for DependencyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DependencyError::Unknown(dep) => write!(f, "Unknown dependency: '{}'", dep),
            DependencyError::NotExecuted(dep) => write!(f, "Dependency '{}' not yet executed", dep),
            DependencyError::NotSatisfied { dep, status } => {
                write!(
                    f,
                    "Dependency '{}' not satisfied (status: {:?})",
                    dep, status
                )
            }
        }
    }
}

impl DependencyError {
    /// Returns true if this is a definition error (should always fail)
    pub fn is_definition_error(&self) -> bool {
        matches!(self, DependencyError::Unknown(_))
    }
}

impl WorkflowContext {
    /// Set variable
    pub fn set_var(&mut self, name: impl Into<String>, value: impl Into<VarValue>) {
        self.variables.insert(name.into(), value.into());
    }

    /// Get variable
    pub fn get_var(&self, name: &str) -> Option<&VarValue> {
        self.variables.get(name)
    }

    /// Substitute variables in a string
    pub fn substitute(&self, template: &str) -> String {
        Self::substitute_impl(template, &self.variables, false)
    }

    /// Substitute variables with quote-context-aware shell quoting, returning
    /// `Err` when a placeholder stands inside backticks or a here-document
    /// where no quoting can make untrusted data inert.
    pub fn try_substitute_shell_safe(&self, template: &str) -> Result<String> {
        Self::try_substitute_shell_safe_impl(template, &self.variables)
    }

    /// Substitute variables with quote-context-aware shell quoting to prevent injection.
    ///
    /// - Unquoted context: wrapped in POSIX single quotes `'...'` (`'` -> `'\''`).
    /// - Single-quoted context (`'...'`): spliced with `'` escaped as `'\''`.
    /// - Double-quoted context (`"..."`): `\`, `"`, `$`, and `` ` `` escaped with `\`.
    /// - Backticks / here-docs / `$'...'` ANSI-C quotes / `$"..."` locale quotes:
    ///   refused (`try_substitute_shell_safe` returns `Err`; this infallible wrapper
    ///   returns `"false"` so untrusted values never run).
    pub fn substitute_shell_safe(&self, template: &str) -> String {
        Self::try_substitute_shell_safe_impl(template, &self.variables)
            .unwrap_or_else(|_| "false".to_string())
    }

    fn try_substitute_shell_safe_impl(
        template: &str,
        variables: &HashMap<String, VarValue>,
    ) -> Result<String> {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum ShellQuoting {
            Unquoted,
            Single,
            Double,
            Backtick,
            AnsiC,
            LocaleDouble,
        }

        fn unsafe_quoting_reason(heredoc: bool, quoting: ShellQuoting) -> Option<&'static str> {
            if heredoc {
                Some("after a here-document operator")
            } else {
                match quoting {
                    ShellQuoting::Backtick => Some("inside backticks"),
                    ShellQuoting::AnsiC => Some("inside ANSI-C $'...' quotes"),
                    ShellQuoting::LocaleDouble => Some("inside locale $\"...\" quotes"),
                    ShellQuoting::Unquoted | ShellQuoting::Single | ShellQuoting::Double => None,
                }
            }
        }

        fn quote_in_shell_context(value: &str, quoting: ShellQuoting) -> Option<String> {
            match quoting {
                ShellQuoting::Unquoted => Some(WorkflowContext::shell_quote(value)),
                ShellQuoting::Single => Some(value.replace('\'', "'\\''")),
                ShellQuoting::Double => {
                    let mut escaped = String::with_capacity(value.len());
                    for c in value.chars() {
                        if matches!(c, '\\' | '"' | '$' | '`') {
                            escaped.push('\\');
                        }
                        escaped.push(c);
                    }
                    Some(escaped)
                }
                ShellQuoting::Backtick | ShellQuoting::AnsiC | ShellQuoting::LocaleDouble => None,
            }
        }

        let mut result = String::with_capacity(template.len());
        let mut quoting = vec![ShellQuoting::Unquoted];
        let mut heredoc = false;
        let mut word_start = true;
        let mut rest = template;

        while !rest.is_empty() {
            let current = *quoting.last().unwrap_or(&ShellQuoting::Unquoted);

            if let Some(after_open) = rest.strip_prefix("${") {
                if let Some(end) = after_open.find('}') {
                    let name = &after_open[..end];
                    let token = &rest[..end + 3];
                    if let Some(reason) = unsafe_quoting_reason(heredoc, current) {
                        anyhow::bail!(
                            "workflow shell placeholder '{}' stands {}, where no quoting makes its value inert",
                            token,
                            reason
                        );
                    }
                    if let Some(value) = variables.get(name).map(VarValue::as_template_string) {
                        let quoted = quote_in_shell_context(&value, current).ok_or_else(|| {
                            anyhow!(
                                "workflow shell placeholder '{}' cannot be safely quoted",
                                token
                            )
                        })?;
                        result.push_str(&quoted);
                    } else {
                        result.push_str(token);
                    }
                    rest = &after_open[end + 1..];
                    word_start = false;
                    continue;
                } else {
                    result.push_str("${");
                    rest = after_open;
                    word_start = false;
                    continue;
                }
            }

            if rest.starts_with('$')
                && !rest.starts_with("$(")
                && !rest.starts_with("$'")
                && !rest.starts_with("$\"")
            {
                let best = variables
                    .iter()
                    .filter(|(name, _value)| {
                        !name.is_empty() && rest[1..].starts_with(name.as_str())
                    })
                    .max_by_key(|(name, _)| name.len());

                if let Some((name, value)) = best {
                    let token = &rest[..1 + name.len()];
                    if let Some(reason) = unsafe_quoting_reason(heredoc, current) {
                        anyhow::bail!(
                            "workflow shell placeholder '{}' stands {}, where no quoting makes its value inert",
                            token,
                            reason
                        );
                    }
                    let val_str = value.as_template_string();
                    let quoted = quote_in_shell_context(&val_str, current).ok_or_else(|| {
                        anyhow!(
                            "workflow shell placeholder '{}' cannot be safely quoted",
                            token
                        )
                    })?;
                    result.push_str(&quoted);
                    rest = &rest[1 + name.len()..];
                    word_start = false;
                    continue;
                }
            }

            let c = rest.chars().next().unwrap_or_default();
            let mut len = c.len_utf8();
            match current {
                ShellQuoting::Single => {
                    if c == '\'' {
                        quoting.pop();
                    }
                }
                ShellQuoting::AnsiC => match c {
                    '\\' => len += rest[len..].chars().next().map_or(0, char::len_utf8),
                    '\'' => {
                        quoting.pop();
                    }
                    _ => {}
                },
                ShellQuoting::LocaleDouble => match c {
                    '\\' => len += rest[len..].chars().next().map_or(0, char::len_utf8),
                    '"' => {
                        quoting.pop();
                    }
                    _ => {}
                },
                ShellQuoting::Backtick => match c {
                    '\\' => len += rest[len..].chars().next().map_or(0, char::len_utf8),
                    '`' => {
                        quoting.pop();
                    }
                    _ => {}
                },
                ShellQuoting::Unquoted | ShellQuoting::Double => match c {
                    '\\' => len += rest[len..].chars().next().map_or(0, char::len_utf8),
                    '$' if current == ShellQuoting::Unquoted && rest.starts_with("$'") => {
                        len += 1;
                        quoting.push(ShellQuoting::AnsiC);
                    }
                    '$' if current == ShellQuoting::Unquoted && rest.starts_with("$\"") => {
                        len += 1;
                        quoting.push(ShellQuoting::LocaleDouble);
                    }
                    '\'' if current == ShellQuoting::Unquoted => quoting.push(ShellQuoting::Single),
                    '"' if current == ShellQuoting::Unquoted => quoting.push(ShellQuoting::Double),
                    '"' => {
                        quoting.pop();
                    }
                    '`' => quoting.push(ShellQuoting::Backtick),
                    '$' if rest.starts_with("$(") => {
                        len += 1;
                        quoting.push(ShellQuoting::Unquoted);
                    }
                    '(' if current == ShellQuoting::Unquoted => {
                        quoting.push(ShellQuoting::Unquoted);
                    }
                    ')' if current == ShellQuoting::Unquoted && quoting.len() > 1 => {
                        quoting.pop();
                    }
                    '#' if current == ShellQuoting::Unquoted && word_start => {
                        len = rest.find('\n').unwrap_or(rest.len());
                    }
                    '<' if current == ShellQuoting::Unquoted && rest.starts_with("<<") => {
                        heredoc = true;
                    }
                    _ => {}
                },
            }
            word_start = current == ShellQuoting::Unquoted
                && matches!(c, ' ' | '\t' | '\n' | ';' | '|' | '&' | '(');
            result.push_str(&rest[..len]);
            rest = &rest[len..];
        }

        Ok(result)
    }

    fn substitute_impl(
        template: &str,
        variables: &HashMap<String, VarValue>,
        shell_quote: bool,
    ) -> String {
        // Single left-to-right scan. Two properties the old replace-in-a-loop
        // approach lacked:
        //
        // 1. Deterministic longest match: with both `$item` and `$item_count`
        //    defined, `$item_count` always resolves to `item_count` — the old
        //    code iterated a HashMap and, whenever `item` came first, rewrote
        //    `$item_count` to `<item value>_count` (which then shell-executed).
        // 2. Substituted values are never re-scanned, so a value containing
        //    `$other` is inserted literally instead of being re-substituted
        //    in a later, order-dependent pass.
        let mut result = String::with_capacity(template.len());
        let mut rest = template;

        while let Some(pos) = rest.find('$') {
            result.push_str(&rest[..pos]);
            rest = &rest[pos..];

            // ${name} form
            if let Some(after_open) = rest.strip_prefix("${") {
                match after_open.find('}') {
                    Some(end) => {
                        let name = &after_open[..end];
                        match variables.get(name).map(VarValue::as_template_string) {
                            Some(value) => {
                                result.push_str(&Self::maybe_shell_quote(&value, shell_quote))
                            }
                            // Unknown variable: keep the placeholder verbatim
                            None => result.push_str(&rest[..end + 3]),
                        }
                        rest = &after_open[end + 1..];
                    }
                    // Unclosed placeholder: emit verbatim and keep scanning
                    None => {
                        result.push_str("${");
                        rest = after_open;
                    }
                }
                continue;
            }

            // $name form: the longest variable name matching at this position
            // wins, regardless of HashMap iteration order.
            let best = variables
                .iter()
                .filter(|(name, _value)| !name.is_empty() && rest[1..].starts_with(name.as_str()))
                .max_by_key(|(name, _)| name.len());

            match best {
                Some((name, value)) => {
                    let value = value.as_template_string();
                    result.push_str(&Self::maybe_shell_quote(&value, shell_quote));
                    rest = &rest[1 + name.len()..];
                }
                // Lone '$' (no variable matches here): emit verbatim
                None => {
                    result.push('$');
                    rest = &rest[1..];
                }
            }
        }

        result.push_str(rest);
        result
    }

    /// Apply POSIX shell quoting when the substitution target is a shell command.
    fn maybe_shell_quote(value: &str, shell_quote: bool) -> String {
        if shell_quote {
            Self::shell_quote(value)
        } else {
            value.to_string()
        }
    }

    /// POSIX shell quoting: wrap in single quotes, escape internal single quotes.
    fn shell_quote(s: &str) -> String {
        // Single-quoted strings in POSIX shell treat everything as literal
        // except single quotes themselves. Escape them by ending the quoted
        // section, adding an escaped single quote, and reopening.
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    /// Evaluate a simple condition
    pub fn evaluate_condition(&self, condition: &str) -> bool {
        let trimmed_raw = condition.trim();

        // Truthy check for lowered SWL `Conditional` workflows (matches
        // `SwlRuntime::condition_result_is_true` plus dry-run LLM outputs).
        if let Some(inner) = trimmed_raw.strip_prefix("truthy(") {
            return match inner.strip_suffix(')') {
                Some(var_name) => match self.variables.get(var_name.trim()) {
                    Some(VarValue::Boolean(b)) => *b,
                    Some(VarValue::Number(n)) => *n != 0.0,
                    Some(VarValue::String(s)) => {
                        let t = s.trim();
                        t.eq_ignore_ascii_case("true")
                            || t.eq_ignore_ascii_case("yes")
                            || t == "1"
                            || t.eq_ignore_ascii_case("t")
                            || t.eq_ignore_ascii_case("y")
                            || (self.dry_run && t.starts_with("(dry-run) "))
                    }
                    _ => false,
                },
                None => false,
            };
        }

        // Non-empty variable check (inspected directly on the variable without
        // parsing variable contents as `==` comparisons). Malformed syntax fails closed.
        if let Some(inner) = trimmed_raw.strip_prefix("non_empty(") {
            return match inner.strip_suffix(')') {
                Some(var_name) => match self.variables.get(var_name.trim()) {
                    Some(VarValue::Boolean(b)) => *b,
                    Some(VarValue::Number(n)) => *n != 0.0,
                    Some(VarValue::String(s)) => !s.trim().is_empty(),
                    Some(VarValue::List(items)) => !items.is_empty(),
                    Some(VarValue::Map(m)) => !m.is_empty(),
                    Some(VarValue::Null) | None => false,
                },
                None => false,
            };
        }

        let raw_has_equality = trimmed_raw.contains("==");
        let condition = self.substitute(condition);

        // Simple evaluations
        if condition == "true" {
            return true;
        }
        if condition == "false" {
            return false;
        }

        // Check for variable existence. A malformed expression (missing the
        // closing paren) fails CLOSED instead of falling through to the
        // truthiness check below, which would report it as true.
        if let Some(inner) = condition.strip_prefix("defined(") {
            return match inner.strip_suffix(')') {
                Some(var_name) => self.variables.contains_key(var_name),
                None => false,
            };
        }

        // Check for step success (same fail-closed policy on malformed input)
        if let Some(inner) = condition.strip_prefix("success(") {
            return match inner.strip_suffix(')') {
                Some(step_id) => self
                    .step_results
                    .get(step_id)
                    .map(|r| r.status == StepStatus::Completed)
                    .unwrap_or(false),
                None => false,
            };
        }

        // Check for step failure (same fail-closed policy on malformed input)
        if let Some(inner) = condition.strip_prefix("failed(") {
            return match inner.strip_suffix(')') {
                Some(step_id) => self
                    .step_results
                    .get(step_id)
                    .map(|r| r.status == StepStatus::Failed)
                    .unwrap_or(false),
                None => false,
            };
        }

        // Simple equality check — only when the condition template itself wrote
        // `==`, so free-text values like `python -c 'assert x==1'` in `${var}`
        // are never misparsed as equality comparisons.
        if raw_has_equality && condition.contains("==") {
            let parts: Vec<&str> = condition.split("==").collect();
            return parts.len() == 2 && parts[0].trim() == parts[1].trim();
        }

        // Non-empty check
        !condition.is_empty() && condition != "0"
    }

    /// Log a message.
    ///
    /// When the number of log entries exceeds MAX_WORKFLOW_LOG_ENTRIES, the
    /// oldest entries are removed to stay within the limit.
    pub fn log(&mut self, level: LogLevel, message: impl Into<String>, step_id: Option<String>) {
        self.logs.push_back(LogEntry {
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            level,
            message: message.into(),
            step_id,
        });
        while self.logs.len() > MAX_WORKFLOW_LOG_ENTRIES {
            self.logs.pop_front();
        }
    }

    /// Get elapsed time in milliseconds
    pub fn elapsed_ms(&self) -> u64 {
        self.started_at
            .map(|s| s.elapsed().as_millis() as u64)
            .unwrap_or(0)
    }

    /// The stop reason if the running workflow has used up its budget.
    pub fn budget_exceeded(&self) -> Option<WorkflowStopReason> {
        self.budget.exceeded(self.elapsed_ms(), &self.telemetry)
    }

    /// Drain any `spawn_blocking` LLM call outputs that finished after their
    /// step timeout already fired, folding their reported usage/cost into
    /// `self.telemetry` without double-counting `llm_calls`.
    pub fn drain_late_llm_settlements(&mut self) {
        let settled: Vec<LlmCallOutput> = {
            let mut guard = self
                .late_llm_settlements
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *guard)
        };
        for output in settled {
            if let Some(usage) = output.usage {
                self.telemetry.prompt_tokens += usage.prompt_tokens;
                self.telemetry.completion_tokens += usage.completion_tokens;
                self.telemetry.total_tokens += usage.total_tokens;
                if usage.is_complete_for_budget() && !output.has_unmetered_rounds {
                    self.telemetry.unmetered_llm_calls =
                        self.telemetry.unmetered_llm_calls.saturating_sub(1);
                }
                let measured = usage.measured_tokens();
                if measured > 0 {
                    add_tokens_processed(measured);
                }
            }
            if let Some(c) = output.cost_usd {
                self.telemetry.cost_usd = Some(self.telemetry.cost_usd.unwrap_or(0.0) + c);
                self.telemetry.uncosted_llm_calls =
                    self.telemetry.uncosted_llm_calls.saturating_sub(1);
            }
        }
    }

    /// Budget check before a control-flow body step (loop iteration, `until`
    /// pass, condition branch): once the run is over budget (or already
    /// stopped on one), record the typed stop reason and return it as the
    /// error, so the body stops before starting a step it cannot afford —
    /// the same stop the top-level loop makes between steps.
    fn stop_if_over_budget(&mut self, before: impl FnOnce() -> String) -> Result<()> {
        self.drain_late_llm_settlements();
        if let Some(reason) = self.stop_reason.clone().or_else(|| self.budget_exceeded()) {
            self.log(
                LogLevel::Error,
                format!("Workflow stopped before {}: {}", before(), reason),
                None,
            );
            self.stop_reason = Some(reason.clone());
            return Err(reason.into());
        }
        Ok(())
    }

    fn record_llm_call(&mut self, output: &LlmCallOutput, latency_ms: u64) {
        self.telemetry.llm_calls += 1;
        self.telemetry.llm_latency_ms += latency_ms;

        let usage = output.usage.unwrap_or_default();
        self.telemetry.prompt_tokens += usage.prompt_tokens;
        self.telemetry.completion_tokens += usage.completion_tokens;
        self.telemetry.total_tokens += usage.total_tokens;
        self.telemetry.add_reported_cost(output.cost_usd);

        if !output
            .usage
            .as_ref()
            .is_some_and(LlmTokenUsage::is_complete_for_budget)
            || output.has_unmetered_rounds
        {
            self.telemetry.unmetered_llm_calls += 1;
        }

        let measured = usage.measured_tokens();
        if measured > 0 {
            add_tokens_processed(measured);
        }

        record_workflow_llm_call(
            self.workflow_name.as_deref().unwrap_or("unknown"),
            output.model.as_deref().unwrap_or("unknown"),
            latency_ms,
            usage.prompt_tokens,
            usage.completion_tokens,
            usage.total_tokens,
            output.cost_usd,
        );
    }

    fn finalize_telemetry(&mut self) {
        self.telemetry.completed_steps = self
            .step_results
            .values()
            .filter(|result| result.status == StepStatus::Completed)
            .count() as u64;
        self.telemetry.failed_steps = self
            .step_results
            .values()
            .filter(|result| result.status == StepStatus::Failed)
            .count() as u64;
        self.telemetry.skipped_steps = self
            .step_results
            .values()
            .filter(|result| result.status == StepStatus::Skipped)
            .count() as u64;
    }
}

/// Type alias for tool handler function
/// Async tool handler for workflow Tool steps (review finding: the previous
/// sync handler type forced a `block_in_place`/`block_on` bridge inside the
/// workflow executor, which froze a runtime worker and defeated the
/// workflow's `tokio::select!` timeout).
pub type ToolHandler = Box<
    dyn Fn(&str, &HashMap<String, String>) -> futures::future::BoxFuture<'static, Result<String>>
        + Send
        + Sync,
>;

/// Async LLM handler for workflow Llm steps.
///
/// Must return a future rather than a finished result: the step runs inside
/// a `tokio::select!` against its timeout, and a sync handler (the previous
/// type, bridged with `block_in_place`/`block_on` in the CLI) blocked the very
/// first poll of the step future until the model answered, so the timeout arm
/// could never fire for Llm steps — the same defect already fixed for
/// [`ToolHandler`].
pub type LlmHandler = Box<
    dyn Fn(&str, &[String]) -> futures::future::BoxFuture<'static, Result<LlmCallOutput>>
        + Send
        + Sync,
>;

/// Upper bound on a single retry backoff sleep. `delay_secs * 2^(n-1)`
/// overflowed (panic in debug, wrap to 0 in release) and a large configured
/// delay slept practically forever outside any timeout.
pub const MAX_BACKOFF_SECS: u64 = 60;

/// Upper bound on `retry.max_attempts`; larger values are clamped (with a
/// warning) when a workflow is registered.
pub const MAX_RETRY_ATTEMPTS: u32 = 10;

/// Backoff before retry `attempt` (1-based: the first retry is attempt 1).
/// Saturating and clamped to [`MAX_BACKOFF_SECS`] for any input.
pub fn retry_backoff_secs(retry: &RetryConfig, attempt: u32) -> u64 {
    let delay = if retry.exponential {
        let factor = 2u64
            .checked_pow(attempt.saturating_sub(1))
            .unwrap_or(u64::MAX);
        retry.delay_secs.saturating_mul(factor)
    } else {
        retry.delay_secs
    };
    delay.min(MAX_BACKOFF_SECS)
}

/// Clamp every step's `retry.max_attempts` to [`MAX_RETRY_ATTEMPTS`],
/// warning for each step that asked for more.
fn clamp_retry_attempts(workflow: &mut Workflow) {
    for step in &mut workflow.steps {
        if step.retry.max_attempts > MAX_RETRY_ATTEMPTS {
            tracing::warn!(
                workflow = %workflow.name,
                step = %step.id,
                requested = step.retry.max_attempts,
                limit = MAX_RETRY_ATTEMPTS,
                "workflow step retry.max_attempts clamped"
            );
            step.retry.max_attempts = MAX_RETRY_ATTEMPTS;
        }
    }
}

type SharedToolHandler = Arc<
    dyn Fn(&str, &HashMap<String, String>) -> futures::future::BoxFuture<'static, Result<String>>
        + Send
        + Sync,
>;

type SharedLlmHandler = Arc<
    dyn Fn(&str, &[String]) -> futures::future::BoxFuture<'static, Result<LlmCallOutput>>
        + Send
        + Sync,
>;

/// Callback invoked by [`StepType::Pause`] in live execution to obtain explicit
/// user/operator confirmation (`Ok(true)` to continue, `Ok(false)` to abort).
pub type PauseHandler = Box<dyn Fn(&str) -> Result<bool> + Send + Sync>;

type SharedPauseHandler = Arc<dyn Fn(&str) -> Result<bool> + Send + Sync>;

/// Workflow executor
pub struct WorkflowExecutor {
    /// Registered workflows
    workflows: HashMap<String, Workflow>,
    /// Tool execution handler (injected)
    tool_handler: Option<SharedToolHandler>,
    /// LLM execution handler (injected)
    llm_handler: Option<SharedLlmHandler>,
    /// Confirmation handler for interactive `pause` steps (injected)
    pause_handler: Option<SharedPauseHandler>,
    /// Dry-run mode (log but don't execute)
    dry_run: bool,
    /// Safety policy used to build workflow-root-scoped checkers for shell steps
    safety_config: crate::config::SafetyConfig,
    /// Per-workflow resource budgets (by workflow name)
    budgets: HashMap<String, WorkflowBudget>,
    /// Workflows enabled for concurrent ready-wave execution (e.g. lowered SWL).
    parallel_waves: HashSet<String>,
    /// Default step timeout in seconds when a step omits `timeout_secs`.
    default_step_timeout_secs: u64,
}

impl WorkflowExecutor {
    /// Create new executor in live mode
    pub fn new() -> Self {
        Self::new_with_config(&crate::config::SafetyConfig::default())
    }

    /// Create new executor in dry-run mode
    pub fn new_dry_run() -> Self {
        Self::new_dry_run_with_config(&crate::config::SafetyConfig::default())
    }

    /// Create new executor in live mode using the provided safety config.
    pub fn new_with_config(safety_config: &crate::config::SafetyConfig) -> Self {
        Self {
            workflows: HashMap::new(),
            tool_handler: None,
            llm_handler: None,
            pause_handler: None,
            dry_run: false,
            safety_config: safety_config.clone(),
            budgets: HashMap::new(),
            parallel_waves: HashSet::new(),
            default_step_timeout_secs: DEFAULT_STEP_TIMEOUT_SECS,
        }
    }

    /// Create new executor in dry-run mode using the provided safety config.
    pub fn new_dry_run_with_config(safety_config: &crate::config::SafetyConfig) -> Self {
        Self {
            dry_run: true,
            ..Self::new_with_config(safety_config)
        }
    }

    /// Set the default per-step timeout (honoring `config.agent.step_timeout_secs`).
    pub fn with_step_timeout_secs(mut self, secs: u64) -> Self {
        self.default_step_timeout_secs = secs.max(1);
        self
    }

    /// Set confirmation handler for executing interactive `pause` steps in live mode.
    pub fn with_pause_handler<F>(mut self, handler: F) -> Self
    where
        F: Fn(&str) -> Result<bool> + Send + Sync + 'static,
    {
        self.pause_handler = Some(Arc::new(handler));
        self
    }

    /// Set tool handler for executing tool steps
    pub fn with_tool_handler(mut self, handler: ToolHandler) -> Self {
        self.tool_handler = Some(Arc::from(handler));
        self
    }

    /// Set a synchronous LLM handler for executing LLM steps.
    ///
    /// The closure runs on the blocking thread pool (`spawn_blocking`) so a
    /// slow handler cannot stall the executor's poll and the step timeout
    /// still fires. On timeout the step fails immediately as unmetered, and if
    /// the blocking closure subsequently completes with reported usage/cost it
    /// is pushed into the run's `late_llm_settlements` queue for settlement.
    /// Prefer [`Self::with_async_llm_handler`] for real network clients.
    pub fn with_llm_handler<F, R>(mut self, handler: F) -> Self
    where
        F: Fn(&str, &[String]) -> Result<R> + Send + Sync + 'static,
        R: Into<LlmCallOutput>,
    {
        enum BlockingLlmSlot {
            Running,
            CancelledByCaller,
            Finished(Result<LlmCallOutput>),
            TakenByCaller,
        }

        struct CancelBlockingLlmGuard {
            slot: std::sync::Arc<std::sync::Mutex<BlockingLlmSlot>>,
            late_queue: Option<std::sync::Arc<std::sync::Mutex<Vec<LlmCallOutput>>>>,
            armed: bool,
        }

        impl Drop for CancelBlockingLlmGuard {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                let mut guard = self.slot.lock().unwrap_or_else(|e| e.into_inner());
                let prev = std::mem::replace(&mut *guard, BlockingLlmSlot::CancelledByCaller);
                drop(guard);
                if let BlockingLlmSlot::Finished(Ok(output)) = prev {
                    if let Some(ref queue) = self.late_queue {
                        queue.lock().unwrap_or_else(|e| e.into_inner()).push(output);
                    }
                }
            }
        }

        let handler = std::sync::Arc::new(handler);
        self.llm_handler = Some(Arc::new(move |prompt, context| {
            let handler = std::sync::Arc::clone(&handler);
            let prompt = prompt.to_string();
            let context = context.to_vec();
            let late_queue = CURRENT_WORKFLOW_STEP
                .try_with(|ctx| std::sync::Arc::clone(&ctx.late_llm_settlements))
                .ok();
            let slot = std::sync::Arc::new(std::sync::Mutex::new(BlockingLlmSlot::Running));
            let slot_for_worker = std::sync::Arc::clone(&slot);
            let queue_for_worker = late_queue.clone();
            Box::pin(async move {
                let mut cancel_guard = CancelBlockingLlmGuard {
                    slot: std::sync::Arc::clone(&slot),
                    late_queue,
                    armed: true,
                };
                crate::tools::workspace_root::spawn_blocking(move || {
                    let res = handler(&prompt, &context).map(Into::into);
                    let mut guard = slot_for_worker.lock().unwrap_or_else(|e| e.into_inner());
                    match &*guard {
                        BlockingLlmSlot::Running => {
                            *guard = BlockingLlmSlot::Finished(res);
                        }
                        BlockingLlmSlot::CancelledByCaller => {
                            drop(guard);
                            if let (Ok(output), Some(ref queue)) = (res, queue_for_worker) {
                                queue.lock().unwrap_or_else(|e| e.into_inner()).push(output);
                            }
                        }
                        BlockingLlmSlot::Finished(_) | BlockingLlmSlot::TakenByCaller => {}
                    }
                })
                .await
                .map_err(|e| anyhow!("LLM handler task failed: {}", e))?;

                cancel_guard.armed = false;
                let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
                match std::mem::replace(&mut *guard, BlockingLlmSlot::TakenByCaller) {
                    BlockingLlmSlot::Finished(res) => res,
                    _ => Err(anyhow!("LLM handler task finished without result")),
                }
            })
        }));
        self
    }

    /// Set an async LLM handler for executing LLM steps. The returned future
    /// is awaited inside the step's timeout `select!`, so dropping it on
    /// timeout cancels the in-flight request.
    pub fn with_async_llm_handler(mut self, handler: LlmHandler) -> Self {
        self.llm_handler = Some(Arc::from(handler));
        self
    }

    /// Enable concurrent ready-wave execution for the named workflow.
    pub fn enable_parallel_waves(&mut self, name: impl Into<String>) {
        self.parallel_waves.insert(name.into());
    }

    /// Register a workflow
    pub fn register(&mut self, mut workflow: Workflow) {
        clamp_retry_attempts(&mut workflow);
        self.workflows.insert(workflow.name.clone(), workflow);
    }

    /// Set (or, with an unbounded budget, clear) the resource budget of the
    /// workflow named `name`.
    pub fn set_budget(&mut self, name: impl Into<String>, budget: WorkflowBudget) {
        let name = name.into();
        if budget.is_unbounded() {
            self.budgets.remove(&name);
        } else {
            self.budgets.insert(name, budget);
        }
    }

    /// The resource budget of the workflow named `name`.
    pub fn budget(&self, name: &str) -> WorkflowBudget {
        self.budgets.get(name).copied().unwrap_or_default()
    }

    /// Load workflow from YAML string (including its top-level
    /// `max_wall_secs` / `max_tokens` budget, if any).
    pub fn load_yaml(&mut self, yaml: &str) -> Result<()> {
        let workflow: Workflow = serde_yaml::from_str(yaml)
            .map_err(|e| anyhow!("Failed to parse workflow YAML: {}", e))?;
        let budget: WorkflowBudget = serde_yaml::from_str(yaml)
            .map_err(|e| anyhow!("Failed to parse workflow budget: {}", e))?;
        self.set_budget(workflow.name.clone(), budget);
        self.register(workflow);
        Ok(())
    }

    /// Load workflow from file
    pub fn load_file(&mut self, path: &Path) -> Result<()> {
        let content = crate::tools::file::read_to_string_capped(
            path,
            crate::tools::file::MAX_SOURCE_READ_SIZE,
        )?;
        self.load_yaml(&content)
    }

    /// Get workflow by name
    pub fn get(&self, name: &str) -> Option<&Workflow> {
        self.workflows.get(name)
    }

    /// List all workflows
    pub fn list(&self) -> Vec<&Workflow> {
        self.workflows.values().collect()
    }

    /// List workflows by category
    pub fn list_by_category(&self, category: &str) -> Vec<&Workflow> {
        self.workflows
            .values()
            .filter(|w| w.category == category)
            .collect()
    }

    /// Validate a loaded workflow (and any reachable sub-workflows) for
    /// duplicate step IDs, unknown/cyclic `depends_on`, invalid
    /// `Condition`/`Loop`/`Until` step targets or bounds, and missing/cyclic
    /// `SubWorkflow` targets.
    pub fn validate_loaded_workflow(&self, name: &str) -> Vec<String> {
        let mut issues = Vec::new();
        let mut stack = Vec::new();
        let mut validated = HashSet::new();
        self.validate_workflow_recursive(name, &mut stack, &mut validated, &mut issues);
        issues
    }

    fn validate_workflow_recursive(
        &self,
        name: &str,
        stack: &mut Vec<String>,
        validated: &mut HashSet<String>,
        issues: &mut Vec<String>,
    ) {
        if stack.iter().any(|item| item == name) {
            issues.push(format!(
                "Sub-workflow cycle detected: {} -> {}",
                stack.join(" -> "),
                name
            ));
            return;
        }
        if validated.contains(name) {
            return;
        }
        let Some(workflow) = self.workflows.get(name) else {
            issues.push(format!("Workflow '{}' is not loaded", name));
            return;
        };

        stack.push(name.to_string());

        let mut seen_ids = HashSet::new();
        for step in &workflow.steps {
            if step.id.contains('@') {
                issues.push(format!(
                    "Workflow '{}' step id '{}' cannot contain '@' (reserved for loop iteration suffixes)",
                    name, step.id
                ));
            }
            if !seen_ids.insert(step.id.as_str()) {
                issues.push(format!(
                    "Workflow '{}' has duplicate step id '{}'",
                    name, step.id
                ));
            }
        }

        let step_map: HashMap<&str, &WorkflowStep> =
            workflow.steps.iter().map(|s| (s.id.as_str(), s)).collect();

        for step in &workflow.steps {
            for dep in &step.depends_on {
                if !step_map.contains_key(dep.as_str()) {
                    issues.push(format!(
                        "Workflow '{}' step '{}' depends on unknown step '{}'",
                        name, step.id, dep
                    ));
                }
            }

            match &step.step_type {
                StepType::Condition {
                    then_steps,
                    else_steps,
                    ..
                } => {
                    for target in then_steps {
                        if !step_map.contains_key(target.as_str()) {
                            issues.push(format!(
                                "Workflow '{}' condition step '{}' references unknown then_step '{}'",
                                name, step.id, target
                            ));
                        }
                    }
                    if let Some(else_ids) = else_steps {
                        for target in else_ids {
                            if !step_map.contains_key(target.as_str()) {
                                issues.push(format!(
                                    "Workflow '{}' condition step '{}' references unknown else_step '{}'",
                                    name, step.id, target
                                ));
                            }
                        }
                    }
                }
                StepType::Loop { do_steps, .. } => {
                    for target in do_steps {
                        if !step_map.contains_key(target.as_str()) {
                            issues.push(format!(
                                "Workflow '{}' loop step '{}' references unknown do_step '{}'",
                                name, step.id, target
                            ));
                        }
                    }
                }
                StepType::Until {
                    do_steps,
                    max_iterations,
                    ..
                } => {
                    if effective_until_iterations(*max_iterations).is_none() {
                        issues.push(format!(
                            "Workflow '{}' until step '{}' must have max_iterations >= 1 (got {})",
                            name, step.id, max_iterations
                        ));
                    }
                    for target in do_steps {
                        if !step_map.contains_key(target.as_str()) {
                            issues.push(format!(
                                "Workflow '{}' until step '{}' references unknown do_step '{}'",
                                name, step.id, target
                            ));
                        }
                    }
                }
                StepType::SubWorkflow { workflow_name, .. } => {
                    if !self.workflows.contains_key(workflow_name) {
                        issues.push(format!(
                            "Workflow '{}' step '{}' references unknown sub_workflow '{}'",
                            name, step.id, workflow_name
                        ));
                    } else {
                        self.validate_workflow_recursive(workflow_name, stack, validated, issues);
                    }
                }
                _ => {}
            }
        }

        // Detect dependency cycles in `depends_on` via 3-color DFS (0=unvisited, 1=visiting, 2=done).
        let mut color: HashMap<&str, u8> = HashMap::new();
        fn has_cycle<'a>(
            node: &'a str,
            step_map: &HashMap<&'a str, &'a WorkflowStep>,
            color: &mut HashMap<&'a str, u8>,
        ) -> Option<String> {
            match color.get(node).copied().unwrap_or(0) {
                1 => return Some(node.to_string()),
                2 => return None,
                _ => {}
            }
            color.insert(node, 1);
            if let Some(step) = step_map.get(node) {
                for dep in &step.depends_on {
                    if step_map.contains_key(dep.as_str()) {
                        if let Some(cyc) = has_cycle(dep.as_str(), step_map, color) {
                            return Some(cyc);
                        }
                    }
                }
            }
            color.insert(node, 2);
            None
        }
        for step in &workflow.steps {
            if color.get(step.id.as_str()).copied().unwrap_or(0) == 0 {
                if let Some(cyc) = has_cycle(step.id.as_str(), &step_map, &mut color) {
                    issues.push(format!(
                        "Workflow '{}' contains a dependency cycle involving step '{}'",
                        name, cyc
                    ));
                    break;
                }
            }
        }

        stack.pop();
        validated.insert(name.to_string());
    }

    /// Execute a workflow
    pub async fn execute(
        &self,
        name: &str,
        inputs: HashMap<String, VarValue>,
        working_dir: PathBuf,
    ) -> Result<WorkflowResult> {
        // Start with empty call stack for top-level execution
        self.execute_with_call_stack(name, inputs, working_dir, Vec::new(), None)
            .await
    }

    /// Execute a workflow as a checkpointed run: after every top-level step
    /// the run's state is written to `run.store`, and when `run` resumes a
    /// checkpoint, its variables are restored and every top-level step that
    /// completed with an unchanged definition is skipped (not re-run, not
    /// re-billed). Explicit `inputs` override restored variables.
    pub async fn execute_run(
        &self,
        name: &str,
        inputs: HashMap<String, VarValue>,
        working_dir: PathBuf,
        run: WorkflowRun,
    ) -> Result<WorkflowResult> {
        self.execute_workflow(name, inputs, working_dir, Vec::new(), None, Some(run))
            .await
    }

    /// Execute a workflow with call stack tracking for cycle detection
    async fn execute_with_call_stack(
        &self,
        name: &str,
        inputs: HashMap<String, VarValue>,
        working_dir: PathBuf,
        call_stack: Vec<String>,
        step_executions: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    ) -> Result<WorkflowResult> {
        self.execute_workflow(name, inputs, working_dir, call_stack, step_executions, None)
            .await
    }

    /// Execute a workflow; `run` enables checkpointing / resume (top-level
    /// runs only — sub-workflows are part of their parent's step).
    async fn execute_workflow(
        &self,
        name: &str,
        inputs: HashMap<String, VarValue>,
        working_dir: PathBuf,
        call_stack: Vec<String>,
        step_executions: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
        run: Option<WorkflowRun>,
    ) -> Result<WorkflowResult> {
        // Check for workflow-level cycles
        if call_stack.contains(&name.to_string()) {
            return Err(anyhow!(
                "Workflow cycle detected: {} is already in call stack {:?}",
                name,
                call_stack
            ));
        }

        // Check max workflow nesting depth
        const MAX_WORKFLOW_DEPTH: usize = 10;
        if call_stack.len() >= MAX_WORKFLOW_DEPTH {
            return Err(anyhow!(
                "Maximum workflow nesting depth ({}) exceeded",
                MAX_WORKFLOW_DEPTH
            ));
        }

        let workflow = self
            .workflows
            .get(name)
            .ok_or_else(|| anyhow!("Workflow not found: {}", name))?
            .clone();

        let mut context = WorkflowContext::new(working_dir.clone());
        context.dry_run = self.dry_run;
        if let Some(counter) = step_executions {
            context.step_executions = counter;
        }
        context.workflow_name = Some(workflow.name.clone());
        context.started_at = Some(Instant::now());
        context.status = WorkflowStatus::Running;

        // Store call stack in context for sub-workflow calls
        let mut current_stack = call_stack;
        current_stack.push(name.to_string());
        context.workflow_call_stack = current_stack;
        context.budget = self.budget(name);

        // Set input variables, respecting declared `string` input types when a
        // scalar CLI value like `false` or `42` was parsed as JSON.
        for (key, value) in inputs {
            let declared_string = workflow
                .inputs
                .iter()
                .find(|spec| spec.name == key)
                .is_some_and(|spec| {
                    let t = spec.param_type.trim();
                    t.eq_ignore_ascii_case("string") || t.eq_ignore_ascii_case("str")
                });
            let coerced = if declared_string {
                match value {
                    VarValue::Boolean(_) | VarValue::Number(_) => {
                        VarValue::String(value.as_template_string())
                    }
                    other => other,
                }
            } else {
                value
            };
            context.set_var(&key, coerced);
        }

        // Resume: restore the checkpoint's variables (explicit inputs win)
        // and its completed step results. Failed/skipped results are not
        // restored — those steps run again and decide the verdict afresh.
        let resumed = run.as_ref().and_then(|run| run.resume_from.as_ref());
        if let Some(checkpoint) = resumed {
            if checkpoint.workflow_name != workflow.name {
                return Err(anyhow!(
                    "run '{}' is a run of workflow '{}', not '{}'",
                    checkpoint.run_id,
                    checkpoint.workflow_name,
                    workflow.name
                ));
            }
            for (key, value) in &checkpoint.variables {
                context
                    .variables
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
            for (key, result) in checkpoint.completed_results() {
                context.step_results.insert(key.clone(), result.clone());
            }
            context.log(
                LogLevel::Info,
                format!(
                    "Resuming run '{}' ({} completed step(s) in checkpoint)",
                    checkpoint.run_id,
                    checkpoint.completed_steps.len()
                ),
                None,
            );
        }
        let mut completed_steps: std::collections::BTreeMap<String, String> = resumed
            .map(|cp| cp.completed_steps.clone())
            .unwrap_or_default();

        // Set defaults for missing inputs
        for input in &workflow.inputs {
            if !context.variables.contains_key(&input.name) {
                if let Some(ref default) = input.default {
                    context.set_var(&input.name, default.clone());
                } else if input.required {
                    return Err(anyhow!("Missing required input: {}", input.name));
                }
            }
        }

        // Build set of all step IDs for dependency validation (unified with inline paths)
        let all_step_ids: std::collections::HashSet<String> =
            workflow.steps.iter().map(|s| s.id.clone()).collect();

        // Pre-mark every step referenced by a Condition or Loop as
        // control-flow-managed, regardless of document order. Marking used to
        // happen only when the Condition/Loop executed, so a referenced step
        // declared EARLIER in the document ran once in the top-level pass and
        // then again inline — double-executing shell side effects and
        // double-billing LLM steps.
        for step in &workflow.steps {
            match &step.step_type {
                StepType::Condition {
                    then_steps,
                    else_steps,
                    ..
                } => {
                    for step_id in then_steps {
                        context.control_flow_managed_steps.insert(step_id.clone());
                    }
                    if let Some(else_ids) = else_steps {
                        for step_id in else_ids {
                            context.control_flow_managed_steps.insert(step_id.clone());
                        }
                    }
                }
                StepType::Loop { do_steps, .. } => {
                    for step_id in do_steps {
                        context.control_flow_managed_steps.insert(step_id.clone());
                    }
                }
                StepType::Until { do_steps, .. } => {
                    for step_id in do_steps {
                        context.control_flow_managed_steps.insert(step_id.clone());
                    }
                }
                _ => {}
            }
        }

        // Execute steps (ready-wave concurrent dispatch when enabled for this workflow)
        if self.parallel_waves.contains(&workflow.name) {
            let mut handled: HashSet<String> = HashSet::new();

            // Pre-settle control-flow-managed steps and unchanged resumed checkpoint steps.
            for step in &workflow.steps {
                if context.control_flow_managed_steps.contains(&step.id) {
                    context.log(
                        LogLevel::Debug,
                        format!(
                            "Skipping step {} (already executed inline by control-flow)",
                            step.id
                        ),
                        Some(step.id.clone()),
                    );
                    handled.insert(step.id.clone());
                    continue;
                }

                if let Some(previous) = resumed.and_then(|cp| cp.completed_steps.get(&step.id)) {
                    let fingerprint = step_fingerprint(step);
                    let restored = context
                        .step_results
                        .get(&step.id)
                        .is_some_and(|r| r.status == StepStatus::Completed);
                    if *previous == fingerprint && restored {
                        context.log(
                            LogLevel::Info,
                            format!(
                                "Step '{}' completed in the resumed run; not re-run",
                                step.id
                            ),
                            Some(step.id.clone()),
                        );
                        completed_steps.insert(step.id.clone(), fingerprint);
                        handled.insert(step.id.clone());
                    } else {
                        context.log(
                            LogLevel::Warn,
                            format!(
                                "Step '{}' changed since the checkpoint; re-running it",
                                step.id
                            ),
                            Some(step.id.clone()),
                        );
                    }
                }
            }

            'wave_loop: while handled.len() < workflow.steps.len() {
                // Collect ready indices in declared order whose dependencies have all settled
                // (or reference an unknown step id, which fails immediately via check_dependencies).
                let mut ready_indices = Vec::new();
                for (idx, step) in workflow.steps.iter().enumerate() {
                    if handled.contains(&step.id) {
                        continue;
                    }
                    let all_deps_settled_or_invalid = step
                        .depends_on
                        .iter()
                        .all(|dep| handled.contains(dep) || !all_step_ids.contains(dep));
                    if all_deps_settled_or_invalid {
                        ready_indices.push(idx);
                    }
                }

                if ready_indices.is_empty() {
                    return Err(anyhow!(
                        "Workflow '{}' has cyclic or unresolvable step dependencies",
                        workflow.name
                    ));
                }

                // Check budget before starting the next step/wave.
                context.drain_late_llm_settlements();
                if let Some(reason) = context
                    .stop_reason
                    .clone()
                    .or_else(|| context.budget_exceeded())
                {
                    let first_step = &workflow.steps[ready_indices[0]];
                    context.status = WorkflowStatus::Failed;
                    context.log(
                        LogLevel::Error,
                        format!(
                            "Workflow stopped before step '{}': {}",
                            first_step.id, reason
                        ),
                        Some(first_step.id.clone()),
                    );
                    context.stop_reason = Some(reason);
                    break 'wave_loop;
                }

                // Validate dependencies for all ready steps first (preserving sequential failure/skip).
                let mut runnable_indices = Vec::new();
                for idx in ready_indices {
                    let step = &workflow.steps[idx];
                    context.current_step = idx;
                    if let Err(dep_err) = context.check_dependencies(step, &all_step_ids, None) {
                        if dep_err.is_definition_error() {
                            return Err(anyhow!(
                                "Step '{}' has invalid dependency: {}",
                                step.id,
                                dep_err
                            ));
                        }
                        let is_expected_tdd_red_failure = step.id == "implement"
                            && step.depends_on.iter().all(|dep_id| {
                                match context.step_results.get(dep_id).map(|r| &r.status) {
                                    Some(StepStatus::Completed) => true,
                                    Some(StepStatus::Failed) => workflow
                                        .steps
                                        .iter()
                                        .find(|s| &s.id == dep_id)
                                        .is_some_and(|s| !s.required && s.id == "run_test_red"),
                                    _ => false,
                                }
                            });
                        if !is_expected_tdd_red_failure {
                            if step.required {
                                context.status = WorkflowStatus::Failed;
                                context.log(
                                    LogLevel::Error,
                                    format!(
                                        "Required step '{}' cannot run due to unsatisfied dependency: {}",
                                        step.id, dep_err
                                    ),
                                    Some(step.id.clone()),
                                );
                                context.step_results.insert(
                                    step.id.clone(),
                                    StepResult {
                                        step_id: step.id.clone(),
                                        status: StepStatus::Failed,
                                        output: None,
                                        error: Some(dep_err.to_string()),
                                        duration_ms: 0,
                                        retry_count: 0,
                                    },
                                );
                                break 'wave_loop;
                            }
                            context.log(
                                LogLevel::Warn,
                                format!(
                                    "Skipping optional step {} due to dependency: {}",
                                    step.id, dep_err
                                ),
                                Some(step.id.clone()),
                            );
                            context.step_results.insert(
                                step.id.clone(),
                                StepResult {
                                    step_id: step.id.clone(),
                                    status: StepStatus::Skipped,
                                    output: None,
                                    error: Some(dep_err.to_string()),
                                    duration_ms: 0,
                                    retry_count: 0,
                                },
                            );
                            handled.insert(step.id.clone());
                            continue;
                        }
                    }
                    runnable_indices.push(idx);
                }

                if runnable_indices.is_empty() {
                    continue 'wave_loop;
                }

                // If any ready step is non-concurrent (e.g. SetVar, Guardrail, Log, Condition, Loop, Until, SubWorkflow),
                // or when a workflow-level token / wall-clock budget is active (so N ready wave branches
                // cannot overspend N× the remaining budget before usage is recorded), execute one step sequentially.
                let first_non_concurrent = runnable_indices.iter().copied().find(|&idx| {
                    !matches!(
                        workflow.steps[idx].step_type,
                        StepType::Llm { .. } | StepType::Tool { .. }
                    )
                });

                let wave_could_exceed_token_budget = if let Some(max_tok) =
                    context.budget.max_tokens
                {
                    let remaining_tok = max_tok.saturating_sub(context.telemetry.measured_tokens());
                    let mut reserved_tok: u64 = 0;
                    let mut unbounded_branch = false;
                    for &idx in &runnable_indices {
                        if let StepType::Llm {
                            prompt,
                            context: ctx_vars,
                            max_tokens: step_max,
                            system_prompt,
                            tools,
                            ..
                        } = &workflow.steps[idx].step_type
                        {
                            // Tool-loop branches or branches without an explicit
                            // `max_tokens` ceiling have unbounded per-branch token spend.
                            let Some(cap) = step_max.filter(|_| tools.is_empty()) else {
                                unbounded_branch = true;
                                break;
                            };
                            let resolved_prompt = context.substitute(prompt);
                            let prompt_tok =
                                crate::token_count::estimate_content_tokens(&resolved_prompt)
                                    as u64;
                            let ctx_tok: u64 = ctx_vars
                                .iter()
                                .map(|c| {
                                    crate::token_count::estimate_content_tokens(
                                        &context.substitute(c),
                                    ) as u64
                                })
                                .sum();
                            let sys_tok = system_prompt
                                .as_deref()
                                .map(|s| {
                                    crate::token_count::estimate_content_tokens(
                                        &context.substitute(s),
                                    ) as u64
                                })
                                .unwrap_or(0);
                            reserved_tok = reserved_tok
                                .saturating_add(prompt_tok)
                                .saturating_add(ctx_tok)
                                .saturating_add(sys_tok)
                                .saturating_add(cap as u64)
                                .saturating_add(32);
                        }
                    }
                    unbounded_branch || reserved_tok > remaining_tok
                } else {
                    false
                };

                if let Some(seq_idx) = first_non_concurrent.or_else(|| {
                    if runnable_indices.len() == 1 || wave_could_exceed_token_budget {
                        Some(runnable_indices[0])
                    } else {
                        None
                    }
                }) {
                    let step = &workflow.steps[seq_idx];
                    context.current_step = seq_idx;
                    let result = self
                        .execute_step_with_retry(step, &mut context, &workflow.steps)
                        .await;
                    context.step_results.insert(step.id.clone(), result.clone());
                    if result.status == StepStatus::Completed {
                        if let Some(output) = result.output.clone() {
                            context.set_var(&step.id, output);
                        }
                        if step.id == "run_test_green" {
                            context.set_var("tests_passed", VarValue::Boolean(true));
                        }
                        completed_steps.insert(step.id.clone(), step_fingerprint(step));
                    } else {
                        if step.id == "run_test_green" {
                            context.set_var("tests_passed", VarValue::Boolean(false));
                        }
                        completed_steps.remove(&step.id);
                    }
                    if let Some(run) = &run {
                        checkpoint::save_progress(
                            run,
                            &workflow.name,
                            &mut context,
                            &completed_steps,
                        );
                    }
                    handled.insert(step.id.clone());
                    if result.status == StepStatus::Failed && step.required {
                        context.status = WorkflowStatus::Failed;
                        context.log(
                            LogLevel::Error,
                            format!("Workflow failed at step: {}", step.id),
                            Some(step.id.clone()),
                        );
                        break 'wave_loop;
                    }
                    if handled.len() >= workflow.steps.len() {
                        context.drain_late_llm_settlements();
                        if let Some(reason) = context
                            .stop_reason
                            .clone()
                            .or_else(|| context.budget_exceeded())
                        {
                            context.status = WorkflowStatus::Failed;
                            context.log(
                                LogLevel::Error,
                                format!(
                                    "Workflow exceeded resource budget after step '{}': {}",
                                    step.id, reason
                                ),
                                Some(step.id.clone()),
                            );
                            context.stop_reason = Some(reason);
                            break 'wave_loop;
                        }
                    }
                } else {
                    // Launch all ready Llm/Tool steps concurrently via workspace_root::spawn.
                    let outcomes = self
                        .execute_concurrent_wave(&workflow, &runnable_indices, &mut context)
                        .await;

                    for (idx, result, llm_records) in outcomes {
                        let step = &workflow.steps[idx];
                        for (llm_out, llm_ms) in llm_records {
                            context.record_llm_call(&llm_out, llm_ms);
                        }
                        context.step_results.insert(step.id.clone(), result.clone());
                        if result.status == StepStatus::Completed {
                            if let Some(output) = result.output.clone() {
                                context.set_var(&step.id, output);
                            }
                            completed_steps.insert(step.id.clone(), step_fingerprint(step));
                        } else {
                            completed_steps.remove(&step.id);
                        }
                        handled.insert(step.id.clone());
                    }
                    context.drain_late_llm_settlements();

                    if let Some(run) = &run {
                        checkpoint::save_progress(
                            run,
                            &workflow.name,
                            &mut context,
                            &completed_steps,
                        );
                    }

                    for idx in &runnable_indices {
                        let step = &workflow.steps[*idx];
                        if let Some(res) = context.step_results.get(&step.id) {
                            if res.status == StepStatus::Failed && step.required {
                                context.status = WorkflowStatus::Failed;
                                context.log(
                                    LogLevel::Error,
                                    format!("Workflow failed at step: {}", step.id),
                                    Some(step.id.clone()),
                                );
                                break 'wave_loop;
                            }
                        }
                    }

                    if handled.len() >= workflow.steps.len() {
                        if let Some(reason) = context
                            .stop_reason
                            .clone()
                            .or_else(|| context.budget_exceeded())
                        {
                            context.status = WorkflowStatus::Failed;
                            context.log(
                                LogLevel::Error,
                                format!("Workflow exceeded resource budget after wave: {}", reason),
                                None,
                            );
                            context.stop_reason = Some(reason);
                            break 'wave_loop;
                        }
                    }
                }
            }
        } else {
            // Execute steps sequentially
            'step_loop: for (idx, step) in workflow.steps.iter().enumerate() {
                context.current_step = idx;

                // Budget check between steps: stop before starting a step the
                // run can no longer afford; results so far are kept.
                context.drain_late_llm_settlements();
                if let Some(reason) = context
                    .stop_reason
                    .clone()
                    .or_else(|| context.budget_exceeded())
                {
                    context.status = WorkflowStatus::Failed;
                    context.log(
                        LogLevel::Error,
                        format!("Workflow stopped before step '{}': {}", step.id, reason),
                        Some(step.id.clone()),
                    );
                    context.stop_reason = Some(reason);
                    break 'step_loop;
                }

                // Skip steps that were already executed inline by control-flow (condition/loop)
                if context.control_flow_managed_steps.contains(&step.id) {
                    context.log(
                        LogLevel::Debug,
                        format!(
                            "Skipping step {} (already executed inline by control-flow)",
                            step.id
                        ),
                        Some(step.id.clone()),
                    );
                    continue 'step_loop;
                }

                // Resume: a step that completed in the checkpointed run, with the
                // same definition, is not run (or billed) again.
                if let Some(previous) = resumed.and_then(|cp| cp.completed_steps.get(&step.id)) {
                    let fingerprint = step_fingerprint(step);
                    let restored = context
                        .step_results
                        .get(&step.id)
                        .is_some_and(|r| r.status == StepStatus::Completed);
                    if *previous == fingerprint && restored {
                        context.log(
                            LogLevel::Info,
                            format!(
                                "Step '{}' completed in the resumed run; not re-run",
                                step.id
                            ),
                            Some(step.id.clone()),
                        );
                        completed_steps.insert(step.id.clone(), fingerprint);
                        continue 'step_loop;
                    }
                    context.log(
                        LogLevel::Warn,
                        format!(
                            "Step '{}' changed since the checkpoint; re-running it",
                            step.id
                        ),
                        Some(step.id.clone()),
                    );
                }

                // Check dependencies using unified check_dependencies (no iteration context at top level)
                if let Err(dep_err) = context.check_dependencies(step, &all_step_ids, None) {
                    // Definition errors (unknown deps) are always fatal
                    if dep_err.is_definition_error() {
                        return Err(anyhow!(
                            "Step '{}' has invalid dependency: {}",
                            step.id,
                            dep_err
                        ));
                    }

                    // In the TDD template, `implement` (required) depends on `run_test_red` (optional,
                    // expected to fail in the Red phase). Allow `implement` to proceed when its
                    // optional `run_test_red` dependency ran and failed as expected.
                    let is_expected_tdd_red_failure = step.id == "implement"
                        && step.depends_on.iter().all(|dep_id| {
                            match context.step_results.get(dep_id).map(|r| &r.status) {
                                Some(StepStatus::Completed) => true,
                                Some(StepStatus::Failed) => workflow
                                    .steps
                                    .iter()
                                    .find(|s| &s.id == dep_id)
                                    .is_some_and(|s| !s.required && s.id == "run_test_red"),
                                _ => false,
                            }
                        });

                    if !is_expected_tdd_red_failure {
                        // For required steps, dependency failures are hard failures
                        if step.required {
                            context.status = WorkflowStatus::Failed;
                            context.log(
                                LogLevel::Error,
                                format!(
                                    "Required step '{}' cannot run due to unsatisfied dependency: {}",
                                    step.id, dep_err
                                ),
                                Some(step.id.clone()),
                            );
                            context.step_results.insert(
                                step.id.clone(),
                                StepResult {
                                    step_id: step.id.clone(),
                                    status: StepStatus::Failed,
                                    output: None,
                                    error: Some(dep_err.to_string()),
                                    duration_ms: 0,
                                    retry_count: 0,
                                },
                            );
                            break 'step_loop;
                        }

                        // Optional step with runtime dep failure - skip
                        context.log(
                            LogLevel::Warn,
                            format!(
                                "Skipping optional step {} due to dependency: {}",
                                step.id, dep_err
                            ),
                            Some(step.id.clone()),
                        );
                        context.step_results.insert(
                            step.id.clone(),
                            StepResult {
                                step_id: step.id.clone(),
                                status: StepStatus::Skipped,
                                output: None,
                                error: Some(dep_err.to_string()),
                                duration_ms: 0,
                                retry_count: 0,
                            },
                        );
                        continue 'step_loop;
                    }
                }

                // Execute step with retries (pass all workflow steps for nested execution)
                let result = self
                    .execute_step_with_retry(step, &mut context, &workflow.steps)
                    .await;

                context.step_results.insert(step.id.clone(), result.clone());

                if result.status == StepStatus::Completed {
                    if let Some(output) = result.output.clone() {
                        context.set_var(&step.id, output);
                    }
                    if step.id == "run_test_green" {
                        context.set_var("tests_passed", VarValue::Boolean(true));
                    }
                    completed_steps.insert(step.id.clone(), step_fingerprint(step));
                } else {
                    if step.id == "run_test_green" {
                        context.set_var("tests_passed", VarValue::Boolean(false));
                    }
                    completed_steps.remove(&step.id);
                }
                if let Some(run) = &run {
                    checkpoint::save_progress(run, &workflow.name, &mut context, &completed_steps);
                }

                // Check if we should abort
                if result.status == StepStatus::Failed && step.required {
                    context.status = WorkflowStatus::Failed;
                    context.log(
                        LogLevel::Error,
                        format!("Workflow failed at step: {}", step.id),
                        Some(step.id.clone()),
                    );
                    break;
                }
            }
        }

        context.drain_late_llm_settlements();

        // Set final status if not already failed
        if context.status == WorkflowStatus::Running {
            if context.stop_reason.is_none() {
                if let Some(reason) = context.budget_exceeded() {
                    context.log(
                        LogLevel::Error,
                        format!("Workflow exceeded resource budget: {}", reason),
                        None,
                    );
                    context.stop_reason = Some(reason);
                }
            }
            // Steps executed inline by control flow (condition/loop branches)
            // record failures in step_results keyed by step id (loops use
            // "id@iteration") without tripping the top-level abort check
            // above — e.g. a required step failing inside an optional loop.
            // Any failed (non-skipped) step that is required (non-optional)
            // must fail the workflow: never report success when a required
            // step failed.
            let required_step_failed = context.step_results.iter().any(|(key, result)| {
                let base_id = strip_loop_iteration_suffix(key);
                result.status == StepStatus::Failed
                    && workflow
                        .steps
                        .iter()
                        .any(|s| s.required && (s.id == key.as_str() || s.id == base_id))
            });
            context.status = if required_step_failed || context.stop_reason.is_some() {
                WorkflowStatus::Failed
            } else {
                WorkflowStatus::Completed
            };
        }

        // Collect outputs
        let mut outputs = HashMap::new();
        for output in &workflow.outputs {
            if let Some(value) = context.get_var(&output.from) {
                outputs.insert(output.name.clone(), value.clone());
            }
        }

        if context.budget.max_tokens.is_some() && context.telemetry.unmetered_llm_calls > 0 {
            context.log(
                LogLevel::Warn,
                format!(
                    "max_tokens budget covered only metered calls: {} LLM call(s) reported no token usage",
                    context.telemetry.unmetered_llm_calls
                ),
                None,
            );
        }

        let duration_ms = context.elapsed_ms();
        context.finalize_telemetry();
        if let Some(run) = &run {
            checkpoint::save_progress(run, &workflow.name, &mut context, &completed_steps);
        }
        let telemetry = context.telemetry.clone();
        record_workflow_run(
            &workflow.name,
            match context.status {
                WorkflowStatus::Completed => "completed",
                WorkflowStatus::Failed => "failed",
                WorkflowStatus::Paused => "paused",
                WorkflowStatus::Cancelled => "cancelled",
                WorkflowStatus::Running => "running",
                WorkflowStatus::Pending => "pending",
            },
            duration_ms,
            telemetry.llm_calls,
            telemetry.prompt_tokens,
            telemetry.completion_tokens,
            telemetry.total_tokens,
            telemetry.cost_usd,
        );

        Ok(WorkflowResult {
            workflow_name: workflow.name,
            status: context.status,
            outputs,
            step_results: context.step_results,
            logs: context.logs,
            duration_ms,
            telemetry,
            stop_reason: context.stop_reason,
            run_id: run.map(|run| run.run_id),
        })
    }

    /// Execute a single step with retry logic
    async fn execute_step_with_retry(
        &self,
        step: &WorkflowStep,
        context: &mut WorkflowContext,
        workflow_steps: &[WorkflowStep],
    ) -> StepResult {
        let start = Instant::now();
        if let Err(limit) = context.charge_step_execution() {
            context.log(
                LogLevel::Error,
                format!("Step {} not run: {}", step.id, limit),
                Some(step.id.clone()),
            );
            return StepResult {
                step_id: step.id.clone(),
                status: StepStatus::Failed,
                output: None,
                error: Some(limit.to_string()),
                duration_ms: 0,
                retry_count: 0,
            };
        }
        let max_attempts = step.retry.max_attempts.clamp(1, MAX_RETRY_ATTEMPTS);
        let mut last_error = None;
        let mut attempts_made: u32 = 0;

        // Apply timeout if specified
        let timeout_duration = step
            .timeout_secs
            .map(Duration::from_secs)
            .unwrap_or_else(|| {
                default_step_timeout_with(&step.step_type, self.default_step_timeout_secs)
            });

        // Total wall-time budget for the step: one timeout per allowed
        // attempt. Backoff sleeps are charged against it, so retries can
        // never run longer than `timeout × max_attempts` in total.
        let deadline = start.checked_add(timeout_duration.saturating_mul(max_attempts));

        for attempt in 0..max_attempts {
            let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if attempt > 0 {
                let delay = Duration::from_secs(retry_backoff_secs(&step.retry, attempt));
                if remaining.is_some_and(|rem| delay >= rem) {
                    let budget_secs = timeout_duration.saturating_mul(max_attempts).as_secs();
                    let reason = format!(
                        "retry budget of {}s (timeout {}s x {} attempts) exhausted before attempt {}",
                        budget_secs,
                        timeout_duration.as_secs(),
                        max_attempts,
                        attempt + 1
                    );
                    context.log(
                        LogLevel::Warn,
                        format!("Step {}: {}", step.id, reason),
                        Some(step.id.clone()),
                    );
                    last_error = Some(match last_error {
                        Some(prev) => format!("{prev} ({reason})"),
                        None => reason,
                    });
                    break;
                }
                tokio::time::sleep(delay).await;

                context.log(
                    LogLevel::Info,
                    format!("Retrying step {} (attempt {})", step.id, attempt + 1),
                    Some(step.id.clone()),
                );
            }
            attempts_made = attempt + 1;

            // Each attempt gets its own timeout, but never more than what is
            // left of the step's total budget.
            let attempt_timeout = deadline
                .map(|d| timeout_duration.min(d.saturating_duration_since(Instant::now())))
                .unwrap_or(timeout_duration);

            let prev_timeout = context.active_step_timeout.replace(attempt_timeout);
            let is_live_llm_attempt = matches!(step.step_type, StepType::Llm { .. })
                && !self.dry_run
                && self.llm_handler.is_some();
            let attempt_start = Instant::now();

            // Use tokio::select! to ensure the step future is explicitly
            // dropped (cancelled) when the timeout fires, preventing
            // background work from continuing after timeout.
            // The step_fut borrow of `context` must end before we can
            // use `context` again, so we scope the select block.
            let execution_result = {
                let step_fut = self.execute_step_with_workflow(
                    &step.step_type,
                    context,
                    Some(workflow_steps),
                    Some(step),
                );
                tokio::pin!(step_fut);

                tokio::select! {
                    result = &mut step_fut => Some(result),
                    _ = tokio::time::sleep(attempt_timeout) => {
                        // Timeout fired: step_fut is dropped at end of this
                        // block, cancelling it. In-flight shell steps run via
                        // `output_grouped`, so their whole process group is
                        // killed, not just the direct shell.
                        None
                    }
                }
                // step_fut is dropped here, releasing the borrow on context
            };
            context.active_step_timeout = prev_timeout;

            match execution_result {
                Some(Ok(output)) => {
                    return StepResult {
                        step_id: step.id.clone(),
                        status: StepStatus::Completed,
                        output: Some(output),
                        error: None,
                        duration_ms: start.elapsed().as_millis() as u64,
                        retry_count: attempt,
                    };
                }
                Some(Err(e)) => {
                    if is_live_llm_attempt {
                        context.record_llm_call(
                            &LlmCallOutput::text(String::new()),
                            attempt_start.elapsed().as_millis() as u64,
                        );
                        context.drain_late_llm_settlements();
                    }
                    last_error = Some(e.to_string());
                    context.log(
                        LogLevel::Warn,
                        format!("Step {} failed: {}", step.id, e),
                        Some(step.id.clone()),
                    );
                    // A budget stop is final: another attempt cannot
                    // un-spend the budget, it would only stop again.
                    if context.stop_reason.is_some() || context.budget_exceeded().is_some() {
                        break;
                    }
                }
                None => {
                    if is_live_llm_attempt {
                        context.record_llm_call(
                            &LlmCallOutput::text(String::new()),
                            attempt_start.elapsed().as_millis() as u64,
                        );
                        context.drain_late_llm_settlements();
                    }
                    // Timeout elapsed — step future has been cancelled
                    last_error = Some(format!(
                        "Step timed out after {} seconds",
                        attempt_timeout.as_secs()
                    ));
                    context.log(
                        LogLevel::Warn,
                        format!(
                            "Step {} timed out after {}s — task cancelled",
                            step.id,
                            attempt_timeout.as_secs()
                        ),
                        Some(step.id.clone()),
                    );
                    if context.stop_reason.is_some() || context.budget_exceeded().is_some() {
                        break;
                    }
                }
            }
        }

        StepResult {
            step_id: step.id.clone(),
            status: StepStatus::Failed,
            output: None,
            error: last_error,
            duration_ms: start.elapsed().as_millis() as u64,
            retry_count: attempts_made.saturating_sub(1),
        }
    }

    /// Execute a single step (test helper for isolated step testing)
    #[cfg(test)]
    async fn execute_step_inner(
        &self,
        step_type: &StepType,
        context: &mut WorkflowContext,
    ) -> Result<VarValue> {
        self.execute_step_with_workflow(step_type, context, None, None)
            .await
    }

    fn standalone_var_name(template: &str) -> Option<&str> {
        let t = template.trim();
        t.strip_prefix("${")
            .and_then(|s| s.strip_suffix('}'))
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .or_else(|| {
                t.strip_prefix('$').filter(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
            })
    }

    fn reject_private_discovery_components(
        path: &std::path::Path,
        kind: &str,
        raw_display: &str,
    ) -> Result<()> {
        for component in path.components() {
            if let std::path::Component::Normal(name) = component {
                if crate::safety::source_context::is_private_discovery_dir_name(name) {
                    anyhow::bail!(
                        "Workflow shell {} '{}' targets forbidden private discovery directory '{}'",
                        kind,
                        raw_display,
                        name.to_string_lossy()
                    );
                }
            }
        }
        Ok(())
    }

    fn reject_private_discovery_in_token_fragments(
        cand: &str,
        kind: &str,
        raw_display: &str,
    ) -> Result<()> {
        Self::reject_private_discovery_components(std::path::Path::new(cand), kind, raw_display)?;
        for frag in cand.split([
            '"', '\'', '`', '$', '(', ')', '{', '}', '[', ']', ';', ',', ':', ' ', '\t', '\n',
            '\r', '<', '>', '=', '|', '&', '#', '%',
        ]) {
            if frag.is_empty() {
                continue;
            }
            Self::reject_private_discovery_components(
                std::path::Path::new(frag),
                kind,
                raw_display,
            )?;
            let stripped = frag.trim_start_matches(['-', '+', '?']);
            if !stripped.is_empty() && stripped != frag {
                Self::reject_private_discovery_components(
                    std::path::Path::new(stripped),
                    kind,
                    raw_display,
                )?;
            }
        }
        Ok(())
    }

    fn expand_workflow_tilde(cand: &str) -> String {
        let home = || {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .filter(|h| !h.is_empty())
        };
        if cand == "~" {
            return home().unwrap_or_else(|| cand.to_string());
        }
        if let Some(rest) = cand.strip_prefix("~/").or_else(|| cand.strip_prefix("~\\")) {
            if let Some(h) = home() {
                return std::path::Path::new(&h)
                    .join(rest)
                    .to_string_lossy()
                    .into_owned();
            }
        }
        cand.to_string()
    }

    fn is_missing_path_io_error(err: &std::io::Error) -> bool {
        if matches!(
            err.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidInput
        ) {
            return true;
        }
        #[cfg(unix)]
        if matches!(
            err.raw_os_error(),
            Some(code) if code == libc::ENOTDIR || code == libc::ENAMETOOLONG
        ) {
            return true;
        }
        false
    }

    fn inspect_path_for_private_discovery(
        cand_path: &std::path::Path,
        base_dir: &std::path::Path,
        kind: &str,
        raw_display: &str,
        depth: usize,
    ) -> Result<bool> {
        if depth > 32 {
            anyhow::bail!(
                "Workflow shell {} '{}' exceeded symlink resolution depth (refused for private discovery safety)",
                kind,
                raw_display
            );
        }
        Self::reject_private_discovery_components(cand_path, kind, raw_display)?;

        let is_abs = cand_path.is_absolute();
        let full_probe = if is_abs {
            cand_path.to_path_buf()
        } else {
            base_dir.join(cand_path)
        };
        Self::reject_private_discovery_components(&full_probe, kind, raw_display)?;

        let mut cur = if is_abs {
            std::path::PathBuf::new()
        } else {
            base_dir.to_path_buf()
        };
        let mut any_relative_exists = false;

        for comp in cand_path.components() {
            match comp {
                std::path::Component::Prefix(p) => {
                    cur.push(p.as_os_str());
                    continue;
                }
                std::path::Component::RootDir => {
                    cur.push(std::path::MAIN_SEPARATOR_STR);
                    continue;
                }
                std::path::Component::CurDir => {
                    if !is_abs {
                        any_relative_exists = true;
                    }
                    continue;
                }
                std::path::Component::ParentDir => cur.push(".."),
                std::path::Component::Normal(part) => cur.push(part),
            }

            Self::reject_private_discovery_components(&cur, kind, raw_display)?;
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    if !is_abs {
                        any_relative_exists = true;
                    }
                    if meta.file_type().is_symlink() {
                        let link_target = std::fs::read_link(&cur).map_err(|e| {
                            anyhow!(
                                "Workflow shell {} '{}' symlink '{}' cannot be read (refused for private discovery safety): {}",
                                kind,
                                raw_display,
                                cur.display(),
                                e
                            )
                        })?;
                        Self::reject_private_discovery_components(&link_target, kind, raw_display)?;
                        let link_base = cur.parent().unwrap_or(base_dir);
                        Self::inspect_path_for_private_discovery(
                            &link_target,
                            link_base,
                            kind,
                            raw_display,
                            depth + 1,
                        )?;
                    }
                    let canon_cur = cur.canonicalize().map_err(|e| {
                        anyhow!(
                            "Workflow shell {} '{}' cannot canonicalize existing or symlinked path '{}' (refused for private discovery safety): {}",
                            kind,
                            raw_display,
                            cur.display(),
                            e
                        )
                    })?;
                    Self::reject_private_discovery_components(&canon_cur, kind, raw_display)?;
                    if meta.file_type().is_symlink() {
                        cur = canon_cur;
                    }
                }
                Err(err) if Self::is_missing_path_io_error(&err) => break,
                Err(err) => {
                    anyhow::bail!(
                        "Workflow shell {} '{}' cannot inspect path '{}' (refused for private discovery safety): {}",
                        kind,
                        raw_display,
                        cur.display(),
                        err
                    );
                }
            }
        }

        if is_abs {
            Ok(std::fs::symlink_metadata(&full_probe).is_ok())
        } else {
            Ok(any_relative_exists)
        }
    }

    fn vet_short_flag_private_discovery(
        flag_tok: &str,
        base_dir: &std::path::Path,
        raw_display: &str,
    ) -> Result<()> {
        Self::reject_private_discovery_in_token_fragments(flag_tok, "operand", raw_display)?;
        if !flag_tok.starts_with('-') || flag_tok.starts_with("--") || flag_tok.contains('=') {
            return Ok(());
        }
        let bytes = flag_tok.as_bytes();
        let mut k = 1;
        while k < bytes.len() && bytes[k].is_ascii_alphanumeric() {
            k += 1;
            if k >= bytes.len() || !flag_tok.is_char_boundary(k) {
                continue;
            }
            let suffix = &flag_tok[k..];
            Self::reject_private_discovery_in_token_fragments(suffix, "operand", raw_display)?;
            let looks_path_like = suffix.contains('/')
                || suffix.contains('\\')
                || suffix.starts_with('.')
                || suffix.starts_with('~');
            if looks_path_like {
                let expanded = Self::expand_workflow_tilde(suffix);
                Self::inspect_path_for_private_discovery(
                    std::path::Path::new(&expanded),
                    base_dir,
                    "operand",
                    raw_display,
                    0,
                )?;
            } else if k == 2 {
                let direct = base_dir.join(suffix);
                if std::fs::symlink_metadata(&direct).is_ok_and(|m| m.file_type().is_symlink()) {
                    Self::inspect_path_for_private_discovery(
                        std::path::Path::new(suffix),
                        base_dir,
                        "operand",
                        raw_display,
                        0,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn vet_direct_argv_tokens(
        argv: &[String],
        canonical_dir: &std::path::Path,
        checker: &crate::safety::SafetyChecker,
    ) -> Result<()> {
        for (idx, token) in argv.iter().enumerate() {
            let kind = if idx == 0 { "executable" } else { "operand" };
            let eq_value = (idx > 0)
                .then(|| {
                    token
                        .split_once('=')
                        .map(|(_, val)| val.trim_matches(['\'', '"']))
                })
                .flatten();
            for cand in [Some(token.as_str()), eq_value].into_iter().flatten() {
                if cand.is_empty() {
                    continue;
                }
                Self::reject_private_discovery_in_token_fragments(cand, kind, token)?;
                let is_flag = cand == token.as_str() && cand.starts_with('-');
                if is_flag {
                    Self::vet_short_flag_private_discovery(cand, canonical_dir, token)?;
                    continue;
                }
                if !cand.starts_with('-') && !cand.contains("://") {
                    if let Some((_, after_colon)) = cand.rsplit_once(':') {
                        if !after_colon.is_empty() {
                            let expanded_after = Self::expand_workflow_tilde(after_colon);
                            Self::inspect_path_for_private_discovery(
                                std::path::Path::new(&expanded_after),
                                canonical_dir,
                                kind,
                                token,
                                0,
                            )?;
                        }
                    }
                }
                let expanded = Self::expand_workflow_tilde(cand);
                let cand_path = std::path::Path::new(&expanded);
                let probe = if cand_path.is_absolute() {
                    cand_path.to_path_buf()
                } else {
                    canonical_dir.join(cand_path)
                };
                let exists_on_disk = Self::inspect_path_for_private_discovery(
                    cand_path,
                    canonical_dir,
                    kind,
                    token,
                    0,
                )?;
                let is_explicit_exec_path = idx == 0
                    && (cand.contains('/') || cand.contains('\\') || cand.starts_with('.'));
                let is_existing_or_slashed_operand = idx > 0
                    && (cand.contains('/')
                        || cand.contains('\\')
                        || exists_on_disk
                        || probe.exists());
                if is_explicit_exec_path || is_existing_or_slashed_operand {
                    checker.check_path(&probe.to_string_lossy())?;
                }
            }
        }
        Ok(())
    }

    fn decode_ansi_c_shell_quote(input: &str) -> Result<(String, usize)> {
        // `input` begins immediately after `$'`. Returns `(decoded, bytes_consumed_including_closing_quote)`.
        let bytes = input.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\'' => return Ok((out, i + 1)),
                b'\\' => {
                    i += 1;
                    if i >= bytes.len() {
                        anyhow::bail!("Unclosed ANSI-C $'...' quote in workflow shell command");
                    }
                    match bytes[i] {
                        b'a' => {
                            out.push('\x07');
                            i += 1;
                        }
                        b'b' => {
                            out.push('\x08');
                            i += 1;
                        }
                        b'e' | b'E' => {
                            out.push('\x1b');
                            i += 1;
                        }
                        b'f' => {
                            out.push('\x0c');
                            i += 1;
                        }
                        b'n' => {
                            out.push('\n');
                            i += 1;
                        }
                        b'r' => {
                            out.push('\r');
                            i += 1;
                        }
                        b't' => {
                            out.push('\t');
                            i += 1;
                        }
                        b'v' => {
                            out.push('\x0b');
                            i += 1;
                        }
                        b'\\' | b'\'' | b'"' | b'?' => {
                            out.push(bytes[i] as char);
                            i += 1;
                        }
                        b'x' => {
                            i += 1;
                            let start = i;
                            while i < bytes.len() && (i - start) < 2 && bytes[i].is_ascii_hexdigit()
                            {
                                i += 1;
                            }
                            if i > start {
                                let val = u8::from_str_radix(&input[start..i], 16).unwrap_or(0);
                                out.push(val as char);
                            } else {
                                out.push_str("\\x");
                            }
                        }
                        b'u' | b'U' => {
                            let max_digits = if bytes[i] == b'u' { 4 } else { 8 };
                            i += 1;
                            let start = i;
                            while i < bytes.len()
                                && (i - start) < max_digits
                                && bytes[i].is_ascii_hexdigit()
                            {
                                i += 1;
                            }
                            if i > start {
                                if let Some(ch) = u32::from_str_radix(&input[start..i], 16)
                                    .ok()
                                    .and_then(char::from_u32)
                                {
                                    out.push(ch);
                                }
                            }
                        }
                        b'0'..=b'7' => {
                            let start = i;
                            while i < bytes.len()
                                && (i - start) < 3
                                && matches!(bytes[i], b'0'..=b'7')
                            {
                                i += 1;
                            }
                            let val = u8::from_str_radix(&input[start..i], 8).unwrap_or(0);
                            out.push(val as char);
                        }
                        b'c' => {
                            i += 1;
                            if i < bytes.len() {
                                out.push((bytes[i] & 0x1f) as char);
                                i += 1;
                            }
                        }
                        _ => {
                            let ch = input[i..].chars().next().unwrap_or_default();
                            out.push('\\');
                            out.push(ch);
                            i += ch.len_utf8();
                        }
                    }
                }
                _ => {
                    let ch = input[i..].chars().next().unwrap_or_default();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        anyhow::bail!("Unclosed ANSI-C $'...' quote in workflow shell command")
    }

    fn skip_backslash_lf(bytes: &[u8], mut idx: usize) -> usize {
        while idx + 1 < bytes.len() && bytes[idx] == b'\\' && bytes[idx + 1] == b'\n' {
            idx += 2;
        }
        idx
    }

    fn extract_balanced_parens_shell(input: &str) -> Result<(String, usize)> {
        // `input` begins immediately after `(`. Matches closing `)` while honoring shell quotes/escapes.
        let bytes = input.as_bytes();
        let mut depth: usize = 1;
        let mut i = 0;
        let mut in_single = false;
        let mut in_double = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_single {
                if b == b'\'' {
                    in_single = false;
                }
                i += 1;
                continue;
            }
            if b == b'\\' {
                i += 1;
                if i < bytes.len() {
                    let ch = input[i..].chars().next().unwrap_or_default();
                    i += ch.len_utf8();
                }
                continue;
            }
            if !in_double && b == b'#' {
                let at_word_boundary = i == 0
                    || matches!(
                        bytes[i - 1],
                        b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' | b'('
                    );
                if at_word_boundary {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
            }
            if !in_double && b == b'$' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'\'' {
                    let (_, used) = Self::decode_ansi_c_shell_quote(&input[next_idx + 1..])?;
                    i = next_idx + 1 + used;
                    continue;
                }
            }
            if b == b'\'' && !in_double {
                in_single = true;
                i += 1;
                continue;
            }
            if b == b'"' {
                in_double = !in_double;
                i += 1;
                continue;
            }
            if b == b'`' {
                let (_, used) = Self::extract_backtick_shell(&input[i + 1..])?;
                i += 1 + used;
                continue;
            }
            if !in_double {
                if b == b'(' {
                    depth += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((input[..i].to_string(), i + 1));
                    }
                }
            } else if b == b'$' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                    let (_, used) = Self::extract_balanced_parens_shell(&input[next_idx + 1..])?;
                    i = next_idx + 1 + used;
                    continue;
                }
            }
            let ch = input[i..].chars().next().unwrap_or_default();
            i += ch.len_utf8();
        }
        anyhow::bail!("Unclosed '$(' or process substitution in workflow shell command")
    }

    fn extract_dollar_paren_shell(after_dollar_open: &str) -> Result<(bool, String, usize)> {
        // `after_dollar_open` begins immediately after `$(`.
        // Returns `(is_arithmetic, inner_text, bytes_consumed_after_dollar_open)`.
        // Note: `$((cmd); other)` is a command substitution starting with a subshell,
        // NOT `$(( ... ))` arithmetic expansion; arithmetic requires the inner `(` to
        // close immediately before the outer `)`.
        let bytes = after_dollar_open.as_bytes();
        let first_idx = Self::skip_backslash_lf(bytes, 0);
        if bytes.get(first_idx) == Some(&b'(') {
            let (inner, used_inner) =
                Self::extract_balanced_parens_shell(&after_dollar_open[first_idx + 1..])?;
            let close_idx = Self::skip_backslash_lf(bytes, first_idx + 1 + used_inner);
            if bytes.get(close_idx) == Some(&b')') {
                return Ok((true, inner, close_idx + 1));
            }
        }
        let (inner, used) = Self::extract_balanced_parens_shell(after_dollar_open)?;
        Ok((false, inner, used))
    }

    fn extract_backtick_shell(input: &str) -> Result<(String, usize)> {
        // `input` begins immediately after opening `` ` ``.
        let bytes = input.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'`' => return Ok((out, i + 1)),
                b'\\' if i + 1 < bytes.len() => {
                    let next = bytes[i + 1];
                    if matches!(next, b'`' | b'$' | b'\\') {
                        out.push(next as char);
                        i += 2;
                    } else if next == b'\n' {
                        i += 2;
                    } else {
                        out.push('\\');
                        let ch = input[i + 1..].chars().next().unwrap_or_default();
                        out.push(ch);
                        i += 1 + ch.len_utf8();
                    }
                }
                _ => {
                    let ch = input[i..].chars().next().unwrap_or_default();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
        anyhow::bail!("Unclosed backtick command substitution in workflow shell command")
    }

    fn extract_braced_param_shell(
        input: &str,
        nested_cmds: &mut Vec<String>,
    ) -> Result<(String, usize)> {
        // `input` begins immediately after `${`. Collects nested `$(...)` / `` `...` `` inside `${...}`.
        let bytes = input.as_bytes();
        let mut depth: usize = 1;
        let mut i = 0;
        let mut in_single = false;
        let mut in_double = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_single {
                if b == b'\'' {
                    in_single = false;
                }
                i += 1;
                continue;
            }
            if b == b'\\' {
                i += 1;
                if i < bytes.len() {
                    let ch = input[i..].chars().next().unwrap_or_default();
                    i += ch.len_utf8();
                }
                continue;
            }
            if b == b'\'' && !in_double {
                in_single = true;
                i += 1;
                continue;
            }
            if b == b'"' {
                in_double = !in_double;
                i += 1;
                continue;
            }
            if b == b'$' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                    let (is_arith, inner, used) =
                        Self::extract_dollar_paren_shell(&input[next_idx + 1..])?;
                    if is_arith {
                        Self::collect_cmdsubs_from_text(&inner, nested_cmds)?;
                    } else {
                        nested_cmds.push(inner);
                    }
                    i = next_idx + 1 + used;
                    continue;
                }
            }
            if b == b'`' {
                let (inner, used) = Self::extract_backtick_shell(&input[i + 1..])?;
                nested_cmds.push(inner);
                i += 1 + used;
                continue;
            }
            if !in_double {
                if b == b'{' {
                    depth += 1;
                } else if b == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((input[..i].to_string(), i + 1));
                    }
                }
            }
            let ch = input[i..].chars().next().unwrap_or_default();
            i += ch.len_utf8();
        }
        anyhow::bail!("Unclosed '${{' parameter expansion in workflow shell command")
    }

    fn collect_cmdsubs_from_text(text: &str, nested_cmds: &mut Vec<String>) -> Result<()> {
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut in_single = false;
        while i < bytes.len() {
            let b = bytes[i];
            if in_single {
                if b == b'\'' {
                    in_single = false;
                }
                i += 1;
                continue;
            }
            if b == b'\\' {
                i += 1;
                if i < bytes.len() {
                    let ch = text[i..].chars().next().unwrap_or_default();
                    i += ch.len_utf8();
                }
                continue;
            }
            if b == b'\'' {
                in_single = true;
                i += 1;
                continue;
            }
            if b == b'$' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                    let (is_arith, inner, used) =
                        Self::extract_dollar_paren_shell(&text[next_idx + 1..])?;
                    if is_arith {
                        Self::collect_cmdsubs_from_text(&inner, nested_cmds)?;
                    } else {
                        nested_cmds.push(inner);
                    }
                    i = next_idx + 1 + used;
                    continue;
                }
                if next_idx < bytes.len() && bytes[next_idx] == b'{' {
                    let (_, used) =
                        Self::extract_braced_param_shell(&text[next_idx + 1..], nested_cmds)?;
                    i = next_idx + 1 + used;
                    continue;
                }
            }
            if b == b'`' {
                let (inner, used) = Self::extract_backtick_shell(&text[i + 1..])?;
                nested_cmds.push(inner);
                i += 1 + used;
                continue;
            }
            let ch = text[i..].chars().next().unwrap_or_default();
            i += ch.len_utf8();
        }
        Ok(())
    }

    fn vet_literal_shell_command(
        cmd: &str,
        canonical_dir: &std::path::Path,
        checker: &crate::safety::SafetyChecker,
    ) -> Result<()> {
        let initial = TrackedDir {
            logical: canonical_dir.to_path_buf(),
            physical: canonical_dir.to_path_buf(),
        };
        let _ = Self::vet_literal_shell_command_with_states(
            cmd,
            std::slice::from_ref(&initial),
            canonical_dir,
            checker,
            0,
        )?;
        Ok(())
    }

    fn vet_literal_shell_command_with_states(
        cmd: &str,
        initial_cwds: &[TrackedDir],
        workflow_root: &std::path::Path,
        checker: &crate::safety::SafetyChecker,
        recursion_depth: usize,
    ) -> Result<Vec<ShellDirState>> {
        if recursion_depth > 16 {
            anyhow::bail!("Workflow shell command exceeded nested command depth limit");
        }

        #[derive(Clone, Debug)]
        enum ExpansionKind {
            Arithmetic,
            CommandSub(String),
            Parameter,
        }

        #[derive(Clone, Debug)]
        struct WordExpansion {
            kind: ExpansionKind,
            quoted: bool,
        }

        #[derive(Clone, Debug, Default)]
        struct ShellWord {
            text: String,
            raw_text: String,
            chars: Vec<ShellChar>,
            was_quoted: bool,
            has_literal_chars: bool,
            expansions: Vec<WordExpansion>,
        }

        impl ShellWord {
            fn display(&self) -> &str {
                if self.raw_text.is_empty() {
                    &self.text
                } else {
                    &self.raw_text
                }
            }

            fn has_dynamic_expansion(&self) -> bool {
                !self.expansions.is_empty()
            }

            fn has_concatenated_expansion(&self) -> bool {
                !self.expansions.is_empty() && (self.has_literal_chars || self.expansions.len() > 1)
            }

            fn has_unquoted_leading_tilde(&self) -> bool {
                self.chars.first().is_some_and(|c| !c.quoted && c.ch == '~')
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum RedirKind {
            Input,
            Output,
            ReadWrite,
            DupIn,
            DupOut,
            HereDoc { strip_tabs: bool },
            HereString,
        }

        #[derive(Clone, Debug)]
        struct ShellRedirect {
            kind: RedirKind,
            target: ShellWord,
        }

        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        enum SegTermOp {
            #[default]
            Seq,
            And,
            Or,
            Pipe,
            CaseArmEnd {
                fallthrough: bool,
            },
        }

        #[derive(Clone, Debug, Default)]
        struct ShellSegment {
            words: Vec<ShellWord>,
            redirects: Vec<ShellRedirect>,
            heredoc_bodies: Vec<String>,
            nested_cmds: Vec<String>,
            isolated_stage: bool,
            starts_func_def: bool,
            is_case_pattern: bool,
            term_op: SegTermOp,
        }

        #[derive(Clone, Debug)]
        enum ShellItem {
            EnterSubshell,
            ExitSubshell { term_op: SegTermOp },
            Segment(ShellSegment),
        }

        fn read_one_shell_word(
            input: &str,
            i: &mut usize,
            nested_cmds: &mut Vec<String>,
        ) -> Result<Option<ShellWord>> {
            let bytes = input.as_bytes();
            while *i < bytes.len() {
                if matches!(bytes[*i], b' ' | b'\t') {
                    *i += 1;
                    continue;
                }
                if bytes[*i] == b'\\' && *i + 1 < bytes.len() && bytes[*i + 1] == b'\n' {
                    *i += 2;
                    continue;
                }
                break;
            }
            if *i >= bytes.len() {
                return Ok(None);
            }

            let word_start = *i;
            let mut word = ShellWord::default();
            let mut active = false;

            while *i < bytes.len() {
                let b = bytes[*i];
                if matches!(
                    b,
                    b' ' | b'\t' | b'\n' | b'\r' | b';' | b'|' | b'&' | b'(' | b')' | b'<' | b'>'
                ) {
                    break;
                }
                if b == b'#' && !active {
                    while *i < bytes.len() && bytes[*i] != b'\n' {
                        *i += 1;
                    }
                    break;
                }
                if b == b'\\' {
                    *i += 1;
                    if *i < bytes.len() {
                        if bytes[*i] == b'\n' {
                            *i += 1;
                            continue;
                        }
                        active = true;
                        word.was_quoted = true;
                        word.has_literal_chars = true;
                        let ch = input[*i..].chars().next().unwrap_or_default();
                        word.text.push(ch);
                        word.chars.push(ShellChar { ch, quoted: true });
                        *i += ch.len_utf8();
                    }
                    continue;
                }
                if b == b'$' {
                    let next_idx = WorkflowExecutor::skip_backslash_lf(bytes, *i + 1);
                    if next_idx < bytes.len() && bytes[next_idx] == b'\'' {
                        active = true;
                        word.was_quoted = true;
                        let (decoded, used) =
                            WorkflowExecutor::decode_ansi_c_shell_quote(&input[next_idx + 1..])?;
                        if !decoded.is_empty() {
                            word.has_literal_chars = true;
                        }
                        word.text.push_str(&decoded);
                        for ch in decoded.chars() {
                            word.chars.push(ShellChar { ch, quoted: true });
                        }
                        *i = next_idx + 1 + used;
                        continue;
                    }
                }
                if b == b'\'' {
                    active = true;
                    word.was_quoted = true;
                    *i += 1;
                    let start = *i;
                    while *i < bytes.len() && bytes[*i] != b'\'' {
                        *i += 1;
                    }
                    if *i >= bytes.len() {
                        anyhow::bail!("Unclosed single quote in workflow shell command");
                    }
                    if *i > start {
                        word.has_literal_chars = true;
                    }
                    let slice = &input[start..*i];
                    word.text.push_str(slice);
                    for ch in slice.chars() {
                        word.chars.push(ShellChar { ch, quoted: true });
                    }
                    *i += 1;
                    continue;
                }
                let locale_quote_idx = (b == b'$')
                    .then(|| WorkflowExecutor::skip_backslash_lf(bytes, *i + 1))
                    .filter(|&idx| idx < bytes.len() && bytes[idx] == b'"');
                if b == b'"' || locale_quote_idx.is_some() {
                    active = true;
                    word.was_quoted = true;
                    let is_locale_quote = locale_quote_idx.is_some();
                    let exp_is_quoted = !is_locale_quote;
                    if let Some(q_idx) = locale_quote_idx {
                        *i = q_idx + 1;
                    } else {
                        *i += 1;
                    }
                    let mut closed = false;
                    while *i < bytes.len() {
                        let db = bytes[*i];
                        if db == b'"' {
                            *i += 1;
                            closed = true;
                            break;
                        }
                        if db == b'\\' {
                            *i += 1;
                            if *i >= bytes.len() {
                                anyhow::bail!("Unclosed double quote in workflow shell command");
                            }
                            if bytes[*i] == b'\n' {
                                *i += 1;
                                continue;
                            }
                            let ch = input[*i..].chars().next().unwrap_or_default();
                            if !matches!(ch, '"' | '\\' | '$' | '`') {
                                word.text.push('\\');
                                word.chars.push(ShellChar {
                                    ch: '\\',
                                    quoted: true,
                                });
                            }
                            word.text.push(ch);
                            word.chars.push(ShellChar { ch, quoted: true });
                            word.has_literal_chars = true;
                            *i += ch.len_utf8();
                            continue;
                        }
                        if db == b'$' {
                            let next_idx = WorkflowExecutor::skip_backslash_lf(bytes, *i + 1);
                            if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                                let (is_arith, inner, used) =
                                    WorkflowExecutor::extract_dollar_paren_shell(
                                        &input[next_idx + 1..],
                                    )?;
                                if is_arith {
                                    WorkflowExecutor::collect_cmdsubs_from_text(
                                        &inner,
                                        nested_cmds,
                                    )?;
                                    word.text.push_str(&inner);
                                    word.expansions.push(WordExpansion {
                                        kind: ExpansionKind::Arithmetic,
                                        quoted: exp_is_quoted,
                                    });
                                } else {
                                    nested_cmds.push(inner.clone());
                                    word.text.push_str("__selfware_cmdsub__");
                                    word.expansions.push(WordExpansion {
                                        kind: ExpansionKind::CommandSub(inner),
                                        quoted: exp_is_quoted,
                                    });
                                }
                                *i = next_idx + 1 + used;
                                continue;
                            }
                            if next_idx < bytes.len() && bytes[next_idx] == b'{' {
                                let (param, used) = WorkflowExecutor::extract_braced_param_shell(
                                    &input[next_idx + 1..],
                                    nested_cmds,
                                )?;
                                word.text.push_str("${");
                                word.text.push_str(&param);
                                word.text.push('}');
                                word.expansions.push(WordExpansion {
                                    kind: ExpansionKind::Parameter,
                                    quoted: exp_is_quoted,
                                });
                                *i = next_idx + 1 + used;
                                continue;
                            }
                            if next_idx < bytes.len() {
                                let next = bytes[next_idx];
                                if next.is_ascii_alphabetic() || next == b'_' {
                                    let mut end = next_idx + 1;
                                    while end < bytes.len() {
                                        if bytes[end] == b'\\'
                                            && end + 1 < bytes.len()
                                            && bytes[end + 1] == b'\n'
                                        {
                                            end += 2;
                                            continue;
                                        }
                                        if bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_'
                                        {
                                            end += 1;
                                        } else {
                                            break;
                                        }
                                    }
                                    word.text.push_str(&input[*i..end]);
                                    word.expansions.push(WordExpansion {
                                        kind: ExpansionKind::Parameter,
                                        quoted: exp_is_quoted,
                                    });
                                    *i = end;
                                    continue;
                                }
                                if next.is_ascii_digit()
                                    || matches!(
                                        next,
                                        b'@' | b'*' | b'#' | b'?' | b'-' | b'$' | b'!' | b'['
                                    )
                                {
                                    word.text.push_str(&input[*i..next_idx + 1]);
                                    word.expansions.push(WordExpansion {
                                        kind: ExpansionKind::Parameter,
                                        quoted: exp_is_quoted,
                                    });
                                    *i = next_idx + 1;
                                    continue;
                                }
                            }
                        }
                        if db == b'`' {
                            let (inner, used) =
                                WorkflowExecutor::extract_backtick_shell(&input[*i + 1..])?;
                            nested_cmds.push(inner.clone());
                            word.text.push_str("__selfware_cmdsub__");
                            word.expansions.push(WordExpansion {
                                kind: ExpansionKind::CommandSub(inner),
                                quoted: exp_is_quoted,
                            });
                            *i += 1 + used;
                            continue;
                        }
                        let ch = input[*i..].chars().next().unwrap_or_default();
                        word.text.push(ch);
                        word.chars.push(ShellChar { ch, quoted: true });
                        word.has_literal_chars = true;
                        *i += ch.len_utf8();
                    }
                    if !closed {
                        anyhow::bail!("Unclosed double quote in workflow shell command");
                    }
                    continue;
                }
                if b == b'$' {
                    let next_idx = WorkflowExecutor::skip_backslash_lf(bytes, *i + 1);
                    if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                        active = true;
                        let (is_arith, inner, used) =
                            WorkflowExecutor::extract_dollar_paren_shell(&input[next_idx + 1..])?;
                        if is_arith {
                            WorkflowExecutor::collect_cmdsubs_from_text(&inner, nested_cmds)?;
                            word.text.push_str(&inner);
                            word.expansions.push(WordExpansion {
                                kind: ExpansionKind::Arithmetic,
                                quoted: false,
                            });
                        } else {
                            nested_cmds.push(inner.clone());
                            word.text.push_str("__selfware_cmdsub__");
                            word.expansions.push(WordExpansion {
                                kind: ExpansionKind::CommandSub(inner),
                                quoted: false,
                            });
                        }
                        *i = next_idx + 1 + used;
                        continue;
                    }
                    if next_idx < bytes.len() && bytes[next_idx] == b'{' {
                        active = true;
                        let (param, used) = WorkflowExecutor::extract_braced_param_shell(
                            &input[next_idx + 1..],
                            nested_cmds,
                        )?;
                        word.text.push_str("${");
                        word.text.push_str(&param);
                        word.text.push('}');
                        word.expansions.push(WordExpansion {
                            kind: ExpansionKind::Parameter,
                            quoted: false,
                        });
                        *i = next_idx + 1 + used;
                        continue;
                    }
                    if next_idx < bytes.len() {
                        let next = bytes[next_idx];
                        if next.is_ascii_alphabetic() || next == b'_' {
                            active = true;
                            let mut end = next_idx + 1;
                            while end < bytes.len() {
                                if bytes[end] == b'\\'
                                    && end + 1 < bytes.len()
                                    && bytes[end + 1] == b'\n'
                                {
                                    end += 2;
                                    continue;
                                }
                                if bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' {
                                    end += 1;
                                } else {
                                    break;
                                }
                            }
                            word.text.push_str(&input[*i..end]);
                            word.expansions.push(WordExpansion {
                                kind: ExpansionKind::Parameter,
                                quoted: false,
                            });
                            *i = end;
                            continue;
                        }
                        if next.is_ascii_digit()
                            || matches!(next, b'@' | b'*' | b'#' | b'?' | b'-' | b'$' | b'!' | b'[')
                        {
                            active = true;
                            word.text.push_str(&input[*i..next_idx + 1]);
                            word.expansions.push(WordExpansion {
                                kind: ExpansionKind::Parameter,
                                quoted: false,
                            });
                            *i = next_idx + 1;
                            continue;
                        }
                    }
                }
                if b == b'`' {
                    active = true;
                    let (inner, used) = WorkflowExecutor::extract_backtick_shell(&input[*i + 1..])?;
                    nested_cmds.push(inner.clone());
                    word.text.push_str("__selfware_cmdsub__");
                    word.expansions.push(WordExpansion {
                        kind: ExpansionKind::CommandSub(inner),
                        quoted: false,
                    });
                    *i += 1 + used;
                    continue;
                }

                active = true;
                let ch = input[*i..].chars().next().unwrap_or_default();
                word.text.push(ch);
                word.chars.push(ShellChar { ch, quoted: false });
                word.has_literal_chars = true;
                *i += ch.len_utf8();
            }

            if active {
                word.raw_text = input[word_start..*i].to_string();
                Ok(Some(word))
            } else {
                Ok(None)
            }
        }

        let bytes = cmd.as_bytes();
        let mut i = 0;
        let mut items: Vec<ShellItem> = Vec::new();
        let mut cur_seg = ShellSegment::default();
        // `(target_item_idx, delim, strip_tabs, was_quoted)` — `None` means attached to `cur_seg`.
        let mut pending_heredocs: Vec<(Option<usize>, String, bool, bool)> = Vec::new();
        let mut next_in_pipeline = false;
        let mut pending_func_def = false;
        // Stack of nested `case ... esac` blocks; `true` means we are currently reading patterns before `)`.
        let mut case_stack: Vec<bool> = Vec::new();

        let flush_segment = |items: &mut Vec<ShellItem>,
                             cur_seg: &mut ShellSegment,
                             pending_heredocs: &mut Vec<(Option<usize>, String, bool, bool)>,
                             next_in_pipeline: &mut bool,
                             pending_func_def: &mut bool,
                             term_op: SegTermOp| {
            if !cur_seg.words.is_empty()
                || !cur_seg.redirects.is_empty()
                || !cur_seg.heredoc_bodies.is_empty()
                || !cur_seg.nested_cmds.is_empty()
                || pending_heredocs
                    .iter()
                    .any(|(target_idx, ..)| target_idx.is_none())
            {
                if *next_in_pipeline {
                    cur_seg.isolated_stage = true;
                    *next_in_pipeline = false;
                }
                if *pending_func_def {
                    cur_seg.starts_func_def = true;
                    *pending_func_def = false;
                }
                cur_seg.term_op = term_op;
                let idx = items.len();
                items.push(ShellItem::Segment(std::mem::take(cur_seg)));
                for (target_idx, ..) in pending_heredocs.iter_mut() {
                    if target_idx.is_none() {
                        *target_idx = Some(idx);
                    }
                }
            } else {
                cur_seg.isolated_stage = false;
                match items.last_mut() {
                    Some(ShellItem::ExitSubshell { term_op: prev_op }) => {
                        if *prev_op == SegTermOp::Seq && term_op != SegTermOp::Seq {
                            *prev_op = term_op;
                        }
                    }
                    _ if matches!(term_op, SegTermOp::CaseArmEnd { .. }) => {
                        items.push(ShellItem::Segment(ShellSegment {
                            term_op,
                            ..ShellSegment::default()
                        }));
                    }
                    _ => {}
                }
            }
        };

        while i < bytes.len() {
            while i < bytes.len() {
                if matches!(bytes[i], b' ' | b'\t') {
                    i += 1;
                    continue;
                }
                if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                break;
            }
            if i >= bytes.len() {
                break;
            }
            let b = bytes[i];
            if b == b'#' {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b == b'\n' || b == b'\r' {
                i += 1;
                if b == b'\r' && i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                if case_stack.last() != Some(&true) {
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::Seq,
                    );
                }
                if !pending_heredocs.is_empty() {
                    for (target_idx, delim, strip_tabs, was_quoted) in
                        std::mem::take(&mut pending_heredocs)
                    {
                        let body_start = i;
                        let mut body_end = bytes.len();
                        while i < bytes.len() {
                            let line_start = i;
                            while i < bytes.len() && bytes[i] != b'\n' {
                                i += 1;
                            }
                            let mut line = &cmd[line_start..i];
                            if let Some(stripped_cr) = line.strip_suffix('\r') {
                                line = stripped_cr;
                            }
                            if i < bytes.len() && bytes[i] == b'\n' {
                                i += 1;
                            }
                            let cmp_line = if strip_tabs {
                                line.trim_start_matches('\t')
                            } else {
                                line
                            };
                            if cmp_line == delim {
                                body_end = line_start;
                                break;
                            }
                        }
                        let body = cmd[body_start..body_end].to_string();
                        if let Some(ShellItem::Segment(seg)) =
                            target_idx.and_then(|idx| items.get_mut(idx))
                        {
                            if !was_quoted {
                                Self::collect_cmdsubs_from_text(&body, &mut seg.nested_cmds)?;
                            }
                            seg.heredoc_bodies.push(body);
                        } else {
                            if !was_quoted {
                                Self::collect_cmdsubs_from_text(&body, &mut cur_seg.nested_cmds)?;
                            }
                            cur_seg.heredoc_bodies.push(body);
                        }
                    }
                }
                continue;
            }
            if b == b';' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if !case_stack.is_empty()
                    && next_idx < bytes.len()
                    && matches!(bytes[next_idx], b';' | b'&')
                {
                    let mut fallthrough = bytes[next_idx] == b'&';
                    i = next_idx + 1;
                    if bytes[next_idx] == b';' {
                        let third_idx = Self::skip_backslash_lf(bytes, i);
                        if third_idx < bytes.len() && bytes[third_idx] == b'&' {
                            fallthrough = true;
                            i = third_idx + 1;
                        }
                    }
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::CaseArmEnd { fallthrough },
                    );
                    if let Some(top) = case_stack.last_mut() {
                        *top = true;
                    }
                    continue;
                }
                i += 1;
                flush_segment(
                    &mut items,
                    &mut cur_seg,
                    &mut pending_heredocs,
                    &mut next_in_pipeline,
                    &mut pending_func_def,
                    SegTermOp::Seq,
                );
                continue;
            }
            if b == b'(' {
                if case_stack.last() == Some(&true) {
                    // Optional leading `(` on a `case` pattern, e.g. `(pat1|pat2)`.
                    i += 1;
                    continue;
                }
                // Detect POSIX/bash function header `foo()` or `function foo()` so `()`
                // is not misparsed as an empty subshell leaving `{ cd ...; }` unconditional.
                let mut look = i + 1;
                while look < bytes.len() {
                    if matches!(bytes[look], b' ' | b'\t') {
                        look += 1;
                    } else if bytes[look] == b'\\'
                        && look + 1 < bytes.len()
                        && bytes[look + 1] == b'\n'
                    {
                        look += 2;
                    } else {
                        break;
                    }
                }
                let is_func_header = look < bytes.len()
                    && bytes[look] == b')'
                    && cur_seg.redirects.is_empty()
                    && (cur_seg.words.len() == 1
                        || (cur_seg.words.len() == 2
                            && !cur_seg.words[0].was_quoted
                            && !cur_seg.words[0].has_dynamic_expansion()
                            && cur_seg.words[0].text == "function"))
                    && cur_seg.words.last().is_some_and(|w| {
                        w.was_quoted
                            || !matches!(
                                w.text.as_str(),
                                "if" | "then"
                                    | "elif"
                                    | "else"
                                    | "fi"
                                    | "while"
                                    | "until"
                                    | "for"
                                    | "select"
                                    | "do"
                                    | "done"
                                    | "case"
                                    | "esac"
                                    | "in"
                                    | "{"
                                    | "}"
                                    | "!"
                            )
                    });
                if is_func_header {
                    let fn_word = cur_seg.words.last().expect("checked non-empty");
                    if !fn_word.raw_text.is_empty() {
                        Self::reject_private_discovery_in_token_fragments(
                            &fn_word.raw_text,
                            "executable",
                            fn_word.display(),
                        )?;
                    }
                    if !fn_word.text.is_empty() {
                        Self::reject_private_discovery_in_token_fragments(
                            &fn_word.text,
                            "executable",
                            fn_word.display(),
                        )?;
                    }
                    if fn_word.has_dynamic_expansion()
                        || Self::chars_have_unquoted_brace_or_glob(&fn_word.chars)
                    {
                        anyhow::bail!(
                            "Workflow shell function name '{}' uses dynamic expansion or globbing (refused for private discovery safety)",
                            fn_word.display()
                        );
                    }
                    cur_seg.words.clear();
                    pending_func_def = true;
                    i = look + 1;
                    continue;
                }

                i += 1;
                pending_func_def = false;
                flush_segment(
                    &mut items,
                    &mut cur_seg,
                    &mut pending_heredocs,
                    &mut next_in_pipeline,
                    &mut pending_func_def,
                    SegTermOp::Seq,
                );
                // A pipeline into `( ... )` isolates the subshell as a whole (modeled
                // by `EnterSubshell` / `ExitSubshell`), while sequential commands
                // INSIDE `( ... )` share that subshell's working directory.
                next_in_pipeline = false;
                items.push(ShellItem::EnterSubshell);
                continue;
            }
            if b == b')' {
                if case_stack.last() == Some(&true) {
                    i += 1;
                    if cur_seg
                        .words
                        .first()
                        .is_none_or(|w| w.was_quoted || w.text != "case")
                    {
                        cur_seg.is_case_pattern = true;
                    }
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::Seq,
                    );
                    if let Some(top) = case_stack.last_mut() {
                        *top = false;
                    }
                    continue;
                }
                i += 1;
                flush_segment(
                    &mut items,
                    &mut cur_seg,
                    &mut pending_heredocs,
                    &mut next_in_pipeline,
                    &mut pending_func_def,
                    SegTermOp::Seq,
                );
                next_in_pipeline = false;
                items.push(ShellItem::ExitSubshell {
                    term_op: SegTermOp::Seq,
                });
                continue;
            }
            if b == b'|' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'|' {
                    i = next_idx + 1;
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::Or,
                    );
                } else if case_stack.last() == Some(&true) {
                    // Alternation `pat1|pat2)` inside a `case` pattern list.
                    i = next_idx;
                } else {
                    i = next_idx;
                    if i < bytes.len() && bytes[i] == b'&' {
                        i += 1;
                    }
                    cur_seg.isolated_stage = true;
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::Pipe,
                    );
                    next_in_pipeline = true;
                }
                continue;
            }
            if b == b'&' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'>' {
                    i = next_idx + 1;
                    let after_gt = Self::skip_backslash_lf(bytes, i);
                    if after_gt < bytes.len() && bytes[after_gt] == b'>' {
                        i = after_gt + 1;
                    }
                    if let Some(target) =
                        read_one_shell_word(cmd, &mut i, &mut cur_seg.nested_cmds)?
                    {
                        cur_seg.redirects.push(ShellRedirect {
                            kind: RedirKind::Output,
                            target,
                        });
                    }
                    continue;
                }
                if next_idx < bytes.len() && bytes[next_idx] == b'&' {
                    i = next_idx + 1;
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::And,
                    );
                } else {
                    i += 1;
                    cur_seg.isolated_stage = true;
                    flush_segment(
                        &mut items,
                        &mut cur_seg,
                        &mut pending_heredocs,
                        &mut next_in_pipeline,
                        &mut pending_func_def,
                        SegTermOp::Seq,
                    );
                }
                continue;
            }
            if b == b'<' || b == b'>' {
                let next_idx = Self::skip_backslash_lf(bytes, i + 1);
                if next_idx < bytes.len() && bytes[next_idx] == b'(' {
                    let (inner, used) = Self::extract_balanced_parens_shell(&cmd[next_idx + 1..])?;
                    cur_seg.nested_cmds.push(inner);
                    i = next_idx + 1 + used;
                    continue;
                }
                let redir_kind = if b == b'<' {
                    if next_idx < bytes.len() && bytes[next_idx] == b'<' {
                        let third_idx = Self::skip_backslash_lf(bytes, next_idx + 1);
                        if third_idx < bytes.len() && bytes[third_idx] == b'<' {
                            i = third_idx + 1;
                            RedirKind::HereString
                        } else if third_idx < bytes.len() && bytes[third_idx] == b'-' {
                            i = third_idx + 1;
                            RedirKind::HereDoc { strip_tabs: true }
                        } else {
                            i = next_idx + 1;
                            RedirKind::HereDoc { strip_tabs: false }
                        }
                    } else if next_idx < bytes.len() && bytes[next_idx] == b'&' {
                        i = next_idx + 1;
                        RedirKind::DupIn
                    } else if next_idx < bytes.len() && bytes[next_idx] == b'>' {
                        i = next_idx + 1;
                        RedirKind::ReadWrite
                    } else {
                        i += 1;
                        RedirKind::Input
                    }
                } else if next_idx < bytes.len() && matches!(bytes[next_idx], b'>' | b'|') {
                    i = next_idx + 1;
                    RedirKind::Output
                } else if next_idx < bytes.len() && bytes[next_idx] == b'&' {
                    i = next_idx + 1;
                    RedirKind::DupOut
                } else {
                    i += 1;
                    RedirKind::Output
                };

                if let Some(target) = read_one_shell_word(cmd, &mut i, &mut cur_seg.nested_cmds)? {
                    if let RedirKind::HereDoc { strip_tabs } = redir_kind {
                        pending_heredocs.push((
                            None,
                            target.text.clone(),
                            strip_tabs,
                            target.was_quoted,
                        ));
                    } else {
                        cur_seg.redirects.push(ShellRedirect {
                            kind: redir_kind,
                            target,
                        });
                    }
                }
                continue;
            }

            // Check for an unquoted numeric fd prefix immediately preceding `<` or `>`, e.g. `2>&1` or `2>.git/x`.
            let digit_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i > digit_start && i < bytes.len() && matches!(bytes[i], b'<' | b'>') {
                // Loop back to handle `<` or `>` with the fd prefix consumed.
                continue;
            }
            i = digit_start;

            if let Some(word) = read_one_shell_word(cmd, &mut i, &mut cur_seg.nested_cmds)? {
                if !word.was_quoted && !word.has_dynamic_expansion() {
                    match word.text.as_str() {
                        "case" => case_stack.push(false),
                        "in" => {
                            if let Some(top @ false) = case_stack.last_mut() {
                                *top = true;
                            }
                        }
                        "esac" => {
                            case_stack.pop();
                        }
                        _ => {}
                    }
                }
                cur_seg.words.push(word);
            }
        }
        flush_segment(
            &mut items,
            &mut cur_seg,
            &mut pending_heredocs,
            &mut next_in_pipeline,
            &mut pending_func_def,
            SegTermOp::Seq,
        );

        fn is_env_assignment(s: &str) -> bool {
            let Some((name, _)) = s.split_once('=') else {
                return false;
            };
            let mut chars = name.chars();
            let Some(first) = chars.next() else {
                return false;
            };
            (first.is_ascii_alphabetic() || first == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        }

        let is_transparent_wrapper = |name: &str| -> bool {
            matches!(
                name,
                "env" | "command" | "time" | "nice" | "nohup" | "stdbuf" | "builtin" | "exec"
            )
        };

        let is_shell_binary = |name: &str| -> bool {
            matches!(
                name,
                "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "csh" | "tcsh"
            )
        };

        let is_non_file_value_verb = |name: &str| -> bool {
            matches!(
                name,
                "echo"
                    | "printf"
                    | "test"
                    | "["
                    | "[["
                    | "true"
                    | "false"
                    | "return"
                    | "exit"
                    | "case"
            )
        };

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum WholeWordExpansionPolicy {
            Disallowed,
            AllowedNonNumeric,
            AllowedNumericTestSlot,
        }

        let vet_env_assignment_word = |word: &ShellWord, cwd: &TrackedDir| -> Result<()> {
            let env = ShellVetEnv {
                logical_cwd: &cwd.logical,
                physical_cwd: &cwd.physical,
                workflow_root,
                checker,
            };
            let variants = Self::expand_brace_patterns(
                &word.chars,
                MAX_WORKFLOW_BRACE_EXPANSIONS,
                word.display(),
            )?;
            for variant in &variants {
                let v_str = Self::shell_chars_to_string(variant);
                Self::reject_private_discovery_in_token_fragments(
                    &v_str,
                    "operand",
                    word.display(),
                )?;
                if let Some(eq_idx) = variant.iter().position(|c| c.ch == '=') {
                    let val_slice = Self::trim_outer_quote_chars(&variant[eq_idx + 1..]);
                    Self::vet_expanded_pattern_chars(
                        val_slice,
                        "operand",
                        word.display(),
                        &env,
                        PathPolicyMode::OperandRead,
                    )?;
                } else {
                    Self::vet_expanded_pattern_chars(
                        variant,
                        "operand",
                        word.display(),
                        &env,
                        PathPolicyMode::OperandRead,
                    )?;
                }
            }
            Ok(())
        };

        let vet_flag_word = |word: &ShellWord, cwd: &TrackedDir| -> Result<()> {
            let env = ShellVetEnv {
                logical_cwd: &cwd.logical,
                physical_cwd: &cwd.physical,
                workflow_root,
                checker,
            };
            let variants = Self::expand_brace_patterns(
                &word.chars,
                MAX_WORKFLOW_BRACE_EXPANSIONS,
                word.display(),
            )?;
            for variant in &variants {
                let v_str = Self::shell_chars_to_string(variant);
                if v_str.starts_with('-') {
                    Self::vet_short_flag_chars(variant, &env, word.display())?;
                    if let Some(eq_idx) = variant.iter().position(|c| c.ch == '=') {
                        let val_slice = Self::trim_outer_quote_chars(&variant[eq_idx + 1..]);
                        Self::vet_expanded_pattern_chars(
                            val_slice,
                            "operand",
                            word.display(),
                            &env,
                            PathPolicyMode::OperandRead,
                        )?;
                    }
                } else {
                    Self::vet_expanded_pattern_chars(
                        variant,
                        "operand",
                        word.display(),
                        &env,
                        PathPolicyMode::OperandRead,
                    )?;
                }
            }
            Ok(())
        };

        let vet_word_candidates = |word: &ShellWord,
                                   is_exec: bool,
                                   kind: &str,
                                   cwd: &TrackedDir,
                                   policy_mode: PathPolicyMode|
         -> Result<()> {
            if word.text.is_empty() && word.chars.is_empty() {
                return Ok(());
            }
            if !word.text.is_empty() {
                Self::reject_private_discovery_in_token_fragments(
                    &word.text,
                    kind,
                    word.display(),
                )?;
            }
            if word.has_dynamic_expansion() {
                return Ok(());
            }
            if is_exec {
                let is_shell_syntax_exec =
                    !word.was_quoted && matches!(word.text.as_str(), "[" | "[[" | "{" | "}");
                if !is_shell_syntax_exec && Self::chars_have_unquoted_brace_or_glob(&word.chars) {
                    anyhow::bail!(
                        "Workflow shell executable '{}' uses unquoted brace or globbing characters (refused for private discovery safety)",
                        word.display()
                    );
                }
            }
            let env = ShellVetEnv {
                logical_cwd: &cwd.logical,
                physical_cwd: &cwd.physical,
                workflow_root,
                checker,
            };
            let variants = Self::expand_brace_patterns(
                &word.chars,
                MAX_WORKFLOW_BRACE_EXPANSIONS,
                word.display(),
            )?;
            for variant in &variants {
                Self::vet_expanded_pattern_chars(variant, kind, word.display(), &env, policy_mode)?;
                if let Some(eq_idx) = (!is_exec)
                    .then(|| variant.iter().position(|c| c.ch == '='))
                    .flatten()
                {
                    let val_slice = Self::trim_outer_quote_chars(&variant[eq_idx + 1..]);
                    Self::vet_expanded_pattern_chars(
                        val_slice,
                        kind,
                        word.display(),
                        &env,
                        PathPolicyMode::OperandRead,
                    )?;
                }
            }
            Ok(())
        };

        let is_safe_numeric_wc_cmdsub = |inner_cmd: &str, cwds: &[TrackedDir]| -> Result<bool> {
            let inner_bytes = inner_cmd.as_bytes();
            let mut k = 0usize;
            let mut wc_words: Vec<ShellWord> = Vec::new();
            let mut input_redirects = 0usize;
            let mut sub_nested: Vec<String> = Vec::new();

            while k < inner_bytes.len() {
                while k < inner_bytes.len() && matches!(inner_bytes[k], b' ' | b'\t') {
                    k += 1;
                }
                if k >= inner_bytes.len() {
                    break;
                }
                let b = inner_bytes[k];
                if matches!(
                    b,
                    b';' | b'|' | b'&' | b'\n' | b'\r' | b'(' | b')' | b'>' | b'#'
                ) {
                    return Ok(false);
                }
                if b == b'<' {
                    let next_idx = Self::skip_backslash_lf(inner_bytes, k + 1);
                    if next_idx < inner_bytes.len()
                        && matches!(inner_bytes[next_idx], b'<' | b'&' | b'>' | b'(')
                    {
                        return Ok(false);
                    }
                    k += 1;
                    let Ok(Some(target)) = read_one_shell_word(inner_cmd, &mut k, &mut sub_nested)
                    else {
                        return Ok(false);
                    };
                    if !sub_nested.is_empty()
                        || target.has_dynamic_expansion()
                        || target.text.is_empty()
                        || Self::chars_have_unquoted_brace_or_glob(&target.chars)
                    {
                        return Ok(false);
                    }
                    for cwd in cwds {
                        vet_word_candidates(
                            &target,
                            false,
                            "redirection",
                            cwd,
                            PathPolicyMode::InputRedirect,
                        )?;
                    }
                    input_redirects += 1;
                    if input_redirects > 1 {
                        return Ok(false);
                    }
                    continue;
                }
                let digit_start = k;
                while k < inner_bytes.len() && inner_bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if k > digit_start && k < inner_bytes.len() && matches!(inner_bytes[k], b'<' | b'>')
                {
                    return Ok(false);
                }
                k = digit_start;

                let Ok(Some(w)) = read_one_shell_word(inner_cmd, &mut k, &mut sub_nested) else {
                    return Ok(false);
                };
                if !sub_nested.is_empty()
                    || w.has_dynamic_expansion()
                    || Self::chars_have_unquoted_brace_or_glob(&w.chars)
                {
                    return Ok(false);
                }
                wc_words.push(w);
            }

            if wc_words.len() < 2 || wc_words[0].text != "wc" {
                return Ok(false);
            }
            let mut chosen_metric: Option<char> = None;
            for flag in &wc_words[1..] {
                let Some(rest) = flag.text.strip_prefix('-') else {
                    return Ok(false);
                };
                if rest.is_empty() || rest.starts_with('-') {
                    return Ok(false);
                };
                for ch in rest.chars() {
                    if !matches!(ch, 'l' | 'c' | 'w' | 'm') {
                        return Ok(false);
                    }
                    if let Some(prev) = chosen_metric {
                        if prev != ch {
                            return Ok(false);
                        }
                    } else {
                        chosen_metric = Some(ch);
                    }
                }
            }
            Ok(chosen_metric.is_some())
        };

        let vet_word_expansion = |word: &ShellWord,
                                  kind: &str,
                                  policy: WholeWordExpansionPolicy,
                                  cwds: &[TrackedDir]|
         -> Result<()> {
            let display = word.display();
            if !word.raw_text.is_empty() {
                Self::reject_private_discovery_in_token_fragments(&word.raw_text, kind, display)?;
            }
            if !word.text.is_empty() {
                Self::reject_private_discovery_in_token_fragments(&word.text, kind, display)?;
            }
            if !word.has_dynamic_expansion() {
                return Ok(());
            }
            if word.has_concatenated_expansion() {
                anyhow::bail!(
                    "Workflow shell {} '{}' concatenates literal text with dynamic shell expansion (refused for private discovery safety)",
                    kind,
                    display
                );
            }
            if policy == WholeWordExpansionPolicy::Disallowed {
                anyhow::bail!(
                    "Workflow shell {} '{}' uses dynamic shell expansion where a path operand or operator may be formed (refused for private discovery safety)",
                    kind,
                    display
                );
            }
            let exp = &word.expansions[0];
            if exp.quoted {
                return Ok(());
            }
            match &exp.kind {
                ExpansionKind::Arithmetic => Ok(()),
                ExpansionKind::CommandSub(inner)
                    if policy == WholeWordExpansionPolicy::AllowedNumericTestSlot
                        && is_safe_numeric_wc_cmdsub(inner, cwds)? =>
                {
                    Ok(())
                }
                _ => {
                    anyhow::bail!(
                        "Workflow shell {} '{}' uses unquoted dynamic shell expansion subject to pathname expansion (refused for private discovery safety)",
                        kind,
                        display
                    );
                }
            }
        };

        let vet_env_assignment_all = |word: &ShellWord, cwds: &[TrackedDir]| -> Result<()> {
            vet_word_expansion(word, "operand", WholeWordExpansionPolicy::Disallowed, cwds)?;
            for cwd in cwds {
                vet_env_assignment_word(word, cwd)?;
            }
            Ok(())
        };

        let vet_flag_all = |word: &ShellWord, cwds: &[TrackedDir]| -> Result<()> {
            for cwd in cwds {
                vet_flag_word(word, cwd)?;
            }
            Ok(())
        };

        let vet_candidates_all = |word: &ShellWord,
                                  is_exec: bool,
                                  kind: &str,
                                  cwds: &[TrackedDir],
                                  policy_mode: PathPolicyMode|
         -> Result<()> {
            for cwd in cwds {
                vet_word_candidates(word, is_exec, kind, cwd, policy_mode)?;
            }
            Ok(())
        };

        const MAX_CANDIDATE_DIR_STATES: usize = 32;
        fn merge_states(
            dst: &mut Vec<ShellDirState>,
            src: impl IntoIterator<Item = ShellDirState>,
        ) -> Result<()> {
            for st in src {
                if !dst.contains(&st) {
                    if dst.len() >= MAX_CANDIDATE_DIR_STATES {
                        anyhow::bail!(
                            "Workflow shell command exceeded candidate working-directory state limit ({}) (refused for private discovery safety)",
                            MAX_CANDIDATE_DIR_STATES
                        );
                    }
                    dst.push(st);
                }
            }
            Ok(())
        }

        fn union_all(
            a: &[ShellDirState],
            b: &[ShellDirState],
            c: &[ShellDirState],
        ) -> Result<Vec<ShellDirState>> {
            let mut out = Vec::with_capacity(a.len() + b.len() + c.len());
            merge_states(&mut out, a.iter().cloned())?;
            merge_states(&mut out, b.iter().cloned())?;
            merge_states(&mut out, c.iter().cloned())?;
            Ok(out)
        }

        fn collect_cwds(states: &[ShellDirState]) -> Vec<TrackedDir> {
            let mut out = Vec::with_capacity(states.len());
            for st in states {
                let dir = st.cwd();
                if !out.contains(dir) {
                    out.push(dir.clone());
                }
            }
            out
        }

        #[derive(Clone, Debug)]
        enum CompoundFrame {
            If {
                pre_states: Vec<ShellDirState>,
                post_cond_states: Vec<ShellDirState>,
                branch_outcomes: Vec<ShellDirState>,
                in_branch: bool,
                has_else: bool,
                isolated_outer: Option<Vec<ShellDirState>>,
            },
            Loop {
                pre_states: Vec<ShellDirState>,
                post_cond_states: Vec<ShellDirState>,
                break_states: Vec<ShellDirState>,
                in_body: bool,
                isolated_outer: Option<Vec<ShellDirState>>,
            },
            Case {
                pre_states: Vec<ShellDirState>,
                arm_outcomes: Vec<ShellDirState>,
                isolated_outer: Option<Vec<ShellDirState>>,
            },
            BraceGroup {
                pre_states: Vec<ShellDirState>,
                isolated_outer: Option<Vec<ShellDirState>>,
            },
            FuncBrace {
                pre_states: Vec<ShellDirState>,
                return_states: Vec<ShellDirState>,
            },
        }

        #[derive(Clone, Debug)]
        struct SavedSubshellState {
            entry_states: Vec<ShellDirState>,
            acc_zero: Vec<ShellDirState>,
            acc_nonzero: Vec<ShellDirState>,
            compound_stack: Vec<CompoundFrame>,
            pending_func_body: bool,
        }

        let mut entry_states: Vec<ShellDirState> = if initial_cwds.is_empty() {
            vec![ShellDirState::initial(TrackedDir {
                logical: workflow_root.to_path_buf(),
                physical: workflow_root.to_path_buf(),
            })]
        } else {
            initial_cwds
                .iter()
                .cloned()
                .map(ShellDirState::initial)
                .collect()
        };
        let mut acc_zero: Vec<ShellDirState> = Vec::new();
        let mut acc_nonzero: Vec<ShellDirState> = Vec::new();
        let mut compound_stack: Vec<CompoundFrame> = Vec::new();
        let mut subshell_stack: Vec<SavedSubshellState> = Vec::new();
        let mut pending_func_body = false;

        let apply_term_op = |term_op: SegTermOp,
                             seg_zero: Vec<ShellDirState>,
                             seg_nonzero: Vec<ShellDirState>,
                             entry_states: &mut Vec<ShellDirState>,
                             acc_zero: &mut Vec<ShellDirState>,
                             acc_nonzero: &mut Vec<ShellDirState>,
                             compound_stack: &mut Vec<CompoundFrame>|
         -> Result<()> {
            match term_op {
                SegTermOp::Pipe => {
                    // Pipeline stages run in subshells; preserve surrounding `&&`/`||` accumulators.
                    let mut next_entry = Vec::new();
                    merge_states(&mut next_entry, seg_zero)?;
                    merge_states(&mut next_entry, seg_nonzero)?;
                    if !next_entry.is_empty() {
                        *entry_states = next_entry;
                    }
                }
                SegTermOp::And => {
                    let mut cur_zero = std::mem::take(acc_zero);
                    merge_states(&mut cur_zero, seg_zero)?;
                    merge_states(acc_nonzero, seg_nonzero)?;
                    if !cur_zero.is_empty() {
                        *entry_states = cur_zero;
                    }
                }
                SegTermOp::Or => {
                    merge_states(acc_zero, seg_zero)?;
                    let mut cur_nonzero = std::mem::take(acc_nonzero);
                    merge_states(&mut cur_nonzero, seg_nonzero)?;
                    if !cur_nonzero.is_empty() {
                        *entry_states = cur_nonzero;
                    }
                }
                SegTermOp::Seq => {
                    let mut next_entry = std::mem::take(acc_zero);
                    merge_states(&mut next_entry, std::mem::take(acc_nonzero))?;
                    merge_states(&mut next_entry, seg_zero)?;
                    merge_states(&mut next_entry, seg_nonzero)?;
                    if !next_entry.is_empty() {
                        *entry_states = next_entry;
                    }
                }
                SegTermOp::CaseArmEnd { fallthrough } => {
                    let mut arm_end = std::mem::take(acc_zero);
                    merge_states(&mut arm_end, std::mem::take(acc_nonzero))?;
                    merge_states(&mut arm_end, seg_zero)?;
                    merge_states(&mut arm_end, seg_nonzero)?;
                    if let Some(CompoundFrame::Case {
                        pre_states,
                        arm_outcomes,
                        ..
                    }) = compound_stack
                        .iter_mut()
                        .rev()
                        .find(|f| matches!(f, CompoundFrame::Case { .. }))
                    {
                        merge_states(arm_outcomes, arm_end.iter().cloned())?;
                        let mut next_arm_entry = pre_states.clone();
                        if fallthrough {
                            merge_states(&mut next_arm_entry, arm_end)?;
                        }
                        if !next_arm_entry.is_empty() {
                            *entry_states = next_arm_entry;
                        }
                    } else if !arm_end.is_empty() {
                        *entry_states = arm_end;
                    }
                }
            }
            Ok(())
        };

        for item in &items {
            let seg = match item {
                ShellItem::EnterSubshell => {
                    subshell_stack.push(SavedSubshellState {
                        entry_states: entry_states.clone(),
                        acc_zero: std::mem::take(&mut acc_zero),
                        acc_nonzero: std::mem::take(&mut acc_nonzero),
                        compound_stack: compound_stack.clone(),
                        pending_func_body: false,
                    });
                    pending_func_body = false;
                    continue;
                }
                ShellItem::ExitSubshell { term_op } => {
                    if let Some(saved) = subshell_stack.pop() {
                        let sub_zero = saved.entry_states.clone();
                        let sub_nonzero = saved.entry_states.clone();
                        entry_states = saved.entry_states;
                        acc_zero = saved.acc_zero;
                        acc_nonzero = saved.acc_nonzero;
                        compound_stack = saved.compound_stack;
                        pending_func_body = saved.pending_func_body;
                        apply_term_op(
                            *term_op,
                            sub_zero,
                            sub_nonzero,
                            &mut entry_states,
                            &mut acc_zero,
                            &mut acc_nonzero,
                            &mut compound_stack,
                        )?;
                    }
                    continue;
                }
                ShellItem::Segment(seg) => seg,
            };

            if seg.is_case_pattern {
                let pattern_cwds = collect_cwds(&entry_states);
                for nested in &seg.nested_cmds {
                    let _ = Self::vet_literal_shell_command_with_states(
                        nested,
                        &pattern_cwds,
                        workflow_root,
                        checker,
                        recursion_depth + 1,
                    )?;
                }
                for word in &seg.words {
                    vet_word_expansion(
                        word,
                        "operand",
                        WholeWordExpansionPolicy::AllowedNonNumeric,
                        &pattern_cwds,
                    )?;
                    vet_candidates_all(
                        word,
                        false,
                        "operand",
                        &pattern_cwds,
                        PathPolicyMode::OperandRead,
                    )?;
                }
                continue;
            }

            // Process leading shell reserved control-flow keywords before vetting
            // the segment's command words so `then` / `else` / `fi` / `do` / `done` /
            // `esac` / `}` transition `entry_states` to the right branch state first.
            let mut cmd_idx = 0usize;
            let mut seg_has_bang = false;
            if seg.starts_func_def {
                pending_func_body = true;
            }
            let mut seg_is_isolated = seg.isolated_stage;
            let mut closing_redirect_pre_states: Vec<ShellDirState> = Vec::new();
            let mut saw_external_wrapper = false;
            let mut saw_ambiguous_wrapper = false;

            while cmd_idx < seg.words.len() {
                let w = &seg.words[cmd_idx];
                if w.was_quoted || w.has_dynamic_expansion() {
                    break;
                }
                match w.text.as_str() {
                    "!" => {
                        seg_has_bang = !seg_has_bang;
                        cmd_idx += 1;
                    }
                    "function" => {
                        pending_func_body = true;
                        cmd_idx += 1;
                        if let Some(name_w) = seg
                            .words
                            .get(cmd_idx)
                            .filter(|nw| nw.was_quoted || nw.text != "{")
                        {
                            if name_w.has_dynamic_expansion()
                                || Self::chars_have_unquoted_brace_or_glob(&name_w.chars)
                            {
                                anyhow::bail!(
                                    "Workflow shell function name '{}' uses dynamic expansion or globbing (refused for private discovery safety)",
                                    name_w.display()
                                );
                            }
                            let cur_cwds = collect_cwds(&entry_states);
                            vet_candidates_all(
                                name_w,
                                true,
                                "executable",
                                &cur_cwds,
                                PathPolicyMode::None,
                            )?;
                            cmd_idx += 1;
                        }
                    }
                    "if" => {
                        let pre = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        let isolated_outer = seg_is_isolated.then(|| {
                            seg_is_isolated = false;
                            pre.clone()
                        });
                        entry_states = pre.clone();
                        compound_stack.push(CompoundFrame::If {
                            pre_states: pre.clone(),
                            post_cond_states: pre,
                            branch_outcomes: Vec::new(),
                            in_branch: false,
                            has_else: false,
                            isolated_outer,
                        });
                        cmd_idx += 1;
                    }
                    "then" => {
                        let post_cond = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(CompoundFrame::If {
                            post_cond_states,
                            in_branch,
                            ..
                        }) = compound_stack
                            .iter_mut()
                            .rev()
                            .find(|f| matches!(f, CompoundFrame::If { .. }))
                        {
                            if !*in_branch {
                                *post_cond_states = post_cond.clone();
                                *in_branch = true;
                            }
                            entry_states = post_cond_states.clone();
                        } else {
                            entry_states = post_cond;
                        }
                        cmd_idx += 1;
                    }
                    "elif" => {
                        let branch_end = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(CompoundFrame::If {
                            post_cond_states,
                            branch_outcomes,
                            in_branch,
                            ..
                        }) = compound_stack
                            .iter_mut()
                            .rev()
                            .find(|f| matches!(f, CompoundFrame::If { .. }))
                        {
                            merge_states(branch_outcomes, branch_end)?;
                            *in_branch = false;
                            entry_states = post_cond_states.clone();
                        } else {
                            entry_states = branch_end;
                        }
                        cmd_idx += 1;
                    }
                    "else" => {
                        let branch_end = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(CompoundFrame::If {
                            post_cond_states,
                            branch_outcomes,
                            in_branch,
                            has_else,
                            ..
                        }) = compound_stack
                            .iter_mut()
                            .rev()
                            .find(|f| matches!(f, CompoundFrame::If { .. }))
                        {
                            merge_states(branch_outcomes, branch_end)?;
                            *in_branch = true;
                            *has_else = true;
                            entry_states = post_cond_states.clone();
                        } else {
                            entry_states = branch_end;
                        }
                        cmd_idx += 1;
                    }
                    "fi" if cmd_idx + 1 >= seg.words.len() => {
                        let last_branch = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(pos) = compound_stack
                            .iter()
                            .rposition(|f| matches!(f, CompoundFrame::If { .. }))
                        {
                            match compound_stack.remove(pos) {
                                CompoundFrame::If {
                                    pre_states,
                                    post_cond_states,
                                    mut branch_outcomes,
                                    has_else,
                                    isolated_outer,
                                    ..
                                } => {
                                    merge_states(&mut closing_redirect_pre_states, pre_states)?;
                                    if let Some(outer) = isolated_outer {
                                        entry_states = outer;
                                    } else {
                                        merge_states(&mut branch_outcomes, last_branch)?;
                                        if !has_else {
                                            merge_states(&mut branch_outcomes, post_cond_states)?;
                                        }
                                        if !branch_outcomes.is_empty() {
                                            entry_states = branch_outcomes;
                                        }
                                    }
                                }
                                _ => {
                                    entry_states = last_branch;
                                }
                            }
                        } else {
                            entry_states = last_branch;
                        }
                        cmd_idx += 1;
                        break;
                    }
                    "while" | "until" => {
                        let pre = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        let isolated_outer = seg_is_isolated.then(|| {
                            seg_is_isolated = false;
                            pre.clone()
                        });
                        entry_states = pre.clone();
                        compound_stack.push(CompoundFrame::Loop {
                            pre_states: pre.clone(),
                            post_cond_states: pre,
                            break_states: Vec::new(),
                            in_body: false,
                            isolated_outer,
                        });
                        cmd_idx += 1;
                    }
                    "for" | "select" => {
                        let pre = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        let isolated_outer = seg_is_isolated.then(|| {
                            seg_is_isolated = false;
                            pre.clone()
                        });
                        entry_states = pre.clone();
                        compound_stack.push(CompoundFrame::Loop {
                            pre_states: pre.clone(),
                            post_cond_states: pre,
                            break_states: Vec::new(),
                            in_body: false,
                            isolated_outer,
                        });
                        // Keep `cmd_idx` at `"for"` / `"select"` so header items (`for x in ...`) are vetted as operands.
                        break;
                    }
                    "do" => {
                        let post_cond = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(CompoundFrame::Loop {
                            post_cond_states,
                            in_body,
                            ..
                        }) = compound_stack
                            .iter_mut()
                            .rev()
                            .find(|f| matches!(f, CompoundFrame::Loop { .. }))
                        {
                            if !*in_body {
                                *post_cond_states = post_cond.clone();
                                *in_body = true;
                            }
                            entry_states = post_cond_states.clone();
                        } else {
                            entry_states = post_cond;
                        }
                        cmd_idx += 1;
                    }
                    "done" if cmd_idx + 1 >= seg.words.len() => {
                        let body_end = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(pos) = compound_stack
                            .iter()
                            .rposition(|f| matches!(f, CompoundFrame::Loop { .. }))
                        {
                            match compound_stack.remove(pos) {
                                CompoundFrame::Loop {
                                    pre_states,
                                    post_cond_states,
                                    break_states,
                                    isolated_outer,
                                    ..
                                } => {
                                    merge_states(
                                        &mut closing_redirect_pre_states,
                                        pre_states.iter().cloned(),
                                    )?;
                                    if let Some(outer) = isolated_outer {
                                        entry_states = outer;
                                    } else {
                                        let mut merged = pre_states;
                                        merge_states(&mut merged, post_cond_states)?;
                                        merge_states(&mut merged, break_states)?;
                                        merge_states(&mut merged, body_end)?;
                                        if !merged.is_empty() {
                                            entry_states = merged;
                                        }
                                    }
                                }
                                _ => {
                                    entry_states = body_end;
                                }
                            }
                        } else {
                            entry_states = body_end;
                        }
                        cmd_idx += 1;
                        break;
                    }
                    "case" => {
                        let pre = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        let isolated_outer = seg_is_isolated.then(|| {
                            seg_is_isolated = false;
                            pre.clone()
                        });
                        entry_states = pre.clone();
                        compound_stack.push(CompoundFrame::Case {
                            pre_states: pre,
                            arm_outcomes: Vec::new(),
                            isolated_outer,
                        });
                        // Keep `cmd_idx` at `"case"` so `case WORD in PAT` tokens are vetted.
                        break;
                    }
                    "esac" if cmd_idx + 1 >= seg.words.len() => {
                        let last_arm = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(pos) = compound_stack
                            .iter()
                            .rposition(|f| matches!(f, CompoundFrame::Case { .. }))
                        {
                            match compound_stack.remove(pos) {
                                CompoundFrame::Case {
                                    pre_states,
                                    mut arm_outcomes,
                                    isolated_outer,
                                } => {
                                    merge_states(
                                        &mut closing_redirect_pre_states,
                                        pre_states.iter().cloned(),
                                    )?;
                                    if let Some(outer) = isolated_outer {
                                        entry_states = outer;
                                    } else {
                                        merge_states(&mut arm_outcomes, pre_states)?;
                                        merge_states(&mut arm_outcomes, last_arm)?;
                                        if !arm_outcomes.is_empty() {
                                            entry_states = arm_outcomes;
                                        }
                                    }
                                }
                                _ => {
                                    entry_states = last_arm;
                                }
                            }
                        } else {
                            entry_states = last_arm;
                        }
                        cmd_idx += 1;
                        break;
                    }
                    "{" => {
                        let pre = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        entry_states = pre.clone();
                        if pending_func_body {
                            pending_func_body = false;
                            compound_stack.push(CompoundFrame::FuncBrace {
                                pre_states: pre,
                                return_states: Vec::new(),
                            });
                        } else {
                            let isolated_outer = seg_is_isolated.then(|| {
                                seg_is_isolated = false;
                                pre.clone()
                            });
                            compound_stack.push(CompoundFrame::BraceGroup {
                                pre_states: pre,
                                isolated_outer,
                            });
                        }
                        cmd_idx += 1;
                    }
                    "}" if cmd_idx + 1 >= seg.words.len() => {
                        let block_end = union_all(&entry_states, &acc_zero, &acc_nonzero)?;
                        acc_zero.clear();
                        acc_nonzero.clear();
                        if let Some(pos) = compound_stack.iter().rposition(|f| {
                            matches!(
                                f,
                                CompoundFrame::FuncBrace { .. } | CompoundFrame::BraceGroup { .. }
                            )
                        }) {
                            match compound_stack.remove(pos) {
                                CompoundFrame::FuncBrace {
                                    pre_states,
                                    return_states,
                                } => {
                                    merge_states(
                                        &mut closing_redirect_pre_states,
                                        pre_states.iter().cloned(),
                                    )?;
                                    let mut merged = pre_states;
                                    merge_states(&mut merged, return_states)?;
                                    merge_states(&mut merged, block_end)?;
                                    if !merged.is_empty() {
                                        entry_states = merged;
                                    }
                                }
                                CompoundFrame::BraceGroup {
                                    pre_states,
                                    isolated_outer,
                                } => {
                                    merge_states(&mut closing_redirect_pre_states, pre_states)?;
                                    if let Some(outer) = isolated_outer {
                                        entry_states = outer;
                                    } else {
                                        entry_states = block_end;
                                    }
                                }
                                _ => {
                                    entry_states = block_end;
                                }
                            }
                        } else {
                            entry_states = block_end;
                        }
                        cmd_idx += 1;
                        break;
                    }
                    _ => break,
                }
            }

            let entry_cwds = collect_cwds(&entry_states);
            let redirect_cwds = if closing_redirect_pre_states.is_empty() {
                entry_cwds.clone()
            } else {
                let mut combined = entry_states.clone();
                merge_states(&mut combined, closing_redirect_pre_states)?;
                collect_cwds(&combined)
            };

            // Vet every command/process substitution belonging to this segment against
            // all active candidate `(logical, physical)` cwds + `workflow_root`.
            for nested in &seg.nested_cmds {
                let _ = Self::vet_literal_shell_command_with_states(
                    nested,
                    &redirect_cwds,
                    workflow_root,
                    checker,
                    recursion_depth + 1,
                )?;
            }

            // Find command word index after leading VAR=val assignments and transparent wrappers.
            loop {
                while cmd_idx < seg.words.len() && is_env_assignment(&seg.words[cmd_idx].text) {
                    vet_env_assignment_all(&seg.words[cmd_idx], &entry_cwds)?;
                    cmd_idx += 1;
                }
                if cmd_idx >= seg.words.len() {
                    break;
                }
                let base_name = std::path::Path::new(&seg.words[cmd_idx].text)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&seg.words[cmd_idx].text);
                if !seg.words[cmd_idx].has_dynamic_expansion()
                    && !Self::chars_have_unquoted_brace_or_glob(&seg.words[cmd_idx].chars)
                    && is_transparent_wrapper(base_name)
                {
                    if base_name == "command" {
                        let has_query_flag = seg.words[cmd_idx + 1..]
                            .iter()
                            .take_while(|w| {
                                w.text != "--" && w.text.starts_with('-') && w.text.len() > 1
                            })
                            .any(|w| w.text[1..].contains('v') || w.text[1..].contains('V'));
                        if has_query_flag {
                            break;
                        }
                    }
                    if matches!(base_name, "env" | "nice" | "nohup" | "stdbuf" | "exec") {
                        saw_external_wrapper = true;
                    } else if base_name == "time" {
                        saw_ambiguous_wrapper = true;
                    }
                    vet_word_expansion(
                        &seg.words[cmd_idx],
                        "executable",
                        WholeWordExpansionPolicy::Disallowed,
                        &entry_cwds,
                    )?;
                    vet_candidates_all(
                        &seg.words[cmd_idx],
                        true,
                        "executable",
                        &entry_cwds,
                        PathPolicyMode::None,
                    )?;
                    cmd_idx += 1;
                    while cmd_idx < seg.words.len() {
                        let w = &seg.words[cmd_idx];
                        if !w.has_dynamic_expansion()
                            && !Self::chars_have_unquoted_brace_or_glob(&w.chars)
                            && w.text == "--"
                        {
                            cmd_idx += 1;
                            break;
                        }
                        if w.text.starts_with('-') {
                            if base_name == "env"
                                && (w.text == "-C"
                                    || w.text.starts_with("-C")
                                    || w.text == "--chdir"
                                    || w.text.starts_with("--chdir="))
                            {
                                anyhow::bail!(
                                    "Workflow shell env chdir option '{}' is refused for private discovery safety",
                                    w.display()
                                );
                            }
                            vet_word_expansion(
                                w,
                                "operand",
                                WholeWordExpansionPolicy::Disallowed,
                                &entry_cwds,
                            )?;
                            vet_flag_all(w, &entry_cwds)?;
                            cmd_idx += 1;
                            continue;
                        }
                        if is_env_assignment(&w.text) {
                            vet_env_assignment_all(w, &entry_cwds)?;
                            cmd_idx += 1;
                            continue;
                        }
                        break;
                    }
                } else {
                    break;
                }
            }

            let verb_basename = seg
                .words
                .get(cmd_idx)
                .map(|w| {
                    std::path::Path::new(&w.text)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&w.text)
                        .to_ascii_lowercase()
                })
                .unwrap_or_default();

            let test_slot_policies: Vec<WholeWordExpansionPolicy> =
                if matches!(verb_basename.as_str(), "test" | "[" | "[[") {
                    let total = seg.words.len();
                    let mut policies = vec![WholeWordExpansionPolicy::Disallowed; total];
                    let expr_range = if verb_basename == "[" {
                        if total >= cmd_idx + 2 {
                            let last = &seg.words[total - 1];
                            (!last.has_dynamic_expansion() && last.text == "]")
                                .then_some((cmd_idx + 1)..(total - 1))
                        } else {
                            None
                        }
                    } else if verb_basename == "[[" {
                        if total >= cmd_idx + 2 {
                            let last = &seg.words[total - 1];
                            (!last.has_dynamic_expansion() && last.text == "]]")
                                .then_some((cmd_idx + 1)..(total - 1))
                        } else {
                            None
                        }
                    } else {
                        Some((cmd_idx + 1)..total)
                    };

                    if let Some(range) = expr_range {
                        let expr = &seg.words[range.clone()];
                        let classify_binary_op =
                            |op_word: &ShellWord| -> Option<WholeWordExpansionPolicy> {
                                if op_word.has_dynamic_expansion()
                                    || Self::chars_have_unquoted_brace_or_glob(&op_word.chars)
                                {
                                    return None;
                                }
                                match op_word.text.as_str() {
                                    "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
                                        Some(WholeWordExpansionPolicy::AllowedNumericTestSlot)
                                    }
                                    "=" | "==" | "!=" => {
                                        Some(WholeWordExpansionPolicy::AllowedNonNumeric)
                                    }
                                    _ => None,
                                }
                            };

                        if expr.len() == 3 {
                            if let Some(op_policy) = classify_binary_op(&expr[1]) {
                                policies[range.start] = op_policy;
                                policies[range.start + 2] = op_policy;
                            }
                        } else if expr.len() == 4 {
                            let bang = &expr[0];
                            if !bang.has_dynamic_expansion()
                                && !Self::chars_have_unquoted_brace_or_glob(&bang.chars)
                                && bang.text == "!"
                            {
                                if let Some(op_policy) = classify_binary_op(&expr[2]) {
                                    policies[range.start + 1] = op_policy;
                                    policies[range.start + 3] = op_policy;
                                }
                            }
                        }
                    }
                    policies
                } else {
                    Vec::new()
                };

            for (w_idx, word) in seg.words.iter().enumerate().skip(cmd_idx) {
                let is_exec = w_idx == cmd_idx;
                let kind = if is_exec { "executable" } else { "operand" };
                let expansion_policy = if is_exec
                    || !is_non_file_value_verb(&verb_basename)
                    || (!word.has_dynamic_expansion() && word.text.starts_with('-'))
                {
                    WholeWordExpansionPolicy::Disallowed
                } else if verb_basename == "printf" {
                    if seg.words[cmd_idx + 1..w_idx]
                        .iter()
                        .any(|pw| pw.text == "-v")
                    {
                        WholeWordExpansionPolicy::Disallowed
                    } else {
                        WholeWordExpansionPolicy::AllowedNonNumeric
                    }
                } else if matches!(verb_basename.as_str(), "test" | "[" | "[[") {
                    test_slot_policies
                        .get(w_idx)
                        .copied()
                        .unwrap_or(WholeWordExpansionPolicy::Disallowed)
                } else {
                    WholeWordExpansionPolicy::AllowedNonNumeric
                };

                vet_word_expansion(word, kind, expansion_policy, &entry_cwds)?;

                if !is_exec && !word.has_dynamic_expansion() && word.text.starts_with('-') {
                    vet_flag_all(word, &entry_cwds)?;
                    continue;
                }

                let word_policy = if is_exec {
                    PathPolicyMode::None
                } else {
                    PathPolicyMode::OperandRead
                };
                vet_candidates_all(word, is_exec, kind, &entry_cwds, word_policy)?;
            }

            // Inspect nested `sh -c '...'` or `eval ...` payloads recursively.
            let mut eval_out_states: Option<Vec<ShellDirState>> = None;
            if is_shell_binary(&verb_basename) {
                let mut k = cmd_idx + 1;
                while k < seg.words.len() {
                    let tok = &seg.words[k].text;
                    let is_c_flag = tok == "-c"
                        || (tok.starts_with('-')
                            && !tok.starts_with("--")
                            && tok[1..].chars().all(|ch| ch.is_ascii_alphabetic())
                            && tok[1..].contains('c'));
                    if is_c_flag {
                        if let Some(script_word) = seg.words.get(k + 1) {
                            let _ = Self::vet_literal_shell_command_with_states(
                                &script_word.text,
                                &entry_cwds,
                                workflow_root,
                                checker,
                                recursion_depth + 1,
                            )?;
                        }
                        break;
                    }
                    k += 1;
                }
            } else if verb_basename == "eval" && cmd_idx + 1 < seg.words.len() {
                let joined = seg.words[cmd_idx + 1..]
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let post_eval = Self::vet_literal_shell_command_with_states(
                    &joined,
                    &entry_cwds,
                    workflow_root,
                    checker,
                    recursion_depth + 1,
                )?;
                if !seg_is_isolated && !saw_external_wrapper {
                    eval_out_states = Some(post_eval);
                }
            }

            // Vet redirection operands against all active candidate cwds, enforcing full
            // symlink private-discovery inspection AND read/write path policy on every redirect.
            for redir in &seg.redirects {
                match redir.kind {
                    RedirKind::DupIn | RedirKind::DupOut => {
                        if !redir.target.was_quoted
                            && !redir.target.has_dynamic_expansion()
                            && (redir.target.text == "-"
                                || redir.target.text.chars().all(|c| c.is_ascii_digit()))
                        {
                            continue;
                        }
                        vet_word_expansion(
                            &redir.target,
                            "redirection",
                            WholeWordExpansionPolicy::Disallowed,
                            &redirect_cwds,
                        )?;
                        let dup_mode = if redir.kind == RedirKind::DupOut {
                            PathPolicyMode::OutputRedirect
                        } else {
                            PathPolicyMode::InputRedirect
                        };
                        vet_candidates_all(
                            &redir.target,
                            false,
                            "redirection",
                            &redirect_cwds,
                            dup_mode,
                        )?;
                    }
                    RedirKind::Input => {
                        vet_word_expansion(
                            &redir.target,
                            "redirection",
                            WholeWordExpansionPolicy::Disallowed,
                            &redirect_cwds,
                        )?;
                        vet_candidates_all(
                            &redir.target,
                            false,
                            "redirection",
                            &redirect_cwds,
                            PathPolicyMode::InputRedirect,
                        )?;
                    }
                    RedirKind::Output => {
                        vet_word_expansion(
                            &redir.target,
                            "redirection",
                            WholeWordExpansionPolicy::Disallowed,
                            &redirect_cwds,
                        )?;
                        vet_candidates_all(
                            &redir.target,
                            false,
                            "redirection",
                            &redirect_cwds,
                            PathPolicyMode::OutputRedirect,
                        )?;
                    }
                    RedirKind::ReadWrite => {
                        vet_word_expansion(
                            &redir.target,
                            "redirection",
                            WholeWordExpansionPolicy::Disallowed,
                            &redirect_cwds,
                        )?;
                        vet_candidates_all(
                            &redir.target,
                            false,
                            "redirection",
                            &redirect_cwds,
                            PathPolicyMode::ReadWriteRedirect,
                        )?;
                    }
                    RedirKind::HereString => {
                        vet_word_expansion(
                            &redir.target,
                            "redirection",
                            WholeWordExpansionPolicy::Disallowed,
                            &redirect_cwds,
                        )?;
                    }
                    RedirKind::HereDoc { .. } => {}
                }
            }

            // Vet heredoc bodies (recursively as shell if piped to a shell binary, and always for private-discovery fragments).
            for body in &seg.heredoc_bodies {
                if is_shell_binary(&verb_basename) {
                    let _ = Self::vet_literal_shell_command_with_states(
                        body,
                        &redirect_cwds,
                        workflow_root,
                        checker,
                        recursion_depth + 1,
                    )?;
                } else {
                    Self::reject_private_discovery_in_token_fragments(
                        body,
                        "heredoc",
                        "<heredoc>",
                    )?;
                }
            }

            // Record mid-block `break` / `return` exits so early exits before a trailing
            // `cd ..` remain in the candidate cwd set after `done` / `}`.
            match (!seg_is_isolated).then_some(verb_basename.as_str()) {
                Some("break") => {
                    if let Some(CompoundFrame::Loop { break_states, .. }) = compound_stack
                        .iter_mut()
                        .rev()
                        .find(|f| matches!(f, CompoundFrame::Loop { .. }))
                    {
                        merge_states(break_states, entry_states.iter().cloned())?;
                    }
                }
                Some("return") => {
                    if let Some(CompoundFrame::FuncBrace { return_states, .. }) = compound_stack
                        .iter_mut()
                        .rev()
                        .find(|f| matches!(f, CompoundFrame::FuncBrace { .. }))
                    {
                        merge_states(return_states, entry_states.iter().cloned())?;
                    }
                }
                _ => {}
            }

            // Validate and track `cd` / `pushd` / `popd` with logical (`-L`) vs physical (`-P`)
            // PWD resolution, fail-closed stack-index rejection (`+N`/`-N`), and full short-circuit /
            // branching / function-body candidate state sets.
            let mut seg_zero: Vec<ShellDirState> = Vec::new();
            let seg_nonzero: Vec<ShellDirState>;

            if matches!(verb_basename.as_str(), "cd" | "pushd" | "popd") {
                for arg in seg.words.iter().skip(cmd_idx + 1) {
                    if arg.has_dynamic_expansion() {
                        anyhow::bail!(
                            "Workflow shell working_dir '{}' uses dynamic shell expansion (refused for private discovery safety)",
                            arg.display()
                        );
                    }
                    if Self::chars_have_unquoted_brace_or_glob(&arg.chars) {
                        anyhow::bail!(
                            "Workflow shell working_dir '{}' uses unquoted brace or globbing characters (refused for private discovery safety)",
                            arg.display()
                        );
                    }
                }

                let mut flags_done = false;
                let mut physical_mode = false;
                let mut has_no_move_flag = false;
                let mut positional: Vec<&ShellWord> = Vec::new();

                for arg in seg.words.iter().skip(cmd_idx + 1) {
                    if !flags_done && arg.text == "--" {
                        flags_done = true;
                        continue;
                    }
                    if matches!(verb_basename.as_str(), "pushd" | "popd")
                        && matches!(arg.text.as_bytes().first(), Some(b'+' | b'-'))
                        && arg.text.len() > 1
                        && arg.text[1..].chars().all(|c| c.is_ascii_digit())
                    {
                        anyhow::bail!(
                            "Workflow shell {} stack-index argument '{}' is refused for private discovery safety",
                            verb_basename,
                            arg.display()
                        );
                    }
                    if !flags_done && arg.text.starts_with('-') && arg.text.len() > 1 {
                        if verb_basename == "cd" {
                            for ch in arg.text[1..].chars() {
                                match ch {
                                    'L' => physical_mode = false,
                                    'P' => physical_mode = true,
                                    'e' | '@' => {}
                                    _ => {
                                        anyhow::bail!(
                                            "Workflow shell cd option '{}' is unsupported (refused for private discovery safety)",
                                            arg.display()
                                        );
                                    }
                                }
                            }
                            continue;
                        }
                        if matches!(verb_basename.as_str(), "pushd" | "popd")
                            && arg.text[1..].chars().all(|c| c == 'n')
                        {
                            has_no_move_flag = true;
                            continue;
                        }
                        anyhow::bail!(
                            "Workflow shell {} option '{}' is unsupported (refused for private discovery safety)",
                            verb_basename,
                            arg.display()
                        );
                    }
                    positional.push(arg);
                }

                if verb_basename == "popd" && !positional.is_empty() {
                    anyhow::bail!(
                        "Workflow shell popd argument '{}' is unsupported (refused for private discovery safety)",
                        positional[0].display()
                    );
                }
                if positional.len() > 1 {
                    anyhow::bail!(
                        "Workflow shell {} with multiple operands is unsupported (refused for private discovery safety)",
                        verb_basename
                    );
                }

                let target_arg = positional.first().copied();
                let mut moved_states: Vec<ShellDirState> = Vec::new();
                let mut fallible_states: Vec<ShellDirState> = Vec::new();

                for st in &entry_states {
                    let cur_dir = st.cwd();
                    let env = ShellVetEnv {
                        logical_cwd: &cur_dir.logical,
                        physical_cwd: &cur_dir.physical,
                        workflow_root,
                        checker,
                    };
                    match (verb_basename.as_str(), target_arg) {
                        ("cd", Some(arg)) if arg.text == "-" => {
                            if let Some(prev) = &st.oldpwd {
                                let next_dir = if physical_mode {
                                    TrackedDir {
                                        logical: prev.physical.clone(),
                                        physical: prev.physical.clone(),
                                    }
                                } else {
                                    prev.clone()
                                };
                                Self::reject_private_discovery_components(
                                    &next_dir.logical,
                                    "working_dir",
                                    arg.display(),
                                )?;
                                Self::reject_private_discovery_components(
                                    &next_dir.physical,
                                    "working_dir",
                                    arg.display(),
                                )?;
                                checker.check_path(&next_dir.logical.to_string_lossy())?;
                                checker.check_path(&next_dir.physical.to_string_lossy())?;
                                let mut next_st = st.clone();
                                next_st.oldpwd = Some(cur_dir.clone());
                                next_st.dirstack[0] = next_dir;
                                merge_states(&mut moved_states, [next_st])?;
                            } else {
                                merge_states(&mut fallible_states, [st.clone()])?;
                            }
                        }
                        ("cd", None) => {
                            let (resolved, certain) = Self::resolve_and_vet_cd_target(
                                &env,
                                "~",
                                true,
                                "~",
                                physical_mode,
                            )?;
                            if let Some(next_dir) = resolved {
                                let mut next_st = st.clone();
                                next_st.oldpwd = Some(cur_dir.clone());
                                next_st.dirstack[0] = next_dir;
                                merge_states(&mut moved_states, [next_st])?;
                                if !certain {
                                    merge_states(&mut fallible_states, [st.clone()])?;
                                }
                            } else {
                                merge_states(&mut fallible_states, [st.clone()])?;
                            }
                        }
                        ("cd" | "pushd", Some(arg)) => {
                            if arg.text.is_empty() {
                                merge_states(&mut moved_states, [st.clone()])?;
                                merge_states(&mut fallible_states, [st.clone()])?;
                            } else {
                                let (resolved, certain) = Self::resolve_and_vet_cd_target(
                                    &env,
                                    &arg.text,
                                    arg.has_unquoted_leading_tilde(),
                                    arg.display(),
                                    physical_mode,
                                )?;
                                if let Some(next_dir) = resolved {
                                    let mut next_st = st.clone();
                                    if verb_basename == "pushd" {
                                        if has_no_move_flag {
                                            next_st.dirstack.insert(1, next_dir);
                                        } else {
                                            next_st.oldpwd = Some(cur_dir.clone());
                                            next_st.dirstack.insert(0, next_dir);
                                        }
                                    } else {
                                        next_st.oldpwd = Some(cur_dir.clone());
                                        next_st.dirstack[0] = next_dir;
                                    }
                                    merge_states(&mut moved_states, [next_st])?;
                                    if !certain {
                                        merge_states(&mut fallible_states, [st.clone()])?;
                                    }
                                } else {
                                    merge_states(&mut fallible_states, [st.clone()])?;
                                }
                            }
                        }
                        ("pushd", None) => {
                            if st.dirstack.len() >= 2 {
                                let mut next_st = st.clone();
                                if !has_no_move_flag {
                                    next_st.oldpwd = Some(cur_dir.clone());
                                    next_st.dirstack.swap(0, 1);
                                }
                                merge_states(&mut moved_states, [next_st])?;
                            } else {
                                merge_states(&mut fallible_states, [st.clone()])?;
                            }
                        }
                        ("popd", None) if st.dirstack.len() >= 2 => {
                            let mut next_st = st.clone();
                            if has_no_move_flag {
                                next_st.dirstack.remove(1);
                            } else {
                                let prev = next_st.dirstack.remove(0);
                                next_st.oldpwd = Some(prev);
                            }
                            merge_states(&mut moved_states, [next_st])?;
                        }
                        _ => {
                            merge_states(&mut fallible_states, [st.clone()])?;
                        }
                    }
                }

                if seg_is_isolated || saw_external_wrapper {
                    seg_zero = entry_states.clone();
                    seg_nonzero = entry_states.clone();
                } else if saw_ambiguous_wrapper || pending_func_body {
                    merge_states(&mut seg_zero, entry_states.iter().cloned())?;
                    merge_states(&mut seg_zero, moved_states)?;
                    seg_nonzero = seg_zero.clone();
                } else if seg_has_bang {
                    seg_zero = fallible_states;
                    seg_nonzero = moved_states;
                } else {
                    seg_zero = moved_states;
                    seg_nonzero = fallible_states;
                }
            } else if let Some(post_eval) = eval_out_states {
                merge_states(&mut seg_zero, entry_states.iter().cloned())?;
                merge_states(&mut seg_zero, post_eval)?;
                seg_nonzero = seg_zero.clone();
            } else {
                seg_zero = entry_states.clone();
                seg_nonzero = entry_states.clone();
            }

            apply_term_op(
                seg.term_op,
                seg_zero,
                seg_nonzero,
                &mut entry_states,
                &mut acc_zero,
                &mut acc_nonzero,
                &mut compound_stack,
            )?;
        }

        union_all(&entry_states, &acc_zero, &acc_nonzero)
    }

    fn has_unquoted_shell_control(cmd: &str) -> bool {
        let mut in_single = false;
        let mut in_double = false;
        let mut escaped = false;
        let bytes = cmd.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if escaped {
                escaped = false;
                i += 1;
                continue;
            }
            if b == b'\\' && !in_single {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                    continue;
                }
                escaped = true;
                i += 1;
                continue;
            }
            match b {
                b'\'' if !in_double => in_single = !in_single,
                b'"' if !in_single => in_double = !in_double,
                b'`' if !in_single => return true,
                b'$' if !in_single => {
                    let next = Self::skip_backslash_lf(bytes, i + 1);
                    if next < bytes.len() && bytes[next] == b'(' {
                        return true;
                    }
                }
                b';' | b'|' | b'&' | b'>' | b'<' | b'\n' | b'\r' | b'(' | b')'
                    if !in_single && !in_double =>
                {
                    return true;
                }
                _ => {}
            }
            i += 1;
        }
        false
    }

    /// Execute a single step with optional workflow context for nested step execution
    async fn execute_step_with_workflow(
        &self,
        step_type: &StepType,
        context: &mut WorkflowContext,
        workflow_steps: Option<&[WorkflowStep]>,
        current_step_meta: Option<&WorkflowStep>,
    ) -> Result<VarValue> {
        match step_type {
            StepType::SetVar { name, value } => {
                let resolved = context.substitute(value);
                context.set_var(name, resolved.clone());
                Ok(VarValue::String(resolved))
            }

            StepType::Log { message, level } => {
                let resolved = context.substitute(message);
                context.log(*level, &resolved, None);
                Ok(VarValue::String(resolved))
            }

            StepType::Condition {
                condition,
                then_steps,
                else_steps,
            } => {
                // Mark ALL branch steps as control-flow-managed BEFORE execution
                // This prevents unselected branch steps from running in top-level pass
                for step_id in then_steps {
                    context.control_flow_managed_steps.insert(step_id.clone());
                }
                if let Some(else_ids) = else_steps {
                    for step_id in else_ids {
                        context.control_flow_managed_steps.insert(step_id.clone());
                    }
                }

                let result = context.evaluate_condition(condition);
                let step_ids = if result {
                    then_steps.clone()
                } else {
                    else_steps.clone().unwrap_or_default()
                };

                // Execute the selected branch steps if workflow context is available
                if let Some(steps) = workflow_steps {
                    // Build set of all step IDs for dependency validation
                    let all_step_ids: std::collections::HashSet<String> =
                        steps.iter().map(|s| s.id.clone()).collect();

                    let mut results = Vec::new();
                    for step_id in &step_ids {
                        // Check for recursion safety
                        context
                            .can_recurse(step_id)
                            .map_err(|e| anyhow!("Recursion error in condition: {}", e))?;

                        if let Some(step) = steps.iter().find(|s| &s.id == step_id) {
                            // Check dependencies before execution (with known step validation)
                            // Condition branches are not iteration-aware, pass None
                            if let Err(dep_err) =
                                context.check_dependencies(step, &all_step_ids, None)
                            {
                                // Definition errors (unknown deps) are always fatal
                                if dep_err.is_definition_error() {
                                    return Err(anyhow!(
                                        "Step '{}' has invalid dependency: {}",
                                        step_id,
                                        dep_err
                                    ));
                                }

                                // For required steps, all dependency errors are hard failures.
                                // Record Failed in step_results first so an outer optional
                                // condition cannot hide a required child failure.
                                if step.required {
                                    context.step_results.insert(
                                        step_id.clone(),
                                        StepResult {
                                            step_id: step_id.clone(),
                                            status: StepStatus::Failed,
                                            output: None,
                                            error: Some(format!(
                                                "Unsatisfied dependency: {dep_err}"
                                            )),
                                            duration_ms: 0,
                                            retry_count: 0,
                                        },
                                    );
                                    return Err(anyhow!(
                                        "Required step '{}' has unsatisfied dependency: {}",
                                        step_id,
                                        dep_err
                                    ));
                                }

                                // Optional step with runtime dep failure - skip
                                context.log(
                                    LogLevel::Warn,
                                    format!(
                                        "Skipping optional step {} in condition branch: {}",
                                        step_id, dep_err
                                    ),
                                    Some(step_id.clone()),
                                );
                                context.step_results.insert(
                                    step_id.clone(),
                                    StepResult {
                                        step_id: step_id.clone(),
                                        status: StepStatus::Skipped,
                                        output: None,
                                        error: Some(dep_err.to_string()),
                                        duration_ms: 0,
                                        retry_count: 0,
                                    },
                                );
                                continue;
                            }

                            context.stop_if_over_budget(|| {
                                format!("condition branch step '{step_id}'")
                            })?;

                            context.log(
                                LogLevel::Info,
                                format!(
                                    "Condition branch executing step: {} (condition={}, depth={})",
                                    step_id, result, context.recursion_depth
                                ),
                                Some(step_id.clone()),
                            );

                            // Track recursion
                            context.enter_step(step_id);

                            // Execute through full step runner to get retry/timeout/step_results
                            let step_result =
                                Box::pin(self.execute_step_with_retry(step, context, steps)).await;

                            context.exit_step();

                            // Write to step_results for dependency resolution
                            context
                                .step_results
                                .insert(step_id.clone(), step_result.clone());

                            if step_result.status == StepStatus::Completed {
                                let out_val = step_result.output.unwrap_or(VarValue::Null);
                                context.set_var(step_id, out_val.clone());
                                results.push(out_val);
                            } else if step.required {
                                return Err(anyhow!(
                                    "Required step '{}' failed in condition branch: {}",
                                    step_id,
                                    step_result.error.unwrap_or_default()
                                ));
                            }
                        } else {
                            return Err(anyhow!("Condition references unknown step: {}", step_id));
                        }
                    }
                    // Return last result or null if no steps
                    Ok(results.pop().unwrap_or(VarValue::Null))
                } else {
                    // No workflow context - return step IDs for inspection/dry-run
                    Ok(VarValue::List(
                        step_ids.into_iter().map(VarValue::String).collect(),
                    ))
                }
            }

            StepType::Input {
                prompt,
                variable,
                default,
            } => {
                // In non-interactive mode, use default or fail
                if let Some(ref default_val) = default {
                    context.set_var(variable, default_val.clone());
                    Ok(VarValue::String(default_val.clone()))
                } else {
                    Err(anyhow!(
                        "Interactive input required for '{}' but not available: {}",
                        variable,
                        prompt
                    ))
                }
            }

            StepType::Shell {
                command,
                working_dir,
            } => {
                let dir = working_dir
                    .as_ref()
                    .map(|d| context.substitute(d))
                    .unwrap_or_else(|| context.working_dir.to_string_lossy().to_string());

                // Validate working_dir is within the project scope (fail closed if canonicalize
                // fails or if the directory crosses onto another filesystem device/mount).
                let dir_path = std::path::Path::new(&dir);
                if dir_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    anyhow::bail!(
                        "Workflow working_dir '{}' is outside project scope '{}'",
                        dir,
                        context.working_dir.display()
                    );
                }
                Self::reject_private_discovery_components(dir_path, "working_dir", &dir)?;
                Self::reject_private_discovery_components(
                    &context.working_dir,
                    "project scope",
                    &context.working_dir.to_string_lossy(),
                )?;
                let resolved_dir = if dir_path.is_absolute() {
                    dir_path.to_path_buf()
                } else {
                    context.working_dir.join(dir_path)
                };
                Self::reject_private_discovery_components(&resolved_dir, "working_dir", &dir)?;
                let canonical_scope = context.working_dir.canonicalize().map_err(|e| {
                    anyhow!(
                        "Workflow project scope '{}' cannot be canonicalized (working_dir '{}' rejected as outside project scope): {}",
                        context.working_dir.display(),
                        dir,
                        e
                    )
                })?;
                let canonical_dir = resolved_dir.canonicalize().map_err(|e| {
                    anyhow!(
                        "Workflow working_dir '{}' cannot be canonicalized (outside project scope '{}'): {}",
                        dir,
                        context.working_dir.display(),
                        e
                    )
                })?;
                if !canonical_dir.starts_with(&canonical_scope) {
                    anyhow::bail!(
                        "Workflow working_dir '{}' is outside project scope '{}'",
                        dir,
                        context.working_dir.display()
                    );
                }
                Self::reject_private_discovery_components(
                    &canonical_scope,
                    "project scope",
                    &context.working_dir.to_string_lossy(),
                )?;
                Self::reject_private_discovery_components(&canonical_dir, "working_dir", &dir)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    let scope_dev = std::fs::File::open(&canonical_scope)
                        .and_then(|f| f.metadata())
                        .map_err(|e| {
                            anyhow!(
                                "Cannot stat project scope '{}': {}",
                                canonical_scope.display(),
                                e
                            )
                        })?
                        .dev();
                    let dir_dev = std::fs::File::open(&canonical_dir)
                        .and_then(|f| f.metadata())
                        .map_err(|e| {
                            anyhow!(
                                "Cannot stat workflow working_dir '{}': {}",
                                canonical_dir.display(),
                                e
                            )
                        })?
                        .dev();
                    if dir_dev != scope_dev {
                        anyhow::bail!(
                            "Workflow working_dir '{}' crossed onto another device/mount (outside project scope '{}')",
                            dir,
                            context.working_dir.display()
                        );
                    }
                }

                let step_safety_checker = crate::safety::SafetyChecker::with_working_dir(
                    &self.safety_config,
                    canonical_scope.clone(),
                );
                let canonical_dir_str = canonical_dir.to_string_lossy();

                const WORKFLOW_SHELL_TIMEOUT_SECS: u64 = 300;
                let shell_timeout = context
                    .active_step_timeout
                    .unwrap_or(Duration::from_secs(WORKFLOW_SHELL_TIMEOUT_SECS));

                // When the step's `command` is a standalone variable placeholder (e.g.
                // `command: "${verification_command}"`), execute it as parsed argv directly
                // without `sh -c` so multi-word commands run instead of exiting 127.
                let (display_cmd, output) = if let Some(var_name) =
                    Self::standalone_var_name(command)
                {
                    let raw_operator_cmd = context
                        .variables
                        .get(var_name)
                        .and_then(|v| v.as_string())
                        .unwrap_or_default();

                    if self.dry_run {
                        let preview = if raw_operator_cmd.is_empty() {
                            command.clone()
                        } else {
                            raw_operator_cmd
                        };
                        context.log(
                            LogLevel::Info,
                            format!("[DRY-RUN] Would execute: {} in {}", preview, dir),
                            None,
                        );
                        return Ok(VarValue::String(format!("(dry-run) {}", preview)));
                    }

                    if raw_operator_cmd.trim().is_empty() {
                        anyhow::bail!("Operator command variable '{}' is empty or unset", var_name);
                    }

                    step_safety_checker.check_shell_command_in(
                        &raw_operator_cmd,
                        Some(canonical_dir_str.as_ref()),
                    )?;
                    if Self::has_unquoted_shell_control(&raw_operator_cmd) {
                        anyhow::bail!(
                            "Operator command in '${{{}}}' contains shell control operators or command substitutions; pass a single command and arguments",
                            var_name
                        );
                    }
                    let argv = shlex::split(&raw_operator_cmd).ok_or_else(|| {
                        anyhow!(
                            "Operator command in '${{{}}}' has unmatched quotes: {}",
                            var_name,
                            raw_operator_cmd
                        )
                    })?;
                    if argv.is_empty() {
                        anyhow::bail!("Operator command in '${{{}}}' is empty", var_name);
                    }
                    Self::vet_direct_argv_tokens(&argv, &canonical_dir, &step_safety_checker)?;

                    context.log(
                        LogLevel::Info,
                        format!("Executing argv: {:?} in {}", argv, dir),
                        None,
                    );

                    let mut direct_cmd = Command::new(&argv[0]);
                    crate::safety::process_env::sanitize_command_env(&mut direct_cmd);
                    crate::safety::git_exec::apply_shell_git_env(&mut direct_cmd, &canonical_dir);
                    let cmd_future = direct_cmd
                        .args(&argv[1..])
                        .current_dir(&canonical_dir)
                        .kill_on_drop(true)
                        .output_grouped();

                    let out = tokio::time::timeout(shell_timeout, cmd_future)
                        .await
                        .map_err(|_| {
                            anyhow!(
                                "Command '{}' timed out after {}s",
                                raw_operator_cmd,
                                shell_timeout.as_secs()
                            )
                        })?
                        .map_err(|e| {
                            anyhow!("Failed to execute command '{}': {}", raw_operator_cmd, e)
                        })?;
                    (raw_operator_cmd, out)
                } else {
                    let resolved_cmd = context.try_substitute_shell_safe(command)?;

                    if self.dry_run {
                        context.log(
                            LogLevel::Info,
                            format!("[DRY-RUN] Would execute: {} in {}", resolved_cmd, dir),
                            None,
                        );
                        return Ok(VarValue::String(format!("(dry-run) {}", resolved_cmd)));
                    }

                    // Safety check before execution against the exact directory `current_dir` uses
                    step_safety_checker
                        .check_shell_command_in(&resolved_cmd, Some(canonical_dir_str.as_ref()))?;
                    Self::vet_literal_shell_command(
                        &resolved_cmd,
                        &canonical_dir,
                        &step_safety_checker,
                    )?;

                    // Execute shell command for real
                    context.log(
                        LogLevel::Info,
                        format!("Executing: {} in {}", resolved_cmd, dir),
                        None,
                    );

                    let (shell, flag) = crate::tools::shell_exec::default_shell();
                    let mut shell_cmd = Command::new(shell);
                    crate::safety::process_env::sanitize_command_env(&mut shell_cmd);
                    crate::safety::git_exec::apply_shell_git_env(&mut shell_cmd, &canonical_dir);
                    let shell_future = shell_cmd
                        .arg(flag)
                        .arg(&resolved_cmd)
                        .current_dir(&canonical_dir)
                        .kill_on_drop(true)
                        .output_grouped();

                    let out = tokio::time::timeout(shell_timeout, shell_future)
                        .await
                        .map_err(|_| {
                            anyhow!(
                                "Command '{}' timed out after {}s",
                                resolved_cmd,
                                shell_timeout.as_secs()
                            )
                        })?
                        .map_err(|e| anyhow!("Failed to execute command: {}", e))?;
                    (resolved_cmd, out)
                };

                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();

                if !output.status.success() {
                    let code = output.status.code().unwrap_or(-1);
                    context.log(
                        LogLevel::Error,
                        format!("Command failed (exit {}): {}", code, stderr),
                        None,
                    );
                    return Err(anyhow!(
                        "Command '{}' failed with exit code {}: {}",
                        display_cmd,
                        code,
                        stderr.trim()
                    ));
                }

                context.log(
                    LogLevel::Info,
                    format!("Command output: {}", stdout.trim()),
                    None,
                );
                Ok(VarValue::String(stdout))
            }

            StepType::Tool { name, args } => {
                let resolved_args: HashMap<String, String> = args
                    .iter()
                    .map(|(k, v)| (k.clone(), context.substitute(v)))
                    .collect();

                if self.dry_run {
                    context.log(
                        LogLevel::Info,
                        format!(
                            "[DRY-RUN] Would call tool: {} with {:?}",
                            name, resolved_args
                        ),
                        None,
                    );
                    return Ok(VarValue::String(format!("(dry-run) tool: {}", name)));
                }

                // Execute tool via handler
                if let Some(ref handler) = self.tool_handler {
                    context.log(
                        LogLevel::Info,
                        format!("Calling tool: {} with {:?}", name, resolved_args),
                        None,
                    );
                    let result = handler(name, &resolved_args).await?;
                    Ok(VarValue::String(result))
                } else {
                    Err(anyhow!(
                        "Tool step '{}' requires a tool_handler - use with_tool_handler() to configure",
                        name
                    ))
                }
            }

            StepType::Llm {
                prompt,
                context: ctx_vars,
                tools,
                max_tokens,
                temperature,
                system_prompt,
                model,
            } => {
                let resolved_prompt = context.substitute(prompt);
                let resolved_context: Vec<String> =
                    ctx_vars.iter().map(|c| context.substitute(c)).collect();
                let resolved_system_prompt =
                    system_prompt.as_deref().map(|s| context.substitute(s));

                if self.dry_run {
                    context.log(
                        LogLevel::Info,
                        format!(
                            "[DRY-RUN] Would prompt LLM: {} with context: {:?}",
                            resolved_prompt, resolved_context
                        ),
                        None,
                    );
                    return Ok(VarValue::String(format!(
                        "(dry-run) llm: {}",
                        resolved_prompt
                    )));
                }

                // Execute LLM call via handler
                if let Some(ref handler) = self.llm_handler {
                    context.log(
                        LogLevel::Info,
                        format!("Prompting LLM: {}", resolved_prompt),
                        None,
                    );
                    let runtime_ctx = WorkflowStepRuntimeContext {
                        workflow_name: context.workflow_name.clone(),
                        step_id: current_step_meta
                            .map(|meta| meta.id.clone())
                            .unwrap_or_default(),
                        variables: context.variables.clone(),
                        tools: tools.clone(),
                        max_tokens: *max_tokens,
                        temperature: *temperature,
                        system_prompt: resolved_system_prompt,
                        model: model.clone(),
                        late_llm_settlements: std::sync::Arc::clone(&context.late_llm_settlements),
                    };
                    let handler = Arc::clone(handler);
                    let llm_start = Instant::now();
                    let result = CURRENT_WORKFLOW_STEP
                        .scope(runtime_ctx, async move {
                            handler(&resolved_prompt, &resolved_context).await
                        })
                        .await?;
                    context.record_llm_call(&result, llm_start.elapsed().as_millis() as u64);
                    Ok(VarValue::String(result.content))
                } else {
                    Err(anyhow!(
                        "LLM step requires an llm_handler - use with_llm_handler() to configure"
                    ))
                }
            }

            StepType::Loop {
                variable,
                items,
                do_steps,
            } => {
                // Mark ALL loop steps as control-flow-managed BEFORE execution
                for step_id in do_steps {
                    context.control_flow_managed_steps.insert(step_id.clone());
                }

                let item_list: Vec<VarValue> =
                    if let Some(var_name) = Self::standalone_var_name(items) {
                        match context.variables.get(var_name) {
                            Some(VarValue::List(list)) => list.clone(),
                            Some(VarValue::Null) => Vec::new(),
                            _ => {
                                let items_value = context.substitute(items);
                                if items_value.trim().is_empty() {
                                    Vec::new()
                                } else {
                                    items_value
                                        .split(',')
                                        .map(|s| VarValue::String(s.trim().to_string()))
                                        .collect()
                                }
                            }
                        }
                    } else {
                        let items_value = context.substitute(items);
                        if items_value.trim().is_empty() {
                            Vec::new()
                        } else {
                            items_value
                                .split(',')
                                .map(|s| VarValue::String(s.trim().to_string()))
                                .collect()
                        }
                    };
                let iteration_count = item_list.len();
                if iteration_count > MAX_LOOP_ITEMS {
                    return Err(WorkflowLimitError::LoopTooManyItems {
                        variable: variable.clone(),
                        items: iteration_count,
                        limit: MAX_LOOP_ITEMS,
                    }
                    .into());
                }

                context.log(
                    LogLevel::Info,
                    format!(
                        "Loop starting: {} iterations over '{}'",
                        iteration_count, variable
                    ),
                    None,
                );

                let mut last_result = VarValue::Null;
                // Track per-step aggregated results: (completed_count, failed_count, skipped_count)
                let mut step_aggregates: HashMap<String, (u32, u32, u32)> = HashMap::new();

                for (idx, item) in item_list.into_iter().enumerate() {
                    // Abort the whole loop (even when its body steps are
                    // optional) once the run's step budget is spent, so a
                    // nested loop cannot keep spinning through cheap failures.
                    if context.step_executions_exhausted() {
                        return Err(WorkflowLimitError::StepExecutionLimit {
                            limit: MAX_STEP_EXECUTIONS,
                        }
                        .into());
                    }
                    let item_display = item.as_template_string();
                    context.set_var(variable, item);
                    context.log(
                        LogLevel::Debug,
                        format!(
                            "Loop iteration {}/{}: {} = {}",
                            idx + 1,
                            iteration_count,
                            variable,
                            item_display
                        ),
                        None,
                    );

                    // Execute do_steps if workflow context is available
                    if let Some(steps) = workflow_steps {
                        // Build set of all step IDs for dependency validation
                        let all_step_ids: std::collections::HashSet<String> =
                            steps.iter().map(|s| s.id.clone()).collect();

                        for step_id in do_steps {
                            // Check for recursion safety
                            context
                                .can_recurse(step_id)
                                .map_err(|e| anyhow!("Recursion error in loop: {}", e))?;

                            if let Some(step) = steps.iter().find(|s| &s.id == step_id) {
                                // Check dependencies with iteration-aware lookup (dep@idx first, then global dep)
                                if let Err(dep_err) =
                                    context.check_dependencies(step, &all_step_ids, Some(idx))
                                {
                                    // Definition errors (unknown deps) are always fatal
                                    if dep_err.is_definition_error() {
                                        return Err(anyhow!(
                                            "Step '{}' has invalid dependency: {}",
                                            step_id,
                                            dep_err
                                        ));
                                    }

                                    // For required steps, all dependency errors are hard failures.
                                    // Record Failed in step_results before bailing so an outer
                                    // optional loop cannot hide a required child failure.
                                    if step.required {
                                        let iter_key = format!("{}@{}", step_id, idx);
                                        let fail_res = StepResult {
                                            step_id: step_id.clone(),
                                            status: StepStatus::Failed,
                                            output: None,
                                            error: Some(format!(
                                                "Unsatisfied dependency: {dep_err}"
                                            )),
                                            duration_ms: 0,
                                            retry_count: 0,
                                        };
                                        context.step_results.insert(iter_key, fail_res.clone());
                                        context.step_results.insert(step_id.clone(), fail_res);
                                        return Err(anyhow!(
                                            "Required step '{}' has unsatisfied dependency in loop iteration {}: {}",
                                            step_id, idx + 1, dep_err
                                        ));
                                    }

                                    // Optional step with runtime dep failure - skip
                                    context.log(
                                        LogLevel::Warn,
                                        format!(
                                            "Skipping optional step {} in loop iteration {}: {}",
                                            step_id,
                                            idx + 1,
                                            dep_err
                                        ),
                                        Some(step_id.clone()),
                                    );
                                    // Store per-iteration result
                                    let iter_key = format!("{}@{}", step_id, idx);
                                    context.step_results.insert(
                                        iter_key,
                                        StepResult {
                                            step_id: step_id.clone(),
                                            status: StepStatus::Skipped,
                                            output: None,
                                            error: Some(dep_err.to_string()),
                                            duration_ms: 0,
                                            retry_count: 0,
                                        },
                                    );
                                    // Track aggregate
                                    let agg =
                                        step_aggregates.entry(step_id.clone()).or_insert((0, 0, 0));
                                    agg.2 += 1; // skipped
                                    continue;
                                }

                                // Budget check inside the loop, before every
                                // body step: a 1000-item loop is one top-level
                                // step, and must not outrun max_tokens /
                                // max_wall_secs by more than one body step.
                                context.stop_if_over_budget(|| {
                                    format!(
                                        "loop iteration {}/{} step '{}'",
                                        idx + 1,
                                        iteration_count,
                                        step_id
                                    )
                                })?;

                                // Track recursion
                                context.enter_step(step_id);

                                // Execute through full step runner to get retry/timeout/step_results
                                let step_result =
                                    Box::pin(self.execute_step_with_retry(step, context, steps))
                                        .await;

                                context.exit_step();

                                // Store per-iteration result only (step_id@iteration)
                                let iter_key = format!("{}@{}", step_id, idx);
                                context.step_results.insert(iter_key, step_result.clone());

                                // Track aggregate
                                let agg =
                                    step_aggregates.entry(step_id.clone()).or_insert((0, 0, 0));
                                match step_result.status {
                                    StepStatus::Completed => agg.0 += 1,
                                    StepStatus::Failed => agg.1 += 1,
                                    StepStatus::Skipped => agg.2 += 1,
                                    _ => {}
                                }

                                if step_result.status == StepStatus::Completed {
                                    let out_val = step_result.output.unwrap_or(VarValue::Null);
                                    context
                                        .set_var(format!("{}@{}", step_id, idx), out_val.clone());
                                    context.set_var(step_id, out_val.clone());
                                    last_result = out_val;
                                } else if step.required {
                                    return Err(anyhow!(
                                        "Required step '{}' failed in loop iteration {}: {}",
                                        step_id,
                                        idx + 1,
                                        step_result.error.unwrap_or_default()
                                    ));
                                }
                            } else {
                                return Err(anyhow!("Loop references unknown step: {}", step_id));
                            }
                        }
                    }
                }

                // Store aggregated results for each loop step
                for (step_id, (completed, failed, skipped)) in step_aggregates {
                    // Determine overall status: Failed if any failed, Completed if all completed
                    let status = if failed > 0 {
                        StepStatus::Failed
                    } else if skipped > 0 && completed == 0 {
                        StepStatus::Skipped
                    } else {
                        StepStatus::Completed
                    };

                    context.step_results.insert(
                        step_id.clone(),
                        StepResult {
                            step_id: step_id.clone(),
                            status,
                            output: Some(VarValue::String(format!(
                                "loop: {} completed, {} failed, {} skipped",
                                completed, failed, skipped
                            ))),
                            error: if failed > 0 {
                                Some(format!("{} iterations failed", failed))
                            } else {
                                None
                            },
                            duration_ms: 0, // Aggregate doesn't track timing
                            retry_count: 0,
                        },
                    );
                }

                context.log(
                    LogLevel::Info,
                    format!("Loop completed: {} iterations", iteration_count),
                    None,
                );

                Ok(last_result)
            }

            StepType::Until {
                do_steps,
                condition,
                max_iterations,
                on_exhausted,
            } => {
                Box::pin(self.execute_until(
                    do_steps,
                    condition,
                    *max_iterations,
                    *on_exhausted,
                    context,
                    workflow_steps,
                ))
                .await
            }

            StepType::Pause { message } => {
                let resolved = context.substitute(message);
                if self.dry_run {
                    context.log(
                        LogLevel::Info,
                        format!("[DRY-RUN] Would pause for confirmation: {}", resolved),
                        None,
                    );
                    return Ok(VarValue::String(format!("(dry-run) pause: {}", resolved)));
                }
                if let Some(ref handler) = self.pause_handler {
                    if handler(&resolved)? {
                        context.log(
                            LogLevel::Info,
                            format!("Pause confirmed: {}", resolved),
                            None,
                        );
                        Ok(VarValue::String("confirmed".to_string()))
                    } else {
                        context.log(
                            LogLevel::Warn,
                            format!("Pause declined: {}", resolved),
                            None,
                        );
                        Err(anyhow!(
                            "User declined confirmation at pause step: {}",
                            resolved
                        ))
                    }
                } else {
                    context.log(
                        LogLevel::Error,
                        format!(
                            "Interactive confirmation required for pause step but not available: {}",
                            resolved
                        ),
                        None,
                    );
                    Err(anyhow!(
                        "Interactive confirmation required for pause step but not available: {}",
                        resolved
                    ))
                }
            }

            StepType::SubWorkflow {
                workflow_name,
                inputs,
            } => {
                let resolved_inputs: HashMap<String, VarValue> = inputs
                    .iter()
                    .map(|(k, v)| {
                        let val = if let Some(var_name) = Self::standalone_var_name(v) {
                            context
                                .variables
                                .get(var_name)
                                .cloned()
                                .unwrap_or_else(|| VarValue::String(context.substitute(v)))
                        } else {
                            VarValue::String(context.substitute(v))
                        };
                        (k.clone(), val)
                    })
                    .collect();

                if self.dry_run {
                    context.log(
                        LogLevel::Info,
                        format!(
                            "[DRY-RUN] Would call sub-workflow: {} with {:?}",
                            workflow_name, resolved_inputs
                        ),
                        None,
                    );
                    return Ok(VarValue::String(format!(
                        "(dry-run) sub-workflow: {}",
                        workflow_name
                    )));
                }

                // Execute sub-workflow if registered
                if self.workflows.contains_key(workflow_name) {
                    context.log(
                        LogLevel::Info,
                        format!("Executing sub-workflow: {}", workflow_name),
                        None,
                    );

                    // Use Box::pin to enable async recursion with call stack for cycle detection
                    let sub_result = Box::pin(self.execute_with_call_stack(
                        workflow_name,
                        resolved_inputs,
                        context.working_dir.clone(),
                        context.workflow_call_stack.clone(),
                        Some(std::sync::Arc::clone(&context.step_executions)),
                    ))
                    .await?;

                    // The parent's telemetry (and so its token budget)
                    // covers what the sub-workflow spent.
                    context.telemetry.absorb_llm_usage(&sub_result.telemetry);

                    // Merge sub-workflow outputs into current context
                    for (key, value) in &sub_result.outputs {
                        context.set_var(key, value.clone());
                    }

                    // Log sub-workflow completion
                    context.log(
                        LogLevel::Info,
                        format!(
                            "Sub-workflow '{}' completed with status: {:?}",
                            workflow_name, sub_result.status
                        ),
                        None,
                    );

                    if sub_result.is_success() {
                        Ok(VarValue::String(format!(
                            "sub-workflow {} completed successfully",
                            workflow_name
                        )))
                    } else {
                        Err(anyhow!(
                            "Sub-workflow '{}' failed: {:?}",
                            workflow_name,
                            sub_result.failed_steps()
                        ))
                    }
                } else {
                    Err(anyhow!("Sub-workflow '{}' not found", workflow_name))
                }
            }

            StepType::Guardrail {
                name,
                condition,
                on_violation,
                severity,
                description,
            } => {
                use crate::swl::guardrails::{EvaluationResult, GuardrailContext, GuardrailEngine};

                // Build guardrail context from workflow context
                let mut guard_ctx = GuardrailContext::new();

                // Add state variables to guardrail context
                fn var_value_to_json(value: &VarValue) -> serde_json::Value {
                    match value {
                        VarValue::String(s) => serde_json::Value::String(s.clone()),
                        VarValue::Number(n) => serde_json::Value::Number(
                            serde_json::Number::from_f64(*n).unwrap_or_else(|| 0.into()),
                        ),
                        VarValue::Boolean(b) => serde_json::Value::Bool(*b),
                        VarValue::List(items) => {
                            serde_json::Value::Array(items.iter().map(var_value_to_json).collect())
                        }
                        VarValue::Map(m) => serde_json::Value::Object(
                            m.iter()
                                .map(|(k, v)| (k.clone(), var_value_to_json(v)))
                                .collect(),
                        ),
                        VarValue::Null => serde_json::Value::Null,
                    }
                }

                if let Some(wf_name) = &context.workflow_name {
                    guard_ctx
                        .state
                        .insert("workflow_name".to_string(), serde_json::json!(wf_name));
                }

                for (key, value) in &context.variables {
                    let mut json_val = var_value_to_json(value);
                    if key == "parallel_count" {
                        if let Some(n) =
                            value.as_string().and_then(|s| s.trim().parse::<u64>().ok())
                        {
                            json_val = serde_json::json!(n);
                        }
                    }
                    if let Some(s) = value.as_string() {
                        guard_ctx.agent_outputs.insert(key.clone(), s.clone());
                        match key.as_str() {
                            "agent_output" => guard_ctx.agent_output = Some(s),
                            "tool_input" => guard_ctx.tool_input = Some(s),
                            "tool_output" => guard_ctx.tool_output = Some(s),
                            "current_agent" | "agent_name" => guard_ctx.current_agent = Some(s),
                            "current_tool" | "tool_name" => guard_ctx.current_tool = Some(s),
                            _ => {}
                        }
                    }
                    guard_ctx.state.insert(key.clone(), json_val.clone());
                    guard_ctx.workflow_inputs.insert(key.clone(), json_val);
                }

                if let Some(started_at) = context.started_at {
                    let elapsed = started_at.elapsed();
                    let measured_secs = elapsed.as_secs_f64();
                    let effective_secs = guard_ctx
                        .state
                        .get("duration")
                        .and_then(|v| v.as_f64())
                        .map_or(measured_secs, |existing| existing.max(measured_secs));
                    guard_ctx
                        .state
                        .insert("duration".to_string(), serde_json::json!(effective_secs));
                    guard_ctx.state.insert(
                        "duration_ms".to_string(),
                        serde_json::json!(elapsed.as_millis() as u64),
                    );
                }

                // Populate `agent_output`, `tool_input`, `tool_output`, `current_agent`, and
                // `current_tool` from the step(s) this guardrail covers:
                // - Pre-guards (explicitly marked `pre` or preceding a downstream non-guard step
                //   without an explicit `post` marker) inspect ONLY the DOWNSTREAM step's
                //   command/tool args/agent name and keep `agent_output` / `tool_output` unset.
                // - Post-guards inspect ALL UPSTREAM completed branch steps in deterministic
                //   `depends_on` order so parallel post-guards never miss a sibling branch.
                let mut eval_contexts: Vec<GuardrailContext> = Vec::new();
                if let (Some(all_steps), Some(cur_meta)) = (workflow_steps, current_step_meta) {
                    fn extract_swl_agent_name(prompt: &str, fallback: &str) -> String {
                        prompt
                            .lines()
                            .next()
                            .and_then(|l| l.strip_prefix("SWL agent: "))
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| fallback.to_string())
                    }

                    fn resolve_all_upstream_guarded<'a>(
                        step_id: &str,
                        all_steps: &'a [WorkflowStep],
                        depth: usize,
                        out: &mut Vec<&'a WorkflowStep>,
                    ) {
                        if depth > 16 {
                            return;
                        }
                        let Some(st) = all_steps.iter().find(|s| s.id == step_id) else {
                            return;
                        };
                        match &st.step_type {
                            StepType::SetVar { .. } | StepType::Guardrail { .. } => {
                                for dep in &st.depends_on {
                                    resolve_all_upstream_guarded(dep, all_steps, depth + 1, out);
                                }
                            }
                            _ => {
                                if !out.iter().any(|existing| existing.id == st.id) {
                                    out.push(st);
                                }
                            }
                        }
                    }

                    fn resolve_downstream_guarded<'a>(
                        guard_id: &str,
                        all_steps: &'a [WorkflowStep],
                        depth: usize,
                    ) -> Option<&'a WorkflowStep> {
                        if depth > 16 {
                            return None;
                        }
                        for st in all_steps {
                            if st.depends_on.iter().any(|d| d == guard_id) {
                                return match &st.step_type {
                                    StepType::Guardrail { .. } | StepType::SetVar { .. } => {
                                        resolve_downstream_guarded(&st.id, all_steps, depth + 1)
                                    }
                                    _ => Some(st),
                                };
                            }
                        }
                        None
                    }

                    fn is_explicit_pre_guard(
                        step_id: &str,
                        step_name: &str,
                        guard_name: &str,
                        desc: &str,
                    ) -> bool {
                        let trimmed_desc = desc.trim_end();
                        if trimmed_desc.ends_with("[guard_timing=pre]") {
                            return true;
                        }
                        if trimmed_desc.ends_with("[guard_timing=post]") {
                            return false;
                        }
                        let check = |s: &str| {
                            let lower = s.to_ascii_lowercase();
                            lower.contains("pre_agent")
                                || lower.contains("pre_tool")
                                || lower.contains("pre_workflow")
                                || lower.contains("pre_guard")
                                || lower.contains("pre-guard")
                                || lower.starts_with("pre_")
                                || lower.ends_with("_pre")
                        };
                        check(step_id) || check(step_name) || check(guard_name) || check(desc)
                    }

                    fn is_explicit_post_guard(
                        step_id: &str,
                        step_name: &str,
                        guard_name: &str,
                        desc: &str,
                    ) -> bool {
                        let trimmed_desc = desc.trim_end();
                        if trimmed_desc.ends_with("[guard_timing=post]") {
                            return true;
                        }
                        if trimmed_desc.ends_with("[guard_timing=pre]") {
                            return false;
                        }
                        let check = |s: &str| {
                            let lower = s.to_ascii_lowercase();
                            lower.contains("post_agent")
                                || lower.contains("post_tool")
                                || lower.contains("post_workflow")
                                || lower.contains("post_guard")
                                || lower.contains("post-guard")
                                || lower.starts_with("post_")
                                || lower.ends_with("_post")
                        };
                        check(step_id) || check(step_name) || check(guard_name) || check(desc)
                    }

                    fn populate_upstream_ctx(
                        base: &GuardrailContext,
                        up: &WorkflowStep,
                        context: &WorkflowContext,
                    ) -> GuardrailContext {
                        let mut ctx = base.clone();
                        let out_str = context
                            .step_results
                            .get(&up.id)
                            .and_then(|r| r.output.as_ref())
                            .and_then(|v| v.as_string());
                        match &up.step_type {
                            StepType::Llm { prompt, .. } => {
                                let agent_name = extract_swl_agent_name(prompt, &up.id);
                                if ctx.current_agent.is_none() {
                                    ctx.current_agent = Some(agent_name.clone());
                                }
                                if let Some(out) = out_str {
                                    if ctx.agent_output.is_none() {
                                        ctx.agent_output = Some(out.clone());
                                    }
                                    ctx.agent_outputs.insert(agent_name, out);
                                }
                            }
                            StepType::Log { .. } if ctx.agent_output.is_none() => {
                                ctx.agent_output = out_str;
                            }
                            StepType::Tool {
                                name: tool_name,
                                args,
                            } => {
                                if ctx.current_tool.is_none() {
                                    ctx.current_tool = Some(tool_name.clone());
                                }
                                if ctx.tool_input.is_none() {
                                    let resolved: std::collections::BTreeMap<String, String> = args
                                        .iter()
                                        .map(|(k, v)| (k.clone(), context.substitute(v)))
                                        .collect();
                                    if let Ok(json_str) = serde_json::to_string(&resolved) {
                                        ctx.tool_input = Some(json_str);
                                    }
                                }
                                if ctx.tool_output.is_none() {
                                    ctx.tool_output = out_str;
                                }
                            }
                            StepType::Shell { command, .. } => {
                                if ctx.current_tool.is_none() {
                                    ctx.current_tool = Some("shell_exec".to_string());
                                }
                                if ctx.tool_input.is_none() {
                                    ctx.tool_input = Some(context.substitute(command));
                                }
                                if ctx.tool_output.is_none() {
                                    ctx.tool_output = out_str;
                                }
                            }
                            _ => {}
                        }
                        ctx
                    }

                    // Expose outputs of already-completed LLM steps in the `agent_outputs` map
                    // without setting singular `agent_output`.
                    for st in all_steps {
                        if let StepType::Llm { prompt, .. } = &st.step_type {
                            if let Some(out) = context
                                .step_results
                                .get(&st.id)
                                .and_then(|r| r.output.as_ref())
                                .and_then(|v| v.as_string())
                            {
                                let agent_name = extract_swl_agent_name(prompt, &st.id);
                                guard_ctx.agent_outputs.entry(agent_name).or_insert(out);
                            }
                        }
                    }

                    let downstream_step = resolve_downstream_guarded(&cur_meta.id, all_steps, 0);
                    let mut upstream_steps = Vec::new();
                    for dep in &cur_meta.depends_on {
                        resolve_all_upstream_guarded(dep, all_steps, 0, &mut upstream_steps);
                    }
                    if upstream_steps.is_empty() && downstream_step.is_none() {
                        if let Some(cur_idx) = all_steps.iter().position(|s| s.id == cur_meta.id) {
                            if let Some(fallback_up) = all_steps[..cur_idx].iter().rev().find(|s| {
                                !matches!(
                                    s.step_type,
                                    StepType::Guardrail { .. } | StepType::SetVar { .. }
                                ) && context.step_results.contains_key(&s.id)
                            }) {
                                upstream_steps.push(fallback_up);
                            }
                        }
                    }

                    let is_explicit_pre =
                        is_explicit_pre_guard(&cur_meta.id, &cur_meta.name, name, description);
                    let is_explicit_post =
                        is_explicit_post_guard(&cur_meta.id, &cur_meta.name, name, description)
                            || upstream_steps
                                .iter()
                                .any(|up| name.as_str() == format!("{}_guard", up.id));

                    let is_pre =
                        is_explicit_pre || (!is_explicit_post && downstream_step.is_some());

                    if is_pre {
                        // Pre-guard: populate target fields ONLY from the downstream step and keep
                        // `agent_output` / `tool_output` unset until that step completes.
                        guard_ctx.agent_output = None;
                        guard_ctx.tool_output = None;
                        if !context.variables.contains_key("tool_input") {
                            guard_ctx.tool_input = None;
                        }
                        if let Some(down) = downstream_step {
                            match &down.step_type {
                                StepType::Llm { prompt, .. } => {
                                    let agent_name = extract_swl_agent_name(prompt, &down.id);
                                    guard_ctx.current_agent = Some(agent_name);
                                }
                                StepType::Tool {
                                    name: tool_name,
                                    args,
                                } => {
                                    guard_ctx.current_tool = Some(tool_name.clone());
                                    let resolved: std::collections::BTreeMap<String, String> = args
                                        .iter()
                                        .map(|(k, v)| (k.clone(), context.substitute(v)))
                                        .collect();
                                    if let Ok(json_str) = serde_json::to_string(&resolved) {
                                        guard_ctx.tool_input = Some(json_str);
                                    }
                                }
                                StepType::Shell { command, .. } => {
                                    guard_ctx.current_tool = Some("shell_exec".to_string());
                                    guard_ctx.tool_input = Some(context.substitute(command));
                                }
                                _ => {}
                            }
                        }
                        eval_contexts.push(guard_ctx);
                    } else if upstream_steps.is_empty() {
                        eval_contexts.push(guard_ctx);
                    } else {
                        for up in upstream_steps {
                            eval_contexts.push(populate_upstream_ctx(&guard_ctx, up, context));
                        }
                    }
                } else {
                    eval_contexts.push(guard_ctx);
                }

                // Resolve the condition string with variable substitution
                let resolved_condition = context.substitute(condition);

                if self.dry_run {
                    context.log(
                        LogLevel::Info,
                        format!(
                            "[DRY-RUN] Would evaluate guardrail '{}': condition='{}', action='{}'",
                            name, resolved_condition, on_violation
                        ),
                        None,
                    );
                    return Ok(VarValue::String(format!(
                        "(dry-run) guardrail '{}' checked",
                        name
                    )));
                }

                // Create guardrail engine and evaluate condition across every covered context
                // (1 context for pre-guards and single-step post-guards; N contexts in declared
                // branch order for parallel post-guards).
                let engine = GuardrailEngine::new();
                let mut result = EvaluationResult::Pass;
                for ctx_item in &eval_contexts {
                    let item_result = if resolved_condition.starts_with("[")
                        && resolved_condition.contains("]:")
                    {
                        if let Some(end_idx) = resolved_condition.find("]:") {
                            let lang = &resolved_condition[1..end_idx];
                            let code = &resolved_condition[end_idx + 2..];
                            engine.evaluate_code_condition(lang, code, ctx_item)
                        } else {
                            EvaluationResult::Error {
                                message: "Invalid code block format in condition".to_string(),
                            }
                        }
                    } else {
                        engine.evaluate_inline_expression(&resolved_condition, ctx_item)
                    };
                    if !item_result.is_pass() {
                        result = item_result;
                        break;
                    }
                }

                match &result {
                    EvaluationResult::Pass => {
                        context.log(LogLevel::Info, format!("Guardrail '{}' passed", name), None);
                        Ok(VarValue::String(format!("guardrail '{}' passed", name)))
                    }
                    EvaluationResult::Fail { reason } => {
                        let action = on_violation.as_str();
                        let log_level = match action {
                            "block" => LogLevel::Error,
                            "alert" => LogLevel::Warn,
                            "warn" => LogLevel::Warn,
                            "log" => LogLevel::Info,
                            // Unrecognized action: logged as an error and
                            // treated as `block` below (fail closed)
                            _ => LogLevel::Error,
                        };

                        context.log(
                            log_level,
                            format!(
                                "Guardrail '{}' violated: {} (action={}, severity={})",
                                name, reason, on_violation, severity
                            ),
                            None,
                        );

                        // Only the explicitly non-blocking actions allow the
                        // workflow to continue. "block" — and any
                        // unrecognized action, e.g. a typo like "blok" that
                        // used to be silently downgraded to a log line —
                        // fails the step (fail closed).
                        match action {
                            "warn" | "log" | "alert" => Ok(VarValue::String(format!(
                                "guardrail '{}' violated but action='{}' allows continuation: {}",
                                name, on_violation, reason
                            ))),
                            _ => Err(anyhow!(
                                "Guardrail '{}' blocked execution: {} (action: {}, severity: {})",
                                name,
                                reason,
                                on_violation,
                                severity
                            )),
                        }
                    }
                    EvaluationResult::Error { message } => {
                        context.log(
                            LogLevel::Error,
                            format!("Guardrail '{}' evaluation error: {}", name, message),
                            None,
                        );
                        Err(anyhow!(
                            "Guardrail '{}' evaluation failed: {}",
                            name,
                            message
                        ))
                    }
                }
            }
        }
    }
}

impl WorkflowExecutor {
    /// Run an [`StepType::Until`] loop: body passes until the condition
    /// holds or the (clamped) iteration cap is hit.
    async fn execute_until(
        &self,
        do_steps: &[String],
        condition: &str,
        max_iterations: u32,
        on_exhausted: UntilExhausted,
        context: &mut WorkflowContext,
        workflow_steps: Option<&[WorkflowStep]>,
    ) -> Result<VarValue> {
        for step_id in do_steps {
            context.control_flow_managed_steps.insert(step_id.clone());
        }

        let cap = effective_until_iterations(max_iterations).ok_or_else(|| {
            anyhow!("until loop max_iterations must be at least 1 (got {max_iterations})")
        })?;
        if cap < max_iterations {
            context.log(
                LogLevel::Warn,
                format!(
                    "until loop max_iterations={max_iterations} clamped to the hard ceiling {MAX_UNTIL_ITERATIONS}"
                ),
                None,
            );
        }

        // Without the workflow's steps (isolated step execution) there is
        // no body to run: report the body ids like `condition` does.
        let Some(steps) = workflow_steps else {
            return Ok(VarValue::List(
                do_steps.iter().cloned().map(VarValue::String).collect(),
            ));
        };
        let all_step_ids: std::collections::HashSet<String> =
            steps.iter().map(|s| s.id.clone()).collect();

        for pass in 1..=cap {
            // Bounded by the run-wide step ceiling too: once it is spent,
            // stop the loop even if every body step is optional.
            if context.step_executions_exhausted() {
                return Err(WorkflowLimitError::StepExecutionLimit {
                    limit: MAX_STEP_EXECUTIONS,
                }
                .into());
            }
            context.log(
                LogLevel::Info,
                format!("Until loop pass {pass}/{cap} (until: {condition})"),
                None,
            );

            for step_id in do_steps {
                context
                    .can_recurse(step_id)
                    .map_err(|e| anyhow!("Recursion error in until loop: {}", e))?;
                let step = steps
                    .iter()
                    .find(|s| &s.id == step_id)
                    .ok_or_else(|| anyhow!("Until loop references unknown step: {}", step_id))?;

                // Body steps see the latest pass's results (plain ids are
                // overwritten each pass). For optional steps, an unsatisfied
                // dependency skips the step for THIS pass (without overwriting
                // an earlier Failed result); for required steps, record Failed
                // and abort the current pass. Unknown ids are definition errors.
                if let Err(dep_err) = context.check_dependencies(step, &all_step_ids, None) {
                    if dep_err.is_definition_error() {
                        return Err(anyhow!(
                            "Step '{}' has invalid dependency: {}",
                            step_id,
                            dep_err
                        ));
                    }
                    if step.required {
                        context.log(
                            LogLevel::Error,
                            format!(
                                "Required step {step_id} has unsatisfied dependency in until pass {pass}: {dep_err}"
                            ),
                            Some(step_id.clone()),
                        );
                        context.step_results.insert(
                            step_id.clone(),
                            StepResult {
                                step_id: step_id.clone(),
                                status: StepStatus::Failed,
                                output: None,
                                error: Some(format!("Unsatisfied dependency: {dep_err}")),
                                duration_ms: 0,
                                retry_count: 0,
                            },
                        );
                        break;
                    }
                    context.log(
                        LogLevel::Warn,
                        format!("Skipping step {step_id} in until pass {pass}: {dep_err}"),
                        Some(step_id.clone()),
                    );
                    let preserve_failed = context
                        .step_results
                        .get(step_id)
                        .is_some_and(|prev| prev.status == StepStatus::Failed);
                    if !preserve_failed {
                        context.step_results.insert(
                            step_id.clone(),
                            StepResult {
                                step_id: step_id.clone(),
                                status: StepStatus::Skipped,
                                output: None,
                                error: Some(dep_err.to_string()),
                                duration_ms: 0,
                                retry_count: 0,
                            },
                        );
                    }
                    continue;
                }

                // Inside the pass too, before every body step (not only
                // between passes): one pass must not outrun the budget by
                // more than the step that crossed it.
                context.stop_if_over_budget(|| format!("until pass {pass} step '{step_id}'"))?;

                context.enter_step(step_id);
                let mut step_result =
                    Box::pin(self.execute_step_with_retry(step, context, steps)).await;
                context.exit_step();

                if step_result.status == StepStatus::Completed {
                    if let Some(output) = step_result.output.clone() {
                        context.set_var(step_id, output);
                    }
                    context.step_results.insert(step_id.clone(), step_result);
                } else {
                    context.log(
                        LogLevel::Warn,
                        format!(
                            "Step {step_id} did not complete in until pass {pass}: {}",
                            step_result.error.as_deref().unwrap_or("no error recorded")
                        ),
                        Some(step_id.clone()),
                    );
                    if step.required {
                        step_result.status = StepStatus::Failed;
                        context.step_results.insert(step_id.clone(), step_result);
                        break;
                    }
                    let preserve_failed = context
                        .step_results
                        .get(step_id)
                        .is_some_and(|prev| prev.status == StepStatus::Failed);
                    if !preserve_failed || step_result.status == StepStatus::Failed {
                        context.step_results.insert(step_id.clone(), step_result);
                    }
                }
            }

            if context.evaluate_condition(condition) {
                context.log(
                    LogLevel::Info,
                    format!("Until condition '{condition}' met after {pass} pass(es)"),
                    None,
                );
                return Ok(VarValue::String(format!(
                    "until: condition met after {pass} pass(es)"
                )));
            }

            // Budget check between passes: a fix loop must not outrun the
            // workflow's wall-clock or token budget.
            if pass < cap {
                if let Some(reason) = context.budget_exceeded() {
                    context.log(
                        LogLevel::Error,
                        format!("Until loop stopped after pass {pass}: {reason}"),
                        None,
                    );
                    context.stop_reason = Some(reason.clone());
                    return Err(reason.into());
                }
            }
        }

        match on_exhausted {
            UntilExhausted::Fail => Err(UntilExhaustedError {
                max_iterations: cap,
                condition: condition.to_string(),
            }
            .into()),
            UntilExhausted::Continue => {
                context.log(
                    LogLevel::Warn,
                    format!(
                        "Until condition '{condition}' not met after {cap} pass(es); continuing (on_exhausted: continue)"
                    ),
                    None,
                );
                Ok(VarValue::String(format!(
                    "until: condition not met after {cap} pass(es) (on_exhausted: continue)"
                )))
            }
        }
    }

    async fn execute_concurrent_wave(
        &self,
        workflow: &Workflow,
        runnable_indices: &[usize],
        context: &mut WorkflowContext,
    ) -> Vec<(usize, StepResult, Vec<(LlmCallOutput, u64)>)> {
        struct AbortHandlesOnDrop(Vec<tokio::task::AbortHandle>);
        impl Drop for AbortHandlesOnDrop {
            fn drop(&mut self) {
                for handle in &self.0 {
                    handle.abort();
                }
            }
        }

        enum PreparedStep {
            Llm {
                prompt: String,
                ctx: Vec<String>,
            },
            Tool {
                name: String,
                args: HashMap<String, String>,
            },
        }

        struct TaskOutput {
            step_result: StepResult,
            llm_records: Vec<(LlmCallOutput, u64)>,
            logs: Vec<(LogLevel, String)>,
        }

        let mut immediate_outcomes = Vec::new();
        let mut spawned: Vec<(usize, String, tokio::task::JoinHandle<TaskOutput>)> = Vec::new();
        let mut abort_handles = Vec::new();

        for &idx in runnable_indices {
            let step = &workflow.steps[idx];
            if let Err(limit) = context.charge_step_execution() {
                context.log(
                    LogLevel::Error,
                    format!("Step {} not run: {}", step.id, limit),
                    Some(step.id.clone()),
                );
                immediate_outcomes.push((
                    idx,
                    StepResult {
                        step_id: step.id.clone(),
                        status: StepStatus::Failed,
                        output: None,
                        error: Some(limit.to_string()),
                        duration_ms: 0,
                        retry_count: 0,
                    },
                    Vec::new(),
                ));
                continue;
            }

            let (prepared, runtime_ctx) = match &step.step_type {
                StepType::Llm {
                    prompt,
                    context: ctx_vars,
                    tools,
                    max_tokens,
                    temperature,
                    system_prompt,
                    model,
                } => (
                    PreparedStep::Llm {
                        prompt: context.substitute(prompt),
                        ctx: ctx_vars.iter().map(|c| context.substitute(c)).collect(),
                    },
                    WorkflowStepRuntimeContext {
                        workflow_name: context.workflow_name.clone(),
                        step_id: step.id.clone(),
                        variables: context.variables.clone(),
                        tools: tools.clone(),
                        max_tokens: *max_tokens,
                        temperature: *temperature,
                        system_prompt: system_prompt.as_deref().map(|s| context.substitute(s)),
                        model: model.clone(),
                        late_llm_settlements: std::sync::Arc::clone(&context.late_llm_settlements),
                    },
                ),
                StepType::Tool { name, args } => (
                    PreparedStep::Tool {
                        name: name.clone(),
                        args: args
                            .iter()
                            .map(|(k, v)| (k.clone(), context.substitute(v)))
                            .collect(),
                    },
                    WorkflowStepRuntimeContext {
                        workflow_name: context.workflow_name.clone(),
                        step_id: step.id.clone(),
                        variables: context.variables.clone(),
                        ..Default::default()
                    },
                ),
                _ => continue,
            };

            let step_id = step.id.clone();
            let retry = step.retry.clone();
            let step_timeout = step
                .timeout_secs
                .map(Duration::from_secs)
                .unwrap_or_else(|| {
                    default_step_timeout_with(&step.step_type, self.default_step_timeout_secs)
                });
            let timeout_duration = match (context.budget.max_wall_secs, context.started_at) {
                (Some(max_secs), Some(started)) => {
                    let rem = Duration::from_secs(max_secs).saturating_sub(started.elapsed());
                    step_timeout.min(rem)
                }
                _ => step_timeout,
            };
            let has_token_budget = context.budget.max_tokens.is_some();
            let dry_run = self.dry_run;
            let llm_handler = self.llm_handler.as_ref().map(Arc::clone);
            let tool_handler = self.tool_handler.as_ref().map(Arc::clone);

            let handle = crate::tools::workspace_root::spawn(async move {
                let start = Instant::now();
                let max_attempts = retry.max_attempts.clamp(1, MAX_RETRY_ATTEMPTS);
                let deadline = start.checked_add(timeout_duration.saturating_mul(max_attempts));
                let mut last_error = None;
                let mut attempts_made: u32 = 0;
                let mut llm_records = Vec::new();
                let mut logs = Vec::new();
                let is_live_llm_attempt = matches!(prepared, PreparedStep::Llm { .. })
                    && !dry_run
                    && llm_handler.is_some();

                for attempt in 0..max_attempts {
                    let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
                    if attempt > 0 {
                        let delay = Duration::from_secs(retry_backoff_secs(&retry, attempt));
                        if remaining.is_some_and(|rem| delay >= rem) {
                            let budget_secs =
                                timeout_duration.saturating_mul(max_attempts).as_secs();
                            let reason = format!(
                                "retry budget of {}s (timeout {}s x {} attempts) exhausted before attempt {}",
                                budget_secs,
                                timeout_duration.as_secs(),
                                max_attempts,
                                attempt + 1
                            );
                            logs.push((LogLevel::Warn, format!("Step {}: {}", step_id, reason)));
                            last_error = Some(match last_error {
                                Some(prev) => format!("{prev} ({reason})"),
                                None => reason,
                            });
                            break;
                        }
                        tokio::time::sleep(delay).await;
                        logs.push((
                            LogLevel::Info,
                            format!("Retrying step {} (attempt {})", step_id, attempt + 1),
                        ));
                    }
                    attempts_made = attempt + 1;

                    let attempt_timeout = deadline
                        .map(|d| timeout_duration.min(d.saturating_duration_since(Instant::now())))
                        .unwrap_or(timeout_duration);
                    let attempt_start = Instant::now();

                    let exec_fut = async {
                        match &prepared {
                            PreparedStep::Llm { prompt, ctx } => {
                                if dry_run {
                                    logs.push((
                                        LogLevel::Info,
                                        format!(
                                            "[DRY-RUN] Would prompt LLM: {} with context: {:?}",
                                            prompt, ctx
                                        ),
                                    ));
                                    return Ok((
                                        VarValue::String(format!("(dry-run) llm: {}", prompt)),
                                        None,
                                    ));
                                }
                                if let Some(ref handler) = llm_handler {
                                    logs.push((
                                        LogLevel::Info,
                                        format!("Prompting LLM: {}", prompt),
                                    ));
                                    let handler = Arc::clone(handler);
                                    let prompt_s = prompt.clone();
                                    let ctx_v = ctx.clone();
                                    let rctx = runtime_ctx.clone();
                                    let llm_start = Instant::now();
                                    let out = CURRENT_WORKFLOW_STEP
                                        .scope(
                                            rctx,
                                            async move { handler(&prompt_s, &ctx_v).await },
                                        )
                                        .await?;
                                    let llm_ms = llm_start.elapsed().as_millis() as u64;
                                    let content = out.content.clone();
                                    Ok((VarValue::String(content), Some((out, llm_ms))))
                                } else {
                                    Err(anyhow!(
                                        "LLM step requires an llm_handler - use with_llm_handler() to configure"
                                    ))
                                }
                            }
                            PreparedStep::Tool { name, args } => {
                                if dry_run {
                                    logs.push((
                                        LogLevel::Info,
                                        format!(
                                            "[DRY-RUN] Would call tool: {} with {:?}",
                                            name, args
                                        ),
                                    ));
                                    return Ok((
                                        VarValue::String(format!("(dry-run) tool: {}", name)),
                                        None,
                                    ));
                                }
                                if let Some(ref handler) = tool_handler {
                                    logs.push((
                                        LogLevel::Info,
                                        format!("Calling tool: {} with {:?}", name, args),
                                    ));
                                    let res = handler(name, args).await?;
                                    Ok((VarValue::String(res), None))
                                } else {
                                    Err(anyhow!(
                                        "Tool step '{}' requires a tool_handler - use with_tool_handler() to configure",
                                        name
                                    ))
                                }
                            }
                        }
                    };

                    let timed = tokio::select! {
                        res = exec_fut => Some(res),
                        _ = tokio::time::sleep(attempt_timeout) => None,
                    };

                    match timed {
                        Some(Ok((val, llm_record))) => {
                            if let Some(rec) = llm_record {
                                llm_records.push(rec);
                            }
                            return TaskOutput {
                                step_result: StepResult {
                                    step_id,
                                    status: StepStatus::Completed,
                                    output: Some(val),
                                    error: None,
                                    duration_ms: start.elapsed().as_millis() as u64,
                                    retry_count: attempt,
                                },
                                llm_records,
                                logs,
                            };
                        }
                        Some(Err(e)) => {
                            if is_live_llm_attempt {
                                llm_records.push((
                                    LlmCallOutput::text(String::new()),
                                    attempt_start.elapsed().as_millis() as u64,
                                ));
                            }
                            last_error = Some(e.to_string());
                            logs.push((LogLevel::Warn, format!("Step {} failed: {}", step_id, e)));
                            if is_live_llm_attempt && has_token_budget {
                                break;
                            }
                        }
                        None => {
                            if is_live_llm_attempt {
                                llm_records.push((
                                    LlmCallOutput::text(String::new()),
                                    attempt_start.elapsed().as_millis() as u64,
                                ));
                            }
                            last_error = Some(format!(
                                "Step timed out after {} seconds",
                                attempt_timeout.as_secs()
                            ));
                            logs.push((
                                LogLevel::Warn,
                                format!(
                                    "Step {} timed out after {}s — task cancelled",
                                    step_id,
                                    attempt_timeout.as_secs()
                                ),
                            ));
                            if is_live_llm_attempt && has_token_budget {
                                break;
                            }
                        }
                    }
                }

                TaskOutput {
                    step_result: StepResult {
                        step_id,
                        status: StepStatus::Failed,
                        output: None,
                        error: last_error,
                        duration_ms: start.elapsed().as_millis() as u64,
                        retry_count: attempts_made.saturating_sub(1),
                    },
                    llm_records,
                    logs,
                }
            });

            abort_handles.push(handle.abort_handle());
            spawned.push((idx, step.id.clone(), handle));
        }

        let mut guard = AbortHandlesOnDrop(abort_handles);
        let mut results = immediate_outcomes;
        for (idx, step_id, handle) in spawned {
            match handle.await {
                Ok(task_out) => {
                    for (level, msg) in task_out.logs {
                        context.log(level, msg, Some(step_id.clone()));
                    }
                    results.push((idx, task_out.step_result, task_out.llm_records));
                }
                Err(join_err) => {
                    let err_msg = format!("Concurrent step '{}' failed: {}", step_id, join_err);
                    context.log(LogLevel::Error, err_msg.clone(), Some(step_id.clone()));
                    results.push((
                        idx,
                        StepResult {
                            step_id,
                            status: StepStatus::Failed,
                            output: None,
                            error: Some(err_msg),
                            duration_ms: 0,
                            retry_count: 0,
                        },
                        Vec::new(),
                    ));
                }
            }
        }
        guard.0.clear();
        results.sort_by_key(|(idx, _, _)| *idx);
        results
    }
}

const MAX_WORKFLOW_BRACE_EXPANSIONS: usize = 64;
const MAX_WORKFLOW_GLOB_MATCHES: usize = 1024;
const WORKFLOW_PRIVATE_DISCOVERY_DIRS: &[&str] = &[
    ".git",
    ".selfware",
    ".claude",
    ".codex",
    ".agents",
    ".qwen",
    ".superpowers",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShellChar {
    ch: char,
    quoted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathPolicyMode {
    None,
    OperandRead,
    InputRedirect,
    OutputRedirect,
    ReadWriteRedirect,
}

impl PathPolicyMode {
    fn is_enabled(self) -> bool {
        self != Self::None
    }

    fn is_redirect(self) -> bool {
        matches!(
            self,
            Self::InputRedirect | Self::OutputRedirect | Self::ReadWriteRedirect
        )
    }

    fn check(
        self,
        checker: &crate::safety::SafetyChecker,
        probe: &Path,
        allow_dev_null_write: bool,
    ) -> Result<()> {
        let probe_str = probe.to_string_lossy();
        match self {
            Self::None => Ok(()),
            Self::OperandRead | Self::InputRedirect => {
                checker.check_path(&probe_str)?;
                Ok(())
            }
            Self::OutputRedirect => {
                if !allow_dev_null_write {
                    checker.check_path_for_write(&probe_str)?;
                }
                Ok(())
            }
            Self::ReadWriteRedirect => {
                checker.check_path(&probe_str)?;
                checker.check_path_for_write(&probe_str)?;
                Ok(())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct TrackedDir {
    logical: PathBuf,
    physical: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct ShellDirState {
    /// Directory stack where `dirstack[0]` is always the active working directory.
    dirstack: Vec<TrackedDir>,
    oldpwd: Option<TrackedDir>,
}

impl ShellDirState {
    fn initial(dir: TrackedDir) -> Self {
        Self {
            dirstack: vec![dir],
            oldpwd: None,
        }
    }

    fn cwd(&self) -> &TrackedDir {
        &self.dirstack[0]
    }
}

struct ShellVetEnv<'a> {
    logical_cwd: &'a Path,
    physical_cwd: &'a Path,
    workflow_root: &'a Path,
    checker: &'a crate::safety::SafetyChecker,
}

struct GlobWalkCtx<'a> {
    orig_has_url_scheme: bool,
    kind: &'a str,
    raw_display: &'a str,
    checker: &'a crate::safety::SafetyChecker,
    policy_mode: PathPolicyMode,
}

enum GlobClassItem {
    Single(char),
    Range(char, char),
    PosixClass(String),
}

enum GlobAtom {
    Star,
    AnyChar,
    Literal(char),
    Bracket {
        negated: bool,
        items: Vec<GlobClassItem>,
    },
}

impl GlobAtom {
    fn matches_exact_char(&self, target: char, allow_alpha_case_range: bool) -> Result<bool> {
        match self {
            Self::Star | Self::AnyChar => Ok(true),
            Self::Literal(c) => Ok(*c == target),
            Self::Bracket { negated, items } => {
                let mut matched = false;
                for item in items {
                    let hit = match item {
                        GlobClassItem::Single(c) => *c == target,
                        GlobClassItem::Range(c1, c2) => {
                            let raw_hit = (*c1..=*c2).contains(&target);
                            let fold_hit = allow_alpha_case_range
                                && !*negated
                                && c1.is_ascii_alphabetic()
                                && c2.is_ascii_alphabetic()
                                && (c1.to_ascii_lowercase()..=c2.to_ascii_lowercase())
                                    .contains(&target.to_ascii_lowercase());
                            raw_hit || fold_hit
                        }
                        GlobClassItem::PosixClass(name) => match name.as_str() {
                            "alpha" => target.is_alphabetic(),
                            "lower" => target.is_lowercase(),
                            "upper" => target.is_uppercase(),
                            "alnum" => target.is_alphanumeric(),
                            "word" => target.is_alphanumeric() || target == '_',
                            "digit" => target.is_ascii_digit(),
                            "xdigit" => target.is_ascii_hexdigit(),
                            "space" => target.is_ascii_whitespace(),
                            "blank" => matches!(target, ' ' | '\t'),
                            "punct" => target.is_ascii_punctuation(),
                            "graph" => target.is_ascii_graphic(),
                            "print" => target == ' ' || target.is_ascii_graphic(),
                            "cntrl" => target.is_ascii_control(),
                            "ascii" => target.is_ascii(),
                            _ => {
                                anyhow::bail!(
                                    "Workflow shell glob uses unknown POSIX character class '[:{}:]' (refused for private discovery safety)",
                                    name
                                );
                            }
                        },
                    };
                    if hit {
                        matched = true;
                        break;
                    }
                }
                Ok(if *negated { !matched } else { matched })
            }
        }
    }

    fn matches_char(&self, target: char, case_insensitive: bool) -> Result<bool> {
        if !case_insensitive {
            return self.matches_exact_char(target, false);
        }
        if self.matches_exact_char(target, true)? {
            return Ok(true);
        }
        let lo = target.to_ascii_lowercase();
        if lo != target && self.matches_exact_char(lo, true)? {
            return Ok(true);
        }
        let up = target.to_ascii_uppercase();
        if up != target && up != lo && self.matches_exact_char(up, true)? {
            return Ok(true);
        }
        Ok(false)
    }
}

impl WorkflowExecutor {
    fn shell_chars_to_string(chars: &[ShellChar]) -> String {
        chars.iter().map(|c| c.ch).collect()
    }

    fn chars_have_unquoted_brace_or_glob(chars: &[ShellChar]) -> bool {
        chars
            .iter()
            .any(|c| !c.quoted && matches!(c.ch, '{' | '}' | '*' | '?' | '[' | ']'))
    }

    fn chars_have_unquoted_glob(chars: &[ShellChar]) -> bool {
        chars
            .iter()
            .any(|c| !c.quoted && matches!(c.ch, '*' | '?' | '['))
    }

    fn trim_outer_quote_chars(mut chars: &[ShellChar]) -> &[ShellChar] {
        while let Some(first) = chars.first() {
            if matches!(first.ch, '\'' | '"') {
                chars = &chars[1..];
            } else {
                break;
            }
        }
        while let Some(last) = chars.last() {
            if matches!(last.ch, '\'' | '"') {
                chars = &chars[..chars.len() - 1];
            } else {
                break;
            }
        }
        chars
    }

    fn expand_tilde_shell_chars(chars: &[ShellChar]) -> Vec<ShellChar> {
        let home = || {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .filter(|h| !h.is_empty())
        };
        if chars.len() == 1 && !chars[0].quoted && chars[0].ch == '~' {
            if let Some(h) = home() {
                return h.chars().map(|ch| ShellChar { ch, quoted: true }).collect();
            }
        }
        if chars.len() >= 2
            && !chars[0].quoted
            && chars[0].ch == '~'
            && !chars[1].quoted
            && matches!(chars[1].ch, '/' | '\\')
        {
            if let Some(h) = home() {
                let mut out: Vec<ShellChar> =
                    h.chars().map(|ch| ShellChar { ch, quoted: true }).collect();
                if !out.last().is_some_and(|c| matches!(c.ch, '/' | '\\')) {
                    out.push(ShellChar {
                        ch: std::path::MAIN_SEPARATOR,
                        quoted: true,
                    });
                }
                out.extend_from_slice(&chars[2..]);
                return out;
            }
        }
        chars.to_vec()
    }

    fn last_colon_outside_unquoted_brackets(chars: &[ShellChar]) -> Option<usize> {
        let mut last_colon = None;
        let mut i = 0;
        while i < chars.len() {
            if !chars[i].quoted && chars[i].ch == '[' {
                let mut j = i + 1;
                if j < chars.len() && !chars[j].quoted && matches!(chars[j].ch, '!' | '^') {
                    j += 1;
                }
                let first_item = j;
                let mut closed = None;
                while j < chars.len() {
                    if !chars[j].quoted && chars[j].ch == ']' && j > first_item {
                        closed = Some(j);
                        break;
                    }
                    if !chars[j].quoted
                        && chars[j].ch == '['
                        && j + 1 < chars.len()
                        && !chars[j + 1].quoted
                        && matches!(chars[j + 1].ch, ':' | '=' | '.')
                    {
                        let sub_kind = chars[j + 1].ch;
                        let mut k = j + 2;
                        let mut sub_closed = None;
                        while k + 1 < chars.len() {
                            if !chars[k].quoted
                                && chars[k].ch == sub_kind
                                && !chars[k + 1].quoted
                                && chars[k + 1].ch == ']'
                            {
                                sub_closed = Some(k + 2);
                                break;
                            }
                            k += 1;
                        }
                        if let Some(next_j) = sub_closed {
                            j = next_j;
                            continue;
                        }
                    }
                    j += 1;
                }
                if let Some(close_idx) = closed {
                    i = close_idx + 1;
                    continue;
                }
            }
            if chars[i].ch == ':' {
                last_colon = Some(i);
            }
            i += 1;
        }
        last_colon
    }

    fn try_expand_brace_sequence(
        inner_str: &str,
        cap: usize,
        raw_display: &str,
    ) -> Result<Option<Vec<String>>> {
        let parts: Vec<&str> = inner_str.split("..").collect();
        if parts.len() != 2 && parts.len() != 3 {
            return Ok(None);
        }
        let step: u64 = if parts.len() == 3 {
            let Ok(raw_step) = parts[2].parse::<i64>() else {
                return Ok(None);
            };
            raw_step.unsigned_abs().max(1)
        } else {
            1
        };

        if let (Ok(start), Ok(end)) = (parts[0].parse::<i64>(), parts[1].parse::<i64>()) {
            let diff = start.abs_diff(end);
            let count = (diff / step).saturating_add(1);
            if count > cap as u64 {
                anyhow::bail!(
                    "Workflow shell token '{}' brace sequence exceeds expansion limit of {} (refused for private discovery safety)",
                    raw_display,
                    cap
                );
            }
            let s0_digits = parts[0].strip_prefix(['-', '+']).unwrap_or(parts[0]);
            let s1_digits = parts[1].strip_prefix(['-', '+']).unwrap_or(parts[1]);
            let has_zero_pad = (s0_digits.len() > 1 && s0_digits.starts_with('0'))
                || (s1_digits.len() > 1 && s1_digits.starts_with('0'));
            let pad_width = parts[0].len().max(parts[1].len());

            let mut out = Vec::with_capacity(count as usize);
            let mut cur = start;
            loop {
                let plain = cur.to_string();
                if has_zero_pad {
                    let padded = if cur < 0 {
                        format!(
                            "-{:0width$}",
                            cur.unsigned_abs(),
                            width = pad_width.saturating_sub(1)
                        )
                    } else {
                        format!("{:0width$}", cur, width = pad_width)
                    };
                    if padded != plain {
                        if out.len() + 2 > cap {
                            anyhow::bail!(
                                "Workflow shell token '{}' brace sequence exceeds expansion limit of {} (refused for private discovery safety)",
                                raw_display,
                                cap
                            );
                        }
                        out.push(padded);
                    }
                }
                out.push(plain);
                if start <= end {
                    match cur.checked_add_unsigned(step) {
                        Some(next) if next <= end => cur = next,
                        _ => break,
                    }
                } else {
                    match cur.checked_sub_unsigned(step) {
                        Some(next) if next >= end => cur = next,
                        _ => break,
                    }
                }
            }
            return Ok(Some(out));
        }

        if parts[0].len() == 1 && parts[1].len() == 1 && parts[0].is_ascii() && parts[1].is_ascii()
        {
            let b0 = parts[0].as_bytes()[0];
            let b1 = parts[1].as_bytes()[0];
            let diff = b0.abs_diff(b1) as u64;
            let count = (diff / step).saturating_add(1);
            if count > cap as u64 {
                anyhow::bail!(
                    "Workflow shell token '{}' brace sequence exceeds expansion limit of {} (refused for private discovery safety)",
                    raw_display,
                    cap
                );
            }
            let step_u8 = u8::try_from(step).unwrap_or(u8::MAX);
            let mut out = Vec::with_capacity(count as usize);
            let mut cur = b0;
            loop {
                out.push((cur as char).to_string());
                if b0 <= b1 {
                    match cur.checked_add(step_u8) {
                        Some(next) if next <= b1 => cur = next,
                        _ => break,
                    }
                } else {
                    match cur.checked_sub(step_u8) {
                        Some(next) if next >= b1 => cur = next,
                        _ => break,
                    }
                }
            }
            return Ok(Some(out));
        }

        Ok(None)
    }

    fn expand_brace_patterns(
        chars: &[ShellChar],
        cap: usize,
        raw_display: &str,
    ) -> Result<Vec<Vec<ShellChar>>> {
        if chars.len() == 1 && !chars[0].quoted && matches!(chars[0].ch, '{' | '}') {
            return Ok(vec![chars.to_vec()]);
        }
        if !chars.iter().any(|c| !c.quoted && matches!(c.ch, '{' | '}')) {
            return Ok(vec![chars.to_vec()]);
        }

        let mut depth: i32 = 0;
        for c in chars {
            if !c.quoted {
                if c.ch == '{' {
                    depth += 1;
                } else if c.ch == '}' {
                    depth -= 1;
                    if depth < 0 {
                        anyhow::bail!(
                            "Workflow shell token '{}' contains unmatched unquoted '}}' (refused for private discovery safety)",
                            raw_display
                        );
                    }
                }
            }
        }
        if depth != 0 {
            anyhow::bail!(
                "Workflow shell token '{}' contains unclosed unquoted '{{' (refused for private discovery safety)",
                raw_display
            );
        }

        let mut queue: VecDeque<Vec<ShellChar>> = VecDeque::new();
        queue.push_back(chars.to_vec());
        let mut results: Vec<Vec<ShellChar>> = Vec::new();
        let mut iterations: usize = 0;
        let max_iterations = cap.saturating_mul(16).max(64);

        while let Some(mut cur) = queue.pop_front() {
            iterations += 1;
            if iterations > max_iterations {
                anyhow::bail!(
                    "Workflow shell token '{}' exceeded brace expansion step limit (refused for private discovery safety)",
                    raw_display
                );
            }

            let Some(open_idx) = cur.iter().position(|c| !c.quoted && c.ch == '{') else {
                if results.len() >= cap {
                    anyhow::bail!(
                        "Workflow shell token '{}' exceeds brace expansion limit of {} (refused for private discovery safety)",
                        raw_display,
                        cap
                    );
                }
                results.push(cur);
                continue;
            };

            let mut d: usize = 0;
            let mut close_opt: Option<usize> = None;
            let mut top_commas: Vec<usize> = Vec::new();
            let mut has_nested_open = false;
            for (idx, c) in cur.iter().enumerate().skip(open_idx) {
                if !c.quoted {
                    if c.ch == '{' {
                        if idx > open_idx {
                            has_nested_open = true;
                        }
                        d += 1;
                    } else if c.ch == '}' {
                        d -= 1;
                        if d == 0 {
                            close_opt = Some(idx);
                            break;
                        }
                    } else if c.ch == ',' && d == 1 {
                        top_commas.push(idx);
                    }
                }
            }

            let Some(close_idx) = close_opt else {
                anyhow::bail!(
                    "Workflow shell token '{}' contains unclosed unquoted '{{' (refused for private discovery safety)",
                    raw_display
                );
            };

            if !top_commas.is_empty() {
                let alt_count = top_commas.len() + 1;
                if results.len() + queue.len() + alt_count > cap {
                    anyhow::bail!(
                        "Workflow shell token '{}' exceeds brace expansion limit of {} (refused for private discovery safety)",
                        raw_display,
                        cap
                    );
                }
                let prefix = &cur[..open_idx];
                let suffix = &cur[close_idx + 1..];
                let mut seg_start = open_idx + 1;
                for &comma_idx in &top_commas {
                    let mut next_word =
                        Vec::with_capacity(prefix.len() + (comma_idx - seg_start) + suffix.len());
                    next_word.extend_from_slice(prefix);
                    next_word.extend_from_slice(&cur[seg_start..comma_idx]);
                    next_word.extend_from_slice(suffix);
                    queue.push_back(next_word);
                    seg_start = comma_idx + 1;
                }
                let mut last_word =
                    Vec::with_capacity(prefix.len() + (close_idx - seg_start) + suffix.len());
                last_word.extend_from_slice(prefix);
                last_word.extend_from_slice(&cur[seg_start..close_idx]);
                last_word.extend_from_slice(suffix);
                queue.push_back(last_word);
                continue;
            }

            let inner = &cur[open_idx + 1..close_idx];
            if !has_nested_open && !inner.is_empty() && inner.iter().all(|c| !c.quoted) {
                let inner_str = Self::shell_chars_to_string(inner);
                if let Some(seq_items) =
                    Self::try_expand_brace_sequence(&inner_str, cap, raw_display)?
                {
                    if results.len() + queue.len() + seq_items.len() > cap {
                        anyhow::bail!(
                            "Workflow shell token '{}' exceeds brace expansion limit of {} (refused for private discovery safety)",
                            raw_display,
                            cap
                        );
                    }
                    let prefix = &cur[..open_idx];
                    let suffix = &cur[close_idx + 1..];
                    for item in seq_items {
                        let mut next_word =
                            Vec::with_capacity(prefix.len() + item.len() + suffix.len());
                        next_word.extend_from_slice(prefix);
                        for ch in item.chars() {
                            next_word.push(ShellChar { ch, quoted: false });
                        }
                        next_word.extend_from_slice(suffix);
                        queue.push_back(next_word);
                    }
                    continue;
                }
            } else if !has_nested_open
                && inner
                    .windows(2)
                    .any(|w| !w[0].quoted && w[0].ch == '.' && !w[1].quoted && w[1].ch == '.')
            {
                anyhow::bail!(
                    "Workflow shell token '{}' contains ambiguous quoted brace range (refused for private discovery safety)",
                    raw_display
                );
            }

            cur[open_idx].quoted = true;
            cur[close_idx].quoted = true;
            queue.push_front(cur);
        }

        Ok(results)
    }

    fn shell_glob_component_matches(
        pat: &[ShellChar],
        candidate: &str,
        case_insensitive: bool,
    ) -> Result<bool> {
        let mut atoms: Vec<GlobAtom> = Vec::new();
        let mut p = 0;
        while p < pat.len() {
            let sc = pat[p];
            if sc.quoted {
                atoms.push(GlobAtom::Literal(sc.ch));
                p += 1;
                continue;
            }
            match sc.ch {
                '*' => {
                    if !matches!(atoms.last(), Some(GlobAtom::Star)) {
                        atoms.push(GlobAtom::Star);
                    }
                    p += 1;
                }
                '?' => {
                    atoms.push(GlobAtom::AnyChar);
                    p += 1;
                }
                '[' => {
                    let mut j = p + 1;
                    let mut negated = false;
                    if j < pat.len() && !pat[j].quoted && matches!(pat[j].ch, '!' | '^') {
                        negated = true;
                        j += 1;
                    }
                    let first_item_idx = j;
                    let mut items: Vec<GlobClassItem> = Vec::new();
                    let mut found_close: Option<usize> = None;

                    while j < pat.len() {
                        if !pat[j].quoted && pat[j].ch == ']' && j > first_item_idx {
                            found_close = Some(j);
                            break;
                        }
                        if !pat[j].quoted
                            && pat[j].ch == '['
                            && j + 1 < pat.len()
                            && !pat[j + 1].quoted
                            && matches!(pat[j + 1].ch, ':' | '=' | '.')
                        {
                            let sub_kind = pat[j + 1].ch;
                            let mut k = j + 2;
                            let mut sub_end = None;
                            while k + 1 < pat.len() {
                                if !pat[k].quoted
                                    && pat[k].ch == sub_kind
                                    && !pat[k + 1].quoted
                                    && pat[k + 1].ch == ']'
                                {
                                    sub_end = Some(k);
                                    break;
                                }
                                k += 1;
                            }
                            if let Some(end_idx) = sub_end {
                                let sub = Self::shell_chars_to_string(&pat[j + 2..end_idx]);
                                if sub_kind == ':' {
                                    items.push(GlobClassItem::PosixClass(sub));
                                } else {
                                    let mut sub_chars = sub.chars();
                                    if let (Some(only_ch), None) =
                                        (sub_chars.next(), sub_chars.next())
                                    {
                                        items.push(GlobClassItem::Single(only_ch));
                                    } else {
                                        anyhow::bail!(
                                            "Workflow shell glob uses unsupported multi-character collating/equivalence class (refused for private discovery safety)"
                                        );
                                    }
                                }
                                j = end_idx + 2;
                                continue;
                            }
                        }
                        let start_ch = pat[j].ch;
                        if j + 2 < pat.len()
                            && !pat[j + 1].quoted
                            && pat[j + 1].ch == '-'
                            && (pat[j + 2].quoted || pat[j + 2].ch != ']')
                        {
                            if !pat[j + 2].quoted
                                && pat[j + 2].ch == '['
                                && j + 3 < pat.len()
                                && !pat[j + 3].quoted
                                && matches!(pat[j + 3].ch, ':' | '=' | '.')
                            {
                                anyhow::bail!(
                                    "Workflow shell glob uses ambiguous POSIX class endpoint in character range (refused for private discovery safety)"
                                );
                            }
                            items.push(GlobClassItem::Range(start_ch, pat[j + 2].ch));
                            j += 3;
                            continue;
                        }
                        items.push(GlobClassItem::Single(start_ch));
                        j += 1;
                    }

                    if let Some(close_idx) = found_close {
                        atoms.push(GlobAtom::Bracket { negated, items });
                        p = close_idx + 1;
                    } else {
                        atoms.push(GlobAtom::Literal('['));
                        p += 1;
                    }
                }
                other => {
                    atoms.push(GlobAtom::Literal(other));
                    p += 1;
                }
            }
        }

        let cand_chars: Vec<char> = candidate.chars().collect();
        let n = cand_chars.len();
        let mut dp = vec![false; n + 1];
        dp[0] = true;
        for atom in &atoms {
            if matches!(atom, GlobAtom::Star) {
                if let Some(first) = dp.iter().position(|&b| b) {
                    dp[first..].fill(true);
                }
            } else {
                let mut next_dp = vec![false; n + 1];
                for (idx, &ch) in cand_chars.iter().enumerate() {
                    if dp[idx] && atom.matches_char(ch, case_insensitive)? {
                        next_dp[idx + 1] = true;
                    }
                }
                dp = next_dp;
            }
        }
        Ok(dp[n])
    }

    fn walk_and_vet_glob_from_base(
        base_dir: &Path,
        is_abs: bool,
        components: &[&[ShellChar]],
        ctx: &GlobWalkCtx<'_>,
    ) -> Result<()> {
        let mut non_glob_prefix = if is_abs {
            PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        } else {
            PathBuf::new()
        };
        let mut non_glob_count = 0usize;
        for comp in components {
            if Self::chars_have_unquoted_glob(comp) {
                break;
            }
            non_glob_prefix.push(Self::shell_chars_to_string(comp));
            non_glob_count += 1;
        }
        if is_abs || non_glob_count > 0 {
            Self::inspect_path_for_private_discovery(
                &non_glob_prefix,
                base_dir,
                ctx.kind,
                ctx.raw_display,
                0,
            )?;
        }

        let mut current_paths: Vec<PathBuf> = vec![if is_abs {
            PathBuf::from(std::path::MAIN_SEPARATOR_STR)
        } else {
            base_dir.to_path_buf()
        }];

        for comp in components {
            let mut next_paths: Vec<PathBuf> = Vec::new();
            if !Self::chars_have_unquoted_glob(comp) {
                let comp_str = Self::shell_chars_to_string(comp);
                for dir_path in &current_paths {
                    let candidate_path = dir_path.join(&comp_str);
                    Self::inspect_path_for_private_discovery(
                        &candidate_path,
                        base_dir,
                        ctx.kind,
                        ctx.raw_display,
                        0,
                    )?;
                    match std::fs::symlink_metadata(&candidate_path) {
                        Ok(meta) => {
                            if ctx.policy_mode.is_enabled() && meta.file_type().is_symlink() {
                                ctx.policy_mode.check(ctx.checker, &candidate_path, false)?;
                            }
                            next_paths.push(candidate_path);
                        }
                        Err(err) if Self::is_missing_path_io_error(&err) => {}
                        Err(err) => {
                            anyhow::bail!(
                                "Workflow shell {} '{}' cannot inspect path '{}' (refused for private discovery safety): {}",
                                ctx.kind,
                                ctx.raw_display,
                                candidate_path.display(),
                                err
                            );
                        }
                    }
                }
            } else {
                for dir_path in &current_paths {
                    match std::fs::read_dir(dir_path) {
                        Ok(entries) => {
                            for entry_res in entries {
                                let entry = entry_res.map_err(|e| {
                                    anyhow!(
                                        "Workflow shell {} '{}' cannot read directory '{}' while vetting glob (refused for private discovery safety): {}",
                                        ctx.kind,
                                        ctx.raw_display,
                                        dir_path.display(),
                                        e
                                    )
                                })?;
                                let file_name = entry.file_name();
                                let file_name_str = file_name.to_string_lossy();
                                if Self::shell_glob_component_matches(comp, &file_name_str, true)? {
                                    let entry_path = dir_path.join(&file_name);
                                    Self::inspect_path_for_private_discovery(
                                        &entry_path,
                                        base_dir,
                                        ctx.kind,
                                        ctx.raw_display,
                                        0,
                                    )?;
                                    if ctx.policy_mode.is_enabled()
                                        && std::fs::symlink_metadata(&entry_path)
                                            .is_ok_and(|m| m.file_type().is_symlink())
                                    {
                                        ctx.policy_mode.check(ctx.checker, &entry_path, false)?;
                                    }
                                    if next_paths.len() >= MAX_WORKFLOW_GLOB_MATCHES {
                                        anyhow::bail!(
                                            "Workflow shell {} '{}' glob matched more than {} paths (refused for private discovery safety)",
                                            ctx.kind,
                                            ctx.raw_display,
                                            MAX_WORKFLOW_GLOB_MATCHES
                                        );
                                    }
                                    next_paths.push(entry_path);
                                }
                            }
                        }
                        Err(err) if Self::is_missing_path_io_error(&err) => {}
                        Err(err) => {
                            anyhow::bail!(
                                "Workflow shell {} '{}' cannot read directory '{}' while vetting glob (refused for private discovery safety): {}",
                                ctx.kind,
                                ctx.raw_display,
                                dir_path.display(),
                                err
                            );
                        }
                    }
                }
            }
            current_paths = next_paths;
            if current_paths.is_empty() {
                break;
            }
        }

        if !current_paths.is_empty() {
            for matched in &current_paths {
                Self::inspect_path_for_private_discovery(
                    matched,
                    base_dir,
                    ctx.kind,
                    ctx.raw_display,
                    0,
                )?;
                if ctx.policy_mode.is_enabled() {
                    ctx.policy_mode.check(ctx.checker, matched, false)?;
                }
            }
        } else if ctx.policy_mode.is_enabled()
            && !ctx.orig_has_url_scheme
            && (is_abs || non_glob_count > 0 || ctx.policy_mode.is_redirect())
        {
            let prefix_probe = if is_abs {
                non_glob_prefix
            } else {
                base_dir.join(&non_glob_prefix)
            };
            ctx.policy_mode.check(ctx.checker, &prefix_probe, false)?;
        }

        Ok(())
    }

    fn normalize_logical_path(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for comp in path.components() {
            match comp {
                std::path::Component::Prefix(p) => out.push(p.as_os_str()),
                std::path::Component::RootDir => out.push(std::path::MAIN_SEPARATOR_STR),
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    let can_pop = matches!(
                        out.components().next_back(),
                        Some(std::path::Component::Normal(_))
                    );
                    if can_pop {
                        out.pop();
                    }
                }
                std::path::Component::Normal(part) => out.push(part),
            }
        }
        if out.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            out
        }
    }

    /// Resolve and vet a `cd` / `pushd` target directory under POSIX `-L` (logical `.` / `..`
    /// collapse against `env.logical_cwd`) or `-P` (physical resolution against `env.physical_cwd`),
    /// enforcing private-discovery and path-policy checks on BOTH the logical PWD and its
    /// physical canonicalization. Returns `(Some(next_dir), is_certain_on_disk)` or `(None, false)`
    /// when the target is an existing non-directory file.
    fn resolve_and_vet_cd_target(
        env: &ShellVetEnv<'_>,
        raw_arg: &str,
        arg_has_unquoted_tilde: bool,
        raw_display: &str,
        physical_mode: bool,
    ) -> Result<(Option<TrackedDir>, bool)> {
        if arg_has_unquoted_tilde
            && raw_arg != "~"
            && !raw_arg.starts_with("~/")
            && !raw_arg.starts_with("~\\")
        {
            anyhow::bail!(
                "Workflow shell working_dir '{}' uses unsupported tilde expansion (refused for private discovery safety)",
                raw_display
            );
        }
        let expanded = if arg_has_unquoted_tilde {
            Self::expand_workflow_tilde(raw_arg)
        } else {
            raw_arg.to_string()
        };
        let p = Path::new(&expanded);
        Self::reject_private_discovery_components(p, "working_dir", raw_display)?;

        // Inspect uncollapsed `p` against logical, physical, and root bases so traversing
        // through `.git/..` or `git_alias/..` is caught before lexical `..` collapse.
        Self::inspect_path_for_private_discovery(
            p,
            env.logical_cwd,
            "working_dir",
            raw_display,
            0,
        )?;
        if !p.is_absolute() && env.physical_cwd != env.logical_cwd {
            Self::inspect_path_for_private_discovery(
                p,
                env.physical_cwd,
                "working_dir",
                raw_display,
                0,
            )?;
        }
        if !p.is_absolute()
            && env.workflow_root != env.logical_cwd
            && env.workflow_root != env.physical_cwd
        {
            Self::inspect_path_for_private_discovery(
                p,
                env.workflow_root,
                "working_dir",
                raw_display,
                0,
            )?;
        }

        if physical_mode {
            let raw_phys = if p.is_absolute() {
                p.to_path_buf()
            } else {
                env.physical_cwd.join(p)
            };
            let collapsed_phys = Self::normalize_logical_path(&raw_phys);
            Self::reject_private_discovery_components(&collapsed_phys, "working_dir", raw_display)?;
            env.checker.check_path(&raw_phys.to_string_lossy())?;
            env.checker.check_path(&collapsed_phys.to_string_lossy())?;
            match raw_phys.canonicalize() {
                Ok(canon) => {
                    Self::reject_private_discovery_components(&canon, "working_dir", raw_display)?;
                    env.checker.check_path(&canon.to_string_lossy())?;
                    if canon.is_dir() {
                        let readable = std::fs::read_dir(&canon).is_ok();
                        Ok((
                            Some(TrackedDir {
                                logical: canon.clone(),
                                physical: canon,
                            }),
                            readable,
                        ))
                    } else {
                        Ok((None, false))
                    }
                }
                Err(err) if Self::is_missing_path_io_error(&err) => {
                    if std::fs::symlink_metadata(&raw_phys)
                        .is_ok_and(|m| !m.is_dir() && !m.file_type().is_symlink())
                    {
                        return Ok((None, false));
                    }
                    let mut prospective_phys = collapsed_phys.clone();
                    for anc in collapsed_phys.ancestors().skip(1) {
                        if let Ok(canon_anc) = anc.canonicalize() {
                            if let Ok(rem) = collapsed_phys.strip_prefix(anc) {
                                prospective_phys =
                                    Self::normalize_logical_path(&canon_anc.join(rem));
                            }
                            break;
                        }
                    }
                    Self::reject_private_discovery_components(
                        &prospective_phys,
                        "working_dir",
                        raw_display,
                    )?;
                    env.checker
                        .check_path(&prospective_phys.to_string_lossy())?;
                    Ok((
                        Some(TrackedDir {
                            logical: prospective_phys.clone(),
                            physical: prospective_phys,
                        }),
                        false,
                    ))
                }
                Err(err) => {
                    anyhow::bail!(
                        "Workflow shell working_dir '{}' cannot canonicalize '{}' (refused for private discovery safety): {}",
                        raw_display,
                        raw_phys.display(),
                        err
                    );
                }
            }
        } else {
            let joined_logical = if p.is_absolute() {
                p.to_path_buf()
            } else {
                env.logical_cwd.join(p)
            };
            let collapsed_logical = Self::normalize_logical_path(&joined_logical);
            Self::reject_private_discovery_components(
                &collapsed_logical,
                "working_dir",
                raw_display,
            )?;
            Self::inspect_path_for_private_discovery(
                &collapsed_logical,
                env.workflow_root,
                "working_dir",
                raw_display,
                0,
            )?;
            env.checker
                .check_path(&collapsed_logical.to_string_lossy())?;
            match collapsed_logical.canonicalize() {
                Ok(canon_phys) => {
                    Self::reject_private_discovery_components(
                        &canon_phys,
                        "working_dir",
                        raw_display,
                    )?;
                    env.checker.check_path(&canon_phys.to_string_lossy())?;
                    if canon_phys.is_dir() {
                        let readable = std::fs::read_dir(&canon_phys).is_ok();
                        Ok((
                            Some(TrackedDir {
                                logical: collapsed_logical,
                                physical: canon_phys,
                            }),
                            readable,
                        ))
                    } else {
                        Ok((None, false))
                    }
                }
                Err(err) if Self::is_missing_path_io_error(&err) => {
                    if std::fs::symlink_metadata(&collapsed_logical)
                        .is_ok_and(|m| !m.is_dir() && !m.file_type().is_symlink())
                    {
                        return Ok((None, false));
                    }
                    let mut prospective_phys = collapsed_logical.clone();
                    for anc in collapsed_logical.ancestors().skip(1) {
                        if let Ok(canon_anc) = anc.canonicalize() {
                            if let Ok(rem) = collapsed_logical.strip_prefix(anc) {
                                prospective_phys =
                                    Self::normalize_logical_path(&canon_anc.join(rem));
                            }
                            break;
                        }
                    }
                    Self::reject_private_discovery_components(
                        &prospective_phys,
                        "working_dir",
                        raw_display,
                    )?;
                    env.checker
                        .check_path(&prospective_phys.to_string_lossy())?;
                    Ok((
                        Some(TrackedDir {
                            logical: collapsed_logical,
                            physical: prospective_phys,
                        }),
                        false,
                    ))
                }
                Err(err) => {
                    anyhow::bail!(
                        "Workflow shell working_dir '{}' cannot canonicalize '{}' (refused for private discovery safety): {}",
                        raw_display,
                        collapsed_logical.display(),
                        err
                    );
                }
            }
        }
    }

    fn vet_single_path_pattern(
        pat_chars: &[ShellChar],
        kind: &str,
        raw_display: &str,
        env: &ShellVetEnv<'_>,
        policy_mode: PathPolicyMode,
    ) -> Result<()> {
        if pat_chars.is_empty() {
            return Ok(());
        }
        let orig_cand = Self::shell_chars_to_string(pat_chars);
        Self::reject_private_discovery_in_token_fragments(&orig_cand, kind, raw_display)?;

        let tilde_expanded = Self::expand_tilde_shell_chars(pat_chars);
        let expanded_str = Self::shell_chars_to_string(&tilde_expanded);

        if !Self::chars_have_unquoted_glob(&tilde_expanded) {
            let cand_path = Path::new(&expanded_str);
            let mut exists_on_disk = Self::inspect_path_for_private_discovery(
                cand_path,
                env.physical_cwd,
                kind,
                raw_display,
                0,
            )?;
            let mut lex_logical_probe: Option<PathBuf> = None;
            if !cand_path.is_absolute() && env.logical_cwd != env.physical_cwd {
                let exists_in_logical = Self::inspect_path_for_private_discovery(
                    cand_path,
                    env.logical_cwd,
                    kind,
                    raw_display,
                    0,
                )?;
                exists_on_disk = exists_on_disk || exists_in_logical;

                let raw_logical_join = env.logical_cwd.join(cand_path);
                let collapsed = Self::normalize_logical_path(&raw_logical_join);
                if collapsed != raw_logical_join {
                    let exists_collapsed = Self::inspect_path_for_private_discovery(
                        &collapsed,
                        env.workflow_root,
                        kind,
                        raw_display,
                        0,
                    )?;
                    exists_on_disk = exists_on_disk || exists_collapsed;
                    lex_logical_probe = Some(collapsed);
                }
            }
            if !cand_path.is_absolute()
                && env.workflow_root != env.physical_cwd
                && env.workflow_root != env.logical_cwd
            {
                let exists_in_root = Self::inspect_path_for_private_discovery(
                    cand_path,
                    env.workflow_root,
                    kind,
                    raw_display,
                    0,
                )?;
                exists_on_disk = exists_on_disk || exists_in_root;
            }
            if policy_mode.is_enabled() {
                let phys_probe = if cand_path.is_absolute() {
                    cand_path.to_path_buf()
                } else {
                    env.physical_cwd.join(cand_path)
                };
                let is_real_dev_null = expanded_str == "/dev/null"
                    && std::fs::symlink_metadata("/dev/null")
                        .is_ok_and(|m| !m.file_type().is_symlink());
                let looks_like_clean_slashed_path = (orig_cand.contains('/')
                    || orig_cand.contains('\\'))
                    && !orig_cand.contains("://")
                    && !orig_cand.chars().any(|c| {
                        c.is_whitespace()
                            || matches!(
                                c,
                                '$' | '`'
                                    | '('
                                    | ')'
                                    | '{'
                                    | '}'
                                    | '['
                                    | ']'
                                    | '|'
                                    | ';'
                                    | '*'
                                    | '?'
                            )
                    });
                let logical_probe = (!cand_path.is_absolute()
                    && env.logical_cwd != env.physical_cwd)
                    .then(|| env.logical_cwd.join(cand_path));
                let any_probe_exists = phys_probe.exists()
                    || logical_probe.as_ref().is_some_and(|p| p.exists())
                    || lex_logical_probe.as_ref().is_some_and(|p| p.exists());
                if policy_mode.is_redirect()
                    || exists_on_disk
                    || any_probe_exists
                    || looks_like_clean_slashed_path
                {
                    policy_mode.check(env.checker, &phys_probe, is_real_dev_null)?;
                    if let Some(lp) = &logical_probe {
                        policy_mode.check(env.checker, lp, is_real_dev_null)?;
                    }
                    if let Some(clp) = &lex_logical_probe {
                        policy_mode.check(env.checker, clp, is_real_dev_null)?;
                    }
                }
            }
            return Ok(());
        }

        let is_abs = tilde_expanded
            .first()
            .is_some_and(|c| c.ch == '/' || (cfg!(windows) && c.ch == '\\'));
        let mut components: Vec<&[ShellChar]> = Vec::new();
        let mut seg_start: Option<usize> = None;
        for (idx, sc) in tilde_expanded.iter().enumerate() {
            if matches!(sc.ch, '/' | '\\') {
                if let Some(start) = seg_start.take() {
                    components.push(&tilde_expanded[start..idx]);
                }
            } else if seg_start.is_none() {
                seg_start = Some(idx);
            }
        }
        if let Some(start) = seg_start {
            components.push(&tilde_expanded[start..]);
        }

        for comp in &components {
            let comp_str = Self::shell_chars_to_string(comp);
            if Self::chars_have_unquoted_glob(comp) {
                for &priv_name in WORKFLOW_PRIVATE_DISCOVERY_DIRS {
                    if Self::shell_glob_component_matches(comp, priv_name, true)? {
                        anyhow::bail!(
                            "Workflow shell {} '{}' glob component '{}' can match forbidden private discovery directory '{}'",
                            kind,
                            raw_display,
                            comp_str,
                            priv_name
                        );
                    }
                }
            } else if crate::safety::source_context::is_private_discovery_dir_name(
                std::ffi::OsStr::new(&comp_str),
            ) {
                anyhow::bail!(
                    "Workflow shell {} '{}' targets forbidden private discovery directory '{}'",
                    kind,
                    raw_display,
                    comp_str
                );
            }
        }

        let walk_ctx = GlobWalkCtx {
            orig_has_url_scheme: orig_cand.contains("://"),
            kind,
            raw_display,
            checker: env.checker,
            policy_mode,
        };
        Self::walk_and_vet_glob_from_base(env.physical_cwd, is_abs, &components, &walk_ctx)?;
        if !is_abs && env.logical_cwd != env.physical_cwd {
            Self::walk_and_vet_glob_from_base(env.logical_cwd, is_abs, &components, &walk_ctx)?;
            // Also collapse leading `.` / `..` components lexically against `env.logical_cwd`.
            let mut lex_base = env.logical_cwd.to_path_buf();
            let mut consumed = 0usize;
            while consumed < components.len()
                && !Self::chars_have_unquoted_glob(components[consumed])
            {
                let s = Self::shell_chars_to_string(components[consumed]);
                if s == "." {
                    consumed += 1;
                } else if s == ".." {
                    lex_base = Self::normalize_logical_path(&lex_base.join(".."));
                    consumed += 1;
                } else {
                    break;
                }
            }
            if consumed > 0 {
                Self::walk_and_vet_glob_from_base(
                    &lex_base,
                    false,
                    &components[consumed..],
                    &walk_ctx,
                )?;
            }
        }
        if !is_abs && env.workflow_root != env.physical_cwd && env.workflow_root != env.logical_cwd
        {
            let root_priv_ctx = GlobWalkCtx {
                policy_mode: PathPolicyMode::None,
                ..walk_ctx
            };
            Self::walk_and_vet_glob_from_base(
                env.workflow_root,
                is_abs,
                &components,
                &root_priv_ctx,
            )?;
        }
        Ok(())
    }

    fn vet_expanded_pattern_chars(
        variant: &[ShellChar],
        kind: &str,
        raw_display: &str,
        env: &ShellVetEnv<'_>,
        policy_mode: PathPolicyMode,
    ) -> Result<()> {
        if variant.is_empty() {
            return Ok(());
        }
        let cand = Self::shell_chars_to_string(variant);
        Self::reject_private_discovery_in_token_fragments(&cand, kind, raw_display)?;

        if !cand.starts_with('-') && !cand.contains("://") {
            if let Some(colon_idx) = Self::last_colon_outside_unquoted_brackets(variant) {
                let after_colon = &variant[colon_idx + 1..];
                if !after_colon.is_empty() {
                    Self::vet_single_path_pattern(
                        after_colon,
                        kind,
                        raw_display,
                        env,
                        PathPolicyMode::None,
                    )?;
                }
            }
        }

        Self::vet_single_path_pattern(variant, kind, raw_display, env, policy_mode)
    }

    fn vet_short_flag_chars(
        flag_chars: &[ShellChar],
        env: &ShellVetEnv<'_>,
        raw_display: &str,
    ) -> Result<()> {
        let flag_tok = Self::shell_chars_to_string(flag_chars);
        Self::reject_private_discovery_in_token_fragments(&flag_tok, "operand", raw_display)?;
        if !flag_tok.starts_with('-') || flag_tok.starts_with("--") || flag_tok.contains('=') {
            return Ok(());
        }
        let mut k = 1;
        while k < flag_chars.len() && flag_chars[k].ch.is_ascii_alphanumeric() {
            k += 1;
            if k >= flag_chars.len() {
                continue;
            }
            let suffix_chars = &flag_chars[k..];
            let suffix = Self::shell_chars_to_string(suffix_chars);
            Self::reject_private_discovery_in_token_fragments(&suffix, "operand", raw_display)?;
            let looks_path_like = suffix.contains('/')
                || suffix.contains('\\')
                || suffix.starts_with('.')
                || suffix.starts_with('~')
                || Self::chars_have_unquoted_brace_or_glob(suffix_chars);
            if looks_path_like {
                Self::vet_single_path_pattern(
                    suffix_chars,
                    "operand",
                    raw_display,
                    env,
                    PathPolicyMode::None,
                )?;
            } else if k == 2 {
                for base_dir in [
                    Some(env.physical_cwd),
                    (env.logical_cwd != env.physical_cwd).then_some(env.logical_cwd),
                    (env.workflow_root != env.physical_cwd && env.workflow_root != env.logical_cwd)
                        .then_some(env.workflow_root),
                ]
                .into_iter()
                .flatten()
                {
                    let direct = base_dir.join(&suffix);
                    if std::fs::symlink_metadata(&direct).is_ok_and(|m| m.file_type().is_symlink())
                    {
                        Self::inspect_path_for_private_discovery(
                            Path::new(&suffix),
                            base_dir,
                            "operand",
                            raw_display,
                            0,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl Default for WorkflowExecutor {
    fn default() -> Self {
        Self::new()
    }
}

/// Workflow execution result
#[derive(Debug, Clone)]
pub struct WorkflowResult {
    /// Workflow name
    pub workflow_name: String,
    /// Final status
    pub status: WorkflowStatus,
    /// Output values
    pub outputs: HashMap<String, VarValue>,
    /// Step results
    pub step_results: HashMap<String, StepResult>,
    /// Log entries
    pub logs: VecDeque<LogEntry>,
    /// Total duration in milliseconds
    pub duration_ms: u64,
    /// Aggregated workflow telemetry
    pub telemetry: WorkflowTelemetry,
    /// Why the run stopped early (budget), when it did. Partial results are
    /// still in `step_results` / `outputs`.
    pub stop_reason: Option<WorkflowStopReason>,
    /// Id of the checkpointed run (`execute_run`), resumable with
    /// `selfware workflow run <file> --resume <run-id>`.
    pub run_id: Option<String>,
}

impl WorkflowResult {
    /// Check if workflow succeeded
    pub fn is_success(&self) -> bool {
        self.status == WorkflowStatus::Completed
    }

    /// Get output value
    pub fn get_output(&self, name: &str) -> Option<&VarValue> {
        self.outputs.get(name)
    }

    /// Get failed steps
    pub fn failed_steps(&self) -> Vec<&StepResult> {
        self.step_results
            .values()
            .filter(|r| r.status == StepStatus::Failed)
            .collect()
    }
}

/// Built-in workflow templates
pub struct WorkflowTemplates;

#[cfg(test)]
mod slice9_10_regression_tests {
    use super::*;

    #[tokio::test]
    #[cfg(not(target_os = "windows"))]
    async fn double_and_single_quoted_placeholders_do_not_execute_command_substitution() {
        let dir = tempfile::tempdir().unwrap();
        let sentinel = dir.path().join("injected_sentinel");
        let payload = format!(
            "$(touch {}) `touch {}` \"q\" 's'",
            sentinel.display(),
            sentinel.display()
        );

        let mut ctx = WorkflowContext::new(dir.path());
        ctx.set_var("payload", payload.clone());

        let dq = ctx.substitute_shell_safe("printf '%s' \"${payload}\"");
        assert!(
            !dq.contains("'$(touch"),
            "double-quoted placeholder must escape $, `, \", \\ instead of wrapping in literal single quotes: {dq}"
        );

        let executor = WorkflowExecutor::new();
        let out_dq = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "printf '%s' \"${payload}\"".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .unwrap();
        assert!(
            !sentinel.exists(),
            "command substitution ran inside double quotes!"
        );
        assert_eq!(out_dq.as_string().as_deref(), Some(payload.as_str()));

        let out_sq = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "printf '%s' '${payload}'".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .unwrap();
        assert!(
            !sentinel.exists(),
            "command substitution ran inside single quotes!"
        );
        assert_eq!(out_sq.as_string().as_deref(), Some(payload.as_str()));

        // Backticks, here-docs, ANSI-C $'...' quotes, and locale $"..." quotes must fail closed.
        assert!(ctx.try_substitute_shell_safe("echo `${payload}`").is_err());
        assert!(ctx
            .try_substitute_shell_safe("cat <<EOF\n${payload}\nEOF")
            .is_err());
        let ansi_payload = format!(r"\'; touch {}; #", sentinel.display());
        ctx.set_var("msg", ansi_payload);
        assert!(
            ctx.try_substitute_shell_safe("echo $'${msg}'").is_err(),
            "ANSI-C $'...' placeholder must fail closed"
        );
        assert!(
            ctx.try_substitute_shell_safe("echo $'$msg'").is_err(),
            "ANSI-C $'$var' placeholder must fail closed"
        );
        assert!(
            ctx.try_substitute_shell_safe("echo $'prefix \\' ${msg}'")
                .is_err(),
            "ANSI-C $'...' with escaped quote before placeholder must fail closed"
        );
        assert!(
            ctx.try_substitute_shell_safe(r#"echo $"${msg}""#).is_err(),
            "locale $\"...\" placeholder must fail closed"
        );
        assert!(
            ctx.try_substitute_shell_safe(r#"echo $"$msg""#).is_err(),
            "locale $\"$var\" placeholder must fail closed"
        );
        assert!(
            ctx.try_substitute_shell_safe("echo $'hi' ${msg}").is_ok(),
            "placeholder AFTER a closed $'...' literal must still substitute safely"
        );
        let err_ansi = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "echo $'${msg}'".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await;
        assert!(
            err_ansi.is_err(),
            "ANSI-C $'...' shell step must be rejected"
        );
        assert!(
            !sentinel.exists(),
            "ANSI-C $'...' shell injection must never execute!"
        );
        let err_bt = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "echo `${payload}`".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await;
        assert!(err_bt.is_err(), "backtick placeholder must be rejected");
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn shell_working_dir_rejects_uncanonicalizable_and_symlink_escape() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let link = root.path().join("escape_link");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();

        let executor = WorkflowExecutor::new_dry_run();
        let mut ctx = WorkflowContext::new(root.path());

        // Nonexistent subdir inside root must NOT pass via lexical prefix fallback.
        let missing = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "echo hi".to_string(),
                    working_dir: Some("does_not_exist_yet".to_string()),
                },
                &mut ctx,
            )
            .await;
        assert!(missing.is_err(), "nonexistent working_dir must fail closed");

        // Symlink inside root pointing outside root must be rejected.
        let escaped = executor
            .execute_step_inner(
                &StepType::Shell {
                    command: "echo hi".to_string(),
                    working_dir: Some("escape_link".to_string()),
                },
                &mut ctx,
            )
            .await;
        assert!(
            escaped.is_err(),
            "symlink escape working_dir must fail closed"
        );
    }

    #[tokio::test]
    async fn lowered_swl_guardrails_populate_agent_output_and_fail_closed() {
        let swl = r#"
version: "1.0"
name: lowered_guard_exec
agents:
  writer:
    model: mock-model
    output_key: draft
workflows:
  run_writer:
    type: sequential
    steps:
      - delegate: writer
guardrails:
  - name: no_secrets
    type: post_agent
    condition: "!agent_output.to_lowercase().contains('password:')"
    on_violation: block
"#;
        let doc = crate::swl::parse_document(swl).unwrap();
        let lowered = crate::swl::lower_document(&doc).unwrap();
        let dir = tempfile::tempdir().unwrap();

        // 1. Leaked password in LLM output must be caught and fail the workflow.
        let mut bad_exec = WorkflowExecutor::new()
            .with_llm_handler(|_, _| Ok("Here is password: secret123".to_string()));
        lowered.clone().register_into(&mut bad_exec);
        let bad_res = bad_exec
            .execute("run_writer", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            bad_res.status,
            WorkflowStatus::Failed,
            "post_agent guardrail must block leaked password in lowered workflow"
        );

        // 2. Clean LLM output populates agent_output and passes.
        let mut good_exec = WorkflowExecutor::new()
            .with_llm_handler(|_, _| Ok("Clean architecture summary".to_string()));
        lowered.register_into(&mut good_exec);
        let good_res = good_exec
            .execute("run_writer", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(good_res.status, WorkflowStatus::Completed);
    }

    #[tokio::test]
    #[cfg(not(target_os = "windows"))]
    async fn product_delivery_and_build_run_operator_commands_and_fail_on_nonzero() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = WorkflowContext::new(dir.path());
        ctx.set_var("verification_command", "python3 -c 'assert 1==1'");
        assert!(
            ctx.evaluate_condition("non_empty(verification_command)"),
            "non_empty must return true for commands containing =="
        );
        assert!(
            ctx.evaluate_condition("${verification_command}"),
            "bare placeholder condition must not split variable contents on =="
        );

        let mut executor = WorkflowExecutor::new().with_llm_handler(|_, _| Ok("artifact ok"));
        for yaml in [
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_discovery.yml"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_delivery.yml"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_release.yml"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_build.yml"
            )),
        ] {
            executor.load_yaml(yaml).unwrap();
        }

        // Passing multi-word argv command with `==` inside quotes must run and succeed.
        let ok_inputs = HashMap::from([
            ("idea".to_string(), VarValue::String("ship feature".into())),
            (
                "discovery_brief".to_string(),
                VarValue::String("brief".into()),
            ),
            (
                "verification_command".to_string(),
                VarValue::String("echo 'check==ok'".into()),
            ),
        ]);
        let ok_res = executor
            .execute("product_delivery", ok_inputs, dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            ok_res.status,
            WorkflowStatus::Completed,
            "passing verification_command must succeed: {:?}",
            ok_res.logs
        );
        assert_eq!(
            ok_res.step_results["verify_repo"].status,
            StepStatus::Completed
        );

        // Failing smoke_test_command in product_build must fail the workflow (no false green).
        let fail_inputs = HashMap::from([
            ("idea".to_string(), VarValue::String("ship feature".into())),
            (
                "smoke_test_command".to_string(),
                VarValue::String("false".into()),
            ),
        ]);
        let fail_res = executor
            .execute("product_build", fail_inputs, dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            fail_res.status,
            WorkflowStatus::Failed,
            "failing smoke_test_command must fail product_build"
        );
    }

    #[tokio::test]
    #[cfg(not(target_os = "windows"))]
    async fn pre_guard_inspects_downstream_command_not_upstream_shell() {
        let dir = tempfile::tempdir().unwrap();

        let dangerous_wf = Workflow {
            name: "pre_guard_shell_block".to_string(),
            description: "pre-guard between echo and rm -rf".to_string(),
            version: "1.0".to_string(),
            author: "test".to_string(),
            category: "test".to_string(),
            inputs: vec![],
            outputs: vec![],
            tags: vec![],
            steps: vec![
                WorkflowStep {
                    id: "step_echo".to_string(),
                    name: "Echo hi".to_string(),
                    description: String::new(),
                    step_type: StepType::Shell {
                        command: "echo hi".to_string(),
                        working_dir: None,
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec![],
                },
                WorkflowStep {
                    id: "guard_safe_cmd".to_string(),
                    name: "Guard safe command".to_string(),
                    description: String::new(),
                    step_type: StepType::Guardrail {
                        name: "no_rm_rf".to_string(),
                        condition: "!tool_input.contains('rm -rf')".to_string(),
                        on_violation: "block".to_string(),
                        severity: "critical".to_string(),
                        description: "Block dangerous rm -rf commands".to_string(),
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec!["step_echo".to_string()],
                },
                WorkflowStep {
                    id: "step_rm".to_string(),
                    name: "Dangerous rm".to_string(),
                    description: String::new(),
                    step_type: StepType::Shell {
                        command: "rm -rf /tmp/x".to_string(),
                        working_dir: None,
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec!["guard_safe_cmd".to_string()],
                },
            ],
        };

        let mut exec = WorkflowExecutor::new();
        exec.register(dangerous_wf);
        let res = exec
            .execute(
                "pre_guard_shell_block",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();

        assert_eq!(
            res.status,
            WorkflowStatus::Failed,
            "pre-guard must inspect downstream `rm -rf /tmp/x`, not upstream `echo hi`"
        );
        assert_eq!(res.step_results["step_echo"].status, StepStatus::Completed);
        assert_eq!(
            res.step_results["guard_safe_cmd"].status,
            StepStatus::Failed
        );
        assert!(
            !matches!(
                res.step_results.get("step_rm").map(|r| r.status),
                Some(StepStatus::Completed)
            ),
            "downstream rm -rf step must not run after pre-guard blocks"
        );

        // Positive control: safe downstream command passes the pre-guard.
        let safe_wf = Workflow {
            name: "pre_guard_shell_allow".to_string(),
            description: "pre-guard allows safe downstream shell".to_string(),
            version: "1.0".to_string(),
            author: "test".to_string(),
            category: "test".to_string(),
            inputs: vec![],
            outputs: vec![],
            tags: vec![],
            steps: vec![
                WorkflowStep {
                    id: "step_echo_1".to_string(),
                    name: "Echo hi".to_string(),
                    description: String::new(),
                    step_type: StepType::Shell {
                        command: "echo hi".to_string(),
                        working_dir: None,
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec![],
                },
                WorkflowStep {
                    id: "guard_safe_cmd".to_string(),
                    name: "Guard safe command".to_string(),
                    description: String::new(),
                    step_type: StepType::Guardrail {
                        name: "no_rm_rf".to_string(),
                        condition: "!tool_input.contains('rm -rf')".to_string(),
                        on_violation: "block".to_string(),
                        severity: "critical".to_string(),
                        description: "Block dangerous rm -rf commands".to_string(),
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec!["step_echo_1".to_string()],
                },
                WorkflowStep {
                    id: "step_echo_2".to_string(),
                    name: "Safe echo".to_string(),
                    description: String::new(),
                    step_type: StepType::Shell {
                        command: "echo safe".to_string(),
                        working_dir: None,
                    },
                    required: true,
                    retry: RetryConfig::default(),
                    timeout_secs: Some(30),
                    depends_on: vec!["guard_safe_cmd".to_string()],
                },
            ],
        };
        exec.register(safe_wf);
        let safe_res = exec
            .execute(
                "pre_guard_shell_allow",
                HashMap::new(),
                dir.path().to_path_buf(),
            )
            .await
            .unwrap();
        assert_eq!(safe_res.status, WorkflowStatus::Completed);
        assert_eq!(
            safe_res.step_results["step_echo_2"].status,
            StepStatus::Completed
        );
    }

    #[tokio::test]
    async fn lowered_pre_agent_guard_between_agents_does_not_reuse_previous_agent_output() {
        let dir = tempfile::tempdir().unwrap();

        // 1. Document-level pre_agent guard: passes before agent1 (current_agent == 'agent1'),
        // then between clean agent1 and agent2 MUST NOT reuse agent1's clean output as agent_output.
        let swl = r#"
version: "1.0"
name: lowered_pre_agent_isolation
agents:
  agent1:
    model: mock-model
  agent2:
    model: mock-model
workflows:
  two_agents:
    type: sequential
    steps:
      - delegate: agent1
      - delegate: agent2
guardrails:
  - name: check_pre
    type: pre_agent
    condition: "current_agent == 'agent1' || !agent_output.contains('password:')"
    on_violation: block
"#;
        let doc = crate::swl::parse_document(swl).unwrap();
        let lowered = crate::swl::lower_document(&doc).unwrap();
        let agent2_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let agent2_calls_clone = std::sync::Arc::clone(&agent2_calls);

        let mut exec = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
            if prompt.contains("SWL agent: agent2") {
                agent2_calls_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("password: leaked_by_agent2".to_string())
            } else {
                Ok("completely clean output from agent1".to_string())
            }
        });
        lowered.register_into(&mut exec);
        let res = exec
            .execute("two_agents", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            res.status,
            WorkflowStatus::Failed,
            "lowered pre_agent guard before agent2 must fail closed on unset agent_output rather than passing on agent1's clean output"
        );
        assert_eq!(
            agent2_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "agent2 must not run when its pre_agent guard blocks"
        );

        // 2. Step-level pre_agent guard directly attached to agent2 after clean agent1.
        let swl_step_pre = r#"
version: "1.0"
name: lowered_step_pre_agent_isolation
agents:
  agent1:
    model: mock-model
  agent2:
    model: mock-model
workflows:
  two_agents_step:
    type: sequential
    steps:
      - delegate: agent1
      - delegate: agent2
        guard:
          name: agent2_pre_check
          type: pre_agent
          condition: "!agent_output.contains('password:')"
          on_violation: block
"#;
        let doc2: crate::swl::SwlDocument = serde_yaml::from_str(swl_step_pre).unwrap();
        let lowered2 = crate::swl::lower_document(&doc2).unwrap();
        let agent2_calls2 = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let agent2_calls2_clone = std::sync::Arc::clone(&agent2_calls2);

        let mut exec2 = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
            if prompt.contains("SWL agent: agent2") {
                agent2_calls2_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("password: leaked".to_string())
            } else {
                Ok("clean agent1".to_string())
            }
        });
        lowered2.register_into(&mut exec2);
        let res2 = exec2
            .execute("two_agents_step", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            res2.status,
            WorkflowStatus::Failed,
            "step-level pre_agent guard before agent2 must not pass using agent1's clean output"
        );
        assert_eq!(agent2_calls2.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn lowered_test_execution_workflow_records_duration_for_timeout_guard() {
        let dir = tempfile::tempdir().unwrap();
        let source = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/workflows/test_execution.swl"
        ));
        let doc = crate::swl::parse_document(source).unwrap();
        let lowered = crate::swl::lower_document(&doc).unwrap();
        let mut exec = WorkflowExecutor::new();
        lowered.register_into(&mut exec);
        let res = exec
            .execute("main_flow", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            res.status,
            WorkflowStatus::Completed,
            "test_execution.swl post_workflow execution_timeout must pass with recorded duration: {:?}",
            res.logs
        );
    }

    #[tokio::test]
    async fn lowered_multi_step_post_agent_guard_named_no_secrets_blocks_step1_before_step2() {
        let dir = tempfile::tempdir().unwrap();
        let swl = r#"
version: "1.0"
name: multi_step_post_agent
agents:
  step1:
    model: mock-model
  step2:
    model: mock-model
workflows:
  two_step:
    type: sequential
    steps:
      - delegate: step1
      - delegate: step2
guardrails:
  - name: no_secrets
    type: post_agent
    condition: "!agent_output.to_lowercase().contains('password:')"
    on_violation: block
"#;
        let doc = crate::swl::parse_document(swl).unwrap();
        let lowered = crate::swl::lower_document(&doc).unwrap();

        // 1. When step1 leaks a secret, `no_secrets` (post_agent without "post_" in its name)
        // must inspect step1's output and block BEFORE step2 executes.
        let step2_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let step2_calls_clone = std::sync::Arc::clone(&step2_calls);
        let mut leak_exec = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
            if prompt.contains("SWL agent: step2") {
                step2_calls_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("clean step2 output".to_string())
            } else {
                Ok("leaked password: secret_from_step1".to_string())
            }
        });
        lowered.clone().register_into(&mut leak_exec);
        let leak_res = leak_exec
            .execute("two_step", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            leak_res.status,
            WorkflowStatus::Failed,
            "post_agent guard named `no_secrets` must inspect step1 and fail the workflow"
        );
        assert_eq!(
            step2_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "step2 must not run when step1 violates post_agent `no_secrets`"
        );

        // 2. When step1 and step2 are both clean, both run and the workflow completes.
        let step2_ok_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let step2_ok_clone = std::sync::Arc::clone(&step2_ok_calls);
        let mut clean_exec = WorkflowExecutor::new().with_llm_handler(move |prompt, _| {
            if prompt.contains("SWL agent: step2") {
                step2_ok_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("clean step2 output".to_string())
            } else {
                Ok("clean step1 output".to_string())
            }
        });
        lowered.register_into(&mut clean_exec);
        let clean_res = clean_exec
            .execute("two_step", HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            clean_res.status,
            WorkflowStatus::Completed,
            "clean 2-step sequential workflow with `post_agent` guard must complete: {:?}",
            clean_res.logs
        );
        assert_eq!(step2_ok_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn truthy_honors_dry_run_prefix_only_when_executor_is_in_dry_run() {
        let mut live_ctx = WorkflowContext::new("/tmp");
        live_ctx.set_var("flag", "(dry-run) llm: pretend true");
        assert!(
            !live_ctx.evaluate_condition("truthy(flag)"),
            "live WorkflowContext must not treat '(dry-run) ' prefix as truthy"
        );

        live_ctx.dry_run = true;
        assert!(
            live_ctx.evaluate_condition("truthy(flag)"),
            "dry-run WorkflowContext must honor '(dry-run) ' prefix"
        );

        let wf_yaml = r#"
name: dry_run_truthy_gate
steps:
  - id: set_fake
    name: Set fake dry-run string
    type: set_var
    var: gate
    value: "(dry-run) forged"
  - id: branch
    name: Branch
    type: condition
    if: "truthy(gate)"
    then: [took_true]
    else: [took_false]
  - id: took_true
    name: True branch
    type: set_var
    var: outcome
    value: "true_branch"
  - id: took_false
    name: False branch
    type: set_var
    var: outcome
    value: "false_branch"
outputs:
  - name: outcome
    from: outcome
"#;

        let mut live_exec = WorkflowExecutor::new();
        live_exec.load_yaml(wf_yaml).unwrap();
        let live_res = live_exec
            .execute("dry_run_truthy_gate", HashMap::new(), PathBuf::from("/tmp"))
            .await
            .unwrap();
        assert!(matches!(
            live_res.get_output("outcome"),
            Some(VarValue::String(v)) if v == "false_branch"
        ));

        let mut dry_exec = WorkflowExecutor::new_dry_run();
        dry_exec.load_yaml(wf_yaml).unwrap();
        let dry_res = dry_exec
            .execute("dry_run_truthy_gate", HashMap::new(), PathBuf::from("/tmp"))
            .await
            .unwrap();
        assert!(matches!(
            dry_res.get_output("outcome"),
            Some(VarValue::String(v)) if v == "true_branch"
        ));
    }
}
