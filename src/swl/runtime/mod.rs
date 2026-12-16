//! SWL Workflow Runtime
//!
//! Executes SWL workflows with agent delegation, tool calling, and state management.

pub mod guarded;
pub use guarded::{GuardedRuntimeBuilder, GuardedSwlRuntime};

use crate::api::tool_calling::extract_tool_calls;
use crate::api::{ApiClient, Message, ThinkingMode};
use crate::errors::Result;
use crate::observability::telemetry::{
    add_tokens_processed, increment_api_requests, record_failure, record_state_transition,
    record_success,
};
use crate::orchestration::workflows::VarValue;
use crate::swl::parser::ast::{
    AgentDefinition, ReduceStage, SwlDocument, WorkflowDefinition, WorkflowType,
};
use crate::swl::state::{StateBackendType, StateManager};
use crate::swl::types::schema::StateSchema;
use crate::tools::ToolRegistry;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn, Span};

/// Workflow execution context with persistent state
#[derive(Debug)]
pub struct ExecutionContext {
    /// Current state values (now using JSON values for richer types)
    pub state: HashMap<String, serde_json::Value>,
    /// Execution trace for telemetry
    pub trace: Vec<ExecutionEvent>,
    /// Start time
    pub start_time: std::time::Instant,
    /// State manager for persistence
    state_manager: Option<StateManager>,
}

impl ExecutionContext {
    pub fn new() -> Self {
        Self {
            state: HashMap::new(),
            trace: Vec::new(),
            start_time: std::time::Instant::now(),
            state_manager: None,
        }
    }

    /// Create a new execution context with state persistence
    pub async fn with_persistence(
        workflow_name: &str,
        backend_type: StateBackendType,
    ) -> Result<Self> {
        let mut state_manager =
            StateManager::from_backend_type(backend_type, workflow_name).await?;

        // Load existing state if available
        if let Err(e) = state_manager.load().await {
            warn!("Failed to load state for '{}': {}", workflow_name, e);
        }

        let state = state_manager.get_all().clone();

        Ok(Self {
            state,
            trace: Vec::new(),
            start_time: std::time::Instant::now(),
            state_manager: Some(state_manager),
        })
    }

    /// Create a new execution context with file-based persistence (default location)
    pub async fn with_file_persistence(workflow_name: &str) -> Result<Self> {
        let base_dir = StateBackendType::default_state_dir();
        Self::with_persistence(workflow_name, StateBackendType::File { base_dir }).await
    }

    /// Set the state schema for validation
    pub fn with_schema(mut self, schema: StateSchema) -> Self {
        if let Some(manager) = self.state_manager.take() {
            self.state_manager = Some(manager.with_schema(schema));
        }
        self
    }

    /// Get a state value as string (backward compatible)
    pub fn get(&self, key: &str) -> Option<String> {
        self.state.get(key).map(|v| {
            if let Some(s) = v.as_str() {
                s.to_string()
            } else {
                // Convert other types to string representation
                v.to_string()
            }
        })
    }

    /// Get a state value as JSON
    pub fn get_json(&self, key: &str) -> Option<&serde_json::Value> {
        self.state.get(key)
    }

    /// Set a state value from string (backward compatible)
    pub fn set(&mut self, key: String, value: String) {
        self.state.insert(key, serde_json::Value::String(value));
        self.mark_dirty();
    }

    /// Set a state value as JSON
    pub fn set_json(&mut self, key: String, value: serde_json::Value) {
        self.state.insert(key, value);
        self.mark_dirty();
    }

    /// Mark state as dirty (needs saving)
    fn mark_dirty(&mut self) {
        if let Some(ref mut manager) = self.state_manager {
            // Update the manager's cache
            if let Err(e) = manager.set_all(self.state.clone()) {
                warn!("Failed to update state manager: {}", e);
            }
        }
    }

    /// Persist state to the backend
    pub async fn persist(&mut self) -> Result<()> {
        if let Some(ref mut manager) = self.state_manager {
            // Sync the manager's cache with our state
            manager.set_all(self.state.clone())?;
            manager.save().await?;
            info!("State persisted successfully");
        }
        Ok(())
    }

    /// Load state from the backend
    pub async fn load(&mut self) -> Result<()> {
        if let Some(ref mut manager) = self.state_manager {
            manager.load().await?;
            self.state = manager.get_all().clone();
            info!("State loaded successfully with {} fields", self.state.len());
        }
        Ok(())
    }

    /// Check if state has a key
    pub fn has(&self, key: &str) -> bool {
        self.state.contains_key(key)
    }

    /// Delete a state key
    pub fn delete(&mut self, key: &str) -> bool {
        let removed = self.state.remove(key).is_some();
        if removed {
            self.mark_dirty();
        }
        removed
    }

    /// Get all state keys
    pub fn keys(&self) -> Vec<&String> {
        self.state.keys().collect()
    }

    /// Export state as JSON string
    pub fn export_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.state).map_err(|e| {
            crate::errors::SelfwareError::Internal(format!("Failed to serialize state: {}", e))
        })
    }
}

impl Default for ExecutionContext {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for ExecutionContext {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            trace: self.trace.clone(),
            start_time: self.start_time,
            state_manager: None, // State manager is not cloned (it's for the primary context)
        }
    }
}

/// Execution event for tracing
#[derive(Debug, Clone)]
pub struct ExecutionEvent {
    pub timestamp: std::time::Instant,
    pub agent: String,
    pub action: String,
    pub duration_ms: u64,
    pub tokens_in: u32,
    pub tokens_out: u32,
}

/// Aggregated telemetry data for an agent
#[derive(Debug, Clone, Default)]
pub struct AgentTelemetry {
    /// Total inference calls made by this agent
    pub total_calls: u64,
    /// Total input tokens consumed
    pub total_tokens_in: u64,
    /// Total output tokens generated
    pub total_tokens_out: u64,
    /// Total latency in milliseconds
    pub total_latency_ms: u64,
    /// Average latency per call (computed)
    pub avg_latency_ms: f64,
}

/// Workflow telemetry summary
#[derive(Debug, Clone, Default)]
pub struct WorkflowTelemetry {
    /// Workflow execution time in milliseconds
    pub workflow_duration_ms: u64,
    /// Per-agent telemetry data
    pub agent_metrics: HashMap<String, AgentTelemetry>,
    /// Total tokens consumed (input + output)
    pub total_tokens: u64,
    /// Total API calls made
    pub total_api_calls: u64,
}

/// Tracks how many `PreTool` / `PostTool` guardrail evaluations actually ran.
#[derive(Debug, Default)]
pub(crate) struct ToolGuardTracker {
    pub(crate) pre_tool_evals: AtomicU64,
    pub(crate) post_tool_evals: AtomicU64,
}

/// SWL Workflow Runtime
pub struct SwlRuntime {
    /// API client for LLM calls
    client: Arc<ApiClient>,
    /// Tool registry for executing tools
    tool_registry: Arc<ToolRegistry>,
    /// Execution context
    context: Arc<Mutex<ExecutionContext>>,
    /// Dry run mode
    dry_run: bool,
    /// Total workflow execution time (updated after each workflow)
    last_workflow_duration_ms: AtomicU64,
    /// Maximum number of tool call iterations per agent execution
    max_tool_iterations: usize,
    /// Workflow name for state persistence
    workflow_name: Option<String>,
    /// Gates every workflow-step tool call the same way the CLI/TUI agent
    /// loop and MCP server do. See `execute_tool_call`.
    safety: Arc<crate::safety::SafetyChecker>,
    /// Optional guardrail enforcer shared with `GuardedSwlRuntime` (or created per
    /// workflow run by `SwlRuntime::execute_workflow`) so every checkpoint runs.
    pub(crate) enforcer: Option<Arc<Mutex<crate::swl::guardrails::GuardrailEnforcer>>>,
    /// Standalone `PreTool` / `PostTool` step guards activated during the active workflow,
    /// paired with the baseline evaluation counter at activation time.
    pub(crate) workflow_tool_guards: Arc<Mutex<Vec<(crate::swl::guardrails::GuardrailDef, u64)>>>,
    /// Counts `PreTool` and `PostTool` evaluations of `workflow_tool_guards`.
    pub(crate) workflow_tool_tracker: Arc<ToolGuardTracker>,
    /// Run-scoped measured token counter for `workflow.budget.max_tokens`.
    pub(crate) budget_tokens_used: Arc<AtomicU64>,
    /// Latched when `budget_max_tokens` is set and an LLM call fails, times out,
    /// or omits provider token usage.
    pub(crate) budget_unmetered_tokens: Arc<AtomicBool>,
    /// Optional token budget limit for the active workflow.
    pub(crate) budget_max_tokens: Option<u64>,
    /// Optional wall-clock deadline for the active workflow.
    pub(crate) budget_deadline: Option<std::time::Instant>,
    /// Optional wall-clock limit in seconds for error reporting.
    pub(crate) budget_max_wall_secs: Option<u64>,
}

const MIN_SWL_TOOL_ITERATIONS: usize = 24;

pub(crate) fn resolve_swl_tool_iterations(agent: &crate::config::AgentConfig) -> usize {
    agent.max_iterations.max(MIN_SWL_TOOL_ITERATIONS)
}

pub(crate) fn resolve_step_client(
    base: &Arc<ApiClient>,
    model: Option<&str>,
    max_tokens: Option<usize>,
    temperature: Option<f32>,
) -> Arc<ApiClient> {
    let base_cfg = base.config();
    let mut cfg = base_cfg.clone();
    let mut changed = false;

    if let Some(raw_model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        if let Some(profile) = base_cfg
            .models
            .get(raw_model)
            .or_else(|| base_cfg.models.values().find(|p| p.model == raw_model))
        {
            if cfg.endpoint != profile.endpoint {
                cfg.endpoint = profile.endpoint.clone();
                changed = true;
            }
            if cfg.model != profile.model {
                cfg.model = profile.model.clone();
                changed = true;
            }
            if cfg.context_length != profile.context_length {
                cfg.context_length = profile.context_length;
                changed = true;
            }
            if cfg.max_tokens != profile.max_tokens {
                cfg.max_tokens = profile.max_tokens;
                changed = true;
            }
            if (cfg.temperature - profile.temperature).abs() > f32::EPSILON {
                cfg.temperature = profile.temperature;
                changed = true;
            }
            if profile.api_key.is_some() && cfg.api_key != profile.api_key {
                cfg.api_key = profile.api_key.clone();
                changed = true;
            }
            if profile.extra_body.is_some() && cfg.extra_body != profile.extra_body {
                cfg.extra_body = profile.extra_body.clone();
                changed = true;
            }
        } else {
            let is_default_alias = raw_model.eq_ignore_ascii_case("default");
            let is_stale_anthropic = crate::api::is_anthropic_endpoint_or_model("", raw_model)
                && !crate::api::is_anthropic_endpoint_or_model(&base_cfg.endpoint, &base_cfg.model);
            let is_single_model_local =
                base_cfg.models.is_empty() && crate::config::is_local_endpoint(&base_cfg.endpoint);
            if !is_default_alias
                && !is_stale_anthropic
                && !is_single_model_local
                && cfg.model != raw_model
            {
                cfg.model = raw_model.to_string();
                changed = true;
            }
        }
    }

    if let Some(mt) = max_tokens.filter(|&v| v > 0) {
        if cfg.max_tokens != mt {
            cfg.max_tokens = mt;
            changed = true;
        }
    }

    if let Some(temp) = temperature {
        if (cfg.temperature - temp).abs() > f32::EPSILON {
            cfg.temperature = temp;
            changed = true;
        }
    }

    if !changed {
        return Arc::clone(base);
    }

    match base.rebuild(&cfg) {
        Ok(rebuilt) => Arc::new(rebuilt),
        Err(err) => {
            tracing::warn!(
                error = %err,
                "Failed to rebuild ApiClient for workflow step overrides; using base client"
            );
            Arc::clone(base)
        }
    }
}

