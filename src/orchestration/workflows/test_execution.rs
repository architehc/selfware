use super::*;
use std::path::PathBuf;

#[test]
fn test_workflow_executor_creation() {
    let executor = WorkflowExecutor::new();
    assert!(executor.list().is_empty());
}

#[test]
fn test_workflow_executor_register() {
    let mut executor = WorkflowExecutor::new();
    executor.register(WorkflowTemplates::tdd());

    assert!(executor.get("tdd").is_some());
    assert_eq!(executor.list().len(), 1);
}

#[test]
fn test_workflow_executor_list_by_category() {
    let mut executor = WorkflowExecutor::new();
    executor.register(WorkflowTemplates::tdd());
    executor.register(WorkflowTemplates::debug());
    executor.register(WorkflowTemplates::review());

    let dev_workflows = executor.list_by_category("development");
    assert_eq!(dev_workflows.len(), 1);

    let debug_workflows = executor.list_by_category("debugging");
    assert_eq!(debug_workflows.len(), 1);
}

#[tokio::test]
async fn test_workflow_execution_missing_input() {
    let mut executor = WorkflowExecutor::new();
    executor.register(WorkflowTemplates::tdd());

    let result = executor
        .execute("tdd", HashMap::new(), PathBuf::from("/tmp"))
        .await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_workflow_execution_with_inputs() {
    let mut executor = WorkflowExecutor::new();
    executor.register(WorkflowTemplates::tdd());

    let mut inputs = HashMap::new();
    inputs.insert(
        "feature".to_string(),
        VarValue::String("test feature".into()),
    );

    let result = executor
        .execute("tdd", inputs, PathBuf::from("/tmp"))
        .await
        .unwrap();

    // Workflow should run (may not complete successfully due to simulated execution)
    assert!(!result.step_results.is_empty());
}

#[test]
fn test_workflow_step_required_default() {
    // This tests the default_true function
    let step = WorkflowStep {
        id: "test".to_string(),
        name: "Test".to_string(),
        description: "".to_string(),
        step_type: StepType::Log {
            message: "test".to_string(),
            level: LogLevel::Info,
        },
        required: default_true(),
        retry: RetryConfig::default(),
        timeout_secs: None,
        depends_on: vec![],
    };

    assert!(step.required);
}

#[tokio::test]
async fn test_set_var_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::SetVar {
        name: "result".to_string(),
        value: "hello".to_string(),
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
    assert_eq!(
        ctx.get_var("result").and_then(|v| v.as_string()),
        Some("hello".to_string())
    );
}

#[tokio::test]
async fn test_shell_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Shell {
        command: "echo hello".to_string(),
        working_dir: Some("/tmp".to_string()),
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
    assert!(!ctx.logs.is_empty());
}

#[tokio::test]
async fn test_input_step_with_default() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Input {
        prompt: "Enter name".to_string(),
        variable: "name".to_string(),
        default: Some("default_name".to_string()),
    };

    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    assert_eq!(result.as_string(), Some("default_name".to_string()));
}

#[tokio::test]
async fn test_input_step_without_default() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Input {
        prompt: "Enter name".to_string(),
        variable: "name".to_string(),
        default: None,
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err()); // No default and not interactive
}

#[test]
fn test_executor_default() {
    let executor = WorkflowExecutor::default();
    assert!(executor.list().is_empty());
}

#[test]
fn test_executor_load_invalid_yaml() {
    let mut executor = WorkflowExecutor::new();
    let result = executor.load_yaml("invalid yaml: [[[");
    assert!(result.is_err());
}

#[tokio::test]
async fn test_tool_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("file", "test.rs");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Tool {
        name: "file_read".into(),
        args: HashMap::from([("path".into(), "${file}".into())]),
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_llm_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Llm {
        prompt: "Explain this code".into(),
        context: vec!["file1.rs".into(), "file2.rs".into()],
        tools: vec![],
        max_tokens: None,
        temperature: None,
        system_prompt: None,
        model: None,
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_loop_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Loop {
        variable: "item".into(),
        items: "a, b, c".into(),
        do_steps: vec!["process".into()],
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_pause_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new_dry_run();

    let step_type = StepType::Pause {
        message: "Press enter to continue".into(),
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_sub_workflow_step() {
    let mut ctx = WorkflowContext::new("/tmp");
    let mut executor = WorkflowExecutor::new_dry_run();
    executor
        .load_yaml(
            r#"
name: sub_wf
description: Benign registered sub-workflow
steps:
  - id: log_param
    name: Log param
    type: log
    message: "param=${param}"
"#,
        )
        .unwrap();

    let step_type = StepType::SubWorkflow {
        workflow_name: "sub_wf".into(),
        inputs: HashMap::from([("param".into(), "value".into())]),
    };

    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_loop_executes_nested_steps() {
    let yaml = r#"
name: test_loop
description: Test loop execution
steps:
  - id: loop
    name: Iterate items
    type: loop
    for: item
    in: "a, b, c"
    do:
      - log_item
  - id: log_item
    name: Log item
    type: log
    message: "Processing: ${item}"
"#;

    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("test_loop", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    // Loop should have completed
    assert_eq!(result.step_results["loop"].status, StepStatus::Completed);
    // Check that items were iterated (logged)
    let loop_logs: Vec<_> = result
        .logs
        .iter()
        .filter(|l| l.message.contains("Loop"))
        .collect();
    assert!(!loop_logs.is_empty());
}

#[tokio::test]
async fn test_sub_workflow_execution() {
    let parent_yaml = r#"
name: parent
description: Parent workflow
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child
"#;

    let child_yaml = r#"
name: child
description: Child workflow
steps:
  - id: greet
    name: Greet
    type: log
    message: "Hello from child"
"#;

    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(parent_yaml).unwrap();
    executor.load_yaml(child_yaml).unwrap();

    let result = executor
        .execute("parent", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(
        result.step_results["call_child"].status,
        StepStatus::Completed
    );
    // Verify child workflow logs are captured
    let has_child_log = result.logs.iter().any(|l| l.message.contains("child"));
    assert!(has_child_log, "Child workflow should have been executed");
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_step_live_execution() {
    // Test that shell steps execute for real (not dry-run)
    let yaml = r#"
name: shell_test
description: Test shell execution
steps:
  - id: echo
    name: Echo test
    type: shell
    command: "echo 'hello world'"
"#;

    let mut executor = WorkflowExecutor::new(); // Live mode
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("shell_test", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    let step_result = &result.step_results["echo"];
    assert_eq!(step_result.status, StepStatus::Completed);
    // Verify output contains expected text
    if let Some(VarValue::String(output)) = &step_result.output {
        assert!(output.contains("hello world"));
    }
}

#[tokio::test]
async fn test_subworkflow_direct_cycle_detection() {
    // Workflow A calls itself -> direct cycle
    let yaml_a = r#"
name: workflow_a
description: Self-referencing workflow
steps:
  - id: call_self
    name: Call self
    type: sub_workflow
    workflow: workflow_a
    required: true
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml_a).unwrap();

    let result = executor
        .execute("workflow_a", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .expect("Workflow execution should return Ok with Failed status");

    // Cycle is detected and workflow fails
    assert_eq!(result.status, WorkflowStatus::Failed);

    // Check that the step error contains cycle detection message
    let step_result = result
        .step_results
        .get("call_self")
        .expect("Step result should exist");
    assert_eq!(step_result.status, StepStatus::Failed);
    let error = step_result.error.as_ref().expect("Error should exist");
    assert!(
        error.contains("cycle") || error.contains("call stack"),
        "Expected cycle detection error, got: {}",
        error
    );
}

#[tokio::test]
async fn test_subworkflow_indirect_cycle_detection() {
    // A -> B -> C -> A (indirect cycle)
    let yaml_a = r#"
name: workflow_a
description: Workflow A
steps:
  - id: call_b
    name: Call B
    type: sub_workflow
    workflow: workflow_b
    required: true
"#;
    let yaml_b = r#"
name: workflow_b
description: Workflow B
steps:
  - id: call_c
    name: Call C
    type: sub_workflow
    workflow: workflow_c
    required: true
"#;
    let yaml_c = r#"
name: workflow_c
description: Workflow C - cycles back to A
steps:
  - id: call_a
    name: Call A
    type: sub_workflow
    workflow: workflow_a
    required: true
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml_a).unwrap();
    executor.load_yaml(yaml_b).unwrap();
    executor.load_yaml(yaml_c).unwrap();

    let result = executor
        .execute("workflow_a", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .expect("Workflow execution should return Ok with Failed status");

    // Cycle is detected and workflow fails
    assert_eq!(result.status, WorkflowStatus::Failed);

    // Check logs for cycle detection
    let has_cycle_error = result
        .logs
        .iter()
        .any(|log| log.message.contains("cycle") || log.message.contains("call stack"));
    assert!(
        has_cycle_error,
        "Expected cycle detection in logs, got: {:?}",
        result.logs
    );
}

#[tokio::test]
async fn test_subworkflow_depth_limit() {
    // Create a chain of workflows that exceeds depth limit (10)
    let mut executor = WorkflowExecutor::new();

    for i in 0..12 {
        let next = if i < 11 {
            format!(
                r#"
  - id: call_next
    name: Call next
    type: sub_workflow
    workflow: workflow_{}
    required: true"#,
                i + 1
            )
        } else {
            String::new()
        };

        let yaml = format!(
            r#"
name: workflow_{}
description: Workflow {}
steps:{}
  - id: step_{}
    name: Step {}
    type: log
    message: "At depth {}"
"#,
            i, i, next, i, i, i
        );
        executor.load_yaml(&yaml).unwrap();
    }

    let result = executor
        .execute("workflow_0", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .expect("Workflow execution should return Ok with Failed status");

    // Depth limit exceeded and workflow fails
    assert_eq!(result.status, WorkflowStatus::Failed);

    // Check logs for depth limit error
    let has_depth_error = result
        .logs
        .iter()
        .any(|log| log.message.contains("depth") || log.message.contains("exceeded"));
    assert!(
        has_depth_error,
        "Expected depth limit error in logs, got: {:?}",
        result.logs
    );
}

#[test]
fn test_loop_iteration_result_format() {
    // Verify iteration results use step_id@iteration format
    let mut ctx = WorkflowContext::new("/tmp");

    // Simulate what loop execution does
    let step_id = "my_step";
    for i in 0..3 {
        let iter_key = format!("{}@{}", step_id, i);
        ctx.step_results.insert(
            iter_key.clone(),
            StepResult {
                step_id: step_id.to_string(),
                status: StepStatus::Completed,
                output: Some(VarValue::Number(i as f64)),
                error: None,
                duration_ms: 100,
                retry_count: 0,
            },
        );
    }

    // Verify per-iteration results are accessible
    assert!(ctx.step_results.contains_key("my_step@0"));
    assert!(ctx.step_results.contains_key("my_step@1"));
    assert!(ctx.step_results.contains_key("my_step@2"));
}

#[tokio::test]
async fn test_execute_missing_workflow() {
    let executor = WorkflowExecutor::new();
    let result = executor
        .execute("nonexistent", HashMap::new(), PathBuf::from("/tmp"))
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn test_execute_required_input_missing() {
    let yaml = r#"
name: need_input
description: Needs a required input
inputs:
  - name: required_param
    required: true
steps:
  - id: s1
    name: S1
    type: log
    message: "hello"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("need_input", HashMap::new(), PathBuf::from("/tmp"))
        .await;
    assert!(result.is_err());
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Missing required input"));
}

#[tokio::test]
async fn test_execute_default_input_used() {
    let yaml = r#"
name: default_input
description: Uses default input
inputs:
  - name: greeting
    required: false
    default: "hello"
steps:
  - id: s1
    name: S1
    type: log
    message: "${greeting}"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("default_input", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
}

#[tokio::test]
async fn test_execute_required_step_failure_aborts() {
    // Build workflow programmatically to avoid YAML name collision
    let wf = Workflow {
        name: "fail_workflow".into(),
        description: "A required step fails".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![WorkflowStep {
            id: "fail_step".into(),
            name: "Fail".into(),
            description: String::new(),
            step_type: StepType::Tool {
                name: "nonexistent_tool".into(),
                args: HashMap::new(),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: vec![],
        }],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("fail_workflow", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.step_results["fail_step"].status, StepStatus::Failed);
}

#[tokio::test]
async fn test_execute_optional_step_failure_continues() {
    let wf = Workflow {
        name: "optional_fail".into(),
        description: "An optional step fails, workflow continues".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "fail_step".into(),
                name: "Fail optionally".into(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "nonexistent_tool".into(),
                    args: HashMap::new(),
                },
                required: false,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "success_step".into(),
                name: "Should succeed".into(),
                description: String::new(),
                step_type: StepType::Log {
                    message: "still running".into(),
                    level: LogLevel::Info,
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("optional_fail", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert_eq!(result.step_results["fail_step"].status, StepStatus::Failed);
    assert_eq!(
        result.step_results["success_step"].status,
        StepStatus::Completed
    );
}

#[tokio::test]
async fn test_tool_step_live_no_handler() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new(); // live mode, no handler
    let step_type = StepType::Tool {
        name: "some_tool".into(),
        args: HashMap::new(),
    };
    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("tool_handler"));
}

#[tokio::test]
async fn test_tool_step_live_with_handler() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("arg1", "val1");
    let executor = WorkflowExecutor::new().with_tool_handler(Box::new(
        |name: &str, args: &HashMap<String, String>| {
            let out = format!("tool={}, args={:?}", name, args);
            Box::pin(async move { Ok(out) })
        },
    ));
    let step_type = StepType::Tool {
        name: "my_tool".into(),
        args: HashMap::from([("key".into(), "${arg1}".into())]),
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.contains("my_tool"));
        assert!(s.contains("val1"));
    } else {
        panic!("Expected String result from tool handler");
    }
}

#[tokio::test]
async fn test_llm_step_live_no_handler() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new(); // live mode, no handler
    let step_type = StepType::Llm {
        prompt: "explain".into(),
        context: vec![],
        tools: vec![],
        max_tokens: None,
        temperature: None,
        system_prompt: None,
        model: None,
    };
    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("llm_handler"));
}

#[tokio::test]
async fn test_llm_step_live_with_handler() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("topic", "rust");
    let executor = WorkflowExecutor::new().with_llm_handler(|prompt: &str, context: &[String]| {
        Ok(format!("LLM: {} ctx={:?}", prompt, context))
    });
    let step_type = StepType::Llm {
        prompt: "Explain ${topic}".into(),
        context: vec!["file.rs".into()],
        tools: vec![],
        max_tokens: None,
        temperature: None,
        system_prompt: None,
        model: None,
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.contains("Explain rust"));
    } else {
        panic!("Expected String result from LLM handler");
    }
}

#[tokio::test]
async fn test_sync_llm_handler_inherits_workspace_root() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().to_path_buf();
    std::fs::write(workspace.join("marker.txt"), "scoped workspace").unwrap();

    let executor = WorkflowExecutor::new().with_llm_handler(|_: &str, _: &[String]| {
        let marker = crate::tools::workspace_root::current_path().join("marker.txt");
        Ok(std::fs::read_to_string(marker)?)
    });
    let step_type = StepType::Llm {
        prompt: "read marker".into(),
        context: vec![],
        tools: vec![],
        max_tokens: None,
        temperature: None,
        system_prompt: None,
        model: None,
    };
    let root = crate::tools::workspace_root::WorkspaceRoot::fixed(&workspace);
    let mut ctx = WorkflowContext::new(&workspace);
    let result = crate::tools::workspace_root::scope(
        root,
        executor.execute_step_inner(&step_type, &mut ctx),
    )
    .await
    .unwrap();

    match result {
        VarValue::String(value) => assert_eq!(value, "scoped workspace"),
        other => panic!("expected string workflow result, got {other:?}"),
    }
}

#[tokio::test]
async fn test_llm_step_dryrun_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("code", "fn main() {}");
    let executor = WorkflowExecutor::new_dry_run();
    let step_type = StepType::Llm {
        prompt: "Review: ${code}".into(),
        context: vec!["${code}".into()],
        tools: vec![],
        max_tokens: None,
        temperature: None,
        system_prompt: None,
        model: None,
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.starts_with("(dry-run) llm:"));
        assert!(s.contains("fn main()"));
    } else {
        panic!("Expected String result");
    }
}

#[tokio::test]
async fn test_pause_step_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("stage", "deploy");
    let step_type = StepType::Pause {
        message: "About to ${stage}".into(),
    };

    // Live execution without an explicit confirmation callback must fail closed.
    let unconfirmed_executor = WorkflowExecutor::new();
    let err = unconfirmed_executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("About to deploy"));
    assert!(ctx
        .logs
        .iter()
        .any(|l| l.message.contains("About to deploy")));

    // Explicit confirmation callback receives substituted prompt and controls continuation.
    let confirmed_executor = WorkflowExecutor::new().with_pause_handler(|msg| {
        assert_eq!(msg, "About to deploy");
        Ok(true)
    });
    let confirmed = confirmed_executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    assert_eq!(confirmed.as_string(), Some("confirmed".to_string()));

    let declined_executor = WorkflowExecutor::new().with_pause_handler(|_| Ok(false));
    assert!(declined_executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .is_err());
}

#[tokio::test]
async fn test_sub_workflow_not_found_live() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new(); // live mode
    let step_type = StepType::SubWorkflow {
        workflow_name: "missing_wf".into(),
        inputs: HashMap::new(),
    };
    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn test_sub_workflow_dryrun_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("env", "prod");
    let mut executor = WorkflowExecutor::new_dry_run();
    executor
        .load_yaml(
            r#"
name: deploy
description: Benign registered deploy sub-workflow
inputs:
  - name: environment
    required: true
outputs:
  - name: deployed_env
    from: environment
steps:
  - id: log_deploy
    name: Log deploy
    type: log
    message: "Deploying to ${environment}"
"#,
        )
        .unwrap();
    let step_type = StepType::SubWorkflow {
        workflow_name: "deploy".into(),
        inputs: HashMap::from([("environment".into(), "${env}".into())]),
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.contains("(dry-run) sub-workflow: deploy"));
    } else {
        panic!("Expected String result");
    }
    assert_eq!(
        ctx.get_var("deployed_env").and_then(|v| v.as_string()),
        Some("prod".to_string())
    );
    // Check log
    let has_log = ctx.logs.iter().any(|l| l.message.contains("deploy"));
    assert!(has_log);
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_step_live_failure() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::Shell {
        command: "exit 1".into(),
        working_dir: None,
    };
    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("exit code") || err.contains("failed"));
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_step_live_success() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::Shell {
        command: "echo foobar".into(),
        working_dir: None,
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.contains("foobar"));
    } else {
        panic!("Expected String output");
    }
}

