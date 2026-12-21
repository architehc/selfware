//! Guarded SWL Runtime
//!
//! Extension of the SWL runtime with integrated guardrail enforcement.
//! Provides pre/post execution checkpoints for agents, tools, and workflows.

use super::{ExecutionContext, ExecutionEvent, ExecutionResult, ExecutionStatus, SwlRuntime};
use crate::api::{ApiClient, Message, ThinkingMode};
use crate::errors::{SafetyError, SelfwareError};
use crate::observability::telemetry::{
    add_tokens_processed, increment_api_requests, record_failure, record_state_transition,
    record_success,
};
use crate::orchestration::workflows::VarValue;
use crate::swl::guardrails::{GuardrailContext, GuardrailDef, GuardrailEnforcer, GuardrailType};
use crate::swl::parser::ast::{
    AgentDefinition, Guardrail, ReduceStage, SwlDocument, WorkflowDefinition, WorkflowStep,
    WorkflowType,
};
use crate::tool_parser::parse_tool_calls;
use crate::tools::ToolRegistry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn, Span};

/// SWL Runtime with integrated guardrail enforcement
pub struct GuardedSwlRuntime {
    /// Base runtime
    base: SwlRuntime,
    /// Guardrail enforcer
    enforcer: Arc<Mutex<GuardrailEnforcer>>,
    /// Workflow name for context
    current_workflow: Arc<Mutex<Option<String>>>,
}

impl GuardedSwlRuntime {
    /// Create a new guarded runtime with API client
    pub fn new(client: Arc<ApiClient>) -> Self {
        let enforcer = Arc::new(Mutex::new(GuardrailEnforcer::new()));
        Self {
            base: SwlRuntime::new(client).with_enforcer(Arc::clone(&enforcer)),
            enforcer,
            current_workflow: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new guarded runtime with a custom tool registry
    pub fn with_tool_registry(client: Arc<ApiClient>, tool_registry: Arc<ToolRegistry>) -> Self {
        let enforcer = Arc::new(Mutex::new(GuardrailEnforcer::new()));
        Self {
            base: SwlRuntime::with_tool_registry(client, tool_registry)
                .with_enforcer(Arc::clone(&enforcer)),
            enforcer,
            current_workflow: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a dry-run guarded runtime
    pub fn new_dry_run() -> Self {
        let enforcer = Arc::new(Mutex::new(GuardrailEnforcer::new()));
        Self {
            base: SwlRuntime::new_dry_run().with_enforcer(Arc::clone(&enforcer)),
            enforcer,
            current_workflow: Arc::new(Mutex::new(None)),
        }
    }

    /// Set the maximum number of tool iterations
    pub fn with_max_tool_iterations(self, max: usize) -> Self {
        Self {
            base: self.base.with_max_tool_iterations(max),
            enforcer: self.enforcer,
            current_workflow: self.current_workflow,
        }
    }

    /// Attach a custom execution context (e.g. persistent or schema-validated).
    pub fn with_execution_context(self, context: super::ExecutionContext) -> Self {
        Self {
            base: self.base.with_execution_context(context),
            enforcer: self.enforcer,
            current_workflow: self.current_workflow,
        }
    }

    /// Register guardrails from an SWL document (including step-level tool/workflow guards)
    pub async fn register_guardrails(&self, doc: &SwlDocument) {
        let mut enforcer = self.enforcer.lock().await;
        enforcer.register_guardrails(&doc.guardrails);

        let mut step_guards = Vec::new();
        let single_workflow = doc.workflows.len() == 1;
        for (wf_name, wf) in &doc.workflows {
            collect_typed_step_guardrails(&wf.steps, wf_name, single_workflow, &mut step_guards);
            if let Some(parallel) = wf.map.as_ref().and_then(|m| m.parallel.as_ref()) {
                collect_typed_step_guardrails(
                    &parallel.branches,
                    wf_name,
                    single_workflow,
                    &mut step_guards,
                );
            }
        }
        if !step_guards.is_empty() {
            enforcer.register_guardrails(&step_guards);
        }

        info!(
            "Registered {} document guardrails and {} typed step guardrails",
            doc.guardrails.len(),
            step_guards.len()
        );
    }

    /// Validate and register document guardrails on `self.enforcer` and return
    /// active-workflow `PreWorkflow` / `PostWorkflow` step guards (after validating
    /// every step guard's type and violation action).
    async fn register_workflow_guardrails(
        &self,
        doc: &SwlDocument,
        workflow_name: &str,
        workflow: &WorkflowDefinition,
    ) -> crate::errors::Result<WorkflowStepGuards> {
        let mut enforcer = self.enforcer.lock().await;
        enforcer.try_register_guardrails(&doc.guardrails)?;

        let mut step_guards = WorkflowStepGuards::default();
        validate_and_collect_workflow_step_guards(
            &enforcer,
            &workflow.steps,
            workflow_name,
            &mut step_guards,
        )?;
        if let Some(parallel) = workflow.map.as_ref().and_then(|m| m.parallel.as_ref()) {
            validate_and_collect_workflow_step_guards(
                &enforcer,
                &parallel.branches,
                workflow_name,
                &mut step_guards,
            )?;
        }
        Ok(step_guards)
    }

    /// Execute a workflow with guardrail enforcement
    pub async fn execute_workflow(
        &self,
        doc: &SwlDocument,
        workflow_name: &str,
        inputs: HashMap<String, VarValue>,
    ) -> crate::errors::Result<ExecutionResult> {
        info!("Executing guarded workflow: {}", workflow_name);

        // Find the workflow first so we can validate its step-level guardrails too
        let workflow = doc.workflows.get(workflow_name).ok_or_else(|| {
            crate::errors::SelfwareError::Internal(format!(
                "Workflow '{}' not found in document",
                workflow_name
            ))
        })?;

        // Validate and register document guardrails + validate workflow step guardrails
        let step_guards = self
            .register_workflow_guardrails(doc, workflow_name, workflow)
            .await?;

        // Set current workflow name
        {
            let mut wf = self.current_workflow.lock().await;
            *wf = Some(workflow_name.to_string());
        }

        // Run-scoped clone with fresh standalone workflow tool-guard tracking so step
        // guards never leak across separate `execute_workflow` calls on the same runtime.
        let mut run = self.clone();
        run.base.reset_workflow_tool_guards();
        run.base.configure_workflow_budget(&workflow.budget);

        let workflow_start = std::time::Instant::now();
        record_state_transition("idle", "executing_workflow");

        // Initialize base execution context with workflow inputs and schema defaults
        run.base.initialize_workflow_context(doc, &inputs).await;

        // Build guardrail context for pre-workflow check
        let pre_context = run.build_guardrail_context(None, None, Some(&inputs)).await;

        // Pre-workflow guardrail check (document-level + active-workflow step guards)
        if let Some(blocking) = run
            .check_guardrails(GuardrailType::PreWorkflow, &pre_context)
            .await?
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!("Workflow '{}' blocked by guardrails", workflow_name),
                reason: format!("{} violations found", blocking.len()),
            }));
        }
        for def in &step_guards.pre_workflow {
            run.enforce_guardrail_def(def, &pre_context).await?;
        }

        // Execute based on workflow type, bounded by workflow.budget.max_wall_secs if set
        let result = run
            .base
            .run_with_wall_budget(workflow_name, async {
                match workflow.workflow_type {
                    WorkflowType::Sequential => {
                        run.execute_sequential(doc, workflow, workflow_name).await
                    }
                    WorkflowType::Parallel => {
                        run.execute_parallel(doc, workflow, workflow_name).await
                    }
                    WorkflowType::MapReduce => {
                        run.execute_map_reduce(doc, workflow, workflow_name).await
                    }
                    WorkflowType::Conditional => {
                        run.execute_conditional(doc, workflow, workflow_name).await
                    }
                }
            })
            .await;

        // Record elapsed duration BEFORE post-workflow guardrails run so conditions
        // like `state.duration <= 300` evaluate against real measured runtime.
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
        let doc_allows_duration_ms = doc
            .state
            .as_ref()
            .is_none_or(|s| s.has_field("duration_ms"));
        self.base
            .last_workflow_duration_ms
            .store(duration_ms, Ordering::Relaxed);
        self.base.budget_tokens_used.fetch_add(
            run.base.budget_tokens_used.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        if run.base.budget_unmetered_tokens.load(Ordering::Relaxed) {
            self.base
                .budget_unmetered_tokens
                .store(true, Ordering::Relaxed);
        }
        self.base
            .add_budget_cost_usd(run.base.used_budget_cost_usd());
        if run.base.budget_uncosted_llm.load(Ordering::Relaxed) {
            self.base.budget_uncosted_llm.store(true, Ordering::Relaxed);
        }
        {
            let mut ctx = self.base.context.lock().await;
            let schema_allows_duration = ctx.state_schema().is_none_or(|s| s.has_field("duration"));
            let schema_allows_duration_ms = doc_allows_duration_ms
                && ctx
                    .state_schema()
                    .is_none_or(|s| s.has_field("duration_ms"));
            if schema_allows_duration {
                ctx.set_json("duration".to_string(), duration_json.clone());
            }
            if schema_allows_duration_ms {
                ctx.set_json("duration_ms".to_string(), serde_json::json!(duration_ms));
            }
        }

        let result = match result {
            Ok(res) => run.base.check_token_budget_after_work().map(|()| res),
            Err(err) => Err(err),
        };

        let persist_result = self.base.persist_state().await;

        // Propagate step/agent/budget errors without masking them behind post-workflow checks.
        let exec_result = match result {
            Ok(res) => res,
            Err(err) => {
                if let Err(ref persist_err) = persist_result {
                    warn!(
                        "Failed to persist guarded workflow state after execution failure: {}",
                        persist_err
                    );
                }
                record_state_transition("executing_workflow", "failed");
                record_failure("workflow execution failed");
                return Err(err);
            }
        };

        if let Err(persist_err) = persist_result {
            record_state_transition("executing_workflow", "failed");
            record_failure("failed to persist workflow state");
            return Err(persist_err);
        }

        // Fail closed if any blocking standalone pre_tool / post_tool step guard was
        // activated during this workflow but never evaluated (zero tool calls).
        run.base.verify_activated_workflow_tool_guards().await?;

        // Post-workflow guardrail check (document-level + active-workflow step guards).
        let mut post_context = run.build_guardrail_context(None, None, None).await;
        post_context
            .state
            .entry("duration".to_string())
            .or_insert(duration_json);
        if let Some(violations) = run
            .check_guardrails(GuardrailType::PostWorkflow, &post_context)
            .await?
        {
            let names: Vec<&str> = violations
                .iter()
                .map(|v| v.guardrail_name.as_str())
                .collect();
            record_state_transition("executing_workflow", "failed");
            record_failure("post-workflow guardrail blocked");
            return Err(SelfwareError::Safety(
                SafetyError::DangerousCommandPattern {
                    description: format!("post-workflow guardrail blocked: {}", names.join(", ")),
                },
            ));
        }
        for def in &step_guards.post_workflow {
            let summary = {
                let enforcer = run.enforcer.lock().await;
                enforcer.check_single(def, &post_context).await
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

        match exec_result.status {
            super::ExecutionStatus::Completed => {
                record_state_transition("executing_workflow", "completed");
                record_success();
            }
            super::ExecutionStatus::DryRun => {
                record_state_transition("executing_workflow", "dry_run");
            }
            super::ExecutionStatus::Failed | super::ExecutionStatus::Cancelled => {
                record_state_transition("executing_workflow", "failed");
                record_failure("workflow execution failed");
            }
        }

        Ok(exec_result)
    }

    /// Check guardrails and return blocking outcomes if any
    async fn check_guardrails(
        &self,
        guardrail_type: GuardrailType,
        context: &GuardrailContext,
    ) -> crate::errors::Result<Option<Vec<crate::swl::guardrails::GuardrailOutcome>>> {
        let enforcer = self.enforcer.lock().await;
        let summary = enforcer.check(guardrail_type, context).await?;

        if summary.should_block() {
            Ok(Some(
                summary.blocking_violations().into_iter().cloned().collect(),
            ))
        } else {
            Ok(None)
        }
    }

    /// Build guardrail context from current execution state
    async fn build_guardrail_context(
        &self,
        agent_name: Option<&str>,
        agent_output: Option<&str>,
        workflow_inputs: Option<&HashMap<String, VarValue>>,
    ) -> GuardrailContext {
        let ctx = self.base.get_context().await;
        let workflow = self.current_workflow.lock().await.clone();

        let mut context = GuardrailContext::new();

        // Add state and populate agent_outputs for string state entries so
        // `args.agent_outputs.<key>` resolves previous step outputs.
        for (key, value) in &ctx.state {
            context = context.with_state(key.clone(), value.clone());
            if let Some(s) = value.as_str() {
                context.agent_outputs.insert(key.clone(), s.to_string());
            }
        }

        // Add workflow name to state for telemetry
        if let Some(wf) = workflow {
            context = context.with_state("workflow_name", wf);
        }

        // Add agent info if present
        if let Some(name) = agent_name {
            context = context.with_current_agent(name);
        }

        // Add agent output if present
        if let (Some(name), Some(output)) = (agent_name, agent_output) {
            context = context.with_agent_output(name, output);
        }

        // Add workflow inputs if present
        if let Some(inputs) = workflow_inputs {
            for (key, value) in inputs {
                let json_value = serde_json::to_value(value).unwrap_or_default();
                context = context.with_workflow_input(key.clone(), json_value);
            }
        }

        context
            .state
            .entry("parallel_count".to_string())
            .or_insert_with(|| serde_json::json!(1));

        context
    }

    /// Enforce a pre-validated `GuardrailDef` against `ctx`.
    async fn enforce_guardrail_def(
        &self,
        def: &GuardrailDef,
        ctx: &GuardrailContext,
    ) -> crate::errors::Result<()> {
        let summary = {
            let enforcer = self.enforcer.lock().await;
            enforcer.check_single(def, ctx).await
        };

        if summary.should_block() {
            let names: Vec<&str> = summary
                .blocking_violations()
                .iter()
                .map(|v| v.guardrail_name.as_str())
                .collect();
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!("Step blocked by guardrail: {}", names.join(", ")),
                reason: format!("{} blocking violation(s)", names.len()),
            }));
        }
        Ok(())
    }

