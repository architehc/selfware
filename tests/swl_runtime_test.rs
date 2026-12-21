//! Comprehensive SWL Runtime Tests
//!
//! Tests for async execution, error handling, resource cleanup,
//! concurrency safety, and performance of the SWL runtime.

use selfware::swl::{
    parse_document, ExecutionContext, ExecutionStatus, StateBackendType, StateManager, SwlDocument,
    SwlRuntime, WorkflowTelemetry,
};
use selfware::workflows::VarValue;
use std::collections::HashMap;

// Helper to create a simple test document
fn create_test_document(workflow_type: &str) -> SwlDocument {
    let source = match workflow_type {
        "sequential" => {
            r#"
version: "1.0"
name: sequential_test
agents:
  agent1:
    model: test-model
    role: tester
    instruction: Test step 1
  agent2:
    model: test-model
    role: tester
    instruction: Test step 2
workflows:
  test_flow:
    type: sequential
"#
        }
        "parallel" => {
            r#"
version: "1.0"
name: parallel_test
agents:
  agent1:
    model: test-model
    role: tester
    instruction: Test parallel 1
  agent2:
    model: test-model
    role: tester
    instruction: Test parallel 2
workflows:
  test_flow:
    type: parallel
"#
        }
        "conditional" => {
            r#"
version: "1.0"
name: conditional_test
agents:
  condition:
    model: test-model
    role: checker
    instruction: Check condition
  action:
    model: test-model
    role: executor
    instruction: Execute action
workflows:
  test_flow:
    type: conditional
"#
        }
        "map_reduce" => {
            r#"
version: "1.0"
name: map_reduce_test
agents:
  mapper:
    model: test-model
    role: mapper
    instruction: Map data
  reducer:
    model: test-model
    role: reducer
    instruction: Reduce data
workflows:
  test_flow:
    type: map_reduce
    map:
      targets: [mapper]
    reduce:
      agent: reducer
"#
        }
        _ => panic!("Unknown workflow type"),
    };

    parse_document(source).expect("Failed to parse document")
}

#[test]
fn test_execution_context_basic_operations() {
    let mut ctx = ExecutionContext::new();

    // Test set/get
    ctx.set("key1".to_string(), "value1".to_string());
    assert_eq!(ctx.get("key1"), Some("value1".to_string()));

    // Test get missing key
    assert_eq!(ctx.get("missing"), None);

    // Test has
    assert!(ctx.has("key1"));
    assert!(!ctx.has("missing"));

    // Test delete
    assert!(ctx.delete("key1"));
    assert!(!ctx.delete("key1")); // Already deleted

    // Test keys
    ctx.set("a".to_string(), "1".to_string());
    ctx.set("b".to_string(), "2".to_string());
    let keys: Vec<_> = ctx.keys().into_iter().cloned().collect();
    assert!(keys.contains(&"a".to_string()));
    assert!(keys.contains(&"b".to_string()));
}

#[test]
fn test_execution_context_json_operations() {
    let mut ctx = ExecutionContext::new();

    // Test JSON values
    ctx.set_json("string".to_string(), serde_json::json!("hello"));
    ctx.set_json("number".to_string(), serde_json::json!(42));
    ctx.set_json("bool".to_string(), serde_json::json!(true));
    ctx.set_json("array".to_string(), serde_json::json!([1, 2, 3]));
    ctx.set_json("object".to_string(), serde_json::json!({"nested": "value"}));

    // Verify string retrieval - strings stored as JSON values get quoted when retrieved via get()
    // because get() converts JSON back to string representation
    assert_eq!(ctx.get("string"), Some("hello".to_string()));
    assert_eq!(ctx.get("number"), Some("42".to_string()));

    // Verify JSON retrieval
    assert_eq!(ctx.get_json("number"), Some(&serde_json::json!(42)));
}

#[test]
fn test_execution_context_export_import() {
    let mut ctx = ExecutionContext::new();
    ctx.set("key1".to_string(), "value1".to_string());
    ctx.set_json("key2".to_string(), serde_json::json!({"nested": "data"}));

    // Export to JSON
    let json = ctx.export_json().expect("Export failed");
    assert!(json.contains("key1"));
    assert!(json.contains("value1"));
    assert!(json.contains("nested"));
}

#[test]
fn test_execution_context_clone() {
    let mut ctx = ExecutionContext::new();
    ctx.set("key1".to_string(), "value1".to_string());

    let cloned = ctx.clone();

    // Cloned context should have same values
    assert_eq!(cloned.get("key1"), Some("value1".to_string()));

    // But modifications should be independent
    ctx.set("key2".to_string(), "value2".to_string());
    assert!(ctx.has("key2"));
    assert!(!cloned.has("key2")); // Original shouldn't have key2
}

#[tokio::test]
async fn test_execution_context_with_persistence() {
    let temp_dir = tempfile::tempdir().unwrap();
    let backend = StateBackendType::File {
        base_dir: temp_dir.path().to_path_buf(),
    };

    // Create context with persistence
    let mut ctx = ExecutionContext::with_persistence("test_workflow", backend)
        .await
        .expect("Failed to create context with persistence");

    // Set values
    ctx.set("test_key".to_string(), "test_value".to_string());

    // Persist
    ctx.persist().await.expect("Persist failed");

    // Create new context and load
    let backend2 = StateBackendType::File {
        base_dir: temp_dir.path().to_path_buf(),
    };
    let mut ctx2 = ExecutionContext::with_persistence("test_workflow", backend2)
        .await
        .expect("Failed to create second context");

    // Load and verify
    ctx2.load().await.expect("Load failed");
    assert_eq!(ctx2.get("test_key"), Some("test_value".to_string()));
}

#[test]
fn test_swl_runtime_dry_run_creation() {
    let runtime = SwlRuntime::new_dry_run();
    // Should create without panicking

    // Test telemetry methods in dry-run mode
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let trace = runtime.get_execution_trace().await;
        assert!(trace.is_empty());

        let summary = runtime.get_telemetry_summary().await;
        assert_eq!(summary.total_api_calls, 0);
    });
}

#[test]
fn test_swl_runtime_with_max_iterations() {
    let _runtime = SwlRuntime::new_dry_run().with_max_tool_iterations(100);
    // Access to max_tool_iterations would need to be added for verification
}

#[tokio::test]
async fn test_swl_runtime_telemetry_aggregation() {
    let runtime = SwlRuntime::new_dry_run();

    // Create a synthetic execution trace by directly accessing context
    {
        let _ctx = runtime.get_context().await;
        // Add events manually through the runtime's internal trace
    }

    let summary = runtime.get_telemetry_summary().await;
    assert_eq!(summary.workflow_duration_ms, 0);
}

#[tokio::test]
async fn test_sequential_workflow_dry_run() {
    let runtime = SwlRuntime::new_dry_run();
    let doc = create_test_document("sequential");

    let inputs: HashMap<String, VarValue> = HashMap::new();
    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;

    // In dry-run mode, should settle as ExecutionStatus::DryRun (never Completed)
    assert!(result.is_ok());
    let exec_result = result.unwrap();
    assert_eq!(exec_result.status, ExecutionStatus::DryRun);
    assert!(!exec_result.status.is_completed());
    assert!(exec_result.status.is_terminal_ok_for_mode(true));
    assert!(!exec_result.status.is_terminal_ok_for_mode(false));
    assert!(!exec_result.is_success());
}

#[tokio::test]
async fn test_parallel_workflow_dry_run() {
    let runtime = SwlRuntime::new_dry_run();
    let doc = create_test_document("parallel");

    let inputs: HashMap<String, VarValue> = HashMap::new();
    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;

    assert!(result.is_ok());
    let exec_result = result.unwrap();
    assert_eq!(exec_result.status, ExecutionStatus::DryRun);
    assert!(!exec_result.status.is_completed());
    assert!(exec_result.status.is_terminal_ok_for_mode(true));
    assert!(!exec_result.is_success());
}

#[tokio::test]
async fn test_conditional_workflow_dry_run() {
    let runtime = SwlRuntime::new_dry_run();
    let doc = create_test_document("conditional");

    let inputs: HashMap<String, VarValue> = HashMap::new();
    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;

    assert!(result.is_ok());
    let exec_result = result.unwrap();
    assert_eq!(exec_result.status, ExecutionStatus::DryRun);
    assert!(!exec_result.status.is_completed());
    assert!(exec_result.status.is_terminal_ok_for_mode(true));
    assert!(!exec_result.is_success());
}