#[tokio::test]
#[cfg(not(target_os = "windows"))]
async fn test_shell_step_working_dir_outside_scope() {
    let mut ctx = WorkflowContext::new("/tmp/project");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::Shell {
        command: "echo test".into(),
        working_dir: Some("/etc".into()),
    };
    let result = executor.execute_step_inner(&step_type, &mut ctx).await;
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(err.contains("outside project scope"));
}

#[tokio::test]
async fn test_shell_step_dryrun_with_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("file", "test.txt");
    let executor = WorkflowExecutor::new_dry_run();
    let step_type = StepType::Shell {
        command: "cat ${file}".into(),
        working_dir: None,
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.starts_with("(dry-run)"));
    } else {
        panic!("Expected String result");
    }
}

#[tokio::test]
async fn test_tool_step_dryrun_substitution() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = WorkflowContext::new(dir.path());
    ctx.set_var("path", "src/main.rs");
    let executor = WorkflowExecutor::new_dry_run();
    let step_type = StepType::Tool {
        name: "file_read".into(),
        args: HashMap::from([("path".into(), "${path}".into())]),
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        assert!(s.contains("(dry-run) tool: file_read"));
    } else {
        panic!("Expected String result");
    }
    assert!(ctx
        .logs
        .iter()
        .any(|l| l.message.contains("src/main.rs") && l.message.contains("file_read")));
}

#[tokio::test]
async fn test_set_var_step_with_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("base", "hello");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::SetVar {
        name: "greeting".into(),
        value: "${base} world".into(),
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    assert_eq!(result.as_string(), Some("hello world".to_string()));
    assert_eq!(
        ctx.get_var("greeting").and_then(|v| v.as_string()),
        Some("hello world".to_string())
    );
}

#[tokio::test]
async fn test_log_step_with_substitution() {
    let mut ctx = WorkflowContext::new("/tmp");
    ctx.set_var("version", "2.0");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::Log {
        message: "Version is ${version}".into(),
        level: LogLevel::Warn,
    };
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    assert_eq!(result.as_string(), Some("Version is 2.0".to_string()));
    let has_log = ctx
        .logs
        .iter()
        .any(|l| l.message.contains("Version is 2.0"));
    assert!(has_log);
}

#[tokio::test]
async fn test_input_step_sets_variable() {
    let mut ctx = WorkflowContext::new("/tmp");
    let executor = WorkflowExecutor::new();
    let step_type = StepType::Input {
        prompt: "Name?".into(),
        variable: "user_name".into(),
        default: Some("alice".into()),
    };
    executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    assert_eq!(
        ctx.get_var("user_name").and_then(|v| v.as_string()),
        Some("alice".to_string())
    );
}