    /// Enforce a standalone `ResolvedStep::Guard` at the checkpoint its type names.
    async fn enforce_standalone_step_guard(
        &self,
        guard: &Guardrail,
        default_type: GuardrailType,
        fallback_name: &str,
        prior_agents: &[(String, String)],
        next_agent: Option<&str>,
    ) -> crate::errors::Result<()> {
        let def = {
            let enforcer = self.enforcer.lock().await;
            enforcer.build_step_guardrail_def(guard, default_type, fallback_name)?
        };

        match def.guardrail_type {
            // Enforced at workflow start/end in `execute_workflow`.
            GuardrailType::PreWorkflow | GuardrailType::PostWorkflow => Ok(()),
            // Activated for subsequent tool calls; fails closed if never evaluated.
            GuardrailType::PreTool | GuardrailType::PostTool => {
                self.base.activate_workflow_tool_guard(def).await;
                Ok(())
            }
            // Pre-agent barrier: never pass a prior agent's output as `agent_output`.
            GuardrailType::PreAgent => {
                let ctx = self.build_guardrail_context(next_agent, None, None).await;
                self.enforce_guardrail_def(&def, &ctx).await
            }
            // Post-agent barrier: evaluate against EVERY prior agent output in
            // deterministic order, failing the workflow if ANY output violates.
            GuardrailType::PostAgent => {
                if prior_agents.is_empty() {
                    let ctx = self.build_guardrail_context(None, None, None).await;
                    self.enforce_guardrail_def(&def, &ctx).await
                } else {
                    for (agent_name, agent_output) in prior_agents {
                        let ctx = self
                            .build_guardrail_context(Some(agent_name), Some(agent_output), None)
                            .await;
                        self.enforce_guardrail_def(&def, &ctx).await?;
                    }
                    Ok(())
                }
            }
        }
    }