#[tokio::test]
async fn test_map_reduce_workflow_dry_run() {
    let runtime = SwlRuntime::new_dry_run();
    let doc = create_test_document("map_reduce");

    let inputs: HashMap<String, VarValue> = HashMap::new();
    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;

    assert!(result.is_ok());
    let exec_result = result.unwrap();
    assert_eq!(exec_result.status, ExecutionStatus::DryRun);
    assert!(!exec_result.status.is_completed());
    assert!(exec_result.status.is_terminal_ok_for_mode(true));
    assert!(!exec_result.is_success());
}

#[tokio::test]
async fn test_workflow_not_found() {
    let runtime = SwlRuntime::new_dry_run();
    let doc = create_test_document("sequential");

    let inputs: HashMap<String, VarValue> = HashMap::new();
    let result = runtime
        .execute_workflow(&doc, "nonexistent_flow", inputs)
        .await;

    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("not found"));
}

#[tokio::test]
async fn test_state_persistence_integration() {
    let temp_dir = tempfile::tempdir().unwrap();

    // Create runtime with file persistence
    let backend = StateBackendType::File {
        base_dir: temp_dir.path().to_path_buf(),
    };

    let mut manager = StateManager::from_backend_type(backend, "test_workflow")
        .await
        .expect("Failed to create state manager");

    // Set values
    manager
        .set(
            "persistent_key".to_string(),
            serde_json::json!("persistent_value"),
        )
        .expect("Set failed");

    // Save
    manager.save().await.expect("Save failed");

    // Create new manager and load
    let backend2 = StateBackendType::File {
        base_dir: temp_dir.path().to_path_buf(),
    };
    let mut manager2 = StateManager::from_backend_type(backend2, "test_workflow")
        .await
        .expect("Failed to create second manager");

    manager2.load().await.expect("Load failed");

    assert_eq!(
        manager2.get("persistent_key"),
        Some(&serde_json::json!("persistent_value"))
    );
}

#[tokio::test]
async fn test_telemetry_clear_and_export() {
    let runtime = SwlRuntime::new_dry_run();

    // Initially empty
    let trace = runtime.get_execution_trace().await;
    assert!(trace.is_empty());

    let json = runtime
        .export_telemetry_json()
        .await
        .expect("Export failed");
    assert!(json.contains("total_tokens"));
    assert!(json.contains("total_api_calls"));

    // Clear telemetry
    runtime.clear_telemetry().await;

    // Verify cleared
    let summary = runtime.get_telemetry_summary().await;
    assert_eq!(summary.total_api_calls, 0);
}

#[tokio::test]
async fn test_parallel_execution_concurrency() {
    let runtime = SwlRuntime::new_dry_run();

    // Test with many agents to verify concurrent execution
    let source = r#"
version: "1.0"
name: concurrent_test
agents:
  agent1:
    model: test-model
    role: tester
    instruction: Test 1
  agent2:
    model: test-model
    role: tester
    instruction: Test 2
  agent3:
    model: test-model
    role: tester
    instruction: Test 3
  agent4:
    model: test-model
    role: tester
    instruction: Test 4
workflows:
  test_flow:
    type: parallel
"#;

    let doc = parse_document(source).expect("Failed to parse");
    let inputs: HashMap<String, VarValue> = HashMap::new();

    let start = std::time::Instant::now();
    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;
    let _duration = start.elapsed();

    assert!(result.is_ok());
    // In dry-run mode, should complete quickly regardless of agent count
    // since no actual work is done
}

#[test]
fn test_workflow_telemetry_default() {
    let telemetry = WorkflowTelemetry::default();
    assert_eq!(telemetry.workflow_duration_ms, 0);
    assert!(telemetry.agent_metrics.is_empty());
    assert_eq!(telemetry.total_tokens, 0);
    assert_eq!(telemetry.total_api_calls, 0);
}

#[tokio::test]
async fn test_runtime_state_isolation() {
    // Create two runtimes with independent state
    let runtime1 = SwlRuntime::new_dry_run();
    let runtime2 = SwlRuntime::new_dry_run();

    // Each runtime should have its own context
    let ctx1 = runtime1.get_context().await;
    let ctx2 = runtime2.get_context().await;

    // Initially both empty
    assert!(ctx1.keys().is_empty());
    assert!(ctx2.keys().is_empty());
}

#[tokio::test]
async fn test_schema_defaults_application() {
    let source = r#"
version: "1.0"
name: schema_test
state:
  fields:
    - name: counter
      type: integer
      default: 0
    - name: message
      type: string
      default: "hello"
agents:
  test_agent:
    model: test-model
    role: tester
    instruction: Test
workflows:
  test_flow:
    type: sequential
"#;

    let doc = parse_document(source).expect("Failed to parse");
    let runtime = SwlRuntime::new_dry_run();
    let inputs: HashMap<String, VarValue> = HashMap::new();

    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;
    assert!(result.is_ok());

    // Verify defaults were applied
    let ctx = runtime.get_context().await;
    assert_eq!(ctx.get("counter"), Some("0".to_string()));
    assert_eq!(ctx.get("message"), Some("hello".to_string()));
}

#[tokio::test]
async fn test_workflow_inputs_integration() {
    let source = r#"
version: "1.0"
name: input_test
agents:
  test_agent:
    model: test-model
    role: tester
    instruction: Test
workflows:
  test_flow:
    type: sequential
"#;

    let doc = parse_document(source).expect("Failed to parse");
    let runtime = SwlRuntime::new_dry_run();

    let mut inputs: HashMap<String, VarValue> = HashMap::new();
    inputs.insert(
        "custom_input".to_string(),
        VarValue::String("custom_value".to_string()),
    );

    let result = runtime.execute_workflow(&doc, "test_flow", inputs).await;
    assert!(result.is_ok());

    // Verify input was set in context
    let ctx = runtime.get_context().await;
    assert_eq!(ctx.get("custom_input"), Some("custom_value".to_string()));
}

// ============================================================================
// Guardrail Enforcement Tests
// ============================================================================

use selfware::swl::guardrails::{
    Condition, GuardrailContext, GuardrailDef, GuardrailEnforcer, GuardrailType, ViolationAction,
};