impl SwlRuntime {
    /// Create a new runtime with API client
    pub fn new(client: Arc<ApiClient>) -> Self {
        let safety_config = client.config().safety.clone();
        let computer_config = client.config().computer.clone();
        let tool_registry = Arc::new(ToolRegistry::with_configs(
            Some(&safety_config),
            Some(&computer_config),
        ));
        let max_tool_iterations = resolve_swl_tool_iterations(&client.config().agent);
        Self {
            client,
            tool_registry,
            context: Arc::new(Mutex::new(ExecutionContext::new())),
            dry_run: false,
            last_workflow_duration_ms: AtomicU64::new(0),
            max_tool_iterations,
            workflow_name: None,
            safety: Arc::new(crate::safety::SafetyChecker::new(&safety_config)),
            enforcer: None,
            workflow_tool_guards: Arc::new(Mutex::new(Vec::new())),
            workflow_tool_tracker: Arc::new(ToolGuardTracker::default()),
            budget_tokens_used: Arc::new(AtomicU64::new(0)),
            budget_unmetered_tokens: Arc::new(AtomicBool::new(false)),
            budget_max_tokens: None,
            budget_deadline: None,
            budget_max_wall_secs: None,
        }
    }

    /// Create a new runtime with a custom tool registry
    pub fn with_tool_registry(client: Arc<ApiClient>, tool_registry: Arc<ToolRegistry>) -> Self {
        let max_tool_iterations = resolve_swl_tool_iterations(&client.config().agent);
        let safety_checker = Arc::new(crate::safety::SafetyChecker::new(&client.config().safety));
        Self {
            client,
            tool_registry,
            context: Arc::new(Mutex::new(ExecutionContext::new())),
            dry_run: false,
            last_workflow_duration_ms: AtomicU64::new(0),
            max_tool_iterations,
            workflow_name: None,
            safety: safety_checker,
            enforcer: None,
            workflow_tool_guards: Arc::new(Mutex::new(Vec::new())),
            workflow_tool_tracker: Arc::new(ToolGuardTracker::default()),
            budget_tokens_used: Arc::new(AtomicU64::new(0)),
            budget_unmetered_tokens: Arc::new(AtomicBool::new(false)),
            budget_max_tokens: None,
            budget_deadline: None,
            budget_max_wall_secs: None,
        }
    }

    /// Create a dry-run runtime (no actual LLM calls)
    pub fn new_dry_run() -> Self {
        // For dry-run, we create a minimal config
        let config = crate::config::Config::default();
        let client = Arc::new(ApiClient::new(&config).expect("Failed to create API client"));
        let tool_registry = Arc::new(ToolRegistry::with_configs(
            Some(&config.safety),
            Some(&config.computer),
        ));
        let max_tool_iterations = resolve_swl_tool_iterations(&config.agent);
        Self {
            client,
            tool_registry,
            context: Arc::new(Mutex::new(ExecutionContext::new())),
            dry_run: true,
            last_workflow_duration_ms: AtomicU64::new(0),
            max_tool_iterations,
            workflow_name: None,
            safety: Arc::new(crate::safety::SafetyChecker::new(&config.safety)),
            enforcer: None,
            workflow_tool_guards: Arc::new(Mutex::new(Vec::new())),
            workflow_tool_tracker: Arc::new(ToolGuardTracker::default()),
            budget_tokens_used: Arc::new(AtomicU64::new(0)),
            budget_unmetered_tokens: Arc::new(AtomicBool::new(false)),
            budget_max_tokens: None,
            budget_deadline: None,
            budget_max_wall_secs: None,
        }
    }

    /// Create a runtime with file-based state persistence
    pub async fn with_file_persistence(
        client: Arc<ApiClient>,
        workflow_name: &str,
    ) -> Result<Self> {
        let safety_config = client.config().safety.clone();
        let computer_config = client.config().computer.clone();
        let tool_registry = Arc::new(ToolRegistry::with_configs(
            Some(&safety_config),
            Some(&computer_config),
        ));
        let context = ExecutionContext::with_file_persistence(workflow_name).await?;
        let max_tool_iterations = resolve_swl_tool_iterations(&client.config().agent);

        Ok(Self {
            client,
            tool_registry,
            context: Arc::new(Mutex::new(context)),
            dry_run: false,
            last_workflow_duration_ms: AtomicU64::new(0),
            max_tool_iterations,
            workflow_name: Some(workflow_name.to_string()),
            safety: Arc::new(crate::safety::SafetyChecker::new(&safety_config)),
            enforcer: None,
            workflow_tool_guards: Arc::new(Mutex::new(Vec::new())),
            workflow_tool_tracker: Arc::new(ToolGuardTracker::default()),
            budget_tokens_used: Arc::new(AtomicU64::new(0)),
            budget_unmetered_tokens: Arc::new(AtomicBool::new(false)),
            budget_max_tokens: None,
            budget_deadline: None,
            budget_max_wall_secs: None,
        })
    }

    /// Reset run-scoped workflow tool guard state on a run clone.
    pub(crate) fn reset_workflow_tool_guards(&mut self) {
        self.workflow_tool_guards = Arc::new(Mutex::new(Vec::new()));
        self.workflow_tool_tracker = Arc::new(ToolGuardTracker::default());
    }

    /// Configure run-scoped wall-clock and token budgets from `workflow.budget`.
    pub(crate) fn configure_workflow_budget(&mut self, budget: &crate::workflows::WorkflowBudget) {
        self.budget_tokens_used = Arc::new(AtomicU64::new(0));
        self.budget_unmetered_tokens = Arc::new(AtomicBool::new(false));
        self.budget_max_tokens = budget.max_tokens;
        self.budget_max_wall_secs = budget.max_wall_secs;
        self.budget_deadline = budget
            .max_wall_secs
            .map(|secs| std::time::Instant::now() + std::time::Duration::from_secs(secs));
    }

    /// Run a workflow body future bounded by `budget_max_wall_secs` if configured.
    pub(crate) async fn run_with_wall_budget<F>(
        &self,
        workflow_name: &str,
        fut: F,
    ) -> Result<ExecutionResult>
    where
        F: std::future::Future<Output = Result<ExecutionResult>>,
    {
        if let Some(max_secs) = self.budget_max_wall_secs {
            let remaining = self
                .budget_deadline
                .map(|d| d.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|| std::time::Duration::from_secs(max_secs));
            match tokio::time::timeout(remaining, fut).await {
                Ok(res) => res,
                Err(_) => Err(crate::errors::SelfwareError::Internal(format!(
                    "SWL workflow '{}' exceeded max_wall_secs budget ({}s)",
                    workflow_name, max_secs
                ))),
            }
        } else {
            fut.await
        }
    }

    /// Fail if either wall-clock or measured token budget is exhausted before starting work.
    pub(crate) fn check_budget_before_step(&self) -> Result<()> {
        if let (Some(deadline), Some(max_secs)) = (self.budget_deadline, self.budget_max_wall_secs)
        {
            if std::time::Instant::now() >= deadline {
                return Err(crate::errors::SelfwareError::Internal(format!(
                    "SWL workflow exceeded max_wall_secs budget ({}s)",
                    max_secs
                )));
            }
        }
        if let Some(max_tokens) = self.budget_max_tokens {
            if self.budget_unmetered_tokens.load(Ordering::Relaxed) {
                return Err(crate::errors::SelfwareError::Internal(format!(
                    "SWL workflow cannot continue under max_tokens budget ({}): prior LLM call failed, timed out, or did not report token usage",
                    max_tokens
                )));
            }
            let used = self.budget_tokens_used.load(Ordering::Relaxed);
            if used >= max_tokens {
                return Err(crate::errors::SelfwareError::Internal(format!(
                    "SWL workflow exceeded max_tokens budget ({} >= {})",
                    used, max_tokens
                )));
            }
        }
        Ok(())
    }

    /// Record the active wave concurrency width in state so `args.parallel_count` reflects reality.
    pub(crate) async fn set_parallel_count(&self, count: usize) {
        let mut ctx = self.context.lock().await;
        ctx.set_json(
            "parallel_count".to_string(),
            serde_json::json!(count.max(1)),
        );
    }