    async fn execute_resolved_agent(
        &self,
        agent_name: &str,
        agent: &AgentDefinition,
        step_guard: Option<&Guardrail>,
        action: Option<&str>,
        input: Option<&serde_yaml::Value>,
    ) -> crate::errors::Result<String> {
        self.base.check_budget_before_step()?;

        let step_guard_def = match step_guard {
            Some(guard) => {
                let enforcer = self.enforcer.lock().await;
                Some(enforcer.build_step_guardrail_def(
                    guard,
                    GuardrailType::PostAgent,
                    &format!("{agent_name}_step_guard"),
                )?)
            }
            None => None,
        };

        if let Some(def) = step_guard_def
            .as_ref()
            .filter(|d| matches!(d.guardrail_type, GuardrailType::PreAgent))
        {
            let ctx = self
                .build_guardrail_context(Some(agent_name), None, None)
                .await;
            self.enforce_guardrail_def(def, &ctx).await?;
        }

        let step_tool_guard = step_guard_def.as_ref().filter(|d| {
            matches!(
                d.guardrail_type,
                GuardrailType::PreTool | GuardrailType::PostTool
            )
        });

        let output = self
            .execute_agent_with_guardrails_and_input(
                agent_name,
                agent,
                step_tool_guard,
                action,
                input,
            )
            .await?;

        {
            let mut ctx = self.base.context.lock().await;
            ctx.set(agent_name.to_string(), output.clone());
            if let Some(output_key) = &agent.output_key {
                ctx.set(output_key.clone(), output.clone());
            }
        }

        if let Some(def) = step_guard_def
            .as_ref()
            .filter(|d| matches!(d.guardrail_type, GuardrailType::PostAgent))
        {
            let ctx = self
                .build_guardrail_context(Some(agent_name), Some(&output), None)
                .await;
            self.enforce_guardrail_def(def, &ctx).await?;
        }

        Ok(output)
    }

    fn execute_resolved_steps_parallel<'a>(
        &'a self,
        steps: &'a [ResolvedStep],
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = crate::errors::Result<Vec<(String, String)>>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            let stages = plan_parallel_stages(steps);
            let mut all_outputs: Vec<(String, String)> = Vec::new();
            let mut last_wave_outputs: Vec<(String, String)> = Vec::new();

            for (stage_idx, stage) in stages.iter().enumerate() {
                match stage {
                    ParallelStage::Guard(guard) => {
                        let default_type = if last_wave_outputs.is_empty() {
                            GuardrailType::PreAgent
                        } else {
                            GuardrailType::PostAgent
                        };
                        if matches!(default_type, GuardrailType::PreAgent) {
                            if let Some(ParallelStage::Wave(next_wave)) = stages.get(stage_idx + 1)
                            {
                                self.base
                                    .set_parallel_count(wave_branch_width(next_wave))
                                    .await;
                            }
                        }
                        let next_agent = stages.get(stage_idx + 1).and_then(|s| match s {
                            ParallelStage::Wave(wave) if wave.len() == 1 => match wave[0] {
                                ResolvedStep::Agent { name, .. } => Some(name.as_str()),
                                _ => None,
                            },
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
                    ParallelStage::Wave(wave_steps) => {
                        if !self.base.dry_run
                            && self.base.wave_could_exceed_token_budget(wave_steps).await
                        {
                            self.base.set_parallel_count(1).await;
                            let mut wave_outputs = Vec::new();
                            for step in wave_steps {
                                match step {
                                    ResolvedStep::Agent {
                                        name,
                                        agent,
                                        guard,
                                        action,
                                        input,
                                    } => {
                                        self.base.check_budget_before_step()?;
                                        let output = self
                                            .execute_resolved_agent(
                                                name,
                                                agent,
                                                guard.as_ref(),
                                                action.as_deref(),
                                                input.as_ref(),
                                            )
                                            .await?;
                                        wave_outputs.push((name.clone(), output));
                                        self.base.check_token_budget_after_work()?;
                                    }
                                    ResolvedStep::Parallel(branches) => {
                                        self.base.check_budget_before_step()?;
                                        let branch_outs =
                                            self.execute_resolved_steps_parallel(branches).await?;
                                        wave_outputs.extend(branch_outs);
                                        self.base.check_token_budget_after_work()?;
                                    }
                                    ResolvedStep::Guard(_) => {}
                                }
                            }
                            all_outputs.extend(wave_outputs.iter().cloned());
                            last_wave_outputs = wave_outputs;
                            continue;
                        }

                        self.base
                            .set_parallel_count(wave_branch_width(wave_steps))
                            .await;
                        self.base.check_budget_before_step()?;

                        // Pre-agent document guardrail check for direct agents in this wave before spawning
                        for step in wave_steps {
                            if let ResolvedStep::Agent { name, .. } = step {
                                let pre_context =
                                    self.build_guardrail_context(Some(name), None, None).await;
                                if let Some(blocking) = self
                                    .check_guardrails(GuardrailType::PreAgent, &pre_context)
                                    .await?
                                {
                                    return Err(SelfwareError::Safety(
                                        SafetyError::BlockedCommand {
                                            command: format!(
                                                "Agent '{}' blocked by guardrails before execution",
                                                name
                                            ),
                                            reason: format!("{} violations found", blocking.len()),
                                        },
                                    ));
                                }
                            }
                        }

                        let mut handles = Vec::with_capacity(wave_steps.len());
                        for step in wave_steps {
                            let runtime = self.clone();
                            match step {
                                ResolvedStep::Agent {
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
                                            .execute_resolved_agent(
                                                &agent_name,
                                                &agent_def,
                                                step_guard.as_ref(),
                                                step_action.as_deref(),
                                                step_input.as_ref(),
                                            )
                                            .await?;
                                        Ok::<Vec<(String, String)>, SelfwareError>(vec![(
                                            agent_name, output,
                                        )])
                                    }));
                                }
                                ResolvedStep::Parallel(branches) => {
                                    let cloned_branches = branches.clone();
                                    handles.push(crate::tools::workspace_root::spawn(async move {
                                        runtime
                                            .execute_resolved_steps_parallel(&cloned_branches)
                                            .await
                                    }));
                                }
                                ResolvedStep::Guard(_) => {}
                            }
                        }

                        let wave_outputs = collect_wave_outputs_ordered(handles).await?;
                        self.base.check_token_budget_after_work()?;
                        all_outputs.extend(wave_outputs.iter().cloned());
                        last_wave_outputs = wave_outputs;
                    }
                }
            }

