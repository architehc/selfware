use super::*;
use crate::swl::parser::ast::{
    AgentDefinition, CodeBlock, CodeLanguage, MapStage, ModelSpec, ReduceStage, SwlDocument,
    WorkflowDefinition,
};
use std::collections::BTreeMap;

fn valid_doc() -> SwlDocument {
    let mut agents = BTreeMap::new();
    agents.insert(
        "architect".to_string(),
        AgentDefinition {
            model: ModelSpec::Simple("mock-model".to_string()),
            role: Some("Review architecture".to_string()),
            instruction: None,
            tools: vec![],
            output_key: None,
            sub_agents: vec![],
        },
    );

    let mut workflows = BTreeMap::new();
    workflows.insert(
        "review".to_string(),
        WorkflowDefinition {
            workflow_type: WorkflowType::MapReduce,
            description: None,
            steps: vec![],
            map: Some(MapStage {
                targets: vec!["architect".to_string()],
                input: None,
                parallel: None,
            }),
            reduce: Some(ReduceStage::Code(CodeBlock {
                language: CodeLanguage::Rust,
                code: "fn merge() {}".to_string(),
            })),
            merge: None,
            budget: Default::default(),
        },
    );

    SwlDocument {
        version: "2.0".to_string(),
        name: "code_review".to_string(),
        description: None,
        metadata: None,
        agents,
        workflows,
        guardrails: Vec::new(),
        telemetry: None,
        dashboard: None,
        state: None,
    }
}

#[test]
fn validate_document_accepts_minimal_valid_doc() {
    assert!(validate_document(&valid_doc()).is_empty());
}

#[test]
fn validate_document_rejects_unknown_map_targets() {
    let mut doc = valid_doc();
    doc.workflows
        .get_mut("review")
        .unwrap()
        .map
        .as_mut()
        .unwrap()
        .targets = vec!["missing".to_string()];

    let issues = validate_document(&doc);
    assert!(issues
        .iter()
        .any(|issue| issue.message.contains("unknown agent")));
}

#[test]
fn validate_document_accepts_object_model_specs() {
    let source = r#"
version: "1.0"
name: review
agents:
  architect:
    model:
      provider: openai
      name: txn545/Qwen3.5-122B-A10B-NVFP4
      temperature: 0.2
workflows:
  quick_review:
    type: sequential
    steps:
      - delegate: architect
"#;

    let doc = crate::swl::parser::parse_document(source).unwrap();
    assert!(validate_document(&doc).is_empty());
}

#[test]
fn validate_document_rejects_unknown_guardrail_types_and_actions_and_accepts_case_insensitive() {
    let bad_source = r#"
version: "1.0"
name: review
agents:
  architect:
    model: mock-model
workflows:
  quick_review:
    type: sequential
    steps:
      - delegate: architect
      - guard:
          type: bogus_step_type
          condition: "true"
          on_violation: ignore_it
guardrails:
  - name: bad_top
    type: invalid_type
    condition: "true"
    on_violation: blok
"#;
    let doc: SwlDocument = serde_yaml::from_str(bad_source).unwrap();
    let issues = validate_document(&doc);
    assert!(
        issues
            .iter()
            .any(|i| i.path == "guardrails.0.type" && i.message.contains("unknown guardrail type")),
        "expected top-level type error, got: {issues:?}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.path == "guardrails.0.on_violation"
                && i.message.contains("unknown on_violation")),
        "expected top-level on_violation error, got: {issues:?}"
    );
    assert!(
        issues.iter().any(
            |i| i.path.ends_with(".guard.type") && i.message.contains("unknown guardrail type")
        ),
        "expected step guard type error, got: {issues:?}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.path.ends_with(".guard.on_violation")
                && i.message.contains("unknown on_violation")),
        "expected step guard on_violation error, got: {issues:?}"
    );

    let good_case_source = r#"
version: "1.0"
name: review
agents:
  architect:
    model: mock-model
workflows:
  quick_review:
    type: sequential
    steps:
      - delegate: architect
guardrails:
  - name: case_ok
    type: PreTool
    condition: "!tool_input.contains('rm -rf')"
    on_violation: BLOCK
"#;
    let good_doc = crate::swl::parser::parse_document(good_case_source).unwrap();
    assert!(validate_document(&good_doc).is_empty());
}