    /// Render `{{var}}`, `{{var | default('fallback')}}`, `{{agent.output...}}`, and `{{all_previous}}`.
    pub(crate) fn render_template_string(
        raw: &str,
        state: &HashMap<String, serde_json::Value>,
    ) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(start) = rest.find("{{") {
            out.push_str(&rest[..start]);
            let after_open = &rest[start + 2..];
            let Some(end) = after_open.find("}}") else {
                out.push_str(&rest[start..]);
                return out;
            };
            let expr = after_open[..end].trim();
            let replacement = Self::resolve_template_expr(expr, state);
            out.push_str(&replacement);
            rest = &after_open[end + 2..];
        }
        out.push_str(rest);
        out
    }

    fn resolve_template_expr(expr: &str, state: &HashMap<String, serde_json::Value>) -> String {
        if expr == "all_previous" {
            let mut entries: Vec<(&String, &serde_json::Value)> = state
                .iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "workflow_name" | "parallel_count" | "duration" | "duration_ms"
                    )
                })
                .collect();
            entries.sort_by_key(|(k, _)| *k);
            return entries
                .into_iter()
                .map(|(k, v)| {
                    let s = v
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string());
                    format!("{k}: {s}")
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }

        if let Some((var_part, rest)) = expr.split_once('|') {
            let var_name = var_part.trim();
            if let Some(val) = Self::lookup_state_string(var_name, state) {
                return val;
            }
            let rest = rest.trim();
            if let Some(inner) = rest
                .strip_prefix("default(")
                .and_then(|s| s.strip_suffix(')'))
            {
                return inner
                    .trim()
                    .trim_matches('\'')
                    .trim_matches('"')
                    .to_string();
            }
        }

        if let Some(val) = Self::lookup_state_string(expr, state) {
            return val;
        }

        // Handle `agent.output` or `agent.output.field`
        if let Some((agent_part, _)) = expr.split_once(".output") {
            if let Some(val) = Self::lookup_state_string(agent_part.trim(), state) {
                return val;
            }
        }

        format!("{{{{{expr}}}}}")
    }

    fn lookup_state_string(
        key: &str,
        state: &HashMap<String, serde_json::Value>,
    ) -> Option<String> {
        state.get(key).map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        })
    }

    /// Render a `serde_yaml::Value` step input against workflow state.
    pub(crate) fn render_step_input(
        input: &serde_yaml::Value,
        state: &HashMap<String, serde_json::Value>,
    ) -> String {
        match input {
            serde_yaml::Value::String(s) => Self::render_template_string(s, state),
            serde_yaml::Value::Sequence(seq) => seq
                .iter()
                .map(|item| Self::render_step_input(item, state))
                .collect::<Vec<_>>()
                .join(", "),
            serde_yaml::Value::Mapping(map) => map
                .iter()
                .map(|(k, v)| {
                    let key = k.as_str().map(str::to_string).unwrap_or_else(|| {
                        serde_yaml::to_string(k)
                            .unwrap_or_default()
                            .trim()
                            .to_string()
                    });
                    format!("{key}: {}", Self::render_step_input(v, state))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            serde_yaml::Value::Bool(b) => b.to_string(),
            serde_yaml::Value::Number(n) => n.to_string(),
            serde_yaml::Value::Null => String::new(),
            other => serde_yaml::to_string(other)
                .unwrap_or_default()
                .trim()
                .to_string(),
        }
    }

    /// Prepare an `AggregateStage` (`reduce` or `merge`) agent + rendered input mapping.
    pub(crate) fn prepare_aggregate_stage(
        stage: &crate::swl::parser::ast::AggregateStage,
        doc: &SwlDocument,
    ) -> Option<(String, AgentDefinition, Option<serde_yaml::Value>)> {
        let mut agent = doc.agents.get(&stage.agent)?.clone();
        if let Some(instruction) = &stage.instruction {
            agent.instruction = Some(instruction.clone());
        }
        let input = if stage.inputs.is_empty() {
            None
        } else {
            let mut map = serde_yaml::Mapping::new();
            for key in &stage.inputs {
                map.insert(
                    serde_yaml::Value::String(key.clone()),
                    serde_yaml::Value::String(format!("{{{{{key}}}}}")),
                );
            }
            Some(serde_yaml::Value::Mapping(map))
        };
        Some((stage.agent.clone(), agent, input))
    }

    /// Activate a standalone `PreTool` / `PostTool` step guard for subsequent tool calls.
    pub(crate) async fn activate_workflow_tool_guard(
        &self,
        def: crate::swl::guardrails::GuardrailDef,
    ) {
        use crate::swl::guardrails::GuardrailType;
        let baseline = match def.guardrail_type {
            GuardrailType::PreTool => self
                .workflow_tool_tracker
                .pre_tool_evals
                .load(Ordering::Relaxed),
            GuardrailType::PostTool => self
                .workflow_tool_tracker
                .post_tool_evals
                .load(Ordering::Relaxed),
            _ => 0,
        };
        let mut guards = self.workflow_tool_guards.lock().await;
        if !guards.iter().any(|(existing, _)| existing == &def) {
            guards.push((def, baseline));
        }
    }

    /// Fail closed if any blocking standalone `PreTool` / `PostTool` step guard was
    /// activated during execution but never got evaluated (zero tool calls).
    pub(crate) async fn verify_activated_workflow_tool_guards(&self) -> Result<()> {
        use crate::errors::{SafetyError, SelfwareError};
        use crate::swl::guardrails::{GuardrailType, ViolationAction};

        let pending: Vec<crate::swl::guardrails::GuardrailDef> = {
            let guards = self.workflow_tool_guards.lock().await;
            guards
                .iter()
                .filter_map(|(def, baseline)| {
                    let current = match def.guardrail_type {
                        GuardrailType::PreTool => self
                            .workflow_tool_tracker
                            .pre_tool_evals
                            .load(Ordering::Relaxed),
                        GuardrailType::PostTool => self
                            .workflow_tool_tracker
                            .post_tool_evals
                            .load(Ordering::Relaxed),
                        _ => return None,
                    };
                    (current == *baseline).then(|| def.clone())
                })
                .collect()
        };

        for def in pending {
            let unhosted_ctx = self.build_step_guard_context(None, None).await;
            let _ = self.check_single_tool_guard(&def, &unhosted_ctx).await;
            if matches!(def.on_violation, ViolationAction::Block) {
                return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                    command: format!(
                        "Workflow blocked: {} step guard '{}' was never evaluated",
                        def.guardrail_type, def.name
                    ),
                    reason: format!(
                        "workflow completed with zero tool calls; blocking {} step guard cannot be bypassed",
                        def.guardrail_type
                    ),
                }));
            }
            warn!(
                "Non-blocking {} step guard '{}' was never evaluated (zero tool calls)",
                def.guardrail_type, def.name
            );
        }
        Ok(())
    }

    /// Attach a guardrail enforcer for pre/post tool evaluation.
    pub(crate) fn with_enforcer(
        mut self,
        enforcer: Arc<Mutex<crate::swl::guardrails::GuardrailEnforcer>>,
    ) -> Self {
        self.enforcer = Some(enforcer);
        self
    }

    /// Set the maximum number of tool iterations per agent execution
    pub fn with_max_tool_iterations(mut self, max: usize) -> Self {
        self.max_tool_iterations = max;
        self
    }

    /// Execute a workflow from a document with state persistence and guardrail enforcement
    pub async fn execute_workflow(
        &self,
        doc: &SwlDocument,
        workflow_name: &str,
        inputs: HashMap<String, VarValue>,
    ) -> Result<ExecutionResult> {
        use crate::errors::{SafetyError, SelfwareError};
        use crate::swl::guardrails::{GuardrailEnforcer, GuardrailType};

        info!("Executing workflow: {}", workflow_name);

        // Find the workflow first so we can validate & register document + step guardrails
        let workflow = doc.workflows.get(workflow_name).ok_or_else(|| {
            SelfwareError::Internal(format!(
                "Workflow '{}' not found in document",
                workflow_name
            ))
        })?;

        // Build a per-run enforcer registering document guardrails and validating all step guards
        let mut raw_enforcer = GuardrailEnforcer::new();
        raw_enforcer.try_register_guardrails(&doc.guardrails)?;
        let mut step_guards = guarded::WorkflowStepGuards::default();
        guarded::validate_and_collect_workflow_step_guards(
            &raw_enforcer,
            &workflow.steps,
            workflow_name,
            &mut step_guards,
        )?;
        if let Some(parallel) = workflow.map.as_ref().and_then(|m| m.parallel.as_ref()) {
            guarded::validate_and_collect_workflow_step_guards(
                &raw_enforcer,
                &parallel.branches,
                workflow_name,
                &mut step_guards,
            )?;
        }

        let mut run = self.clone();
        run.workflow_name = Some(workflow_name.to_string());
        run.enforcer = Some(Arc::new(Mutex::new(raw_enforcer)));
        run.reset_workflow_tool_guards();
        run.configure_workflow_budget(&workflow.budget);

        // Record workflow start time for telemetry
        let workflow_start = std::time::Instant::now();
        record_state_transition("idle", "executing_workflow");

        // Initialize context with inputs and state schema defaults
        run.initialize_workflow_context(doc, &inputs).await;

        // Pre-workflow guardrail check (document-level + active-workflow step guards)
        let pre_ctx = run
            .build_step_guard_context_with_inputs(None, None, Some(&inputs))
            .await;
        run.enforce_enforcer_checkpoint(
            GuardrailType::PreWorkflow,
            &pre_ctx,
            &format!(
                "Workflow '{}' blocked by pre-workflow guardrails",
                workflow_name
            ),
        )
        .await?;
        for def in &step_guards.pre_workflow {
            run.enforce_guardrail_def(def, &pre_ctx).await?;
        }

        // Execute based on workflow type, bounded by workflow.budget.max_wall_secs if set
        let result = run
            .run_with_wall_budget(workflow_name, async {
                match workflow.workflow_type {
                    WorkflowType::Sequential => run.execute_sequential(doc, workflow).await,
                    WorkflowType::Parallel => run.execute_parallel(doc, workflow).await,
                    WorkflowType::MapReduce => run.execute_map_reduce(doc, workflow).await,
                    WorkflowType::Conditional => run.execute_conditional(doc, workflow).await,
                }
            })
            .await;

        // Record elapsed duration BEFORE post-workflow guardrails run
        let elapsed = workflow_start.elapsed();
        let duration_ms = elapsed.as_millis() as u64;
        let duration_json = match doc
            .state
            .as_ref()
            .and_then(|s| s.get_field("duration"))
            .map(|f| &f.field_type)
        {
            Some(crate::swl::types::schema::FieldType::Integer) => {
                serde_json::json!(elapsed.as_secs())
            }
            _ => serde_json::json!(elapsed.as_secs_f64()),
        };
        let record_duration_ms = doc
            .state
            .as_ref()
            .is_none_or(|s| s.has_field("duration_ms"));
        self.last_workflow_duration_ms
            .store(duration_ms, Ordering::Relaxed);
        {
            let mut ctx = self.context.lock().await;
            ctx.set_json("duration".to_string(), duration_json);
            if record_duration_ms {
                ctx.set_json("duration_ms".to_string(), serde_json::json!(duration_ms));
            }
        }

        // Persist state after workflow execution
        if let Err(e) = self.persist_state().await {
            warn!("Failed to persist workflow state: {}", e);
        }

        let exec_result = match result {
            Ok(res) => res,
            Err(err) => {
                record_state_transition("executing_workflow", "failed");
                record_failure("workflow execution failed");
                return Err(err);
            }
        };

        // Fail closed if any blocking standalone pre_tool / post_tool step guard was
        // activated during execution but never evaluated (zero tool calls).
        run.verify_activated_workflow_tool_guards().await?;

        // Post-workflow guardrail check (document-level + active-workflow step guards)
        let post_ctx = run.build_step_guard_context(None, None).await;
        if let Some(enforcer_arc) = &run.enforcer {
            let summary = {
                let enforcer = enforcer_arc.lock().await;
                enforcer
                    .check(GuardrailType::PostWorkflow, &post_ctx)
                    .await?
            };
            if summary.should_block() {
                let names: Vec<&str> = summary
                    .blocking_violations()
                    .iter()
                    .map(|v| v.guardrail_name.as_str())
                    .collect();
                record_state_transition("executing_workflow", "failed");
                record_failure("post-workflow guardrail blocked");
                return Err(SelfwareError::Safety(
                    SafetyError::DangerousCommandPattern {
                        description: format!(
                            "post-workflow guardrail blocked: {}",
                            names.join(", ")
                        ),
                    },
                ));
            }
        }
        for def in &step_guards.post_workflow {
            let summary = {
                let enforcer_arc = run.enforcer.as_ref().expect("run enforcer initialized");
                let enforcer = enforcer_arc.lock().await;
                enforcer.check_single(def, &post_ctx).await
            };
            if summary.should_block() {
                record_state_transition("executing_workflow", "failed");
                record_failure("post-workflow guardrail blocked");
                return Err(SelfwareError::Safety(
                    SafetyError::DangerousCommandPattern {
                        description: format!("post-workflow guardrail blocked: {}", def.name),
                    },
                ));
            }
        }

        if exec_result.status == ExecutionStatus::Completed {
            record_state_transition("executing_workflow", "completed");
            record_success();
        } else {
            record_state_transition("executing_workflow", "failed");
            record_failure("workflow execution failed");
        }

        Ok(exec_result)
    }

    /// Initialize context with workflow inputs and state schema defaults
    pub(crate) async fn initialize_workflow_context(
        &self,
        doc: &SwlDocument,
        inputs: &HashMap<String, VarValue>,
    ) {
        {
            let mut ctx = self.context.lock().await;
            for (k, v) in inputs {
                match serde_json::to_value(v) {
                    Ok(json_val) => ctx.set_json(k.clone(), json_val),
                    Err(_) => {
                        let value = v.as_string().unwrap_or_else(|| format!("{v:?}"));
                        ctx.set(k.clone(), value);
                    }
                }
            }
        }

        if let Some(ref schema) = doc.state {
            let mut ctx = self.context.lock().await;
            for field in &schema.fields {
                if !ctx.has(&field.name) {
                    if let Some(ref default) = field.default {
                        if let Ok(json_value) = serde_json::to_value(default) {
                            ctx.set_json(field.name.clone(), json_value);
                        }
                    }
                }
            }
        }
    }

    /// Persist the current execution context state
    pub async fn persist_state(&self) -> Result<()> {
        let mut ctx = self.context.lock().await;
        ctx.persist().await
    }

    /// Load state from persistence
    pub async fn load_state(&self) -> Result<()> {
        let mut ctx = self.context.lock().await;
        ctx.load().await
    }

    /// Build a guardrail evaluation context from current state for step-level guards.
    async fn build_step_guard_context(
        &self,
        agent_name: Option<&str>,
        agent_output: Option<&str>,
    ) -> crate::swl::guardrails::GuardrailContext {
        self.build_step_guard_context_with_inputs(agent_name, agent_output, None)
            .await
    }

    async fn build_step_guard_context_with_inputs(
        &self,
        agent_name: Option<&str>,
        agent_output: Option<&str>,
        workflow_inputs: Option<&HashMap<String, VarValue>>,
    ) -> crate::swl::guardrails::GuardrailContext {
        let ctx = self.context.lock().await;
        let mut guard_ctx = crate::swl::guardrails::GuardrailContext::new();
        for (k, v) in &ctx.state {
            guard_ctx = guard_ctx.with_state(k.clone(), v.clone());
            if let Some(s) = v.as_str() {
                guard_ctx.agent_outputs.insert(k.clone(), s.to_string());
            }
        }
        if let Some(wf) = &self.workflow_name {
            guard_ctx = guard_ctx.with_state("workflow_name", wf.clone());
        }
        if let Some(name) = agent_name {
            guard_ctx = guard_ctx.with_current_agent(name);
        }
        if let (Some(name), Some(out)) = (agent_name, agent_output) {
            guard_ctx = guard_ctx.with_agent_output(name, out);
        }
        if let Some(inputs) = workflow_inputs {
            for (key, value) in inputs {
                let json_value = serde_json::to_value(value).unwrap_or_default();
                guard_ctx = guard_ctx.with_workflow_input(key.clone(), json_value);
            }
        }
        guard_ctx
            .state
            .entry("parallel_count".to_string())
            .or_insert_with(|| serde_json::json!(1));
        guard_ctx
    }

    async fn enforce_enforcer_checkpoint(
        &self,
        guardrail_type: crate::swl::guardrails::GuardrailType,
        context: &crate::swl::guardrails::GuardrailContext,
        blocked_command: &str,
    ) -> Result<()> {
        use crate::errors::{SafetyError, SelfwareError};
        let Some(enforcer_arc) = &self.enforcer else {
            return Ok(());
        };
        let summary = {
            let enforcer = enforcer_arc.lock().await;
            enforcer.check(guardrail_type, context).await?
        };
        if summary.should_block() {
            let names: Vec<&str> = summary
                .blocking_violations()
                .iter()
                .map(|v| v.guardrail_name.as_str())
                .collect();
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!("{blocked_command}: {}", names.join(", ")),
                reason: format!("{} blocking violation(s)", names.len()),
            }));
        }
        Ok(())
    }

    async fn build_step_guard_def(
        &self,
        guard: &crate::swl::parser::ast::Guardrail,
        default_type: crate::swl::guardrails::GuardrailType,
        fallback_name: &str,
    ) -> Result<crate::swl::guardrails::GuardrailDef> {
        if let Some(enforcer_arc) = &self.enforcer {
            let enforcer = enforcer_arc.lock().await;
            enforcer.build_step_guardrail_def(guard, default_type, fallback_name)
        } else {
            let enforcer = crate::swl::guardrails::GuardrailEnforcer::new();
            enforcer.build_step_guardrail_def(guard, default_type, fallback_name)
        }
    }

    /// Evaluate a pre-validated `GuardrailDef` in `SwlRuntime`, failing closed on `Block`.
    async fn enforce_guardrail_def(
        &self,
        def: &crate::swl::guardrails::GuardrailDef,
        guard_ctx: &crate::swl::guardrails::GuardrailContext,
    ) -> Result<()> {
        use crate::errors::{SafetyError, SelfwareError};
        use crate::swl::guardrails::GuardrailEnforcer;

        let summary = if let Some(enforcer_arc) = &self.enforcer {
            let enforcer = enforcer_arc.lock().await;
            enforcer.check_single(def, guard_ctx).await
        } else {
            let enforcer = GuardrailEnforcer::new();
            enforcer.check_single(def, guard_ctx).await
        };

        if summary.should_block() {
            let names: Vec<&str> = summary
                .blocking_violations()
                .iter()
                .map(|v| v.guardrail_name.as_str())
                .collect();
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!("Step guard '{}' blocked execution", names.join(", ")),
                reason: format!("{} blocking violation(s)", names.len()),
            }));
        }
        Ok(())
    }

    /// Enforce a standalone `ResolvedStep::Guard` at the checkpoint its type names.
    async fn enforce_standalone_step_guard(
        &self,
        guard: &crate::swl::parser::ast::Guardrail,
        default_type: crate::swl::guardrails::GuardrailType,
        fallback_name: &str,
        prior_agents: &[(String, String)],
        next_agent: Option<&str>,
    ) -> Result<()> {
        use crate::swl::guardrails::GuardrailType;

        let def = self
            .build_step_guard_def(guard, default_type, fallback_name)
            .await?;

        match def.guardrail_type {
            // Enforced at workflow start/end in `execute_workflow`.
            GuardrailType::PreWorkflow | GuardrailType::PostWorkflow => Ok(()),
            // Activated for subsequent tool calls; fails closed if never evaluated.
            GuardrailType::PreTool | GuardrailType::PostTool => {
                self.activate_workflow_tool_guard(def).await;
                Ok(())
            }
            // Pre-agent barrier: never pass a prior agent's output as `agent_output`.
            GuardrailType::PreAgent => {
                let ctx = self.build_step_guard_context(next_agent, None).await;
                self.enforce_guardrail_def(&def, &ctx).await
            }
            // Post-agent barrier: evaluate against EVERY prior agent output in
            // deterministic order, failing the workflow if ANY output violates.
            GuardrailType::PostAgent => {
                if prior_agents.is_empty() {
                    let ctx = self.build_step_guard_context(None, None).await;
                    self.enforce_guardrail_def(&def, &ctx).await
                } else {
                    for (agent_name, agent_output) in prior_agents {
                        let ctx = self
                            .build_step_guard_context(Some(agent_name), Some(agent_output))
                            .await;
                        self.enforce_guardrail_def(&def, &ctx).await?;
                    }
                    Ok(())
                }
            }
        }
    }

    async fn execute_resolved_agent_step(
        &self,
        agent_name: &str,
        agent: &AgentDefinition,
        step_guard: Option<&crate::swl::parser::ast::Guardrail>,
        action: Option<&str>,
        input: Option<&serde_yaml::Value>,
        dry_run_label: &str,
    ) -> Result<Option<String>> {
        use crate::swl::guardrails::GuardrailType;

        self.check_budget_before_step()?;

        let step_guard_def = match step_guard {
            Some(guard) => Some(
                self.build_step_guard_def(
                    guard,
                    GuardrailType::PostAgent,
                    &format!("{agent_name}_step_guard"),
                )
                .await?,
            ),
            None => None,
        };

        // Pre-agent step guard
        if let Some(def) = step_guard_def
            .as_ref()
            .filter(|d| matches!(d.guardrail_type, GuardrailType::PreAgent))
        {
            let ctx = self.build_step_guard_context(Some(agent_name), None).await;
            self.enforce_guardrail_def(def, &ctx).await?;
        }

        // Document-level pre-agent guardrails on the active enforcer
        let pre_ctx = self.build_step_guard_context(Some(agent_name), None).await;
        self.enforce_enforcer_checkpoint(
            GuardrailType::PreAgent,
            &pre_ctx,
            &format!("Agent '{}' blocked by pre-agent guardrails", agent_name),
        )
        .await?;

        let step_tool_guard = step_guard_def.as_ref().filter(|d| {
            matches!(
                d.guardrail_type,
                GuardrailType::PreTool | GuardrailType::PostTool
            )
        });

        if self.dry_run {
            println!(
                "   [DRY-RUN] Would execute agent{}: {}",
                dry_run_label, agent_name
            );
            let dry_out = self
                .execute_agent_with_step_guard_and_input(
                    agent_name,
                    agent,
                    step_tool_guard,
                    action,
                    input,
                )
                .await?;
            let post_ctx = self
                .build_step_guard_context(Some(agent_name), Some(&dry_out))
                .await;
            self.enforce_enforcer_checkpoint(
                GuardrailType::PostAgent,
                &post_ctx,
                &format!("Agent '{}' blocked by post-agent guardrails", agent_name),
            )
            .await?;
            if let Some(def) = step_guard_def
                .as_ref()
                .filter(|d| matches!(d.guardrail_type, GuardrailType::PostAgent))
            {
                self.enforce_guardrail_def(def, &post_ctx).await?;
            }
            return Ok(None);
        }

        let output = self
            .execute_agent_with_step_guard_and_input(
                agent_name,
                agent,
                step_tool_guard,
                action,
                input,
            )
            .await?;
        {
            let mut ctx = self.context.lock().await;
            ctx.set(agent_name.to_string(), output.clone());
            if let Some(output_key) = &agent.output_key {
                ctx.set(output_key.clone(), output.clone());
            }
        }

        let post_ctx = self
            .build_step_guard_context(Some(agent_name), Some(&output))
            .await;
        self.enforce_enforcer_checkpoint(
            GuardrailType::PostAgent,
            &post_ctx,
            &format!("Agent '{}' blocked by post-agent guardrails", agent_name),
        )
        .await?;

        if let Some(def) = step_guard_def
            .as_ref()
            .filter(|d| matches!(d.guardrail_type, GuardrailType::PostAgent))
        {
            self.enforce_guardrail_def(def, &post_ctx).await?;
        }

        Ok(Some(output))
    }

    #[allow(clippy::type_complexity)]
    fn execute_resolved_steps_parallel<'a>(
        &'a self,
        steps: &'a [guarded::ResolvedStep],
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<(ExecutionStatus, Vec<(String, String)>)>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            use crate::swl::guardrails::GuardrailType;

            let stages = guarded::plan_parallel_stages(steps);
            let mut all_outputs: Vec<(String, String)> = Vec::new();
            let mut last_wave_outputs: Vec<(String, String)> = Vec::new();

            for (stage_idx, stage) in stages.iter().enumerate() {
                match stage {
                    guarded::ParallelStage::Guard(guard) => {
                        let default_type = if last_wave_outputs.is_empty() {
                            GuardrailType::PreAgent
                        } else {
                            GuardrailType::PostAgent
                        };
                        if matches!(default_type, GuardrailType::PreAgent) {
                            if let Some(guarded::ParallelStage::Wave(next_wave)) =
                                stages.get(stage_idx + 1)
                            {
                                self.set_parallel_count(guarded::wave_branch_width(next_wave))
                                    .await;
                            }
                        }
                        let next_agent = stages.get(stage_idx + 1).and_then(|s| match s {
                            guarded::ParallelStage::Wave(wave) if wave.len() == 1 => {
                                match wave[0] {
                                    guarded::ResolvedStep::Agent { name, .. } => {
                                        Some(name.as_str())
                                    }
                                    _ => None,
                                }
                            }
                            _ => None,
                        });
                        self.enforce_standalone_step_guard(
                            guard,
                            default_type,
                            &format!("parallel_guard_{stage_idx}"),
                            &last_wave_outputs,
                            next_agent,
                        )
                        .await?;
                    }
                    guarded::ParallelStage::Wave(wave_steps) => {
                        self.set_parallel_count(guarded::wave_branch_width(wave_steps))
                            .await;

                        if self.dry_run {
                            let mut wave_outputs = Vec::new();
                            for step in wave_steps {
                                match step {
                                    guarded::ResolvedStep::Agent {
                                        name,
                                        agent,
                                        guard,
                                        action,
                                        input,
                                    } => {
                                        self.execute_resolved_agent_step(
                                            name,
                                            agent,
                                            guard.as_ref(),
                                            action.as_deref(),
                                            input.as_ref(),
                                            " (parallel)",
                                        )
                                        .await?;
                                        wave_outputs.push((
                                            name.clone(),
                                            format!("[DRY-RUN] Agent {} output", name),
                                        ));
                                    }
                                    guarded::ResolvedStep::Parallel(branches) => {
                                        let (status, branch_outs) =
                                            self.execute_resolved_steps_parallel(branches).await?;
                                        if status != ExecutionStatus::Completed {
                                            return Ok((status, all_outputs));
                                        }
                                        wave_outputs.extend(branch_outs);
                                    }
                                    guarded::ResolvedStep::Guard(_) => {}
                                }
                            }
                            all_outputs.extend(wave_outputs.iter().cloned());
                            last_wave_outputs = wave_outputs;
                            continue;
                        }

                        let mut handles = Vec::with_capacity(wave_steps.len());
                        for step in wave_steps {
                            let runtime = self.clone();
                            match step {
                                guarded::ResolvedStep::Agent {
                                    name,
                                    agent,
                                    guard,
                                    action,
                                    input,
                                } => {
                                    let agent_name = name.clone();
                                    let agent_def = (**agent).clone();
                                    let step_guard = guard.clone();
                                    let step_action = action.clone();
                                    let step_input = input.clone();
                                    handles.push(crate::tools::workspace_root::spawn(async move {
                                        let output = runtime
                                            .execute_resolved_agent_step(
                                                &agent_name,
                                                &agent_def,
                                                step_guard.as_ref(),
                                                step_action.as_deref(),
                                                step_input.as_ref(),
                                                " (parallel)",
                                            )
                                            .await?
                                            .unwrap_or_default();
                                        Ok::<Vec<(String, String)>, crate::errors::SelfwareError>(
                                            vec![(agent_name, output)],
                                        )
                                    }));
                                }
                                guarded::ResolvedStep::Parallel(branches) => {
                                    let cloned_branches = branches.clone();
                                    handles.push(crate::tools::workspace_root::spawn(async move {
                                        let (_, branch_outs) = runtime
                                            .execute_resolved_steps_parallel(&cloned_branches)
                                            .await?;
                                        Ok::<Vec<(String, String)>, crate::errors::SelfwareError>(
                                            branch_outs,
                                        )
                                    }));
                                }
                                guarded::ResolvedStep::Guard(_) => {}
                            }
                        }

                        let wave_outputs = guarded::collect_wave_outputs_ordered(handles).await?;
                        all_outputs.extend(wave_outputs.iter().cloned());
                        last_wave_outputs = wave_outputs;
                    }
                }
            }

            Ok((ExecutionStatus::Completed, all_outputs))
        })
    }

    async fn execute_resolved_steps_sequential(
        &self,
        steps: &[guarded::ResolvedStep],
        outputs: &mut HashMap<String, String>,
    ) -> Result<ExecutionStatus> {
        use crate::swl::guardrails::GuardrailType;

        let mut last_agents: Vec<(String, String)> = Vec::new();
        for (idx, step) in steps.iter().enumerate() {
            match step {
                guarded::ResolvedStep::Agent {
                    name,
                    agent,
                    guard,
                    action,
                    input,
                } => {
                    self.set_parallel_count(1).await;
                    if let Some(output) = self
                        .execute_resolved_agent_step(
                            name,
                            agent,
                            guard.as_ref(),
                            action.as_deref(),
                            input.as_ref(),
                            "",
                        )
                        .await?
                    {
                        outputs.insert(name.clone(), output.clone());
                        last_agents = vec![(name.clone(), output)];
                    } else {
                        last_agents =
                            vec![(name.clone(), format!("[DRY-RUN] Agent {} output", name))];
                    }
                }
                guarded::ResolvedStep::Parallel(branches) => {
                    let (status, branch_outputs) =
                        self.execute_resolved_steps_parallel(branches).await?;
                    if !self.dry_run {
                        for (k, v) in &branch_outputs {
                            outputs.insert(k.clone(), v.clone());
                        }
                    }
                    last_agents = branch_outputs;
                    if status != ExecutionStatus::Completed {
                        return Ok(status);
                    }
                }
                guarded::ResolvedStep::Guard(guard) => {
                    let default_type = if last_agents.is_empty() {
                        GuardrailType::PreAgent
                    } else {
                        GuardrailType::PostAgent
                    };
                    let next_agent = steps.get(idx + 1).and_then(|s| match s {
                        guarded::ResolvedStep::Agent { name, .. } => Some(name.as_str()),
                        _ => None,
                    });
                    self.enforce_standalone_step_guard(
                        guard,
                        default_type,
                        &format!("step_guard_{idx}"),
                        &last_agents,
                        next_agent,
                    )
                    .await?;
                }
            }
        }
        Ok(ExecutionStatus::Completed)
    }

    /// Execute agents in sequence
    async fn execute_sequential(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
    ) -> Result<ExecutionResult> {
        debug!("Executing sequential workflow");
        let workflow_start = std::time::Instant::now();

        let mut outputs = HashMap::new();

        // Execute declared workflow steps in order, falling back to `doc.agents` when `steps` is empty.
        let steps = guarded::resolve_workflow_steps(doc, workflow)?;
        let status = self
            .execute_resolved_steps_sequential(&steps, &mut outputs)
            .await?;

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status,
            outputs,
            duration_ms,
        })
    }

    /// Execute agents in parallel
    async fn execute_parallel(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
    ) -> Result<ExecutionResult> {
        debug!("Executing parallel workflow");
        let workflow_start = std::time::Instant::now();

        let steps = guarded::resolve_workflow_steps(doc, workflow)?;
        let (status, ordered_outputs) = self.execute_resolved_steps_parallel(&steps).await?;
        let mut outputs: HashMap<String, String> = if self.dry_run {
            HashMap::new()
        } else {
            ordered_outputs.into_iter().collect()
        };
        if status == ExecutionStatus::Completed {
            if let Some(merge) = &workflow.merge {
                if let Some((merge_name, merge_agent, merge_input)) =
                    Self::prepare_aggregate_stage(merge, doc)
                {
                    self.set_parallel_count(1).await;
                    if let Some(merge_out) = self
                        .execute_resolved_agent_step(
                            &merge_name,
                            &merge_agent,
                            None,
                            None,
                            merge_input.as_ref(),
                            " (merge)",
                        )
                        .await?
                    {
                        outputs.insert(merge_name, merge_out);
                    }
                }
            }
        }
        let duration_ms = if self.dry_run {
            0
        } else {
            workflow_start.elapsed().as_millis() as u64
        };

        Ok(ExecutionResult {
            status,
            outputs,
            duration_ms,
        })
    }

    /// Execute map-reduce workflow
    async fn execute_map_reduce(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
    ) -> Result<ExecutionResult> {
        debug!("Executing map-reduce workflow");
        let workflow_start = std::time::Instant::now();

        // Map phase: execute declared map targets/branches in parallel
        let map_steps = guarded::resolve_workflow_steps(doc, workflow)?;
        let (map_status, ordered_map_outputs) =
            self.execute_resolved_steps_parallel(&map_steps).await?;
        let mut map_outputs: HashMap<String, String> = if self.dry_run {
            HashMap::new()
        } else {
            ordered_map_outputs.into_iter().collect()
        };

        // Reduce phase: honor the configured reduce stage (`instruction` + `inputs`).
        if map_status == ExecutionStatus::Completed {
            match &workflow.reduce {
                Some(crate::swl::parser::ast::ReduceStage::Aggregate(agg)) => {
                    if let Some((reduce_name, reduce_agent, reduce_input)) =
                        Self::prepare_aggregate_stage(agg, doc)
                    {
                        self.set_parallel_count(1).await;
                        if let Some(reduce_output) = self
                            .execute_resolved_agent_step(
                                &reduce_name,
                                &reduce_agent,
                                None,
                                None,
                                reduce_input.as_ref(),
                                " (reduce)",
                            )
                            .await?
                        {
                            map_outputs.insert(reduce_name, reduce_output);
                        }
                    }
                }
                Some(crate::swl::parser::ast::ReduceStage::Code(_)) => {
                    return Err(crate::errors::SelfwareError::Internal(
                        "ReduceStage::Code is not supported by SwlRuntime; use an aggregate reduce agent instead"
                            .to_string(),
                    ));
                }
                None => {}
            }
        }

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status: map_status,
            outputs: map_outputs,
            duration_ms,
        })
    }

    /// Execute conditional workflow
    async fn execute_conditional(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
    ) -> Result<ExecutionResult> {
        use crate::swl::guardrails::GuardrailType;

        debug!("Executing conditional workflow");
        let workflow_start = std::time::Instant::now();

        let steps = guarded::resolve_workflow_steps(doc, workflow)?;
        let mut idx = 0;

        while idx < steps.len() {
            if let guarded::ResolvedStep::Guard(guard) = &steps[idx] {
                let next_agent = steps.get(idx + 1).and_then(|s| match s {
                    guarded::ResolvedStep::Agent { name, .. } => Some(name.as_str()),
                    _ => None,
                });
                self.enforce_standalone_step_guard(
                    guard,
                    GuardrailType::PreAgent,
                    &format!("cond_pre_guard_{idx}"),
                    &[],
                    next_agent,
                )
                .await?;
                idx += 1;
            } else {
                break;
            }
        }

        if idx < steps.len() {
            let mut condition_key: Option<String> = None;
            let condition_result = match &steps[idx] {
                guarded::ResolvedStep::Agent {
                    name,
                    agent,
                    guard,
                    action,
                    input,
                } => {
                    self.set_parallel_count(1).await;
                    let out = self
                        .execute_resolved_agent_step(
                            name,
                            agent,
                            guard.as_ref(),
                            action.as_deref(),
                            input.as_ref(),
                            " (condition)",
                        )
                        .await?;
                    condition_key = Some(name.clone());
                    if self.dry_run {
                        "true".to_string()
                    } else {
                        out.unwrap_or_default()
                    }
                }
                guarded::ResolvedStep::Parallel(branches) => {
                    let (_, outs) = self.execute_resolved_steps_parallel(branches).await?;
                    if let Some((k, _)) = outs.first() {
                        condition_key = Some(k.clone());
                    }
                    if self.dry_run {
                        "true".to_string()
                    } else {
                        outs.first().map(|(_, v)| v.clone()).unwrap_or_default()
                    }
                }
                guarded::ResolvedStep::Guard(_) => String::new(),
            };

            let mut outputs = HashMap::new();
            if let Some(key) = condition_key {
                outputs.insert(key, condition_result.clone());
            }

            if guarded::condition_result_is_true(&condition_result) {
                let status = self
                    .execute_resolved_steps_sequential(&steps[idx + 1..], &mut outputs)
                    .await?;
                let duration_ms = workflow_start.elapsed().as_millis() as u64;
                return Ok(ExecutionResult {
                    status,
                    outputs,
                    duration_ms,
                });
            }

            let duration_ms = workflow_start.elapsed().as_millis() as u64;
            return Ok(ExecutionResult {
                status: ExecutionStatus::Completed,
                outputs,
                duration_ms,
            });
        }

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status: ExecutionStatus::Completed,
            outputs: HashMap::new(),
            duration_ms,
        })
    }

    /// Execute a single agent with tool support and optional step-level `PreTool`/`PostTool` guard.
    #[allow(dead_code)]
    pub(crate) async fn execute_agent_with_step_guard(
        &self,
        name: &str,
        agent: &AgentDefinition,
        step_tool_guard: Option<&crate::swl::guardrails::GuardrailDef>,
    ) -> Result<String> {
        self.execute_agent_with_step_guard_and_input(name, agent, step_tool_guard, None, None)
            .await
    }

    /// Execute a single agent (or `action: echo` log step) with optional step input & tool guard.
    pub(crate) async fn execute_agent_with_step_guard_and_input(
        &self,
        name: &str,
        agent: &AgentDefinition,
        step_tool_guard: Option<&crate::swl::guardrails::GuardrailDef>,
        action: Option<&str>,
        input: Option<&serde_yaml::Value>,
    ) -> Result<String> {
        use crate::errors::{SafetyError, SelfwareError};

        info!("Executing agent: {}", name);

        let agent_tracker = ToolGuardTracker::default();

        if action == Some("echo") {
            let state_snapshot = { self.context.lock().await.state.clone() };
            let echo_msg = input
                .map(|val| Self::render_step_input(val, &state_snapshot))
                .or_else(|| agent.instruction.clone())
                .unwrap_or_default();
            info!("[SWL echo] {}: {}", name, echo_msg);
            self.verify_unhosted_step_tool_guard(name, step_tool_guard, &agent_tracker)
                .await?;
            return Ok(echo_msg);
        }

        self.check_budget_before_step()?;

        if self.dry_run {
            self.verify_unhosted_step_tool_guard(name, step_tool_guard, &agent_tracker)
                .await?;
            return Ok(format!("[DRY-RUN] Agent {} output", name));
        }

        // Get available tools for this agent
        let available_tools = self.get_agent_tools(agent);

        // Build system prompt with tool definitions
        let system_prompt = self.build_system_prompt(agent, &available_tools);

        // Build the initial user message from instruction + rendered step input
        let mut user_prompt = agent
            .instruction
            .clone()
            .unwrap_or_else(|| "Complete the task.".to_string());
        if let Some(step_input) = input {
            let state_snapshot = { self.context.lock().await.state.clone() };
            let rendered_input = Self::render_step_input(step_input, &state_snapshot);
            if !rendered_input.trim().is_empty() {
                user_prompt.push_str("\n\nContext:\n");
                user_prompt.push_str(&rendered_input);
            }
        }

        // Resolve per-agent client (model, max_tokens, temperature) against user config
        let (agent_model, agent_max_tokens, agent_temp) = match &agent.model {
            crate::swl::parser::ast::ModelSpec::Simple(m) => (Some(m.as_str()), None, None),
            crate::swl::parser::ast::ModelSpec::Detailed(cfg) => (
                Some(cfg.name.as_str()),
                cfg.max_tokens.map(|v| v as usize),
                cfg.temperature.map(|t| t as f32),
            ),
        };
        let step_client =
            resolve_step_client(&self.client, agent_model, agent_max_tokens, agent_temp);

        // Initialize conversation
        let mut messages = vec![Message::system(system_prompt), Message::user(user_prompt)];

        // Tool execution loop
        let mut iteration = 0;

        loop {
            iteration += 1;
            if iteration > self.max_tool_iterations {
                warn!(
                    "Agent {} reached maximum tool iterations ({})",
                    name, self.max_tool_iterations
                );
                return Err(crate::errors::SelfwareError::Internal(format!(
                    "agent {name} exhausted max_tool_iterations ({}) without completing",
                    self.max_tool_iterations
                )));
            }

            if iteration > 1 {
                self.check_budget_before_step()?;
            }

            let is_final_round =
                !available_tools.is_empty() && iteration >= self.max_tool_iterations;
            if is_final_round {
                messages.push(Message::user(
                    "Final round: tools are now disabled. Do not output tool calls; synthesize your final response strictly from the tool results already gathered.",
                ));
            }

            // Track inference latency
            let inference_start = std::time::Instant::now();

            // Record API request telemetry
            increment_api_requests();
            let span = tracing::info_span!(
                "agent.inference",
                agent_name = name,
                iteration = iteration,
                duration_ms = tracing::field::Empty,
                tokens_in = tracing::field::Empty,
                tokens_out = tracing::field::Empty,
            );
            let _enter = span.enter();

            // Get tool definitions for the API call (strip on final synthesis round)
            let tool_definitions = if available_tools.is_empty() || is_final_round {
                None
            } else {
                Some(self.build_tool_definitions(&available_tools))
            };

            // Call LLM (respect configured thinking mode without mutating byte-0 system prompt).
            // Arm an RAII guard so any error, wall-budget timeout cancellation, or empty-choice
            // return latches `budget_unmetered_tokens` when `budget_max_tokens` is active.
            struct InFlightSwlTokenGuard<'a> {
                latch_on_drop: bool,
                unmetered: &'a AtomicBool,
            }
            impl Drop for InFlightSwlTokenGuard<'_> {
                fn drop(&mut self) {
                    if self.latch_on_drop {
                        self.unmetered.store(true, Ordering::Relaxed);
                    }
                }
            }
            let mut inflight_guard = InFlightSwlTokenGuard {
                latch_on_drop: self.budget_max_tokens.is_some(),
                unmetered: &self.budget_unmetered_tokens,
            };

            let (response, meta) = step_client
                .chat_with_meta(
                    messages.clone(),
                    tool_definitions.clone(),
                    ThinkingMode::Enabled,
                )
                .await?;

            let choice = response.choices.into_iter().next().ok_or_else(|| {
                crate::errors::SelfwareError::Internal("Model returned no choices".to_string())
            })?;

            // Calculate inference latency
            let duration_ms = inference_start.elapsed().as_millis() as u64;

            let provider_reported_usage = meta.has_complete_provider_token_usage(&response.usage);
            if self.budget_max_tokens.is_some() && !provider_reported_usage {
                self.budget_unmetered_tokens.store(true, Ordering::Relaxed);
            }
            inflight_guard.latch_on_drop = false;

            // Record telemetry (fall back to measured token accounting when
            // provider usage is zero — AGENTS.md Rule 4).
            let tokens_in = if response.usage.prompt_tokens > 0 {
                response.usage.prompt_tokens as u32
            } else {
                messages
                    .iter()
                    .map(|m| crate::token_count::estimate_content_tokens(m.content.text()))
                    .sum::<usize>() as u32
            };
            let tokens_out = if response.usage.completion_tokens > 0 {
                response.usage.completion_tokens as u32
            } else {
                crate::token_count::estimate_content_tokens(&choice.message.content.text_all())
                    as u32
            };
            let total_tokens =
                (response.usage.total_tokens as u64).max((tokens_in + tokens_out) as u64);
            self.budget_tokens_used
                .fetch_add(total_tokens, Ordering::Relaxed);

            // Update span with telemetry data
            Span::current().record("duration_ms", duration_ms);
            Span::current().record("tokens_in", tokens_in);
            Span::current().record("tokens_out", tokens_out);

            // Record to global telemetry system
            add_tokens_processed(total_tokens);
            record_success();

            let event = ExecutionEvent {
                timestamp: std::time::Instant::now(),
                agent: name.to_string(),
                action: "llm_call".to_string(),
                duration_ms,
                tokens_in,
                tokens_out,
            };

            {
                let mut ctx = self.context.lock().await;
                ctx.trace.push(event);
            }

            // Use the shared extractor: native `tool_calls` if present
            // and non-empty, otherwise fall back to text-format parsing
            // of `content` (or `reasoning_content` when content is empty).
            let mut extracted = extract_tool_calls(&choice.message, true);
            let text = choice.message.content.text_all();
            let reasoning = choice
                .reasoning_content
                .clone()
                .or_else(|| choice.message.reasoning_content.clone());
            if extracted.is_empty() && text.trim().is_empty() {
                if let Some(ref reasoning_text) = reasoning {
                    extracted = crate::api::extract_tool_calls_from_text(reasoning_text);
                }
            }

            if !extracted.is_empty() {
                if is_final_round {
                    return Err(crate::errors::SelfwareError::Internal(format!(
                        "agent {name} exhausted max_tool_iterations ({}) without completing",
                        self.max_tool_iterations
                    )));
                }
                // Add assistant message with the extracted tool calls.
                messages.push(Message {
                    role: "assistant".to_string(),
                    content: crate::api::types::MessageContent::Text(text.clone()),
                    reasoning_content: choice.message.reasoning_content.clone(),
                    tool_calls: Some(extracted.clone()),
                    tool_call_id: None,
                    name: None,
                });

                // Execute each tool call.
                for tool_call in &extracted {
                    let tool_result = self
                        .execute_tool_call_with_guards(
                            tool_call,
                            &available_tools,
                            Some(name),
                            step_tool_guard,
                            Some(&agent_tracker),
                        )
                        .await;

                    let result_content = match tool_result {
                        Ok(result) => result.to_string(),
                        Err(e) => match e.downcast::<SafetyError>() {
                            Ok(safety_err) => return Err(SelfwareError::Safety(safety_err)),
                            Err(other) => format!("Error: {}", other),
                        },
                    };
                    let sanitized_content = crate::safety::source_context::sanitize_tool_context(
                        &tool_call.function.name,
                        &tool_call.function.arguments,
                        &result_content,
                        true,
                    )
                    .content;

                    let next_round_has_tools =
                        !available_tools.is_empty() && (iteration + 1 < self.max_tool_iterations);
                    let remaining_room = crate::agent::tool_dispatch::swl_tool_result_token_budget(
                        &messages,
                        next_round_has_tools
                            .then_some(tool_definitions.as_deref())
                            .flatten(),
                        &tool_call.id,
                        step_client.config().context_length,
                        step_client.config().max_tokens,
                    );
                    let spill_budget = remaining_room.max(256);
                    let final_tool_content = if tool_call.function.name == "file_read"
                        && crate::agent::tool_dispatch::is_tool_results_spill_path(
                            &tool_call.function.arguments,
                        ) {
                        crate::agent::tool_dispatch::format_spill_read_for_context(
                            &tool_call.function.arguments,
                            &sanitized_content,
                            spill_budget,
                        )
                        .unwrap_or(sanitized_content)
                    } else {
                        let est = crate::token_count::estimate_content_tokens(&sanitized_content);
                        if est > remaining_room {
                            crate::agent::tool_dispatch::summarize_and_spill_with_budget(
                                &tool_call.function.name,
                                &tool_call.id,
                                &sanitized_content,
                                est,
                                spill_budget,
                            )
                            .await
                        } else {
                            sanitized_content
                        }
                    };

                    messages.push(Message::tool(final_tool_content, &tool_call.id));
                }

                continue;
            }

            // No tool calls - verify any attached blocking pre_tool/post_tool guard ran.
            self.verify_unhosted_step_tool_guard(name, step_tool_guard, &agent_tracker)
                .await?;
            let final_text = if !text.trim().is_empty() {
                text
            } else {
                reasoning.unwrap_or_default()
            };
            return Ok(final_text);
        }
    }

    async fn verify_unhosted_step_tool_guard(
        &self,
        agent_name: &str,
        step_tool_guard: Option<&crate::swl::guardrails::GuardrailDef>,
        tracker: &ToolGuardTracker,
    ) -> Result<()> {
        use crate::errors::{SafetyError, SelfwareError};
        use crate::swl::guardrails::{GuardrailType, ViolationAction};

        let Some(def) = step_tool_guard else {
            return Ok(());
        };
        let evals = match def.guardrail_type {
            GuardrailType::PreTool => tracker.pre_tool_evals.load(Ordering::Relaxed),
            GuardrailType::PostTool => tracker.post_tool_evals.load(Ordering::Relaxed),
            _ => return Ok(()),
        };
        if evals == 0 {
            let unhosted_ctx = self.build_step_guard_context(Some(agent_name), None).await;
            let _ = self.check_single_tool_guard(def, &unhosted_ctx).await;
            if matches!(def.on_violation, ViolationAction::Block) {
                return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                    command: format!(
                        "Agent '{}' blocked: {} step guard '{}' was never evaluated",
                        agent_name, def.guardrail_type, def.name
                    ),
                    reason: format!(
                        "agent completed with zero tool calls; blocking {} step guard cannot be bypassed",
                        def.guardrail_type
                    ),
                }));
            }
            warn!(
                "Agent '{}' completed with zero tool calls; non-blocking {} step guard '{}' did not evaluate",
                agent_name, def.guardrail_type, def.name
            );
        }
        Ok(())
    }

    /// Get the list of tools available to an agent based on its definition
    fn get_agent_tools(&self, agent: &AgentDefinition) -> Vec<String> {
        if agent.tools.is_empty() {
            // If no tools specified, return empty list (agent has no tools)
            Vec::new()
        } else {
            agent.tools.clone()
        }
    }

    /// Build system prompt with tool definitions
    fn build_system_prompt(&self, agent: &AgentDefinition, available_tools: &[String]) -> String {
        let base_prompt = agent
            .role
            .clone()
            .unwrap_or_else(|| "You are a helpful assistant.".to_string());

        if available_tools.is_empty() {
            return base_prompt;
        }

        // Build tool descriptions
        let tool_descriptions: Vec<String> = available_tools
            .iter()
            .filter_map(|tool_name| {
                self.tool_registry
                    .get(tool_name)
                    .map(crate::agent::result_envelope::tool_element)
            })
            .collect();

        if tool_descriptions.is_empty() {
            return base_prompt;
        }

        format!(
            r#"{}

You have access to the following tools:
{}

## Tool Format
To call a tool, use this EXACT XML structure:

<tool>
<name>TOOL_NAME</name>
<arguments>{{"key": "value"}}</arguments>
</tool>

### Example:
<tool>
<name>file_read</name>
<arguments>{{"path": "./src/main.rs"}}</arguments>
</tool>

Wait for tool results before proceeding. When done, respond with plain text only (no tool tags)."#,
            base_prompt,
            tool_descriptions.join("\n")
        )
    }

    /// Build API-compatible tool definitions
    fn build_tool_definitions(
        &self,
        tool_names: &[String],
    ) -> Vec<crate::api::types::ToolDefinition> {
        tool_names
            .iter()
            .filter_map(|name| match self.tool_registry.get(name) {
                Some(tool) => Some(crate::api::types::ToolDefinition {
                    def_type: "function".to_string(),
                    function: crate::api::types::FunctionDefinition {
                        name: tool.name().to_string(),
                        description: tool.description().to_string(),
                        parameters: tool.schema(),
                    },
                }),
                None => {
                    tracing::warn!(
                        tool = %name,
                        "SWL agent requested unknown tool not found in ToolRegistry; skipping"
                    );
                    None
                }
            })
            .collect()
    }

    /// Execute a native tool call from the API
    #[cfg(test)]
    async fn execute_tool_call(
        &self,
        tool_call: &crate::api::types::ToolCall,
        available_tools: &[String],
    ) -> anyhow::Result<serde_json::Value> {
        self.execute_tool_call_with_guards(tool_call, available_tools, None, None, None)
            .await
    }

    async fn check_single_tool_guard(
        &self,
        def: &crate::swl::guardrails::GuardrailDef,
        ctx: &crate::swl::guardrails::GuardrailContext,
    ) -> crate::swl::guardrails::GuardrailSummary {
        if let Some(enforcer_arc) = &self.enforcer {
            let enforcer = enforcer_arc.lock().await;
            enforcer.check_single(def, ctx).await
        } else {
            let enforcer = crate::swl::guardrails::GuardrailEnforcer::new();
            enforcer.check_single(def, ctx).await
        }
    }

    /// Execute a native tool call with document, workflow-scoped, and step-attached
    /// `PreTool` / `PostTool` guardrail checks.
    async fn execute_tool_call_with_guards(
        &self,
        tool_call: &crate::api::types::ToolCall,
        available_tools: &[String],
        agent_name: Option<&str>,
        step_tool_guard: Option<&crate::swl::guardrails::GuardrailDef>,
        agent_tracker: Option<&ToolGuardTracker>,
    ) -> anyhow::Result<serde_json::Value> {
        use crate::errors::SafetyError;
        use crate::swl::guardrails::GuardrailType;

        // Check if tool is in available tools list
        if !available_tools.contains(&tool_call.function.name) {
            anyhow::bail!(
                "Tool '{}' is not available to this agent. Available tools: {:?}",
                tool_call.function.name,
                available_tools
            );
        }

        // Same gate the CLI/TUI agent loop and MCP server apply -- without
        // this, an SWL workflow step could invoke shell_exec/file_delete/
        // git_push (or anything else registered) with none of the checks in
        // src/safety/ applied.
        self.safety.check_tool_call(tool_call)?;

        let pre_ctx = self
            .build_step_guard_context(agent_name, None)
            .await
            .with_current_tool(&tool_call.function.name)
            .with_tool_input(&tool_call.function.arguments)
            .with_git_branch(crate::swl::guardrails::resolve_current_git_branch());

        if let Some(enforcer_arc) = &self.enforcer {
            let summary = {
                let enforcer = enforcer_arc.lock().await;
                enforcer.check(GuardrailType::PreTool, &pre_ctx).await?
            };
            if summary.should_block() {
                return Err(anyhow::Error::new(SafetyError::BlockedCommand {
                    command: format!(
                        "Tool '{}' blocked by pre-tool guardrails",
                        tool_call.function.name
                    ),
                    reason: format!("{} violation(s)", summary.blocking_violations().len()),
                }));
            }
        }

        let wf_pre_guards: Vec<crate::swl::guardrails::GuardrailDef> = {
            let guards = self.workflow_tool_guards.lock().await;
            guards
                .iter()
                .filter(|(def, _)| matches!(def.guardrail_type, GuardrailType::PreTool))
                .map(|(def, _)| def.clone())
                .collect()
        };
        if !wf_pre_guards.is_empty() {
            self.workflow_tool_tracker
                .pre_tool_evals
                .fetch_add(1, Ordering::Relaxed);
            for def in &wf_pre_guards {
                let summary = self.check_single_tool_guard(def, &pre_ctx).await;
                if summary.should_block() {
                    return Err(anyhow::Error::new(SafetyError::BlockedCommand {
                        command: format!(
                            "Tool '{}' blocked by pre-tool step guard '{}'",
                            tool_call.function.name, def.name
                        ),
                        reason: format!("{} violation(s)", summary.blocking_violations().len()),
                    }));
                }
            }
        }

        if let Some(def) =
            step_tool_guard.filter(|d| matches!(d.guardrail_type, GuardrailType::PreTool))
        {
            if let Some(tracker) = agent_tracker {
                tracker.pre_tool_evals.fetch_add(1, Ordering::Relaxed);
            }
            let summary = self.check_single_tool_guard(def, &pre_ctx).await;
            if summary.should_block() {
                return Err(anyhow::Error::new(SafetyError::BlockedCommand {
                    command: format!(
                        "Tool '{}' blocked by pre-tool step guard '{}'",
                        tool_call.function.name, def.name
                    ),
                    reason: format!("{} violation(s)", summary.blocking_violations().len()),
                }));
            }
        }

        // Parse arguments (empty or `null` normalizes to `{}` matching workflow_cmd.rs)
        let trimmed_args = tool_call.function.arguments.trim();
        let args: serde_json::Value = if trimmed_args.is_empty() {
            serde_json::json!({})
        } else {
            match serde_json::from_str(trimmed_args)? {
                serde_json::Value::Null => serde_json::json!({}),
                other => other,
            }
        };

        if let Some(tool) = self.tool_registry.get(&tool_call.function.name) {
            crate::tools::validate_tool_arguments_schema(
                &tool_call.function.name,
                &tool.schema(),
                &args,
            )?;
        }

        // Execute the tool
        let result = self
            .tool_registry
            .execute_any(&tool_call.function.name, args)
            .await?;

        let post_ctx = pre_ctx.with_tool_output(result.to_string());

        if let Some(enforcer_arc) = &self.enforcer {
            let summary = {
                let enforcer = enforcer_arc.lock().await;
                enforcer.check(GuardrailType::PostTool, &post_ctx).await?
            };
            if summary.should_block() {
                return Err(anyhow::Error::new(SafetyError::PostToolOutputWithheld {
                    tool: tool_call.function.name.clone(),
                    reason: format!("{} violation(s)", summary.blocking_violations().len()),
                }));
            }
        }

        let wf_post_guards: Vec<crate::swl::guardrails::GuardrailDef> = {
            let guards = self.workflow_tool_guards.lock().await;
            guards
                .iter()
                .filter(|(def, _)| matches!(def.guardrail_type, GuardrailType::PostTool))
                .map(|(def, _)| def.clone())
                .collect()
        };
        if !wf_post_guards.is_empty() {
            self.workflow_tool_tracker
                .post_tool_evals
                .fetch_add(1, Ordering::Relaxed);
            for def in &wf_post_guards {
                let summary = self.check_single_tool_guard(def, &post_ctx).await;
                if summary.should_block() {
                    return Err(anyhow::Error::new(SafetyError::PostToolOutputWithheld {
                        tool: tool_call.function.name.clone(),
                        reason: format!(
                            "step guard '{}' ({} violation(s))",
                            def.name,
                            summary.blocking_violations().len()
                        ),
                    }));
                }
            }
        }

        if let Some(def) =
            step_tool_guard.filter(|d| matches!(d.guardrail_type, GuardrailType::PostTool))
        {
            if let Some(tracker) = agent_tracker {
                tracker.post_tool_evals.fetch_add(1, Ordering::Relaxed);
            }
            let summary = self.check_single_tool_guard(def, &post_ctx).await;
            if summary.should_block() {
                return Err(anyhow::Error::new(SafetyError::PostToolOutputWithheld {
                    tool: tool_call.function.name.clone(),
                    reason: format!(
                        "step guard '{}' ({} violation(s))",
                        def.name,
                        summary.blocking_violations().len()
                    ),
                }));
            }
        }

        Ok(result)
    }

    /// Get execution context
    pub async fn get_context(&self) -> ExecutionContext {
        self.context.lock().await.clone()
    }

    /// Get the execution trace (telemetry events)
    pub async fn get_execution_trace(&self) -> Vec<ExecutionEvent> {
        self.context.lock().await.trace.clone()
    }

    /// Get aggregated telemetry summary
    pub async fn get_telemetry_summary(&self) -> WorkflowTelemetry {
        let ctx = self.context.lock().await;
        let mut summary = WorkflowTelemetry {
            workflow_duration_ms: self.last_workflow_duration_ms.load(Ordering::Relaxed),
            ..Default::default()
        };

        // Aggregate per-agent metrics
        for event in &ctx.trace {
            let agent_metrics = summary
                .agent_metrics
                .entry(event.agent.clone())
                .or_default();

            agent_metrics.total_calls += 1;
            agent_metrics.total_tokens_in += event.tokens_in as u64;
            agent_metrics.total_tokens_out += event.tokens_out as u64;
            agent_metrics.total_latency_ms += event.duration_ms;

            summary.total_tokens += (event.tokens_in + event.tokens_out) as u64;
            summary.total_api_calls += 1;
        }

        // Calculate averages
        for metrics in summary.agent_metrics.values_mut() {
            if metrics.total_calls > 0 {
                metrics.avg_latency_ms =
                    metrics.total_latency_ms as f64 / metrics.total_calls as f64;
            }
        }

        summary
    }

    /// Export telemetry data as JSON string
    pub async fn export_telemetry_json(&self) -> Result<String> {
        let summary = self.get_telemetry_summary().await;

        // Build a serializable representation
        let export = TelemetryExport {
            workflow_duration_ms: summary.workflow_duration_ms,
            total_tokens: summary.total_tokens,
            total_api_calls: summary.total_api_calls,
            agents: summary
                .agent_metrics
                .into_iter()
                .map(|(name, metrics)| AgentTelemetryExport {
                    name,
                    total_calls: metrics.total_calls,
                    total_tokens_in: metrics.total_tokens_in,
                    total_tokens_out: metrics.total_tokens_out,
                    total_latency_ms: metrics.total_latency_ms,
                    avg_latency_ms: metrics.avg_latency_ms,
                })
                .collect(),
        };

        serde_json::to_string_pretty(&export).map_err(|e| {
            crate::errors::SelfwareError::Internal(format!("Failed to serialize telemetry: {}", e))
        })
    }

    /// Clear all telemetry data
    pub async fn clear_telemetry(&self) {
        let mut ctx = self.context.lock().await;
        ctx.trace.clear();
        ctx.start_time = std::time::Instant::now();
        self.last_workflow_duration_ms.store(0, Ordering::Relaxed);
    }

    /// Get the raw execution trace for a specific agent
    pub async fn get_agent_trace(&self, agent_name: &str) -> Vec<ExecutionEvent> {
        let ctx = self.context.lock().await;
        ctx.trace
            .iter()
            .filter(|e| e.agent == agent_name)
            .cloned()
            .collect()
    }
}