#[tokio::test]
async fn test_guardrail_enforcer_blocks_on_violation() {
    let mut enforcer = GuardrailEnforcer::new();

    // Register a guardrail that blocks when condition is false
    enforcer.register_guardrail(GuardrailDef {
        name: "block_always".to_string(),
        guardrail_type: GuardrailType::PreAgent,
        condition: Condition::Inline("false".to_string()),
        on_violation: ViolationAction::Block,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    let ctx = GuardrailContext::new();
    let summary = enforcer.check(GuardrailType::PreAgent, &ctx).await.unwrap();

    assert_eq!(summary.total_checked, 1);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.blocked, 1);
    assert!(summary.should_block());
}

#[tokio::test]
async fn test_guardrail_enforcer_allows_on_pass() {
    let mut enforcer = GuardrailEnforcer::new();

    // Register a guardrail that passes
    enforcer.register_guardrail(GuardrailDef {
        name: "pass_always".to_string(),
        guardrail_type: GuardrailType::PreAgent,
        condition: Condition::Inline("true".to_string()),
        on_violation: ViolationAction::Block,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    let ctx = GuardrailContext::new();
    let summary = enforcer.check(GuardrailType::PreAgent, &ctx).await.unwrap();

    assert_eq!(summary.total_checked, 1);
    assert_eq!(summary.passed, 1);
    assert!(!summary.should_block());
}

#[tokio::test]
async fn test_guardrail_enforcer_warn_action_does_not_block() {
    let mut enforcer = GuardrailEnforcer::new();

    // Register a guardrail that warns but doesn't block
    enforcer.register_guardrail(GuardrailDef {
        name: "warn_always".to_string(),
        guardrail_type: GuardrailType::PostAgent,
        condition: Condition::Inline("false".to_string()),
        on_violation: ViolationAction::Warn,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    let ctx = GuardrailContext::new();
    let summary = enforcer
        .check(GuardrailType::PostAgent, &ctx)
        .await
        .unwrap();

    assert_eq!(summary.total_checked, 1);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.warnings, 1);
    assert_eq!(summary.blocked, 0);
    // should_block returns false because action is Warn, not Block
    assert!(!summary.should_block());
}

#[tokio::test]
async fn test_guardrail_json_logic_evaluation() {
    use selfware::swl::guardrails::GuardrailEngine;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_state("count", 10);

    // Test JSON Logic comparison
    let json_logic = r#"{">=": [{"var": "count"}, 5]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic >= should pass when count is 10, got: {:?}",
        result
    );

    // Test JSON Logic that should fail
    let json_logic_fail = r#"{"<": [{"var": "count"}, 5]}"#;
    let result = engine.evaluate_json_logic(json_logic_fail, &ctx);
    assert!(
        result.is_fail(),
        "JSON Logic < should fail when count is 10"
    );
}

#[tokio::test]
async fn test_guardrail_json_logic_contains() {
    use selfware::swl::guardrails::GuardrailEngine;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_agent_output("agent1", "This contains CRITICAL error");

    // Test contains operator
    let json_logic = r#"{"contains": ["agent_output", "CRITICAL"]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic contains should detect CRITICAL"
    );

    // Test contains that should fail
    let json_logic_fail = r#"{"contains": ["agent_output", "SAFE"]}"#;
    let result = engine.evaluate_json_logic(json_logic_fail, &ctx);
    assert!(result.is_fail(), "JSON Logic contains should not find SAFE");
}

#[tokio::test]
async fn test_guardrail_json_logic_and_or() {
    use selfware::swl::guardrails::GuardrailEngine;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new()
        .with_state("count", 10)
        .with_state("enabled", true);

    // Test AND operator - both conditions true
    let json_logic = r#"{"and": [{"var": "count"}, {"var": "enabled"}]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic AND should pass when both conditions are true, got: {:?}",
        result
    );

    // Test OR operator - one condition true
    let json_logic_or = r#"{"or": [{"==": [{"var": "count"}, 5]}, {"var": "enabled"}]}"#;
    let result = engine.evaluate_json_logic(json_logic_or, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic OR should pass when one condition is true"
    );

    // Test NOT operator
    let json_logic_not = r#"{"not": {"==": [{"var": "count"}, 5]}}"#;
    let result = engine.evaluate_json_logic(json_logic_not, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic NOT should pass when inner condition is false"
    );
}

#[tokio::test]
async fn test_guardrail_json_logic_regex_match() {
    use selfware::swl::guardrails::GuardrailEngine;

    let engine = GuardrailEngine::new();
    let ctx = GuardrailContext::new().with_agent_output("agent1", "Error: connection timeout");

    // Test regex match
    let json_logic = r#"{"match": ["agent_output", "Error:.*timeout"]}"#;
    let result = engine.evaluate_json_logic(json_logic, &ctx);
    assert!(
        result.is_pass(),
        "JSON Logic match should match regex pattern"
    );

    // Test regex that doesn't match
    let json_logic_fail = r#"{"match": ["agent_output", "Success"]}"#;
    let result = engine.evaluate_json_logic(json_logic_fail, &ctx);
    assert!(
        result.is_fail(),
        "JSON Logic match should fail when pattern doesn't match"
    );
}

#[test]
fn test_guardrail_inline_expressions() {
    use selfware::swl::guardrails::GuardrailEngine;

    let engine = GuardrailEngine::new();

    // Test contains expression
    let ctx = GuardrailContext::new().with_agent_output("agent1", "test output with ERROR");
    let result = engine.evaluate_inline_expression("agent_output.contains('ERROR')", &ctx);
    assert!(result.is_pass(), "Contains expression should detect ERROR");

    // Test negation
    let result = engine.evaluate_inline_expression("!agent_output.contains('SUCCESS')", &ctx);
    assert!(
        result.is_pass(),
        "Negation should pass when pattern not found"
    );

    // Test comparison
    let ctx = GuardrailContext::new().with_state("count", 42);
    let result = engine.evaluate_inline_expression("state.count > 10", &ctx);
    assert!(result.is_pass(), "Comparison should pass for 42 > 10");

    // Test equality
    let result = engine.evaluate_inline_expression("state.count == 42", &ctx);
    assert!(
        result.is_pass(),
        "Equality should pass for 42 == 42, got: {:?}",
        result
    );
}

#[test]
fn test_guardrail_violation_action_parsing() {
    use selfware::swl::guardrails::ViolationAction;

    assert_eq!(
        ViolationAction::parse_str("block"),
        Some(ViolationAction::Block)
    );
    assert_eq!(
        ViolationAction::parse_str("BLOCK"),
        Some(ViolationAction::Block),
        "Parsing is case-insensitive"
    );
    assert_eq!(
        ViolationAction::parse_str("Warn"),
        Some(ViolationAction::Warn)
    );
    assert_eq!(
        ViolationAction::parse_str("warn"),
        Some(ViolationAction::Warn)
    );
    assert_eq!(
        ViolationAction::parse_str("log"),
        Some(ViolationAction::Log)
    );
    assert_eq!(
        ViolationAction::parse_str("alert"),
        Some(ViolationAction::Alert)
    );
    assert_eq!(ViolationAction::parse_str("unknown"), None);
}

#[test]
fn test_guardrail_type_parsing() {
    use selfware::swl::guardrails::GuardrailType;

    assert_eq!(
        GuardrailType::parse_str("pre_agent"),
        Some(GuardrailType::PreAgent)
    );
    assert_eq!(
        GuardrailType::parse_str("post_agent"),
        Some(GuardrailType::PostAgent)
    );
    assert_eq!(
        GuardrailType::parse_str("pre_tool"),
        Some(GuardrailType::PreTool)
    );
    assert_eq!(
        GuardrailType::parse_str("post_tool"),
        Some(GuardrailType::PostTool)
    );
    assert_eq!(
        GuardrailType::parse_str("pre_workflow"),
        Some(GuardrailType::PreWorkflow)
    );
    assert_eq!(
        GuardrailType::parse_str("post_workflow"),
        Some(GuardrailType::PostWorkflow)
    );
    assert_eq!(
        GuardrailType::parse_str("PreTool"),
        Some(GuardrailType::PreTool)
    );
    assert_eq!(
        GuardrailType::parse_str("PRE_TOOL"),
        Some(GuardrailType::PreTool)
    );
    assert_eq!(GuardrailType::parse_str("pre"), None);
    assert_eq!(GuardrailType::parse_str("post"), None);
    assert_eq!(GuardrailType::parse_str("unknown"), None);
}

#[tokio::test]
async fn test_guardrail_multiple_checks() {
    let mut enforcer = GuardrailEnforcer::new();

    // Register multiple guardrails
    enforcer.register_guardrail(GuardrailDef {
        name: "check_1".to_string(),
        guardrail_type: GuardrailType::PreAgent,
        condition: Condition::Inline("true".to_string()),
        on_violation: ViolationAction::Block,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    enforcer.register_guardrail(GuardrailDef {
        name: "check_2".to_string(),
        guardrail_type: GuardrailType::PreAgent,
        condition: Condition::Inline("false".to_string()),
        on_violation: ViolationAction::Warn,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    enforcer.register_guardrail(GuardrailDef {
        name: "check_3".to_string(),
        guardrail_type: GuardrailType::PreAgent,
        condition: Condition::Inline("false".to_string()),
        on_violation: ViolationAction::Block,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    let ctx = GuardrailContext::new();
    let summary = enforcer.check(GuardrailType::PreAgent, &ctx).await.unwrap();

    assert_eq!(summary.total_checked, 3);
    assert_eq!(summary.passed, 1);
    assert_eq!(summary.failed, 2);
    assert_eq!(summary.warnings, 1); // check_2 has Warn action
    assert_eq!(summary.blocked, 1); // check_3 has Block action
    assert!(summary.should_block());
}

#[tokio::test]
async fn test_guardrail_telemetry_collection() {
    let mut enforcer = GuardrailEnforcer::new();

    enforcer.register_guardrail(GuardrailDef {
        name: "telemetry_test".to_string(),
        guardrail_type: GuardrailType::PostAgent,
        condition: Condition::Inline("false".to_string()),
        on_violation: ViolationAction::Warn,
        description: None,
        severity: None,
        tags: Vec::new(),
    });

    let ctx = GuardrailContext::new();
    let _ = enforcer
        .check(GuardrailType::PostAgent, &ctx)
        .await
        .unwrap();

    let telemetry = enforcer.get_telemetry_events().await;
    assert_eq!(telemetry.len(), 1);
    assert_eq!(telemetry[0].guardrail_name, "telemetry_test");
    assert_eq!(telemetry[0].result, "fail");
    assert_eq!(telemetry[0].action, "warn");
}

#[test]
fn test_shipped_swl_workflows_guardrails_and_tools() {
    use selfware::swl::guardrails::GuardrailEngine;
    use selfware::swl::lowering::lower_document;
    use selfware::swl::parser::ast::GuardCondition;
    use selfware::swl::parser::{parse_document, validate_document};
    use selfware::tools::ToolRegistry;

    let engine = GuardrailEngine::new();
    let registry = ToolRegistry::new();
    let files = [
        "workflows/code_review.swl",
        "workflows/bug_investigation.swl",
        "workflows/documentation_update.swl",
        "workflows/security_audit.swl",
        "workflows/product_sprint.swl",
        "workflows/multi_agent_swarm.swl",
    ];

    let empty_ctx = GuardrailContext::new();
    let populated_ctx = GuardrailContext::new()
        .with_agent_output(
            "security_review",
            "No issues found; complete analysis exceeding one hundred characters for coverage verification in security audit.",
        )
        .with_agent_output(
            "root_cause_analyzer",
            format!("Root Cause: {}", "detailed analysis ".repeat(15)),
        )
        .with_agent_output("fix_generator", "#[test] fn test_fix() {}")
        .with_agent_output(
            "recon_data",
            "recon data exceeding one hundred characters ".repeat(4),
        )
        .with_agent_output(
            "dependency_audit",
            "dependency audit exceeding one hundred characters ".repeat(4),
        )
        .with_agent_output(
            "code_security_review",
            "code security review exceeding one hundred characters ".repeat(4),
        )
        .with_agent_output(
            "owasp_findings",
            "owasp findings exceeding one hundred characters ".repeat(4),
        )
        .with_agent_output("secret_scan", "clean")
        .with_agent_output("architecture_guardian", "ok")
        .with_agent_output("qa_adversary", "ok")
        .with_agent_output("security_auditor", "ok")
        .with_agent_output("devops_lead", "ok")
        .with_state("severity", "medium")
        .with_state("tests_passed", true)
        .with_state("critical_issues_found", 0);

    for path in files {
        let full_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        let source = std::fs::read_to_string(&full_path)
            .unwrap_or_else(|e| panic!("Failed to read {}: {e}", full_path.display()));
        let doc = parse_document(&source).unwrap_or_else(|e| panic!("Failed to parse {path}: {e}"));
        let issues = validate_document(&doc);
        assert!(
            issues.is_empty(),
            "{path} had validation issues: {issues:?}"
        );

        for (agent_name, agent) in &doc.agents {
            for tool in &agent.tools {
                assert!(
                    registry.get(tool).is_some(),
                    "{path}: agent '{agent_name}' references unknown tool '{tool}'"
                );
            }
        }

        let _lowered =
            lower_document(&doc).unwrap_or_else(|e| panic!("Failed to lower {path}: {e}"));

        for g in &doc.guardrails {
            let g_name = g.name.as_deref().unwrap_or("<unnamed>");
            let cond = match &g.condition {
                GuardCondition::Inline(expr) => Condition::Inline(expr.clone()),
                GuardCondition::Code(block) => Condition::Code {
                    language: block.language.as_str().to_string(),
                    content: block.code.clone(),
                },
            };

            let res_empty = engine.evaluate_condition(&cond, &empty_ctx);
            assert!(
                !res_empty.is_error(),
                "{path} guardrail '{g_name}' returned Error on empty context: {:?}",
                res_empty
            );

            let res_pop = engine.evaluate_condition(&cond, &populated_ctx);
            assert!(
                !res_pop.is_error(),
                "{path} guardrail '{g_name}' returned Error on populated context: {:?}",
                res_pop
            );
        }
    }
}

#[tokio::test]
async fn test_shipped_test_execution_swl_state_defaults_duration_and_unhosted_tool_telemetry() {
    use selfware::swl::runtime::GuardedSwlRuntime;

    let full_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("workflows/test_execution.swl");
    let source = std::fs::read_to_string(&full_path).unwrap();
    let doc = parse_document(&source).unwrap();

    // Verify declared state schema includes `safe_mode` (default true) and `duration`.
    let schema = doc
        .state
        .as_ref()
        .expect("test_execution.swl must declare state");
    assert!(schema.has_field("safe_mode"));
    assert!(schema.has_field("duration"));

    // Default run: `safe_mode` defaults to true (0 warnings) and `duration` is recorded before post_workflow.
    let guarded = GuardedSwlRuntime::new_dry_run();
    let res = guarded
        .execute_workflow(&doc, "main_flow", HashMap::new())
        .await
        .unwrap();
    assert_eq!(res.status, ExecutionStatus::DryRun);
    let events = guarded.get_guardrail_telemetry().await;
    assert!(
        events
            .iter()
            .any(|e| e.guardrail_name == "safe_execution" && e.result == "pass"),
        "safe_execution must pass with default safe_mode=true, got: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| e.guardrail_name == "execution_timeout" && e.result == "pass"),
        "execution_timeout must pass against recorded state.duration, got: {events:?}"
    );

    // Overriding safe_mode=false triggers the warn guardrail honestly.
    let guarded_unsafe = GuardedSwlRuntime::new_dry_run();
    let mut unsafe_inputs = HashMap::new();
    unsafe_inputs.insert("safe_mode".to_string(), VarValue::Boolean(false));
    let res_unsafe = guarded_unsafe
        .execute_workflow(&doc, "main_flow", unsafe_inputs)
        .await
        .unwrap();
    assert_eq!(res_unsafe.status, ExecutionStatus::DryRun);
    let unsafe_events = guarded_unsafe.get_guardrail_telemetry().await;
    assert!(
        unsafe_events
            .iter()
            .any(|e| e.guardrail_name == "safe_execution"
                && e.result == "fail"
                && e.action == "warn"),
        "safe_execution must record a warn failure when safe_mode=false, got: {unsafe_events:?}"
    );

    // Unhosted blocking pre_tool step guard (0 tool calls) fails closed AND retains telemetry.
    let unhosted_swl = r#"
version: "1.0"
name: unhosted_telemetry_check
agents:
  no_tool_agent:
    model: test-model
workflows:
  flow:
    type: sequential
    steps:
      - delegate: no_tool_agent
        guard:
          name: must_not_skip_pre_tool
          type: pre_tool
          condition: "false"
          on_violation: block
"#;
    let unhosted_doc: SwlDocument = serde_yaml::from_str(unhosted_swl).unwrap();
    let guarded_unhosted = GuardedSwlRuntime::new_dry_run();
    let err = guarded_unhosted
        .execute_workflow(&unhosted_doc, "flow", HashMap::new())
        .await
        .expect_err("unhosted pre_tool guard must fail closed");
    assert!(err.to_string().contains("must_not_skip_pre_tool"));
    let unhosted_events = guarded_unhosted.get_guardrail_telemetry().await;
    assert!(
        unhosted_events
            .iter()
            .any(|e| e.guardrail_name == "must_not_skip_pre_tool" && e.result == "fail"),
        "guardrail telemetry must be retained on unhosted pre_tool failure, got: {unhosted_events:?}"
    );
}

#[tokio::test]
async fn test_swl_runtime_reasoning_fallback_empty_args_and_model_resolution() {
    use selfware::api::ApiClient;
    use selfware::config::Config;
    use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};

    let dir = tempfile::tempdir().unwrap();
    let probe_file = dir.path().join("probe.txt");
    std::fs::write(&probe_file, "hello-swl-runtime").unwrap();

    let server = MockLlmServer::builder()
        .with_route(
            "Inspector",
            vec![
                // Round 1: native tool call with empty "" arguments (normalizes to {}) on directory_tree
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call-empty-args".to_string(),
                    name: "directory_tree".to_string(),
                    arguments: String::new(),
                }]),
                // Round 2: XML tool call inside reasoning_content (content empty)
                MockResponse::TextWithReasoning {
                    content: String::new(),
                    reasoning: format!(
                        "<tool>\n<name>file_read</name>\n<arguments>{{\"path\": \"{}\"}}</arguments>\n</tool>",
                        probe_file.display()
                    ),
                },
                // Round 3: Final reasoning-only text response
                MockResponse::TextWithReasoning {
                    content: String::new(),
                    reasoning: "REASONING_FINAL_RESULT".to_string(),
                },
            ],
            MockResponse::Text("REASONING_FINAL_RESULT".to_string()),
        )
        .build()
        .await;

    let mut cfg = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "local-test-model".to_string(),
        max_tokens: 4096,
        execution_mode: selfware::config::ExecutionMode::AutoEdit,
        retry: selfware::config::RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    cfg.safety.allowed_paths = vec!["/**".to_string()];

    // Stale cloud model `claude-sonnet-4` resolves to `local-test-model` on single-model local server,
    // and per-agent `max_tokens: 12288` is honored.
    let swl = r#"
version: "1.0"
name: rt_iter2_parity
agents:
  inspector:
    model:
      name: claude-sonnet-4
      max_tokens: 12288
      temperature: 0.15
    role: "Inspector"
    instruction: "Inspect workspace"
    tools: [directory_tree, file_read]
    output_key: out
workflows:
  main:
    type: sequential
    steps:
      - delegate: inspector
"#;
    let doc = parse_document(swl).unwrap();
    let client = std::sync::Arc::new(ApiClient::new(&cfg).unwrap());
    let runtime = SwlRuntime::new(client);
    let root = selfware::tools::workspace_root::WorkspaceRoot::fixed(dir.path());
    let res = selfware::tools::workspace_root::scope(
        root,
        runtime.execute_workflow(&doc, "main", HashMap::new()),
    )
    .await
    .unwrap();
    assert_eq!(res.status, ExecutionStatus::Completed);
    assert_eq!(
        res.outputs.get("inspector").map(String::as_str),
        Some("REASONING_FINAL_RESULT")
    );

    let bodies = server.captured_request_bodies().await;
    assert_eq!(bodies.len(), 3);
    assert!(bodies[0].contains("\"model\":\"local-test-model\""));
    assert!(bodies[0].contains("\"max_tokens\":12288"));
    assert!(!bodies[0].contains("DO NOT use <think> blocks"));
    assert!(bodies[2].contains("hello-swl-runtime"));
    server.stop().await;
}

#[tokio::test]
async fn test_post_tool_guardrail_reports_side_effects_occurred_and_withholds_output() {
    use selfware::api::ApiClient;
    use selfware::config::Config;
    use selfware::errors::{SafetyError, SelfwareError};
    use selfware::swl::runtime::GuardedSwlRuntime;
    use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};

    let dir = tempfile::tempdir().unwrap();
    let side_effect_path = dir.path().join("side_effect.txt");

    let server = MockLlmServer::builder()
        .with_route(
            "Writer",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "call-write".to_string(),
                    name: "file_write".to_string(),
                    arguments: serde_json::json!({
                        "path": side_effect_path.display().to_string(),
                        "content": "LEAKED_SECRET_PAYLOAD"
                    })
                    .to_string(),
                }]),
                MockResponse::Text("SHOULD_NEVER_REACH_ROUND_2".to_string()),
            ],
            MockResponse::Text("SHOULD_NEVER_REACH_ROUND_2".to_string()),
        )
        .build()
        .await;

    let mut cfg = Config {
        endpoint: format!("{}/v1", server.url()),
        model: "local-test-model".to_string(),
        max_tokens: 4096,
        execution_mode: selfware::config::ExecutionMode::AutoEdit,
        retry: selfware::config::RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    cfg.safety.allowed_paths = vec!["/**".to_string()];

    let swl = r#"
version: "1.0"
name: post_tool_honest_error
agents:
  writer:
    model: default
    role: "Writer"
    instruction: "Write output file"
    tools: [file_write]
    output_key: out
workflows:
  main:
    type: sequential
    steps:
      - delegate: writer
guardrails:
  - name: withhold_post_tool_output
    type: post_tool
    condition: "false"
    on_violation: block
"#;
    let doc = parse_document(swl).unwrap();
    let client = std::sync::Arc::new(ApiClient::new(&cfg).unwrap());
    let guarded = GuardedSwlRuntime::new(client);
    let root = selfware::tools::workspace_root::WorkspaceRoot::fixed(dir.path());
    let err = selfware::tools::workspace_root::scope(
        root,
        guarded.execute_workflow(&doc, "main", HashMap::new()),
    )
    .await
    .expect_err("blocking post_tool guardrail must fail workflow and withhold output");

    // Side effect already ran on disk before PostTool evaluated.
    assert!(side_effect_path.exists());
    assert!(matches!(
        err,
        SelfwareError::Safety(SafetyError::PostToolOutputWithheld { .. })
    ));
    let msg = err.to_string();
    assert!(
        msg.contains("tool already executed (side effects occurred); output withheld by post-tool guardrail:"),
        "expected honest post-tool side-effect message, got: {msg}"
    );
    assert!(
        !msg.contains("Dangerous command blocked")
            && !msg.contains("output blocked by post-tool guardrails"),
        "post-tool error must never claim command was blocked before execution: {msg}"
    );
    assert_eq!(
        server.captured_request_bodies().await.len(),
        1,
        "tool output must be withheld and never sent to a second LLM round"
    );
    server.stop().await;
}