            Ok(all_outputs)
        })
    }

    async fn execute_resolved_steps_sequential(
        &self,
        steps: &[ResolvedStep],
        outputs: &mut HashMap<String, String>,
    ) -> crate::errors::Result<()> {
        let mut last_agents: Vec<(String, String)> = Vec::new();
        for (idx, step) in steps.iter().enumerate() {
            match step {
                ResolvedStep::Agent {
                    name,
                    agent,
                    guard,
                    action,
                    input,
                } => {
                    self.base.set_parallel_count(1).await;
                    let output = self
                        .execute_resolved_agent(
                            name,
                            agent,
                            guard.as_ref(),
                            action.as_deref(),
                            input.as_ref(),
                        )
                        .await?;
                    outputs.insert(name.clone(), output.clone());
                    last_agents = vec![(name.clone(), output)];
                }
                ResolvedStep::Parallel(branches) => {
                    let branch_outputs = self.execute_resolved_steps_parallel(branches).await?;
                    for (k, v) in &branch_outputs {
                        outputs.insert(k.clone(), v.clone());
                    }
                    last_agents = branch_outputs;
                }
                ResolvedStep::Guard(guard) => {
                    let default_type = if last_agents.is_empty() {
                        GuardrailType::PreAgent
                    } else {
                        GuardrailType::PostAgent
                    };
                    let next_agent = steps.get(idx + 1).and_then(|s| match s {
                        ResolvedStep::Agent { name, .. } => Some(name.as_str()),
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
        Ok(())
    }

    /// Execute agents in sequence with guardrails
    async fn execute_sequential(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
        _workflow_name: &str,
    ) -> crate::errors::Result<ExecutionResult> {
        debug!("Executing sequential workflow with guardrails");
        let workflow_start = std::time::Instant::now();

        let mut outputs = HashMap::new();
        let steps = resolve_workflow_steps(doc, workflow)?;
        self.execute_resolved_steps_sequential(&steps, &mut outputs)
            .await?;

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status: if self.base.dry_run {
                ExecutionStatus::DryRun
            } else {
                ExecutionStatus::Completed
            },
            outputs,
            duration_ms,
        })
    }

    /// Execute agents in parallel with guardrails
    async fn execute_parallel(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
        _workflow_name: &str,
    ) -> crate::errors::Result<ExecutionResult> {
        debug!("Executing parallel workflow with guardrails");
        let workflow_start = std::time::Instant::now();

        let steps = resolve_workflow_steps(doc, workflow)?;
        let prepared_merge = match &workflow.merge {
            Some(merge) => Some(SwlRuntime::prepare_aggregate_stage(merge, doc).ok_or_else(
                || {
                    SelfwareError::Internal(format!(
                        "merge stage references unknown agent '{}'",
                        merge.agent
                    ))
                },
            )?),
            None => None,
        };
        let ordered_outputs = self.execute_resolved_steps_parallel(&steps).await?;
        let mut outputs: HashMap<String, String> = ordered_outputs.into_iter().collect();

        if let Some((merge_name, merge_agent, merge_input)) = prepared_merge {
            self.base.set_parallel_count(1).await;
            let merge_out = self
                .execute_resolved_agent(&merge_name, &merge_agent, None, None, merge_input.as_ref())
                .await?;
            outputs.insert(merge_name, merge_out);
        }

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status: if self.base.dry_run {
                ExecutionStatus::DryRun
            } else {
                ExecutionStatus::Completed
            },
            outputs,
            duration_ms,
        })
    }

    /// Execute map-reduce workflow with guardrails
    async fn execute_map_reduce(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
        _workflow_name: &str,
    ) -> crate::errors::Result<ExecutionResult> {
        debug!("Executing map-reduce workflow with guardrails");
        let workflow_start = std::time::Instant::now();

        // Map phase: execute declared map targets/branches in parallel
        let map_steps = resolve_workflow_steps(doc, workflow)?;
        let prepared_reduce = match &workflow.reduce {
            Some(ReduceStage::Aggregate(agg)) => Some(
                SwlRuntime::prepare_aggregate_stage(agg, doc).ok_or_else(|| {
                    SelfwareError::Internal(format!(
                        "reduce stage references unknown agent '{}'",
                        agg.agent
                    ))
                })?,
            ),
            Some(ReduceStage::Code(_)) => {
                return Err(SelfwareError::Internal(
                    "ReduceStage::Code is not supported by GuardedSwlRuntime; use an aggregate reduce agent instead"
                        .to_string(),
                ));
            }
            None => None,
        };
        let mut outputs: HashMap<String, String> = self
            .execute_resolved_steps_parallel(&map_steps)
            .await?
            .into_iter()
            .collect();

        // Reduce phase: honor the reduce stage (`instruction` + `inputs`) declared on the workflow.
        if let Some((reduce_name, reduce_agent, reduce_input)) = prepared_reduce {
            self.base.set_parallel_count(1).await;
            let reduce_output = self
                .execute_resolved_agent(
                    &reduce_name,
                    &reduce_agent,
                    None,
                    None,
                    reduce_input.as_ref(),
                )
                .await?;
            outputs.insert(reduce_name, reduce_output);
        }

        let duration_ms = workflow_start.elapsed().as_millis() as u64;

        Ok(ExecutionResult {
            status: if self.base.dry_run {
                ExecutionStatus::DryRun
            } else {
                ExecutionStatus::Completed
            },
            outputs,
            duration_ms,
        })
    }

    /// Execute conditional workflow with guardrails
    async fn execute_conditional(
        &self,
        doc: &SwlDocument,
        workflow: &WorkflowDefinition,
        _workflow_name: &str,
    ) -> crate::errors::Result<ExecutionResult> {
        debug!("Executing conditional workflow with guardrails");
        let workflow_start = std::time::Instant::now();

        let steps = resolve_workflow_steps(doc, workflow)?;
        let mut idx = 0;

        // Run any leading standalone guards before the condition agent
        while idx < steps.len() {
            if let ResolvedStep::Guard(guard) = &steps[idx] {
                let next_agent = steps.get(idx + 1).and_then(|s| match s {
                    ResolvedStep::Agent { name, .. } => Some(name.as_str()),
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
            let (condition_key, condition_result) = match &steps[idx] {
                ResolvedStep::Agent {
                    name,
                    agent,
                    guard,
                    action,
                    input,
                } => {
                    self.base.set_parallel_count(1).await;
                    let text = self
                        .execute_resolved_agent(
                            name,
                            agent,
                            guard.as_ref(),
                            action.as_deref(),
                            input.as_ref(),
                        )
                        .await?;
                    if text.trim().is_empty() {
                        return Err(SelfwareError::Internal(format!(
                            "Conditional step '{name}' produced empty condition output"
                        )));
                    }
                    (name.clone(), text)
                }
                ResolvedStep::Parallel(branches) => {
                    let branch_outs = self.execute_resolved_steps_parallel(branches).await?;
                    let (k, text) = branch_outs.first().ok_or_else(|| {
                        SelfwareError::Internal(
                            "Conditional parallel step produced no condition output".to_string(),
                        )
                    })?;
                    if text.trim().is_empty() {
                        return Err(SelfwareError::Internal(format!(
                            "Conditional step '{k}' produced empty condition output"
                        )));
                    }
                    (k.clone(), text.clone())
                }
                ResolvedStep::Guard(_) => {
                    return Err(SelfwareError::Internal(
                        "Conditional workflow missing condition evaluator step".to_string(),
                    ));
                }
            };

            let mut outputs = HashMap::new();
            outputs.insert(condition_key, condition_result.clone());

            if condition_result_is_true(&condition_result) {
                self.execute_resolved_steps_sequential(&steps[idx + 1..], &mut outputs)
                    .await?;
            }
            let duration_ms = workflow_start.elapsed().as_millis() as u64;
            return Ok(ExecutionResult {
                status: if self.base.dry_run {
                    ExecutionStatus::DryRun
                } else {
                    ExecutionStatus::Completed
                },
                outputs,
                duration_ms,
            });
        }

        Err(SelfwareError::Internal(
            "Conditional workflow has no condition step to evaluate".to_string(),
        ))
    }

    /// Execute a single agent with guardrails.
    ///
    /// Pre-agent and post-agent guardrail checks are run around the base
    /// runtime's agent execution.  If a pre-agent guardrail blocks, the
    /// agent is not executed and an error is returned.  If a post-agent
    /// guardrail blocks, the agent's output is rejected.
    #[allow(dead_code)]
    async fn execute_agent_with_guardrails(
        &self,
        name: &str,
        agent: &AgentDefinition,
        step_tool_guard: Option<&GuardrailDef>,
    ) -> crate::errors::Result<String> {
        self.execute_agent_with_guardrails_and_input(name, agent, step_tool_guard, None, None)
            .await
    }

    async fn execute_agent_with_guardrails_and_input(
        &self,
        name: &str,
        agent: &AgentDefinition,
        step_tool_guard: Option<&GuardrailDef>,
        action: Option<&str>,
        input: Option<&serde_yaml::Value>,
    ) -> crate::errors::Result<String> {
        // Pre-agent guardrail check
        let pre_context = self.build_guardrail_context(Some(name), None, None).await;
        if let Some(blocking) = self
            .check_guardrails(GuardrailType::PreAgent, &pre_context)
            .await?
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!("Agent '{}' blocked by pre-execution guardrails", name),
                reason: format!("{} violations found", blocking.len()),
            }));
        }

        // Execute the agent via the base runtime (also hosting any step-level pre_tool/post_tool guard)
        let output = self
            .execute_agent_internal_with_input(name, agent, step_tool_guard, action, input)
            .await?;

        // Post-agent guardrail check
        let post_context = self
            .build_guardrail_context(Some(name), Some(&output), None)
            .await;
        if let Some(blocking) = self
            .check_guardrails(GuardrailType::PostAgent, &post_context)
            .await?
        {
            return Err(SelfwareError::Safety(SafetyError::BlockedCommand {
                command: format!(
                    "Agent '{}' output blocked by post-execution guardrails",
                    name
                ),
                reason: format!("{} violations found", blocking.len()),
            }));
        }

        Ok(output)
    }

    /// Internal agent execution — delegates to the base runtime's real
    /// agent execution path (the same LLM call + tool-call loop used by
    /// the non-guarded runtime) so that workflows actually run agents
    /// instead of returning placeholder strings.
    async fn execute_agent_internal_with_input(
        &self,
        name: &str,
        agent: &AgentDefinition,
        step_tool_guard: Option<&GuardrailDef>,
        action: Option<&str>,
        input: Option<&serde_yaml::Value>,
    ) -> crate::errors::Result<String> {
        info!("Executing agent with guardrails: {}", name);
        self.base
            .execute_agent_with_step_guard_and_input(name, agent, step_tool_guard, action, input)
            .await
    }

    /// Get telemetry summary
    pub async fn get_telemetry_summary(&self) -> super::WorkflowTelemetry {
        self.base.get_telemetry_summary().await
    }

    /// Export telemetry as JSON
    pub async fn export_telemetry_json(&self) -> crate::errors::Result<String> {
        self.base.export_telemetry_json().await
    }

    /// Get guardrail telemetry events
    pub async fn get_guardrail_telemetry(
        &self,
    ) -> Vec<crate::swl::guardrails::GuardrailTelemetryEvent> {
        let enforcer = self.enforcer.lock().await;
        enforcer.get_telemetry_events().await
    }
}