/// Serializable telemetry export format
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct TelemetryExport {
    workflow_duration_ms: u64,
    total_tokens: u64,
    total_api_calls: u64,
    agents: Vec<AgentTelemetryExport>,
}

/// Serializable agent telemetry
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct AgentTelemetryExport {
    name: String,
    total_calls: u64,
    total_tokens_in: u64,
    total_tokens_out: u64,
    total_latency_ms: u64,
    avg_latency_ms: f64,
}

/// Execution result
#[derive(Debug, Clone)]
pub struct ExecutionResult {
    pub status: ExecutionStatus,
    pub outputs: HashMap<String, String>,
    pub duration_ms: u64,
}

impl Clone for SwlRuntime {
    /// Faithful clone: shares the API client, tool registry, and execution
    /// context (so trace events and state written by the clone are visible to
    /// the original), and preserves `dry_run` / `max_tool_iterations` /
    /// `workflow_name`. The safety checker is rebuilt from the same config.
    ///
    /// `GuardedSwlRuntime` relies on this when spawning parallel agent tasks —
    /// cloning used to substitute a fresh dry-run runtime, so guarded parallel
    /// and map-reduce workflows returned `[DRY-RUN]` placeholder strings while
    /// reporting `Completed`.
    fn clone(&self) -> Self {
        Self {
            client: Arc::clone(&self.client),
            tool_registry: Arc::clone(&self.tool_registry),
            context: Arc::clone(&self.context),
            dry_run: self.dry_run,
            last_workflow_duration_ms: AtomicU64::new(
                self.last_workflow_duration_ms.load(Ordering::Relaxed),
            ),
            max_tool_iterations: self.max_tool_iterations,
            workflow_name: self.workflow_name.clone(),
            safety: Arc::clone(&self.safety),
            enforcer: self.enforcer.as_ref().map(Arc::clone),
            workflow_tool_guards: Arc::clone(&self.workflow_tool_guards),
            workflow_tool_tracker: Arc::clone(&self.workflow_tool_tracker),
            budget_tokens_used: Arc::clone(&self.budget_tokens_used),
            budget_unmetered_tokens: Arc::clone(&self.budget_unmetered_tokens),
            budget_max_tokens: self.budget_max_tokens,
            budget_deadline: self.budget_deadline,
            budget_max_wall_secs: self.budget_max_wall_secs,
        }
    }
}

