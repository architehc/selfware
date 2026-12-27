use crate::errors::{Result, SelfwareError};
use crate::swl::guardrails::{GuardrailType, ViolationAction};
use crate::swl::parser::ast::{
    AgentDefinition, AggregateStage, GuardCondition, Guardrail, ParallelStage, ReduceStage,
    SwlDocument, WorkflowDefinition, WorkflowStep as SwlWorkflowStep, WorkflowType,
};
use crate::workflows::{
    LogLevel, RetryConfig, StepType, VarValue, Workflow, WorkflowBudget, WorkflowExecutor,
    WorkflowInput, WorkflowOutput, WorkflowStep,
};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct LoweredSwl {
    pub workflows: Vec<Workflow>,
    pub warnings: Vec<String>,
    /// Declared run budgets, by workflow name (unbounded ones omitted).
    pub budgets: Vec<(String, WorkflowBudget)>,
    /// Document-level `PreTool` / `PostTool` guardrails evaluated at real tool-call boundaries.
    pub tool_guardrails: Vec<Guardrail>,
    /// Step-attached `PreTool` / `PostTool` guardrails keyed by lowered step ID.
    pub step_tool_guardrails: HashMap<String, Vec<Guardrail>>,
}

impl LoweredSwl {
    /// Register every lowered workflow, with its budget, on `executor`.
    pub fn register_into(self, executor: &mut WorkflowExecutor) {
        for (name, budget) in self.budgets {
            executor.set_budget(name, budget);
        }
        for workflow in self.workflows {
            executor.enable_parallel_waves(workflow.name.clone());
            executor.register(workflow);
        }
    }
}

pub fn lower_document(doc: &SwlDocument) -> Result<LoweredSwl> {
    for (agent_name, agent) in &doc.agents {
        let _ = agent_model_params(agent, agent_name)?;
    }

    let mut lowered = Vec::new();
    let mut warnings = Vec::new();
    let mut budgets = Vec::new();
    let mut step_tool_guardrails = HashMap::new();

    let tool_guardrails = doc
        .guardrails
        .iter()
        .filter(|g| is_tool_guardrail(g))
        .cloned()
        .collect();

    for (name, workflow) in &doc.workflows {
        if let Err(err) = workflow.budget.validate() {
            return Err(SelfwareError::Internal(format!(
                "SWL workflow '{name}' invalid budget (CT-3): {err}"
            )));
        }
        let mut ctx = LoweringContext::new(doc, name, workflow);
        lowered.push(ctx.lower_workflow()?);
        warnings.extend(ctx.warnings);
        step_tool_guardrails.extend(ctx.step_tool_guardrails);
        if !workflow.budget.is_unbounded() {
            budgets.push((name.clone(), workflow.budget));
        }
    }

    Ok(LoweredSwl {
        workflows: lowered,
        warnings,
        budgets,
        tool_guardrails,
        step_tool_guardrails,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardTiming {
    Pre,
    Post,
}

impl GuardTiming {
    fn tag(self) -> &'static str {
        match self {
            GuardTiming::Pre => "pre",
            GuardTiming::Post => "post",
        }
    }
}

enum AttachedStepGuardPlan<'a> {
    Pre {
        condition: GuardCondition,
        on_violation: &'a str,
    },
    Post {
        condition: GuardCondition,
        on_violation: &'a str,
    },
}

/// Classify a step-attached `Guardrail`:
/// - `pre_*` lowers BEFORE the step with `GuardTiming::Pre`.
/// - `post_*` or untyped (`None`) lowers AFTER the step with `GuardTiming::Post`.
/// - Any unrecognized `guardrail_type` fails closed BEFORE the step (`false` / `block`).
fn classify_attached_step_guard(guard: &Guardrail) -> AttachedStepGuardPlan<'_> {
    match guard.guardrail_type.as_deref() {
        Some(raw_type) => match GuardrailType::parse_str(raw_type) {
            Some(GuardrailType::PreAgent | GuardrailType::PreTool | GuardrailType::PreWorkflow) => {
                AttachedStepGuardPlan::Pre {
                    condition: guard.condition.clone(),
                    on_violation: guard.on_violation.as_str(),
                }
            }
            Some(
                GuardrailType::PostAgent | GuardrailType::PostTool | GuardrailType::PostWorkflow,
            ) => AttachedStepGuardPlan::Post {
                condition: guard.condition.clone(),
                on_violation: guard.on_violation.as_str(),
            },
            None => AttachedStepGuardPlan::Pre {
                condition: GuardCondition::Inline("false".to_string()),
                on_violation: "block",
            },
        },
        None => AttachedStepGuardPlan::Post {
            condition: guard.condition.clone(),
            on_violation: guard.on_violation.as_str(),
        },
    }
}

fn is_standalone_guard_step(step: &SwlWorkflowStep) -> bool {
    step.guard.is_some()
        && step.delegate.is_none()
        && step.agent.is_none()
        && step.parallel.is_none()
}

fn is_tool_guardrail(guard: &Guardrail) -> bool {
    matches!(
        guard
            .guardrail_type
            .as_deref()
            .and_then(GuardrailType::parse_str),
        Some(GuardrailType::PreTool | GuardrailType::PostTool)
    )
}

fn guardrail_references_parallel_count(guard: &Guardrail) -> bool {
    let raw = match &guard.condition {
        GuardCondition::Inline(s) => s.as_str(),
        GuardCondition::Code(b) => b.code.as_str(),
    };
    raw.contains("parallel_count")
}

fn step_guard_references_parallel_count(step: &SwlWorkflowStep) -> bool {
    step.guard
        .as_ref()
        .is_some_and(guardrail_references_parallel_count)
        || step
            .parallel
            .as_ref()
            .is_some_and(|p| p.branches.iter().any(step_guard_references_parallel_count))
}