/// Resolved workflow step in execution order, preserving step-level guards and parallel branches.
#[derive(Debug, Clone)]
pub(crate) enum ResolvedStep {
    Agent {
        name: String,
        agent: Box<AgentDefinition>,
        guard: Option<Guardrail>,
        action: Option<String>,
        input: Option<serde_yaml::Value>,
    },
    Guard(Guardrail),
    Parallel(Vec<ResolvedStep>),
}

/// Resolve the declared execution plan for any SWL workflow (`Sequential`, `Parallel`,
/// `MapReduce`, or `Conditional`), preserving step-level `guard`s and nested `parallel`
/// branches. Falls back to `doc.agents` map order only when no steps/map targets are declared.
pub(crate) fn resolve_workflow_steps(
    doc: &SwlDocument,
    workflow: &WorkflowDefinition,
) -> crate::errors::Result<Vec<ResolvedStep>> {
    if let Some(merge) = &workflow.merge {
        if merge.agent.trim().is_empty() || !doc.agents.contains_key(&merge.agent) {
            return Err(SelfwareError::Internal(format!(
                "merge stage references unknown agent '{}'",
                merge.agent
            )));
        }
    }
    if let Some(ReduceStage::Aggregate(agg)) = &workflow.reduce {
        if agg.agent.trim().is_empty() || !doc.agents.contains_key(&agg.agent) {
            return Err(SelfwareError::Internal(format!(
                "reduce stage references unknown agent '{}'",
                agg.agent
            )));
        }
    }

    if !workflow.steps.is_empty() {
        return resolve_step_slice(doc, &workflow.steps);
    }

    if matches!(workflow.workflow_type, WorkflowType::MapReduce) {
        if let Some(map) = &workflow.map {
            if let Some(parallel) = &map.parallel {
                return resolve_step_slice(doc, &parallel.branches);
            }
            if !map.targets.is_empty() {
                let mut out = Vec::with_capacity(map.targets.len());
                for target in &map.targets {
                    let Some(agent) = doc.agents.get(target) else {
                        return Err(SelfwareError::Internal(format!(
                            "map stage references unknown agent '{target}'"
                        )));
                    };
                    out.push(ResolvedStep::Agent {
                        name: target.clone(),
                        agent: Box::new(agent.clone()),
                        guard: None,
                        action: None,
                        input: map.input.clone(),
                    });
                }
                return Ok(out);
            }
        }
    }

    Ok(doc
        .agents
        .iter()
        .map(|(name, agent)| ResolvedStep::Agent {
            name: name.clone(),
            agent: Box::new(agent.clone()),
            guard: None,
            action: None,
            input: None,
        })
        .collect())
}

fn resolve_step_slice(
    doc: &SwlDocument,
    steps: &[WorkflowStep],
) -> crate::errors::Result<Vec<ResolvedStep>> {
    let mut resolved = Vec::with_capacity(steps.len());
    for (idx, step) in steps.iter().enumerate() {
        if let Some(name) = step.agent.as_ref().or(step.delegate.as_ref()) {
            let Some(agent) = doc.agents.get(name) else {
                return Err(SelfwareError::Internal(format!(
                    "workflow step {idx} references unknown agent '{name}'"
                )));
            };
            resolved.push(ResolvedStep::Agent {
                name: name.clone(),
                agent: Box::new(agent.clone()),
                guard: step.guard.clone(),
                action: step.action.clone(),
                input: step.input.clone(),
            });
        } else if let Some(parallel) = &step.parallel {
            let branches = resolve_step_slice(doc, &parallel.branches)?;
            let run_guard_before = step
                .guard
                .as_ref()
                .and_then(|g| g.guardrail_type.as_deref())
                .and_then(GuardrailType::parse_str)
                .is_some_and(|gt| {
                    matches!(
                        gt,
                        GuardrailType::PreAgent
                            | GuardrailType::PreWorkflow
                            | GuardrailType::PreTool
                            | GuardrailType::PostTool
                    )
                });
            if run_guard_before {
                if let Some(guard) = &step.guard {
                    resolved.push(ResolvedStep::Guard(guard.clone()));
                }
                resolved.push(ResolvedStep::Parallel(branches));
            } else {
                resolved.push(ResolvedStep::Parallel(branches));
                if let Some(guard) = &step.guard {
                    resolved.push(ResolvedStep::Guard(guard.clone()));
                }
            }
        } else if let Some(guard) = &step.guard {
            resolved.push(ResolvedStep::Guard(guard.clone()));
        } else {
            return Err(SelfwareError::Internal(format!(
                "workflow step {idx} declares neither `agent`, `delegate`, `parallel`, nor `guard`"
            )));
        }
    }
    Ok(resolved)
}

/// Ordered stages of a parallel step list: waves of concurrent steps separated by
/// standalone guard barriers and nested `parallel` blocks so trailing aggregators
/// form a subsequent wave.
pub(crate) enum ParallelStage<'a> {
    Wave(Vec<&'a ResolvedStep>),
    Guard(&'a Guardrail),
}

pub(crate) fn plan_parallel_stages(steps: &[ResolvedStep]) -> Vec<ParallelStage<'_>> {
    let mut stages = Vec::new();
    let mut current_wave = Vec::new();
    for step in steps {
        match step {
            ResolvedStep::Guard(guard) => {
                if !current_wave.is_empty() {
                    stages.push(ParallelStage::Wave(std::mem::take(&mut current_wave)));
                }
                stages.push(ParallelStage::Guard(guard));
            }
            ResolvedStep::Parallel(_) => {
                if !current_wave.is_empty() {
                    stages.push(ParallelStage::Wave(std::mem::take(&mut current_wave)));
                }
                stages.push(ParallelStage::Wave(vec![step]));
            }
            ResolvedStep::Agent { .. } => {
                current_wave.push(step);
            }
        }
    }
    if !current_wave.is_empty() {
        stages.push(ParallelStage::Wave(current_wave));
    }
    stages
}

pub(crate) fn wave_branch_width(wave_steps: &[&ResolvedStep]) -> usize {
    if wave_steps.len() == 1 {
        if let ResolvedStep::Parallel(branches) = wave_steps[0] {
            return branches
                .iter()
                .filter(|s| !matches!(s, ResolvedStep::Guard(_)))
                .count()
                .max(1);
        }
    }
    wave_steps
        .iter()
        .filter(|s| !matches!(s, ResolvedStep::Guard(_)))
        .count()
        .max(1)
}