/// Execution status
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionStatus {
    Completed,
    Failed,
    Cancelled,
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/runtime/mod_test.rs"]
mod tests;

#[cfg(test)]
mod swl_measured_window_tests {
    use super::*;

    #[tokio::test]
    #[allow(clippy::await_holding_lock)]
    async fn swl_runtime_preserves_over_half_window_tool_result_when_request_fits() {
        let _g = crate::test_support::ExecGuard::hold();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("big_fit.txt");
        let payload = (1..=1_350)
            .map(|i| format!("SWL_RUNTIME_FIT_LINE_{i} alpha beta"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&target, &payload).unwrap();

        let server = crate::testing::mock_api::MockLlmServer::builder()
            .with_tool_calls(vec![crate::testing::mock_api::MockToolCall {
                id: "swl_c1".to_string(),
                name: "file_read".to_string(),
                arguments: serde_json::json!({ "path": target }).to_string(),
            }])
            .with_response("SWL_DONE")
            .build()
            .await;

        let mut cfg = crate::config::Config {
            endpoint: format!("{}/v1", server.url()),
            model: "mock-model".to_string(),
            context_length: 32_768,
            max_tokens: 4_096,
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        cfg.safety.allowed_paths = vec!["/**".to_string()];

        let swl = r#"
version: "1.0"
name: fit_test
agents:
  reader:
    model: mock-model
    role: Read files accurately.
    instruction: Read the file.
    tools:
      - file_read
workflows:
  run_fit:
    type: sequential
    steps:
      - name: read_step
        agent: reader
        action: Read the target file accurately.
"#;
        let doc = crate::swl::parse_document(swl).unwrap();
        let client = Arc::new(ApiClient::new(&cfg).unwrap());
        let runtime = SwlRuntime::new(client);
        let root = crate::tools::workspace_root::WorkspaceRoot::fixed(dir.path());
        let res = crate::tools::workspace_root::scope(
            root,
            runtime.execute_workflow(&doc, "run_fit", HashMap::new()),
        )
        .await
        .unwrap();
        assert_eq!(res.status, ExecutionStatus::Completed);

        let bodies = server.captured_request_bodies().await;
        assert_eq!(bodies.len(), 2);
        let second_body_tokens = crate::token_count::estimate_content_tokens(&bodies[1]);
        assert!(
            second_body_tokens > 16_384,
            "precondition: tool result request must exceed half-window (16384), got {second_body_tokens}"
        );
        assert!(
            !bodies[1].contains("[SUMMARY —") && bodies[1].contains("SWL_RUNTIME_FIT_LINE_1350"),
            "SwlRuntime must not spill >16k-token tool result when 32k context window fits it whole"
        );
        server.stop().await;
    }
}
