use super::ast::{
    CodeLanguage, GuardCondition, Guardrail, ModelSpec, ReduceStage, SwlDocument,
    WorkflowDefinition, WorkflowStep, WorkflowType,
};
use crate::swl::guardrails::{GuardrailType, ViolationAction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

impl ValidationIssue {
    fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

pub fn validate_document(doc: &SwlDocument) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    if doc.version.trim().is_empty() {
        issues.push(ValidationIssue::new("version", "version must not be empty"));
    }
    if doc.name.trim().is_empty() {
        issues.push(ValidationIssue::new("name", "name must not be empty"));
    }
    if doc.agents.is_empty() {
        issues.push(ValidationIssue::new(
            "agents",
            "document must define at least one agent",
        ));
    }
    if doc.workflows.is_empty() {
        issues.push(ValidationIssue::new(
            "workflows",
            "document must define at least one workflow",
        ));
    }

    for (agent_name, agent) in &doc.agents {
        if agent.model.name().trim().is_empty() {
            issues.push(ValidationIssue::new(
                format!("agents.{agent_name}.model"),
                "model must not be empty",
            ));
        }

        if matches!(&agent.model, ModelSpec::Detailed(cfg) if cfg.max_tokens == Some(0)) {
            issues.push(ValidationIssue::new(
                format!("agents.{agent_name}.model.max_tokens"),
                "max_tokens must be > 0; omit the field for unbounded",
            ));
        }

        for (tool_idx, tool) in agent.tools.iter().enumerate() {
            if tool.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    format!("agents.{agent_name}.tools.{tool_idx}"),
                    "tool name must not be empty",
                ));
            }
        }

        if let Some(output_key) = &agent.output_key {
            if output_key.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    format!("agents.{agent_name}.output_key"),
                    "output_key must not be empty",
                ));
            }
        }
    }

    for (workflow_name, workflow) in &doc.workflows {
        let path = format!("workflows.{workflow_name}");
        validate_workflow(doc, workflow, &path, &mut issues);
    }

    for (idx, guardrail) in doc.guardrails.iter().enumerate() {
        let path = format!("guardrails.{idx}");

        if guardrail
            .name
            .as_ref()
            .is_none_or(|name| name.trim().is_empty())
        {
            issues.push(ValidationIssue::new(
                format!("{path}.name"),
                "guardrail name must not be empty",
            ));
        }

        if guardrail.guardrail_type.is_none() {
            issues.push(ValidationIssue::new(
                format!("{path}.type"),
                "guardrail type must not be empty",
            ));
        }

        validate_guardrail(guardrail, &path, &mut issues);
    }

    if let Some(state) = &doc.state {
        for (idx, field) in state.fields.iter().enumerate() {
            if field.name.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    format!("state.fields.{idx}.name"),
                    "state field name must not be empty",
                ));
            }
        }
    }

    if let Some(telemetry) = &doc.telemetry {
        if let Some(export) = &telemetry.export {
            if export.export_type.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    "telemetry.export.type",
                    "telemetry export type must not be empty",
                ));
            }

            if export
                .path
                .as_deref()
                .is_some_and(|path| path.trim().is_empty())
            {
                issues.push(ValidationIssue::new(
                    "telemetry.export.path",
                    "telemetry export path must not be empty",
                ));
            }
        }
    }

    issues
}

fn validate_workflow(
    doc: &SwlDocument,
    workflow: &WorkflowDefinition,
    path: &str,
    issues: &mut Vec<ValidationIssue>,
) {
    match workflow.budget.max_wall_secs {
        Some(0) => issues.push(ValidationIssue::new(
            format!("{path}.max_wall_secs"),
            "max_wall_secs must be > 0; omit the field for unbounded",
        )),
        Some(s) if s > crate::config::MAX_WALL_SECS_LIMIT => issues.push(ValidationIssue::new(
            format!("{path}.max_wall_secs"),
            format!(
                "max_wall_secs ({s}) exceeds maximum allowed ({} = 30 days)",
                crate::config::MAX_WALL_SECS_LIMIT
            ),
        )),
        _ => {}
    }
    if workflow.budget.max_tokens == Some(0) {
        issues.push(ValidationIssue::new(
            format!("{path}.max_tokens"),
            "max_tokens must be > 0; omit the field for unbounded",
        ));
    }
    if workflow.budget.max_tool_calls == Some(0) {
        issues.push(ValidationIssue::new(
            format!("{path}.max_tool_calls"),
            "max_tool_calls must be > 0; omit the field for unbounded",
        ));
    }
    if let Some(cost) = workflow.budget.max_cost_usd {
        if !cost.is_finite() {
            issues.push(ValidationIssue::new(
                format!("{path}.max_cost_usd"),
                "max_cost_usd must be a finite number > 0; omit the field for unbounded",
            ));
        } else if cost <= 0.0 {
            issues.push(ValidationIssue::new(
                format!("{path}.max_cost_usd"),
                "max_cost_usd must be > 0; omit the field for unbounded",
            ));
        }
    }

    if matches!(workflow.workflow_type, WorkflowType::MapReduce) {
        if workflow.map.is_none() {
            issues.push(ValidationIssue::new(
                format!("{path}.map"),
                "map-reduce workflow requires a map stage",
            ));
        }
        if workflow.reduce.is_none() {
            issues.push(ValidationIssue::new(
                format!("{path}.reduce"),
                "map-reduce workflow requires a reduce stage",
            ));
        }
    }

    for (idx, step) in workflow.steps.iter().enumerate() {
        validate_step(doc, step, &format!("{path}.steps.{idx}"), issues);
    }

    if let Some(map) = &workflow.map {
        if map.targets.is_empty() && map.parallel.is_none() {
            issues.push(ValidationIssue::new(
                format!("{path}.map"),
                "map stage must define targets or parallel branches",
            ));
        }

        for target in &map.targets {
            if !doc.agents.contains_key(target) {
                issues.push(ValidationIssue::new(
                    format!("{path}.map.targets"),
                    format!("unknown agent target '{target}'"),
                ));
            }
        }

        if let Some(parallel) = &map.parallel {
            if parallel.branches.is_empty() {
                issues.push(ValidationIssue::new(
                    format!("{path}.map.parallel.branches"),
                    "parallel branches must not be empty",
                ));
            }

            for (idx, step) in parallel.branches.iter().enumerate() {
                validate_step(
                    doc,
                    step,
                    &format!("{path}.map.parallel.branches.{idx}"),
                    issues,
                );
            }
        }
    }

    if let Some(reduce) = &workflow.reduce {
        match reduce {
            ReduceStage::Code(block) => {
                if block.language == CodeLanguage::Python {
                    issues.push(ValidationIssue::new(
                        format!("{path}.reduce.language"),
                        "Python reduce blocks are not supported by the SWL runtime; use an aggregate reduce agent instead",
                    ));
                } else {
                    issues.push(ValidationIssue::new(
                        format!("{path}.reduce"),
                        "inline code reduce stages are not supported by the SWL runtime; use an aggregate reduce agent instead",
                    ));
                }
            }
            ReduceStage::Aggregate(stage) => {
                if !doc.agents.contains_key(&stage.agent) {
                    issues.push(ValidationIssue::new(
                        format!("{path}.reduce.agent"),
                        format!("unknown agent target '{}'", stage.agent),
                    ));
                }
            }
        }
    }

    if let Some(merge) = &workflow.merge {
        if !doc.agents.contains_key(&merge.agent) {
            issues.push(ValidationIssue::new(
                format!("{path}.merge.agent"),
                format!("unknown agent target '{}'", merge.agent),
            ));
        }
    }
}