/// Active-workflow step guardrails that run at workflow-level checkpoints.
#[derive(Debug, Default)]
pub(crate) struct WorkflowStepGuards {
    pub pre_workflow: Vec<GuardrailDef>,
    pub post_workflow: Vec<GuardrailDef>,
}

fn collect_typed_step_guardrails(
    steps: &[WorkflowStep],
    workflow_name: &str,
    include_workflow_checkpoints: bool,
    out: &mut Vec<Guardrail>,
) {
    for (idx, step) in steps.iter().enumerate() {
        if let Some((guard, raw_type)) = step
            .guard
            .as_ref()
            .and_then(|g| g.guardrail_type.as_ref().map(|t| (g, t.as_str())))
        {
            match GuardrailType::parse_str(raw_type) {
                Some(GuardrailType::PreTool | GuardrailType::PostTool) => {
                    let mut cloned = guard.clone();
                    if cloned.name.is_none() {
                        cloned.name = Some(format!("{workflow_name}_step_{idx}_guard"));
                    }
                    out.push(cloned);
                }
                Some(GuardrailType::PreWorkflow | GuardrailType::PostWorkflow)
                    if include_workflow_checkpoints =>
                {
                    let mut cloned = guard.clone();
                    if cloned.name.is_none() {
                        cloned.name = Some(format!("{workflow_name}_step_{idx}_guard"));
                    }
                    out.push(cloned);
                }
                None => {
                    out.push(guard.clone());
                }
                _ => {}
            }
        }
        if let Some(parallel) = &step.parallel {
            collect_typed_step_guardrails(
                &parallel.branches,
                workflow_name,
                include_workflow_checkpoints,
                out,
            );
        }
    }
}

pub(crate) fn validate_and_collect_workflow_step_guards(
    enforcer: &GuardrailEnforcer,
    steps: &[WorkflowStep],
    workflow_name: &str,
    out: &mut WorkflowStepGuards,
) -> crate::errors::Result<()> {
    for (idx, step) in steps.iter().enumerate() {
        if let Some(guard) = &step.guard {
            let def = enforcer.build_step_guardrail_def(
                guard,
                GuardrailType::PostAgent,
                &format!("{workflow_name}_step_{idx}_guard"),
            )?;
            match def.guardrail_type {
                GuardrailType::PreWorkflow => out.pre_workflow.push(def),
                GuardrailType::PostWorkflow => out.post_workflow.push(def),
                GuardrailType::PreAgent
                | GuardrailType::PostAgent
                | GuardrailType::PreTool
                | GuardrailType::PostTool => {}
            }
        }
        if let Some(parallel) = &step.parallel {
            validate_and_collect_workflow_step_guards(
                enforcer,
                &parallel.branches,
                workflow_name,
                out,
            )?;
        }
    }
    Ok(())
}

/// Resolve the ordered list of `(agent_name, AgentDefinition)` pairs for a workflow.
///
/// Declared `steps` (or `map` stage) define execution order and subset; when empty,
/// falls back to the document's `agents` map order for backwards compatibility.
#[cfg(test)]
pub(crate) fn resolve_declared_agents(
    doc: &SwlDocument,
    workflow: &WorkflowDefinition,
) -> crate::errors::Result<Vec<(String, AgentDefinition)>> {
    let steps = resolve_workflow_steps(doc, workflow)?;
    let mut agents = Vec::new();
    fn flatten(steps: &[ResolvedStep], out: &mut Vec<(String, AgentDefinition)>) {
        for step in steps {
            match step {
                ResolvedStep::Agent { name, agent, .. } => {
                    out.push((name.clone(), (**agent).clone()));
                }
                ResolvedStep::Parallel(branches) => flatten(branches, out),
                ResolvedStep::Guard(_) => {}
            }
        }
    }
    flatten(&steps, &mut agents);
    Ok(agents)
}

/// Evaluate an agent's condition output for a conditional workflow.
///
/// Matches the base runtime's policy: the trimmed output must be exactly a
/// recognized truthy token. The previous substring check
/// (`contains("true")`) treated "untrue", "true_value", or any prose
/// mentioning the word "true" as a green light to run the branch.
pub(crate) fn condition_result_is_true(result: &str) -> bool {
    let trimmed = result.trim();
    trimmed.eq_ignore_ascii_case("true")
        || trimmed.eq_ignore_ascii_case("yes")
        || trimmed == "1"
        || trimmed.eq_ignore_ascii_case("t")
        || trimmed.eq_ignore_ascii_case("y")
}

/// Select the reducer agent for a map-reduce workflow, honoring the declared
/// reduce stage. `ReduceStage::Aggregate` names the reducer explicitly;
/// `ReduceStage::Code` has no supported runtime agent and returns `None`
/// (never silently falling back to an unrelated agent, per `AGENTS.md` Rule 3).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn select_reduce_agent(
    workflow: &WorkflowDefinition,
    _doc: &SwlDocument,
) -> Option<String> {
    workflow.reduce.as_ref().and_then(|reduce| match reduce {
        ReduceStage::Aggregate(agg) => Some(agg.agent.clone()),
        ReduceStage::Code(_) => None,
    })
}

struct AbortHandlesOnDrop(Vec<tokio::task::AbortHandle>);

impl Drop for AbortHandlesOnDrop {
    fn drop(&mut self) {
        for handle in &self.0 {
            handle.abort();
        }
    }
}

/// Collect the outputs of a parallel wave in deterministic declared order,
/// aborting and draining remaining sibling handles immediately on first error
/// or panic.
pub(crate) async fn collect_wave_outputs_ordered(
    handles: Vec<tokio::task::JoinHandle<crate::errors::Result<Vec<(String, String)>>>>,
) -> crate::errors::Result<Vec<(String, String)>> {
    use futures::stream::{FuturesUnordered, StreamExt};

    let mut abort_guard = AbortHandlesOnDrop(handles.iter().map(|h| h.abort_handle()).collect());
    let mut slots: Vec<Option<Vec<(String, String)>>> = vec![None; handles.len()];
    let mut pending: FuturesUnordered<_> = handles
        .into_iter()
        .enumerate()
        .map(|(idx, handle)| async move { (idx, handle.await) })
        .collect();

    while let Some((idx, res)) = pending.next().await {
        match res {
            Ok(Ok(branch_outputs)) => {
                slots[idx] = Some(branch_outputs);
            }
            Ok(Err(e)) => {
                warn!("Agent failed: {}", e);
                for abort_handle in &abort_guard.0 {
                    abort_handle.abort();
                }
                while pending.next().await.is_some() {}
                abort_guard.0.clear();
                return Err(e);
            }
            Err(join_err) => {
                error!("Agent task panicked: {}", join_err);
                for abort_handle in &abort_guard.0 {
                    abort_handle.abort();
                }
                while pending.next().await.is_some() {}
                abort_guard.0.clear();
                return Err(SelfwareError::Internal(format!(
                    "Agent task panicked or was cancelled: {}",
                    join_err
                )));
            }
        }
    }
    abort_guard.0.clear();

    let mut outputs = Vec::new();
    for slot in slots.into_iter().flatten() {
        outputs.extend(slot);
    }
    Ok(outputs)
}

/// Collect the outputs of parallel agent tasks.
///
/// Agent errors are propagated, and a panicked (or cancelled) task is
/// converted into a workflow failure — panics must not be swallowed while
/// the workflow reports `Completed`. Remaining siblings are aborted and drained
/// immediately on the first failure.
#[cfg(test)]
async fn collect_agent_outputs(
    handles: Vec<tokio::task::JoinHandle<crate::errors::Result<(String, String)>>>,
) -> crate::errors::Result<HashMap<String, String>> {
    use futures::stream::{FuturesUnordered, StreamExt};

    let mut abort_guard = AbortHandlesOnDrop(handles.iter().map(|h| h.abort_handle()).collect());
    let mut slots: Vec<Option<(String, String)>> = vec![None; handles.len()];
    let mut pending: FuturesUnordered<_> = handles
        .into_iter()
        .enumerate()
        .map(|(idx, handle)| async move { (idx, handle.await) })
        .collect();

    while let Some((idx, res)) = pending.next().await {
        match res {
            Ok(Ok(pair)) => {
                slots[idx] = Some(pair);
            }
            Ok(Err(e)) => {
                warn!("Agent failed: {}", e);
                for abort_handle in &abort_guard.0 {
                    abort_handle.abort();
                }
                while pending.next().await.is_some() {}
                abort_guard.0.clear();
                return Err(e);
            }
            Err(join_err) => {
                error!("Agent task panicked: {}", join_err);
                for abort_handle in &abort_guard.0 {
                    abort_handle.abort();
                }
                while pending.next().await.is_some() {}
                abort_guard.0.clear();
                return Err(SelfwareError::Internal(format!(
                    "Agent task panicked or was cancelled: {}",
                    join_err
                )));
            }
        }
    }
    abort_guard.0.clear();

    let mut outputs = HashMap::new();
    for (name, output) in slots.into_iter().flatten() {
        outputs.insert(name, output);
    }
    Ok(outputs)
}

