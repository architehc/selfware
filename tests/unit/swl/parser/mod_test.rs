use super::*;
use std::path::PathBuf;

fn workflow_path(file_name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("workflows")
        .join(file_name)
}

#[test]
fn parse_document_reads_valid_yaml() {
    let source = r#"
version: "2.0"
name: review
agents:
  architect:
    model:
      provider: openai
      name: mock-model
      temperature: 0.2
    tools: [file_read]
    output_key: findings
workflows:
  parallel_review:
    type: map_reduce
    map:
      targets: [architect]
    reduce:
      agent: architect
"#;

    let doc = parse_document(source).unwrap();
    assert_eq!(doc.name, "review");
    assert!(doc.agents.contains_key("architect"));
    assert_eq!(doc.agents["architect"].model.name(), "mock-model");
}

#[test]
fn parse_document_surfaces_validation_errors() {
    let source = r#"
version: "2.0"
name: broken
agents: {}
workflows:
  parallel_review:
    type: map-reduce
    map:
      targets: [missing]
"#;

    let err = parse_document(source).unwrap_err().to_string();
    assert!(err.contains("unknown agent"));
    assert!(err.contains("requires a reduce stage"));
}

#[test]
fn parse_bug_investigation_workflow() {
    let source = std::fs::read_to_string(workflow_path("bug_investigation.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_code_review_workflow() {
    let source = std::fs::read_to_string(workflow_path("code_review.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_documentation_update_workflow() {
    let source = std::fs::read_to_string(workflow_path("documentation_update.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_multi_agent_swarm_workflow() {
    let source = std::fs::read_to_string(workflow_path("multi_agent_swarm.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_product_sprint_workflow() {
    let source = std::fs::read_to_string(workflow_path("product_sprint.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_security_audit_workflow() {
    let source = std::fs::read_to_string(workflow_path("security_audit.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_test_simple_workflow() {
    let source = std::fs::read_to_string(workflow_path("test_simple.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_test_execution_workflow() {
    let source = std::fs::read_to_string(workflow_path("test_execution.swl")).unwrap();
    parse_document(&source).unwrap();
}

#[test]
fn parse_document_accepts_attached_step_guard_and_preserves_workflow_order() {
    let source = r#"
version: "1.0"
name: order_and_guard
agents:
  worker:
    model: mock-model
workflows:
  zebra_first:
    type: sequential
    steps:
      - name: guarded_step
        delegate: worker
        guard:
          name: allow_worker
          type: pre_agent
          condition: "true"
          on_violation: block
  alpha_second:
    type: sequential
    steps:
      - delegate: worker
"#;
    let doc = parse_document(source).unwrap();
    assert_eq!(doc.workflows.len(), 2);
    assert_eq!(
        extract_workflow_order(source),
        vec!["zebra_first".to_string(), "alpha_second".to_string()]
    );

    let swarm_src = std::fs::read_to_string(workflow_path("multi_agent_swarm.swl")).unwrap();
    assert_eq!(
        extract_workflow_order(&swarm_src),
        vec![
            "swarm_with_consensus".to_string(),
            "sequential_deep_dive".to_string(),
            "quick_consensus".to_string(),
        ]
    );
}