fn condition_references_tool_target(condition: &GuardCondition) -> bool {
    let raw = match condition {
        GuardCondition::Inline(s) => s.as_str(),
        GuardCondition::Code(b) => b.code.as_str(),
    };
    raw.contains("tool_input") || raw.contains("current_tool") || raw.contains("tool_name")
}

struct LoweringContext<'a> {
    doc: &'a SwlDocument,
    workflow_name: &'a str,
    workflow: &'a WorkflowDefinition,
    step_counter: usize,
    inputs: BTreeMap<String, WorkflowInput>,
    outputs: BTreeSet<String>,
    known_step_vars: HashSet<String>,
    warnings: Vec<String>,
    step_tool_guardrails: HashMap<String, Vec<Guardrail>>,
    pending_parallel_tool_guards: Vec<Guardrail>,
}

impl<'a> LoweringContext<'a> {
    fn new(doc: &'a SwlDocument, workflow_name: &'a str, workflow: &'a WorkflowDefinition) -> Self {
        let mut inputs = BTreeMap::new();
        let mut known_step_vars = HashSet::new();

        if let Some(state) = &doc.state {
            for field in &state.fields {
                known_step_vars.insert(field.name.clone());
                inputs.insert(
                    field.name.clone(),
                    WorkflowInput {
                        name: field.name.clone(),
                        description: field.description.clone().unwrap_or_default(),
                        required: false,
                        default: field.default.clone().map(yaml_to_var_value),
                        param_type: field.field_type.type_name().to_string(),
                    },
                );
            }
        }

        Self {
            doc,
            workflow_name,
            workflow,
            step_counter: 0,
            inputs,
            outputs: BTreeSet::new(),
            known_step_vars,
            warnings: Vec::new(),
            step_tool_guardrails: HashMap::new(),
            pending_parallel_tool_guards: Vec::new(),
        }
    }

    fn needs_parallel_count(&self) -> bool {
        self.doc
            .guardrails
            .iter()
            .any(guardrail_references_parallel_count)
            || self
                .workflow
                .steps
                .iter()
                .any(step_guard_references_parallel_count)
    }

    fn emit_parallel_count(
        &mut self,
        count: usize,
        incoming: Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Vec<String> {
        if !self.needs_parallel_count() {
            return incoming;
        }
        let step_id = self.next_step_id(&format!("set_parallel_count_{}", count));
        steps.push(WorkflowStep {
            id: step_id.clone(),
            name: format!("Set parallel_count = {}", count),
            description: format!("Record active wave width ({}) for guardrails", count),
            step_type: StepType::SetVar {
                name: "parallel_count".to_string(),
                value: count.to_string(),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: Some(30),
            depends_on: incoming,
        });
        vec![step_id]
    }

    fn lower_workflow(&mut self) -> Result<Workflow> {
        let tags = self
            .doc
            .metadata
            .as_ref()
            .map(|m| m.tags.clone())
            .unwrap_or_default();
        let author = self
            .doc
            .metadata
            .as_ref()
            .and_then(|m| m.author.clone())
            .unwrap_or_default();

        let mut steps = Vec::new();
        let mut available = initial_available_vars(self.doc);

        // Unknown/missing top-level guardrail type fails closed before workflow steps.
        let pre_wf_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PreWorkflow) | None));
        let initial_incoming =
            self.lower_guardrail_refs(&pre_wf_guards, GuardTiming::Pre, Vec::new(), &mut steps);

        let fallback_steps: Vec<SwlWorkflowStep>;
        let effective_steps: &[SwlWorkflowStep] = if self.workflow.steps.is_empty()
            && !matches!(self.workflow.workflow_type, WorkflowType::MapReduce)
        {
            fallback_steps = self
                .doc
                .agents
                .keys()
                .map(|agent_name| SwlWorkflowStep {
                    name: Some(agent_name.clone()),
                    delegate: Some(agent_name.clone()),
                    agent: None,
                    action: None,
                    input: None,
                    parallel: None,
                    guard: None,
                })
                .collect();
            &fallback_steps
        } else {
            &self.workflow.steps
        };

        let exit_ids = match self.workflow.workflow_type {
            WorkflowType::Sequential => self.lower_sequential_steps(
                effective_steps,
                &initial_incoming,
                &mut available,
                &mut steps,
            )?,
            WorkflowType::Parallel => self.lower_parallel_steps(
                effective_steps,
                &initial_incoming,
                &mut available,
                &mut steps,
            )?,
            WorkflowType::MapReduce => {
                self.lower_map_reduce(&initial_incoming, &mut available, &mut steps)?
            }
            WorkflowType::Conditional => self.lower_conditional_steps(
                effective_steps,
                &initial_incoming,
                &mut available,
                &mut steps,
            )?,
        };

        let mut current_exits = exit_ids;

        if let Some(merge) = &self.workflow.merge {
            current_exits =
                self.lower_aggregate_stage(merge, current_exits, &available, &mut steps, "merge")?;
            self.record_agent_output(&merge.agent, &mut available);
        }

