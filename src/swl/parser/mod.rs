pub mod ast;
pub mod validator;

use thiserror::Error;

pub use ast::{
    AggregateStage, CodeBlock, CodeLanguage, GuardCondition, Guardrail, ModelConfig, ModelSpec,
    ReduceStage, SwlDocument, WorkflowStep, WorkflowType,
};
pub use validator::{validate_document, ValidationIssue};

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("failed to parse SWL YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("SWL validation failed:\n{0}")]
    Validation(String),
}

pub fn parse_document(source: &str) -> Result<SwlDocument, ParseError> {
    let mut doc: SwlDocument = serde_yaml::from_str(source)?;
    let mut issues = validate_raw_swl_budget_caps(source, &mut doc);
    issues.extend(validate_document(&doc));

    if issues.is_empty() {
        return Ok(doc);
    }

    Err(ParseError::Validation(format_issues(&issues)))
}

fn validate_raw_swl_budget_caps(source: &str, doc: &mut SwlDocument) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    let Ok(serde_yaml::Value::Mapping(root)) = serde_yaml::from_str::<serde_yaml::Value>(source)
    else {
        return issues;
    };
    let Some(serde_yaml::Value::Mapping(workflows)) =
        root.get(serde_yaml::Value::String("workflows".to_string()))
    else {
        return issues;
    };

    for (wf_key, wf_val) in workflows {
        let Some(wf_name) = wf_key.as_str() else {
            continue;
        };
        let Some(wf_map) = wf_val.as_mapping() else {
            continue;
        };
        let wf_path = format!("workflows.{wf_name}");
        validate_swl_budget_mapping_extras(wf_map, &wf_path, wf_name, doc, &mut issues);

        if let Some(nested_budget_val) = wf_map.get(serde_yaml::Value::String("budget".to_string()))
        {
            let nested_path = format!("{wf_path}.budget");
            match nested_budget_val {
                serde_yaml::Value::Null => {}
                serde_yaml::Value::Mapping(nested_map) => {
                    match serde_yaml::from_value::<crate::workflows::WorkflowBudget>(
                        nested_budget_val.clone(),
                    ) {
                        Ok(nested_budget) => {
                            if let Some(wf_def) = doc.workflows.get_mut(wf_name) {
                                if let Some(s) = nested_budget.max_wall_secs {
                                    wf_def.budget.max_wall_secs = Some(
                                        wf_def.budget.max_wall_secs.map_or(s, |cur| cur.min(s)),
                                    );
                                }
                                if let Some(t) = nested_budget.max_tokens {
                                    wf_def.budget.max_tokens =
                                        Some(wf_def.budget.max_tokens.map_or(t, |cur| cur.min(t)));
                                }
                                if let Some(n) = nested_budget.max_tool_calls {
                                    wf_def.budget.max_tool_calls = Some(
                                        wf_def.budget.max_tool_calls.map_or(n, |cur| cur.min(n)),
                                    );
                                }
                                if let Some(c) = nested_budget.max_cost_usd {
                                    wf_def.budget.max_cost_usd = Some(
                                        wf_def.budget.max_cost_usd.map_or(c, |cur| cur.min(c)),
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            issues.push(ValidationIssue {
                                path: nested_path.clone(),
                                message: err.to_string(),
                            });
                        }
                    }
                    validate_swl_budget_mapping_extras(
                        nested_map,
                        &nested_path,
                        wf_name,
                        doc,
                        &mut issues,
                    );
                }
                _ => {
                    issues.push(ValidationIssue {
                        path: nested_path,
                        message: "budget must be a mapping".to_string(),
                    });
                }
            }
        }

        if let Some(serde_yaml::Value::Sequence(steps)) =
            wf_map.get(serde_yaml::Value::String("steps".to_string()))
        {
            validate_raw_swl_step_caps(steps, &format!("{wf_path}.steps"), &mut issues);
        }
        if let Some(branches) = wf_map
            .get(serde_yaml::Value::String("map".to_string()))
            .and_then(serde_yaml::Value::as_mapping)
            .and_then(|m| m.get(serde_yaml::Value::String("parallel".to_string())))
            .and_then(serde_yaml::Value::as_mapping)
            .and_then(|p| p.get(serde_yaml::Value::String("branches".to_string())))
            .and_then(serde_yaml::Value::as_sequence)
        {
            validate_raw_swl_step_caps(
                branches,
                &format!("{wf_path}.map.parallel.branches"),
                &mut issues,
            );
        }
    }

    issues
}

fn validate_swl_budget_mapping_extras(
    map: &serde_yaml::Mapping,
    path: &str,
    wf_name: &str,
    doc: &mut SwlDocument,
    issues: &mut Vec<ValidationIssue>,
) {
    if let Some(cost_val) = map.get(serde_yaml::Value::String("max_cost_usd".to_string())) {
        if !cost_val.is_null() {
            match serde_yaml::from_value::<f64>(cost_val.clone()) {
                Ok(cost) => {
                    if crate::config::validate_cost_cap_usd(Some(cost)).is_err() {
                        issues.push(ValidationIssue {
                            path: format!("{path}.max_cost_usd"),
                            message: "max_cost_usd must be > 0; omit the field for unbounded"
                                .to_string(),
                        });
                    } else if let Some(wf_def) = doc.workflows.get_mut(wf_name) {
                        wf_def.budget.max_cost_usd =
                            Some(wf_def.budget.max_cost_usd.map_or(cost, |cur| cur.min(cost)));
                    }
                }
                Err(_) => {
                    issues.push(ValidationIssue {
                        path: format!("{path}.max_cost_usd"),
                        message:
                            "max_cost_usd must be a finite number > 0; omit the field for unbounded"
                                .to_string(),
                    });
                }
            }
        }
    }

    if let Some(wall_ms_val) = map.get(serde_yaml::Value::String("max_wall_time_ms".to_string())) {
        if !wall_ms_val.is_null() {
            match serde_yaml::from_value::<u64>(wall_ms_val.clone()) {
                Ok(0) => {
                    issues.push(ValidationIssue {
                        path: format!("{path}.max_wall_time_ms"),
                        message: "max_wall_time_ms must be > 0; omit the field for unbounded"
                            .to_string(),
                    });
                }
                Ok(ms) => {
                    let derived_secs = ms.div_ceil(1000);
                    if let Err(err) = crate::config::validate_wall_cap_secs(Some(derived_secs)) {
                        issues.push(ValidationIssue {
                            path: format!("{path}.max_wall_time_ms"),
                            message: err.to_string(),
                        });
                    } else if let Some(wf_def) = doc.workflows.get_mut(wf_name) {
                        wf_def.budget.max_wall_secs = Some(
                            wf_def
                                .budget
                                .max_wall_secs
                                .map_or(derived_secs, |cur| cur.min(derived_secs)),
                        );
                    }
                }
                Err(_) => {
                    issues.push(ValidationIssue {
                        path: format!("{path}.max_wall_time_ms"),
                        message: "max_wall_time_ms must be > 0; omit the field for unbounded"
                            .to_string(),
                    });
                }
            }
        }
    }
}

fn validate_raw_swl_step_caps(
    steps: &[serde_yaml::Value],
    base_path: &str,
    issues: &mut Vec<ValidationIssue>,
) {
    for (idx, step_val) in steps.iter().enumerate() {
        let Some(step_map) = step_val.as_mapping() else {
            continue;
        };
        let step_path = format!("{base_path}.{idx}");
        if let Some(mt_val) = step_map.get(serde_yaml::Value::String("max_tokens".to_string())) {
            if !mt_val.is_null() {
                match serde_yaml::from_value::<u64>(mt_val.clone()) {
                    Ok(0) | Err(_) => {
                        issues.push(ValidationIssue {
                            path: format!("{step_path}.max_tokens"),
                            message: "max_tokens must be > 0; omit the field for unbounded"
                                .to_string(),
                        });
                    }
                    Ok(_) => {}
                }
            }
        }
        if let Some(branches) = step_map
            .get(serde_yaml::Value::String("parallel".to_string()))
            .and_then(serde_yaml::Value::as_mapping)
            .and_then(|p| p.get(serde_yaml::Value::String("branches".to_string())))
            .and_then(serde_yaml::Value::as_sequence)
        {
            validate_raw_swl_step_caps(branches, &format!("{step_path}.parallel.branches"), issues);
        }
    }
}

/// Return the workflow keys from `source` in YAML declaration order.
pub fn extract_workflow_order(source: &str) -> Vec<String> {
    let Ok(serde_yaml::Value::Mapping(root)) = serde_yaml::from_str::<serde_yaml::Value>(source)
    else {
        return Vec::new();
    };
    let Some(serde_yaml::Value::Mapping(workflows)) =
        root.get(serde_yaml::Value::String("workflows".to_string()))
    else {
        return Vec::new();
    };
    workflows
        .keys()
        .filter_map(|key| key.as_str().map(str::to_string))
        .collect()
}

fn format_issues(issues: &[ValidationIssue]) -> String {
    issues
        .iter()
        .map(|issue| format!("- {}: {}", issue.path, issue.message))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[path = "../../../tests/unit/swl/parser/mod_test.rs"]
mod tests;