impl Clone for GuardedSwlRuntime {
    fn clone(&self) -> Self {
        // Faithful clone of the base runtime: shares client / tool registry /
        // execution context and preserves the dry-run flag. The previous
        // implementation substituted a fresh `SwlRuntime::new_dry_run()`, so
        // guarded parallel and map-reduce workflows returned `[DRY-RUN]`
        // placeholder strings from every spawned agent while reporting
        // `ExecutionStatus::Completed`.
        Self {
            base: self.base.clone(),
            enforcer: Arc::clone(&self.enforcer),
            current_workflow: Arc::clone(&self.current_workflow),
        }
    }
}

/// Builder for creating guarded runtimes
pub struct GuardedRuntimeBuilder {
    client: Option<Arc<ApiClient>>,
    tool_registry: Option<Arc<ToolRegistry>>,
    enforcer: GuardrailEnforcer,
    dry_run: bool,
}

impl GuardedRuntimeBuilder {
    /// Create a new builder
    pub fn new() -> Self {
        Self {
            client: None,
            tool_registry: None,
            enforcer: GuardrailEnforcer::new(),
            dry_run: false,
        }
    }

    /// Set the API client
    pub fn with_client(mut self, client: impl Into<Arc<ApiClient>>) -> Self {
        self.client = Some(client.into());
        self
    }

    /// Set the tool registry
    pub fn with_tool_registry(mut self, registry: Arc<ToolRegistry>) -> Self {
        self.tool_registry = Some(registry);
        self
    }

    /// Set verbose mode for guardrails
    pub fn with_verbose_guardrails(mut self) -> Self {
        self.enforcer = GuardrailEnforcer::new_verbose();
        self
    }

    /// Enable dry run mode
    pub fn with_dry_run(mut self) -> Self {
        self.dry_run = true;
        self
    }

    /// Build the runtime
    pub fn build(self) -> GuardedSwlRuntime {
        let enforcer = Arc::new(Mutex::new(self.enforcer));
        let mut runtime = if self.dry_run || self.client.is_none() {
            GuardedSwlRuntime::new_dry_run()
        } else if let Some(client) = self.client {
            if let Some(registry) = self.tool_registry {
                GuardedSwlRuntime::with_tool_registry(client, registry)
            } else {
                GuardedSwlRuntime::new(client)
            }
        } else {
            GuardedSwlRuntime::new_dry_run()
        };
        runtime.base = runtime.base.with_enforcer(Arc::clone(&enforcer));
        runtime.enforcer = enforcer;
        runtime
    }
}

impl Default for GuardedRuntimeBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/runtime/guarded/guarded_test.rs"]
mod tests;

#[cfg(test)]
mod budget_honesty_regression_tests {
    use super::*;