#[tokio::test]
async fn test_execute_workflow_with_outputs() {
    let yaml = r#"
name: output_wf
description: Workflow with outputs
inputs:
  - name: greeting
    default: "hi"
outputs:
  - name: result
    from: greeting
steps:
  - id: s1
    name: Noop
    type: log
    message: "ok"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("output_wf", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert!(result.get_output("result").is_some());
    assert_eq!(
        result.get_output("result").unwrap().as_string(),
        Some("hi".to_string())
    );
}

#[tokio::test]
async fn test_execute_workflow_missing_output_variable() {
    let yaml = r#"
name: missing_out
description: Output references missing variable
outputs:
  - name: out
    from: nonexistent_var
steps:
  - id: s1
    name: Noop
    type: log
    message: "ok"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("missing_out", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert!(result.get_output("out").is_none());
}

#[tokio::test]
async fn test_control_flow_managed_steps_skipped() {
    let yaml = r#"
name: cf_skip
description: Condition manages steps
steps:
  - id: cond
    name: Condition
    type: condition
    if: "true"
    then:
      - inner
    else:
      - inner2
  - id: inner
    name: Inner step
    type: log
    message: "inside condition"
  - id: inner2
    name: Inner step 2
    type: log
    message: "else branch"
    required: false
  - id: after
    name: After condition
    type: log
    message: "after"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("cf_skip", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    // inner was executed by condition (then branch)
    assert!(result.step_results.contains_key("inner"));
    // inner2 should NOT have been executed (it was in else, condition was true)
    // But it should be in control_flow_managed_steps and skipped at top level.
    // It won't be in step_results because it was not executed.
    // 'after' step should have been executed
    assert_eq!(result.step_results["after"].status, StepStatus::Completed);
}

#[tokio::test]
async fn test_loop_unknown_step_reference() {
    let yaml = r#"
name: loop_unknown
description: Loop references unknown step
steps:
  - id: loop
    name: Loop
    type: loop
    for: item
    in: "a, b"
    do:
      - does_not_exist
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("loop_unknown", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
}

#[tokio::test]
async fn test_required_step_failure_inside_optional_loop_fails_workflow() {
    // Regression: a required (non-optional) step failing inside an OPTIONAL
    // loop recorded its failure per-iteration but the workflow still reported
    // Completed — success on a failed run. The workflow must be Failed.
    let yaml = r#"
name: loop_required_failure
description: Required step fails inside optional loop
steps:
  - id: loop
    name: Optional loop
    type: loop
    for: item
    in: "a"
    do:
      - failing_step
    required: false
  - id: failing_step
    name: Failing shell step
    type: shell
    command: "exit 1"
    required: true
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute(
            "loop_required_failure",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
    assert!(!result.is_success());
    // The per-iteration failure is still recorded for inspection.
    assert_eq!(
        result.step_results["failing_step@0"].status,
        StepStatus::Failed
    );
}

#[tokio::test]
async fn test_optional_step_failure_alone_does_not_fail_workflow() {
    // Control: an OPTIONAL step failing must NOT fail the workflow — only
    // required (non-optional) failures do.
    let yaml = r#"
name: optional_failure_ok
description: Optional step failure is tolerated
steps:
  - id: optional_failing
    name: Optional failing step
    type: shell
    command: "exit 1"
    required: false
  - id: after
    name: Log after
    type: log
    message: "still running"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("optional_failure_ok", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Completed);
    assert!(result.is_success());
    assert_eq!(result.step_results["after"].status, StepStatus::Completed);
}

#[tokio::test]
async fn test_loop_aggregated_results() {
    let yaml = r#"
name: loop_agg
description: Loop with aggregated results
steps:
  - id: loop
    name: Loop items
    type: loop
    for: val
    in: "x, y, z"
    do:
      - log_val
  - id: log_val
    name: Log val
    type: log
    message: "Processing: ${val}"
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("loop_agg", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    // Check per-iteration results
    assert!(result.step_results.contains_key("log_val@0"));
    assert!(result.step_results.contains_key("log_val@1"));
    assert!(result.step_results.contains_key("log_val@2"));
    // Check aggregate result
    assert!(result.step_results.contains_key("log_val"));
    let agg = &result.step_results["log_val"];
    assert_eq!(agg.status, StepStatus::Completed);
    if let Some(VarValue::String(s)) = &agg.output {
        assert!(s.contains("3 completed"));
        assert!(s.contains("0 failed"));
    } else {
        panic!("Expected aggregate string output");
    }
}

#[tokio::test]
async fn test_sub_workflow_outputs_merge() {
    let parent_yaml = r#"
name: parent_merge
description: Parent that uses sub-workflow output
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_merge
  - id: use_output
    name: Use output
    type: log
    message: "Got: ${child_result}"
    depends_on:
      - call_child
"#;
    // Build child workflow programmatically (set_var has name collision in YAML)
    let child_wf = Workflow {
        name: "child_merge".into(),
        description: "Child with output".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![WorkflowOutput {
            name: "child_result".into(),
            description: String::new(),
            from: "answer".into(),
        }],
        steps: vec![WorkflowStep {
            id: "set_answer".into(),
            name: "Set answer".into(),
            description: String::new(),
            step_type: StepType::SetVar {
                name: "answer".into(),
                value: "42".into(),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: vec![],
        }],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(parent_yaml).unwrap();
    executor.register(child_wf);
    let result = executor
        .execute("parent_merge", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    // Check that the log used the merged output
    let has_log = result.logs.iter().any(|l| l.message.contains("Got: 42"));
    assert!(
        has_log,
        "Expected child output merged into parent. Logs: {:?}",
        result.logs
    );
}

#[tokio::test]
async fn test_sub_workflow_child_fails() {
    let parent_yaml = r#"
name: parent_fail
description: Parent calling failing child
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_fail
    required: true
"#;
    let child_wf = Workflow {
        name: "child_fail".into(),
        description: "Child that fails".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![WorkflowStep {
            id: "fail_step".into(),
            name: "Fail".into(),
            description: String::new(),
            step_type: StepType::Tool {
                name: "nonexistent".into(),
                args: HashMap::new(),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: vec![],
        }],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(parent_yaml).unwrap();
    executor.register(child_wf);
    let result = executor
        .execute("parent_fail", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
}

#[tokio::test]
async fn test_sub_workflow_inputs_passed() {
    // Build both workflows programmatically (set_var has name collision in YAML)
    let parent_wf = Workflow {
        name: "parent_input".into(),
        description: "Parent passing inputs to child".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "set_name".into(),
                name: "Set name".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "user_name".into(),
                    value: "alice".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "call_child".into(),
                name: "Call child".into(),
                description: String::new(),
                step_type: StepType::SubWorkflow {
                    workflow_name: "child_input".into(),
                    inputs: HashMap::from([("input_name".into(), "${user_name}".into())]),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec!["set_name".into()],
            },
        ],
        tags: vec![],
    };
    let child_wf = Workflow {
        name: "child_input".into(),
        description: "Child using inputs".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![WorkflowInput {
            name: "input_name".into(),
            description: String::new(),
            required: true,
            default: None,
            param_type: "string".into(),
        }],
        outputs: vec![WorkflowOutput {
            name: "greeting".into(),
            description: String::new(),
            from: "result".into(),
        }],
        steps: vec![WorkflowStep {
            id: "greet".into(),
            name: "Greet".into(),
            description: String::new(),
            step_type: StepType::SetVar {
                name: "result".into(),
                value: "Hello ${input_name}".into(),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: vec![],
        }],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(parent_wf);
    executor.register(child_wf);
    let result = executor
        .execute("parent_input", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
}

#[test]
fn test_executor_builder_methods() {
    let executor = WorkflowExecutor::new()
        .with_tool_handler(Box::new(|_name, _args| {
            Box::pin(async { Ok("ok".to_string()) })
        }))
        .with_llm_handler(|_prompt: &str, _ctx: &[String]| Ok("ok".to_string()));
    // Just verify it compiles and the handlers are set
    assert!(executor.tool_handler.is_some());
    assert!(executor.llm_handler.is_some());
}

#[test]
fn test_load_file_nonexistent() {
    let mut executor = WorkflowExecutor::new();
    let result = executor.load_file(Path::new("/tmp/nonexistent_workflow_file.yaml"));
    assert!(result.is_err());
}

#[test]
fn test_load_file_valid() {
    use std::io::Write;
    let yaml = r#"
name: from_file
description: Loaded from file
steps:
  - id: s1
    name: Step
    type: log
    message: "hello"
"#;
    let dir = std::env::temp_dir().join("selfware_test_load_file");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test_workflow.yaml");
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(yaml.as_bytes()).unwrap();

    let mut executor = WorkflowExecutor::new();
    assert!(executor.load_file(&path).is_ok());
    assert!(executor.get("from_file").is_some());

    // Cleanup
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

#[tokio::test]
async fn test_loop_required_step_fails() {
    let wf = Workflow {
        name: "loop_fail".into(),
        description: "Required step fails in loop".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "loop".into(),
                name: "Loop".into(),
                description: String::new(),
                step_type: StepType::Loop {
                    variable: "item".into(),
                    items: "a, b".into(),
                    do_steps: vec!["fail_inner".into()],
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "fail_inner".into(),
                name: "Fail".into(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "nonexistent".into(),
                    args: HashMap::new(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("loop_fail", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert_eq!(result.status, WorkflowStatus::Failed);
}

#[tokio::test]
async fn test_loop_optional_step_fails_continues() {
    let wf = Workflow {
        name: "loop_opt_fail".into(),
        description: "Optional step fails in loop".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "loop".into(),
                name: "Loop".into(),
                description: String::new(),
                step_type: StepType::Loop {
                    variable: "item".into(),
                    items: "a, b".into(),
                    do_steps: vec!["fail_inner".into()],
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "fail_inner".into(),
                name: "Fail optionally".into(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "nonexistent".into(),
                    args: HashMap::new(),
                },
                required: false,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("loop_opt_fail", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    // Loop completes even though inner steps failed (they are optional)
    assert!(result.is_success());
    // Check aggregate: 0 completed, 2 failed
    let agg = &result.step_results["fail_inner"];
    assert_eq!(agg.status, StepStatus::Failed);
}

#[test]
fn test_executor_register_replaces_same_name() {
    let mut executor = WorkflowExecutor::new();
    let wf1 = Workflow {
        name: "test".into(),
        description: "first".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![],
        tags: vec![],
    };
    let wf2 = Workflow {
        name: "test".into(),
        description: "second".into(),
        version: "2.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![],
        tags: vec![],
    };
    executor.register(wf1);
    executor.register(wf2);
    assert_eq!(executor.list().len(), 1);
    assert_eq!(executor.get("test").unwrap().description, "second");
}

#[tokio::test]
async fn test_steps_execute_in_order() {
    let wf = Workflow {
        name: "ordered".into(),
        description: "Steps in order".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "s1".into(),
                name: "First".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "result".into(),
                    value: "first".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s2".into(),
                name: "Second".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "result".into(),
                    value: "second".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s3".into(),
                name: "Third".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "result".into(),
                    value: "third".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("ordered", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    // All 3 steps completed
    assert_eq!(result.step_results.len(), 3);
}

#[tokio::test]
async fn test_full_workflow_with_tool_handler() {
    let wf = Workflow {
        name: "tool_wf".into(),
        description: "Workflow using tool handler".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![WorkflowStep {
            id: "use_tool".into(),
            name: "Use tool".into(),
            description: String::new(),
            step_type: StepType::Tool {
                name: "test_tool".into(),
                args: HashMap::from([("param".into(), "value".into())]),
            },
            required: true,
            retry: RetryConfig::default(),
            timeout_secs: None,
            depends_on: vec![],
        }],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new().with_tool_handler(Box::new(
        |name: &str, _args: &HashMap<String, String>| {
            let out = format!("result from {}", name);
            Box::pin(async move { Ok(out) })
        },
    ));
    executor.register(wf);
    let result = executor
        .execute("tool_wf", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    let step = &result.step_results["use_tool"];
    assert_eq!(step.status, StepStatus::Completed);
    if let Some(VarValue::String(s)) = &step.output {
        assert!(s.contains("result from test_tool"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_tool_step_with_registry_backed_handler() {
    // This test mirrors the CLI's `build_workflow_tool_handler`: it constructs
    // a real ToolRegistry, wraps it in a closure that bridges sync→async, and
    // runs a Tool step through it.  We use `file_read` (a critical tool that's
    // always activated) with a known file to get a deterministic result.
    // Uses multi_thread flavor so `block_in_place` is available.
    use crate::tools::ToolRegistry;
    use std::sync::Arc;

    let registry = Arc::new(ToolRegistry::new());
    let handler: crate::workflows::ToolHandler =
        Box::new(move |name: &str, args: &HashMap<String, String>| {
            let registry = Arc::clone(&registry);
            let name = name.to_string();
            let args = args.clone();
            Box::pin(async move {
                let mut json_map = serde_json::Map::new();
                for (k, v) in &args {
                    let parsed = serde_json::from_str::<serde_json::Value>(v)
                        .unwrap_or(serde_json::Value::String(v.clone()));
                    json_map.insert(k.clone(), parsed);
                }
                let input = serde_json::Value::Object(json_map);
                registry
                    .execute_any(&name, input)
                    .await
                    .map(|v| v.to_string())
            })
        });

    let mut ctx = WorkflowContext::new("/tmp");
    // file_read requires a "path" argument; point at this test file for a
    // deterministic, small read.
    let test_file =
        env!("CARGO_MANIFEST_DIR").to_string() + "/src/orchestration/workflows/test_execution.rs";
    let step_type = StepType::Tool {
        name: "file_read".into(),
        args: HashMap::from([("path".into(), test_file)]),
    };
    let executor = WorkflowExecutor::new().with_tool_handler(handler);
    let result = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap();
    if let VarValue::String(s) = result {
        // file_read returns a JSON object with "content" or "success" — just
        // verify we got a non-empty, JSON-shaped string back from the registry.
        assert!(!s.is_empty(), "tool result should not be empty");
        let parsed: serde_json::Value =
            serde_json::from_str(&s).expect("tool result should be valid JSON from the registry");
        assert!(parsed.is_object(), "file_read should return a JSON object");
    } else {
        panic!("Expected String result from tool handler");
    }
}

#[tokio::test]
async fn test_full_workflow_with_llm_handler() {
    let yaml = r#"
name: llm_wf
description: Workflow using LLM handler
steps:
  - id: ask_llm
    name: Ask LLM
    type: llm
    prompt: "What is Rust?"
    context:
      - "programming"
"#;
    let mut executor = WorkflowExecutor::new()
        .with_llm_handler(|prompt: &str, _ctx: &[String]| Ok(format!("Answer to: {}", prompt)));
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("llm_wf", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    let step = &result.step_results["ask_llm"];
    if let Some(VarValue::String(s)) = &step.output {
        assert!(s.contains("Answer to: What is Rust?"));
    }
}

#[tokio::test]
async fn test_step_output_is_available_to_later_steps() {
    let yaml = r#"
name: chained_llm
description: Later LLM steps can reference earlier outputs
outputs:
  - name: final_text
    from: refine
steps:
  - id: draft
    name: Draft
    type: llm
    prompt: "draft brief"
  - id: refine
    name: Refine
    type: llm
    prompt: "refine ${draft}"
    depends_on:
      - draft
"#;

    let mut executor = WorkflowExecutor::new()
        .with_llm_handler(|prompt: &str, _ctx: &[String]| Ok(prompt.to_string()));
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("chained_llm", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(
        result.outputs.get("final_text").and_then(|v| v.as_string()),
        Some("refine draft brief".to_string())
    );
}

#[tokio::test]
async fn test_workflow_telemetry_records_llm_usage() {
    let yaml = r#"
name: llm_telemetry
description: Workflow telemetry should capture LLM usage
steps:
  - id: ask_llm
    name: Ask LLM
    type: llm
    prompt: "status"
"#;

    let mut executor =
        WorkflowExecutor::new().with_llm_handler(|_prompt: &str, _ctx: &[String]| {
            Ok(LlmCallOutput::text("ok")
                .with_model("test-model")
                .with_usage(LlmTokenUsage {
                    prompt_tokens: 11,
                    completion_tokens: 7,
                    total_tokens: 18,
                })
                .with_reported_cost(Some(0.000138)))
        });
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("llm_telemetry", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(result.telemetry.llm_calls, 1);
    assert_eq!(result.telemetry.prompt_tokens, 11);
    assert_eq!(result.telemetry.completion_tokens, 7);
    assert_eq!(result.telemetry.total_tokens, 18);
    assert_eq!(result.telemetry.completed_steps, 1);
    assert_eq!(result.telemetry.failed_steps, 0);
    assert_eq!(result.telemetry.skipped_steps, 0);
    let cost = result
        .telemetry
        .cost_usd
        .expect("provider-reported cost is kept");
    assert!((cost - 0.000138).abs() < f64::EPSILON);
    assert_eq!(result.telemetry.uncosted_llm_calls, 0);
}

#[tokio::test]
async fn test_loop_dep_on_step_outside_loop() {
    let wf = Workflow {
        name: "loop_ext_dep".into(),
        description: "Loop step depends on external step".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "setup".into(),
                name: "Setup".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "base".into(),
                    value: "hello".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "loop".into(),
                name: "Loop".into(),
                description: String::new(),
                step_type: StepType::Loop {
                    variable: "item".into(),
                    items: "x, y".into(),
                    do_steps: vec!["inner".into()],
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec!["setup".into()],
            },
            WorkflowStep {
                id: "inner".into(),
                name: "Inner".into(),
                description: String::new(),
                step_type: StepType::Log {
                    message: "${base} ${item}".into(),
                    level: LogLevel::Info,
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec!["setup".into()],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("loop_ext_dep", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert_eq!(result.step_results["inner@0"].status, StepStatus::Completed);
    assert_eq!(result.step_results["inner@1"].status, StepStatus::Completed);
}

#[tokio::test]
async fn test_mixed_required_optional_steps() {
    let wf = Workflow {
        name: "mixed".into(),
        description: "Mixed required and optional".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![
            WorkflowStep {
                id: "s1".into(),
                name: "Step 1".into(),
                description: String::new(),
                step_type: StepType::Log {
                    message: "first".into(),
                    level: LogLevel::Info,
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s2".into(),
                name: "Step 2 (optional fail)".into(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "nonexistent".into(),
                    args: HashMap::new(),
                },
                required: false,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s3".into(),
                name: "Step 3".into(),
                description: String::new(),
                step_type: StepType::Log {
                    message: "third".into(),
                    level: LogLevel::Info,
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s4".into(),
                name: "Step 4 (optional fail)".into(),
                description: String::new(),
                step_type: StepType::Tool {
                    name: "nonexistent2".into(),
                    args: HashMap::new(),
                },
                required: false,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
            WorkflowStep {
                id: "s5".into(),
                name: "Step 5".into(),
                description: String::new(),
                step_type: StepType::SetVar {
                    name: "final_val".into(),
                    value: "done".into(),
                },
                required: true,
                retry: RetryConfig::default(),
                timeout_secs: None,
                depends_on: vec![],
            },
        ],
        tags: vec![],
    };
    let mut executor = WorkflowExecutor::new();
    executor.register(wf);
    let result = executor
        .execute("mixed", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert_eq!(result.step_results["s1"].status, StepStatus::Completed);
    assert_eq!(result.step_results["s2"].status, StepStatus::Failed);
    assert_eq!(result.step_results["s3"].status, StepStatus::Completed);
    assert_eq!(result.step_results["s4"].status, StepStatus::Failed);
    assert_eq!(result.step_results["s5"].status, StepStatus::Completed);
}

// ─── YAML parsing for tool / set_var / guardrail steps ─────────────────────
//
// Regression: `StepType` is flattened into `WorkflowStep`, and the `Tool`,
// `SetVar`, and `Guardrail` variants each had a `name` field that collided
// with `WorkflowStep.name`, so serde always failed with "missing field
// `name`". The YAML keys are now `tool` / `var` / `guardrail`.

#[test]
fn test_parse_tool_step_yaml() {
    let yaml = r#"
name: tool_wf
description: Workflow with a tool step
steps:
  - id: read
    name: Read a file
    type: tool
    tool: file_read
    args:
      path: Cargo.toml
"#;
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(yaml)
        .expect("workflow with a tool step must parse");

    let wf = executor.get("tool_wf").unwrap();
    assert_eq!(wf.steps[0].name, "Read a file");
    match &wf.steps[0].step_type {
        StepType::Tool { name, args } => {
            assert_eq!(name, "file_read");
            assert_eq!(args.get("path").map(String::as_str), Some("Cargo.toml"));
        }
        other => panic!("expected tool step, got {:?}", other),
    }
}

#[test]
fn test_parse_set_var_step_yaml() {
    let yaml = r#"
name: set_var_wf
description: Workflow with a set_var step
steps:
  - id: set_greeting
    name: Set greeting
    type: set_var
    var: greeting
    value: hello
"#;
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(yaml)
        .expect("workflow with a set_var step must parse");

    let wf = executor.get("set_var_wf").unwrap();
    assert_eq!(wf.steps[0].name, "Set greeting");
    match &wf.steps[0].step_type {
        StepType::SetVar { name, value } => {
            assert_eq!(name, "greeting");
            assert_eq!(value, "hello");
        }
        other => panic!("expected set_var step, got {:?}", other),
    }
}

#[test]
fn test_parse_guardrail_step_yaml() {
    let yaml = r#"
name: guardrail_wf
description: Workflow with a guardrail step
steps:
  - id: check
    name: Secret check
    description: Step-level description
    type: guardrail
    guardrail: no_secrets
    condition: "true"
    on_violation: block
    severity: high
    guardrail_description: Blocks on leaked secrets
"#;
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(yaml)
        .expect("workflow with a guardrail step must parse");

    let wf = executor.get("guardrail_wf").unwrap();
    assert_eq!(wf.steps[0].name, "Secret check");
    assert_eq!(wf.steps[0].description, "Step-level description");
    match &wf.steps[0].step_type {
        StepType::Guardrail {
            name,
            condition,
            on_violation,
            severity,
            description,
        } => {
            assert_eq!(name, "no_secrets");
            assert_eq!(condition, "true");
            assert_eq!(on_violation, "block");
            assert_eq!(severity, "high");
            assert_eq!(description, "Blocks on leaked secrets");
        }
        other => panic!("expected guardrail step, got {:?}", other),
    }
}

#[test]
fn test_repo_workflow_yaml_fixtures_parse() {
    // Every workflow YAML shipped in the repo's workflows/ directory must parse.
    let fixtures = [
        (
            "product_build.yml",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_build.yml"
            )),
        ),
        (
            "product_delivery.yml",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_delivery.yml"
            )),
        ),
        (
            "product_discovery.yml",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_discovery.yml"
            )),
        ),
        (
            "product_release.yml",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/workflows/product_release.yml"
            )),
        ),
    ];

    for (file, yaml) in fixtures {
        let mut executor = WorkflowExecutor::new();
        executor
            .load_yaml(yaml)
            .unwrap_or_else(|e| panic!("workflows/{} must parse: {}", file, e));
    }
}

// ─── Exactly-once execution for steps referenced by control flow ───────────
//
// Regression: a step referenced by a LATER Condition/Loop executed twice —
// once in the top-level pass (the control-flow-managed marking only happened
// when the Condition/Loop itself ran) and once inline. Referenced steps are
// now pre-marked before the top-level pass, so each step executes exactly
// once, owned by its control-flow construct.

#[tokio::test]
async fn test_condition_referenced_step_executes_exactly_once() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&calls);

    let yaml = r#"
name: condition_double_exec
description: Step referenced by a later condition
steps:
  - id: billable
    name: Billable LLM step
    type: llm
    prompt: "do work"
  - id: gate
    name: Gate
    type: condition
    if: "true"
    then:
      - billable
"#;
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_, _| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("done")
    });
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute(
            "condition_double_exec",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a step referenced by a condition must execute exactly once"
    );
    assert_eq!(
        result.step_results["billable"].status,
        StepStatus::Completed
    );
}

#[tokio::test]
async fn test_loop_referenced_step_executes_only_per_iteration() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&calls);

    let yaml = r#"
name: loop_double_exec
description: Step referenced by a later loop
steps:
  - id: work
    name: Per-item work
    type: llm
    prompt: "process ${item}"
  - id: loop
    name: Loop
    type: loop
    for: item
    in: "a, b, c"
    do:
      - work
"#;
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_, _| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok("done")
    });
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute("loop_double_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "a loop body step must run once per iteration, not per iteration plus a top-level pass"
    );
}

#[tokio::test]
async fn test_condition_shell_side_effect_runs_once() {
    // Shell side effects must not re-run: the marker file gets exactly one
    // line even though `mark` is referenced by the later condition.
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker.txt");

    let yaml = r#"
name: condition_shell_once
description: Shell step referenced by a later condition
steps:
  - id: mark
    name: Marker
    type: shell
    command: "echo run >> marker.txt"
  - id: gate
    name: Gate
    type: condition
    if: "true"
    then:
      - mark
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();

    let result = executor
        .execute(
            "condition_shell_once",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();

    assert!(result.is_success());
    let contents = std::fs::read_to_string(&marker).unwrap();
    assert_eq!(
        contents.lines().count(),
        1,
        "shell side effect must run exactly once, got: {:?}",
        contents
    );
}

// ─── Guardrail steps: fail-closed violation handling ───────────────────────
//
// Regression: a violated guardrail only failed the workflow for
// `on_violation: block`; any other string — including typos of "block" —
// was silently downgraded to a log line. Now only the explicitly
// non-blocking actions (warn/log/alert) allow continuation, and evaluation
// errors already failed closed.

fn guardrail_workflow_yaml(on_violation: &str, condition: &str) -> String {
    format!(
        r#"
name: guardrail_exec
description: Guardrail execution semantics
steps:
  - id: guard
    name: Guard
    type: guardrail
    guardrail: policy
    condition: "{condition}"
    on_violation: {on_violation}
  - id: after
    name: After
    type: log
    message: "reached"
"#
    )
}

#[tokio::test]
async fn test_guardrail_step_block_action_fails_workflow() {
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(&guardrail_workflow_yaml("block", "false"))
        .unwrap();

    let result = executor
        .execute("guardrail_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.step_results["guard"].status, StepStatus::Failed);
}

#[tokio::test]
async fn test_guardrail_step_warn_action_continues() {
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(&guardrail_workflow_yaml("warn", "false"))
        .unwrap();

    let result = executor
        .execute("guardrail_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(result.step_results["guard"].status, StepStatus::Completed);
    assert_eq!(result.step_results["after"].status, StepStatus::Completed);
}

#[tokio::test]
async fn test_guardrail_step_unknown_action_fails_closed() {
    // A typo'd action ("blok") must block, not be downgraded to a log line.
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(&guardrail_workflow_yaml("blok", "false"))
        .unwrap();

    let result = executor
        .execute("guardrail_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.step_results["guard"].status, StepStatus::Failed);
}

#[tokio::test]
async fn test_guardrail_step_eval_error_fails_closed() {
    // An unevaluatable condition must fail the step, not pass silently.
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(&guardrail_workflow_yaml(
            "warn",
            "totally unresolvable expression",
        ))
        .unwrap();

    let result = executor
        .execute("guardrail_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert_eq!(result.status, WorkflowStatus::Failed);
    assert_eq!(result.step_results["guard"].status, StepStatus::Failed);
}

#[tokio::test]
async fn test_guardrail_step_passing_condition_continues() {
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(&guardrail_workflow_yaml("block", "true"))
        .unwrap();

    let result = executor
        .execute("guardrail_exec", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();

    assert!(result.is_success());
    assert_eq!(result.step_results["guard"].status, StepStatus::Completed);
}

// ---------------------------------------------------------------------------
// Llm step timeouts (review finding: the sync LlmHandler blocked the first
// poll of the step future, so the select! timeout arm could never fire).
// ---------------------------------------------------------------------------

const SLOW_LLM_YAML: &str = r#"
name: slow_llm
description: Llm step that outlives its timeout
steps:
  - id: think
    name: Slow model
    type: llm
    prompt: "take your time"
    timeout_secs: 1
"#;

#[tokio::test]
async fn test_async_llm_handler_step_timeout_fires() {
    let mut executor = WorkflowExecutor::new().with_async_llm_handler(Box::new(|_, _| {
        Box::pin(async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(LlmCallOutput::from("too late".to_string()))
        })
    }));
    executor.load_yaml(SLOW_LLM_YAML).unwrap();

    let started = Instant::now();
    let result = executor
        .execute("slow_llm", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(3),
        "timeout must preempt the LLM call, took {elapsed:?}"
    );
    let step = &result.step_results["think"];
    assert_eq!(step.status, StepStatus::Failed);
    assert!(
        step.error.as_deref().unwrap_or("").contains("timed out"),
        "error must name the timeout: {:?}",
        step.error
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_sync_llm_handler_step_timeout_fires() {
    // A blocking handler (std::thread::sleep) must not freeze the executor:
    // it runs on the blocking pool, so the step fails on its timeout.
    let mut executor = WorkflowExecutor::new().with_llm_handler(|_: &str, _: &[String]| {
        std::thread::sleep(Duration::from_secs(5));
        Ok("too late".to_string())
    });
    executor.load_yaml(SLOW_LLM_YAML).unwrap();

    let started = Instant::now();
    let result = executor
        .execute("slow_llm", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(3),
        "timeout must fire while the sync handler blocks, took {elapsed:?}"
    );
    assert_eq!(result.step_results["think"].status, StepStatus::Failed);
}

// ---------------------------------------------------------------------------
// Retry backoff bounds (review finding: `delay_secs * 2^(attempt-1)`
// overflowed and large delays slept outside any timeout).
// ---------------------------------------------------------------------------

#[test]
fn test_retry_backoff_huge_attempt_saturates_and_clamps() {
    let retry = RetryConfig {
        max_attempts: 100,
        delay_secs: 5,
        exponential: true,
    };
    // 2^69 overflows u64; must not panic and must clamp.
    assert_eq!(retry_backoff_secs(&retry, 70), MAX_BACKOFF_SECS);
    assert_eq!(retry_backoff_secs(&retry, u32::MAX), MAX_BACKOFF_SECS);
    // Small attempts are still exponential below the cap.
    assert_eq!(retry_backoff_secs(&retry, 1), 5);
    assert_eq!(retry_backoff_secs(&retry, 2), 10);
    assert_eq!(retry_backoff_secs(&retry, 3), 20);
}

#[test]
fn test_retry_backoff_large_linear_delay_clamped() {
    let retry = RetryConfig {
        max_attempts: 2,
        delay_secs: u64::MAX,
        exponential: false,
    };
    assert_eq!(retry_backoff_secs(&retry, 1), MAX_BACKOFF_SECS);
    let exp = RetryConfig {
        exponential: true,
        ..retry
    };
    assert_eq!(retry_backoff_secs(&exp, 2), MAX_BACKOFF_SECS);
}

#[test]
fn test_register_clamps_max_attempts() {
    let yaml = r#"
name: many_retries
description: asks for too many retries
steps:
  - id: s
    name: s
    type: log
    message: hi
    retry:
      max_attempts: 1000000
      delay_secs: 1
"#;
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(yaml).unwrap();
    let wf = executor.get("many_retries").unwrap();
    assert_eq!(wf.steps[0].retry.max_attempts, MAX_RETRY_ATTEMPTS);
}

#[tokio::test]
async fn test_retry_backoff_charged_against_step_budget() {
    // Fails instantly every time; timeout 1 s x 3 attempts = 3 s budget, but
    // each backoff wants 60 s (clamped from 10^6). The backoff must not be
    // slept past the budget: the step fails fast, naming the budget.
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&calls);
    let yaml = r#"
name: budgeted_retry
description: backoff larger than budget
steps:
  - id: flaky
    name: flaky
    type: llm
    prompt: "fail"
    timeout_secs: 1
    retry:
      max_attempts: 3
      delay_secs: 1000000
      exponential: true
"#;
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_: &str, _: &[String]| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err::<String, _>(anyhow!("boom"))
    });
    executor.load_yaml(yaml).unwrap();

    let started = Instant::now();
    let result = executor
        .execute("budgeted_retry", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "backoff must be bounded by the step budget, took {:?}",
        started.elapsed()
    );
    let step = &result.step_results["flaky"];
    assert_eq!(step.status, StepStatus::Failed);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(step.retry_count, 0);
    let err = step.error.as_deref().unwrap_or("");
    assert!(err.contains("boom"), "original error kept: {err}");
    assert!(err.contains("retry budget"), "budget named: {err}");
}

#[tokio::test]
async fn test_retry_small_backoff_still_retries() {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&calls);
    let yaml = r#"
name: retry_ok
description: second attempt succeeds
steps:
  - id: flaky
    name: flaky
    type: llm
    prompt: "try"
    timeout_secs: 5
    retry:
      max_attempts: 3
      delay_secs: 0
"#;
    let mut executor = WorkflowExecutor::new().with_llm_handler(move |_: &str, _: &[String]| {
        if counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            Err(anyhow!("transient"))
        } else {
            Ok("ok".to_string())
        }
    });
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("retry_ok", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    let step = &result.step_results["flaky"];
    assert_eq!(step.status, StepStatus::Completed);
    assert_eq!(step.retry_count, 1);
}

// ---------------------------------------------------------------------------
// Loop size / step-execution ceilings (review finding: loop item count was
// uncapped and nested loops multiply).
// ---------------------------------------------------------------------------

fn csv_items(n: usize) -> String {
    (0..n).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
}

#[tokio::test]
async fn test_loop_over_max_items_is_typed_error() {
    let executor = WorkflowExecutor::new();
    let mut ctx = WorkflowContext::new("/tmp");
    let step_type = StepType::Loop {
        variable: "item".to_string(),
        items: csv_items(MAX_LOOP_ITEMS + 1),
        do_steps: vec![],
    };
    let err = executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<WorkflowLimitError>(),
        Some(&WorkflowLimitError::LoopTooManyItems {
            variable: "item".to_string(),
            items: MAX_LOOP_ITEMS + 1,
            limit: MAX_LOOP_ITEMS,
        })
    );
    assert!(err.to_string().contains("MAX_LOOP_ITEMS"));
}

#[tokio::test]
async fn test_loop_at_max_items_runs() {
    let executor = WorkflowExecutor::new();
    let mut ctx = WorkflowContext::new("/tmp");
    let step_type = StepType::Loop {
        variable: "item".to_string(),
        items: csv_items(MAX_LOOP_ITEMS),
        do_steps: vec![],
    };
    assert!(executor
        .execute_step_inner(&step_type, &mut ctx)
        .await
        .is_ok());
}

#[tokio::test]
async fn test_nested_loops_hit_step_execution_ceiling() {
    // 200 outer x (1 inner loop + 100 body) ≈ 20k executions > 10k ceiling.
    // Body and inner loop are optional, so only the ceiling can stop it.
    let yaml = format!(
        r#"
name: nested_blowup
description: nested loops multiply
steps:
  - id: outer
    name: outer
    type: loop
    for: a
    in: "{outer}"
    do:
      - inner
  - id: inner
    name: inner
    type: loop
    required: false
    for: b
    in: "{inner}"
    do:
      - body
  - id: body
    name: body
    type: log
    required: false
    message: "${{a}}-${{b}}"
"#,
        outer = csv_items(200),
        inner = csv_items(100),
    );
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(&yaml).unwrap();

    let result = executor
        .execute("nested_blowup", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(!result.is_success());
    let outer = &result.step_results["outer"];
    assert_eq!(outer.status, StepStatus::Failed);
    assert!(
        outer
            .error
            .as_deref()
            .unwrap_or("")
            .contains("MAX_STEP_EXECUTIONS"),
        "outer loop must fail on the ceiling: {:?}",
        outer.error
    );
}

#[tokio::test]
async fn test_step_execution_ceiling_is_shared_with_sub_workflows() {
    // Each child run alone is small (~101 executions); only a run-wide,
    // shared counter stops 200 of them (~20k executions).
    let child = format!(
        r#"
name: child
description: child loop
steps:
  - id: inner
    name: inner
    type: loop
    for: b
    in: "{inner}"
    do:
      - body
  - id: body
    name: body
    type: log
    message: "${{b}}"
"#,
        inner = csv_items(100),
    );
    let parent = format!(
        r#"
name: parent
description: loops over a sub-workflow
steps:
  - id: outer
    name: outer
    type: loop
    for: a
    in: "{outer}"
    do:
      - call
  - id: call
    name: call
    type: sub_workflow
    required: false
    workflow: child
"#,
        outer = csv_items(200),
    );
    let mut executor = WorkflowExecutor::new();
    executor.load_yaml(&child).unwrap();
    executor.load_yaml(&parent).unwrap();

    let result = executor
        .execute("parent", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    let outer = &result.step_results["outer"];
    assert_eq!(outer.status, StepStatus::Failed);
    assert!(
        outer
            .error
            .as_deref()
            .unwrap_or("")
            .contains("MAX_STEP_EXECUTIONS"),
        "sub-workflow executions must count against the run: {:?}",
        outer.error
    );
}

#[tokio::test]
async fn test_llm_cost_is_never_estimated_from_tokens() {
    // A provider that reports tokens but no cost: the run has NO cost
    // figure (it used to be priced at an invented $3/$15 per million).
    let yaml = r#"
name: llm_uncosted
description: Unreported cost stays unreported
steps:
  - id: one
    name: One
    type: llm
    prompt: "a"
  - id: two
    name: Two
    type: llm
    prompt: "b"
"#;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let mut executor =
        WorkflowExecutor::new().with_llm_handler(move |_prompt: &str, _ctx: &[String]| {
            let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let out = LlmCallOutput::text("ok").with_usage(LlmTokenUsage {
                prompt_tokens: 1_000_000,
                completion_tokens: 1_000_000,
                total_tokens: 2_000_000,
            });
            // The second call reports a cost, the first does not.
            Ok(out.with_reported_cost((n == 1).then_some(0.5)))
        });
    executor.load_yaml(yaml).unwrap();
    let result = executor
        .execute("llm_uncosted", HashMap::new(), PathBuf::from("/tmp"))
        .await
        .unwrap();
    assert!(result.is_success());
    assert_eq!(result.telemetry.llm_calls, 2);
    assert_eq!(
        result.telemetry.cost_usd,
        Some(0.5),
        "only the reported $0.50"
    );
    assert_eq!(result.telemetry.uncosted_llm_calls, 1);
    let phrase = result.telemetry.cost_phrase();
    assert!(phrase.contains("incomplete"), "{phrase}");

    let none = WorkflowTelemetry {
        llm_calls: 1,
        total_tokens: 2_000_000,
        uncosted_llm_calls: 1,
        ..Default::default()
    };
    assert!(!none.cost_phrase().contains('$'), "{}", none.cost_phrase());
}

#[test]
fn test_validate_loaded_workflow_detects_structural_errors_and_cycles() {
    let mut executor = WorkflowExecutor::new();
    executor
        .load_yaml(
            r#"
name: broken_wf
description: Has duplicate, unknown dep, bad until, and missing subworkflow
steps:
  - id: dup
    name: First
    type: log
    message: "a"
  - id: dup
    name: Second
    type: log
    message: "b"
    depends_on: [missing_dep]
  - id: cond
    name: Cond
    type: condition
    if: "true"
    then: [missing_then]
    else: [missing_else]
  - id: looper
    name: Looper
    type: until
    do: [missing_until]
    until: "true"
    max_iterations: 0
  - id: sub
    name: Sub
    type: sub_workflow
    workflow: nonexistent_sub
"#,
        )
        .unwrap();

    let issues = executor.validate_loaded_workflow("broken_wf");
    assert!(issues.iter().any(|i| i.contains("duplicate step id")));
    assert!(issues
        .iter()
        .any(|i| i.contains("unknown step 'missing_dep'")));
    assert!(issues
        .iter()
        .any(|i| i.contains("unknown then_step 'missing_then'")));
    assert!(issues
        .iter()
        .any(|i| i.contains("unknown else_step 'missing_else'")));
    assert!(issues.iter().any(|i| i.contains("max_iterations >= 1")));
    assert!(issues
        .iter()
        .any(|i| i.contains("unknown do_step 'missing_until'")));
    assert!(issues
        .iter()
        .any(|i| i.contains("unknown sub_workflow 'nonexistent_sub'")));

    // Dependency cycle detection
    let mut cycle_exec = WorkflowExecutor::new();
    cycle_exec
        .load_yaml(
            r#"
name: dep_cycle
description: Step cycle
steps:
  - id: a
    name: A
    type: log
    message: "a"
    depends_on: [b]
  - id: b
    name: B
    type: log
    message: "b"
    depends_on: [a]
"#,
        )
        .unwrap();
    let dep_issues = cycle_exec.validate_loaded_workflow("dep_cycle");
    assert!(dep_issues.iter().any(|i| i.contains("dependency cycle")));

    // SubWorkflow cycle detection
    let mut sub_exec = WorkflowExecutor::new();
    sub_exec
        .load_yaml(
            r#"
name: parent_cyc
description: Parent
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_cyc
"#,
        )
        .unwrap();
    sub_exec
        .load_yaml(
            r#"
name: child_cyc
description: Child
steps:
  - id: call_parent
    name: Call parent
    type: sub_workflow
    workflow: parent_cyc
"#,
        )
        .unwrap();
    let sub_issues = sub_exec.validate_loaded_workflow("parent_cyc");
    assert!(sub_issues
        .iter()
        .any(|i| i.contains("Sub-workflow cycle detected")));
}

#[tokio::test]
async fn test_enable_parallel_waves_executes_ready_llm_branches_concurrently() {
    let mut executor = WorkflowExecutor::new().with_async_llm_handler(Box::new(|prompt, _| {
        let prompt = prompt.to_string();
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            Ok(LlmCallOutput::text(format!("done:{prompt}")))
        })
    }));
    executor
        .load_yaml(
            r#"
name: parallel_three
description: Three independent branches plus join
steps:
  - id: b1
    name: B1
    type: llm
    prompt: "one"
  - id: b2
    name: B2
    type: llm
    prompt: "two"
  - id: b3
    name: B3
    type: llm
    prompt: "three"
  - id: join
    name: Join
    type: llm
    depends_on: [b1, b2, b3]
    prompt: "merge ${b1} ${b2} ${b3}"
outputs:
  - name: joined
    description: Merged
    from: join
"#,
        )
        .unwrap();
    executor.enable_parallel_waves("parallel_three");

    let dir = tempfile::tempdir().unwrap();
    let start = std::time::Instant::now();
    let res = executor
        .execute("parallel_three", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    let elapsed = start.elapsed();

    assert!(res.is_success());
    // Sequential would take 4 * 120ms = 480ms+; concurrent wave + join takes ~240ms.
    assert!(
        elapsed < std::time::Duration::from_millis(420),
        "expected concurrent wave execution (<420ms), took {:?}",
        elapsed
    );
    let joined = res.outputs["joined"].as_string().unwrap();
    assert!(joined.contains("done:one"));
    assert!(joined.contains("done:two"));
    assert!(joined.contains("done:three"));
}

#[tokio::test]
async fn test_condition_and_loop_bind_outputs_and_handle_empty_and_list_items() {
    let dir = tempfile::tempdir().unwrap();
    let mut exec = WorkflowExecutor::new().with_step_timeout_secs(15);
    exec.load_yaml(
        r#"
name: control_flow_bindings
description: Condition & Loop bindings + empty/list loop handling
inputs:
  - name: flag
    default: "yes"
  - name: items_list
    default: ["x", "y"]
  - name: empty_items
    default: ""
steps:
  - id: cond_step
    name: Branch
    type: condition
    if: "${flag} == yes"
    then: [branch_log]
  - id: branch_log
    name: Branch log
    type: log
    message: "from_branch"
  - id: after_cond
    name: After condition
    type: log
    depends_on: [cond_step]
    message: "seen=${branch_log}"
  - id: empty_loop
    name: Empty optional loop
    type: loop
    for: item
    in: "${empty_items}"
    do: [empty_body]
    required: false
  - id: empty_body
    name: Empty body
    type: log
    message: "should_not_run"
    required: false
  - id: list_loop
    name: List loop
    type: loop
    for: entry
    in: "${items_list}"
    do: [list_body]
  - id: list_body
    name: List body
    type: log
    message: "got:${entry}"
  - id: after_list
    name: After list
    type: log
    depends_on: [list_loop]
    message: "last=${list_body}"
"#,
    )
    .unwrap();

    let res = exec
        .execute(
            "control_flow_bindings",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(res.status, WorkflowStatus::CompletedWithSkips);
    assert_eq!(res.step_results["empty_loop"].status, StepStatus::Skipped);
    assert_eq!(
        res.step_results["after_cond"]
            .output
            .as_ref()
            .and_then(|v| v.as_string()),
        Some("seen=from_branch".to_string())
    );
    assert!(matches!(
        res.step_results["empty_loop"].output.as_ref(),
        Some(VarValue::Null)
    ));
    assert!(!res.step_results.contains_key("empty_body"));
    assert_eq!(
        res.step_results["after_list"]
            .output
            .as_ref()
            .and_then(|v| v.as_string()),
        Some("last=got:y".to_string())
    );
}

#[tokio::test]
async fn test_subworkflow_preserves_typed_list_and_map_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let mut exec = WorkflowExecutor::new();
    exec.load_yaml(
        r#"
name: child_typed
description: Child workflow receiving typed list
steps:
  - id: child_loop
    name: Child loop
    type: loop
    for: el
    in: "${items}"
    do: [echo_el]
  - id: echo_el
    name: Echo element
    type: log
    message: "el=${el}"
outputs:
  - name: last_el
    from: child_loop
"#,
    )
    .unwrap();
    exec.load_yaml(
        r#"
name: parent_typed
description: Parent workflow passing typed list
inputs:
  - name: parent_items
    default: ["one", "two"]
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_typed
    inputs:
      items: "${parent_items}"
outputs:
  - name: out
    from: last_el
"#,
    )
    .unwrap();
    let res = exec
        .execute("parent_typed", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(res.status, WorkflowStatus::Completed);
    assert_eq!(
        res.outputs.get("out").and_then(|v| v.as_string()),
        Some("el=two".to_string())
    );
}

#[tokio::test]
async fn test_pause_step_live_unconfirmed_blocks_subsequent_steps() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("after_pause.txt");
    let mut exec = WorkflowExecutor::new();
    exec.load_yaml(
        r#"
name: unconfirmed_pause
steps:
  - id: gate
    name: Gate
    type: pause
    message: "Approve deployment?"
  - id: side_effect
    name: Side effect
    type: shell
    depends_on: [gate]
    command: "touch after_pause.txt"
"#,
    )
    .unwrap();

    let res = exec
        .execute(
            "unconfirmed_pause",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(res.status, WorkflowStatus::Failed);
    assert_eq!(res.step_results["gate"].status, StepStatus::Failed);
    assert!(
        !marker.exists(),
        "downstream step must not run without confirmation"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_shell_step_rejects_private_discovery_dirs_and_scopes_checker_to_workflow_root() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".CLAUDE")).unwrap();
    std::fs::write(dir.path().join(".CLAUDE/secret.txt"), "top-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join("pkg")).unwrap();
    std::fs::write(dir.path().join("pkg/secret.txt"), "pkg-secret\n").unwrap();
    symlink(dir.path().join(".git"), dir.path().join("git_alias")).unwrap();

    // 1. working_dir = .git (sh -c) rejected
    let mut ctx = WorkflowContext::new(dir.path());
    let exec = WorkflowExecutor::new();
    let err = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "cat HEAD".into(),
                working_dir: Some(".git".into()),
            },
            &mut ctx,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private discovery"), "{err}");

    // 2. Case-insensitive working_dir = .CLAUDE rejected
    let err = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "cat secret.txt".into(),
                working_dir: Some(".CLAUDE".into()),
            },
            &mut ctx,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private discovery"), "{err}");

    // 3. Symlink working_dir resolving to .git rejected via canonical check
    let err = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "cat HEAD".into(),
                working_dir: Some("git_alias".into()),
            },
            &mut ctx,
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("private discovery"), "{err}");

    // 4. Direct-argv (${cmd}) targeting private discovery operand rejected
    ctx.set_var("op_cmd", "cat .CLAUDE/secret.txt");
    let err = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "${op_cmd}".into(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("private discovery")
            || err.to_string().to_ascii_lowercase().contains("blocked"),
        "{err}"
    );

    // 5. User deny glob `**/pkg/secret.txt` is enforced when step working_dir is `pkg`
    //    even though workflow root != process cwd.
    let mut safety = crate::config::SafetyConfig::default();
    safety.denied_paths.push("**/pkg/secret.txt".to_string());
    let custom_exec = WorkflowExecutor::new_with_config(&safety);
    let err = custom_exec
        .execute_step_inner(
            &StepType::Shell {
                command: "cat secret.txt".into(),
                working_dir: Some("pkg".into()),
            },
            &mut ctx,
        )
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("pkg/secret.txt") || err.to_string().contains("denied"),
        "{err}"
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_literal_shell_step_rejects_non_file_verb_private_discovery_and_symlink_operands() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "line one\nline two\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".CLAUDE")).unwrap();
    std::fs::write(dir.path().join(".CLAUDE/secret.txt"), "top-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".codex")).unwrap();
    std::fs::write(dir.path().join(".codex/key"), "codex-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".agents")).unwrap();
    std::fs::write(dir.path().join(".agents/secret"), "agent-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".qwen")).unwrap();
    std::fs::write(dir.path().join(".qwen/cfg"), "qwen-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".superpowers")).unwrap();
    std::fs::write(dir.path().join(".superpowers/db"), "sp-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".selfware")).unwrap();
    std::fs::write(dir.path().join(".selfware/state.json"), "{}\n").unwrap();

    symlink(dir.path().join(".git"), dir.path().join("git_alias")).unwrap();
    // Dangling symlink pointing into `.claude/secret` (target does not exist on disk).
    symlink(".claude/secret", dir.path().join("bad_alias")).unwrap();
    assert!(
        !dir.path().join("bad_alias").exists(),
        "bad_alias must be a dangling symlink"
    );

    let mut ctx = WorkflowContext::new(dir.path());
    let exec = WorkflowExecutor::new();

    for blocked_cmd in [
        "wc .git/HEAD",
        "stat .CLAUDE/secret.txt",
        "tree .codex",
        "awk 1 .agents/secret",
        "sed '' .qwen/cfg",
        "strings .superpowers/db",
        "file .selfware/state.json",
        "wc git_alias/HEAD",
        "stat git_alias",
        "wc bad_alias",
        "wc bad_alias/nested",
        "echo $(wc .git/HEAD)",
        "echo `stat .CLAUDE/secret.txt`",
        "wc < git_alias/HEAD",
        "echo leaked > .selfware/out.txt",
        "grep --exclude-from=.CLAUDE/secret.txt line README.md",
        "awk -f.git/HEAD README.md",
        "wc .$(printf %s git)/HEAD",
        "wc .git$(:)/HEAD",
        "wc .git`:`/HEAD",
        "wc .git${PATH:+}/HEAD",
        "cd .git$(:) && wc HEAD",
        "wc $(printf %s .; printf git/HEAD)",
        "wc \".$(printf %s claude)/secret.txt\"",
        "wc .selfware$UNSET_EMPTY_VAR/state.json",
        "wc < $(printf %s .; printf git/HEAD)",
        "echo leaked > $(printf %s .; printf selfware/out.txt)",
        "cd $(printf %s .; printf git) && wc HEAD",
        "test -f $(printf %s .; printf git/HEAD)",
        "echo $(printf %s .; printf 'git/*')",
    ] {
        let Err(err) = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_cmd.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
        else {
            panic!("literal shell command `{blocked_cmd}` must be rejected");
        };
        let msg = err.to_string();
        assert!(
            msg.contains("private discovery") || msg.to_ascii_lowercase().contains("blocked"),
            "unexpected error for `{blocked_cmd}`: {msg}"
        );
    }

    // Direct-argv `${op_cmd}` must also reject symlink and dangling-symlink private discovery operands.
    for blocked_argv in [
        "wc git_alias/HEAD",
        "wc bad_alias",
        "awk -f.git/HEAD README.md",
    ] {
        ctx.set_var("op_cmd", blocked_argv);
        let Err(err) = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: "${op_cmd}".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
        else {
            panic!("direct-argv command `{blocked_argv}` must be rejected");
        };
        assert!(
            err.to_string().contains("private discovery"),
            "unexpected error for `{blocked_argv}`: {err}"
        );
    }

    // Benign literal shell commands with operators, pipes, quotes, and regular workspace files succeed.
    let pipeline_out = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "echo hello && printf '%s\\n' ok | wc -l".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign literal pipeline must succeed");
    let pipeline_str = pipeline_out.as_string().unwrap_or_default();
    assert!(
        pipeline_str.contains("hello") && pipeline_str.contains('1'),
        "unexpected pipeline output: {pipeline_str:?}"
    );

    let wc_out = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "wc README.md".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign literal `wc README.md` must succeed");
    assert!(
        wc_out.as_string().unwrap_or_default().contains("README.md"),
        "unexpected wc output: {wc_out:?}"
    );

    exec.execute_step_inner(
        &StepType::Shell {
            command: "test $(wc -l < README.md) -ge 2".to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("benign whole-word arithmetic `test $(wc -l < README.md) -ge 2` must succeed");
}

#[tokio::test]
async fn test_step_id_with_at_sign_rejected_by_validator_and_fails_closed_at_runtime() {
    // 1. validate_loaded_workflow rejects `@` in user-declared step IDs.
    let mut val_exec = WorkflowExecutor::new();
    val_exec
        .load_yaml(
            r#"
name: at_sign_wf
steps:
  - id: req@step
    name: Bad id
    type: log
    message: hi
"#,
        )
        .unwrap();
    let issues = val_exec.validate_loaded_workflow("at_sign_wf");
    assert!(
        issues
            .iter()
            .any(|i| i.contains("req@step") && i.contains("'@'")),
        "expected '@' validation error, got: {issues:?}"
    );

    // 2. Even if executed directly without calling validate_loaded_workflow, an
    // optional loop whose required body step ID contains `@` (`req@step`) stores
    // `req@step@0` as Failed and must leave the workflow Failed (not Completed).
    let mut loop_exec = WorkflowExecutor::new().with_llm_handler(|_p: &str, _c: &[String]| {
        Err::<String, anyhow::Error>(anyhow::anyhow!("boom"))
    });
    loop_exec
        .load_yaml(
            r#"
name: opt_loop_req_at_body
steps:
  - id: opt_loop
    name: Optional loop
    type: loop
    for: item
    in: "a,b"
    do: [req@step]
    required: false
  - id: req@step
    name: Required body with at sign
    type: llm
    prompt: fail
    required: true
"#,
        )
        .unwrap();
    let loop_res = loop_exec
        .execute(
            "opt_loop_req_at_body",
            HashMap::new(),
            PathBuf::from("/tmp"),
        )
        .await
        .unwrap();
    assert_eq!(
        loop_res.step_results["req@step@0"].status,
        StepStatus::Failed
    );
    assert_eq!(
        loop_res.status,
        WorkflowStatus::Failed,
        "required failed loop body with '@' in id must fail the workflow"
    );

    // 3. An `until` step whose required body step ID contains `@` (`req@step` or
    // `req@0`) and fails must also leave the workflow Failed even when `until`
    // exits Ok via condition or `on_exhausted: continue`.
    for bad_id in ["req@step", "req@0"] {
        let mut until_exec = WorkflowExecutor::new().with_llm_handler(|_p: &str, _c: &[String]| {
            Err::<String, anyhow::Error>(anyhow::anyhow!("boom"))
        });
        until_exec
            .load_yaml(&format!(
                r#"
name: until_req_at_body
steps:
  - id: spin
    name: Until loop
    type: until
    do: [{bad_id}]
    until: "true"
    max_iterations: 2
  - id: {bad_id}
    name: Required until body
    type: llm
    prompt: fail
    required: true
"#
            ))
            .unwrap();
        let until_res = until_exec
            .execute("until_req_at_body", HashMap::new(), PathBuf::from("/tmp"))
            .await
            .unwrap();
        assert_eq!(until_res.step_results[bad_id].status, StepStatus::Failed);
        assert_eq!(
            until_res.status,
            WorkflowStatus::Failed,
            "required failed until body '{bad_id}' must fail the workflow"
        );
    }
}

#[tokio::test]
#[cfg(unix)]
async fn test_literal_shell_step_rejects_globs_braces_test_operator_expansions_and_unquoted_runtime_globs(
) {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "line one\nline two\n").unwrap();
    std::fs::write(dir.path().join("lib.rs"), "pub fn ok() {}\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".CLAUDE")).unwrap();
    std::fs::write(dir.path().join(".CLAUDE/secret.txt"), "top-secret\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".selfware")).unwrap();
    std::fs::write(dir.path().join(".selfware/state.json"), "{}\n").unwrap();
    std::fs::create_dir_all(dir.path().join("pkg")).unwrap();
    std::fs::write(dir.path().join("pkg/secret.txt"), "pkg-secret\n").unwrap();
    symlink(dir.path().join(".git"), dir.path().join("git_alias")).unwrap();

    let mut ctx = WorkflowContext::new(dir.path());
    let exec = WorkflowExecutor::new();

    // 1. Bug 1 (globs & braces), Bug 2 (`test`/`[`/`[[` operator expansions),
    //    and Bug 3 (unquoted runtime glob emission) must all be refused BEFORE `sh -c`.
    for blocked_cmd in [
        "wc .[g]it/HEAD",
        "wc .{git,nope}/HEAD",
        "wc .{f..h}it/HEAD",
        "wc .*/HEAD",
        "wc *git*/HEAD",
        "wc .?it/HEAD",
        "wc .[[:lower:]]it/HEAD",
        "wc .[!G]it/HEAD",
        "cd .{git,nope} && wc HEAD",
        "cd .[g]it && wc HEAD",
        "wc .[s]elfware/*",
        "wc git_*/HEAD",
        "awk -f.[g]it/HEAD README.md",
        "awk -f.{git,nope}/HEAD README.md",
        "grep --exclude-from=.[C]LAUDE/secret.txt line README.md",
        "wc < .[g]it/HEAD",
        "wc < .{git,nope}/HEAD",
        "touch never_created_before_vet && wc .[g]it/HEAD",
        "test $(printf %s -f) $(printf %s .; printf git/HEAD)",
        "[ $(printf %s -e) $(printf %s .git/HEAD) ]",
        "[ $(printf %s -e) $(printf %s .; printf git/HEAD) ]",
        "[[ $(printf %s -f) $(printf %s .; printf git/HEAD) ]]",
        "test \"$(printf %s -f)\" \"$(printf %s .; printf git/HEAD)\"",
        "[ \"$(printf %s -e)\" \"$(printf %s .; printf git/HEAD)\" ]",
        "test \"$(printf %s .; printf git/HEAD)\" \"$(printf %s -ef)\" README.md",
        "echo $(printf \"\\056\\147\\151\\164\\057\\052\")",
        "echo \"\"$(printf \"\\056\\147\\151\\164\\057\\052\")",
        "echo $((printf \"\\056\\147\\151\\164\\057\\052\"); :)",
    ] {
        let Err(err) = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_cmd.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
        else {
            panic!("literal shell command `{blocked_cmd}` must be rejected before sh -c");
        };
        let msg = err.to_string();
        assert!(
            msg.contains("private discovery") || msg.to_ascii_lowercase().contains("blocked"),
            "unexpected error for `{blocked_cmd}`: {msg}"
        );
    }
    assert!(
        !dir.path().join("never_created_before_vet").exists(),
        "vetting failure must block the entire command before sh -c executes"
    );

    // 2. Even in an empty/uninitialized directory with no `.git` or `.selfware` on disk yet,
    //    globs and braces that could match private-discovery directory names are refused.
    let empty_dir = tempfile::tempdir().unwrap();
    let mut empty_ctx = WorkflowContext::new(empty_dir.path());
    for blocked_empty_cmd in [
        "wc .[g]it/HEAD",
        "wc .{git,nope}/HEAD",
        "wc .*/HEAD",
        "wc *git*/HEAD",
        "wc .[s]elfware/*",
    ] {
        let err = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_empty_cmd.to_string(),
                    working_dir: None,
                },
                &mut empty_ctx,
            )
            .await
            .expect_err("private-discovery glob/brace must be refused even in empty directory");
        assert!(
            err.to_string().contains("private discovery"),
            "unexpected error for `{blocked_empty_cmd}`: {err}"
        );
    }

    // 3. Out-of-workspace zero-match globs and `denied_paths` glob matches are refused by SafetyChecker.
    for outside_glob_cmd in [
        "ls /etc/selfware_nonexistent_*.conf",
        "ls ../selfware_outside_nonexistent_*",
    ] {
        let err = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: outside_glob_cmd.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .expect_err("out-of-workspace glob must be rejected even when zero files match");
        let lower = err.to_string().to_ascii_lowercase();
        assert!(
            lower.contains("outside")
                || lower.contains("traversal")
                || lower.contains("not allowed")
                || lower.contains("blocked"),
            "unexpected error for `{outside_glob_cmd}`: {err}"
        );
    }

    let mut deny_safety = crate::config::SafetyConfig::default();
    deny_safety
        .denied_paths
        .push("**/pkg/secret.txt".to_string());
    let deny_exec = WorkflowExecutor::new_with_config(&deny_safety);
    let deny_err = deny_exec
        .execute_step_inner(
            &StepType::Shell {
                command: "wc pkg/*.txt".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect_err("glob matching denied_paths entry must be rejected");
    assert!(
        deny_err.to_string().contains("pkg/secret.txt") || deny_err.to_string().contains("denied"),
        "unexpected error for denied glob: {deny_err}"
    );

    // 4. Benign commands (`test $(wc -l < README.md) -ge 2`, `echo "$(printf hello)"`,
    //    pure arithmetic `$((...))`, and public globs like `ls *.rs`) continue to succeed.
    exec.execute_step_inner(
        &StepType::Shell {
            command: "test $(wc -l < README.md) -ge 2".to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("benign `test $(wc -l < README.md) -ge 2` must succeed");

    exec.execute_step_inner(
        &StepType::Shell {
            command: "[ $(wc -l < README.md) -ge 2 ]".to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("benign `[ $(wc -l < README.md) -ge 2 ]` must succeed");

    let quoted_echo = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "echo \"$(printf hello)\"".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign double-quoted `echo \"$(printf hello)\"` must succeed");
    assert_eq!(quoted_echo.as_string().unwrap_or_default().trim(), "hello");

    exec.execute_step_inner(
        &StepType::Shell {
            command: "[ \"$(printf hello)\" = \"hello\" ] && [ ! \"$(printf hello)\" = \"world\" ]"
                .to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("benign 3-token and 4-token `!` quoted string comparisons must succeed");

    let arith_out = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "echo $((2 + 3))".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign pure arithmetic expansion `echo $((2 + 3))` must succeed");
    assert_eq!(arith_out.as_string().unwrap_or_default().trim(), "5");

    let ls_rs = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "ls *.rs".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign `ls *.rs` on public allowed files must succeed");
    assert_eq!(ls_rs.as_string().unwrap_or_default().trim(), "lib.rs");
}

#[tokio::test]
#[cfg(unix)]
async fn test_literal_shell_step_tracks_subshell_cwd_output_redirects_and_post_cd_substitutions() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    let git_head_path = dir.path().join(".git/HEAD");
    let original_git_head = "ref: refs/heads/main\n";
    std::fs::write(&git_head_path, original_git_head).unwrap();

    std::fs::create_dir_all(dir.path().join(".selfware/tool_results")).unwrap();
    let spill_path = dir.path().join(".selfware/tool_results/spill.txt");

    // Root-level symlink `git_alias -> .git` and subdirectory `sub` with `sub/link -> .git`.
    symlink(dir.path().join(".git"), dir.path().join("git_alias")).unwrap();
    std::fs::create_dir_all(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/notes.txt"), "alpha\nbeta\n").unwrap();
    symlink(dir.path().join(".git"), dir.path().join("sub/link")).unwrap();

    // `scoped/HEAD` is benign at workspace root, while `sub/scoped -> .git` is private.
    std::fs::create_dir_all(dir.path().join("scoped")).unwrap();
    std::fs::write(dir.path().join("scoped/HEAD"), "public-head\n").unwrap();
    symlink(dir.path().join(".git"), dir.path().join("sub/scoped")).unwrap();

    std::fs::create_dir_all(dir.path().join("protected")).unwrap();

    let mut ctx = WorkflowContext::new(dir.path());
    let exec = WorkflowExecutor::new();

    // 1. Subshell `(cd sub && ...)` cwd tracking + input/output redirect symlink & private vetting:
    //    Every input/output redirect inside `(...)` must resolve against `sub` and fail BEFORE `sh -c`.
    for blocked_subshell_cmd in [
        "(cd sub && wc < link/HEAD)",
        "(cd sub && wc < scoped/HEAD)",
        "(pushd sub && wc < link/HEAD)",
        "echo hi | (cd sub && wc < link/HEAD)",
        "(cd sub && echo pwned > ../git_alias/HEAD)",
        "(cd sub && echo pwned >> ../git_alias/HEAD)",
        "(cd sub && echo pwned >| ../git_alias/HEAD)",
        "(cd sub && echo pwned &> ../git_alias/HEAD)",
        "(cd sub && cat <> ../git_alias/HEAD)",
        "(cd sub && echo pwned > link/HEAD)",
        "(cd sub && echo forged > ../.selfware/tool_results/spill.txt)",
    ] {
        let err = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_subshell_cmd.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .expect_err(&format!(
                "subshell redirect `{blocked_subshell_cmd}` must be rejected before sh -c"
            ));
        let msg = err.to_string();
        assert!(
            msg.contains("private")
                || msg.contains("sensitive")
                || msg.contains("denied")
                || msg.contains("protected")
                || msg.contains("blocked")
                || msg.contains("not allowed"),
            "unexpected rejection reason for `{blocked_subshell_cmd}`: {msg}"
        );
        assert_eq!(
            std::fs::read_to_string(&git_head_path).unwrap(),
            original_git_head,
            "`.git/HEAD` must never be modified when `{blocked_subshell_cmd}` is rejected"
        );
        assert!(
            !spill_path.exists(),
            "`.selfware/tool_results/spill.txt` must never be created by `{blocked_subshell_cmd}`"
        );
    }

    // Output redirects must also enforce `SafetyChecker::check_path_for_write` against `denied_paths`.
    let mut deny_safety = crate::config::SafetyConfig::default();
    deny_safety.denied_paths.push("**/protected/**".to_string());
    let deny_exec = WorkflowExecutor::new_with_config(&deny_safety);
    let deny_write_err = deny_exec
        .execute_step_inner(
            &StepType::Shell {
                command: "(cd sub && echo nope > ../protected/out.txt)".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect_err("output redirect into denied_paths must be rejected before sh -c");
    assert!(
        deny_write_err.to_string().contains("protected")
            || deny_write_err.to_string().contains("denied"),
        "unexpected error for denied output redirect: {deny_write_err}"
    );
    assert!(
        !dir.path().join("protected/out.txt").exists(),
        "denied output redirect target must not be created on disk"
    );

    // 2. Subshell `)` pops `seg_cwd` back to outer `cwd`:
    //    - `link` exists ONLY in `sub` (`sub/link -> .git`), so after `(cd sub && echo ok)` exits,
    //      outer `cwd` is still workspace root: `(cd sub && echo ok) && wc < link/HEAD` passes static
    //      vetting against root (where `link` is absent) and fails only at shell runtime (`No such file`)
    //      without touching `sub/link/HEAD`.
    let popped_missing_err = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "(cd sub && echo ok) && wc < link/HEAD".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect_err("outer `wc < link/HEAD` must run in unmoved root cwd where `link` is absent");
    let popped_msg = popped_missing_err.to_string();
    assert!(
        !popped_msg.contains("private/sensitive"),
        "outer segment after `)` must vet against popped root cwd, not sub/: {popped_msg}"
    );
    assert!(
        popped_msg.contains("failed with exit code"),
        "outer `wc < link/HEAD` must fail at shell runtime for missing root `link/HEAD`: {popped_msg}"
    );

    exec.execute_step_inner(
        &StepType::Shell {
            command: "(cd sub && echo ok) && test ! -e link/HEAD".to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("outer `test ! -e link/HEAD` must succeed in popped root cwd");

    //    - And when `scoped/HEAD` exists at root (benign) while `sub/scoped -> .git`,
    //      `(cd sub && echo ok) && wc -l < scoped/HEAD` reads the root benign file.
    let popped_scoped = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "(cd sub && echo ok) && wc -l < scoped/HEAD".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("after subshell `)`, outer `wc -l < scoped/HEAD` must read root `scoped/HEAD`");
    let popped_str = popped_scoped.as_string().unwrap_or_default();
    let popped_lines: Vec<&str> = popped_str
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(popped_lines, vec!["ok", "1"]);

    // 3. Command/process/arithmetic substitutions after `cd` (outer or subshell) must be vetted
    //    against the active post-`cd` `seg_cwd`.
    for blocked_post_cd_sub in [
        "cd sub && test $(wc -l < link/HEAD) -ge 0",
        "cd sub && [ $(wc -l < link/HEAD) -ge 0 ]",
        "cd sub && echo $(($(wc -l < link/HEAD)))",
        "cd sub && echo \"$(wc -l < link/HEAD)\"",
        "cd sub && echo \"`wc -l < link/HEAD`\"",
        "(cd sub && test $(wc -l < link/HEAD) -ge 0)",
        "(cd sub && echo $(($(wc -l < link/HEAD))))",
    ] {
        let err = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_post_cd_sub.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .expect_err(&format!(
                "post-cd substitution `{blocked_post_cd_sub}` must be rejected before sh -c"
            ));
        let msg = err.to_string();
        assert!(
            msg.contains("private") || msg.contains("sensitive") || msg.contains("blocked"),
            "unexpected rejection reason for `{blocked_post_cd_sub}`: {msg}"
        );
    }

    // Benign post-`cd` substitutions reading `sub/notes.txt` continue to succeed.
    exec.execute_step_inner(
        &StepType::Shell {
            command: "cd sub && test $(wc -l < notes.txt) -ge 2".to_string(),
            working_dir: None,
        },
        &mut ctx,
    )
    .await
    .expect("benign post-cd `test $(wc -l < notes.txt) -ge 2` must succeed");

    let benign_arith = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "cd sub && echo $(($(wc -l < notes.txt) + 1))".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign post-cd `echo $(($(wc -l < notes.txt) + 1))` must succeed");
    assert_eq!(benign_arith.as_string().unwrap_or_default().trim(), "3");
}

#[tokio::test]
#[cfg(unix)]
async fn test_literal_shell_step_logical_vs_physical_cd_conditional_cwds_and_dirstack_indices() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(dir.path().join("README.md"), "line one\nline two\n").unwrap();
    symlink(dir.path().join(".git"), dir.path().join("root_link")).unwrap();

    // `a/shortcut -> deep/nest/real_dir`, `a/a_priv -> .git`, `deep/nest/phys_priv -> .git`.
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    std::fs::create_dir_all(dir.path().join("deep/nest/real_dir")).unwrap();
    std::fs::write(dir.path().join("deep/nest/real_dir/ok.txt"), "hello\n").unwrap();
    symlink(
        dir.path().join("deep/nest/real_dir"),
        dir.path().join("a/shortcut"),
    )
    .unwrap();
    symlink(dir.path().join(".git"), dir.path().join("a/a_priv")).unwrap();
    symlink(
        dir.path().join(".git"),
        dir.path().join("deep/nest/phys_priv"),
    )
    .unwrap();

    // `sub1/sub1_priv -> .git` (only in `sub1`), `safe` (empty benign dir).
    std::fs::create_dir_all(dir.path().join("sub1")).unwrap();
    symlink(dir.path().join(".git"), dir.path().join("sub1/sub1_priv")).unwrap();
    std::fs::create_dir_all(dir.path().join("safe")).unwrap();

    let mut ctx = WorkflowContext::new(dir.path());
    let exec = WorkflowExecutor::new();

    for blocked_cmd in [
        // Bug 1: logical `cd -L` (default & explicit) vs physical `cd -P`
        "cd a/shortcut && cd .. && wc < a_priv/HEAD",
        "cd -P -L a/shortcut && cd .. && wc < a_priv/HEAD",
        "cd a/shortcut/.. && wc < a_priv/HEAD",
        "cd a/shortcut && wc < ../phys_priv/HEAD",
        "cd -L a/shortcut && cd .. && wc < a_priv/HEAD",
        "cd -P a/shortcut && cd .. && wc < phys_priv/HEAD",
        "cd -L -P a/shortcut && cd .. && wc < phys_priv/HEAD",
        "cd a/shortcut && cd -P .. && wc < phys_priv/HEAD",
        // Bug 2: speculative / short-circuited / compound / function-body / wrapper `cd`
        "true || cd safe; wc < root_link/HEAD",
        "if false; then cd safe; fi; wc < root_link/HEAD",
        "f() { cd safe; }; wc < root_link/HEAD",
        "env cd safe && wc < root_link/HEAD",
        "false || cd sub1; wc < sub1_priv/HEAD",
        "cd sub1; true || cd safe; wc < sub1_priv/HEAD",
        "cd sub1 && true || cd safe && wc < sub1_priv/HEAD",
        "cd sub1; false && cd safe; wc < sub1_priv/HEAD",
        "cd sub1; if false; then cd safe; fi; wc < sub1_priv/HEAD",
        "if true; then cd sub1; fi; wc < sub1_priv/HEAD",
        "cd sub1; while false; do cd safe; done; wc < sub1_priv/HEAD",
        "cd sub1; for x in 1; do cd safe; break; done; wc < sub1_priv/HEAD",
        "cd sub1; case x in y) cd safe ;; esac; wc < sub1_priv/HEAD",
        "cd sub1; f() { cd safe; }; wc < sub1_priv/HEAD",
        "f() { cd sub1; }; f; wc < sub1_priv/HEAD",
        "function f { cd sub1; }; f; wc < sub1_priv/HEAD",
        "cd sub1; env cd safe; wc < sub1_priv/HEAD",
        "cd sub1; command -v cd; wc < sub1_priv/HEAD",
        "echo hi | { cd sub1; wc < sub1_priv/HEAD; }",
        // Bug 3: `pushd`/`popd` stack indices, `-n`, and dynamic expansion
        "touch never_executed_sentinel && pushd +1",
        "pushd -0",
        "popd +0",
        "popd -1",
        "popd $(printf %s +0)",
        "pushd sub1 && popd +1 && wc < sub1_priv/HEAD",
        "pushd sub1 && pushd +0 && wc < sub1_priv/HEAD",
        "pushd sub1 && pushd -0 && wc < sub1_priv/HEAD",
        "pushd sub1 && popd -0 && wc < sub1_priv/HEAD",
        "pushd -n sub1 && popd && wc < sub1_priv/HEAD",
    ] {
        let err = exec
            .execute_step_inner(
                &StepType::Shell {
                    command: blocked_cmd.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await
            .expect_err(&format!("`{blocked_cmd}` must fail closed before sh -c"));
        let msg = err.to_string();
        assert!(
            msg.contains("private") || msg.contains("sensitive") || msg.contains("blocked"),
            "unexpected rejection reason for `{blocked_cmd}`: {msg}"
        );
    }
    assert!(
        exec.execute_step_inner(
            &StepType::Shell {
                command: "cd a/shortcut && wc < ../a_priv/HEAD".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .is_err(),
        "`cd a/shortcut && wc < ../a_priv/HEAD` must also fail closed before sh -c"
    );
    assert!(
        !dir.path().join("never_executed_sentinel").exists(),
        "rejected commands must fail closed before sh -c executes"
    );

    // Benign controls: logical `cd -L` into symlinked dir and back, and short-circuited `true || cd safe`.
    let ok_out = exec
        .execute_step_inner(
            &StepType::Shell {
                command:
                    "if [ -d a/shortcut ]; then cd a/shortcut && wc -l < ok.txt && cd ../..; fi"
                        .to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign logical cd into symlinked dir and back to root must succeed");
    assert_eq!(ok_out.as_string().unwrap_or_default().trim(), "1");

    let ok_speculative = exec
        .execute_step_inner(
            &StepType::Shell {
                command: "true || cd safe; wc -l < README.md".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign `true || cd safe; wc -l < README.md` must succeed");
    assert_eq!(ok_speculative.as_string().unwrap_or_default().trim(), "2");
}

#[tokio::test]
async fn test_loop_step_partial_skips_do_not_report_completed_or_satisfy_success_predicate() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = r#"
name: loop_partial_skip
description: Loop with 1 completed and 1 skipped iteration
steps:
  - id: loop_step
    name: Loop over items
    type: loop
    for: val
    in: "pass, skip"
    do:
      - probe
      - dependent_body
  - id: probe
    name: Probe
    type: shell
    command: "test ${val} = pass"
    required: false
  - id: dependent_body
    name: Dependent body
    type: log
    message: "handled ${val}"
    depends_on: [probe]
    required: false
"#;
    let mut exec = WorkflowExecutor::new();
    exec.load_yaml(yaml).unwrap();
    let res = exec
        .execute(
            "loop_partial_skip",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();

    assert_eq!(res.status, WorkflowStatus::CompletedWithSkips);
    assert!(!res.is_success());
    assert!(!res.is_fully_completed());
    assert!(res.is_terminal_ok());
    assert_eq!(
        res.step_results["dependent_body@0"].status,
        StepStatus::Completed
    );
    assert_eq!(
        res.step_results["dependent_body@1"].status,
        StepStatus::Skipped
    );
    assert_eq!(
        res.step_results["dependent_body"].status,
        StepStatus::Skipped,
        "aggregate loop step status must not be Completed when an iteration was Skipped"
    );
    assert_eq!(
        res.step_results["loop_step"].status,
        StepStatus::Skipped,
        "parent loop step status must not be Completed when an iteration was Skipped"
    );

    let mut eval_ctx = WorkflowContext::new(dir.path());
    eval_ctx.step_results = res.step_results.clone();
    assert!(
        !eval_ctx.evaluate_condition("success(dependent_body)"),
        "success(step_id) must be false when any loop iteration was skipped"
    );
    assert!(
        !eval_ctx.evaluate_condition("success(loop_step)"),
        "success(loop_id) must be false when any loop iteration was skipped"
    );
    assert!(
        res.logs.iter().any(|l| {
            l.message.contains("2 completed")
                && l.message.contains("1 failed")
                && l.message.contains("1 skipped")
        }) && !res
            .logs
            .iter()
            .any(|l| l.message == "Loop completed: 2 iterations"),
        "loop log must report completed/failed/skipped counts accurately: {:?}",
        res.logs
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_dry_run_shell_vets_both_direct_argv_and_literal_sh_arms() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "ok\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".selfware")).unwrap();
    std::fs::write(dir.path().join(".selfware/state.json"), "{}\n").unwrap();

    let dry_exec = WorkflowExecutor::new_dry_run();
    let mut ctx = WorkflowContext::new(dir.path());

    // 1. Literal `sh -c` dry-run arm rejects private discovery & safety violations
    for forbidden_sh in [
        "cat .git/HEAD",
        "wc .selfware/state.json",
        "cat .CLAUDE/secret.txt",
        "rm -rf /",
    ] {
        let res = dry_exec
            .execute_step_inner(
                &StepType::Shell {
                    command: forbidden_sh.to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await;
        assert!(
            res.is_err(),
            "dry-run literal shell arm must reject `{forbidden_sh}`, got: {res:?}"
        );
    }

    // 2. Direct-argv `${op_cmd}` dry-run arm rejects private discovery, shell control operators, & safety violations
    for forbidden_argv in [
        "cat .git/HEAD",
        "wc .selfware/state.json",
        "cat .CLAUDE/secret.txt",
        "echo hi; cat .git/HEAD",
        "rm -rf /",
    ] {
        ctx.set_var("op_cmd", forbidden_argv);
        let res = dry_exec
            .execute_step_inner(
                &StepType::Shell {
                    command: "${op_cmd}".to_string(),
                    working_dir: None,
                },
                &mut ctx,
            )
            .await;
        assert!(
            res.is_err(),
            "dry-run direct-argv arm must reject `{forbidden_argv}`, got: {res:?}"
        );
    }

    // 3. Full dry-run workflow execution marks the workflow Failed (never Completed) on private-path shell step
    let mut wf_dry = WorkflowExecutor::new_dry_run();
    wf_dry
        .load_yaml(
            r#"
name: dry_run_private_shell
steps:
  - id: leak
    name: Forbidden private read
    type: shell
    command: "cat .selfware/state.json"
"#,
        )
        .unwrap();
    let wf_res = wf_dry
        .execute(
            "dry_run_private_shell",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(wf_res.status, WorkflowStatus::Failed);
    assert_eq!(wf_res.step_results["leak"].status, StepStatus::Failed);

    // 4. Benign dry-run controls still succeed for both arms
    ctx.set_var("op_cmd", "wc -l README.md");
    let ok_argv = dry_exec
        .execute_step_inner(
            &StepType::Shell {
                command: "${op_cmd}".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign dry-run direct-argv command should succeed");
    assert_eq!(
        ok_argv.as_string(),
        Some("(dry-run) wc -l README.md".to_string())
    );

    let ok_sh = dry_exec
        .execute_step_inner(
            &StepType::Shell {
                command: "wc -l README.md".to_string(),
                working_dir: None,
            },
            &mut ctx,
        )
        .await
        .expect("benign dry-run literal shell command should succeed");
    assert_eq!(
        ok_sh.as_string(),
        Some("(dry-run) wc -l README.md".to_string())
    );
}

#[tokio::test]
#[cfg(unix)]
async fn test_dry_run_tool_step_vets_sequential_and_parallel_wave_arms() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "ok\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

    // 1. Sequential dry-run `StepType::Tool` rejects `shell_exec` `cat .git/HEAD` and disallowed paths.
    for (wf_name, yaml) in [
        (
            "seq_tool_private_shell",
            r#"
name: seq_tool_private_shell
steps:
  - id: leak_shell
    name: Forbidden shell_exec
    type: tool
    tool: shell_exec
    args:
      command: "cat .git/HEAD"
"#,
        ),
        (
            "seq_tool_disallowed_path",
            r#"
name: seq_tool_disallowed_path
steps:
  - id: leak_read
    name: Disallowed outside-workspace read
    type: tool
    tool: file_read
    args:
      path: "/etc/passwd"
"#,
        ),
    ] {
        let mut dry_exec = WorkflowExecutor::new_dry_run();
        dry_exec.load_yaml(yaml).unwrap();
        let res = dry_exec
            .execute(wf_name, HashMap::new(), dir.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(
            res.status,
            WorkflowStatus::Failed,
            "sequential dry-run {wf_name} must fail closed"
        );
        assert!(
            res.step_results
                .values()
                .all(|r| r.status == StepStatus::Failed),
            "sequential dry-run {wf_name} step must be StepStatus::Failed: {:?}",
            res.step_results
        );
    }

    // 2. Concurrent-wave (`PreparedStep::Tool`) dry-run rejects `shell_exec` `cat .git/HEAD`
    //    and disallowed paths when 2+ ready tool steps run in a wave.
    let wave_bad_yaml = r#"
name: wave_tool_vet
steps:
  - id: ok_read
    name: Allowed read
    type: tool
    tool: file_read
    args:
      path: "README.md"
  - id: bad_shell
    name: Forbidden private shell_exec
    type: tool
    tool: shell_exec
    args:
      command: "cat .git/HEAD"
  - id: bad_path
    name: Forbidden outside-workspace read
    type: tool
    tool: file_read
    args:
      path: "/etc/passwd"
"#;
    let mut wave_dry = WorkflowExecutor::new_dry_run();
    wave_dry.load_yaml(wave_bad_yaml).unwrap();
    wave_dry.enable_parallel_waves("wave_tool_vet");
    let wave_res = wave_dry
        .execute("wave_tool_vet", HashMap::new(), dir.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(wave_res.status, WorkflowStatus::Failed);
    assert_eq!(wave_res.step_results["ok_read"].status, StepStatus::DryRun);
    assert_eq!(
        wave_res.step_results["bad_shell"].status,
        StepStatus::Failed
    );
    assert_eq!(wave_res.step_results["bad_path"].status, StepStatus::Failed);
}

#[tokio::test]
#[cfg(unix)]
async fn test_dry_run_sub_workflow_fails_closed_on_missing_child_and_child_private_steps() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "ok\n").unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();

    // 1. Unregistered child sub-workflow fails closed in dry-run.
    let mut missing_exec = WorkflowExecutor::new_dry_run();
    missing_exec
        .load_yaml(
            r#"
name: parent_missing_child
steps:
  - id: call_missing
    name: Call missing child
    type: sub_workflow
    workflow: unregistered_child
"#,
        )
        .unwrap();
    let missing_res = missing_exec
        .execute(
            "parent_missing_child",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(missing_res.status, WorkflowStatus::Failed);
    assert_eq!(
        missing_res.step_results["call_missing"].status,
        StepStatus::Failed
    );
    assert!(missing_res.step_results["call_missing"]
        .error
        .as_deref()
        .unwrap_or("")
        .contains("not found"));

    // 2. Registered child sub-workflow with `cat .git/HEAD` shell step fails closed in dry-run.
    let mut child_shell_exec = WorkflowExecutor::new_dry_run();
    child_shell_exec
        .load_yaml(
            r#"
name: parent_private_child
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_private_shell
"#,
        )
        .unwrap();
    child_shell_exec
        .load_yaml(
            r#"
name: child_private_shell
steps:
  - id: child_leak
    name: Child private read
    type: shell
    command: "cat .git/HEAD"
"#,
        )
        .unwrap();
    let child_shell_res = child_shell_exec
        .execute(
            "parent_private_child",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(child_shell_res.status, WorkflowStatus::Failed);
    assert_eq!(
        child_shell_res.step_results["call_child"].status,
        StepStatus::Failed
    );

    // 3. Registered child sub-workflow with `shell_exec` tool step `cat .git/HEAD` also fails closed in dry-run.
    let mut child_tool_exec = WorkflowExecutor::new_dry_run();
    child_tool_exec
        .load_yaml(
            r#"
name: parent_private_tool_child
steps:
  - id: call_child
    name: Call child
    type: sub_workflow
    workflow: child_private_tool
"#,
        )
        .unwrap();
    child_tool_exec
        .load_yaml(
            r#"
name: child_private_tool
steps:
  - id: child_tool_leak
    name: Child private tool
    type: tool
    tool: shell_exec
    args:
      command: "cat .git/HEAD"
"#,
        )
        .unwrap();
    let child_tool_res = child_tool_exec
        .execute(
            "parent_private_tool_child",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(child_tool_res.status, WorkflowStatus::Failed);
    assert_eq!(
        child_tool_res.step_results["call_child"].status,
        StepStatus::Failed
    );
}

#[tokio::test]
async fn resume_skips_with_identical_inputs_and_invalidates_on_modified_input_or_upstream_step() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let dir = tempfile::tempdir().unwrap();
    let store = CheckpointStore::for_workspace(dir.path());
    let prep_calls = Arc::new(AtomicUsize::new(0));
    let deploy_calls = Arc::new(AtomicUsize::new(0));
    let independent_calls = Arc::new(AtomicUsize::new(0));

    let make_executor = |yaml: &str| {
        let prep_c = Arc::clone(&prep_calls);
        let deploy_c = Arc::clone(&deploy_calls);
        let indep_c = Arc::clone(&independent_calls);
        let mut exec = WorkflowExecutor::new().with_tool_handler(Box::new(move |name, args| {
            let tool = name.to_string();
            let env_val = args.get("env").cloned().unwrap_or_default();
            let art_val = args.get("artifact").cloned().unwrap_or_default();
            let version_tag = args.get("v").cloned().unwrap_or_else(|| "v1".to_string());
            let prep_c = Arc::clone(&prep_c);
            let deploy_c = Arc::clone(&deploy_c);
            let indep_c = Arc::clone(&indep_c);
            Box::pin(async move {
                match tool.as_str() {
                    "static_init" => {
                        indep_c.fetch_add(1, Ordering::SeqCst);
                        Ok("init_ok".to_string())
                    }
                    "prepare" => {
                        prep_c.fetch_add(1, Ordering::SeqCst);
                        Ok(format!("built:{env_val}:{version_tag}"))
                    }
                    "ship" => {
                        deploy_c.fetch_add(1, Ordering::SeqCst);
                        Ok(format!("shipped:{art_val}"))
                    }
                    other => Err(anyhow!("unexpected tool {other}")),
                }
            })
        }));
        exec.load_yaml(yaml).unwrap();
        exec
    };

    let base_yaml = r#"
name: release_pipe
inputs:
  - name: env
    required: true
outputs:
  - name: deployed
    from: deploy
steps:
  - id: init
    name: Static init
    type: tool
    tool: static_init
  - id: prep
    name: Prepare artifact
    type: tool
    tool: prepare
    args:
      env: "${env}"
      v: "v1"
  - id: deploy
    name: Deploy artifact
    type: tool
    tool: ship
    depends_on: [prep]
    args:
      artifact: "${prep}"
  - id: gate
    name: Gate file check
    type: shell
    depends_on: [deploy]
    command: "test -f gate_ready.txt"
"#;

    // 1. Initial run with env="staging": init, prep, deploy complete; gate fails.
    let exec = make_executor(base_yaml);
    let fresh = WorkflowRun::fresh(store.clone(), "release_pipe");
    let run_id = fresh.run_id.clone();
    let r1 = exec
        .execute_run(
            "release_pipe",
            HashMap::from([("env".to_string(), VarValue::from("staging"))]),
            dir.path().to_path_buf(),
            fresh,
        )
        .await
        .unwrap();
    assert_eq!(r1.status, WorkflowStatus::Failed);
    assert_eq!(independent_calls.load(Ordering::SeqCst), 1);
    assert_eq!(prep_calls.load(Ordering::SeqCst), 1);
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        r1.outputs.get("deployed").and_then(|v| v.as_string()),
        Some("shipped:built:staging:v1".to_string())
    );

    let cp1 = store.load(&run_id).unwrap();
    assert!(cp1.effective_inputs_digest.is_some());
    assert_eq!(cp1.step_resume_fingerprints.len(), 3);
    assert_eq!(cp1.cumulative_tool_calls, 3);

    // 2. Resume with identical input (both omitted/restored and explicit env="staging"):
    //    all 3 completed steps are skipped without re-running tools.
    let r2 = exec
        .execute_run(
            "release_pipe",
            HashMap::from([("env".to_string(), VarValue::from("staging"))]),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r2.status, WorkflowStatus::Failed);
    assert_eq!(independent_calls.load(Ordering::SeqCst), 1);
    assert_eq!(prep_calls.load(Ordering::SeqCst), 1);
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 1);

    // 3. Modify upstream step `prep` (v1 -> v2) while keeping input env="staging" identical:
    //    independent `init` stays skipped, while `prep` AND its downstream dependent `deploy`
    //    both invalidate and re-run afresh!
    let edited_upstream_yaml = base_yaml.replace("v: \"v1\"", "v: \"v2\"");
    let mut exec_edited = make_executor(&edited_upstream_yaml);
    exec_edited.enable_parallel_waves("release_pipe");
    let r3 = exec_edited
        .execute_run(
            "release_pipe",
            HashMap::new(),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r3.status, WorkflowStatus::Failed);
    assert_eq!(
        independent_calls.load(Ordering::SeqCst),
        1,
        "unchanged independent upstream step `init` must stay skipped"
    );
    assert_eq!(
        prep_calls.load(Ordering::SeqCst),
        2,
        "edited `prep` step must re-run"
    );
    assert_eq!(
        deploy_calls.load(Ordering::SeqCst),
        2,
        "downstream `deploy` depending on `prep` must invalidate and re-run"
    );
    assert_eq!(
        r3.outputs.get("deployed").and_then(|v| v.as_string()),
        Some("shipped:built:staging:v2".to_string())
    );

    // 4. Satisfy gate and resume with MODIFIED workflow input env="production":
    //    cached results under "staging" are invalidated and re-executed with "production".
    std::fs::write(dir.path().join("gate_ready.txt"), "ok").unwrap();
    let r4 = exec_edited
        .execute_run(
            "release_pipe",
            HashMap::from([("env".to_string(), VarValue::from("production"))]),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store.clone(), &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert!(r4.is_success(), "logs: {:?}", r4.logs);
    assert_eq!(prep_calls.load(Ordering::SeqCst), 3);
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 3);
    assert_eq!(
        r4.outputs.get("deployed").and_then(|v| v.as_string()),
        Some("shipped:built:production:v2".to_string())
    );
    let cp_final = store.load(&run_id).unwrap();
    assert_eq!(cp_final.cumulative_tool_calls, 8);

    // 5. Backwards-compat fail-closed check: a legacy checkpoint JSON missing
    //    `effective_inputs_digest` / `step_resume_fingerprints` deserializes cleanly
    //    via `#[serde(default)]` and invalidates cached steps instead of trusting stale entries.
    let mut legacy_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(store.path_for(&run_id).unwrap()).unwrap())
            .unwrap();
    legacy_json
        .as_object_mut()
        .unwrap()
        .remove("effective_inputs_digest");
    legacy_json
        .as_object_mut()
        .unwrap()
        .remove("step_resume_fingerprints");
    std::fs::write(
        store.path_for(&run_id).unwrap(),
        serde_json::to_vec_pretty(&legacy_json).unwrap(),
    )
    .unwrap();
    let r5 = exec_edited
        .execute_run(
            "release_pipe",
            HashMap::from([("env".to_string(), VarValue::from("production"))]),
            dir.path().to_path_buf(),
            WorkflowRun::resume(store, &run_id).unwrap(),
        )
        .await
        .unwrap();
    assert!(r5.is_success());
    assert_eq!(
        prep_calls.load(Ordering::SeqCst),
        4,
        "missing checkpoint digests must fail closed and re-run steps"
    );
    assert_eq!(deploy_calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn test_zero_iteration_loop_and_untaken_condition_optional_vs_required_dependents() {
    let dir = tempfile::tempdir().unwrap();
    let yaml = r#"
name: control_flow_skips_ok
description: 0-iteration loop and untaken condition branch with optional dependents
steps:
  - id: empty_loop
    name: Zero-iteration optional loop
    type: loop
    for: item
    in: ""
    do:
      - loop_body
    required: false
  - id: loop_body
    name: Loop body
    type: log
    message: "never runs ${item}"
    required: false
  - id: after_loop_opt
    name: Optional step depending on unexecuted loop body
    type: log
    message: "skipped after 0-iter loop"
    depends_on: [loop_body]
    required: false
  - id: gate_cond
    name: False condition
    type: condition
    if: "false"
    then: [taken_branch]
  - id: taken_branch
    name: Untaken branch
    type: log
    message: "not taken"
    required: false
  - id: after_cond_opt
    name: Optional step depending on untaken branch
    type: log
    message: "skipped after untaken branch"
    depends_on: [taken_branch]
    required: false
---
name: required_dep_on_zero_loop_fails
description: Required step depending on unexecuted 0-iteration loop body fails closed
steps:
  - id: empty_loop
    name: Zero-iteration optional loop
    type: loop
    for: item
    in: ""
    do:
      - loop_body
    required: false
  - id: loop_body
    name: Loop body
    type: log
    message: "never runs"
  - id: must_run
    name: Required dependent
    type: log
    message: "cannot run"
    depends_on: [loop_body]
    required: true
"#;
    let mut exec = WorkflowExecutor::new();
    for doc in yaml.split("\n---\n") {
        exec.load_yaml(doc).unwrap();
    }

    let ok_res = exec
        .execute(
            "control_flow_skips_ok",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(ok_res.status, WorkflowStatus::CompletedWithSkips);
    assert!(!ok_res.status.is_success());
    assert!(!ok_res.is_success());
    assert!(!ok_res.is_fully_completed());
    assert!(ok_res.is_terminal_ok());
    assert!(ok_res.stop_reason.is_none());
    assert_eq!(
        ok_res.step_results["after_loop_opt"].status,
        StepStatus::Skipped
    );
    assert_eq!(
        ok_res.step_results["after_cond_opt"].status,
        StepStatus::Skipped
    );

    let fail_res = exec
        .execute(
            "required_dep_on_zero_loop_fails",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(fail_res.status, WorkflowStatus::Failed);
    assert!(!fail_res.status.is_success());
    assert!(!fail_res.is_success());
    assert_eq!(
        fail_res.step_results["empty_loop"].status,
        StepStatus::Skipped
    );
    assert_eq!(fail_res.step_results["must_run"].status, StepStatus::Failed);

    // Required empty loop with no downstream dependents MUST ALSO fail closed
    // (never report `WorkflowStatus::Completed` or `is_terminal_ok_for_mode(false)`).
    exec.load_yaml(
        r#"
name: required_empty_loop_alone_fails
description: Standalone required loop over empty list fails closed
steps:
  - id: empty_loop
    name: Required zero-iteration loop
    type: loop
    for: item
    in: ""
    do:
      - loop_body
  - id: loop_body
    name: Loop body
    type: log
    message: "never runs"
"#,
    )
    .unwrap();
    let standalone_fail = exec
        .execute(
            "required_empty_loop_alone_fails",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(standalone_fail.status, WorkflowStatus::Failed);
    assert!(!standalone_fail.is_terminal_ok_for_mode(false));
    assert_eq!(
        standalone_fail.step_results["empty_loop"].status,
        StepStatus::Failed
    );
}

#[tokio::test]
async fn test_sub_workflow_fails_closed_when_child_completed_not_terminal_ok() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Required SubWorkflow calling a child that finishes `WorkflowStatus::Completed`
    //    with 0 completed live steps (empty `steps: []`).
    let mut exec_zero = WorkflowExecutor::new();
    exec_zero
        .load_yaml(
            r#"
name: parent_calls_empty_child
steps:
  - id: before
    name: Parent setup
    type: log
    message: "parent ran setup"
  - id: call_empty
    name: Required empty sub-workflow
    type: sub_workflow
    workflow: empty_child
    required: true
    depends_on: [before]
"#,
        )
        .unwrap();
    exec_zero.register(Workflow {
        name: "empty_child".into(),
        description: "Child with zero steps".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![],
        tags: vec![],
    });
    let parent_zero = exec_zero
        .execute(
            "parent_calls_empty_child",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(parent_zero.status, WorkflowStatus::Failed);
    assert_eq!(
        parent_zero.step_results["call_empty"].status,
        StepStatus::Failed
    );
    assert!(!parent_zero.is_terminal_ok_for_mode(false));
    assert!(
        crate::cli::verify_live_workflow_completion("parent_calls_empty_child", &parent_zero)
            .is_err(),
        "parent calling zero-step Completed child must fail verify_live_workflow_completion"
    );

    // 2. Required SubWorkflow calling a child that finishes `WorkflowStatus::Completed`
    //    with 1 completed required step AND 1 failed optional step (`!child.failed_steps().is_empty()`).
    let mut exec_opt_fail = WorkflowExecutor::new();
    exec_opt_fail
        .load_yaml(
            r#"
name: child_with_failed_optional
steps:
  - id: req_ok
    name: Required child step
    type: log
    message: "child required ok"
    required: true
  - id: opt_boom
    name: Optional failing child step
    type: tool
    tool: nonexistent_tool_for_subwf_test
    required: false
"#,
        )
        .unwrap();
    // Sanity-check the child alone: status is `Completed`, yet `is_terminal_ok_for_mode(false)` is `false`.
    let child_alone = exec_opt_fail
        .execute(
            "child_with_failed_optional",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(child_alone.status, WorkflowStatus::Completed);
    assert!(!child_alone.failed_steps().is_empty());
    assert!(!child_alone.is_terminal_ok_for_mode(false));

    exec_opt_fail
        .load_yaml(
            r#"
name: parent_req_sub_with_child_opt_fail
steps:
  - id: call_child
    name: Required sub-workflow
    type: sub_workflow
    workflow: child_with_failed_optional
    required: true
"#,
        )
        .unwrap();
    let parent_req_res = exec_opt_fail
        .execute(
            "parent_req_sub_with_child_opt_fail",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(parent_req_res.status, WorkflowStatus::Failed);
    assert_eq!(
        parent_req_res.step_results["call_child"].status,
        StepStatus::Failed
    );
    assert!(!parent_req_res.is_terminal_ok_for_mode(false));
    assert!(crate::cli::verify_live_workflow_completion(
        "parent_req_sub_with_child_opt_fail",
        &parent_req_res
    )
    .is_err());

    // 3. Optional (`required: false`) SubWorkflow step in parent calling the same child:
    //    must still record `StepStatus::Failed` on the SubWorkflow step so the parent
    //    fails `is_terminal_ok_for_mode(false)` and `verify_live_workflow_completion`.
    exec_opt_fail
        .load_yaml(
            r#"
name: parent_opt_sub_with_child_opt_fail
steps:
  - id: parent_ok
    name: Parent required log
    type: log
    message: "parent required ok"
    required: true
  - id: call_child_opt
    name: Optional sub-workflow
    type: sub_workflow
    workflow: child_with_failed_optional
    required: false
"#,
        )
        .unwrap();
    let parent_opt_res = exec_opt_fail
        .execute(
            "parent_opt_sub_with_child_opt_fail",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(
        parent_opt_res.step_results["call_child_opt"].status,
        StepStatus::Failed
    );
    assert!(!parent_opt_res.is_terminal_ok_for_mode(false));
    assert!(crate::cli::verify_live_workflow_completion(
        "parent_opt_sub_with_child_opt_fail",
        &parent_opt_res
    )
    .is_err());

    // 4. Dry-run parent calling a child with a failed optional dry-run step (`cat .git/HEAD`)
    //    must also fail closed (`!is_terminal_ok_for_mode(true)`).
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let mut dry_exec = WorkflowExecutor::new_dry_run();
    dry_exec
        .load_yaml(
            r#"
name: child_dry_opt_fail
steps:
  - id: dry_ok
    name: Benign log
    type: log
    message: "ok"
    required: true
  - id: dry_opt_leak
    name: Optional private shell in dry-run
    type: shell
    command: "cat .git/HEAD"
    required: false
"#,
        )
        .unwrap();
    dry_exec
        .load_yaml(
            r#"
name: parent_dry_opt_sub
steps:
  - id: parent_dry_ok
    name: Benign parent log
    type: log
    message: "ok"
    required: true
  - id: call_dry_child
    name: Optional dry-run sub-workflow
    type: sub_workflow
    workflow: child_dry_opt_fail
    required: false
"#,
        )
        .unwrap();
    let dry_parent_res = dry_exec
        .execute(
            "parent_dry_opt_sub",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(
        dry_parent_res.step_results["call_dry_child"].status,
        StepStatus::Failed
    );
    assert!(!dry_parent_res.is_terminal_ok_for_mode(true));
    assert!(crate::cli::verify_workflow_dry_run_completion(
        "YAML",
        "parent_dry_opt_sub",
        &dry_parent_res
    )
    .is_err());
}

#[tokio::test]
async fn test_standalone_empty_live_workflow_fails_closed_while_dry_run_previews() {
    let dir = tempfile::tempdir().unwrap();
    let empty_wf = Workflow {
        name: "empty_root_workflow".into(),
        description: "Workflow with zero steps".into(),
        version: "1.0.0".into(),
        author: String::new(),
        category: String::new(),
        inputs: vec![],
        outputs: vec![],
        steps: vec![],
        tags: vec![],
    };

    let mut live_exec = WorkflowExecutor::new();
    live_exec.register(empty_wf.clone());
    let live_res = live_exec
        .execute(
            "empty_root_workflow",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(live_res.status, WorkflowStatus::Failed);
    assert!(live_res.has_zero_completed_live_steps());
    assert!(!live_res.is_terminal_ok_for_mode(false));
    let line = crate::cli::workflow_completion_line(&live_res);
    assert!(
        !line.contains("Workflow completed successfully"),
        "empty live workflow must never print 'Workflow completed successfully': {line}"
    );
    assert!(
        line.contains("Workflow failed"),
        "expected failure completion line for empty live workflow, got: {line}"
    );
    assert!(
        crate::cli::verify_live_workflow_completion("empty_root_workflow", &live_res).is_err(),
        "empty live workflow must fail verify_live_workflow_completion (non-zero exit)"
    );

    let mut dry_exec = WorkflowExecutor::new_dry_run();
    dry_exec.register(empty_wf);
    let dry_res = dry_exec
        .execute(
            "empty_root_workflow",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(dry_res.status, WorkflowStatus::DryRun);
    assert!(dry_res.is_terminal_ok_for_mode(true));
}

#[tokio::test]
async fn empty_do_loop_until_and_condition_never_print_completed_successfully_or_exit_zero() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        (
            "empty_req_loop",
            r#"
name: empty_req_loop
steps:
  - id: lp
    name: Empty Loop
    type: loop
    for: x
    in: "a,b"
    do: []
    required: true
"#,
        ),
        (
            "empty_opt_loop",
            r#"
name: empty_opt_loop
steps:
  - id: lp
    name: Empty Optional Loop
    type: loop
    for: x
    in: "a,b"
    do: []
    required: false
"#,
        ),
        (
            "empty_req_until",
            r#"
name: empty_req_until
steps:
  - id: ut
    name: Empty Until
    type: until
    do: []
    until: "true"
    max_iterations: 2
    required: true
"#,
        ),
        (
            "empty_continue_until",
            r#"
name: empty_continue_until
steps:
  - id: ut
    name: Empty Until Continue
    type: until
    do: []
    until: "false"
    max_iterations: 2
    on_exhausted: continue
    required: false
"#,
        ),
        (
            "empty_req_condition",
            r#"
name: empty_req_condition
steps:
  - id: cd
    name: Empty Condition
    type: condition
    if: "true"
    then: []
    required: true
"#,
        ),
        (
            "empty_taken_then_with_nonempty_else_req",
            r#"
name: empty_taken_then_with_nonempty_else_req
steps:
  - id: cd
    name: Taken Empty Then With Else
    type: condition
    if: "true"
    then: []
    else: [fallback]
    required: true
  - id: fallback
    name: Fallback
    type: log
    message: "untaken else"
    required: false
"#,
        ),
        (
            "empty_taken_then_with_nonempty_else_opt",
            r#"
name: empty_taken_then_with_nonempty_else_opt
steps:
  - id: cd
    name: Optional Taken Empty Then With Else
    type: condition
    if: "true"
    then: []
    else: [fallback]
    required: false
  - id: fallback
    name: Fallback
    type: log
    message: "untaken else"
    required: false
"#,
        ),
        (
            "empty_taken_else_with_nonempty_then_req",
            r#"
name: empty_taken_else_with_nonempty_then_req
steps:
  - id: cd
    name: Taken Empty Else With Then
    type: condition
    if: "false"
    then: [primary]
    else: []
    required: true
  - id: primary
    name: Primary
    type: log
    message: "untaken then"
    required: false
"#,
        ),
        (
            "empty_taken_else_with_nonempty_then_opt",
            r#"
name: empty_taken_else_with_nonempty_then_opt
steps:
  - id: cd
    name: Optional Taken Empty Else With Then
    type: condition
    if: "false"
    then: [primary]
    else: []
    required: false
  - id: primary
    name: Primary
    type: log
    message: "untaken then"
    required: false
"#,
        ),
    ];

    for (wf_name, yaml) in cases {
        let mut exec = WorkflowExecutor::new();
        exec.load_yaml(yaml).expect(wf_name);
        let res = exec
            .execute(wf_name, HashMap::new(), dir.path().to_path_buf())
            .await
            .expect(wf_name);
        assert!(
            !res.is_terminal_ok_for_mode(false),
            "{wf_name}: empty body live workflow must not be terminal ok: {:?}",
            res.status
        );
        let line = crate::cli::workflow_completion_line(&res);
        assert!(
            !line.contains("Workflow completed successfully"),
            "{wf_name}: must never print 'Workflow completed successfully': {line}"
        );
        assert!(
            crate::cli::verify_live_workflow_completion(wf_name, &res).is_err(),
            "{wf_name}: must fail verify_live_workflow_completion (non-zero exit)"
        );
    }

    // Even when an optional condition with an empty taken branch sits alongside a completed
    // setup step, the workflow must report `CompletedWithSkips` ("Workflow partial ..."),
    // NEVER `Completed` / "Workflow completed successfully".
    let partial_yaml = r#"
name: opt_empty_taken_then_partial
steps:
  - id: setup
    name: Setup
    type: log
    message: "ran setup"
  - id: cd
    name: Optional Empty Taken Then
    type: condition
    if: "true"
    then: []
    else: [fallback]
    required: false
  - id: fallback
    name: Fallback
    type: log
    message: "untaken"
    required: false
"#;
    let mut partial_exec = WorkflowExecutor::new();
    partial_exec.load_yaml(partial_yaml).unwrap();
    let partial_res = partial_exec
        .execute(
            "opt_empty_taken_then_partial",
            HashMap::new(),
            dir.path().to_path_buf(),
        )
        .await
        .unwrap();
    assert_eq!(partial_res.status, WorkflowStatus::CompletedWithSkips);
    let partial_line = crate::cli::workflow_completion_line(&partial_res);
    assert!(
        partial_line.starts_with("Workflow partial in "),
        "expected partial completion line when optional condition takes empty branch: {partial_line}"
    );
    assert!(
        !partial_line.contains("Workflow completed successfully"),
        "must never print 'Workflow completed successfully' on empty taken branch: {partial_line}"
    );
}