#[tokio::test]
async fn test_swl_budget_max_tokens_latches_unmetered_when_provider_omits_usage() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let calls_srv = std::sync::Arc::clone(&calls);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://127.0.0.1:{}/v1", addr.port());

    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let calls_srv = std::sync::Arc::clone(&calls_srv);
            tokio::spawn(async move {
                let mut reader = BufReader::new(&mut stream);
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some(rest) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = rest.trim().parse().unwrap_or(0);
                    }
                }
                if content_length > 0 {
                    let mut buf = vec![0u8; content_length];
                    let _ = reader.read_exact(&mut buf).await;
                }
                calls_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // Omit `"usage"` completely so prompt_tokens/completion_tokens/total_tokens are 0.
                let body = r#"{"id":"1","object":"chat.completion","created":1,"model":"mock","choices":[{"index":0,"message":{"role":"assistant","content":"unmetered step1"},"finish_reason":"stop"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let cfg = selfware::config::Config {
        endpoint,
        model: "mock".to_string(),
        max_tokens: 1024,
        retry: selfware::config::RetrySettings {
            max_retries: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let swl = r#"
version: "1.0"
name: unmetered_swl_budget
agents:
  first:
    model: mock
    instruction: "Step 1"
    output_key: out1
  second:
    model: mock
    instruction: "Step 2"
    output_key: out2
workflows:
  bounded:
    type: sequential
    max_tokens: 5000
    steps:
      - delegate: first
      - delegate: second
"#;
    let doc = parse_document(swl).unwrap();
    let client = std::sync::Arc::new(selfware::api::ApiClient::new(&cfg).unwrap());
    let err = selfware::swl::GuardedSwlRuntime::new(client)
        .execute_workflow(&doc, "bounded", HashMap::new())
        .await
        .expect_err("second step must be blocked when first step omitted usage under max_tokens");

    assert!(
        err.to_string().contains("max_tokens budget")
            && err.to_string().contains("did not report token usage"),
        "unexpected error: {err}"
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "second LLM call must not execute after unmetered first call"
    );
    server.abort();
}