    #[tokio::test]
    async fn guarded_runtime_enforces_post_body_budget_zero_total_and_parallel_waves() {
        let swl = r#"
version: "1.0"
name: guarded_budget_test
agents:
  worker:
    model: mock-model
    role: helper
    instruction: answer briefly
workflows:
  single_capped:
    type: sequential
    max_tokens: 100
    steps:
      - name: s1
        agent: worker
        action: "run"
  parallel_capped:
    type: parallel
    max_tokens: 100
    steps:
      - name: p1
        agent: worker
        action: "run"
      - name: p2
        agent: worker
        action: "run"
      - name: p3
        agent: worker
        action: "run"
      - name: p4
        agent: worker
        action: "run"
"#;
        let doc = crate::swl::parse_document(swl).unwrap();

        // 1. Single-step workflow exceeding max_tokens returns Err instead of Completed.
        let over_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(80, 40, 120)
            .build()
            .await;
        let mut cfg = crate::config::Config {
            endpoint: format!("{}/v1", over_srv.url()),
            model: "mock-model".to_string(),
            max_tokens: 256,
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        let over_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let over_err = over_rt
            .execute_workflow(&doc, "single_capped", HashMap::new())
            .await
            .expect_err("GuardedSwlRuntime must fail 1-step workflow exceeding max_tokens");
        assert!(
            over_err
                .to_string()
                .contains("exceeded max_tokens budget (120 >= 100)"),
            "unexpected error: {over_err}"
        );
        over_srv.stop().await;

        // 2. Explicit total_tokens=0 with nonzero components fails closed under max_tokens.
        let zero_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(30, 20, 0)
            .build()
            .await;
        cfg.endpoint = format!("{}/v1", zero_srv.url());
        let zero_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let zero_err = zero_rt
            .execute_workflow(&doc, "single_capped", HashMap::new())
            .await
            .expect_err("GuardedSwlRuntime must fail explicit total_tokens=0 under max_tokens");
        assert!(
            zero_err
                .to_string()
                .contains("halted under max_tokens budget (100)"),
            "unexpected error: {zero_err}"
        );
        zero_srv.stop().await;

        // 3. Parallel 4-branch wave (60 tokens each, max_tokens=100) stops after 2 calls.
        let wave_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(40, 20, 60)
            .build()
            .await;
        cfg.endpoint = format!("{}/v1", wave_srv.url());
        let wave_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let wave_err = wave_rt
            .execute_workflow(&doc, "parallel_capped", HashMap::new())
            .await
            .expect_err("GuardedSwlRuntime parallel wave exceeding max_tokens must fail");
        assert!(
            wave_err
                .to_string()
                .contains("exceeded max_tokens budget (120 >= 100)"),
            "unexpected error: {wave_err}"
        );
        assert_eq!(wave_srv.captured_request_bodies().await.len(), 2);
        wave_srv.stop().await;

        // 4. GuardedSwlRuntime preserves exact 20/0/20 provider usage even with long assistant text,
        // and rejects 0/20/20 (prompt_tokens == 0) as unmetered under max_tokens.
        let zero_comp_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_response("long guarded response ".repeat(40))
            .with_usage(20, 0, 20)
            .build()
            .await;
        cfg.endpoint = format!("{}/v1", zero_comp_srv.url());
        let zero_comp_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let zero_comp_res = zero_comp_rt
            .execute_workflow(&doc, "single_capped", HashMap::new())
            .await
            .expect("GuardedSwlRuntime must book exact 20/0/20 without local completion estimate");
        assert_eq!(zero_comp_res.status, ExecutionStatus::Completed);
        assert_eq!(zero_comp_rt.get_telemetry_summary().await.total_tokens, 20);
        zero_comp_srv.stop().await;

        let zero_prompt_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(0, 20, 20)
            .build()
            .await;
        cfg.endpoint = format!("{}/v1", zero_prompt_srv.url());
        let zero_prompt_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let zero_prompt_err = zero_prompt_rt
            .execute_workflow(&doc, "single_capped", HashMap::new())
            .await
            .expect_err("GuardedSwlRuntime must reject prompt_tokens=0 under max_tokens");
        assert!(
            zero_prompt_err
                .to_string()
                .contains("halted under max_tokens budget (100)"),
            "unexpected error: {zero_prompt_err}"
        );
        zero_prompt_srv.stop().await;

        // 5. Uncapped workflow with total_tokens=0 completes but marks telemetry incomplete
        // and keeps fallback tokens out of total_tokens.
        let uncapped_swl = r#"
version: "1.0"
name: guarded_uncapped_unmetered_test
agents:
  worker:
    model: mock-model
    role: helper
    instruction: answer briefly
workflows:
  single_uncapped:
    type: sequential
    steps:
      - name: s1
        agent: worker
        action: "run"
"#;
        let uncapped_doc = crate::swl::parse_document(uncapped_swl).unwrap();
        let uncapped_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_usage(30, 20, 0)
            .build()
            .await;
        cfg.endpoint = format!("{}/v1", uncapped_srv.url());
        let uncapped_rt = GuardedSwlRuntime::new(Arc::new(ApiClient::new(&cfg).unwrap()));
        let uncapped_res = uncapped_rt
            .execute_workflow(&uncapped_doc, "single_uncapped", HashMap::new())
            .await
            .expect("uncapped guarded workflow should complete");
        assert_eq!(uncapped_res.status, ExecutionStatus::Completed);
        let summary = uncapped_rt.get_telemetry_summary().await;
        assert!(!summary.token_accounting_complete);
        assert_eq!(summary.unmetered_llm_calls, 1);
        assert_eq!(summary.total_tokens, 0);
        assert_eq!(summary.estimated_fallback_tokens, 50);
        let exported: serde_json::Value =
            serde_json::from_str(&uncapped_rt.export_telemetry_json().await.unwrap()).unwrap();
        assert_eq!(
            exported["token_accounting_complete"],
            serde_json::json!(false)
        );
        assert_eq!(exported["unmetered_llm_calls"], serde_json::json!(1));
        assert_eq!(exported["total_tokens"], serde_json::json!(0));
        assert_eq!(exported["estimated_fallback_tokens"], serde_json::json!(50));
        uncapped_srv.stop().await;
    }

    #[tokio::test]
    async fn guarded_swl_runtime_rejects_empty_content_and_reasoning_across_all_workflow_types() {
        let empty_srv = crate::testing::mock_api::MockLlmServer::builder()
            .with_default_response(crate::testing::mock_api::MockResponse::Finished {
                content: "   ".to_string(),
                reasoning: Some("\n\t".to_string()),
                finish_reason: "stop".to_string(),
            })
            .build()
            .await;

        let mut cfg = crate::config::Config {
            endpoint: format!("{}/v1", empty_srv.url()),
            model: "mock-model".to_string(),
            max_tokens: 256,
            ..Default::default()
        };
        cfg.retry.max_retries = 0;

        let swl = r#"
version: "1.0"
name: guarded_empty_reply_rejection_test
agents:
  worker_a:
    model: mock-model
    role: helper
    instruction: answer briefly
  worker_b:
    model: mock-model
    role: helper
    instruction: answer briefly
  empty_echo:
    model: mock-model
    role: helper
    instruction: "   "
workflows:
  seq_flow:
    type: sequential
    steps:
      - name: s1
        agent: worker_a
        action: "run"
  par_flow:
    type: parallel
    steps:
      - name: p1
        agent: worker_a
        action: "run"
      - name: p2
        agent: worker_b
        action: "run"
  mr_flow:
    type: map_reduce
    map:
      targets: [worker_a]
    reduce:
      agent: worker_b
  cond_flow:
    type: conditional
    steps:
      - name: cond_check
        agent: worker_a
        action: "run"
      - name: cond_then
        agent: worker_b
        action: "run"
  cond_empty_echo:
    type: conditional
    steps:
      - name: cond_echo
        agent: empty_echo
        action: "echo"
      - name: cond_then
        agent: worker_b
        action: "run"
"#;
        let doc = crate::swl::parse_document(swl).unwrap();
        let client = Arc::new(ApiClient::new(&cfg).unwrap());

        for wf in ["seq_flow", "par_flow", "mr_flow", "cond_flow"] {
            let rt = GuardedSwlRuntime::new(Arc::clone(&client));
            let err = rt
                .execute_workflow(&doc, wf, HashMap::new())
                .await
                .unwrap_err();
            assert!(
                err.to_string()
                    .contains("Model returned empty content and reasoning"),
                "guarded workflow {wf} must fail on empty content+reasoning, got: {err}"
            );
        }

        let echo_rt = GuardedSwlRuntime::new(Arc::clone(&client));
        let echo_err = echo_rt
            .execute_workflow(&doc, "cond_empty_echo", HashMap::new())
            .await
            .unwrap_err();
        assert!(
            echo_err
                .to_string()
                .contains("produced empty condition output"),
            "guarded conditional empty echo must fail: {echo_err}"
        );

        empty_srv.stop().await;
    }

    #[tokio::test]
    async fn guarded_swl_runtime_fails_closed_when_reduce_or_merge_agent_is_missing() {
        use crate::api::ApiClient;
        use crate::config::Config;
        use crate::swl::parser::ast::{AggregateStage, MapStage, ModelSpec};
        use crate::testing::mock_api::MockLlmServer;
        use std::collections::BTreeMap;

        let mut agents = BTreeMap::new();
        agents.insert(
            "worker_a".to_string(),
            AgentDefinition {
                model: ModelSpec::Simple("mock-model".to_string()),
                role: Some("worker".to_string()),
                instruction: Some("do work".to_string()),
                tools: Vec::new(),
                output_key: None,
                sub_agents: Vec::new(),
            },
        );

        let mut workflows = BTreeMap::new();
        workflows.insert(
            "missing_reduce_wf".to_string(),
            WorkflowDefinition {
                workflow_type: WorkflowType::MapReduce,
                description: None,
                steps: Vec::new(),
                map: Some(MapStage {
                    targets: vec!["worker_a".to_string()],
                    input: None,
                    parallel: None,
                }),
                reduce: Some(ReduceStage::Aggregate(AggregateStage {
                    agent: "nonexistent_reducer".to_string(),
                    instruction: Some("summarize".to_string()),
                    inputs: vec!["worker_a".to_string()],
                })),
                merge: None,
                budget: crate::workflows::WorkflowBudget::default(),
            },
        );
        workflows.insert(
            "missing_merge_wf".to_string(),
            WorkflowDefinition {
                workflow_type: WorkflowType::Parallel,
                description: None,
                steps: vec![WorkflowStep {
                    name: Some("s1".to_string()),
                    delegate: None,
                    agent: Some("worker_a".to_string()),
                    action: Some("run".to_string()),
                    input: None,
                    parallel: None,
                    guard: None,
                }],
                map: None,
                reduce: None,
                merge: Some(AggregateStage {
                    agent: "nonexistent_merger".to_string(),
                    instruction: Some("combine".to_string()),
                    inputs: vec!["worker_a".to_string()],
                }),
                budget: crate::workflows::WorkflowBudget::default(),
            },
        );

        let doc = SwlDocument {
            version: "1.0".to_string(),
            name: "guarded_bypass_validation_doc".to_string(),
            description: None,
            metadata: None,
            agents,
            workflows,
            guardrails: Vec::new(),
            telemetry: None,
            dashboard: None,
            state: None,
        };

        let srv = MockLlmServer::builder()
            .with_response("map output")
            .build()
            .await;
        let mut cfg = Config {
            endpoint: format!("{}/v1", srv.url()),
            model: "mock-model".to_string(),
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        let client = Arc::new(ApiClient::new(&cfg).unwrap());

        let rt = GuardedSwlRuntime::new(Arc::clone(&client));
        let reduce_err = rt
            .execute_workflow(&doc, "missing_reduce_wf", HashMap::new())
            .await
            .expect_err("guarded missing reduce agent must fail closed");
        assert!(
            matches!(reduce_err, SelfwareError::Internal(_))
                && reduce_err.to_string().contains("nonexistent_reducer"),
            "expected Internal error naming nonexistent_reducer, got: {reduce_err:?}"
        );

        let merge_err = rt
            .execute_workflow(&doc, "missing_merge_wf", HashMap::new())
            .await
            .expect_err("guarded missing merge agent must fail closed");
        assert!(
            matches!(merge_err, SelfwareError::Internal(_))
                && merge_err.to_string().contains("nonexistent_merger"),
            "expected Internal error naming nonexistent_merger, got: {merge_err:?}"
        );

        srv.stop().await;
    }
}