        let post_wf_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PostWorkflow)));
        let _final_exits = self.lower_guardrail_refs(
            &post_wf_guards,
            GuardTiming::Post,
            current_exits,
            &mut steps,
        );

        let outputs = self
            .outputs
            .iter()
            .map(|name| WorkflowOutput {
                name: name.clone(),
                description: format!("Lowered SWL output '{}'", name),
                from: name.clone(),
            })
            .collect();

        Ok(Workflow {
            name: self.workflow_name.to_string(),
            description: self
                .workflow
                .description
                .clone()
                .or_else(|| self.doc.description.clone())
                .unwrap_or_default(),
            version: self.doc.version.clone(),
            author,
            category: "swl".to_string(),
            inputs: self.inputs.values().cloned().collect(),
            outputs,
            steps,
            tags,
        })
    }

    fn lower_map_reduce(
        &mut self,
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let map = self.workflow.map.as_ref().ok_or_else(|| {
            SelfwareError::Internal(format!(
                "SWL workflow '{}' is missing map stage",
                self.workflow_name
            ))
        })?;

        let exits = if let Some(parallel) = &map.parallel {
            self.lower_parallel_branches(parallel, incoming, available, steps)?
        } else {
            let synthetic_steps = map
                .targets
                .iter()
                .map(|target| SwlWorkflowStep {
                    name: None,
                    delegate: Some(target.clone()),
                    agent: None,
                    action: None,
                    input: map.input.clone(),
                    parallel: None,
                    guard: None,
                })
                .collect::<Vec<_>>();

            self.lower_parallel_steps(&synthetic_steps, incoming, available, steps)?
        };

        match &self.workflow.reduce {
            Some(ReduceStage::Aggregate(stage)) => {
                let reduce_exits =
                    self.lower_aggregate_stage(stage, exits, available, steps, "reduce")?;
                self.record_agent_output(&stage.agent, available);
                Ok(reduce_exits)
            }
            Some(ReduceStage::Code(_)) => Err(SelfwareError::Internal(format!(
                "SWL workflow '{}' uses an inline code reduce stage, which is not supported at runtime; use an aggregate reduce agent instead",
                self.workflow_name
            ))),
            None => Ok(exits),
        }
    }

    fn lower_conditional_steps(
        &mut self,
        swl_steps: &[SwlWorkflowStep],
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let mut current = incoming.to_vec();
        let mut idx = 0;

        while idx < swl_steps.len() && is_standalone_guard_step(&swl_steps[idx]) {
            let has_downstream = swl_steps[idx + 1..]
                .iter()
                .any(|s| !is_standalone_guard_step(s));
            current = self.lower_standalone_guard_step(
                &swl_steps[idx],
                idx > 0,
                has_downstream,
                &current,
                steps,
            )?;
            idx += 1;
        }

        if idx >= swl_steps.len() {
            return Ok(current);
        }

        let before_cond_avail_len = available.len();
        if swl_steps[idx].parallel.is_none() {
            current = self.emit_parallel_count(1, current, steps);
        }
        let cond_exits = self.lower_step(&swl_steps[idx], &current, available, steps)?;

        let rest = &swl_steps[idx + 1..];
        if rest.is_empty() {
            return Ok(cond_exits);
        }

        let cond_var = available
            .get(before_cond_avail_len)
            .cloned()
            .or_else(|| {
                steps
                    .iter()
                    .rev()
                    .find(|s| matches!(s.step_type, StepType::Llm { .. } | StepType::Log { .. }))
                    .map(|s| s.id.clone())
            })
            .unwrap_or_else(|| "condition".to_string());

        let mut branch_steps = Vec::new();
        let _branch_exits =
            self.lower_sequential_steps(rest, &cond_exits, available, &mut branch_steps)?;
        // In SWL `type: conditional`, steps after the condition-evaluator agent are
        // conditionally gated on `truthy(cond_var)` (matching `SwlRuntime::execute_conditional`);
        // if executed and failing, `StepStatus::Failed` in `step_results` still fails completion.
        for s in &mut branch_steps {
            s.required = false;
        }
        let then_step_ids: Vec<String> = branch_steps.iter().map(|s| s.id.clone()).collect();

        let cond_step_id = self.next_step_id("conditional_gate");
        steps.push(WorkflowStep {
            id: cond_step_id.clone(),
            name: format!("Condition gate ({})", cond_var),
            description: format!("Gate downstream steps on truthiness of '{}'", cond_var),
            step_type: StepType::Condition {
                condition: format!("truthy({})", cond_var),
                then_steps: then_step_ids,
                else_steps: None,
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: cond_exits,
        });
        steps.extend(branch_steps);

        Ok(vec![cond_step_id])
    }

    fn lower_sequential_steps(
        &mut self,
        swl_steps: &[SwlWorkflowStep],
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let mut current = incoming.to_vec();
        let mut has_prior_step = false;

        for (idx, step) in swl_steps.iter().enumerate() {
            let has_downstream = swl_steps[idx + 1..]
                .iter()
                .any(|s| !is_standalone_guard_step(s));
            if is_standalone_guard_step(step) {
                current = self.lower_standalone_guard_step(
                    step,
                    has_prior_step,
                    has_downstream,
                    &current,
                    steps,
                )?;
            } else {
                if step.parallel.is_none() {
                    current = self.emit_parallel_count(1, current, steps);
                }
                current = self.lower_step(step, &current, available, steps)?;
                has_prior_step = true;
            }
        }

        Ok(current)
    }

    fn lower_parallel_steps(
        &mut self,
        swl_steps: &[SwlWorkflowStep],
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let mut current_incoming = incoming.to_vec();
        let mut has_prior_wave = false;
        let mut idx = 0;

        while idx < swl_steps.len() {
            if is_standalone_guard_step(&swl_steps[idx]) {
                let has_downstream = swl_steps[idx + 1..]
                    .iter()
                    .any(|s| !is_standalone_guard_step(s));
                current_incoming = self.lower_standalone_guard_step(
                    &swl_steps[idx],
                    has_prior_wave,
                    has_downstream,
                    &current_incoming,
                    steps,
                )?;
                idx += 1;
            } else if swl_steps[idx].parallel.is_some() {
                // Treat a nested `parallel:` block as its own wave boundary so
                // trailing sequential/aggregator steps depend on all branches.
                let step = &swl_steps[idx];
                idx += 1;
                let base_available = available.clone();
                let mut branch_available = base_available.clone();
                let wave_exits =
                    self.lower_step(step, &current_incoming, &mut branch_available, steps)?;
                for var in branch_available {
                    if !base_available.contains(&var) && !available.contains(&var) {
                        available.push(var);
                    }
                }
                dedupe_strings(available);
                current_incoming = wave_exits;
                has_prior_wave = true;
            } else {
                let wave_start = idx;
                while idx < swl_steps.len()
                    && !is_standalone_guard_step(&swl_steps[idx])
                    && swl_steps[idx].parallel.is_none()
                {
                    idx += 1;
                }
                let wave_width = idx - wave_start;
                current_incoming = self.emit_parallel_count(wave_width, current_incoming, steps);
                let base_available = available.clone();
                let mut new_outputs = Vec::new();
                let mut wave_exits = Vec::new();

                for step in &swl_steps[wave_start..idx] {
                    let mut branch_available = base_available.clone();
                    let branch_exits =
                        self.lower_step(step, &current_incoming, &mut branch_available, steps)?;
                    wave_exits.extend(branch_exits);

                    for var in branch_available {
                        if !base_available.contains(&var) && !new_outputs.contains(&var) {
                            new_outputs.push(var);
                        }
                    }
                }

                available.extend(new_outputs);
                dedupe_strings(available);
                current_incoming = wave_exits;
                has_prior_wave = true;
            }
        }

        Ok(current_incoming)
    }

    fn lower_parallel_branches(
        &mut self,
        parallel: &ParallelStage,
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        self.lower_parallel_steps(&parallel.branches, incoming, available, steps)
    }

    fn lower_standalone_guard_step(
        &mut self,
        step: &SwlWorkflowStep,
        has_prior_step: bool,
        has_downstream_step: bool,
        incoming: &[String],
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let guard = step
            .guard
            .as_ref()
            .ok_or_else(|| SelfwareError::Internal("expected standalone guard step".to_string()))?;
        let guard_label = format!(
            "step_guard_{}",
            step.name
                .clone()
                .or_else(|| guard.name.clone())
                .unwrap_or_else(|| "unnamed".to_string())
        );

        let (timing, condition, effective_violation) = match guard.guardrail_type.as_deref() {
            Some(raw_type) => match GuardrailType::parse_str(raw_type) {
                Some(
                    GuardrailType::PreAgent | GuardrailType::PreTool | GuardrailType::PreWorkflow,
                ) => (
                    GuardTiming::Pre,
                    guard.condition.clone(),
                    guard.on_violation.as_str(),
                ),
                Some(
                    GuardrailType::PostAgent
                    | GuardrailType::PostTool
                    | GuardrailType::PostWorkflow,
                ) => (
                    GuardTiming::Post,
                    guard.condition.clone(),
                    guard.on_violation.as_str(),
                ),
                None => (
                    GuardTiming::Pre,
                    GuardCondition::Inline("false".to_string()),
                    "block",
                ),
            },
            None => {
                let timing = if !has_prior_step
                    || (has_downstream_step && condition_references_tool_target(&guard.condition))
                {
                    GuardTiming::Pre
                } else {
                    GuardTiming::Post
                };
                (timing, guard.condition.clone(), guard.on_violation.as_str())
            }
        };

        Ok(self.lower_guard_enforcement(
            &guard_label,
            &condition,
            effective_violation,
            timing,
            incoming.to_vec(),
            steps,
        ))
    }

    fn lower_step(
        &mut self,
        step: &SwlWorkflowStep,
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        if let Some(delegate) = &step.delegate {
            return self.lower_delegate_step(delegate, step, incoming, available, steps);
        }

        if let Some(agent) = &step.agent {
            return self.lower_legacy_agent_step(agent, step, incoming, available, steps);
        }

        if let Some(parallel) = &step.parallel {
            let mut pre_exits = incoming.to_vec();
            let attached_tool_guard = step.guard.as_ref().filter(|g| is_tool_guardrail(g));
            let guard_plan = if attached_tool_guard.is_some() {
                None
            } else {
                step.guard.as_ref().map(classify_attached_step_guard)
            };
            if let Some(AttachedStepGuardPlan::Pre {
                ref condition,
                on_violation,
            }) = guard_plan
            {
                pre_exits = self.lower_guard_enforcement(
                    &format!("{}_pre_guard", step.name.as_deref().unwrap_or("parallel")),
                    condition,
                    on_violation,
                    GuardTiming::Pre,
                    pre_exits,
                    steps,
                );
            }
            if let Some(tool_guard) = attached_tool_guard {
                self.pending_parallel_tool_guards.push(tool_guard.clone());
            }
            let branches_res = self.lower_parallel_branches(parallel, &pre_exits, available, steps);
            if attached_tool_guard.is_some() {
                self.pending_parallel_tool_guards.pop();
            }
            let mut exits = branches_res?;
            if let Some(AttachedStepGuardPlan::Post {
                ref condition,
                on_violation,
            }) = guard_plan
            {
                exits = self.lower_guard_enforcement(
                    &format!("{}_post_guard", step.name.as_deref().unwrap_or("parallel")),
                    condition,
                    on_violation,
                    GuardTiming::Post,
                    exits,
                    steps,
                );
            }
            return Ok(exits);
        }

        if step.guard.is_some() {
            return self.lower_standalone_guard_step(
                step,
                !incoming.is_empty(),
                false,
                incoming,
                steps,
            );
        }

        Err(SelfwareError::Internal(format!(
            "SWL step in workflow '{}' had no supported lowering shape",
            self.workflow_name
        )))
    }

    fn lower_delegate_step(
        &mut self,
        agent_name: &str,
        step: &SwlWorkflowStep,
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        let agent = self.doc.agents.get(agent_name).ok_or_else(|| {
            SelfwareError::Internal(format!(
                "SWL workflow '{}' references unknown agent '{}'",
                self.workflow_name, agent_name
            ))
        })?;

        let step_hint = step
            .name
            .as_deref()
            .or(step.delegate.as_deref())
            .unwrap_or(agent_name);

        let mut pre_exits = incoming.to_vec();

        // Pre-step guardrails from document (`pre_agent` only; `pre_tool` is
        // recorded on LoweredSwl.tool_guardrails for real tool-call boundaries).
        let doc_pre_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PreAgent)));
        pre_exits = self.lower_guardrail_refs(&doc_pre_guards, GuardTiming::Pre, pre_exits, steps);

        // Step-level pre-guard (or invalid-type fail-closed guard) runs BEFORE the step.
        // Step-attached `pre_tool`/`post_tool` guards are stored on `step_tool_guardrails`.
        let attached_tool_guard = step.guard.as_ref().filter(|g| is_tool_guardrail(g));
        let guard_plan = if attached_tool_guard.is_some() {
            None
        } else {
            step.guard.as_ref().map(classify_attached_step_guard)
        };
        if let Some(AttachedStepGuardPlan::Pre {
            ref condition,
            on_violation,
        }) = guard_plan
        {
            pre_exits = self.lower_guard_enforcement(
                &format!("{}_pre_guard", step_hint),
                condition,
                on_violation,
                GuardTiming::Pre,
                pre_exits,
                steps,
            );
        }

        let step_id = self.next_step_id(step_hint);
        if let Some(tool_guard) = attached_tool_guard {
            self.step_tool_guardrails
                .entry(step_id.clone())
                .or_default()
                .push(tool_guard.clone());
        }
        if !self.pending_parallel_tool_guards.is_empty() {
            self.step_tool_guardrails
                .entry(step_id.clone())
                .or_default()
                .extend(self.pending_parallel_tool_guards.iter().cloned());
        }
        let (model_name, model_max_tokens, model_temperature) =
            agent_model_params(agent, agent_name)?;
        let llm_step = WorkflowStep {
            id: step_id.clone(),
            name: step
                .name
                .clone()
                .unwrap_or_else(|| format!("Run {}", agent_name)),
            description: format!("Lowered SWL delegate step for '{}'", agent_name),
            step_type: StepType::Llm {
                prompt: build_agent_prompt(agent, agent_name, &step.input, available, self)?,
                context: build_context_entries(&step.input, available, self, agent_name)?,
                tools: agent.tools.clone(),
                max_tokens: model_max_tokens,
                temperature: model_temperature,
                system_prompt: None,
                model: Some(model_name),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: pre_exits,
        };
        steps.push(llm_step);

        let mut exits = vec![step_id.clone()];

        self.known_step_vars.insert(step_id.clone());
        self.outputs.insert(step_id.clone());

        if let Some(output_key) = agent.output_key.as_deref() {
            exits = self.capture_output(output_key, &step_id, steps);
            self.known_step_vars.insert(output_key.to_string());
            if !available.contains(&output_key.to_string()) {
                available.push(output_key.to_string());
            }
            self.outputs.insert(output_key.to_string());
        } else if !available.contains(&step_id) {
            available.push(step_id.clone());
        }

        // Document post-step guardrails (`post_agent` only; `post_tool` runs at tool boundaries).
        let doc_post_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PostAgent)));
        exits = self.lower_guardrail_refs(&doc_post_guards, GuardTiming::Post, exits, steps);

        // Step-level post-guard (or untyped attached guard) runs IMMEDIATELY AFTER the step.
        if let Some(AttachedStepGuardPlan::Post {
            ref condition,
            on_violation,
        }) = guard_plan
        {
            exits = self.lower_guard_enforcement(
                &format!("{}_guard", step_id),
                condition,
                on_violation,
                GuardTiming::Post,
                exits,
                steps,
            );
        }

        Ok(exits)
    }

    fn lower_legacy_agent_step(
        &mut self,
        agent_name: &str,
        step: &SwlWorkflowStep,
        incoming: &[String],
        available: &mut Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Result<Vec<String>> {
        if step.action.as_deref() == Some("echo") {
            let mut pre_exits = incoming.to_vec();
            let doc_pre_guards =
                self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PreAgent)));
            pre_exits =
                self.lower_guardrail_refs(&doc_pre_guards, GuardTiming::Pre, pre_exits, steps);

            let attached_tool_guard = step.guard.as_ref().filter(|g| is_tool_guardrail(g));
            let guard_plan = if attached_tool_guard.is_some() {
                None
            } else {
                step.guard.as_ref().map(classify_attached_step_guard)
            };
            if let Some(AttachedStepGuardPlan::Pre {
                ref condition,
                on_violation,
            }) = guard_plan
            {
                pre_exits = self.lower_guard_enforcement(
                    &format!("{}_pre_guard", step.name.as_deref().unwrap_or(agent_name)),
                    condition,
                    on_violation,
                    GuardTiming::Pre,
                    pre_exits,
                    steps,
                );
            }

            let step_id = self.next_step_id(step.name.as_deref().unwrap_or(agent_name));
            let message = step
                .input
                .as_ref()
                .map(|value| normalize_value(value, available, self))
                .transpose()?
                .unwrap_or_default();

            steps.push(WorkflowStep {
                id: step_id.clone(),
                name: step
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Echo {}", agent_name)),
                description: format!("Lowered legacy SWL action for '{}'", agent_name),
                step_type: StepType::Log {
                    message,
                    level: LogLevel::Info,
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: Some(30),
                depends_on: pre_exits,
            });

            let mut exits = vec![step_id.clone()];
            if let Some(tool_guard) = attached_tool_guard {
                let is_blocking = matches!(
                    ViolationAction::parse_str(&tool_guard.on_violation),
                    Some(ViolationAction::Block) | None
                );
                if is_blocking {
                    exits = self.lower_guard_enforcement(
                        &format!("{}_unhosted_tool_guard", step_id),
                        &GuardCondition::Inline("false".to_string()),
                        "block",
                        GuardTiming::Post,
                        exits,
                        steps,
                    );
                } else {
                    self.warnings.push(format!(
                        "Echo step '{}' has non-blocking tool guardrail '{}' that will not execute any tools",
                        step_id,
                        tool_guard.name.as_deref().unwrap_or("unnamed")
                    ));
                }
            }
            let doc_post_guards =
                self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PostAgent)));
            exits = self.lower_guardrail_refs(&doc_post_guards, GuardTiming::Post, exits, steps);
            if let Some(AttachedStepGuardPlan::Post {
                ref condition,
                on_violation,
            }) = guard_plan
            {
                exits = self.lower_guard_enforcement(
                    &format!("{}_guard", step_id),
                    condition,
                    on_violation,
                    GuardTiming::Post,
                    exits,
                    steps,
                );
            }

            return Ok(exits);
        }

        self.lower_delegate_step(
            step.agent.as_deref().unwrap_or(agent_name),
            &SwlWorkflowStep {
                name: step.name.clone(),
                delegate: Some(agent_name.to_string()),
                agent: None,
                action: None,
                input: step.input.clone(),
                parallel: None,
                guard: step.guard.clone(),
            },
            incoming,
            available,
            steps,
        )
    }

    fn lower_aggregate_stage(
        &mut self,
        stage: &AggregateStage,
        incoming: Vec<String>,
        available: &[String],
        steps: &mut Vec<WorkflowStep>,
        stage_kind: &str,
    ) -> Result<Vec<String>> {
        let agent = self.doc.agents.get(&stage.agent).ok_or_else(|| {
            SelfwareError::Internal(format!(
                "SWL workflow '{}' references unknown aggregate agent '{}'",
                self.workflow_name, stage.agent
            ))
        })?;

        let incoming = self.emit_parallel_count(1, incoming, steps);
        let doc_pre_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PreAgent)));
        let pre_exits =
            self.lower_guardrail_refs(&doc_pre_guards, GuardTiming::Pre, incoming, steps);

        let stage_id = self.next_step_id(&format!("{}_{}", stage_kind, stage.agent));
        let mut context = stage
            .inputs
            .iter()
            .map(|input| {
                let trimmed = input.trim();
                if !trimmed.is_empty()
                    && is_simple_identifier(trimmed)
                    && available.iter().any(|v| v == trimmed)
                {
                    Ok(format!("{}: ${{{}}}", trimmed, trimmed))
                } else {
                    normalize_string(input, available, self)
                }
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;

        if context.is_empty() {
            context = available
                .iter()
                .map(|name| format!("${{{}}}", name))
                .collect();
        }

        let mut prompt = build_agent_prompt(agent, &stage.agent, &None, available, self)?;
        if let Some(instruction) = &stage.instruction {
            let normalized_instr = normalize_string(instruction.trim(), available, self)?;
            if !normalized_instr.is_empty() {
                prompt.push_str("\n\nStage instruction:\n");
                prompt.push_str(&normalized_instr);
            }
        }
        let (model_name, model_max_tokens, model_temperature) =
            agent_model_params(agent, &stage.agent)?;

        steps.push(WorkflowStep {
            id: stage_id.clone(),
            name: format!("{} {}", capitalize(stage_kind), stage.agent),
            description: format!("Lowered SWL {} stage", stage_kind),
            step_type: StepType::Llm {
                prompt,
                context,
                tools: agent.tools.clone(),
                max_tokens: model_max_tokens,
                temperature: model_temperature,
                system_prompt: None,
                model: Some(model_name),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: pre_exits,
        });

        let mut exits = vec![stage_id.clone()];
        if let Some(output_key) = agent.output_key.as_deref() {
            exits = self.capture_output(output_key, &stage_id, steps);
            self.outputs.insert(output_key.to_string());
        }

        let doc_post_guards =
            self.guardrails_matching(|gt| matches!(gt, Some(GuardrailType::PostAgent)));
        exits = self.lower_guardrail_refs(&doc_post_guards, GuardTiming::Post, exits, steps);

        Ok(exits)
    }

    fn capture_output(
        &mut self,
        output_key: &str,
        source_step_id: &str,
        steps: &mut Vec<WorkflowStep>,
    ) -> Vec<String> {
        let capture_id = self.next_step_id(&format!("capture_{}", output_key));
        steps.push(WorkflowStep {
            id: capture_id.clone(),
            name: format!("Capture {}", output_key),
            description: format!("Bind SWL output '{}' to workflow variables", output_key),
            step_type: StepType::SetVar {
                name: output_key.to_string(),
                value: format!("${{{}}}", source_step_id),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: Some(30),
            depends_on: vec![source_step_id.to_string()],
        });
        vec![capture_id]
    }

    fn record_agent_output(&mut self, agent_name: &str, available: &mut Vec<String>) {
        if let Some(output_key) = self
            .doc
            .agents
            .get(agent_name)
            .and_then(|agent| agent.output_key.clone())
        {
            if !available.contains(&output_key) {
                available.push(output_key.clone());
            }
            self.outputs.insert(output_key);
        }
    }

    fn guardrails_matching(
        &self,
        pred: impl Fn(Option<GuardrailType>) -> bool,
    ) -> Vec<&'a Guardrail> {
        self.doc
            .guardrails
            .iter()
            .filter(|g| {
                let parsed = g
                    .guardrail_type
                    .as_deref()
                    .and_then(GuardrailType::parse_str);
                pred(parsed)
            })
            .collect()
    }

    fn lower_guardrail_refs(
        &mut self,
        guardrails: &[&Guardrail],
        timing: GuardTiming,
        incoming: Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Vec<String> {
        let mut current = incoming;
        for guardrail in guardrails {
            let name = guardrail
                .name
                .clone()
                .unwrap_or_else(|| "unnamed_guardrail".to_string());
            // If a top-level guardrail has an unrecognized/missing type (bypassing validator),
            // force blocking action so it fails closed before execution proceeds.
            let has_valid_type = guardrail
                .guardrail_type
                .as_deref()
                .and_then(GuardrailType::parse_str)
                .is_some();
            let effective_violation = if has_valid_type {
                guardrail.on_violation.as_str()
            } else {
                "block"
            };
            let condition = if has_valid_type {
                guardrail.condition.clone()
            } else {
                GuardCondition::Inline("false".to_string())
            };
            current = self.lower_guard_enforcement(
                &name,
                &condition,
                effective_violation,
                timing,
                current,
                steps,
            );
        }
        current
    }

    fn lower_guard_enforcement(
        &mut self,
        name: &str,
        condition: &GuardCondition,
        on_violation: &str,
        timing: GuardTiming,
        incoming: Vec<String>,
        steps: &mut Vec<WorkflowStep>,
    ) -> Vec<String> {
        // Convert condition to string representation
        let condition_str = match condition {
            GuardCondition::Inline(text) => text.clone(),
            GuardCondition::Code(block) => {
                // For code blocks, use the language prefix to indicate type
                format!("[{}]: {}", block.language.as_str(), block.code)
            }
        };

        // Parse action case-insensitively; unrecognized actions fail closed as critical blocking.
        let (action, severity, required) = match ViolationAction::parse_str(on_violation) {
            Some(ViolationAction::Block) => ("block".to_string(), "critical".to_string(), true),
            Some(ViolationAction::Alert) => ("alert".to_string(), "high".to_string(), false),
            Some(ViolationAction::Warn) => ("warn".to_string(), "medium".to_string(), false),
            Some(ViolationAction::Log) => ("log".to_string(), "low".to_string(), false),
            None => (
                on_violation.trim().to_ascii_lowercase(),
                "critical".to_string(),
                true,
            ),
        };

        // Add warning that guardrail will be enforced at runtime
        self.warnings.push(format!(
            "Guardrail '{}' will be enforced at runtime with '{}' action",
            name, on_violation
        ));

        let step_id = self.next_step_id(&format!("guard_{}", name));
        steps.push(WorkflowStep {
            id: step_id.clone(),
            name: format!("Guardrail: {}", name),
            description: format!(
                "Enforces guardrail '{}' with '{}' action",
                name, on_violation
            ),
            step_type: StepType::Guardrail {
                name: name.to_string(),
                condition: condition_str,
                on_violation: action,
                severity,
                description: format!(
                    "Guardrail '{}' enforcement step [guard_timing={}]",
                    name,
                    timing.tag()
                ),
            },
            required,
            retry: RetryConfig::default(),
            timeout_secs: Some(30),
            depends_on: incoming,
        });
        vec![step_id]
    }

    fn next_step_id(&mut self, hint: &str) -> String {
        self.step_counter += 1;
        format!("{:03}_{}", self.step_counter, slugify(hint))
    }
}

fn agent_model_params(
    agent: &AgentDefinition,
    agent_name: &str,
) -> Result<(String, Option<usize>, Option<f32>)> {
    match &agent.model {
        crate::swl::parser::ast::ModelSpec::Simple(name) => Ok((name.clone(), None, None)),
        crate::swl::parser::ast::ModelSpec::Detailed(cfg) => {
            let max_tokens = match cfg.max_tokens {
                None => None,
                Some(0) => {
                    return Err(SelfwareError::Internal(format!(
                        "SWL agent '{agent_name}' invalid configuration (CT-3): max_tokens must be > 0; omit the field for unbounded"
                    )));
                }
                Some(v) => Some(v as usize),
            };
            Ok((
                cfg.name.clone(),
                max_tokens,
                cfg.temperature.map(|t| t as f32),
            ))
        }
    }
}

fn build_agent_prompt(
    agent: &AgentDefinition,
    agent_name: &str,
    input: &Option<serde_yaml::Value>,
    available: &[String],
    ctx: &mut LoweringContext<'_>,
) -> Result<String> {
    let mut sections = Vec::new();
    sections.push(format!("SWL agent: {}", agent_name));
    sections.push(format!("Model: {}", agent.model.name()));

    if let Some(role) = &agent.role {
        let normalized_role = normalize_string(role.trim(), available, ctx)?;
        sections.push(format!("Role:\n{}", normalized_role));
    }
    if let Some(instruction) = &agent.instruction {
        let normalized_instruction = normalize_string(instruction.trim(), available, ctx)?;
        sections.push(format!("Instruction:\n{}", normalized_instruction));
    }
    if !agent.tools.is_empty() {
        sections.push(format!("Requested tools: {}", agent.tools.join(", ")));
    }
    if input.is_some() {
        sections.push("Execute the task using the workflow inputs provided in context. Return only the task result.".to_string());
    } else {
        sections.push("Execute the task and return only the task result.".to_string());
    }

    Ok(sections.join("\n\n"))
}

fn build_context_entries(
    input: &Option<serde_yaml::Value>,
    available: &[String],
    ctx: &mut LoweringContext<'_>,
    agent_name: &str,
) -> Result<Vec<String>> {
    let mut entries = Vec::new();

    if let Some(value) = input {
        match value {
            serde_yaml::Value::Mapping(map) => {
                for (key, value) in map {
                    let key = yaml_scalar_to_key(key).unwrap_or_else(|| "input".to_string());
                    entries.push(format!(
                        "{}: {}",
                        key,
                        normalize_value(value, available, ctx)?
                    ));
                }
            }
            other => {
                entries.push(normalize_value(other, available, ctx)?);
            }
        }
    }

    if let Some(output_key) = ctx
        .doc
        .agents
        .get(agent_name)
        .and_then(|agent| agent.output_key.clone())
    {
        ctx.outputs.insert(output_key);
    }

    Ok(entries)
}

fn normalize_value(
    value: &serde_yaml::Value,
    available: &[String],
    ctx: &mut LoweringContext<'_>,
) -> Result<String> {
    match value {
        serde_yaml::Value::String(s) => normalize_string(s, available, ctx),
        serde_yaml::Value::Sequence(seq) => {
            let items = seq
                .iter()
                .map(|item| normalize_value(item, available, ctx))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(items.join(", "))
        }
        serde_yaml::Value::Mapping(map) => {
            let mut rendered = Vec::new();
            for (key, value) in map {
                let key = yaml_scalar_to_key(key).unwrap_or_else(|| "item".to_string());
                rendered.push(format!(
                    "{}: {}",
                    key,
                    normalize_value(value, available, ctx)?
                ));
            }
            Ok(rendered.join("\n"))
        }
        serde_yaml::Value::Bool(b) => Ok(b.to_string()),
        serde_yaml::Value::Number(n) => Ok(n.to_string()),
        serde_yaml::Value::Null => Ok(String::new()),
        _ => Ok(serde_yaml::to_string(value)
            .unwrap_or_default()
            .trim()
            .to_string()),
    }
}

fn normalize_string(
    raw: &str,
    available: &[String],
    ctx: &mut LoweringContext<'_>,
) -> Result<String> {
    let mut out = raw.to_string();
    let captures = jinja_regex()
        .captures_iter(raw)
        .map(|caps| {
            let full = caps
                .get(0)
                .map(|m| m.as_str().to_string())
                .ok_or_else(|| SelfwareError::Internal("missing full regex capture".to_string()))?;
            let expr = caps
                .get(1)
                .map(|m| m.as_str().trim().to_string())
                .ok_or_else(|| SelfwareError::Internal("missing expression capture".to_string()))?;
            Ok::<(String, String), SelfwareError>((full, expr))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;

    for (full, expr) in captures {
        let replacement = convert_expression(&expr, available, ctx)?;
        out = out.replace(&full, &replacement);
    }

    Ok(out)
}

fn convert_expression(
    expr: &str,
    available: &[String],
    ctx: &mut LoweringContext<'_>,
) -> Result<String> {
    if expr == "all_previous" {
        let joined = available
            .iter()
            .map(|name| format!("${{{}}}", name))
            .collect::<Vec<_>>()
            .join("\n\n");
        return Ok(joined);
    }

    if let Some((name, default)) = parse_default_expression(expr) {
        ensure_input(ctx, &name, Some(VarValue::String(default.clone())), false);
        return Ok(format!("${{{}}}", name));
    }

    if let Some(mapped) = parse_agent_output_reference(expr, ctx.doc) {
        return Ok(format!("${{{}}}", mapped));
    }

    if is_simple_identifier(expr) {
        ensure_input_if_external(ctx, expr, available);
        return Ok(format!("${{{}}}", expr));
    }

    ctx.warnings.push(format!(
        "SWL workflow '{}' uses expression '{{{{{}}}}}' that was lowered conservatively",
        ctx.workflow_name, expr
    ));
    Ok(expr.to_string())
}

fn parse_default_expression(expr: &str) -> Option<(String, String)> {
    let caps = default_regex().captures(expr)?;
    let name = caps.get(1)?.as_str().trim().to_string();
    let default = caps.get(2)?.as_str().to_string();
    Some((name, default))
}

fn parse_agent_output_reference(expr: &str, doc: &SwlDocument) -> Option<String> {
    let caps = agent_output_regex().captures(expr)?;
    let agent_name = caps.get(1)?.as_str();
    doc.agents
        .get(agent_name)
        .and_then(|agent| agent.output_key.clone())
}

fn ensure_input_if_external(ctx: &mut LoweringContext<'_>, name: &str, available: &[String]) {
    if available.contains(&name.to_string())
        || ctx.known_step_vars.contains(name)
        || ctx.inputs.contains_key(name)
    {
        return;
    }

    ensure_input(ctx, name, None, true);
}

fn ensure_input(
    ctx: &mut LoweringContext<'_>,
    name: &str,
    default: Option<VarValue>,
    required: bool,
) {
    ctx.inputs
        .entry(name.to_string())
        .and_modify(|input| {
            if input.default.is_none() {
                input.default = default.clone();
            }
            input.required = input.required || required;
        })
        .or_insert_with(|| WorkflowInput {
            name: name.to_string(),
            description: format!("Derived SWL input '{}'", name),
            required,
            default,
            param_type: "string".to_string(),
        });
}

fn initial_available_vars(doc: &SwlDocument) -> Vec<String> {
    let mut vars = doc
        .state
        .as_ref()
        .map(|state| {
            state
                .fields
                .iter()
                .filter(|field| field.default.is_some())
                .map(|field| field.name.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    dedupe_strings(&mut vars);
    vars
}

fn yaml_to_var_value(value: serde_yaml::Value) -> VarValue {
    match value {
        serde_yaml::Value::String(s) => VarValue::String(s),
        serde_yaml::Value::Bool(b) => VarValue::Boolean(b),
        serde_yaml::Value::Number(n) => VarValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_yaml::Value::Sequence(seq) => {
            VarValue::List(seq.into_iter().map(yaml_to_var_value).collect())
        }
        serde_yaml::Value::Mapping(map) => {
            let mut rendered = HashMap::new();
            for (key, value) in map {
                if let Some(key) = yaml_scalar_to_key(&key) {
                    rendered.insert(key, yaml_to_var_value(value));
                }
            }
            VarValue::Map(rendered)
        }
        _ => VarValue::Null,
    }
}

fn yaml_scalar_to_key(value: &serde_yaml::Value) -> Option<String> {
    match value {
        serde_yaml::Value::String(s) => Some(s.clone()),
        serde_yaml::Value::Bool(b) => Some(b.to_string()),
        serde_yaml::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn dedupe_strings(values: &mut Vec<String>) {
    let mut seen = HashSet::new();
    values.retain(|value| seen.insert(value.clone()));
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_underscore = false;

    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }

    out.trim_matches('_').to_string()
}

fn capitalize(input: &str) -> String {
    let mut chars = input.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn jinja_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\{\{\s*(.*?)\s*\}\}").expect("valid jinja regex"))
}

fn default_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^([A-Za-z0-9_]+)\s*\|\s*default\('([^']*)'\)$").expect("valid default regex")
    })
}

fn agent_output_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^([A-Za-z0-9_]+)\.output(?:\.[A-Za-z0-9_]+)*$")
            .expect("valid agent output regex")
    })
}

fn is_simple_identifier(expr: &str) -> bool {
    expr.chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

impl crate::swl::parser::ast::CodeLanguage {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Python => "python",
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/swl/lowering/lowering_test.rs"]
mod tests;