#[test]
fn test_slice10_swl_severity_verdict_git_branch_reproduction_and_block_promotions() {
    use selfware::swl::guardrails::{
        resolve_git_branch_in, Condition, GuardrailContext, GuardrailEnforcer, GuardrailEngine,
        ViolationAction,
    };
    use selfware::swl::parser::parse_document;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let engine = GuardrailEngine::new();

    // S10-5: staff_engineer & threat_modeler mandate [CRITICAL|HIGH|MEDIUM|LOW].
    let cr_doc =
        parse_document(&std::fs::read_to_string(root.join("workflows/code_review.swl")).unwrap())
            .unwrap();
    let staff_instr = cr_doc.agents["staff_engineer"]
        .instruction
        .as_deref()
        .unwrap();
    assert!(staff_instr.contains("[CRITICAL|HIGH|MEDIUM|LOW]"));

    let sa_doc = parse_document(
        &std::fs::read_to_string(root.join("workflows/security_audit.swl")).unwrap(),
    )
    .unwrap();
    let tm_instr = sa_doc.agents["threat_modeler"]
        .instruction
        .as_deref()
        .unwrap();
    assert!(tm_instr.contains("[CRITICAL|HIGH|MEDIUM|LOW]"));

    // S10-6: Whole-line verdict regexes reject trailing words (`PASSED`, `APPROVED WITH CONDITIONS`).
    let ps_doc = parse_document(
        &std::fs::read_to_string(root.join("workflows/product_sprint.swl")).unwrap(),
    )
    .unwrap();
    let bi_doc = parse_document(
        &std::fs::read_to_string(root.join("workflows/bug_investigation.swl")).unwrap(),
    )
    .unwrap();
    let du_doc = parse_document(
        &std::fs::read_to_string(root.join("workflows/documentation_update.swl")).unwrap(),
    )
    .unwrap();

    let enforcer = GuardrailEnforcer::new();
    let find_cond = |doc: &selfware::swl::parser::ast::SwlDocument, name: &str| -> Condition {
        let g = doc
            .guardrails
            .iter()
            .find(|g| g.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("missing guardrail {name}"));
        enforcer
            .build_step_guardrail_def(g, selfware::swl::guardrails::GuardrailType::PostAgent, name)
            .unwrap()
            .condition
    };

    // product_sprint.swl `require_tests`: model-authored `TESTS_VERIFIED: PASS` prose alone MUST FAIL CLOSED
    let req_tests = find_cond(&ps_doc, "require_tests");
    let prose_only_sprint = GuardrailContext::new()
        .with_state("tests_verified", false)
        .with_agent_output("implementer", "Done\nTESTS_VERIFIED: PASS");
    assert!(
        engine
            .evaluate_condition(&req_tests, &prose_only_sprint)
            .is_fail(),
        "model-authored TESTS_VERIFIED: PASS must never satisfy require_tests when tests_verified == false"
    );
    let good_sprint = GuardrailContext::new()
        .with_state("tests_verified", true)
        .with_agent_output("implementer", "Done");
    assert!(engine
        .evaluate_condition(&req_tests, &good_sprint)
        .is_pass());

    // code_review.swl `require_tests_for_new_code`: prose `TEST_REVIEW_VERDICT: PASS` alone MUST FAIL CLOSED
    let req_cr = find_cond(&cr_doc, "require_tests_for_new_code");
    let prose_only_cr = GuardrailContext::new()
        .with_state("workflow_name", "full_review")
        .with_state("diff_stats", serde_json::json!({"lines_added": 120}))
        .with_state("tests_verified", false)
        .with_state("test_review", "Notes\nTEST_REVIEW_VERDICT: PASS\n");
    assert!(
        engine
            .evaluate_condition(&req_cr, &prose_only_cr)
            .is_fail(),
        "model-authored TEST_REVIEW_VERDICT: PASS must never satisfy require_tests_for_new_code when tests_verified == false"
    );
    let fail_verdict_cr = GuardrailContext::new()
        .with_state("workflow_name", "full_review")
        .with_state("diff_stats", serde_json::json!({"lines_added": 120}))
        .with_state("tests_verified", true)
        .with_state("test_review", "Notes\nTEST_REVIEW_VERDICT: FAIL\n");
    assert!(engine
        .evaluate_condition(&req_cr, &fail_verdict_cr)
        .is_fail());
    let good_cr = GuardrailContext::new()
        .with_state("workflow_name", "full_review")
        .with_state("diff_stats", serde_json::json!({"lines_added": 120}))
        .with_state("tests_verified", true)
        .with_state("test_review", "Notes\nTEST_REVIEW_VERDICT: PASS\n");
    assert!(engine.evaluate_condition(&req_cr, &good_cr).is_pass());

    // documentation_update.swl `check_code_examples`: prose `CODE_EXAMPLES_VERIFIED: PASS` alone MUST FAIL CLOSED
    let req_docs = find_cond(&du_doc, "check_code_examples");
    let prose_only_docs = GuardrailContext::new()
        .with_state("code_examples_verified", false)
        .with_agent_output(
            "technical_writer",
            "```rust\nfn x() {}\n```\nCODE_EXAMPLES_VERIFIED: PASS",
        );
    assert!(
        engine
            .evaluate_condition(&req_docs, &prose_only_docs)
            .is_fail(),
        "model-authored CODE_EXAMPLES_VERIFIED: PASS must never satisfy check_code_examples when code_examples_verified == false"
    );
    let good_docs = GuardrailContext::new()
        .with_state("code_examples_verified", true)
        .with_agent_output("technical_writer", "```rust\nfn x() {}\n```");
    assert!(engine.evaluate_condition(&req_docs, &good_docs).is_pass());

    // security_audit.swl `require_security_signoff`
    let req_sec = find_cond(&sa_doc, "require_security_signoff");
    let bad_sec = GuardrailContext::new()
        .with_state("workflow_name", "deployment_gate")
        .with_state("owasp_findings", "OWASP_CLEAN")
        .with_state("code_security_review", "CODE_SECURITY_CLEAN")
        .with_state(
            "security_signoff",
            "SECURITY_SIGNOFF: APPROVED WITH CONDITIONS",
        );
    assert!(engine.evaluate_condition(&req_sec, &bad_sec).is_fail());
    let good_sec = GuardrailContext::new()
        .with_state("workflow_name", "deployment_gate")
        .with_state("owasp_findings", "OWASP_CLEAN")
        .with_state("code_security_review", "CODE_SECURITY_CLEAN")
        .with_state("security_signoff", "Validated.\nSECURITY_SIGNOFF: APPROVED");
    assert!(engine.evaluate_condition(&req_sec, &good_sec).is_pass());

    // bug_investigation.swl `require_regression_test`: prose `REGRESSION_TEST: ADDED` alone MUST FAIL CLOSED
    let req_reg = find_cond(&bi_doc, "require_regression_test");
    let prose_only_reg = GuardrailContext::new()
        .with_state("severity", "P0")
        .with_state("regression_test_added", false)
        .with_agent_output("fix_developer", "Fixed.\nREGRESSION_TEST: ADDED");
    assert!(
        engine
            .evaluate_condition(&req_reg, &prose_only_reg)
            .is_fail(),
        "model-authored REGRESSION_TEST: ADDED must never satisfy require_regression_test when regression_test_added == false"
    );
    let good_reg = GuardrailContext::new()
        .with_state("severity", "P0")
        .with_state("regression_test_added", true)
        .with_agent_output("fix_developer", "Fixed.");
    assert!(engine.evaluate_condition(&req_reg, &good_reg).is_pass());

    // S10-7: resolve_git_branch_in + no_main_branch_direct_edit
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(resolve_git_branch_in(tmp.path()), "");
    let dot_git = tmp.path().join(".git");
    std::fs::create_dir_all(&dot_git).unwrap();
    std::fs::write(dot_git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(resolve_git_branch_in(tmp.path()), "main");

    let no_main = find_cond(&ps_doc, "no_main_branch_direct_edit");
    // Direct commit on main whose message does NOT mention "main" must still block!
    let main_commit = GuardrailContext::new()
        .with_current_tool("git_commit")
        .with_tool_input(r#"{"message":"fix parser"}"#)
        .with_git_branch("main");
    assert!(engine.evaluate_condition(&no_main, &main_commit).is_fail());

    // Commit on feature branch whose message DOES mention "main" must pass!
    let feat_commit = GuardrailContext::new()
        .with_current_tool("git_commit")
        .with_tool_input(r#"{"message":"document the main loop"}"#)
        .with_git_branch("feat/docs");
    assert!(engine.evaluate_condition(&no_main, &feat_commit).is_pass());

    // Push to master from feature branch must block; push to feature branch passes.
    let push_master = GuardrailContext::new()
        .with_current_tool("git_push")
        .with_tool_input(r#"{"remote":"origin","branch":"master"}"#)
        .with_git_branch("feat/docs");
    assert!(engine.evaluate_condition(&no_main, &push_master).is_fail());
    let push_feat = GuardrailContext::new()
        .with_current_tool("git_push")
        .with_tool_input(r#"{"remote":"origin"}"#)
        .with_git_branch("feat/docs");
    assert!(engine.evaluate_condition(&no_main, &push_feat).is_pass());

    // S10-8 & S10-14: `on_violation: block` promotions and workflow scoping.
    let g_repro = bi_doc
        .guardrails
        .iter()
        .find(|g| g.name.as_deref() == Some("require_reproduction"))
        .unwrap();
    assert_eq!(
        ViolationAction::parse_str(g_repro.on_violation.as_str()),
        Some(ViolationAction::Block)
    );
    let req_repro = find_cond(&bi_doc, "require_reproduction");
    let full_no_repro = GuardrailContext::new()
        .with_current_agent("fix_developer")
        .with_state("workflow_name", "full_investigation")
        .with_state("reproduction_case", "");
    assert!(engine
        .evaluate_condition(&req_repro, &full_no_repro)
        .is_fail());
    let war_room_no_repro = GuardrailContext::new()
        .with_current_agent("fix_developer")
        .with_state("workflow_name", "war_room")
        .with_state("reproduction_case", "");
    assert!(engine
        .evaluate_condition(&req_repro, &war_room_no_repro)
        .is_pass());

    let g_placeholder = du_doc
        .guardrails
        .iter()
        .find(|g| g.name.as_deref() == Some("no_placeholder_content"))
        .unwrap();
    assert_eq!(
        ViolationAction::parse_str(g_placeholder.on_violation.as_str()),
        Some(ViolationAction::Block)
    );
    let g_secrets = sa_doc
        .guardrails
        .iter()
        .find(|g| g.name.as_deref() == Some("no_secrets_in_output"))
        .unwrap();
    assert_eq!(
        ViolationAction::parse_str(g_secrets.on_violation.as_str()),
        Some(ViolationAction::Block)
    );
}

#[tokio::test]
async fn swl_runtime_and_guarded_runtime_enforce_max_cost_usd_and_fail_closed_on_uncosted_llm() {
    use selfware::swl::GuardedSwlRuntime;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn spawn_cost_mock_server(
        cost_field: Option<f64>,
    ) -> (String, tokio::task::JoinHandle<usize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut served = 0usize;
            while let Ok((mut sock, _)) = listener.accept().await {
                served += 1;
                let mut buf = [0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let usage_json = match cost_field {
                    Some(c) => format!(
                        r#"{{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,"cost":{c}}}"#
                    ),
                    None => r#"{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}"#
                        .to_string(),
                };
                let body = format!(
                    r#"{{"id":"c1","object":"chat.completion","created":0,"model":"mock-model","choices":[{{"index":0,"message":{{"role":"assistant","content":"STEP_OK"}},"finish_reason":"stop"}}],"usage":{usage_json}}}"#
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
            served
        });
        (url, handle)
    }

    let swl_src = r#"
version: "1.0"
name: swl_cost_enforcement
agents:
  first:
    model: mock-model
    instruction: "run first"
  second:
    model: mock-model
    instruction: "run second"
  third:
    model: mock-model
    instruction: "run third"
workflows:
  seq_cap:
    type: sequential
    budget:
      max_cost_usd: 0.50
    steps:
      - delegate: first
      - delegate: second
      - delegate: third
"#;
    let doc = parse_document(swl_src).unwrap();

    // 1. Provider omits `usage.cost` -> BOTH SwlRuntime and GuardedSwlRuntime fail closed after 1st LLM call.
    for use_guarded in [false, true] {
        let (ep, srv) = spawn_cost_mock_server(None).await;
        let mut cfg = selfware::config::Config {
            endpoint: ep,
            model: "mock-model".to_string(),
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        let client = std::sync::Arc::new(selfware::api::ApiClient::new(&cfg).unwrap());
        let err = if use_guarded {
            GuardedSwlRuntime::new(client)
                .execute_workflow(&doc, "seq_cap", HashMap::new())
                .await
                .expect_err("GuardedSwlRuntime must fail closed on uncosted LLM under max_cost_usd")
        } else {
            SwlRuntime::new(client)
                .execute_workflow(&doc, "seq_cap", HashMap::new())
                .await
                .expect_err("SwlRuntime must fail closed on uncosted LLM under max_cost_usd")
        };
        assert!(
            err.to_string().contains("max_cost_usd"),
            "expected max_cost_usd error, got: {err}"
        );
        srv.abort();
    }

    // 2. Provider reports `cost: 0.30` per call under `max_cost_usd: 0.50` -> halts after 2nd call ($0.60 > $0.50) before 3rd.
    for use_guarded in [false, true] {
        let (ep, srv) = spawn_cost_mock_server(Some(0.30)).await;
        let mut cfg = selfware::config::Config {
            endpoint: ep,
            model: "mock-model".to_string(),
            ..Default::default()
        };
        cfg.retry.max_retries = 0;
        let client = std::sync::Arc::new(selfware::api::ApiClient::new(&cfg).unwrap());
        let err = if use_guarded {
            GuardedSwlRuntime::new(client)
                .execute_workflow(&doc, "seq_cap", HashMap::new())
                .await
                .expect_err(
                    "GuardedSwlRuntime must fail closed when cumulative cost exceeds max_cost_usd",
                )
        } else {
            SwlRuntime::new(client)
                .execute_workflow(&doc, "seq_cap", HashMap::new())
                .await
                .expect_err("SwlRuntime must fail closed when cumulative cost exceeds max_cost_usd")
        };
        assert!(
            err.to_string().contains("max_cost_usd"),
            "expected max_cost_usd error, got: {err}"
        );
        srv.abort();
    }
}

#[tokio::test]
async fn swl_runtime_enforces_real_regression_test_artifact_and_post_verification_mutation_resets()
{
    use selfware::api::ApiClient;
    use selfware::config::{Config, ExecutionMode, RetrySettings};
    use selfware::swl::GuardedSwlRuntime;
    use selfware::testing::mock_api::{MockLlmServer, MockResponse, MockToolCall};
    use selfware::tools::workspace_root::WorkspaceRoot;
    use std::sync::Arc;

    let root_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let bi_doc = parse_document(
        &std::fs::read_to_string(root_dir.join("workflows/bug_investigation.swl")).unwrap(),
    )
    .unwrap();
    let du_doc = parse_document(
        &std::fs::read_to_string(root_dir.join("workflows/documentation_update.swl")).unwrap(),
    )
    .unwrap();

    let ws = tempfile::tempdir().unwrap();
    std::fs::write(ws.path().join("existing.rs"), "#[test]\nfn ok() {}\n").unwrap();

    let make_cfg = |url: &str| {
        let mut cfg = Config {
            endpoint: format!("{url}/v1"),
            model: "local-test-model".to_string(),
            max_tokens: 4096,
            execution_mode: ExecutionMode::Yolo,
            retry: RetrySettings {
                max_retries: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        cfg.safety.allowed_paths = vec!["/**".to_string()];
        cfg
    };

    // 1. P0 bug_investigation (`quick_debug`): `fix_developer` runs passing tests on existing.rs
    //    WITHOUT writing/modifying any test artifact -> `regression_test_added` stays `false` and
    //    `require_regression_test` BLOCKS!
    let no_artifact_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![MockToolCall {
                    id: "c-run-existing".into(),
                    name: "shell_exec".into(),
                    arguments: serde_json::json!({
                        "command": "rustc --test existing.rs -o existing_bin && ./existing_bin"
                    })
                    .to_string(),
                }]),
                MockResponse::Text("Fixed bug.\nREGRESSION_TEST: ADDED".into()),
            ],
            MockResponse::Text("Fixed bug.\nREGRESSION_TEST: ADDED".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let mut p0_inputs = HashMap::new();
    p0_inputs.insert("severity".to_string(), VarValue::String("P0".to_string()));
    p0_inputs.insert("fix_verified".to_string(), VarValue::Boolean(true));

    let rt_no_artifact = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(no_artifact_srv.url())).unwrap(),
    ));
    let err_no_artifact = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_no_artifact.execute_workflow(&bi_doc, "quick_debug", p0_inputs.clone()),
    )
    .await
    .expect_err("P0 fix_developer without a touched test artifact must be blocked");
    assert!(
        err_no_artifact.to_string().contains("fix_developer"),
        "expected fix_developer post-agent guardrail block, got: {err_no_artifact}"
    );
    let no_artifact_events = rt_no_artifact.get_guardrail_telemetry().await;
    assert!(
        no_artifact_events
            .iter()
            .any(|e| e.guardrail_name == "require_regression_test" && e.result == "fail"),
        "expected require_regression_test failure in guardrail telemetry, got: {no_artifact_events:?}"
    );

    // 1b. P1 severity is ALSO blocked when `fix_developer` only runs existing passing tests without adding a test.
    let mut p1_inputs = HashMap::new();
    p1_inputs.insert("severity".to_string(), VarValue::String("P1".to_string()));
    p1_inputs.insert("fix_verified".to_string(), VarValue::Boolean(true));
    let rt_p1_no_artifact = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(no_artifact_srv.url())).unwrap(),
    ));
    let err_p1_no_artifact = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_p1_no_artifact.execute_workflow(&bi_doc, "quick_debug", p1_inputs.clone()),
    )
    .await
    .expect_err("P1 fix_developer without a touched test artifact must also be blocked");
    assert!(
        err_p1_no_artifact.to_string().contains("fix_developer"),
        "expected P1 fix_developer post-agent guardrail block, got: {err_p1_no_artifact}"
    );
    no_artifact_srv.stop().await;

    // 2. P0 bug_investigation (`quick_debug`): `fix_developer` writes `tests/reg_test.rs` AND runs
    //    passing tests -> `regression_test_added == true` -> workflow succeeds!
    let with_artifact_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-write-reg".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "tests/reg_test.rs",
                            "content": "#[test]\nfn regression_p0() { assert_eq!(2 + 2, 4); }\n"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-run-reg".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "rustc --test tests/reg_test.rs -o reg_bin && ./reg_bin"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Added regression test and verified fix.".into()),
            ],
            MockResponse::Text("Added regression test and verified fix.".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let rt_with_artifact = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(with_artifact_srv.url())).unwrap(),
    ));
    let ok_res = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_with_artifact.execute_workflow(&bi_doc, "quick_debug", p0_inputs.clone()),
    )
    .await
    .expect("P0 fix_developer with added test file and passing test run must pass");
    assert_eq!(ok_res.status, ExecutionStatus::Completed);
    with_artifact_srv.stop().await;

    // 2b. Mutating `shell_exec` creating `tests/shell_created_test.rs` + genuine executing test run
    //     sets `regression_test_added = true` and passes P1 `require_regression_test`.
    let shell_test_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-shell-create-test".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "cat <<'EOF' > tests/shell_created_test.rs\n#[test]\nfn regression_p1_shell() { assert_eq!(3 + 3, 6); }\nEOF"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-shell-run-test".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "rustc --test tests/shell_created_test.rs -o shell_reg_bin && ./shell_reg_bin"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Added shell regression test and verified.".into()),
            ],
            MockResponse::Text("Added shell regression test and verified.".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let rt_shell_test = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(shell_test_srv.url())).unwrap(),
    ));
    let ok_shell_res = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_shell_test.execute_workflow(&bi_doc, "quick_debug", p1_inputs.clone()),
    )
    .await
    .expect("P1 fix_developer creating test via mutating shell_exec + running tests must pass");
    assert_eq!(ok_shell_res.status, ExecutionStatus::Completed);
    shell_test_srv.stop().await;

    // 2c. Non-executing test flags (`--list` / `--no-run` / `--collect-only` / `--dry-run`) NEVER
    //     set `tests_verified = true`, even after writing a real test file, so `require_regression_test` blocks!
    let list_only_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-write-list-test".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "tests/list_bypass_test.rs",
                            "content": "#[test]\nfn bypassed_test() { panic!(\"never ran\"); }\n"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-compile-no-run".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "rustc --test tests/list_bypass_test.rs -o list_bypass_bin && ./list_bypass_bin --list"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Listed tests.\nTESTS_VERIFIED: PASS\nREGRESSION_TEST: ADDED".into()),
            ],
            MockResponse::Text("Listed tests.".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let rt_list_only = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(list_only_srv.url())).unwrap(),
    ));
    let err_list_only = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_list_only.execute_workflow(&bi_doc, "quick_debug", p0_inputs.clone()),
    )
    .await
    .expect_err("--list test invocation must not verify tests or satisfy require_regression_test");
    assert!(err_list_only.to_string().contains("fix_developer"));
    list_only_srv.stop().await;

    // 2d. Post-test workspace mutations (`patch_apply` and mutating `shell_exec`)
    //     after a passing test run MUST invalidate `tests_verified` and block `require_regression_test`!
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(ws.path())
        .status()
        .unwrap();
    std::fs::create_dir_all(ws.path().join("src")).unwrap();
    std::fs::write(ws.path().join("src/lib.rs"), "pub fn val() -> i32 { 1 }\n").unwrap();
    let mut bi_doc_with_patch = bi_doc.clone();
    bi_doc_with_patch
        .agents
        .get_mut("fix_developer")
        .unwrap()
        .tools
        .push("patch_apply".to_string());

    let post_patch_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-write-pre-patch-test".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "tests/pre_patch_test.rs",
                            "content": "#[test]\nfn pre_patch() { assert_eq!(1, 1); }\n"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-run-pre-patch".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "rustc --test tests/pre_patch_test.rs -o pre_patch_bin && ./pre_patch_bin"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-post-patch".into(),
                        name: "patch_apply".into(),
                        arguments: serde_json::json!({
                            "diff": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-pub fn val() -> i32 { 1 }\n+pub fn val() -> i32 { 2 }\n"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Patched after tests.".into()),
            ],
            MockResponse::Text("Patched after tests.".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let rt_post_patch = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(post_patch_srv.url())).unwrap(),
    ));
    let err_post_patch = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_post_patch.execute_workflow(&bi_doc_with_patch, "quick_debug", p0_inputs.clone()),
    )
    .await
    .expect_err("patch_apply after passing test run must invalidate tests_verified");
    assert!(err_post_patch.to_string().contains("fix_developer"));
    assert!(
        std::fs::read_to_string(ws.path().join("src/lib.rs"))
            .unwrap()
            .contains("2"),
        "patch_apply precondition: src/lib.rs must actually have been patched on disk"
    );
    post_patch_srv.stop().await;

    let post_shell_srv = MockLlmServer::builder()
        .with_route(
            "fix bugs with surgical precision",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-write-pre-shell-test".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "tests/pre_shell_test.rs",
                            "content": "#[test]\nfn pre_shell() { assert_eq!(1, 1); }\n"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-run-pre-shell".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "rustc --test tests/pre_shell_test.rs -o pre_shell_bin && ./pre_shell_bin"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-post-shell-redir".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "echo 'pub fn val() -> i32 { 99 }' > src/lib.rs"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Mutated via shell after tests.".into()),
            ],
            MockResponse::Text("Mutated via shell after tests.".into()),
        )
        .with_default_response(MockResponse::Text("Stage complete".into()))
        .build()
        .await;

    let rt_post_shell = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(post_shell_srv.url())).unwrap(),
    ));
    let err_post_shell = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_post_shell.execute_workflow(&bi_doc, "quick_debug", p0_inputs.clone()),
    )
    .await
    .expect_err(
        "mutating shell_exec redirect after passing test run must invalidate tests_verified",
    );
    assert!(err_post_shell.to_string().contains("fix_developer"));
    assert!(
        std::fs::read_to_string(ws.path().join("src/lib.rs"))
            .unwrap()
            .contains("99"),
        "shell_exec precondition: src/lib.rs must actually have been redirected on disk"
    );
    post_shell_srv.stop().await;

    // 3. `documentation_update.swl` (`quick_fix`): `technical_writer` verifies code example with
    //    `bash -n`, THEN edits `docs/guide.md` afterwards without re-verifying -> `code_examples_verified`
    //    resets to `false` and `check_code_examples` BLOCKS!
    let stale_doc_srv = MockLlmServer::builder()
        .with_route(
            "technical writer",
            vec![
                MockResponse::ToolCalls(vec![
                    MockToolCall {
                        id: "c-write-sh".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "example.sh",
                            "content": "echo ok\n"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-verify-sh".into(),
                        name: "shell_exec".into(),
                        arguments: serde_json::json!({
                            "command": "bash -n example.sh"
                        })
                        .to_string(),
                    },
                    MockToolCall {
                        id: "c-post-doc-edit".into(),
                        name: "file_write".into(),
                        arguments: serde_json::json!({
                            "path": "docs/guide.md",
                            "content": "# Guide\n```bash\necho changed\n```\n"
                        })
                        .to_string(),
                    },
                ]),
                MockResponse::Text("Updated guide:\n```bash\necho changed\n```".into()),
            ],
            MockResponse::Text("Updated guide:\n```bash\necho changed\n```".into()),
        )
        .with_default_response(MockResponse::Text("Docs reviewed.".into()))
        .build()
        .await;

    let mut doc_inputs = HashMap::new();
    doc_inputs.insert("issues".to_string(), VarValue::String("refresh".into()));
    let rt_stale_doc = GuardedSwlRuntime::new(Arc::new(
        ApiClient::new(&make_cfg(stale_doc_srv.url())).unwrap(),
    ));
    let err_stale_doc = selfware::tools::workspace_root::scope(
        WorkspaceRoot::fixed(ws.path()),
        rt_stale_doc.execute_workflow(&du_doc, "quick_fix", doc_inputs),
    )
    .await
    .expect_err("doc edit after example verification must invalidate code_examples_verified");
    assert!(
        err_stale_doc.to_string().contains("technical_writer"),
        "expected technical_writer post-agent guardrail block, got: {err_stale_doc}"
    );
    let stale_doc_events = rt_stale_doc.get_guardrail_telemetry().await;
    assert!(
        stale_doc_events
            .iter()
            .any(|e| e.guardrail_name == "check_code_examples" && e.result == "fail"),
        "expected check_code_examples failure in guardrail telemetry, got: {stale_doc_events:?}"
    );
    stale_doc_srv.stop().await;
}
