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
    let doc: SwlDocument = serde_yaml::from_str(source)?;
    let issues = validate_document(&doc);

    if issues.is_empty() {
        return Ok(doc);
    }

    Err(ParseError::Validation(format_issues(&issues)))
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