fn validate_step(
    doc: &SwlDocument,
    step: &WorkflowStep,
    path: &str,
    issues: &mut Vec<ValidationIssue>,
) {
    let primary_kinds = usize::from(step.delegate.is_some())
        + usize::from(step.agent.is_some())
        + usize::from(step.parallel.is_some());

    if primary_kinds == 0 && step.guard.is_none() {
        issues.push(ValidationIssue::new(
            path,
            "step must define one of delegate, agent, parallel, or guard",
        ));
        return;
    }

    if primary_kinds > 1 {
        issues.push(ValidationIssue::new(
            path,
            "step must not combine delegate, agent, and parallel definitions",
        ));
    }

    if let Some(delegate) = &step.delegate {
        if !doc.agents.contains_key(delegate) {
            issues.push(ValidationIssue::new(
                format!("{path}.delegate"),
                format!("unknown agent target '{delegate}'"),
            ));
        }
    }

    if let Some(agent) = &step.agent {
        if !doc.agents.contains_key(agent) {
            issues.push(ValidationIssue::new(
                format!("{path}.agent"),
                format!("unknown agent target '{agent}'"),
            ));
        }

        if step
            .action
            .as_ref()
            .is_none_or(|action| action.trim().is_empty())
        {
            issues.push(ValidationIssue::new(
                format!("{path}.action"),
                "legacy agent steps must define a non-empty action",
            ));
        }
    }

    if let Some(parallel) = &step.parallel {
        if parallel.branches.is_empty() {
            issues.push(ValidationIssue::new(
                format!("{path}.parallel.branches"),
                "parallel branches must not be empty",
            ));
        }

        for (idx, branch) in parallel.branches.iter().enumerate() {
            validate_step(
                doc,
                branch,
                &format!("{path}.parallel.branches.{idx}"),
                issues,
            );
        }
    }

    if let Some(guard) = &step.guard {
        validate_guardrail(guard, &format!("{path}.guard"), issues);
    }
}

fn validate_guardrail(guardrail: &Guardrail, path: &str, issues: &mut Vec<ValidationIssue>) {
    if let Some(guardrail_type) = &guardrail.guardrail_type {
        let trimmed = guardrail_type.trim();
        if trimmed.is_empty() {
            issues.push(ValidationIssue::new(
                format!("{path}.type"),
                "guardrail type must not be empty",
            ));
        } else if GuardrailType::parse_str(trimmed).is_none() {
            issues.push(ValidationIssue::new(
                format!("{path}.type"),
                format!(
                    "unknown guardrail type '{trimmed}' (expected pre_agent, post_agent, pre_tool, post_tool, pre_workflow, or post_workflow)"
                ),
            ));
        }
    }

    match &guardrail.condition {
        GuardCondition::Inline(condition) => {
            if condition.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    format!("{path}.condition"),
                    "guard condition must not be empty",
                ));
            }
        }
        GuardCondition::Code(block) => {
            if block.language == CodeLanguage::Python {
                issues.push(ValidationIssue::new(
                    format!("{path}.condition.language"),
                    "Python execution is not supported in SWL guardrails; use rust, json, or regex",
                ));
            }
            if block.code.trim().is_empty() {
                issues.push(ValidationIssue::new(
                    format!("{path}.condition.code"),
                    "guard condition code must not be empty",
                ));
            }
        }
    }

    let action = guardrail.on_violation.trim();
    if action.is_empty() {
        issues.push(ValidationIssue::new(
            format!("{path}.on_violation"),
            "on_violation must not be empty",
        ));
    } else if ViolationAction::parse_str(action).is_none() {
        issues.push(ValidationIssue::new(
            format!("{path}.on_violation"),
            format!("unknown on_violation action '{action}' (expected block, warn, log, or alert)"),
        ));
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/parser/validator/validator_test.rs"]
mod tests;
